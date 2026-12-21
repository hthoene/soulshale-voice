//! The voice thread's Plasmo Voice side: the handshake over the plugin channel, the datagrams,
//! and the frames for Plasmo listeners.

use std::net::SocketAddr;
use std::sync::atomic::Ordering;
use std::time::Instant;

use super::crypt::{self, AudioKey};
use super::wire::{self, CHANNEL, Serverbound, UdpIn};
use super::{INFO_INTERVAL, REQUEST_DELAYS, SILENCE, SOURCE_STATE, Session, Source};
use crate::voice::server::{Client, Server};

/// The largest Opus frame the Simple Voice Chat clients take.
const MAX_OPUS: usize = crate::voice::wire::MAX_AUDIO;

impl Client {
    /// Whether it is a Plasmo player with a voice connection.
    pub(crate) fn plasmo_connected(&self) -> bool {
        self.connected && self.plasmo.session.is_some()
    }

    /// The player as Plasmo clients list it.
    pub(crate) fn plasmo_info(&self, uuid: u128) -> wire::PlayerInfo<'_> {
        wire::PlayerInfo {
            player: uuid,
            name: &self.name,
            voice_disabled: self.disabled,
            microphone_muted: self
                .plasmo
                .session
                .as_ref()
                .is_some_and(|s| s.microphone_muted),
        }
    }
}

/// A version 4 UUID from the system's generator.
fn random_uuid() -> Option<u128> {
    let mut b: [u8; 16] = crate::voice::rand_bytes()?;
    b[6] = (b[6] & 0x0F) | 0x40;
    b[8] = (b[8] & 0x3F) | 0x80;
    Some(u128::from_be_bytes(b))
}

impl Server {
    /// The client registered the mod's channel: it gets the info request once in a world.
    pub(crate) fn plasmo_registered(&mut self, uuid: u128) {
        if self.plasmo.is_some()
            && let Some(c) = self.clients.get_mut(&uuid)
        {
            c.plasmo.registered = true;
        }
    }

    /// A plugin message of a client on [`CHANNEL`].
    pub(crate) fn plasmo_message(&mut self, uuid: u128, data: &[u8]) {
        if self.plasmo.is_none() {
            return;
        }
        let Some(packet) = Serverbound::decode(data) else {
            return;
        };
        match packet {
            Serverbound::PlayerInfo {
                voice_disabled,
                microphone_muted,
                version,
                public_key,
                ..
            } => self.plasmo_info(
                uuid,
                (voice_disabled, microphone_muted),
                &version,
                public_key,
            ),
            Serverbound::PlayerState {
                voice_disabled,
                microphone_muted,
            } => {
                let Some(c) = self.clients.get_mut(&uuid) else {
                    return;
                };
                let Some(s) = c.plasmo.session.as_mut() else {
                    return;
                };
                s.microphone_muted = microphone_muted;
                c.disabled = voice_disabled;
                self.broadcast_state(uuid);
            }
            Serverbound::AudioEnd { sequence, .. } => self.plasmo_end(uuid, Some(sequence)),
            Serverbound::SourceInfoRequest { source } => self.plasmo_source_request(uuid, source),
            Serverbound::LanguageRequest { language } => {
                if let Some(c) = self.clients.get(&uuid).filter(|c| c.plasmo_connected()) {
                    c.link.send(CHANNEL, wire::language(&language));
                }
            }
            Serverbound::ActivationDistances => {}
        }
    }

    /// The client's answer to the info request: a new session and the voice address.
    fn plasmo_info(
        &mut self,
        uuid: u128,
        (voice_disabled, microphone_muted): (bool, bool),
        version: &str,
        public_key: Vec<u8>,
    ) {
        let now = Instant::now();
        let Some(c) = self.clients.get_mut(&uuid) else {
            return;
        };
        if c.plasmo
            .last_info
            .is_some_and(|t| now.duration_since(t) < INFO_INTERVAL)
        {
            return;
        }
        c.plasmo.last_info = Some(now);
        if wire::major(version) != Some(wire::MAJOR_VERSION) {
            soulshale_plugin::info!(
                "{} has an incompatible Plasmo Voice version ({version}; the server speaks {}.x)",
                c.name,
                wire::MAJOR_VERSION
            );
            c.link.message(&format!(
                "Your Plasmo Voice version ({version}) is not compatible with this server's \
                 voice chat (it needs a {}.x version of the mod).",
                wire::MAJOR_VERSION
            ));
            return;
        }
        if !crypt::valid_public_key(&public_key) {
            return;
        }
        let (Some(key), Some(secret)) = (AudioKey::random(), random_uuid()) else {
            return;
        };
        self.plasmo_drop(uuid);
        let Some(settings) = &self.plasmo else {
            return;
        };
        let Some(c) = self.clients.get_mut(&uuid) else {
            return;
        };
        c.disabled = voice_disabled;
        c.plasmo.session = Some(Session {
            secret,
            key,
            public_key,
            microphone_muted,
        });
        self.secrets.insert(secret, uuid);
        c.link.send(
            CHANNEL,
            wire::connection(secret, &settings.ip, settings.port),
        );
        soulshale_plugin::debug!("Sent the Plasmo Voice address to {}", c.name);
    }

    /// Ends a player's Plasmo session (a new one, a lost connection).
    pub(crate) fn plasmo_drop(&mut self, uuid: u128) {
        let Some(c) = self.clients.get_mut(&uuid) else {
            return;
        };
        let Some(session) = c.plasmo.session.take() else {
            return;
        };
        self.secrets.remove(&session.secret);
        c.addr = None;
        if c.connected {
            c.connected = false;
            self.hooks.disconnected(uuid);
            self.broadcast_state(uuid);
        }
        self.forget_listener(uuid);
    }

    /// No source counts `uuid` as informed any more (it left or its client starts over).
    fn forget_listener(&mut self, uuid: u128) {
        for c in self.clients.values_mut() {
            if let Some(s) = &mut c.source {
                s.informed.retain(|l| *l != uuid);
            }
        }
        self.audio_forget(uuid);
    }

    /// A player left: the Plasmo players forget it.
    pub(crate) fn plasmo_left(&mut self, uuid: u128, c: &Client) {
        if let Some(s) = &c.plasmo.session {
            self.secrets.remove(&s.secret);
        }
        self.forget_listener(uuid);
        if c.connected {
            self.to_plasmo(|_, _| true, &wire::player_disconnect(uuid));
        }
    }

    /// Sends `packet` on [`CHANNEL`] to the connected Plasmo players `to` accepts.
    fn to_plasmo(&self, to: impl Fn(u128, &Client) -> bool, packet: &[u8]) {
        for (id, c) in &self.clients {
            if c.plasmo_connected() && to(*id, c) {
                c.link.send(CHANNEL, packet.to_vec());
            }
        }
    }

    /// Tells the Plasmo players `uuid`'s voice state (connected or not).
    pub(crate) fn plasmo_player_update(&self, uuid: u128) {
        if self.plasmo.is_none() {
            return;
        }
        let Some(c) = self.clients.get(&uuid) else {
            return;
        };
        if c.connected {
            self.to_plasmo(|_, _| true, &wire::player_info_update(&c.plasmo_info(uuid)));
        } else {
            self.to_plasmo(|id, _| id != uuid, &wire::player_disconnect(uuid));
        }
    }

    /// A datagram that starts with the mod's magic.
    pub(crate) fn plasmo_datagram(&mut self, d: &[u8], from: SocketAddr) {
        let Some((secret, packet)) = wire::decode_datagram(d) else {
            return;
        };
        let Some(&uuid) = self.secrets.get(&secret) else {
            return;
        };
        let now = Instant::now();
        let Some(c) = self.clients.get_mut(&uuid) else {
            return;
        };
        match c.addr {
            None if packet == UdpIn::Ping => {
                c.addr = Some(from);
                c.last_seen = now;
                c.connected = true;
                self.plasmo_connected(uuid);
                return;
            }
            Some(addr) if addr == from => c.last_seen = now,
            _ => return,
        }
        if let UdpIn::Audio {
            sequence,
            data,
            activation,
            distance,
        } = packet
            && activation == wire::PROXIMITY_ACTIVATION
        {
            self.plasmo_audio(uuid, now, sequence, data, distance);
        }
    }

    /// The first ping of a session: the client's settings, key and player list.
    fn plasmo_connected(&mut self, uuid: u128) {
        let Some(settings) = &self.plasmo else {
            return;
        };
        let Some(c) = self.clients.get(&uuid) else {
            return;
        };
        let Some(session) = &c.plasmo.session else {
            return;
        };
        let Some(sealed) = crypt::seal_key(&session.public_key, session.key.bytes()) else {
            self.plasmo_drop(uuid);
            return;
        };
        let config = wire::Config {
            server_id: settings.server_id,
            sample_rate: 48_000,
            mtu: settings.mtu,
            opus_mode: settings.opus_mode,
            encrypted_key: &sealed,
            distances: &settings.distances,
            default_distance: settings.max_distance(),
        };
        c.link.send(CHANNEL, wire::config(&config));
        self.send_lines(c);
        let voice = self.clients.iter().filter(|(_, o)| o.connected);
        let count = voice.clone().count();
        let list = super::super::server::Exact(voice.map(|(id, o)| o.plasmo_info(*id)), count);
        c.link.send(CHANNEL, wire::player_list(list));
        soulshale_plugin::info!("{} connected to the voice chat (Plasmo Voice)", c.name);
        let secret = session.secret;
        let addr = c.addr;
        self.forget_listener(uuid);
        self.ping(secret, addr);
        self.hooks.connected(uuid);
        self.broadcast_state(uuid);
    }

    /// Pings a Plasmo client (its keep-alive).
    pub(crate) fn ping(&mut self, secret: u128, addr: Option<SocketAddr>) {
        let Some(addr) = addr else {
            return;
        };
        wire::ping(&mut self.out, secret, wire::now_millis());
        self.send_out(addr);
    }

    /// Sends the datagram in `out`.
    fn send_out(&self, addr: SocketAddr) {
        if self.socket.send_to(&self.out, addr).is_ok() {
            self.shared.packets_out.fetch_add(1, Ordering::Relaxed);
            self.shared.bytes_out.fetch_add(
                u64::try_from(self.out.len()).unwrap_or(0),
                Ordering::Relaxed,
            );
        }
    }

    /// A microphone frame of a Plasmo player: decrypted once, then routed like any voice.
    fn plasmo_audio(&mut self, uuid: u128, now: Instant, sequence: i64, data: &[u8], d: i16) {
        let Some(max) = self.plasmo.as_ref().map(super::Settings::max_distance) else {
            return;
        };
        let Some(c) = self.clients.get_mut(&uuid) else {
            return;
        };
        if !c.connected
            || c.plasmo.session.as_ref().is_none_or(|s| s.microphone_muted)
            || !c.mic_allowed(now)
        {
            return;
        }
        let distance = i32::from(d).clamp(1, max);
        let whispering = distance < max;
        if !self.hooks.speak(uuid, whispering) {
            return;
        }
        let mut audio = std::mem::take(&mut self.audio);
        let opened = self
            .clients
            .get(&uuid)
            .and_then(|c| c.plasmo.session.as_ref())
            .is_some_and(|s| s.key.decrypt(data, &mut audio));
        if opened && !audio.is_empty() && audio.len() <= MAX_OPUS {
            self.route(uuid, &audio, sequence, whispering, f64::from(distance));
        }
        self.audio = audio;
    }

    /// Sends a frame of `speaker` to the Plasmo listeners in `targets`, each encrypted with
    /// its key; those new to the speaker's source get its info first.
    pub(crate) fn plasmo_fan_out(
        &mut self,
        speaker: u128,
        opus: &[u8],
        sequence: i64,
        distance: f64,
        targets: &[u128],
    ) {
        if targets.is_empty() {
            return;
        }
        let Some(source) = self.speaking(speaker, sequence) else {
            return;
        };
        let mut missing = std::mem::take(&mut self.missing);
        missing.clear();
        if let Some(s) = self
            .clients
            .get_mut(&speaker)
            .and_then(|c| c.source.as_mut())
        {
            for l in targets {
                if !s.informed.contains(l) {
                    s.informed.push(*l);
                    missing.push(*l);
                }
            }
        }
        if let Some(c) = self.clients.get(&speaker).filter(|_| !missing.is_empty()) {
            let info = wire::source_info(source, SOURCE_STATE, &c.plasmo_info(speaker));
            for l in &missing {
                if let Some(r) = self.clients.get(l) {
                    r.link.send(CHANNEL, info.clone());
                }
            }
        }
        self.missing = missing;
        self.plasmo_send_frame(source, SOURCE_STATE, opus, sequence, distance, targets);
    }

    /// Sends a frame of `source` to the Plasmo listeners in `targets`, each encrypted with its
    /// key.
    pub(crate) fn plasmo_send_frame(
        &mut self,
        source: u128,
        state: i8,
        opus: &[u8],
        sequence: i64,
        distance: f64,
        targets: &[u128],
    ) {
        let distance = i16::try_from(super::blocks(distance)).unwrap_or(i16::MAX);
        let mut sealed = std::mem::take(&mut self.sealed);
        let time = wire::now_millis();
        for l in targets {
            let Some(r) = self.clients.get(l) else {
                continue;
            };
            let (Some(s), Some(addr)) = (&r.plasmo.session, r.addr) else {
                continue;
            };
            if !s.key.encrypt(opus, self.nonces.next(), &mut sealed) {
                continue;
            }
            let frame = wire::SourceAudio {
                secret: s.secret,
                time,
                sequence,
                data: &sealed,
                source,
                state,
                distance,
            };
            wire::source_audio(&mut self.out, &frame);
            self.send_out(addr);
        }
        self.sealed = sealed;
    }

    /// The speaker's source id (created on its first frame for Plasmo listeners), marked as
    /// talking.
    fn speaking(&mut self, speaker: u128, sequence: i64) -> Option<u128> {
        let c = self.clients.get_mut(&speaker)?;
        if c.source.is_none() {
            c.source = Some(Source {
                id: random_uuid()?,
                informed: Vec::new(),
                talking: None,
            });
        }
        let s = c.source.as_mut()?;
        s.talking = Some((Instant::now(), sequence));
        Some(s.id)
    }

    /// The speaker stopped talking: its Plasmo listeners end its sound. `sequence` is the
    /// client's last frame (a Simple Voice Chat player's ends after a silence).
    fn plasmo_end(&mut self, speaker: u128, sequence: Option<i64>) {
        let Some(s) = self
            .clients
            .get_mut(&speaker)
            .and_then(|c| c.source.as_mut())
        else {
            return;
        };
        let Some((_, last)) = s.talking.take() else {
            return;
        };
        let packet = wire::source_audio_end(s.id, sequence.unwrap_or(last));
        let informed = s.informed.clone();
        self.to_plasmo(|id, _| informed.contains(&id), &packet);
    }

    /// A Plasmo client asks for a source's info: given for a speaker in its world.
    fn plasmo_source_request(&mut self, uuid: u128, source: u128) {
        if !self
            .clients
            .get(&uuid)
            .is_some_and(Client::plasmo_connected)
        {
            return;
        }
        if self.plasmo_channel_request(uuid, source) {
            return;
        }
        let Some(r) = self.clients.get(&uuid) else {
            return;
        };
        let world = r.body.map(|b| b.world);
        let speaker = self
            .clients
            .iter()
            .find(|(id, c)| **id != uuid && c.source.as_ref().is_some_and(|s| s.id == source));
        let Some((&id, c)) = speaker else {
            return;
        };
        if world.is_none() || c.body.map(|b| b.world) != world {
            return;
        }
        r.link.send(
            CHANNEL,
            wire::source_info(source, SOURCE_STATE, &c.plasmo_info(id)),
        );
        if let Some(s) = self.clients.get_mut(&id).and_then(|c| c.source.as_mut())
            && !s.informed.contains(&uuid)
        {
            s.informed.push(uuid);
        }
    }

    /// Once per tick: the info requests of new clients and the end of silent speakers.
    pub(crate) fn plasmo_refresh(&mut self, now: Instant) {
        if self.plasmo.is_none() {
            return;
        }
        for c in self.clients.values_mut() {
            let p = &mut c.plasmo;
            if !p.registered
                || p.session.is_some()
                || c.body.is_none()
                || p.requests > REQUEST_DELAYS.len()
                || now < p.next_request
            {
                continue;
            }
            c.link.send(CHANNEL, wire::player_info_request());
            if let Some(wait) = REQUEST_DELAYS.get(p.requests) {
                p.next_request = now + *wait;
            }
            p.requests = p.requests.saturating_add(1);
        }
        let silent: Vec<u128> = self
            .clients
            .iter()
            .filter(|(_, c)| {
                c.source
                    .as_ref()
                    .and_then(|s| s.talking)
                    .is_some_and(|(t, _)| now.duration_since(t) >= SILENCE)
            })
            .map(|(id, _)| *id)
            .collect();
        for id in silent {
            self.plasmo_end(id, None);
        }
    }

    /// A Plasmo client's connection timed out: it starts over with a new info request.
    pub(crate) fn plasmo_timed_out(&mut self, uuid: u128) {
        let Some(c) = self.clients.get_mut(&uuid) else {
            return;
        };
        let Some(session) = c.plasmo.session.take() else {
            return;
        };
        self.secrets.remove(&session.secret);
        c.plasmo.requests = 0;
        c.plasmo.next_request = Instant::now();
        self.forget_listener(uuid);
    }
}
