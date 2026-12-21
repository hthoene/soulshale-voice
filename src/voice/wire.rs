//! The wire format of the Simple Voice Chat mod: plugin messages on the game connection and the
//! voice datagrams. Java's encoding throughout: big-endian numbers, a UUID as two longs, byte
//! arrays and strings with a `VarInt` length.

use super::codec::write_varint;
use super::codec::{self, Reader};

/// The mod's network version this server speaks (its 2.6 releases).
pub const COMPATIBILITY_VERSION: i32 = 20;
/// The first byte of every datagram.
pub const MAGIC: u8 = 0xFF;
/// The largest Opus frame of a voice packet.
pub const MAX_AUDIO: usize = 1275;
/// The largest encrypted payload of a serverbound datagram.
pub const MAX_PAYLOAD: usize = 2048;
/// The longest group name and password, in UTF-16 units.
pub const MAX_GROUP_NAME: usize = 24;
/// Bytes before the ciphertext (the AES-GCM nonce) and after it (the tag).
pub const IV_LEN: usize = 12;
pub const TAG_LEN: usize = 16;

/// The plugin channels of the mod.
pub mod channel {
    pub const REQUEST_SECRET: &str = "voicechat:request_secret";
    pub const SECRET: &str = "voicechat:secret";
    pub const STATE: &str = "voicechat:state";
    pub const STATES: &str = "voicechat:states";
    pub const REMOVE_STATE: &str = "voicechat:remove_state";
    pub const UPDATE_STATE: &str = "voicechat:update_state";
    pub const CREATE_GROUP: &str = "voicechat:create_group";
    pub const JOIN_GROUP: &str = "voicechat:set_group";
    pub const LEAVE_GROUP: &str = "voicechat:leave_group";
    pub const JOINED_GROUP: &str = "voicechat:joined_group";
    pub const ADD_GROUP: &str = "voicechat:add_group";
    pub const REMOVE_GROUP: &str = "voicechat:remove_group";
    pub const ADD_CATEGORY: &str = "voicechat:add_category";
    pub const REMOVE_CATEGORY: &str = "voicechat:remove_category";
    /// The channels the server receives, as `minecraft:register` announces them.
    pub const SERVERBOUND: [&str; 5] = [
        REQUEST_SECRET,
        UPDATE_STATE,
        CREATE_GROUP,
        JOIN_GROUP,
        LEAVE_GROUP,
    ];
}

/// Datagram packet ids.
pub mod udp {
    pub const MIC: u8 = 1;
    pub const PLAYER_SOUND: u8 = 2;
    pub const GROUP_SOUND: u8 = 3;
    pub const LOCATION_SOUND: u8 = 4;
    pub const AUTHENTICATE: u8 = 5;
    pub const AUTHENTICATE_ACK: u8 = 6;
    pub const PING: u8 = 7;
    pub const KEEP_ALIVE: u8 = 8;
    pub const CONNECTION_CHECK: u8 = 9;
    pub const CONNECTION_CHECK_ACK: u8 = 10;
}

/// The whisper bit of a sound packet's flags.
const FLAG_WHISPER: u8 = 0b01;
/// The bit of a sound packet's flags that says a category follows.
const FLAG_CATEGORY: u8 = 0b10;

/// How a group lets voices in and out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GroupKind {
    /// Members talk only to the group and hear the players around them.
    Normal,
    /// Members also talk to the players around them.
    Open,
    /// Members hear only the group.
    Isolated,
}

impl GroupKind {
    /// The mod's number of the kind; unknown numbers are [`GroupKind::Normal`].
    pub fn from_id(id: i16) -> GroupKind {
        match id {
            1 => GroupKind::Open,
            2 => GroupKind::Isolated,
            _ => GroupKind::Normal,
        }
    }

    pub fn id(self) -> i16 {
        match self {
            GroupKind::Normal => 0,
            GroupKind::Open => 1,
            GroupKind::Isolated => 2,
        }
    }
}

/// A plugin message of a client.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Serverbound {
    /// The client has the mod and asks for its voice secret.
    RequestSecret {
        version: i32,
    },
    /// The player turned the voice chat off or on.
    UpdateState {
        disabled: bool,
    },
    CreateGroup {
        name: String,
        password: Option<String>,
        kind: GroupKind,
    },
    JoinGroup {
        group: u128,
        password: Option<String>,
    },
    LeaveGroup,
}

impl Serverbound {
    /// The message on `channel`; `None` for another channel or a malformed body.
    pub fn decode(channel: &str, data: &[u8]) -> Option<Serverbound> {
        let mut r = Reader::new(data);
        let packet = match channel {
            channel::REQUEST_SECRET => Serverbound::RequestSecret {
                version: r.i32().ok()?,
            },
            channel::UPDATE_STATE => Serverbound::UpdateState {
                disabled: r.u8().ok()? != 0,
            },
            channel::CREATE_GROUP => Serverbound::CreateGroup {
                name: r.string(512).ok()?.to_owned(),
                password: optional_string(&mut r, 512).ok()?,
                kind: GroupKind::from_id(r.i16().ok()?),
            },
            channel::JOIN_GROUP => Serverbound::JoinGroup {
                group: r.u128().ok()?,
                password: optional_string(&mut r, 512).ok()?,
            },
            channel::LEAVE_GROUP => Serverbound::LeaveGroup,
            _ => return None,
        };
        r.rest().is_empty().then_some(packet)
    }
}

/// A boolean, then the string if it is true.
fn optional_string(r: &mut Reader<'_>, max: usize) -> codec::Result<Option<String>> {
    if r.u8()? == 0 {
        return Ok(None);
    }
    Ok(Some(r.string(max)?.to_owned()))
}

fn write_string(out: &mut Vec<u8>, s: &str) {
    write_varint(out, i32::try_from(s.len()).unwrap_or(i32::MAX));
    out.extend_from_slice(s.as_bytes());
}

fn write_bytes(out: &mut Vec<u8>, b: &[u8]) {
    write_varint(out, i32::try_from(b.len()).unwrap_or(i32::MAX));
    out.extend_from_slice(b);
}

/// What `voicechat:secret` tells a client.
#[derive(Clone, Debug)]
pub struct SecretInfo<'a> {
    pub secret: [u8; 16],
    /// The voice port; -1 lets the client use the game port.
    pub port: i32,
    pub player: u128,
    /// Opus application: 0 voice (`VoIP`), 1 audio, 2 restricted low delay.
    pub codec: u8,
    pub mtu: i32,
    pub distance: f64,
    pub keep_alive: i32,
    pub groups: bool,
    /// Where to send voice; empty = the game server's address.
    pub host: &'a str,
    pub allow_recording: bool,
}

/// The body of `voicechat:secret`.
pub fn secret(info: &SecretInfo<'_>) -> Vec<u8> {
    let mut out = Vec::with_capacity(64);
    out.extend_from_slice(&info.secret);
    out.extend_from_slice(&info.port.to_be_bytes());
    out.extend_from_slice(&info.player.to_be_bytes());
    out.push(info.codec);
    out.extend_from_slice(&info.mtu.to_be_bytes());
    out.extend_from_slice(&info.distance.to_be_bytes());
    out.extend_from_slice(&info.keep_alive.to_be_bytes());
    out.push(u8::from(info.groups));
    write_string(&mut out, info.host);
    out.push(u8::from(info.allow_recording));
    out
}

/// A player as the clients list it (who has the voice chat, who turned it off, the group).
#[derive(Clone, Copy, Debug)]
pub struct State<'a> {
    pub disabled: bool,
    /// No voice connection (no mod, or not connected yet).
    pub disconnected: bool,
    pub uuid: u128,
    pub name: &'a str,
    pub group: Option<u128>,
}

fn write_state(out: &mut Vec<u8>, s: &State<'_>) {
    out.push(u8::from(s.disabled));
    out.push(u8::from(s.disconnected));
    out.extend_from_slice(&s.uuid.to_be_bytes());
    write_string(out, s.name);
    write_optional_uuid(out, s.group);
}

fn write_optional_uuid(out: &mut Vec<u8>, id: Option<u128>) {
    match id {
        Some(id) => {
            out.push(1);
            out.extend_from_slice(&id.to_be_bytes());
        }
        None => out.push(0),
    }
}

/// The body of `voicechat:state`.
pub fn state(s: &State<'_>) -> Vec<u8> {
    let mut out = Vec::with_capacity(40);
    write_state(&mut out, s);
    out
}

/// The body of `voicechat:states`.
pub fn states<'a>(all: impl ExactSizeIterator<Item = State<'a>>) -> Vec<u8> {
    let mut out = Vec::with_capacity(all.len().saturating_mul(40).saturating_add(4));
    out.extend_from_slice(&i32::try_from(all.len()).unwrap_or(i32::MAX).to_be_bytes());
    for s in all {
        write_state(&mut out, &s);
    }
    out
}

/// The body of `voicechat:remove_state` and `voicechat:remove_group`.
pub fn uuid(id: u128) -> Vec<u8> {
    id.to_be_bytes().to_vec()
}

/// The body of `voicechat:joined_group`.
pub fn joined_group(group: Option<u128>, wrong_password: bool) -> Vec<u8> {
    let mut out = Vec::with_capacity(18);
    write_optional_uuid(&mut out, group);
    out.push(u8::from(wrong_password));
    out
}

/// A group as the clients list it.
#[derive(Clone, Copy, Debug)]
pub struct GroupInfo<'a> {
    pub id: u128,
    pub name: &'a str,
    pub has_password: bool,
    pub persistent: bool,
    pub hidden: bool,
    pub kind: GroupKind,
}

/// The body of `voicechat:add_group`.
pub fn add_group(g: &GroupInfo<'_>) -> Vec<u8> {
    let mut out = Vec::with_capacity(48);
    out.extend_from_slice(&g.id.to_be_bytes());
    write_string(&mut out, g.name);
    out.push(u8::from(g.has_password));
    out.push(u8::from(g.persistent));
    out.push(u8::from(g.hidden));
    out.extend_from_slice(&g.kind.id().to_be_bytes());
    out
}

/// The player and the encrypted payload of a serverbound datagram.
pub fn split_datagram(d: &mut [u8]) -> Option<(u128, &mut [u8])> {
    let (&mut magic, rest) = d.split_first_mut()?;
    if magic != MAGIC {
        return None;
    }
    let (player, rest) = rest.split_first_chunk_mut::<16>()?;
    let player = u128::from_be_bytes(*player);
    let mut r = Reader::new(rest);
    let len = usize::try_from(r.varint().ok()?).ok()?;
    let header = rest.len().checked_sub(r.remaining())?;
    if len > MAX_PAYLOAD {
        return None;
    }
    let payload = rest.get_mut(header..header.checked_add(len)?)?;
    Some((player, payload))
}

/// A decrypted serverbound datagram.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UdpIn<'a> {
    Mic {
        data: &'a [u8],
        sequence: i64,
        whispering: bool,
    },
    Authenticate {
        player: u128,
        secret: [u8; 16],
    },
    Ping,
    KeepAlive,
    ConnectionCheck,
}

impl UdpIn<'_> {
    /// The packet in `plain`; `None` when malformed or of a clientbound kind.
    pub fn decode(plain: &[u8]) -> Option<UdpIn<'_>> {
        let mut r = Reader::new(plain);
        Some(match r.u8().ok()? {
            udp::MIC => {
                let len = r.len_prefix(MAX_AUDIO, 1).ok()?;
                let data = r.take(len).ok()?;
                UdpIn::Mic {
                    data,
                    sequence: r.i64().ok()?,
                    whispering: r.u8().ok()? != 0,
                }
            }
            udp::AUTHENTICATE => UdpIn::Authenticate {
                player: r.u128().ok()?,
                secret: r.array().ok()?,
            },
            udp::PING => UdpIn::Ping,
            udp::KEEP_ALIVE => UdpIn::KeepAlive,
            udp::CONNECTION_CHECK => UdpIn::ConnectionCheck,
            _ => return None,
        })
    }
}

/// A sound for the clients, written once and encrypted for each receiver. `channel` is the
/// sound's stream (a player's own id for its voice); `category` its volume category.
#[derive(Clone, Copy, Debug)]
pub enum Sound<'a> {
    /// A player's voice (or a plugin's sound at an entity), attenuated by the client up to
    /// `distance`.
    Player {
        channel: u128,
        sender: u128,
        data: &'a [u8],
        sequence: i64,
        distance: f32,
        whispering: bool,
        category: Option<&'a str>,
    },
    /// A group member's voice (or a plugin's sound without position), heard at full volume.
    Group {
        channel: u128,
        sender: u128,
        data: &'a [u8],
        sequence: i64,
        category: Option<&'a str>,
    },
    /// A voice from a fixed point (a spectator's, or a plugin's).
    Location {
        channel: u128,
        sender: u128,
        pos: [f64; 3],
        data: &'a [u8],
        sequence: i64,
        distance: f32,
        category: Option<&'a str>,
    },
}

/// The flags byte of a sound and its category after it.
fn write_flags(out: &mut Vec<u8>, whispering: bool, category: Option<&str>) {
    let mut flags = if whispering { FLAG_WHISPER } else { 0 };
    if category.is_some() {
        flags |= FLAG_CATEGORY;
    }
    out.push(flags);
    if let Some(c) = category {
        write_string(out, c);
    }
}

impl Sound<'_> {
    /// Appends the plaintext packet.
    pub fn write(&self, out: &mut Vec<u8>) {
        match *self {
            Sound::Player {
                channel,
                sender,
                data,
                sequence,
                distance,
                whispering,
                category,
            } => {
                out.push(udp::PLAYER_SOUND);
                out.extend_from_slice(&channel.to_be_bytes());
                out.extend_from_slice(&sender.to_be_bytes());
                write_bytes(out, data);
                out.extend_from_slice(&sequence.to_be_bytes());
                out.extend_from_slice(&distance.to_be_bytes());
                write_flags(out, whispering, category);
            }
            Sound::Group {
                channel,
                sender,
                data,
                sequence,
                category,
            } => {
                out.push(udp::GROUP_SOUND);
                out.extend_from_slice(&channel.to_be_bytes());
                out.extend_from_slice(&sender.to_be_bytes());
                write_bytes(out, data);
                out.extend_from_slice(&sequence.to_be_bytes());
                write_flags(out, false, category);
            }
            Sound::Location {
                channel,
                sender,
                pos,
                data,
                sequence,
                distance,
                category,
            } => {
                out.push(udp::LOCATION_SOUND);
                out.extend_from_slice(&channel.to_be_bytes());
                out.extend_from_slice(&sender.to_be_bytes());
                for c in pos {
                    out.extend_from_slice(&c.to_be_bytes());
                }
                write_bytes(out, data);
                out.extend_from_slice(&sequence.to_be_bytes());
                out.extend_from_slice(&distance.to_be_bytes());
                write_flags(out, false, category);
            }
        }
    }
}

/// A volume category as the clients list it: a slider in their settings.
#[derive(Clone, Copy, Debug)]
pub struct CategoryInfo<'a> {
    /// At most 16 characters.
    pub id: &'a str,
    /// At most 16 characters.
    pub name: &'a str,
    pub description: Option<&'a str>,
    /// 16 by 16 ARGB pixels, row by row; empty: none.
    pub icon: &'a [u32],
}

/// The first `max` characters of `s`.
fn chars(s: &str, max: usize) -> &str {
    s.char_indices().nth(max).map_or(s, |(i, _)| &s[..i])
}

/// The body of `voicechat:add_category`.
pub fn add_category(c: &CategoryInfo<'_>) -> Vec<u8> {
    let mut out = Vec::with_capacity(64 + c.icon.len() * 4);
    write_string(&mut out, chars(c.id, 16));
    write_string(&mut out, chars(c.name, 16));
    // No translation keys: the name and description are shown as they are.
    out.push(0);
    match c.description {
        Some(d) => {
            out.push(1);
            write_string(&mut out, d);
        }
        None => out.push(0),
    }
    out.push(0);
    if c.icon.len() == 256 {
        out.push(1);
        // The mod reads the columns one after the other.
        for x in 0..16 {
            for y in 0..16 {
                out.extend_from_slice(&c.icon[y * 16 + x].to_be_bytes());
            }
        }
    } else {
        out.push(0);
    }
    out
}

/// The body of `voicechat:remove_category`.
pub fn remove_category(id: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(17);
    write_string(&mut out, chars(id, 16));
    out
}

/// Whether `name` is a group name or password the mod accepts: 1 to 24 characters, no control
/// characters, not starting with whitespace.
pub fn valid_group_text(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    !first.is_whitespace()
        && !name.chars().any(char::is_control)
        && name.encode_utf16().count() <= MAX_GROUP_NAME
}
