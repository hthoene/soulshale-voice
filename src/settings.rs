//! The plugin's `config.toml` and the server settings the voice chat depends on (the game
//! port and address, Bedrock's UDP port, the tunnel), resolved into [`VoiceSettings`].
//!
//! An environment variable `SOULSHALE_VOICE__<KEY>` (`SOULSHALE_VOICE__PORT`; hosting panels
//! set them, as for the built-in voice chat before) wins over the key of `config.toml`.

use std::path::Path;

use soulshale_plugin::Config;

use crate::chat::Look;
use crate::options::{Options, env};
use crate::voice::{VoiceSettings, bind_address, codec_id};

/// What the voice chat starts with, or why it stays off.
pub(crate) type Resolved = Result<Start, String>;

/// A voice chat ready to start.
#[derive(Clone, Debug)]
pub(crate) struct Start {
    pub(crate) settings: VoiceSettings,
    /// `port` as configured (-1 = the game port), for the messages.
    pub(crate) port: i64,
    /// The tunnel carries the game connection and no `host` is set: the log says how players
    /// of the tunnel reach the voice chat.
    pub(crate) tunnel_without_host: bool,
}

/// The Opus modes `codec` may name.
const CODECS: [&str; 3] = ["voip", "audio", "restricted-lowdelay"];

/// `port` (-1 = the game port), else the default (with a warning).
fn port(config: Config) -> i64 {
    const DEFAULT: i64 = 24454;
    let value = match env("port") {
        Some(v) => v.parse().ok(),
        None => config.int("port").ok(),
    };
    match value {
        Some(v) if (-1..=65535).contains(&v) => v,
        Some(_) => {
            soulshale_plugin::warn!("port is not within -1 to 65535, using {DEFAULT}");
            DEFAULT
        }
        None => DEFAULT,
    }
}

/// A text of the configuration, else `default`.
fn text(config: Config, key: &str, default: &str) -> String {
    env(key).unwrap_or_else(|| config.string_or(key, default))
}

/// A `soulshale.toml` rule as TOML text (`""` when it cannot be read).
fn rule(name: &str) -> String {
    soulshale_plugin::server_rule(name).unwrap_or_default()
}

/// `server-port` and `server-ip` as the server runs with them: its environment override
/// (`SOULSHALE_SERVER_PORT`, `SOULSHALE_SERVER_IP`, set by hosting panels) or
/// `server.properties` of the server folder.
fn game_address(server_dir: Option<&Path>) -> (u16, String) {
    let file = server_dir
        .and_then(|d| std::fs::read_to_string(d.join("server.properties")).ok())
        .unwrap_or_default();
    let property = |key: &str, env: &str| {
        std::env::var(env).ok().or_else(|| {
            file.lines().find_map(|l| {
                let (k, v) = l.split_once('=')?;
                (k.trim() == key).then(|| v.trim().to_owned())
            })
        })
    };
    let port = property("server-port", "SOULSHALE_SERVER_PORT")
        .and_then(|p| p.parse().ok())
        .unwrap_or(25565);
    let ip = property("server-ip", "SOULSHALE_SERVER_IP").unwrap_or_default();
    (port, ip)
}

/// The id Plasmo clients keep this server's settings under: kept in `plasmo-server-id` of the
/// plugin's folder, made on the first start.
fn plasmo_server_id(data_dir: Option<&Path>) -> u128 {
    let file = data_dir.map(|d| d.join("plasmo-server-id"));
    let kept = file
        .as_deref()
        .and_then(|f| std::fs::read_to_string(f).ok())
        .and_then(|t| u128::from_str_radix(&t.trim().replace('-', ""), 16).ok());
    if let Some(id) = kept {
        return id;
    }
    let mut b: [u8; 16] = crate::voice::rand_bytes().unwrap_or_default();
    if let Some(v) = b.get_mut(6) {
        *v = (*v & 0x0F) | 0x40;
    }
    if let Some(v) = b.get_mut(8) {
        *v = (*v & 0x3F) | 0x80;
    }
    let id = u128::from_be_bytes(b);
    if let Some(f) = file {
        let h = format!("{id:032x}");
        let text = format!(
            "{}-{}-{}-{}-{}\n",
            &h[..8],
            &h[8..12],
            &h[12..16],
            &h[16..20],
            &h[20..]
        );
        if let Err(e) = std::fs::write(&f, text) {
            soulshale_plugin::warn!("cannot write {}: {e}", f.display());
        }
    }
    id
}

/// Resolves the configuration; `server_dir` is the server folder (`plugins/<id>/../..`),
/// `data_dir` the plugin's folder. What a tool may change is read through `options`: not the
/// addresses and the port, which have to fit the network of the server.
pub(crate) fn resolve(
    config: Config,
    options: &mut Options,
    server_dir: Option<&Path>,
    data_dir: Option<&Path>,
) -> Resolved {
    let max_distance = options.number("max-distance", (1.0, 1000.0), 48.0);
    let whisper_distance = options.number("whisper-distance", (1.0, 1000.0), 24.0);
    let groups = options.switch("groups", true);
    let codec = codec_id(&options.word("codec", &CODECS, "voip")).unwrap_or(0);
    let mtu = options.whole("mtu", (256, 10_000), 1024);
    let keep_alive = options.whole("keep-alive", (1000, 10_000), 1000);
    let allow_recording = options.switch("allow-recording", true);
    let spectator_interaction = options.switch("spectator-interaction", false);
    let plasmo = options.switch("plasmo", true);
    let configured = port(config);
    let (game_port, server_ip) = game_address(server_dir);
    let port = u16::try_from(configured).unwrap_or(game_port);
    let bedrock_port = rule("bedrock.port").parse::<i64>().ok();
    if rule("bedrock.enabled") == "true" && bedrock_port == Some(i64::from(port)) {
        return Err(format!(
            "port ({configured}) and bedrock.port are both UDP port {port}, which only one of \
             them can use, so the voice chat stays off. Give the voice chat a port of its own \
             (port in plugins/soulshale-voice/config.toml; on a hosting panel the port of a \
             second allocation) or move Bedrock (bedrock.port)"
        ));
    }
    let bind_text = text(config, "bind-address", "");
    let Some(bind) = bind_address(&bind_text, &server_ip, port) else {
        return Err("bind-address is no IP address".to_owned());
    };
    let host = text(config, "host", "").trim().to_owned();
    let tunnel_without_host = rule("tunnel.enabled") == "true" && host.is_empty();
    let settings = VoiceSettings {
        bind,
        announced_port: if configured < 0 { -1 } else { 0 },
        host,
        max_distance,
        whisper_distance,
        groups,
        codec,
        mtu: i32::try_from(mtu).unwrap_or(1024),
        keep_alive_ms: u32::try_from(keep_alive).unwrap_or(1000),
        allow_recording,
        spectator_interaction,
        plasmo,
        plasmo_server_id: 0,
    };
    let settings = VoiceSettings {
        plasmo_server_id: if settings.plasmo {
            plasmo_server_id(data_dir)
        } else {
            0
        },
        ..settings
    };
    Ok(Start {
        settings,
        port: configured,
        tunnel_without_host,
    })
}

/// `[chat]`: the name in front of the plugin's messages and their colours.
pub(crate) fn look(config: Config) -> Look {
    let d = Look::default();
    let color = |key: &str, default: String| {
        let given = text(config, key, &default).to_ascii_lowercase();
        if is_color(&given) {
            return given;
        }
        soulshale_plugin::warn!("{key} is no colour, using {default}");
        default
    };
    Look {
        name: text(config, "chat.name", &d.name),
        accent: color("chat.accent", d.accent),
        marks: color("chat.marks", d.marks),
        text: color("chat.text", d.text),
        values: color("chat.values", d.values),
        errors: color("chat.errors", d.errors),
    }
}

/// A colour name of the game or `#rrggbb`.
fn is_color(text: &str) -> bool {
    const NAMES: [&str; 16] = [
        "black",
        "dark_blue",
        "dark_green",
        "dark_aqua",
        "dark_red",
        "dark_purple",
        "gold",
        "gray",
        "dark_gray",
        "blue",
        "green",
        "aqua",
        "red",
        "light_purple",
        "yellow",
        "white",
    ];
    NAMES.contains(&text)
        || text
            .strip_prefix('#')
            .is_some_and(|hex| hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit()))
}
