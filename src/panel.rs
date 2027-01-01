//! The settings as a page for a panel: `<plugin>:panel`, the agreement
//! <https://github.com/hthoene/SoulKit/blob/main/docs/panel.md> in version 1.0. Nothing is made
//! before somebody asks. This file is the same in every Soulshale plugin that has it; what stands
//! on the page is in `pages.rs`, what a value may be in `options.rs`.

use std::collections::hash_map::DefaultHasher;
use std::collections::{BTreeMap, VecDeque};
use std::hash::{Hash as _, Hasher as _};
use std::sync::{Arc, Mutex, PoisonError};

use soulshale_plugin::calls::{Call, Data};
use soulshale_plugin::prelude::*;
use soulshale_plugin::{Concurrent, data};

use crate::options::{Known, Options};

pub(crate) const NAME: &str = concat!(env!("CARGO_PKG_NAME"), ":panel");
/// 1.0, and the draft 0.2 for panels from before it: the requests are the same.
const VERSIONS: [(u32, u32); 2] = [(1, 0), (0, 2)];
/// The name of the only page.
const PAGE: &str = "settings";
/// So many requests are remembered, so that none is carried out twice.
const REMEMBERED: usize = 64;

/// What the page shows.
#[derive(Debug)]
pub(crate) struct Page {
    pub(crate) title: &'static str,
    pub(crate) help: &'static str,
    pub(crate) sections: &'static [Section],
}

/// Settings that belong together.
#[derive(Debug)]
pub(crate) struct Section {
    /// For ever, and no key of a setting.
    pub(crate) id: &'static str,
    pub(crate) title: &'static str,
    pub(crate) fields: &'static [Field],
}

/// How a setting is shown; its explanation is the comment above it in `config.toml`.
#[derive(Debug)]
pub(crate) struct Field {
    pub(crate) key: &'static str,
    pub(crate) title: &'static str,
    pub(crate) unit: &'static str,
    /// How much power it gives, a word of the agreement. What is `locked` or `private` cannot be
    /// changed here.
    pub(crate) mark: &'static str,
    /// The kind of its block: `field` or one with a special look.
    pub(crate) look: &'static str,
}

impl Field {
    pub(crate) const fn new(key: &'static str, title: &'static str) -> Field {
        Field {
            key,
            title,
            unit: "",
            mark: "normal",
            look: "field",
        }
    }

    fn block(&self, known: &Known, options: &Options) -> Data {
        let here = match self.mark {
            "locked" | "private" => "It can only be changed in config.toml.",
            _ => "",
        };
        let why = known.fixed.as_deref().unwrap_or(here);
        let help = format!("{} {why}", options.comment(self.key));
        let mut block = BTreeMap::from([
            ("kind".to_owned(), self.look.into()),
            ("id".to_owned(), self.key.into()),
            ("path".to_owned(), self.key.into()),
            ("title".to_owned(), self.title.into()),
            ("help".to_owned(), help.trim_end().into()),
            ("shape".to_owned(), known.kind.shape()),
            ("default".to_owned(), known.kind.default()),
            ("counts".to_owned(), "restart".into()),
            ("mark".to_owned(), self.mark.into()),
        ]);
        if !self.unit.is_empty() {
            block.insert("unit".to_owned(), self.unit.into());
        }
        if self.mark == "private" {
            block.insert("needs-to-change".to_owned(), data!(["nobody"]));
        } else if known.fixed.is_some() {
            block.insert("mark".to_owned(), "locked".into());
        }
        Data::Fields(block)
    }

    fn is_locked(&self, known: &Known) -> bool {
        known.fixed.is_some() || ["locked", "private"].contains(&self.mark)
    }
}

/// An answer, or a refusal: then nothing has changed.
type Answer = Result<Data, Data>;

struct Panel {
    page: &'static Page,
    options: Arc<Options>,
    /// The last requests that were carried out: who asked, the id, the answer.
    answers: Mutex<VecDeque<(String, String, Data)>>,
}

/// Offers the page.
pub(crate) fn offer<P: ConcurrentPlugin>(
    load: &mut Load<P, Concurrent>,
    options: &Arc<Options>,
    page: &'static Page,
) -> Result<()> {
    let panel = Arc::new(Panel {
        page,
        options: Arc::clone(options),
        answers: Mutex::default(),
    });
    for version in VERSIONS {
        let mut offer = load
            .offer(NAME, version)
            .open("describe", |_this, _ctx, _call| Ok(describe(page)));
        for function in ["page", "read", "apply", "order"] {
            let panel = Arc::clone(&panel);
            offer = offer
                .restricted(function, move |_this, ctx, call| {
                    Ok(panel.answer(ctx, function, call))
                })
                // Who hears of a change may read at once.
                .nested();
        }
        offer.later_on(Owner::Background).register()?;
    }
    Ok(())
}

/// Tells panels that settings are others now.
pub(crate) fn changed(ctx: &Ctx<'_>, caller: &str, keys: Vec<&str>) {
    let event = data!({
        "page": PAGE,
        "paths": keys,
        "by": data!({ "kind": "plugin", "id": caller }),
    });
    if let Err(e) = ctx.publish(concat!(env!("CARGO_PKG_NAME"), ":panel-changed"), event) {
        soulshale_plugin::debug!("Cannot tell panels of a change: {e}");
    }
}

fn describe(page: &Page) -> Data {
    data!({ "pages": vec![data!({
        "id": PAGE, "title": page.title, "help": page.help, "mark": "normal",
    })] })
}

impl Panel {
    fn answer(&self, ctx: &Ctx<'_>, function: &str, call: &Call<'_>) -> Data {
        let request = call.data();
        let answer = match function {
            "page" => self.page(request),
            "read" => self.read(request),
            "apply" => self.apply(call.caller(), request).map(|(answer, keys)| {
                if !keys.is_empty() {
                    changed(ctx, call.caller(), keys);
                }
                answer
            }),
            _ => self.order(call.caller(), request),
        };
        answer.unwrap_or_else(|refusal| refusal)
    }

    fn page(&self, request: &Data) -> Answer {
        only(request, "", &["page"])?;
        on_page(request)?;
        let mut sections = Vec::new();
        for section in self.page.sections {
            let fields = section.fields.iter();
            let blocks = fields.filter_map(|field| {
                let known = self.options.find(field.key)?;
                Some(field.block(known, &self.options))
            });
            sections.push(data!({
                "kind": "section", "id": section.id, "title": section.title,
                "blocks": blocks.collect::<Vec<_>>(),
            }));
        }
        Ok(data!({ "blocks": sections }))
    }

    fn read(&self, request: &Data) -> Answer {
        only(request, "", &["page", "object", "paths"])?;
        on_page(request)?;
        let paths: Option<Vec<String>> = understood(request, "paths")?;
        // So that the page shows what somebody has written into the file.
        let _reading = self.options.fresh().map_err(|e| closed(&e))?;
        let mut values = BTreeMap::new();
        let mut add = |known: &Known| {
            let next = known.next(&self.options);
            values.insert(known.key.to_owned(), stamped(known, &next));
        };
        if let Some(paths) = paths {
            for path in &paths {
                add(self.find(path).ok_or_else(|| no_value(path))?.1);
            }
        } else {
            let fields = self.page.sections.iter().flat_map(|s| s.fields);
            for field in fields {
                self.options.find(field.key).into_iter().for_each(&mut add);
            }
        }
        Ok(data!({ "values": Data::Fields(values) }))
    }

    /// Changes everything or nothing; the answer, and the settings that were changed.
    fn apply(&self, caller: &str, request: &Data) -> Result<(Data, Vec<&'static str>), Data> {
        only(request, "", &["id", "changes", "asked"])?;
        let id = request_id(request)?;
        let _: Option<bool> = understood(request, "asked")?;
        // Held to the end: the same request can arrive twice at once.
        let mut answers = self.answers.lock().unwrap_or_else(PoisonError::into_inner);
        let same = |(by, old, _): &&(String, String, Data)| by == caller && *old == id;
        if let Some((.., answer)) = answers.iter().find(same) {
            return Ok((answer.clone(), Vec::new()));
        }
        let changes = match request.field("changes") {
            Some(Data::List(changes)) if !changes.is_empty() => changes,
            _ => return Err(not_understood("changes")),
        };
        let changing = self.options.fresh().map_err(|e| closed(&e))?;
        let mut wanted = Wanted::default();
        for (i, change) in changes.iter().enumerate() {
            self.look_at(i, change, &mut wanted)?;
        }
        // All versions count before any value does.
        if !wanted.conflicts.is_empty() {
            let text = "Somebody has changed it meanwhile.";
            return Err(refused_at("conflict", text, wanted.conflicts));
        }
        if !wanted.wrongs.is_empty() {
            let text = match &*wanted.wrongs {
                [one] => one.get("text").unwrap_or_default(),
                _ => "Some values are not allowed.".to_owned(),
            };
            return Err(refused_at("invalid", text, wanted.wrongs));
        }
        let keys: Vec<&str> = wanted.values.keys().copied().collect();
        let saved = (self.options.store(&changing, caller, &wanted.values))
            .map_err(|e| refused("not-saved", format!("config.toml cannot be written: {e}")))?;
        let answer = data!({ "done": wanted.done, "saved": saved });
        answers.truncate(REMEMBERED - 1);
        answers.push_front((caller.to_owned(), id, answer.clone()));
        Ok((answer, keys))
    }

    /// Looks at one change of a request, on top of those before it.
    fn look_at(&self, i: usize, change: &Data, wanted: &mut Wanted) -> Result<(), Data> {
        let place = format!("changes[{i}].");
        only(change, &place, &["page", "object", "set", "unset"])?;
        on_page(change)?;
        let empty = BTreeMap::new();
        let fields = |name: &str| match change.field(name) {
            None => Ok(&empty),
            Some(Data::Fields(fields)) => Ok(fields),
            Some(_) => Err(not_understood(&format!("{place}{name}"))),
        };
        let (set, unset) = (fields("set")?, fields("unset")?);
        let index = i64::try_from(i).unwrap_or(i64::MAX);
        let at = |path: &str| {
            BTreeMap::from([
                ("change".to_owned(), index.into()),
                ("path".to_owned(), path.into()),
            ])
        };
        let (mut values, mut before) = (BTreeMap::new(), BTreeMap::new());
        for path in set.keys().chain(unset.keys()) {
            let (field, known) = (self.find(path)).ok_or_else(|| {
                refused_at("not-found", no_such(path), vec![Data::Fields(at(path))])
            })?;
            let old = (wanted.values.get(known.key).cloned())
                .unwrap_or_else(|| known.next(&self.options));
            let (new, seen) = match (set.get(path), unset.get(path)) {
                (Some(one), _) => {
                    let inside = format!("{place}set.{path}.");
                    only(one, &inside, &["value", "version"])?;
                    let value = one.field("value");
                    let value = value.ok_or_else(|| not_understood(&format!("{inside}value")))?;
                    (Some(value), one.field("version"))
                }
                (None, seen) => (None, seen),
            };
            let Some(Data::Text(seen)) = seen else {
                return Err(not_understood(&format!("{place}{path}.version")));
            };
            let version = version(known, &old);
            if *seen != version {
                let mut at = at(path);
                at.insert("value".to_owned(), old.clone());
                at.insert("version".to_owned(), version.into());
                wanted.conflicts.push(Data::Fields(at));
            }
            let accepted = match new {
                _ if field.is_locked(known) => Err("it cannot be changed here".to_owned()),
                None => Err("it always has a value".to_owned()),
                Some(new) => (known.kind.accept(new))
                    .ok_or_else(|| format!("it has to be {}", known.kind.limits())),
            };
            match accepted {
                Ok(new) => {
                    values.insert(path.clone(), stamped(known, &new));
                    before.insert(path.clone(), old);
                    wanted.values.insert(known.key, new);
                }
                Err(why) => {
                    let mut at = at(path);
                    at.insert("text".to_owned(), format!("{}: {why}.", field.title).into());
                    wanted.wrongs.push(Data::Fields(at));
                }
            }
        }
        wanted.done.push(data!({
            "page": PAGE, "values": Data::Fields(values), "before": Data::Fields(before),
        }));
        Ok(())
    }

    /// What became of a request.
    fn order(&self, caller: &str, request: &Data) -> Answer {
        only(request, "", &["id", "cancel"])?;
        let id = request_id(request)?;
        let _: Option<bool> = understood(request, "cancel")?;
        let answers = self.answers.lock().unwrap_or_else(PoisonError::into_inner);
        let found = answers
            .iter()
            .find(|(by, old, _)| by == caller && *old == id);
        let Some((.., answer)) = found else {
            return Err(refused("not-found", "There is no such request."));
        };
        let is_saved = answer.get("saved").unwrap_or(false);
        let end = if is_saved { "done" } else { "unsaved" };
        Ok(data!({ "end": end, "answer": answer.clone() }))
    }

    fn find(&self, path: &str) -> Option<(&'static Field, &Known)> {
        let mut fields = self.page.sections.iter().flat_map(|s| s.fields);
        let field = fields.find(|field| field.key == path)?;
        Some((field, self.options.find(path)?))
    }
}

/// What the changes of a request come to.
#[derive(Default)]
struct Wanted {
    values: BTreeMap<&'static str, Data>,
    done: Vec<Data>,
    conflicts: Vec<Data>,
    wrongs: Vec<Data>,
}

/// A value as `read` answers it, when `config.toml` has `next`.
fn stamped(known: &Known, next: &Data) -> Data {
    let version = version(known, next);
    if *next == known.now {
        return data!({ "value": next.clone(), "version": version });
    }
    data!({
        "value": known.now.clone(), "stored": next.clone(), "counts": "restart",
        "version": version,
    })
}

/// Made of what is in force and what the file has, so an edit by hand gives another one.
fn version(known: &Known, next: &Data) -> String {
    let mut hasher = DefaultHasher::new();
    format!("{:?} {next:?}", known.now).hash(&mut hasher);
    format!("{:016x}", hasher.finish())
}

fn refused(word: &str, text: impl Into<String>) -> Data {
    data!({ "refused": word, "text": text.into() })
}

fn refused_at(word: &str, text: impl Into<String>, at: Vec<Data>) -> Data {
    data!({ "refused": word, "text": text.into(), "at": at })
}

fn not_understood(field: &str) -> Data {
    let text = format!("{field} is unknown here or cannot be read.");
    data!({ "refused": "not-understood", "text": text, "field": field })
}

fn closed(e: &Error) -> Data {
    refused("closed", format!("config.toml cannot be read: {e}"))
}

fn no_such(path: &str) -> String {
    format!("There is no setting {path:?}.")
}

fn no_value(path: &str) -> Data {
    refused("not-found", no_such(path))
}

/// Refuses every field that is not known; what begins with `_` in a request is a hint.
fn only(data: &Data, place: &str, known: &[&str]) -> Result<(), Data> {
    let fields = match data {
        Data::Fields(fields) => fields,
        Data::Null if place.is_empty() => return Ok(()),
        _ => return Err(not_understood(place.trim_end_matches('.'))),
    };
    let is_hint = |name: &str| place.is_empty() && name.starts_with('_');
    match fields
        .keys()
        .find(|n| !known.contains(&n.as_str()) && !is_hint(n))
    {
        Some(name) => Err(not_understood(&format!("{place}{name}"))),
        None => Ok(()),
    }
}

/// A field that may be missing.
fn understood<T: soulshale_plugin::calls::FromData>(
    data: &Data,
    name: &str,
) -> Result<Option<T>, Data> {
    data.get(name).map_err(|_| not_understood(name))
}

fn request_id(request: &Data) -> Result<String, Data> {
    let id: Option<String> = understood(request, "id")?;
    id.filter(|id| (1..=64).contains(&id.chars().count()))
        .ok_or_else(|| not_understood("id"))
}

/// Whether the request is about the page there is, which has no objects.
fn on_page(data: &Data) -> Result<(), Data> {
    let page: Option<String> = understood(data, "page")?;
    match page.as_deref() {
        None => Err(not_understood("page")),
        Some(PAGE) if data.field("object").is_none() => Ok(()),
        Some(PAGE) => Err(refused("not-found", "The settings are no object.")),
        Some(page) => Err(refused("not-found", format!("There is no page {page:?}."))),
    }
}
