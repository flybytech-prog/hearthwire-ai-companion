//! `--chat-http-warned` (1.x core/httpwarned.py): the http sites whose "not secure" warning
//! the user confirmed. They are a piece of browsing history, so they are kept here and not
//! in Plasma's rc file, which other local users may read:
//!
//! ```text
//! <data>/hearthwire/chat-http-warned/   0700
//!     sites.json   0600  {"format":"hearthwire-http-warned","version":1,"origins":[...]}
//!     sites.lock   0600, empty; only its flock matters
//! ```
//!
//! An origin is exactly what ChatSites.js `httpWarnOrigin` writes. The list has no
//! repeats and at most the newest 200. `import --applet N` moves widget N's old rc list
//! here once; the helper reads it itself, so no origin passes through argv. Origins are
//! printed in the reply only.

use hw_core::dirops;
use hw_core::storage::{APP_DIR, DIR_MODE, PrivateDir};

use crate::base::{self, Env, Fail, Res, SHORT_LOCK, Sys, refuse};
use crate::config;
use crate::frontend::{self, Mode};
use crate::json::{self, J, Repeats};

const STORE_DIR: &str = "chat-http-warned";
const FILE: &str = "sites.json";
const LOCK: &str = "sites.lock";
const FORMAT: &str = "hearthwire-http-warned";
/// ChatSites.js MAX_WARNED_SITES and the item length `cleanWarnedSites` takes.
pub const MAX_ORIGINS: usize = 200;
pub const MAX_ORIGIN_CHARS: usize = 300;
const MAX_FILE_BYTES: u64 = 64 * 1024;
/// document > origins.
const MAX_DEPTH: usize = 3;
/// The rc key the widget kept them in before.
const RC_KEY: &str = "chatHttpWarnedSites";

const ERRORS: &[&str] = &[
    "bad-origin",
    "symlink",
    "not-directory",
    "not-owned",
    "busy",
    "legacy-data",
    "applet-not-found",
    "settings-unreadable",
    "os-error",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Operation {
    List,
    Add(String),
    Import(u64),
    Clear,
}

/// Only a canonical `http://host:port`: a lower-case DNS name or IPv4, or `[::1]`.
pub fn valid_origin(text: &str) -> bool {
    let split = |t: &'_ str| -> Option<(String, String)> {
        let (h, p) = t.strip_prefix("http://")?.rsplit_once(':')?;
        Some((h.to_owned(), p.to_owned()))
    };
    let Some((host, port)) = split(text).filter(|_| text.len() <= MAX_ORIGIN_CHARS) else {
        return false;
    };
    let name = |b: u8| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'.' | b'-');
    let host_ok = host == "[::1]"
        || (!host.is_empty()
            && host.bytes().all(name)
            && !host.starts_with('.')
            && !host.contains(".."));
    host_ok && base::plain_int(&port, 65535).is_some_and(|n| n > 0)
}

/// ChatSites.js `cleanWarnedSites`: the valid ones, the first of repeats, the newest 200.
fn cleaned<'a>(items: impl Iterator<Item = &'a str>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for i in items {
        if valid_origin(i) && !out.iter().any(|o| o == i) {
            out.push(i.to_owned());
        }
    }
    let from = out.len().saturating_sub(MAX_ORIGINS);
    out.split_off(from)
}

fn encode(origins: &[String]) -> Vec<u8> {
    J::obj([
        ("format", J::str(FORMAT)),
        ("version", J::Int(1)),
        ("origins", J::strs(origins.iter().cloned())),
    ])
    .ascii()
    .into_bytes()
}

/// The stored origins; a corrupt or wrong-format file is empty.
fn decode(data: &[u8]) -> Vec<String> {
    let read = || {
        let doc = json::parse(data, MAX_DEPTH, Repeats::Refuse)?;
        let right = doc.has_exactly(&["format", "version", "origins"])
            && doc.get("format")?.as_str() == Some(FORMAT)
            && doc.get("version")?.as_int() == Some(1);
        let items = doc.get("origins")?.as_arr().filter(|_| right)?;
        Some(cleaned(items.iter().filter_map(J::as_str)))
    };
    read().unwrap_or_default()
}

/// The store folder, 0700 (a wider one is tightened).
fn store(env: &Env, create: bool) -> Res<Option<PrivateDir>> {
    if create {
        base::refuse_former_data(env)?;
    }
    let Some(dir) = env.open(&env.data()?, &[APP_DIR, STORE_DIR], create)? else {
        return Ok(None);
    };
    let mode = base::os(dir.meta())?.perm();
    if mode & !DIR_MODE != 0 {
        base::os(dirops::chmod(dir.fd(), mode & DIR_MODE))?;
    }
    Ok(Some(dir))
}

fn read_file(dir: &PrivateDir) -> Res<Option<Vec<u8>>> {
    base::read_or_empty(dir, FILE, MAX_FILE_BYTES, true)
}

fn list(env: &Env) -> Res<Vec<String>> {
    let data = match store(env, false)? {
        Some(dir) => read_file(&dir)?,
        None => None,
    };
    Ok(decode(&data.unwrap_or_default()))
}

/// Stores `first`, what is stored, then `last` (cleaned), under the lock; writes nothing
/// when the bytes would not change, so an import run twice changes nothing.
fn merge(env: &Env, sys: &dyn Sys, first: &[&str], last: &[&str]) -> Res<Vec<String>> {
    let dir = store(env, true)?.ok_or(base::OS_ERROR)?;
    let _held = base::lock(&dir, LOCK, SHORT_LOCK, sys)?;
    base::sweep(&dir, |n| {
        n.strip_prefix(FILE).is_some_and(base::is_temp_tail)
    });
    let data = read_file(&dir)?;
    let stored = decode(data.as_deref().unwrap_or_default());
    let all = first
        .iter()
        .copied()
        .chain(stored.iter().map(String::as_str))
        .chain(last.iter().copied());
    let origins = cleaned(all);
    let encoded = encode(&origins);
    if data.as_deref() != Some(&encoded) {
        base::replace(&dir, FILE, &base::temp_name(FILE)?, &encoded)?;
    }
    Ok(origins)
}

/// Widget `applet`'s own old list, before what is stored. Plasma mode only. A value that is
/// no list is `settings-unreadable` and stores nothing, so the widget keeps its key.
fn import(env: &Env, sys: &dyn Sys, applet: u64) -> Res<Vec<String>> {
    if frontend::mode(env)? == Mode::App {
        return refuse("applet-not-found");
    }
    frontend::check_applet(applet, env)?;
    let read = config::widget_settings(env, applet, &[RC_KEY])?;
    let Some((_, Some(J::Arr(items)))) = read.first() else {
        return refuse("settings-unreadable");
    };
    let items: Vec<&str> = items.iter().filter_map(J::as_str).collect();
    merge(env, sys, &items, &[])
}

/// Deletes the folder and all in it, under the lock (a writer that waited finds it gone).
fn clear(env: &Env, sys: &dyn Sys) -> Res<Vec<String>> {
    let Some(app) = env.open(&env.data()?, &[APP_DIR], false)? else {
        return Ok(Vec::new());
    };
    let Some(dir) = app.child(STORE_DIR, hw_core::storage::Access::Read)? else {
        return Ok(Vec::new());
    };
    let _held = base::lock(&dir, LOCK, SHORT_LOCK, sys)?;
    app.remove_tree(STORE_DIR.as_ref())?;
    Ok(Vec::new())
}

/// The reply: the list, or a code.
pub fn run(operation: &Operation, env: &Env, sys: &dyn Sys) -> Res<J> {
    let done = match operation {
        Operation::List => list(env),
        Operation::Add(o) if valid_origin(o) => merge(env, sys, &[], &[o]),
        Operation::Add(_) => Err(Fail::Code("bad-origin")),
        Operation::Import(applet) => import(env, sys, *applet),
        Operation::Clear => clear(env, sys),
    };
    base::reply(
        done.map(|o| J::obj([("ok", J::Bool(true)), ("origins", J::strs(o))])),
        ERRORS,
    )
}

#[cfg(test)]
#[path = "httpwarned_tests.rs"]
mod tests;
