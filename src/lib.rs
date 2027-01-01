//! The voice chat plugin: proximity voice chat for players with the Simple Voice Chat mod (2.6
//! versions) or the Plasmo Voice mod (2.x versions), reimplemented; both hear each other. The server never decodes audio: one thread owns the UDP socket and
//! relays each player's voice to the players who hear it ([`voice`]).
//!
//! The plugin only reads the server (the players' positions, `soulshale.toml` rules) and sends
//! what only clients see (plugin messages, chat lines), so it changes nothing a session replay
//! compares ([`link`]). Without players that have the mod it handles only joins and leaves.

mod chat;
mod link;
mod options;
mod pages;
mod panel;
mod provider;
mod settings;
mod status;
mod tools;
mod voice;

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use soulshale_plugin::prelude::*;
use soulshale_plugin::{Concurrent, ConcurrentPlugin};

use crate::voice::{Voice, wire};

/// The `config.toml` of the first start.
const DEFAULTS: &str = include_str!("../config.toml");

/// Where the voice chat stands.
#[derive(Debug)]
pub(crate) enum State {
    /// Not started (before `enable`, after `disable`).
    Stopped,
    Running(Arc<Voice>),
    /// Configured but not running: why.
    Off(String),
}

struct VoicePlugin {
    /// The configuration, resolved in `load`; kept for every `enable` (a sleeping server
    /// disables and enables its plugins).
    start: Mutex<Option<settings::Resolved>>,
    /// Shared with the audio provider.
    state: Arc<Mutex<State>>,
    /// How the messages look.
    look: Arc<chat::Look>,
}

impl VoicePlugin {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn running(&self, f: impl FnOnce(&Voice)) {
        if let State::Running(voice) = &*self.state() {
            f(voice);
        }
    }

    fn join(&self, player: Uuid, name: String) {
        self.running(|voice| {
            voice.join(
                player.to_u128(),
                name,
                Arc::new(link::Link {
                    player: Player::new(player),
                    look: Arc::clone(&self.look),
                }),
            );
        });
    }

    fn start(&self) {
        let resolved = self
            .start
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        let state = match resolved {
            None => return,
            Some(Err(why)) => {
                soulshale_plugin::warn!("{why}");
                State::Off(why)
            }
            Some(Ok(start)) => {
                let bind = start.settings.bind;
                let mods = if start.settings.plasmo {
                    "Simple Voice Chat 2.6 and Plasmo Voice 2.x clients"
                } else {
                    "Simple Voice Chat 2.6 clients"
                };
                match Voice::start(start.settings, std::sync::Arc::new(link::Hooks)) {
                    Ok(voice) => {
                        soulshale_plugin::info!(
                            "Voice chat ({mods}) on UDP {}:{}",
                            bind.ip(),
                            voice.port()
                        );
                        if start.tunnel_without_host {
                            soulshale_plugin::warn!(
                                "The tunnel carries only the game connection, not the voice \
                                 (UDP). Players who join through the tunnel need UDP port {} of \
                                 this machine reachable and host set to its public address",
                                voice.port()
                            );
                        }
                        State::Running(Arc::new(voice))
                    }
                    Err(e) => {
                        let why = format!("cannot bind UDP {bind} (port {}): {e}", start.port);
                        soulshale_plugin::warn!("{why}");
                        State::Off(why)
                    }
                }
            }
        };
        *self.state() = state;
        // Players already online (a reload of the plugin) are voice players too.
        for p in Player::positions().unwrap_or_default() {
            if let Ok(name) = Player::new(p.player).name() {
                self.join(p.player, name);
            }
        }
    }
}

/// Shows the voice chat's status to the sender.
fn show_status(this: &VoicePlugin, inv: &soulshale_plugin::Invocation<'_>) -> Result<i32> {
    let lines = status::lines(&this.state());
    let texts = match inv.sender() {
        soulshale_plugin::Sender::Console => this.look.plain(&lines),
        _ => this.look.answer(&lines),
    };
    for text in &texts {
        inv.reply(text)?;
    }
    Ok(i32::try_from(lines.len()).unwrap_or(i32::MAX))
}

impl ConcurrentPlugin for VoicePlugin {
    fn load(load: &mut Load<Self, Concurrent>) -> Result<Self> {
        let config = load.config(DEFAULTS)?;
        let data_dir = soulshale_plugin::data_dir().ok();
        let server_dir = data_dir
            .as_deref()
            .and_then(|d| d.parent()?.parent().map(std::path::Path::to_path_buf));
        let mut options = options::Options::new(config, DEFAULTS);
        let start = settings::resolve(&mut options, server_dir.as_deref(), data_dir.as_deref());
        let look = settings::look(&mut options);
        for channel in wire::channel::SERVERBOUND {
            load.channel(channel)?;
        }
        if start.as_ref().is_ok_and(|s| s.settings.plasmo) {
            load.channel(voice::plasmo::wire::CHANNEL)?;
            load.channel(voice::REGISTER)?;
        }
        load.on::<event::PlayerJoin>().handle(|this, _ctx, e| {
            this.join(e.player(), e.name().to_owned());
            Ok(())
        })?;
        load.on::<event::PlayerLeave>().handle(|this, _ctx, e| {
            let player = e.player().to_u128();
            this.running(|voice| voice.leave(player));
            Ok(())
        })?;
        load.on::<event::PlayerPluginMessage>()
            .handle(|this, _ctx, e| {
                let (player, channel, data) = (e.player().to_u128(), e.channel(), e.data());
                if Voice::is_channel(channel) {
                    this.running(|voice| voice.message(player, channel, data));
                }
                Ok(())
            })?;
        load.command(
            Command::literal("voice")
                .requires_level(3)
                .executes(|this, _ctx, inv| show_status(this, inv))
                .then(
                    Command::literal("status")
                        .requires_level(3)
                        .executes(|this, _ctx, inv| show_status(this, inv)),
                ),
        )?;
        let options = Arc::new(options);
        // An older server cannot offer them; the plugin works without.
        if let Err(e) = panel::offer(load, &options, &pages::PAGE) {
            soulshale_plugin::warn!("No page for panels: {e}");
        }
        if let Err(e) = tools::offer(load, options) {
            soulshale_plugin::warn!("No functions for AI agents: {e}");
        }
        let state = Arc::new(Mutex::new(State::Stopped));
        let distance = start.as_ref().map_or(48.0, |s| s.settings.max_distance);
        if let Err(e) = soulshale_plugin::audio::register_provider(
            soulshale_plugin::services::ServicePriority::Normal,
            distance,
            provider::Provider(Arc::clone(&state)),
        ) {
            soulshale_plugin::debug!("No audio for other plugins: {e}");
        }
        Ok(VoicePlugin {
            start: Mutex::new(Some(start)),
            state,
            look: Arc::new(look),
        })
    }

    fn enable(&self, _ctx: &Ctx<'_>) -> Result<()> {
        self.start();
        Ok(())
    }

    fn disable(&self, _ctx: &Ctx<'_>) -> Result<()> {
        // Dropping the voice chat stops its thread.
        let state = std::mem::replace(&mut *self.state(), State::Stopped);
        drop(state);
        Ok(())
    }
}

soulshale_plugin::export_plugin!(concurrent VoicePlugin);

#[cfg(test)]
mod agent;
