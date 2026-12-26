//! The voice chat's audio for other plugins (`soulshale.audio`): the provider the host hands
//! their calls to. It only hands them on to the running voice chat ([`crate::voice::handles`]);
//! while the voice chat is not running every call answers `NotFound`.

use std::sync::{Arc, Mutex, PoisonError};

use soulshale_plugin::audio::{
    AudioProvider, Category, ChannelKind, ChannelSpec, Frame, VoiceState,
};
use soulshale_plugin::{Error, ErrorCode, Result, Uuid};

use crate::State;
use crate::voice::handles::AudioError;
use crate::voice::{Voice, audio};

/// The audio provider of this plugin.
pub(crate) struct Provider(pub(crate) Arc<Mutex<State>>);

fn error(e: AudioError) -> Error {
    match e {
        AudioError::NotFound => Error::new(ErrorCode::NotFound, "no such audio channel or codec"),
        AudioError::Limit => Error::new(
            ErrorCode::Limit,
            "the channel's queue is full, or too many channels are open",
        ),
        AudioError::Invalid => Error::new(
            ErrorCode::InvalidArgument,
            "not one Opus packet or 960 samples of PCM",
        ),
    }
}

/// Something a newer plugin interface has and this plugin does not know.
fn unknown(what: &str) -> Error {
    Error::new(ErrorCode::Unsupported, format!("unknown {what}"))
}

/// The spec as the voice thread takes it; `id` replaces an all-zero id.
fn spec(s: &ChannelSpec, id: u128) -> Result<audio::ChannelSpec> {
    let own = s.id.to_u128();
    Ok(audio::ChannelSpec {
        kind: match s.kind {
            ChannelKind::Locational => audio::Kind::Locational,
            ChannelKind::Entity => audio::Kind::Entity,
            ChannelKind::Static => audio::Kind::Static,
            _ => return Err(unknown("kind of channel")),
        },
        id: if own == 0 { id } else { own },
        world: crate::link::world_key(s.world.index, s.world.generation),
        pos: s.pos,
        entity: s.entity.to_u128(),
        distance: f64::from(s.distance),
        whisper: s.whisper,
        category: (!s.category.is_empty()).then(|| s.category.clone()),
    })
}

/// A version 4 UUID from the system's generator.
fn random_id() -> Result<u128> {
    let mut b: [u8; 16] = crate::voice::rand_bytes()
        .ok_or_else(|| Error::new(ErrorCode::Other, "no random numbers"))?;
    b[6] = (b[6] & 0x0F) | 0x40;
    b[8] = (b[8] & 0x3F) | 0x80;
    Ok(u128::from_be_bytes(b))
}

impl Provider {
    /// Runs `f` with the running voice chat, without holding the plugin's state.
    fn voice<T>(&self, f: impl FnOnce(&Voice) -> Result<T>) -> Result<T> {
        let voice = match &*self.0.lock().unwrap_or_else(PoisonError::into_inner) {
            State::Running(v) => Arc::clone(v),
            _ => {
                return Err(Error::new(
                    ErrorCode::NotFound,
                    "the voice chat is not running",
                ));
            }
        };
        f(&voice)
    }
}

impl AudioProvider for Provider {
    fn open(&self, s: &ChannelSpec) -> Result<u64> {
        let id = random_id()?;
        self.voice(|v| v.audio_open(spec(s, id)?).map_err(error))
    }

    fn update(&self, channel: u64, s: &ChannelSpec) -> Result<()> {
        self.voice(|v| v.audio_update(channel, spec(s, 0)?).map_err(error))
    }

    fn target(&self, channel: u64, player: Uuid, add: bool) -> Result<()> {
        self.voice(|v| {
            v.audio_target(channel, player.to_u128(), add)
                .map_err(error)
        })
    }

    fn frame(&self, channel: u64, frame: Frame<'_>, queued: bool) -> Result<()> {
        let (data, pcm) = match frame {
            Frame::Opus(d) => (d, false),
            Frame::Pcm(d) => (d, true),
            _ => return Err(unknown("kind of frame")),
        };
        self.voice(|v| v.audio_frame(channel, data, pcm, queued).map_err(error))
    }

    fn close(&self, handle: u64) {
        let _ = self.voice(|v| {
            v.audio_close(handle);
            Ok(())
        });
    }

    fn codec_open(&self, encoder: bool, mode: u32) -> Result<u64> {
        self.voice(|v| v.codec_open(encoder, mode).map_err(error))
    }

    fn codec(&self, codec: u64, data: &[u8]) -> Result<Vec<u8>> {
        self.voice(|v| v.codec(codec, data).map_err(error))
    }

    fn category(&self, c: &Category) -> Result<()> {
        let category = audio::Category {
            id: c.id.clone(),
            name: c.name.clone(),
            description: (!c.description.is_empty()).then(|| c.description.clone()),
            icon: c.icon.clone(),
        };
        self.voice(|v| {
            v.category(category);
            Ok(())
        })
    }

    fn category_remove(&self, id: &str) -> Result<()> {
        self.voice(|v| {
            v.remove_category(id.to_owned());
            Ok(())
        })
    }

    fn voice_state(&self, player: Uuid) -> Result<VoiceState> {
        self.voice(|v| {
            let p = v
                .player(player.to_u128())
                .ok_or_else(|| Error::new(ErrorCode::NotFound, "the player is not online"))?;
            Ok(VoiceState {
                has_mod: p.has_mod,
                connected: p.connected,
                disabled: p.disabled,
                plasmo: p.plasmo,
                group: Uuid::from_u128(p.group_id.unwrap_or(0)),
            })
        })
    }
}
