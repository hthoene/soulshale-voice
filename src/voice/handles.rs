//! The plugin side of `soulshale.audio`: the handles of channels and codecs, PCM encoding on the
//! calling thread and the queue limit, before a frame goes to the voice thread. Locked only to
//! look a handle up; encoding runs under the handle's own lock.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use opus_rs::{Application, OpusDecoder, OpusEncoder};

use super::audio::{AudioCommand, Category, ChannelSpec, MAX_QUEUE};
use super::{Command, Voice};

/// Samples of one frame (20 ms at 48 kHz, mono).
pub const FRAME_SAMPLES: usize = 960;
/// Largest Opus packet.
const MAX_OPUS: usize = 1275;
/// Most channels and codecs open at once, of all plugins.
const MAX_HANDLES: usize = 4096;

/// Why an audio call failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AudioError {
    /// No such handle.
    NotFound,
    /// The queue is full, or too many handles are open.
    Limit,
    /// The data is no frame of the expected size.
    Invalid,
}

/// An Opus codec of a plugin.
enum Codec {
    Encoder(Box<OpusEncoder>),
    Decoder(Box<OpusDecoder>),
}

/// A codec behind its own lock; empty until made.
type Slot = Arc<Mutex<Option<Codec>>>;

impl std::fmt::Debug for Codec {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Codec::Encoder(_) => "Encoder",
            Codec::Decoder(_) => "Decoder",
        })
    }
}

/// An open handle.
#[derive(Clone, Debug)]
enum Handle {
    Channel {
        queued: Arc<AtomicU32>,
        /// Encodes the channel's PCM frames; made on the first one.
        encoder: Slot,
    },
    Codec(Slot),
}

/// The handles of all plugins.
#[derive(Debug, Default)]
pub(crate) struct Handles {
    next: u64,
    open: HashMap<u64, Handle>,
}

fn application(mode: u32) -> Application {
    match mode {
        1 => Application::Audio,
        2 => Application::RestrictedLowDelay,
        _ => Application::Voip,
    }
}

fn new_codec(encoder: bool, mode: u32) -> Option<Codec> {
    if encoder {
        OpusEncoder::new(48_000, 1, application(mode))
            .ok()
            .map(|e| Codec::Encoder(Box::new(e)))
    } else {
        OpusDecoder::new(48_000, 1)
            .ok()
            .map(|d| Codec::Decoder(Box::new(d)))
    }
}

/// 16-bit little-endian PCM as samples; `None` unless one frame.
fn samples(pcm: &[u8]) -> Option<Vec<i16>> {
    (pcm.len() == FRAME_SAMPLES * 2).then(|| {
        pcm.as_chunks::<2>()
            .0
            .iter()
            .map(|b| i16::from_le_bytes(*b))
            .collect()
    })
}

/// Runs a codec on one frame: PCM to Opus, or Opus (empty: lost) to PCM.
fn run(codec: &mut Codec, data: &[u8]) -> Result<Vec<u8>, AudioError> {
    match codec {
        Codec::Encoder(e) => {
            let pcm = samples(data).ok_or(AudioError::Invalid)?;
            let mut out = vec![0u8; MAX_OPUS];
            let n = e
                .encode_i16(&pcm, FRAME_SAMPLES, &mut out)
                .map_err(|_| AudioError::Invalid)?;
            out.truncate(n);
            Ok(out)
        }
        Codec::Decoder(d) => {
            let mut pcm = vec![0f32; FRAME_SAMPLES];
            let n = d
                .decode(data, FRAME_SAMPLES, &mut pcm)
                .map_err(|_| AudioError::Invalid)?;
            Ok(pcm
                .iter()
                .take(n)
                .flat_map(|s| to_i16(*s).to_le_bytes())
                .collect())
        }
    }
}

#[allow(
    clippy::cast_possible_truncation,
    clippy::as_conversions,
    reason = "clamped to the range of a sample first"
)]
fn to_i16(s: f32) -> i16 {
    (s * 32768.0).round().clamp(-32768.0, 32767.0) as i16
}

impl Voice {
    fn handles(&self) -> std::sync::MutexGuard<'_, Handles> {
        self.handles.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn add_handle(&self, handle: Handle) -> Result<u64, AudioError> {
        let mut h = self.handles();
        if h.open.len() >= MAX_HANDLES {
            return Err(AudioError::Limit);
        }
        h.next = h.next.wrapping_add(1);
        let id = h.next;
        h.open.insert(id, handle);
        Ok(id)
    }

    fn audio(&self, command: AudioCommand) {
        let _ = self.tx.send(Command::Audio(command));
    }

    /// Opens a channel; its handle.
    pub fn audio_open(&self, spec: ChannelSpec) -> Result<u64, AudioError> {
        let queued = Arc::new(AtomicU32::new(0));
        let handle = self.add_handle(Handle::Channel {
            queued: Arc::clone(&queued),
            encoder: Arc::new(Mutex::new(None)),
        })?;
        self.audio(AudioCommand::Open {
            handle,
            spec,
            queued,
        });
        Ok(handle)
    }

    fn channel(&self, handle: u64) -> Result<(Arc<AtomicU32>, Slot), AudioError> {
        match self.handles().open.get(&handle) {
            Some(Handle::Channel { queued, encoder }) => {
                Ok((Arc::clone(queued), Arc::clone(encoder)))
            }
            _ => Err(AudioError::NotFound),
        }
    }

    /// Changes a channel's place, distance and category.
    pub fn audio_update(&self, handle: u64, spec: ChannelSpec) -> Result<(), AudioError> {
        self.channel(handle)?;
        self.audio(AudioCommand::Update { handle, spec });
        Ok(())
    }

    /// Adds or removes a receiver of a static channel.
    pub fn audio_target(&self, handle: u64, player: u128, add: bool) -> Result<(), AudioError> {
        self.channel(handle)?;
        self.audio(AudioCommand::Target {
            handle,
            player,
            add,
        });
        Ok(())
    }

    /// Sends a frame: Opus, or PCM (`pcm`) encoded here. Queued frames count against the
    /// channel's limit.
    pub fn audio_frame(
        &self,
        handle: u64,
        data: &[u8],
        pcm: bool,
        queue: bool,
    ) -> Result<(), AudioError> {
        let (queued, encoder) = self.channel(handle)?;
        if queue && queued.load(Ordering::Relaxed) >= MAX_QUEUE {
            return Err(AudioError::Limit);
        }
        let opus = if pcm {
            let mut e = encoder.lock().unwrap_or_else(PoisonError::into_inner);
            if e.is_none() {
                *e = new_codec(true, 1);
            }
            let codec = e.as_mut().ok_or(AudioError::Invalid)?;
            run(codec, data)?
        } else if data.len() <= MAX_OPUS {
            data.to_vec()
        } else {
            return Err(AudioError::Invalid);
        };
        if queue {
            queued.fetch_add(1, Ordering::Relaxed);
        }
        self.audio(AudioCommand::Frame {
            handle,
            opus,
            queue,
        });
        Ok(())
    }

    /// Closes a channel or codec.
    pub fn audio_close(&self, handle: u64) {
        if let Some(Handle::Channel { .. }) = self.handles().open.remove(&handle) {
            self.audio(AudioCommand::Close(handle));
        }
    }

    /// Opens an Opus codec; its handle.
    pub fn codec_open(&self, encoder: bool, mode: u32) -> Result<u64, AudioError> {
        let codec = new_codec(encoder, mode).ok_or(AudioError::Invalid)?;
        self.add_handle(Handle::Codec(Arc::new(Mutex::new(Some(codec)))))
    }

    /// Runs a codec on one frame.
    pub fn codec(&self, handle: u64, data: &[u8]) -> Result<Vec<u8>, AudioError> {
        let codec = match self.handles().open.get(&handle) {
            Some(Handle::Codec(c)) => Arc::clone(c),
            _ => return Err(AudioError::NotFound),
        };
        let mut c = codec.lock().unwrap_or_else(PoisonError::into_inner);
        run(c.as_mut().ok_or(AudioError::NotFound)?, data)
    }

    /// Adds or replaces a volume category.
    pub fn category(&self, category: Category) {
        self.audio(AudioCommand::Category(category));
    }

    /// Removes a volume category.
    pub fn remove_category(&self, id: String) {
        self.audio(AudioCommand::RemoveCategory(id));
    }
}
