//! Plugins' audio (`soulshale.audio`) on the voice thread: channels that send Opus frames to the
//! players who hear them, with either mod, and volume categories.
//!
//! The voice thread owns every channel. Plugins reach it through [`super::Voice`], which hands
//! it commands; queued frames wait in their channel and go out one every 20 ms, so a plugin may
//! hand over up to [`MAX_QUEUE`] frames at once. While no channel has queued frames, the thread
//! waits for datagrams as before.

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use super::plasmo::wire::{self as pwire, CHANNEL as PLASMO, SourceKind};
use super::server::{Client, Server};
use super::wire::{self, Sound, channel};

/// One frame of audio.
pub(crate) const FRAME: Duration = Duration::from_millis(20);
/// Frames one channel may hold in its queue: a minute.
pub const MAX_QUEUE: u32 = 3000;
/// A queue this far behind its schedule starts over from now instead of catching up.
const MAX_LATE: Duration = Duration::from_millis(200);
/// How far a followed entity moves before Plasmo listeners get its new place.
const MOVED: f64 = 1.0;

/// Where a channel is heard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Around a fixed point.
    Locational,
    /// Around an entity: a voice player is followed, any other entity is at `pos`.
    Entity,
    /// By its targets, without position.
    Static,
}

/// A channel's place, distance and category.
#[derive(Clone, Debug, PartialEq)]
pub struct ChannelSpec {
    pub kind: Kind,
    /// What the clients see as the sound's stream and source.
    pub id: u128,
    pub world: u64,
    pub pos: [f64; 3],
    pub entity: u128,
    /// In blocks; 0 or less: the voice chat's distance.
    pub distance: f64,
    pub whisper: bool,
    pub category: Option<String>,
}

/// A volume category.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Category {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    /// 16 by 16 ARGB pixels, row by row; empty: none.
    pub icon: Vec<u32>,
}

/// What plugins ask of the voice thread.
#[derive(Debug)]
pub(crate) enum AudioCommand {
    Open {
        handle: u64,
        spec: ChannelSpec,
        queued: Arc<AtomicU32>,
    },
    Update {
        handle: u64,
        spec: ChannelSpec,
    },
    Target {
        handle: u64,
        player: u128,
        add: bool,
    },
    /// An Opus frame (empty: the end of a sound).
    Frame {
        handle: u64,
        opus: Vec<u8>,
        queue: bool,
    },
    Close(u64),
    Category(Category),
    RemoveCategory(String),
}

/// An open channel.
struct Channel {
    spec: ChannelSpec,
    targets: Vec<u128>,
    queue: VecDeque<Vec<u8>>,
    /// The frames in `queue`, as the plugin side counts them.
    queued: Arc<AtomicU32>,
    /// When the next queued frame is due.
    due: Instant,
    sequence: i64,
    /// The Plasmo players that know the source, the state they know and where they hear it.
    informed: Vec<u128>,
    state: i8,
    told: Option<[f64; 3]>,
    /// A frame went out since the last end.
    talking: bool,
}

/// The channels and categories of plugins.
#[derive(Default)]
pub(crate) struct Audio {
    channels: HashMap<u64, Channel>,
    categories: Vec<Category>,
}

impl Audio {
    /// When the next queued frame of any channel is due.
    fn next_due(&self) -> Option<Instant> {
        self.channels
            .values()
            .filter(|c| !c.queue.is_empty())
            .map(|c| c.due)
            .min()
    }
}

fn distance_sq(a: [f64; 3], b: [f64; 3]) -> f64 {
    let (dx, dy, dz) = (a[0] - b[0], a[1] - b[1], a[2] - b[2]);
    dx * dx + dy * dy + dz * dz
}

impl Server {
    pub(crate) fn audio_command(&mut self, command: AudioCommand) {
        match command {
            AudioCommand::Open {
                handle,
                spec,
                queued,
            } => {
                let channel = Channel {
                    spec,
                    targets: Vec::new(),
                    queue: VecDeque::new(),
                    queued,
                    due: Instant::now(),
                    sequence: 0,
                    informed: Vec::new(),
                    state: 1,
                    told: None,
                    talking: false,
                };
                self.plugin_audio.channels.insert(handle, channel);
            }
            AudioCommand::Update { handle, spec } => {
                if let Some(c) = self.plugin_audio.channels.get_mut(&handle) {
                    let id = c.spec.id;
                    let kind = c.spec.kind;
                    c.spec = ChannelSpec { kind, id, ..spec };
                }
            }
            AudioCommand::Target {
                handle,
                player,
                add,
            } => {
                if let Some(c) = self.plugin_audio.channels.get_mut(&handle) {
                    if add {
                        if !c.targets.contains(&player) {
                            c.targets.push(player);
                        }
                    } else if player == 0 {
                        c.targets.clear();
                    } else {
                        c.targets.retain(|t| *t != player);
                    }
                }
            }
            AudioCommand::Frame {
                handle,
                opus,
                queue,
            } => {
                let Some(c) = self.plugin_audio.channels.get_mut(&handle) else {
                    return;
                };
                if queue {
                    if c.queue.is_empty() && c.due < Instant::now() {
                        c.due = Instant::now();
                    }
                    c.queue.push_back(opus);
                } else {
                    self.audio_send(handle, &opus);
                }
            }
            AudioCommand::Close(handle) => {
                if let Some(c) = self.plugin_audio.channels.remove(&handle) {
                    c.queued.store(0, Ordering::Relaxed);
                    if c.talking {
                        self.plasmo_channel_end(&c);
                    }
                }
            }
            AudioCommand::Category(category) => self.add_category(category),
            AudioCommand::RemoveCategory(id) => {
                let before = self.plugin_audio.categories.len();
                self.plugin_audio.categories.retain(|c| c.id != id);
                if self.plugin_audio.categories.len() != before {
                    let svc = wire::remove_category(&id);
                    let plasmo = pwire::source_line_unregister(&id);
                    for c in self.clients.values() {
                        if c.has_svc() {
                            c.link.send(channel::REMOVE_CATEGORY, svc.clone());
                        }
                        if c.plasmo_connected() {
                            c.link.send(PLASMO, plasmo.clone());
                        }
                    }
                }
            }
        }
    }

    fn add_category(&mut self, category: Category) {
        let svc = category_packet(&category);
        let plasmo = pwire::source_line_register(&category.id, &category.name);
        for c in self.clients.values() {
            if c.has_svc() {
                c.link.send(channel::ADD_CATEGORY, svc.clone());
            }
            if c.plasmo_connected() {
                c.link.send(PLASMO, plasmo.clone());
            }
        }
        self.plugin_audio.categories.retain(|c| c.id != category.id);
        self.plugin_audio.categories.push(category);
    }

    /// The categories for a client that just got its secret (Simple Voice Chat).
    pub(crate) fn send_categories(&self, c: &Client) {
        for category in &self.plugin_audio.categories {
            c.link
                .send(channel::ADD_CATEGORY, category_packet(category));
        }
    }

    /// The categories as source lines for a Plasmo client that just connected.
    pub(crate) fn send_lines(&self, c: &Client) {
        for category in &self.plugin_audio.categories {
            c.link.send(
                PLASMO,
                pwire::source_line_register(&category.id, &category.name),
            );
        }
    }

    /// A player left or its Plasmo client starts over: no channel counts it as informed.
    pub(crate) fn audio_forget(&mut self, uuid: u128) {
        for c in self.plugin_audio.channels.values_mut() {
            c.informed.retain(|l| *l != uuid);
        }
    }

    /// Sends the queued frames that are due; how long until the next one, `None` without.
    pub(crate) fn audio_due(&mut self, now: Instant) -> Option<Duration> {
        if self.plugin_audio.channels.is_empty() {
            return None;
        }
        let due: Vec<u64> = self
            .plugin_audio
            .channels
            .iter()
            .filter(|(_, c)| !c.queue.is_empty() && c.due <= now)
            .map(|(h, _)| *h)
            .collect();
        for handle in due {
            let Some(c) = self.plugin_audio.channels.get_mut(&handle) else {
                continue;
            };
            let Some(frame) = c.queue.pop_front() else {
                continue;
            };
            let _ = c
                .queued
                .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| {
                    Some(n.saturating_sub(1))
                });
            c.due = if now.duration_since(c.due) > MAX_LATE {
                now + FRAME
            } else {
                c.due + FRAME
            };
            self.audio_send(handle, &frame);
        }
        self.plugin_audio
            .next_due()
            .map(|d| d.saturating_duration_since(now))
    }

    /// Where a channel is heard now: its world and position; `None` for a static channel.
    fn place(&self, spec: &ChannelSpec) -> Option<(u64, [f64; 3])> {
        match spec.kind {
            Kind::Static => None,
            Kind::Locational => Some((spec.world, spec.pos)),
            Kind::Entity => Some(
                self.clients
                    .get(&spec.entity)
                    .and_then(|c| c.body)
                    .map_or((spec.world, spec.pos), |b| (b.world, b.pos)),
            ),
        }
    }

    /// Sends one frame of a channel to the players who hear it.
    fn audio_send(&mut self, handle: u64, opus: &[u8]) {
        let Some(mut c) = self.plugin_audio.channels.remove(&handle) else {
            return;
        };
        let place = self.place(&c.spec);
        let distance = if c.spec.distance > 0.0 {
            c.spec.distance
        } else {
            self.settings.max_distance
        };
        let range_sq = distance * distance;
        let targets = &c.targets;
        let hears = |id: u128, r: &Client| match place {
            None => targets.contains(&id),
            Some((world, pos)) => r
                .body
                .is_some_and(|b| b.world == world && distance_sq(b.pos, pos) <= range_sq),
        };
        c.sequence = c.sequence.wrapping_add(1);
        let spec = &c.spec;
        let category = spec.category.as_deref();
        #[allow(
            clippy::cast_possible_truncation,
            clippy::as_conversions,
            reason = "a distance in blocks fits a float"
        )]
        let d = distance as f32;
        let sound = match (spec.kind, place) {
            (Kind::Entity, _) => Sound::Player {
                channel: spec.id,
                sender: spec.entity,
                data: opus,
                sequence: c.sequence,
                distance: d,
                whispering: spec.whisper,
                category,
            },
            (Kind::Locational, Some((_, pos))) => Sound::Location {
                channel: spec.id,
                sender: spec.id,
                pos,
                data: opus,
                sequence: c.sequence,
                distance: d,
                category,
            },
            _ => Sound::Group {
                channel: spec.id,
                sender: spec.id,
                data: opus,
                sequence: c.sequence,
                category,
            },
        };
        let mut plain = std::mem::take(&mut self.plain);
        plain.clear();
        sound.write(&mut plain);
        self.fan_out(&plain, hears);
        self.plain = plain;
        if self.plasmo.is_some() {
            let listeners: Vec<u128> = self
                .clients
                .iter()
                .filter(|(id, r)| r.plasmo_connected() && !r.disabled && hears(**id, r))
                .map(|(id, _)| *id)
                .collect();
            if opus.is_empty() {
                if c.talking {
                    self.plasmo_channel_end(&c);
                }
            } else {
                self.plasmo_channel_frame(&mut c, place, opus, distance, &listeners);
            }
        }
        c.talking = !opus.is_empty();
        self.plugin_audio.channels.insert(handle, c);
    }

    /// Sends a frame of a channel to its Plasmo listeners; the new ones and, after the source
    /// moved, all get its info first.
    fn plasmo_channel_frame(
        &mut self,
        c: &mut Channel,
        place: Option<(u64, [f64; 3])>,
        opus: &[u8],
        distance: f64,
        listeners: &[u128],
    ) {
        if listeners.is_empty() {
            return;
        }
        let pos = place.map(|(_, p)| p);
        let player = (c.spec.kind == Kind::Entity)
            .then(|| self.clients.get(&c.spec.entity))
            .flatten();
        if player.is_none()
            && let (Some(p), Some(t)) = (pos, c.told)
            && distance_sq(p, t) > MOVED * MOVED
        {
            // Moved: every listener needs the new place.
            c.state = c.state.wrapping_add(1).max(1);
            c.informed.clear();
        }
        let missing: Vec<u128> = listeners
            .iter()
            .filter(|l| !c.informed.contains(l))
            .copied()
            .collect();
        if !missing.is_empty() {
            let line = c
                .spec
                .category
                .as_deref()
                .map_or(pwire::PROXIMITY_LINE, pwire::line_id);
            let kind = match (player, pos) {
                (Some(p), _) => SourceKind::Player(p.plasmo_info(c.spec.entity)),
                (None, Some(p)) => SourceKind::Static(p),
                (None, None) => SourceKind::Direct,
            };
            let info = pwire::channel_source_info(c.spec.id, c.state, line, &kind);
            for l in &missing {
                if let Some(r) = self.clients.get(l) {
                    r.link.send(PLASMO, info.clone());
                }
            }
            c.informed.extend(missing);
            c.told = pos;
        }
        self.plasmo_send_frame(c.spec.id, c.state, opus, c.sequence, distance, listeners);
    }

    /// A channel's sound ended: its Plasmo listeners stop waiting for frames.
    fn plasmo_channel_end(&self, c: &Channel) {
        let packet = pwire::source_audio_end(c.spec.id, c.sequence);
        for l in &c.informed {
            if let Some(r) = self.clients.get(l).filter(|r| r.plasmo_connected()) {
                r.link.send(PLASMO, packet.clone());
            }
        }
    }

    /// The info of a channel's source for a Plasmo client that asks for it; whether it was
    /// one.
    pub(crate) fn plasmo_channel_request(&mut self, uuid: u128, source: u128) -> bool {
        let Some(handle) = self
            .plugin_audio
            .channels
            .iter()
            .find(|(_, c)| c.spec.id == source)
            .map(|(h, _)| *h)
        else {
            return false;
        };
        if let Some(c) = self.plugin_audio.channels.get_mut(&handle) {
            c.informed.retain(|l| *l != uuid);
        }
        true
    }
}

/// The `voicechat:add_category` packet of a category.
fn category_packet(c: &Category) -> Vec<u8> {
    wire::add_category(&wire::CategoryInfo {
        id: &c.id,
        name: &c.name,
        description: c.description.as_deref(),
        icon: &c.icon,
    })
}
