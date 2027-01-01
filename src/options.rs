//! The settings other plugins may read and change, for AI agents (`tools.rs`) and for a panel
//! (`panel.rs`): what `load` reads through [`Options`] is noted with its limits, and a change is
//! checked against the same limits and written to `config.toml`. As a change by hand, it counts
//! after a restart.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs::{File, OpenOptions};
use std::sync::{Mutex, MutexGuard, PoisonError};

use soulshale_plugin::calls::Data;
use soulshale_plugin::calls::tools::Reply;
use soulshale_plugin::{Config, Ctx, Result, data, data_dir, raw};

/// What a setting may be, and what it is when `config.toml` says nothing valid.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Kind {
    Switch {
        default: bool,
    },
    Whole {
        min: i64,
        max: i64,
        default: i64,
    },
    Number {
        min: f64,
        max: f64,
        default: f64,
    },
    Word {
        of: &'static [&'static str],
        default: &'static str,
    },
    /// A name of a colour or `#rrggbb`.
    Color {
        default: &'static str,
    },
    /// A tool never sets one.
    Text {
        max: usize,
        default: &'static str,
    },
}

impl Kind {
    /// What `config.toml` or the environment says; `Err` when it is not allowed.
    fn read(self, config: Config, key: &str) -> Result<Data, &'static str> {
        let env = env(key);
        let found = match self {
            Kind::Switch { .. } => match env.as_deref() {
                Some("true") => Some(Data::Bool(true)),
                Some("false") => Some(Data::Bool(false)),
                _ => config.bool(key).ok().map(Data::Bool),
            },
            Kind::Whole { .. } => match env {
                Some(v) => v.parse().ok().map(Data::Int),
                None => config.int(key).ok().map(Data::Int),
            },
            Kind::Number { .. } => match env {
                Some(v) => v.parse().ok().map(Data::Float),
                None => config.float(key).ok().map(Data::Float),
            },
            Kind::Word { .. } => env
                .or_else(|| config.string(key).ok())
                .map(|v| Data::Text(v.trim().to_ascii_lowercase().replace('_', "-"))),
            Kind::Color { .. } | Kind::Text { .. } => {
                env.or_else(|| config.string(key).ok()).map(Data::Text)
            }
        };
        match found {
            None => Ok(self.default()),
            // The limit is only for changes by others.
            Some(text) if matches!(self, Kind::Text { .. }) => Ok(text),
            Some(value) => self.accept(&value).ok_or("not allowed"),
        }
    }

    pub(crate) fn default(self) -> Data {
        match self {
            Kind::Switch { default } => default.into(),
            Kind::Whole { default, .. } => default.into(),
            Kind::Number { default, .. } => default.into(),
            Kind::Word { default, .. } | Kind::Color { default } | Kind::Text { default, .. } => {
                default.into()
            }
        }
    }

    /// `value` when the setting may be that.
    pub(crate) fn accept(self, value: &Data) -> Option<Data> {
        match (self, value) {
            (Kind::Switch { .. }, Data::Bool(v)) => Some((*v).into()),
            (Kind::Whole { min, max, .. }, Data::Int(v)) => {
                (min..=max).contains(v).then(|| (*v).into())
            }
            (Kind::Number { min, max, .. }, Data::Int(_) | Data::Float(_)) => {
                let v = value.to::<f64>().ok()?;
                (min..=max).contains(&v).then(|| v.into())
            }
            (Kind::Word { of, .. }, Data::Text(v)) => {
                of.contains(&v.as_str()).then(|| v.as_str().into())
            }
            (Kind::Color { .. }, Data::Text(v)) => {
                let color = v.to_ascii_lowercase();
                is_color(&color).then(|| color.into())
            }
            (Kind::Text { max, .. }, Data::Text(v)) => {
                let fits = v.chars().count() <= max && !v.contains(char::is_control);
                fits.then(|| v.as_str().into())
            }
            _ => None,
        }
    }

    /// What it has to be, in words.
    pub(crate) fn limits(self) -> String {
        match self {
            Kind::Switch { .. } => "true or false".to_owned(),
            Kind::Whole { min, max, .. } => format!("a whole number from {min} to {max}"),
            Kind::Number { min, max, .. } => format!("a number from {min} to {max}"),
            Kind::Word { of, .. } => format!("one of {}", of.join(", ")),
            Kind::Color { .. } => "a name of a colour or #rrggbb".to_owned(),
            Kind::Text { max, .. } => format!("a text of one line with at most {max} letters"),
        }
    }

    /// What it may be, in the words of a panel.
    pub(crate) fn shape(self) -> Data {
        match self {
            Kind::Switch { .. } => data!({ "kind": "yes-no" }),
            Kind::Whole { min, max, .. } => data!({ "kind": "whole", "from": min, "to": max }),
            Kind::Number { min, max, .. } => data!({ "kind": "decimal", "from": min, "to": max }),
            Kind::Word { of, .. } => {
                let words = of.iter().map(|word| data!({ "value": *word }));
                data!({ "kind": "word", "words": words.collect::<Vec<_>>() })
            }
            Kind::Color { .. } => data!({ "kind": "color" }),
            Kind::Text { max, .. } => data!({
                "kind": "text", "most": i64::try_from(max).unwrap_or(i64::MAX),
            }),
        }
    }

    /// The JSON Schema of it.
    fn schema(self, text: String) -> Data {
        match self {
            Kind::Switch { .. } => data!({ "type": "boolean", "description": text }),
            Kind::Whole { min, max, .. } => data!({
                "type": "integer", "minimum": min, "maximum": max, "description": text,
            }),
            Kind::Number { min, max, .. } => data!({
                "type": "number", "minimum": min, "maximum": max, "description": text,
            }),
            Kind::Word { of, .. } => data!({
                "type": "string", "enum": of.to_vec(), "description": text,
            }),
            Kind::Color { .. } | Kind::Text { .. } => data!({
                "type": "string", "description": text,
            }),
        }
    }
}

/// A setting that was read.
#[derive(Debug)]
pub(crate) struct Known {
    pub(crate) key: &'static str,
    pub(crate) kind: Kind,
    /// What the plugin runs with.
    pub(crate) now: Data,
    /// Why nobody can change it in `config.toml`.
    pub(crate) fixed: Option<String>,
}

impl Known {
    /// What the plugin runs with after a restart.
    pub(crate) fn next(&self, options: &Options) -> Data {
        (self.kind.read(options.config, self.key)).unwrap_or_else(|_| self.kind.default())
    }
}

/// The settings read so far.
#[derive(Debug)]
pub(crate) struct Options {
    config: Config,
    /// The default `config.toml`.
    defaults: &'static str,
    known: Vec<Known>,
    /// So many of them, from the first on, AI agents may see and change.
    for_tools: usize,
    /// Held while `config.toml` is read again and changed.
    changing: Mutex<()>,
}

impl Options {
    pub(crate) fn new(config: Config, defaults: &'static str) -> Options {
        Options {
            config,
            defaults,
            known: Vec::new(),
            for_tools: usize::MAX,
            changing: Mutex::new(()),
        }
    }

    /// Reads and notes a setting; one that is not allowed counts as the default, with a warning.
    fn read(&mut self, key: &'static str, kind: Kind) -> Data {
        let now = kind.read(self.config, key).unwrap_or_else(|_| {
            soulshale_plugin::warn!("{key} is not {}, using the default", kind.limits());
            kind.default()
        });
        self.known.push(Known {
            key,
            kind,
            now: now.clone(),
            fixed: env(key).map(|_| {
                let name = env_name(key);
                format!("The environment variable {name} sets it and wins over config.toml.")
            }),
        });
        now
    }

    pub(crate) fn switch(&mut self, key: &'static str, default: bool) -> bool {
        self.read(key, Kind::Switch { default })
            .to()
            .unwrap_or(default)
    }

    /// A whole number within `min..=max`.
    pub(crate) fn whole(&mut self, key: &'static str, (min, max): (i64, i64), default: i64) -> i64 {
        self.read(key, Kind::Whole { min, max, default })
            .to()
            .unwrap_or(default)
    }

    /// A number within `min..=max`.
    pub(crate) fn number(
        &mut self,
        key: &'static str,
        (min, max): (f64, f64),
        default: f64,
    ) -> f64 {
        self.read(key, Kind::Number { min, max, default })
            .to()
            .unwrap_or(default)
    }

    /// One word of a list.
    pub(crate) fn word(
        &mut self,
        key: &'static str,
        of: &'static [&'static str],
        default: &'static str,
    ) -> String {
        self.read(key, Kind::Word { of, default })
            .to()
            .unwrap_or_else(|_| default.to_owned())
    }

    /// A colour, in small letters.
    pub(crate) fn color(&mut self, key: &'static str, default: &'static str) -> String {
        self.read(key, Kind::Color { default })
            .to()
            .unwrap_or_else(|_| default.to_owned())
    }

    /// A text; a panel may set one of at most `max` letters.
    pub(crate) fn text(&mut self, key: &'static str, max: usize, default: &'static str) -> String {
        self.read(key, Kind::Text { max, default })
            .to()
            .unwrap_or_else(|_| default.to_owned())
    }

    /// What is read from here on is not for AI agents.
    pub(crate) fn end_of_tools(&mut self) {
        self.for_tools = self.known.len();
    }

    /// The settings for AI agents.
    fn tools(&self) -> &[Known] {
        self.known.get(..self.for_tools).unwrap_or(&self.known)
    }

    pub(crate) fn find(&self, key: &str) -> Option<&Known> {
        self.known.iter().find(|known| known.key == key)
    }

    /// The JSON Schema of a change: every setting with its explanation.
    pub(crate) fn schema(&self) -> Data {
        let all = self.tools().iter().map(|known| {
            let text = self.comment(known.key);
            (known.key.to_owned(), known.kind.schema(text))
        });
        data!({ "type": "object", "properties": Data::Fields(all.collect()) })
    }

    /// The settings in force, and those that are different after a restart.
    pub(crate) fn list(&self) -> Data {
        let mut settings = BTreeMap::new();
        let mut waiting = BTreeMap::new();
        for known in self.tools() {
            settings.insert(known.key.to_owned(), known.now.clone());
            let next = known.next(self);
            if next != known.now {
                waiting.insert(known.key.to_owned(), next);
            }
        }
        data!({ "settings": Data::Fields(settings), "after_restart": Data::Fields(waiting) })
    }

    /// Reads `config.toml` again, so that a change somebody has made by hand is seen. Nobody else
    /// changes it until the guard is gone.
    pub(crate) fn fresh(&self) -> Result<MutexGuard<'_, ()>> {
        let guard = self.changing.lock().unwrap_or_else(PoisonError::into_inner);
        raw::data::config_load(self.defaults)?;
        Ok(guard)
    }

    /// Writes these settings to `config.toml`, all or none. Whether they are on the disk for sure,
    /// also after a loss of power. `caller` is the plugin that asks.
    pub(crate) fn store(
        &self,
        _changing: &MutexGuard<'_, ()>,
        caller: &str,
        changes: &BTreeMap<&'static str, Data>,
    ) -> Result<bool> {
        if changes.is_empty() {
            return Ok(true);
        }
        let set = |key: &str, value: &Data| self.config.set(key, &toml(value));
        let known = self.known.iter().filter(|k| changes.contains_key(k.key));
        let old: Vec<_> = known.map(|known| (known.key, known.next(self))).collect();
        let saved = (changes.iter())
            .try_for_each(|(key, new)| set(key, new))
            .and_then(|()| self.config.save());
        if let Err(e) = saved {
            // A later change must not write these, too.
            for (key, old) in &old {
                let _ = set(key, old);
            }
            return Err(e);
        }
        let keys: Vec<&str> = changes.keys().copied().collect();
        soulshale_plugin::info!(
            "{caller} changed {} in config.toml, which counts after a restart",
            keys.join(", ")
        );
        Ok(synced())
    }

    /// Writes the settings of `request` to `config.toml`: all of them, or none when one is not
    /// allowed. `caller` is the plugin that asks.
    pub(crate) fn change(&self, ctx: &Ctx<'_>, caller: &str, request: &Data) -> Result<Reply> {
        let empty = BTreeMap::new();
        let wanted = match request {
            Data::Fields(fields) => fields,
            _ => &empty,
        };
        let changing = self.fresh()?;
        let (mut changes, mut changed) = (BTreeMap::new(), BTreeMap::new());
        for (key, value) in wanted.iter().filter(|(_, value)| **value != Data::Null) {
            let Some(known) = self.tools().iter().find(|known| known.key == key) else {
                let text = format!("There is no setting {key:?} that can be changed here.");
                return Ok(Reply::refused("not-found", text));
            };
            if let Some(why) = &known.fixed {
                return Ok(Reply::refused("environment", format!("{key}: {why}")));
            }
            let Some(new) = known.kind.accept(value) else {
                let text = format!("{key} has to be {}.", known.kind.limits());
                return Ok(Reply::refused("limit", text));
            };
            let one = data!({ "old": known.next(self), "new": new.clone() });
            changed.insert(key.clone(), one);
            changes.insert(known.key, new);
        }
        if changes.is_empty() {
            return Ok(Reply::refused("nothing", "Name at least one setting."));
        }
        self.store(&changing, caller, &changes)?;
        drop(changing);
        crate::panel::changed(ctx, caller, changes.into_keys().collect());
        Ok(Reply::done(data!({
            "changed": Data::Fields(changed), "restart_needed": true,
        })))
    }

    /// The comment above `key` in the default `config.toml`, as one line.
    pub(crate) fn comment(&self, key: &str) -> String {
        comment(self.defaults, key)
    }
}

/// Waits until `config.toml` is on the disk.
fn synced() -> bool {
    let Ok(folder) = data_dir() else {
        return false;
    };
    // Windows syncs only what is open for writing.
    let file =
        (OpenOptions::new().read(true).write(cfg!(windows))).open(folder.join("config.toml"));
    let is_synced = file.and_then(|file| file.sync_all()).is_ok();
    // The new name of the file; not every file system can do it.
    if cfg!(unix) {
        let _ = File::open(folder).and_then(|folder| folder.sync_all());
    }
    is_synced
}

/// The comment above `key` (`chat.name` in the table `[chat]`) in a `config.toml`, as one line.
fn comment(defaults: &str, key: &str) -> String {
    let mut lines = Vec::new();
    let mut table = String::new();
    for line in defaults.lines() {
        if let Some(text) = line.strip_prefix('#') {
            lines.push(text.trim());
            continue;
        }
        if let Some(name) = line.strip_prefix('[') {
            table = name.replace(']', ".");
        } else if let Some((k, _)) = line.split_once('=')
            && key.strip_prefix(&*table) == Some(k.trim())
        {
            break;
        }
        lines.clear();
    }
    lines.join(" ")
}

/// The environment variable of a key (`max-distance`: `SOULSHALE_VOICE__MAX_DISTANCE`).
fn env_name(key: &str) -> String {
    format!(
        "SOULSHALE_VOICE__{}",
        key.to_ascii_uppercase()
            .replace('-', "_")
            .replace('.', "__")
    )
}

/// What the environment says about a key.
fn env(key: &str) -> Option<String> {
    (std::env::var(env_name(key)).ok()).map(|v| v.trim().to_owned())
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

/// A value of a setting in TOML.
fn toml(value: &Data) -> String {
    match value {
        Data::Bool(v) => v.to_string(),
        Data::Int(v) => v.to_string(),
        Data::Float(v) => format!("{v:?}"),
        Data::Text(v) => quoted(v),
        _ => String::new(),
    }
}

/// `text` as a TOML string of one line.
fn quoted(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '"' | '\\' => out.extend(['\\', c]),
            c if c.is_control() => {
                let _ = write!(out, "\\u{:04X}", u32::from(c));
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}
