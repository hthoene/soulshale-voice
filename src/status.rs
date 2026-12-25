//! `/voice [status]`: whether the voice chat runs, on which port, and who has the mod, who is
//! connected, muted or in which group.

use crate::State;
use crate::chat::Line;
use crate::voice::VoiceStatus;

fn field(name: &str) -> Line {
    Line::default().text(format!("{name}: "))
}

/// The lines `/voice status` shows.
pub(crate) fn lines(state: &State) -> Vec<Line> {
    let mut lines = vec![Line::default().value("Status")];
    match state {
        State::Running(voice) => lines.extend(running(&voice.status())),
        State::Off(why) => {
            lines.push(field("State").error("not running"));
            lines.push(Line::default().text(why));
        }
        State::Stopped => lines.push(field("State").value("off")),
    }
    lines
}

/// The lines of a running voice chat.
fn running(s: &VoiceStatus) -> Vec<Line> {
    let with_mod = s.players.iter().filter(|p| p.has_mod).count();
    let connected = s.players.iter().filter(|p| p.connected).count();
    let mut lines = vec![
        field("State")
            .value("on")
            .dot()
            .text("UDP port ")
            .value(s.port.to_string()),
        field("Players")
            .value(connected.to_string())
            .text(" connected")
            .dot()
            .value(with_mod.to_string())
            .text(" with the mod")
            .dot()
            .value(s.players.len().to_string())
            .text(" online"),
        field("Traffic")
            .value(s.packets_in.to_string())
            .text(" packets in")
            .dot()
            .value(s.packets_out.to_string())
            .text(" packets out")
            .dot()
            .value(format!("{:.1} MB", mega(s.bytes_out)))
            .text(" sent")
            .dot()
            .value(s.groups.to_string())
            .text(if s.groups == 1 { " group" } else { " groups" }),
    ];
    if with_mod == 0 {
        lines.push(Line::default().text(
            "Nobody has a voice chat mod yet. Simple Voice Chat 2.6 and Plasmo Voice 2.x work.",
        ));
    }
    for p in s.players.iter().filter(|p| p.has_mod) {
        let line = Line::default().value(&p.name).dot();
        let line = match (p.connected, p.disabled) {
            (true, false) => line.text("connected"),
            (true, true) => line.text("voice off"),
            (false, _) => line.error("not connected"),
        };
        let mut line = line.dot().text(if p.plasmo {
            "Plasmo Voice"
        } else {
            "Simple Voice Chat"
        });
        if let Some(group) = &p.group {
            line = line.dot().text("group ").value(group);
        }
        lines.push(line);
    }
    lines
}

#[allow(
    clippy::cast_precision_loss,
    clippy::as_conversions,
    reason = "a byte count shown with one decimal"
)]
fn mega(bytes: u64) -> f64 {
    bytes as f64 / 1_000_000.0
}
