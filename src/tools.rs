//! Functions for plugins that connect AI agents: `soulshale-voice:tools`. They tell no address and
//! not who is in a group with whom.

use std::sync::Arc;

use soulshale_plugin::calls::Data;
use soulshale_plugin::calls::tools::{Bound, Reply, Tool};
use soulshale_plugin::prelude::*;
use soulshale_plugin::{Concurrent, data};

use crate::options::Options;
use crate::voice::VoiceStatus;
use crate::{State, VoicePlugin};

/// Offers them.
pub(crate) fn offer(load: &mut Load<VoicePlugin, Concurrent>, options: Options) -> Result<()> {
    let options = Arc::new(options);
    let read = Arc::clone(&options);
    let schema = options.schema(include_str!("../config.toml"));
    load.offer_tools()
        .guide(
            "The plugin lets players with the Simple Voice Chat or Plasmo Voice mod talk to the \
             players near them. Changed settings count after a restart of the server. The port \
             and the addresses can only be changed in config.toml.",
        )
        .tool(
            Tool::read(
                "get_status",
                "Tells whether the voice chat runs, on which UDP port, how many players use it, \
                 and for each player with a voice chat mod whether the voice connection works. \
                 Use it when a player hears nothing.",
            )
            // As `/voice`, which is for operators.
            .private(),
            |this, _ctx, _call| Ok(Reply::done(status(&this.state()))),
        )
        .tool(
            Tool::read(
                "get_settings",
                "Tells the settings of the voice chat in force, and under after_restart those \
                 that will be different after a restart. Distances are in blocks.",
            ),
            move |_this, _ctx, _call| Ok(Reply::done(read.list())),
        )
        .tool(
            Tool::change(
                "change_settings",
                "Changes settings of the voice chat in config.toml, such as how far players are \
                 heard. They count after a restart of the server. Name only the settings to \
                 change. Answers the old and the new values.",
            )
            .undo()
            // It changes no blocks.
            .heeds([Bound::Blocks])
            .input(schema),
            move |_this, _ctx, call| options.change(call.caller(), call.data()),
        )
        .later_on(Owner::Background)
        .register()?;
    Ok(())
}

/// What `/voice` shows, without the groups of the players.
fn status(state: &State) -> Data {
    match state {
        State::Running(voice) => running(&voice.status()),
        // The reason names an address.
        State::Off(_) => data!({
            "running": false, "why": "It could not start. The log of the server says why.",
        }),
        State::Stopped => data!({ "running": false }),
    }
}

fn running(s: &VoiceStatus) -> Data {
    let count = |n: usize| i64::try_from(n).unwrap_or(i64::MAX);
    let total = |n: u64| i64::try_from(n).unwrap_or(i64::MAX);
    let players = s.players.iter().filter(|p| p.has_mod).map(|p| {
        data!({
            "name": &p.name,
            "mod": if p.plasmo { "Plasmo Voice" } else { "Simple Voice Chat" },
            "connected": p.connected,
            "turned_off": p.disabled,
        })
    });
    data!({
        "running": true,
        "udp_port": s.port,
        "online": count(s.players.len()),
        "with_mod": count(s.with_mod()),
        "connected": count(s.connected()),
        "groups": total(s.groups),
        "packets_in": total(s.packets_in),
        "packets_out": total(s.packets_out),
        "bytes_sent": total(s.bytes_out),
        "players": players.collect::<Vec<_>>(),
    })
}
