//! `--prompts` (1.x core/promptstore.py): saved prompts and personas of the Chat tab, in
//! `library/` inside the unlocked encrypted folder (vaultmount.rs) and nowhere else:
//! `prompt-<id>.txt`, `persona-<id>.txt`, `personas.json` (model name to persona id).
//!
//! - New text is typed into a text box whose stdout is a new `O_EXCL` file in the library,
//!   so it never passes through argv, a pipe or this helper's memory before it is stored.
//!   The vault lock is free while the box is open and taken again afterwards.
//! - The text box is `kdialog` in Plasma mode and `hearthwire-askpass` in app mode, there
//!   only at its fixed path and while only root could have put it there.
//! - Only `list` replies with text, and only on stdout; every other reply is a code or an id.
//! - A stop signal closes the box and removes its file (`Fail::Stopped` goes up).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use hw_core::dirops::{self, How, Meta};
use hw_core::storage::{Access, PrivateDir};
use hw_core::tool::{self, Call, Done};

use crate::base::{self, Env, Fail, OS_ERROR, Res, Sys, os, plain_int, refuse, reply};
use crate::frontend::{self, ASKPASS_PATH, MAX_INT_ARGUMENT, Mode, trusted_program};
use crate::json::{self, J, Repeats};
use crate::vaultmount::{self, Places, Verified};

const LIBRARY_DIR: &str = "library";
const PERSONAS_FILE: &str = "personas.json";
const MAX_ITEMS: usize = 100;
const MAX_PERSONA_MODELS: usize = 200;
const MAX_PERSONAS_BYTES: u64 = 65_536;
const TITLE: &str = "Hearthwire";
/// The text box's exit code for Cancel, Escape or its window closed.
const CANCELLED: i32 = 1;

const ERRORS: [&str; 10] = [
    "locked",
    "not-verified",
    "cancelled",
    "too-long",
    "not-text",
    "full",
    "absent",
    "busy",
    "missing-tool",
    "os-error",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Prompt,
    Persona,
}

impl Kind {
    pub fn parse(text: &str) -> Option<Self> {
        [Self::Prompt, Self::Persona]
            .into_iter()
            .find(|k| k.word() == text)
    }
    fn word(self) -> &'static str {
        match self {
            Self::Prompt => "prompt",
            Self::Persona => "persona",
        }
    }
    fn max_chars(self) -> usize {
        match self {
            Self::Prompt => 32_000,
            Self::Persona => 8000,
        }
    }
    /// Four bytes a character, and the newline the text box adds.
    fn max_bytes(self) -> u64 {
        self.max_chars() as u64 * 4 + 1
    }
    fn label(self) -> &'static str {
        match self {
            Self::Prompt => "Type or paste the prompt to save in the Hearthwire library.",
            Self::Persona => {
                "Type or paste the personality (system prompt) to save in the Hearthwire library."
            }
        }
    }
    fn file(self, id: u64) -> String {
        format!("{}-{id}.txt", self.word())
    }
}

/// An Ollama model's name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Model(String);

impl Model {
    pub fn parse(name: &str) -> Option<Self> {
        let known = |b: u8| b.is_ascii_alphanumeric() || b"._:/+-".contains(&b);
        let good = (1..=200).contains(&name.len()) && name.bytes().all(known);
        (good && !name.starts_with('-')).then(|| Self(name.to_owned()))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Operation {
    List,
    Add(Kind),
    Replace(u64),
    Remove(u64),
    /// The persona a model starts with; `None` clears it.
    SetPersona(Model, Option<u64>),
}

/// What the text box rule looks at (tests give their own files).
pub type Lstat<'a> = &'a dyn Fn(&Path) -> Option<Meta>;

/// Where the library is and how the text box is found.
#[derive(Clone, Copy)]
pub struct Desk<'a> {
    pub env: &'a Env,
    pub places: &'a Places,
    pub sys: &'a dyn Sys,
    pub lstat: Lstat<'a>,
}

impl std::fmt::Debug for Desk<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Desk")
    }
}

pub fn run(op: &Operation, desk: Desk<'_>) -> Res<J> {
    let id_reply = |id| J::obj([("ok", J::Bool(true)), ("id", id_value(id))]);
    let done = || J::obj([("ok", J::Bool(true))]);
    let r = match op {
        Operation::List => list(desk),
        Operation::Add(kind) => ask(desk, *kind, None).map(id_reply),
        Operation::Replace(id) => replace(desk, *id).map(id_reply),
        Operation::Remove(id) => remove(desk, *id).map(|()| done()),
        Operation::SetPersona(model, id) => set_persona(desk, model, *id).map(|()| done()),
    };
    reply(r, &ERRORS)
}

fn id_value(id: u64) -> J {
    J::Int(i64::try_from(id).unwrap_or(0))
}

// --- the library -------------------------------------------------------------------------

/// The opened library folder with the vault lock.
struct Library {
    dir: PrivateDir,
    _vault: Verified,
}

fn library(desk: Desk<'_>, create: bool) -> Res<Option<Library>> {
    let (env, places) = (desk.env, desk.places);
    let vault = match vaultmount::verified(env, places, desk.sys) {
        Err(Fail::Code("not-verified")) if !vaultmount::is_mounted(env, places)? => {
            return refuse("locked");
        }
        v => v?,
    };
    let access = if create { Access::Write } else { Access::Read };
    Ok(vault
        .root
        .child(LIBRARY_DIR, access)?
        .map(|dir| Library { dir, _vault: vault }))
}

type Items = BTreeMap<u64, Kind>;

/// The kind and id a file name stands for.
fn item_of(name: &str) -> Option<(u64, Kind)> {
    let (kind, id) = name.strip_suffix(".txt")?.split_once('-')?;
    let id = plain_int(id, MAX_INT_ARGUMENT).filter(|i| *i > 0)?;
    Some((id, Kind::parse(kind)?))
}

/// Every well-named regular file of ours.
fn items(dir: &PrivateDir) -> Res<Items> {
    let mut out = Items::new();
    for e in os(dir.entries())? {
        let Some((id, kind)) = e.name.to_str().and_then(item_of) else {
            continue;
        };
        let m = dir.stat_at(&kind.file(id)).ok().flatten();
        if m.is_some_and(|m| m.is_file() && m.uid == dir.owner().0) {
            out.insert(id, kind);
        }
    }
    Ok(out)
}

/// A regular file of ours of at most `max` bytes, never through a link; else `None`.
fn read(dir: &PrivateDir, name: &str, max: u64) -> Option<Vec<u8>> {
    let (file, m) = base::open_read(dir, name).ok().flatten()?;
    if !m.is_file() || m.uid != dir.owner().0 {
        return None;
    }
    dirops::read_capped(&file, max).ok().flatten()
}

/// The saved text of a file's bytes, else `too-long`, `not-text` or (only space) `cancelled`.
fn decode(data: Vec<u8>, kind: Kind) -> Res<String> {
    if data.len() as u64 > kind.max_bytes() {
        return refuse("too-long");
    }
    let mut text = String::from_utf8(data).map_err(|_| Fail::Code("not-text"))?;
    if text.contains('\0') {
        return refuse("not-text");
    }
    if text.ends_with('\n') {
        text.pop(); // Both text boxes end their answer with one newline.
    }
    let space = |c: char| c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c);
    if text.chars().all(space) {
        return refuse("cancelled");
    }
    if text.chars().count() > kind.max_chars() {
        return refuse("too-long");
    }
    Ok(text)
}

type Personas = Vec<(String, u64)>;

/// The default persona of each model; an entry that names no persona is left out, a broken
/// file is empty.
fn personas(dir: &PrivateDir, items: &Items) -> Personas {
    let entry = |(model, id): &(String, J)| {
        let id = id.as_int().and_then(|i| u64::try_from(i).ok())?;
        let known = Model::parse(model).is_some() && items.get(&id) == Some(&Kind::Persona);
        known.then(|| (model.clone(), id))
    };
    read(dir, PERSONAS_FILE, MAX_PERSONAS_BYTES)
        .and_then(|d| json::parse(&d, 16, Repeats::LastWins))
        .as_ref()
        .and_then(J::as_obj)
        .unwrap_or_default()
        .iter()
        .filter_map(entry)
        .take(MAX_PERSONA_MODELS)
        .collect()
}

fn personas_value(all: Personas) -> J {
    J::obj(all.into_iter().map(|(m, id)| (m, id_value(id))))
}

fn write_personas(dir: &PrivateDir, all: Personas) -> Res<()> {
    let text = personas_value(all).sorted_ascii();
    if text.len() as u64 > MAX_PERSONAS_BYTES {
        return refuse("full");
    }
    let temporary = format!("{PERSONAS_FILE}.{}.new", os(dirops::random_hex())?);
    base::replace(dir, PERSONAS_FILE, &temporary, text.as_bytes())
}

// --- the text box ------------------------------------------------------------------------

/// The front end's one text box (module docs), else `missing-tool`. `kdialog` is not even
/// looked up in app mode.
fn text_box(desk: Desk<'_>) -> Res<PathBuf> {
    match frontend::mode(desk.env)? {
        Mode::Plasma => desk.env.which("kdialog"),
        Mode::App if trusted_program(Path::new(ASKPASS_PATH), desk.lstat) => {
            Ok(ASKPASS_PATH.into())
        }
        Mode::App => refuse("missing-tool"),
    }
}

/// Deletes the text box files of helpers that no longer run.
fn sweep_pending(dir: &PrivateDir) {
    base::sweep(dir, |name| {
        let parts = name
            .strip_prefix("pending-")
            .and_then(|r| r.strip_suffix(".tmp"))
            .and_then(|r| r.split_once('-'));
        parts.is_some_and(|(pid, tail)| {
            let pid = pid.parse().ok().filter(|p: &i32| *p > 0);
            tail.len() == 16
                && base::is_hex(tail)
                && pid.is_some_and(|p| !dirops::process_exists(p))
        })
    });
}

/// Files the text box's answer as `target`, or as a new item; gives its id.
fn ask(desk: Desk<'_>, kind: Kind, target: Option<u64>) -> Res<u64> {
    let exe = text_box(desk)?;
    let pending = format!(
        "pending-{}-{}.tmp",
        std::process::id(),
        os(dirops::random_hex())?
    );
    let (held, output) = {
        let lib = library(desk, true)?.ok_or(OS_ERROR)?;
        sweep_pending(&lib.dir);
        next_id(&lib.dir, kind, target)?;
        let output = os(lib.dir.open_at(&pending, How::New))?;
        (lib.dir, output)
    }; // The vault lock is free again.
    let filed = (|| {
        base::check_stop(desk.sys)?;
        let done = desk.sys.run(Call {
            exe: &exe,
            args: &["--title", TITLE, "--textinputbox", kind.label()],
            env: &desk.env.vars,
            timeout: None,
            max_out: 0,
            out: Some(os(output.try_clone())?),
            stop: Some(tool::requested),
        });
        match done {
            Done::Exited { code: Some(0), .. } => {}
            Done::Exited {
                code: Some(CANCELLED),
                ..
            } => return refuse("cancelled"),
            Done::NotStarted => return refuse("missing-tool"),
            Done::Stopped => return Err(Fail::Stopped),
            _ => return Err(OS_ERROR),
        }
        let data = os(dirops::read_capped(&output, kind.max_bytes()))?;
        decode(data.ok_or(Fail::Code("too-long"))?, kind)?;
        os(output.sync_all())?;
        // Locked again: it must still be the same folder.
        let lib = library(desk, false)?.ok_or(Fail::Code("not-verified"))?;
        if !os(lib.dir.meta())?.same(&os(held.meta())?) {
            return refuse("not-verified");
        }
        let id = next_id(&lib.dir, kind, target)?;
        os(lib.dir.rename_at(&pending, &kind.file(id)))?;
        os(lib.dir.sync())?;
        Ok(id)
    })();
    if filed.is_err() {
        let _ = held.unlink_at(&pending);
    }
    filed
}

/// `target` when it is still there, or the id a new item gets.
fn next_id(dir: &PrivateDir, kind: Kind, target: Option<u64>) -> Res<u64> {
    let items = items(dir)?;
    if let Some(id) = target {
        return if items.get(&id) == Some(&kind) {
            Ok(id)
        } else {
            refuse("absent")
        };
    }
    let next = items.keys().last().map_or(1, |last| last + 1);
    if items.len() >= MAX_ITEMS || next > MAX_INT_ARGUMENT {
        return refuse("full");
    }
    Ok(next)
}

// --- operations --------------------------------------------------------------------------

fn list(desk: Desk<'_>) -> Res<J> {
    let (mut entries, mut defaults) = (Vec::new(), Vec::new());
    if let Some(lib) = library(desk, false)? {
        let mut listed = Items::new();
        for (id, kind) in items(&lib.dir)? {
            if entries.len() >= MAX_ITEMS {
                break;
            }
            // Unreadable or odd files are skipped, never shown.
            let data = read(&lib.dir, &kind.file(id), kind.max_bytes());
            let Some(Ok(text)) = data.map(|d| decode(d, kind)) else {
                continue;
            };
            listed.insert(id, kind);
            entries.push(J::obj([
                ("id", id_value(id)),
                ("kind", J::str(kind.word())),
                ("text", J::Str(text)),
            ]));
        }
        defaults = personas(&lib.dir, &listed);
    }
    Ok(J::obj([
        ("ok", J::Bool(true)),
        ("items", J::Arr(entries)),
        ("personas", personas_value(defaults)),
    ]))
}

fn replace(desk: Desk<'_>, id: u64) -> Res<u64> {
    let kind = match library(desk, false)? {
        Some(lib) => items(&lib.dir)?.get(&id).copied(),
        None => None,
    };
    ask(desk, kind.ok_or(Fail::Code("absent"))?, Some(id))
}

fn remove(desk: Desk<'_>, id: u64) -> Res<()> {
    let absent = Fail::Code("absent");
    let lib = library(desk, false)?.ok_or(absent)?;
    let items = items(&lib.dir)?;
    let kind = *items.get(&id).ok_or(absent)?;
    if kind == Kind::Persona {
        let mut all = personas(&lib.dir, &items);
        let before = all.len();
        all.retain(|p| p.1 != id);
        if all.len() != before {
            write_personas(&lib.dir, all)?;
        }
    }
    match lib.dir.unlink_at(&kind.file(id)) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Err(absent),
        r => os(r),
    }
}

fn set_persona(desk: Desk<'_>, model: &Model, id: Option<u64>) -> Res<()> {
    let Some(lib) = library(desk, id.is_some())? else {
        return Ok(()); // Nothing saved, nothing to clear.
    };
    let items = items(&lib.dir)?;
    if id.is_some_and(|i| items.get(&i) != Some(&Kind::Persona)) {
        return refuse("absent");
    }
    let mut all = personas(&lib.dir, &items);
    let at = all.iter().position(|p| p.0 == model.0);
    match (id, at) {
        (None, None) => return Ok(()),
        (None, Some(i)) => {
            all.remove(i);
        }
        (Some(id), Some(i)) => all[i].1 = id,
        (Some(_), None) if all.len() >= MAX_PERSONA_MODELS => return refuse("full"),
        (Some(id), None) => all.push((model.0.clone(), id)),
    }
    write_personas(&lib.dir, all)
}

#[cfg(test)]
#[path = "prompts_tests.rs"]
mod tests;
