//! Players with the Plasmo Voice mod (2.x), on the same thread, socket and port as the Simple
//! Voice Chat players, and heard by them.
//!
//! The protocol is reimplemented from the mod's observable behaviour: a client that registers
//! [`wire::CHANNEL`] is asked for its state and RSA public key; it gets a secret and the voice
//! address, then pings the voice port with the secret. The first ping binds the player's address
//! and the client gets its settings and audio key (encrypted with its public key). Its
//! microphone frames are Opus, AES-CBC encrypted with that key.
//!
//! Both mods send 48 kHz mono Opus frames of 20 ms, so the server never transcodes: it decrypts
//! a Plasmo frame once and routes the Opus frame like a Simple Voice Chat one; a Plasmo
//! listener gets each frame encrypted with its own key, under the speaker's source id.

mod server;
pub mod wire;

#[cfg(test)]
#[allow(
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    reason = "tests build and take apart packets by hand"
)]
mod tests;

pub(crate) mod crypt;

use std::time::{Duration, Instant};

use self::crypt::AudioKey;

/// Waits before the server asks a client again for its info (the mod's own server waits the
/// same): the client may still be starting when the first request comes.
const REQUEST_DELAYS: [Duration; 5] = [
    Duration::from_secs(1),
    Duration::from_secs(3),
    Duration::from_secs(5),
    Duration::from_secs(10),
    Duration::from_secs(15),
];
/// A speaker counts as silent this long after its last frame (the clients send one per 20 ms).
const SILENCE: Duration = Duration::from_millis(200);
/// The least time between two info answers of a client (each costs an RSA encryption).
const INFO_INTERVAL: Duration = Duration::from_secs(1);

/// What the server tells Plasmo clients, resolved once.
#[derive(Clone, Debug)]
pub(crate) struct Settings {
    pub(crate) server_id: u128,
    /// Where clients send their datagrams (`0.0.0.0`: the game server's address).
    pub(crate) ip: String,
    pub(crate) port: i32,
    /// The distances players may talk at; the last is the farthest.
    pub(crate) distances: Vec<i32>,
    pub(crate) opus_mode: &'static str,
    pub(crate) mtu: i32,
}

impl Settings {
    /// From the voice chat's settings; `bound` is the socket's port.
    pub(crate) fn new(s: &super::VoiceSettings, bound: u16) -> Settings {
        let port = if s.announced_port > 0 {
            s.announced_port
        } else {
            i32::from(bound)
        };
        let (ip, port) = split_host(&s.host, port);
        let mut distances = vec![blocks(s.whisper_distance), blocks(s.max_distance)];
        distances.sort_unstable();
        distances.dedup();
        Settings {
            server_id: s.plasmo_server_id,
            ip,
            port,
            distances,
            opus_mode: match s.codec {
                1 => "AUDIO",
                2 => "RESTRICTED_LOWDELAY",
                _ => "VOIP",
            },
            mtu: s.mtu,
        }
    }

    /// The farthest distance, in blocks.
    pub(crate) fn max_distance(&self) -> i32 {
        self.distances.last().copied().unwrap_or(1)
    }
}

/// A distance in whole blocks (1 to 1000).
#[allow(
    clippy::cast_possible_truncation,
    clippy::as_conversions,
    reason = "clamped to 1..=1000 first"
)]
fn blocks(d: f64) -> i32 {
    d.round().clamp(1.0, 1000.0) as i32
}

/// `host` (`host`, `host:port`, `[v6]:port` or empty) as the address and port for the clients.
pub(crate) fn split_host(host: &str, port: i32) -> (String, i32) {
    let host = host.trim();
    if host.is_empty() {
        return ("0.0.0.0".to_owned(), port);
    }
    if let Some(rest) = host.strip_prefix('[') {
        let (ip, tail) = rest.split_once(']').unwrap_or((rest, ""));
        let p = tail.strip_prefix(':').and_then(|p| p.parse().ok());
        return (ip.to_owned(), p.unwrap_or(port));
    }
    match host.rsplit_once(':') {
        Some((h, p)) if !h.contains(':') => match p.parse::<u16>() {
            Ok(p) => (h.to_owned(), i32::from(p)),
            Err(_) => (host.to_owned(), port),
        },
        _ => (host.to_owned(), port),
    }
}

/// A player's Plasmo Voice side.
#[derive(Debug)]
pub(crate) struct Player {
    /// The client registered the mod's channel.
    pub(crate) registered: bool,
    /// Info requests sent since the last session.
    requests: usize,
    next_request: Instant,
    last_info: Option<Instant>,
    pub(crate) session: Option<Session>,
}

impl Player {
    pub(crate) fn new(now: Instant) -> Player {
        Player {
            registered: false,
            requests: 0,
            next_request: now,
            last_info: None,
            session: None,
        }
    }
}

/// A client that answered the info request.
#[derive(Debug)]
pub(crate) struct Session {
    /// Carried by each of its datagrams.
    pub(crate) secret: u128,
    pub(crate) key: AudioKey,
    /// Its RSA public key (DER), for the key in its settings.
    public_key: Vec<u8>,
    pub(crate) microphone_muted: bool,
}

/// A player's voice as Plasmo clients know it.
#[derive(Debug)]
pub(crate) struct Source {
    pub(crate) id: u128,
    /// The Plasmo players that got its info.
    pub(crate) informed: Vec<u128>,
    /// The sequence number of the last frame and when it came, while it talks.
    pub(crate) talking: Option<(Instant, i64)>,
}

/// The state the mod's sources start with; the server never changes a source's info.
pub(crate) const SOURCE_STATE: i8 = 1;
