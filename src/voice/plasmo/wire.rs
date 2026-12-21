//! The wire format of the Plasmo Voice mod (its 2.x releases): packets on the plugin channel
//! [`CHANNEL`] and the voice datagrams. Java's `DataOutput` encoding throughout: big-endian
//! numbers, a boolean as one byte, a UUID as two longs, strings as Java's modified UTF-8 with a
//! 16-bit length, byte arrays and lists with a 32-bit length.

use super::super::codec::{self, Malformed, Reader};

/// The plugin channel of the mod's game-connection packets.
pub const CHANNEL: &str = "plasmo:voice/v2";
/// The first four bytes of every datagram.
pub const MAGIC: [u8; 4] = 1_318_061_289i32.to_be_bytes();
/// The largest encrypted Opus frame of a voice packet.
pub const MAX_AUDIO: usize = 2048;
/// The largest public key a client may send.
pub const MAX_PUBLIC_KEY: usize = 2048;
/// The mod's major version this server speaks.
pub const MAJOR_VERSION: u32 = 2;
/// The addon id of the mod's own sources.
pub const ADDON: &str = "plasmovoice";
/// The algorithm name of the audio encryption.
pub const ENCRYPTION: &str = "AES/CBC/PKCS5Padding";

/// Ids of the plugin-channel packets.
pub mod tcp {
    pub const CONNECTION: u8 = 1;
    pub const PLAYER_INFO_REQUEST: u8 = 2;
    pub const CONFIG: u8 = 3;
    pub const LANGUAGE_REQUEST: u8 = 5;
    pub const LANGUAGE: u8 = 6;
    pub const PLAYER_LIST: u8 = 7;
    pub const PLAYER_INFO_UPDATE: u8 = 8;
    pub const PLAYER_DISCONNECT: u8 = 9;
    pub const PLAYER_INFO: u8 = 10;
    pub const PLAYER_STATE: u8 = 11;
    pub const PLAYER_AUDIO_END: u8 = 12;
    pub const ACTIVATION_DISTANCES: u8 = 13;
    pub const SOURCE_INFO_REQUEST: u8 = 15;
    pub const SOURCE_INFO: u8 = 16;
    pub const SOURCE_AUDIO_END: u8 = 18;
    pub const SOURCE_LINE_REGISTER: u8 = 21;
    pub const SOURCE_LINE_UNREGISTER: u8 = 22;
}

/// Ids of the datagrams.
pub mod udp {
    pub const PING: u8 = 1;
    pub const PLAYER_AUDIO: u8 = 2;
    pub const SOURCE_AUDIO: u8 = 3;
}

/// The id of the proximity activation (the push-to-talk the clients speak with): Java's
/// `UUID.nameUUIDFromBytes("proximity_activation")`.
pub const PROXIMITY_ACTIVATION: u128 = 0x4aec07ba_d109_3345_9a0a_92022a116cd0;
/// The id of the proximity source line (the volume slider the clients hear it with):
/// `UUID.nameUUIDFromBytes("proximity_line")`.
pub const PROXIMITY_LINE: u128 = 0xd9392647_f6b2_332d_9adf_30a6400828d6;

/// Java's `readBoolean`.
fn bool(r: &mut Reader<'_>) -> codec::Result<bool> {
    Ok(r.u8()? != 0)
}

/// Java's `readUTF`, at most `max` bytes; the mod's strings here are plain UTF-8.
fn utf<'a>(r: &mut Reader<'a>, max: usize) -> codec::Result<&'a str> {
    let len = usize::from(u16::from_be_bytes(r.array()?));
    if len > max {
        return Err(Malformed);
    }
    std::str::from_utf8(r.take(len)?).map_err(|_| Malformed)
}

/// A 32-bit length within `0..=max`.
fn len(r: &mut Reader<'_>, max: usize) -> codec::Result<usize> {
    let n = usize::try_from(r.i32()?).map_err(|_| Malformed)?;
    if n > max {
        return Err(Malformed);
    }
    Ok(n)
}

/// A plugin message of a client.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Serverbound {
    /// The answer to the info request: the client's state, versions and public key.
    PlayerInfo {
        voice_disabled: bool,
        microphone_muted: bool,
        minecraft_version: String,
        version: String,
        public_key: Vec<u8>,
    },
    /// The player turned the voice chat or the microphone off or on.
    PlayerState {
        voice_disabled: bool,
        microphone_muted: bool,
    },
    /// The player stopped talking.
    AudioEnd {
        sequence: i64,
        activation: u128,
        distance: i16,
    },
    /// The client heard a source it does not know.
    SourceInfoRequest { source: u128 },
    /// The client's language.
    LanguageRequest { language: String },
    /// The distances the player chose (the server reads each packet's own).
    ActivationDistances,
}

impl Serverbound {
    /// The message's packet; `None` for a malformed body or a clientbound kind.
    pub fn decode(data: &[u8]) -> Option<Serverbound> {
        let mut r = Reader::new(data);
        let packet = match r.u8().ok()? {
            tcp::PLAYER_INFO => Serverbound::PlayerInfo {
                voice_disabled: bool(&mut r).ok()?,
                microphone_muted: bool(&mut r).ok()?,
                minecraft_version: utf(&mut r, 64).ok()?.to_owned(),
                version: utf(&mut r, 64).ok()?.to_owned(),
                public_key: {
                    let n = len(&mut r, MAX_PUBLIC_KEY).ok().filter(|n| *n > 0)?;
                    r.take(n).ok()?.to_vec()
                },
            },
            tcp::PLAYER_STATE => Serverbound::PlayerState {
                voice_disabled: bool(&mut r).ok()?,
                microphone_muted: bool(&mut r).ok()?,
            },
            tcp::PLAYER_AUDIO_END => Serverbound::AudioEnd {
                sequence: r.i64().ok()?,
                activation: r.u128().ok()?,
                distance: r.i16().ok()?,
            },
            tcp::SOURCE_INFO_REQUEST => Serverbound::SourceInfoRequest {
                source: r.u128().ok()?,
            },
            tcp::LANGUAGE_REQUEST => Serverbound::LanguageRequest {
                language: utf(&mut r, 32).ok()?.to_owned(),
            },
            tcp::ACTIVATION_DISTANCES => {
                let n = len(&mut r, 127).ok()?;
                r.take(n.checked_mul(20)?).ok()?;
                Serverbound::ActivationDistances
            }
            _ => return None,
        };
        r.rest().is_empty().then_some(packet)
    }
}

/// Java's `writeUTF`: modified UTF-8 (NUL as two bytes, characters beyond the BMP as two
/// surrogates) with a 16-bit length; cut at a character to fit 65535 bytes.
fn write_utf(out: &mut Vec<u8>, s: &str) {
    let at = out.len();
    out.extend_from_slice(&[0, 0]);
    for c in s.chars() {
        let start = out.len();
        let mut units = [0u16; 2];
        for u in c.encode_utf16(&mut units) {
            match *u {
                0 => out.extend_from_slice(&[0xC0, 0x80]),
                u @ 1..=0x7F => out.push(u.to_be_bytes()[1]),
                u @ 0x80..=0x7FF => {
                    out.extend_from_slice(&[0xC0 | high(u >> 6), 0x80 | high(u & 0x3F)]);
                }
                u => out.extend_from_slice(&[
                    0xE0 | high(u >> 12),
                    0x80 | high((u >> 6) & 0x3F),
                    0x80 | high(u & 0x3F),
                ]),
            }
        }
        if out.len() - at - 2 > usize::from(u16::MAX) {
            out.truncate(start);
            break;
        }
    }
    let n = u16::try_from(out.len() - at - 2).unwrap_or(u16::MAX);
    if let Some(l) = out.get_mut(at..at + 2) {
        l.copy_from_slice(&n.to_be_bytes());
    }
}

/// The low byte of a value below 256.
fn high(v: u16) -> u8 {
    v.to_be_bytes()[1]
}

fn write_len(out: &mut Vec<u8>, n: usize) {
    out.extend_from_slice(&i32::try_from(n).unwrap_or(i32::MAX).to_be_bytes());
}

fn write_uuid(out: &mut Vec<u8>, id: u128) {
    out.extend_from_slice(&id.to_be_bytes());
}

/// A packet: its id, then its fields.
fn packet(id: u8, capacity: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(capacity);
    out.push(id);
    out
}

/// The server asks a client with the mod for its state and public key.
pub fn player_info_request() -> Vec<u8> {
    vec![tcp::PLAYER_INFO_REQUEST]
}

/// Where the client sends its datagrams and the secret they carry. `ip` `0.0.0.0` lets the
/// client use the game server's address.
pub fn connection(secret: u128, ip: &str, port: i32) -> Vec<u8> {
    let mut out = packet(tcp::CONNECTION, 32);
    write_uuid(&mut out, secret);
    write_utf(&mut out, ip);
    out.extend_from_slice(&port.to_be_bytes());
    out
}

/// The voice chat's settings for a client.
#[derive(Clone, Debug)]
pub struct Config<'a> {
    /// Under which id the client keeps its settings for this server.
    pub server_id: u128,
    pub sample_rate: i32,
    pub mtu: i32,
    /// Opus application name (`VOIP`, `AUDIO`, `RESTRICTED_LOWDELAY`).
    pub opus_mode: &'a str,
    /// The audio key, encrypted with the client's public key.
    pub encrypted_key: &'a [u8],
    /// The distances players may talk at, in blocks.
    pub distances: &'a [i32],
    pub default_distance: i32,
}

/// A codec: its name and parameters.
fn write_codec(out: &mut Vec<u8>, name: &str, params: &[(&str, &str)]) {
    write_utf(out, name);
    write_len(out, params.len());
    for (k, v) in params {
        write_utf(out, k);
        write_utf(out, v);
    }
}

/// The voice chat's settings: capture, encryption, the proximity line and activation.
pub fn config(c: &Config<'_>) -> Vec<u8> {
    let mut out = packet(tcp::CONFIG, 512);
    write_uuid(&mut out, c.server_id);
    out.extend_from_slice(&c.sample_rate.to_be_bytes());
    out.extend_from_slice(&c.mtu.to_be_bytes());
    out.push(1);
    write_codec(
        &mut out,
        "opus",
        &[("mode", c.opus_mode), ("bitrate", "-1000")],
    );
    out.push(1);
    write_utf(&mut out, ENCRYPTION);
    write_len(&mut out, c.encrypted_key.len());
    out.extend_from_slice(c.encrypted_key);
    // The source line players are heard on.
    write_len(&mut out, 1);
    write_utf(&mut out, "proximity");
    write_utf(&mut out, "pv.activation.proximity");
    write_utf(&mut out, "plasmovoice:textures/icons/speaker.png");
    out.extend_from_slice(&1.0f64.to_be_bytes());
    out.extend_from_slice(&1i32.to_be_bytes());
    out.push(0);
    // The activation players talk with: proximity, mono.
    write_len(&mut out, 1);
    write_utf(&mut out, "proximity");
    write_utf(&mut out, "pv.activation.proximity");
    write_utf(&mut out, "plasmovoice:textures/icons/microphone.png");
    write_len(&mut out, c.distances.len());
    for d in c.distances {
        out.extend_from_slice(&d.to_be_bytes());
    }
    out.extend_from_slice(&c.default_distance.to_be_bytes());
    out.extend_from_slice(&[1, 1, 0, 0]);
    out.extend_from_slice(&1i32.to_be_bytes());
    // Permissions: listening from a free camera, as the mod allows by default.
    write_len(&mut out, 1);
    write_utf(&mut out, "pv.allow_freecam");
    out.push(1);
    // Player icons: all shown, no offset.
    write_len(&mut out, 0);
    for _ in 0..3 {
        out.extend_from_slice(&0.0f64.to_be_bytes());
    }
    out
}

/// The client texts of the voice chat in a language (the activation's name).
pub fn language(language: &str) -> Vec<u8> {
    let mut out = packet(tcp::LANGUAGE, 64);
    write_utf(&mut out, language);
    write_len(&mut out, 1);
    write_utf(&mut out, "pv.activation.proximity");
    write_utf(&mut out, "Proximity");
    out
}

/// A player with a voice connection, as the clients list it.
#[derive(Clone, Copy, Debug)]
pub struct PlayerInfo<'a> {
    pub player: u128,
    pub name: &'a str,
    pub voice_disabled: bool,
    pub microphone_muted: bool,
}

fn write_player_info(out: &mut Vec<u8>, p: &PlayerInfo<'_>) {
    write_uuid(out, p.player);
    write_utf(out, p.name);
    out.extend_from_slice(&[0, u8::from(p.voice_disabled), u8::from(p.microphone_muted)]);
}

/// Every player with a voice connection.
pub fn player_list<'a>(players: impl ExactSizeIterator<Item = PlayerInfo<'a>>) -> Vec<u8> {
    let mut out = packet(
        tcp::PLAYER_LIST,
        players.len().saturating_mul(40).saturating_add(8),
    );
    write_len(&mut out, players.len());
    for p in players {
        write_player_info(&mut out, &p);
    }
    out
}

/// A player's voice connection is up or changed.
pub fn player_info_update(p: &PlayerInfo<'_>) -> Vec<u8> {
    let mut out = packet(tcp::PLAYER_INFO_UPDATE, 40);
    write_player_info(&mut out, p);
    out
}

/// A player's voice connection is gone.
pub fn player_disconnect(player: u128) -> Vec<u8> {
    let mut out = packet(tcp::PLAYER_DISCONNECT, 17);
    write_uuid(&mut out, player);
    out
}

/// A player's voice as a source: its id, state and the player.
pub fn source_info(source: u128, state: i8, p: &PlayerInfo<'_>) -> Vec<u8> {
    channel_source_info(source, state, PROXIMITY_LINE, &SourceKind::Player(*p))
}

/// Where a source is heard.
#[derive(Clone, Copy, Debug)]
pub enum SourceKind<'a> {
    /// At a player.
    Player(PlayerInfo<'a>),
    /// At a fixed point.
    Static([f64; 3]),
    /// Without position.
    Direct,
}

/// A source on the source line `line`: its id, state and place.
pub fn channel_source_info(source: u128, state: i8, line: u128, kind: &SourceKind<'_>) -> Vec<u8> {
    let mut out = packet(tcp::SOURCE_INFO, 128);
    write_utf(
        &mut out,
        match kind {
            SourceKind::Player(_) => "PLAYER",
            SourceKind::Static(_) => "STATIC",
            SourceKind::Direct => "DIRECT",
        },
    );
    write_utf(&mut out, ADDON);
    write_uuid(&mut out, source);
    out.push(0);
    out.extend_from_slice(&state.to_be_bytes());
    out.push(1);
    write_codec(&mut out, "opus", &[]);
    out.push(0);
    write_uuid(&mut out, line);
    out.push(1);
    out.extend_from_slice(&0i32.to_be_bytes());
    match kind {
        SourceKind::Player(p) => write_player_info(&mut out, p),
        SourceKind::Static(pos) => {
            // The position, then the direction it faces (none).
            for c in pos.iter().chain(&[0.0; 3]) {
                out.extend_from_slice(&c.to_be_bytes());
            }
        }
        // No sender, no position relative to the listener's camera.
        SourceKind::Direct => out.extend_from_slice(&[0, 0, 1]),
    }
    out
}

/// The id of the source line `name`: Java's `UUID.nameUUIDFromBytes("<name>_line")`.
pub fn line_id(name: &str) -> u128 {
    use md5::Digest as _;
    let mut b: [u8; 16] = md5::Md5::digest(format!("{name}_line").as_bytes()).into();
    b[6] = (b[6] & 0x0F) | 0x30;
    b[8] = (b[8] & 0x3F) | 0x80;
    u128::from_be_bytes(b)
}

/// A source line players set the volume of: `name` (its id is [`line_id`]), the text shown.
pub fn source_line_register(name: &str, text: &str) -> Vec<u8> {
    let mut out = packet(tcp::SOURCE_LINE_REGISTER, 96);
    write_utf(&mut out, name);
    write_utf(&mut out, text);
    write_utf(&mut out, "plasmovoice:textures/icons/speaker.png");
    out.extend_from_slice(&1.0f64.to_be_bytes());
    out.extend_from_slice(&10i32.to_be_bytes());
    out.push(0);
    out
}

/// A source line is gone.
pub fn source_line_unregister(name: &str) -> Vec<u8> {
    let mut out = packet(tcp::SOURCE_LINE_UNREGISTER, 17);
    write_uuid(&mut out, line_id(name));
    out
}

/// A source stopped talking.
pub fn source_audio_end(source: u128, sequence: i64) -> Vec<u8> {
    let mut out = packet(tcp::SOURCE_AUDIO_END, 25);
    write_uuid(&mut out, source);
    out.extend_from_slice(&sequence.to_be_bytes());
    out
}

/// A decoded datagram of a client.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UdpIn<'a> {
    /// The client's first datagrams and its answers to the server's pings.
    Ping,
    /// A microphone frame: Opus, encrypted with the client's audio key.
    Audio {
        sequence: i64,
        data: &'a [u8],
        activation: u128,
        distance: i16,
    },
}

/// The secret and packet of a serverbound datagram; `None` when malformed or of another kind.
pub fn decode_datagram(d: &[u8]) -> Option<(u128, UdpIn<'_>)> {
    let mut r = Reader::new(d);
    if r.array::<4>().ok()? != MAGIC {
        return None;
    }
    let kind = r.u8().ok()?;
    let secret = r.u128().ok()?;
    let _timestamp = r.i64().ok()?;
    let packet = match kind {
        // The time, maybe the address the client connected to: nothing the server needs.
        udp::PING => {
            r.i64().ok()?;
            UdpIn::Ping
        }
        udp::PLAYER_AUDIO => {
            let sequence = r.i64().ok()?;
            let n = len(&mut r, MAX_AUDIO).ok().filter(|n| *n > 0)?;
            let data = r.take(n).ok()?;
            let activation = r.u128().ok()?;
            let distance = r.i16().ok()?;
            bool(&mut r).ok()?;
            if !r.rest().is_empty() {
                return None;
            }
            UdpIn::Audio {
                sequence,
                data,
                activation,
                distance,
            }
        }
        _ => return None,
    };
    Some((secret, packet))
}

/// The milliseconds since the Unix epoch, as the datagram header carries them.
pub fn now_millis() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|d| i64::try_from(d.as_millis()).ok())
        .unwrap_or(0)
}

fn header(out: &mut Vec<u8>, kind: u8, secret: u128, time: i64) {
    out.clear();
    out.extend_from_slice(&MAGIC);
    out.push(kind);
    write_uuid(out, secret);
    out.extend_from_slice(&time.to_be_bytes());
}

/// The server's ping to a client, with the client's secret, at `time` ([`now_millis`]).
pub fn ping(out: &mut Vec<u8>, secret: u128, time: i64) {
    header(out, udp::PING, secret, time);
    out.extend_from_slice(&time.to_be_bytes());
}

/// A voice frame for a client: the header with its secret, then the frame (encrypted with its
/// key) of `source`.
#[derive(Clone, Copy, Debug)]
pub struct SourceAudio<'a> {
    pub secret: u128,
    /// When it is sent ([`now_millis`]).
    pub time: i64,
    pub sequence: i64,
    pub data: &'a [u8],
    pub source: u128,
    pub state: i8,
    pub distance: i16,
}

/// Writes the datagram of `a` to `out`.
pub fn source_audio(out: &mut Vec<u8>, a: &SourceAudio<'_>) {
    header(out, udp::SOURCE_AUDIO, a.secret, a.time);
    out.extend_from_slice(&a.sequence.to_be_bytes());
    write_len(out, a.data.len());
    out.extend_from_slice(a.data);
    write_uuid(out, a.source);
    out.extend_from_slice(&a.state.to_be_bytes());
    out.extend_from_slice(&a.distance.to_be_bytes());
}

/// The major number of a version text (`2.2.1`: 2).
pub fn major(version: &str) -> Option<u32> {
    version.split(['.', '-', '+']).next()?.trim().parse().ok()
}
