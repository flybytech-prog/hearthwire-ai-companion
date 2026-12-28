//! `--settings-backup status|export --applet N|import` (1.x core/settingsbackup.py):
//! `<config>/hearthwire/settings-backup.json`, checked and signed. The file is 1.x's own
//! (format 2, one new key `sessionBus`): either version reads the other's.
//!
//! - Export reads what the front end has saved, never writes a setting; import only replies
//!   with the checked settings (`backuprules`), the front end applies them.
//! - The signature's key is `<data>/hearthwire/backup-key`: 32 random bytes made once by a
//!   hard link that never replaces. An unsafe key or folder is refused (export) or cannot
//!   verify anything (import: origin `other`); nothing is ever repaired.
//! - The folders' own flocks keep two exports apart; no lock file is made.
//! - `status` never reads the key; a damaged file is refused before the key is read.

use std::fs::File;
use std::path::Path;
use std::time::Duration;

use hw_contract::time::Timestamp;
use hw_core::dirops::{self, KeyError};
use hw_core::secret::Secret;
use hw_core::storage::{APP_DIR, Access, DIR_MODE, FILE_MODE, PrivateDir};

use crate::backuprules::{BACKUP_KEYS, validate};
use crate::base::{
    self, Env, Fail, Held, LockRule, OS_ERROR, Res, Sys, is_temp_tail, os, refuse, temp_name,
};
use crate::json::{self, J, Repeats};
use crate::{config, frontend, hash};

const BACKUP_FILE: &str = "settings-backup.json";
const KEY_FILE: &str = "backup-key";
const KEY_BYTES: usize = 32;
const FORMAT: &str = "hearthwire-settings";
const FORMAT_VERSION: i64 = 2;
const CONFIG_SCHEMA: i64 = 3;
const MAX_FILE_BYTES: u64 = 512 * 1024;
const SIGN_CONTEXT: &[u8] = b"hearthwire-settings-backup\0";
const CONTENT_KEYS: [&str; 5] = [
    "format",
    "version",
    "config_schema",
    "exported_at",
    "settings",
];

/// How long an export waits for another one; then `os-error`, never a guess.
const FOLDER_LOCK: LockRule = LockRule {
    wait: Duration::from_secs(10),
    poll: Duration::from_millis(20),
    tighten: false,
    stoppable: false,
};

/// Every code a reply may carry.
const ERRORS: [&str; 15] = [
    "absent",
    "invalid",
    "unsupported",
    "too-large",
    "bad-data",
    "symlink",
    "not-owned",
    "unsafe-mode",
    "legacy-data",
    "applet-not-found",
    "settings-unreadable",
    "os-error",
    "damaged",
    "key-unusable",
    "bad-frontend",
];

type Key = Secret<[u8; KEY_BYTES]>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Operation {
    Status,
    Export(u64),
    Import,
}

pub fn run(op: &Operation, env: &Env, sys: &dyn Sys) -> Res<J> {
    let r = match op {
        Operation::Status => status(env),
        Operation::Export(applet) => export(*applet, env, sys, MAX_FILE_BYTES),
        Operation::Import => import(env, sys),
    };
    base::reply(r, &ERRORS)
}

// --- folders and locks -------------------------------------------------------------------

/// `<base>/hearthwire`: no link, ours, not writable by others. Only export makes it (0700)
/// or tightens a safe one to 0700; `untightened` is the code when that fails.
fn app_folder(
    env: &Env,
    base: &Path,
    create: bool,
    untightened: &'static str,
) -> Res<Option<PrivateDir>> {
    let Some(base) = env.open(base, &[], create)? else {
        return Ok(None);
    };
    let Some(dir) = base.child(APP_DIR, Access::Read)? else {
        let made = create.then(|| base.child(APP_DIR, Access::Write));
        return Ok(made.transpose()?.flatten());
    };
    let perm = os(dir.meta())?.perm();
    if perm & 0o022 != 0 {
        return refuse("unsafe-mode");
    }
    if create && perm != DIR_MODE {
        dirops::chmod(dir.fd(), DIR_MODE).map_err(|_| Fail::Code(untightened))?;
    }
    Ok(Some(dir))
}

/// The folder's own flock, until the result is dropped. `None` on a file system without
/// flock: the other checks still fail closed.
fn lock_folder(dir: &PrivateDir, exclusive: bool, sys: &dyn Sys) -> Res<Option<Held>> {
    let handle = File::from(os(dir.fd().try_clone())?);
    match base::flock(handle, exclusive, FOLDER_LOCK, sys) {
        Ok(held) => Ok(Some(held)),
        Err(OS_ERROR) => Ok(None),
        Err(Fail::Stopped) => Err(Fail::Stopped),
        Err(Fail::Code(_)) => Err(OS_ERROR), // The wait is over.
    }
}

// --- the key -----------------------------------------------------------------------------

fn read_key(dir: &PrivateDir) -> Res<Option<Key>> {
    dir.read_key(KEY_FILE).map_err(|e| match e {
        KeyError::Unusable => Fail::Code("key-unusable"),
        KeyError::Io => OS_ERROR,
    })
}

/// Makes the key once: a new temporary, fsync, then a hard link, which never replaces.
/// When another export was first, its key is used.
fn create_key(dir: &PrivateDir) -> Res<Key> {
    let key: Key = Secret::new(os(dirops::random())?);
    let temporary = temp_name(KEY_FILE)?;
    os(dir.create_at(&temporary, key.expose(), FILE_MODE))?;
    let linked = dir.link_at(&temporary, KEY_FILE);
    let _ = dir.unlink_at(&temporary);
    let made = match linked {
        Ok(()) => true,
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => false,
        Err(_) => return Err(OS_ERROR),
    };
    os(dir.sync())?;
    if made {
        return Ok(key);
    }
    read_key(dir)?.ok_or(OS_ERROR)
}

/// This install's key; `None` when there is none and not `create`. `locked` is the backup
/// folder an export already holds: with the same folder for data and configuration a second
/// flock would wait for our own.
fn signing_key(env: &Env, sys: &dyn Sys, locked: Option<&PrivateDir>) -> Res<Option<Key>> {
    let create = locked.is_some();
    let dir = match app_folder(env, &env.data()?, create, "key-unusable") {
        Ok(Some(d)) => d,
        Ok(None) => return Ok(None),
        Err(Fail::Code(c)) if c != "os-error" => return refuse("key-unusable"),
        Err(e) => return Err(e),
    };
    let same = match locked {
        Some(l) => os(l.meta())?.same(&os(dir.meta())?),
        None => false,
    };
    let _held = if same {
        None
    } else {
        lock_folder(&dir, create, sys)?
    };
    if create {
        base::sweep(&dir, |n| n.strip_prefix(KEY_FILE).is_some_and(is_temp_tail));
    }
    match read_key(&dir)? {
        None if create => create_key(&dir).map(Some),
        key => Ok(key),
    }
}

// --- the document ------------------------------------------------------------------------

/// The bytes `sha256` and `signature` cover: the content keys, sorted and compact.
fn canonical(document: &J) -> Vec<u8> {
    let keep = CONTENT_KEYS.map(|k| (k, J::opt(document.get(k).cloned())));
    J::obj(keep).sorted_text().into_bytes()
}

fn signature(key: &Key, content: &[u8]) -> String {
    hash::hex(&hash::hmac(key.expose(), &[SIGN_CONTEXT, content]))
}

fn encode(settings: Vec<(String, J)>, exported_at: &str, key: &Key) -> String {
    let mut document = vec![
        ("format".to_owned(), J::str(FORMAT)),
        ("version".to_owned(), J::Int(FORMAT_VERSION)),
        ("config_schema".to_owned(), J::Int(CONFIG_SCHEMA)),
        ("exported_at".to_owned(), J::str(exported_at)),
        ("settings".to_owned(), J::Obj(settings)),
    ];
    let content = canonical(&J::Obj(document.clone()));
    let sum = hash::hex(&hash::digest(&content));
    document.push(("sha256".to_owned(), J::Str(sum)));
    document.push(("signature".to_owned(), J::Str(signature(key, &content))));
    J::Obj(document).text() + "\n"
}

struct Loaded {
    exported_at: String,
    settings: Vec<(String, J)>,
    dropped: usize,
    origin: &'static str,
}

/// A backup file's content. The checksum is always checked, the signature only with `key`,
/// which is asked once and after the checksum. The origin never changes what is kept.
fn parse(data: &[u8], key: impl FnOnce() -> Option<Key>) -> Res<Loaded> {
    let invalid = Fail::Code("invalid");
    let document = json::parse(data, config::MAX_JSON_DEPTH, Repeats::Refuse).ok_or(invalid)?;
    let word = |k: &str| document.get(k).and_then(J::as_str);
    let number = |k: &str| document.get(k).and_then(J::as_int).ok_or(invalid);
    if word("format") != Some(FORMAT) {
        return Err(invalid);
    }
    let (version, schema) = (number("version")?, number("config_schema")?);
    if !(1..=FORMAT_VERSION).contains(&version) || schema != CONFIG_SCHEMA {
        return refuse("unsupported");
    }
    let signed = version >= 2;
    let digest_keys: &[&str] = if signed {
        &["sha256", "signature"]
    } else {
        &[]
    };
    if !document.has_exactly(&[&CONTENT_KEYS, digest_keys].concat()) {
        return Err(invalid);
    }
    let digest = |k: &str| word(k).filter(|d| d.len() == 64 && base::is_hex(d));
    if !digest_keys.iter().all(|k| digest(k).is_some()) {
        return Err(invalid);
    }
    // Whole seconds only: `2026-11-06T00:10:29Z`.
    let stamp = word("exported_at")
        .filter(|s| s.len() == 20 && Timestamp::parse_iso_z(s).is_some())
        .ok_or(invalid)?;
    let settings = document.get("settings").ok_or(invalid)?;
    let count = settings.as_obj().ok_or(invalid)?.len();

    let mut origin = "unsigned";
    if signed {
        let content = canonical(&document);
        let matches = |k: &str, ours: &str| digest(k).is_some_and(|d| hash::same(ours, d));
        if !matches("sha256", &hash::hex(&hash::digest(&content))) {
            return refuse("damaged");
        }
        origin = match key() {
            Some(k) if matches("signature", &signature(&k, &content)) => "this-computer",
            _ => "other",
        };
    }
    let (kept, dropped) = validate(|k| settings.get(k), count);
    Ok(Loaded {
        exported_at: stamp.to_owned(),
        settings: kept,
        dropped,
        origin,
    })
}

// --- operations --------------------------------------------------------------------------

fn read_file(dir: &PrivateDir) -> Res<Vec<u8>> {
    let (file, m) = base::open_read(dir, BACKUP_FILE)?.ok_or(Fail::Code("absent"))?;
    if !m.is_file() {
        return refuse("invalid");
    }
    if m.uid != dir.owner().0 {
        return refuse("not-owned");
    }
    if m.perm() & 0o022 != 0 {
        return refuse("unsafe-mode");
    }
    os(dirops::read_capped(&file, MAX_FILE_BYTES))?.ok_or(Fail::Code("too-large"))
}

fn load(env: &Env, key: impl FnOnce() -> Option<Key>) -> Res<Loaded> {
    let dir = app_folder(env, &env.config()?, false, "os-error")?.ok_or(Fail::Code("absent"))?;
    parse(&read_file(&dir)?, key)
}

/// Whether a valid backup is there, and when it was made; makes nothing.
fn status(env: &Env) -> Res<J> {
    let exported_at = match load(env, || None) {
        Ok(l) => Some(l.exported_at),
        Err(Fail::Code("absent")) => None,
        Err(e) => return Err(e),
    };
    let mut reply = vec![
        ("ok", J::Bool(true)),
        ("exists", J::Bool(exported_at.is_some())),
    ];
    if let Some(at) = exported_at {
        reply.push(("exported_at", J::Str(at)));
    }
    Ok(J::obj(reply))
}

fn import(env: &Env, sys: &dyn Sys) -> Res<J> {
    // An absent, unsafe or unreadable key cannot verify anything.
    let l = load(env, || signing_key(env, sys, None).ok().flatten())?;
    Ok(J::obj([
        ("ok", J::Bool(true)),
        ("exported_at", J::Str(l.exported_at)),
        ("settings", J::Obj(l.settings)),
        ("dropped", count(l.dropped)),
        ("origin", J::str(l.origin)),
    ]))
}

fn count(n: usize) -> J {
    J::Int(i64::try_from(n).unwrap_or(i64::MAX))
}

/// Replaces the backup with what the front end has saved for `applet`.
fn export(applet: u64, env: &Env, sys: &dyn Sys, cap: u64) -> Res<J> {
    frontend::check_applet(applet, env)?;
    let applied = match frontend::mode(env)? {
        frontend::Mode::App => config::app_settings(env, &BACKUP_KEYS)?,
        frontend::Mode::Plasma => config::widget_settings(env, applet, &BACKUP_KEYS)?,
    };
    let value = |k: &str| applied.iter().find(|a| a.0 == k).and_then(|a| a.1.as_ref());
    let (settings, dropped) = validate(value, applied.len());
    if settings.is_empty() {
        return refuse("bad-data"); // Never replace a backup with nothing.
    }
    let saved = settings.len();
    let at = Timestamp::from_unix(sys.unix(), 0)
        .ok_or(OS_ERROR)?
        .to_iso_z();
    // The digests have a fixed length: a zero key gives the real size before anything is made.
    let sized = encode(settings.clone(), &at, &Secret::new([0; KEY_BYTES]));
    if sized.len() as u64 > cap {
        return refuse("too-large");
    }
    base::refuse_former_data(env)?;
    let dir = app_folder(env, &env.config()?, true, "os-error")?.ok_or(OS_ERROR)?;
    let _held = lock_folder(&dir, true, sys)?;
    let key = signing_key(env, sys, Some(&dir))?.ok_or(OS_ERROR)?;
    let encoded = encode(settings, &at, &key);
    match os(dir.stat_at(BACKUP_FILE))? {
        Some(m) if m.is_symlink() => return refuse("symlink"),
        Some(m) if !m.is_file() => return Err(OS_ERROR),
        Some(m) if m.uid != dir.owner().0 => return refuse("not-owned"),
        _ => {}
    }
    base::sweep(&dir, |n| {
        n.strip_prefix(BACKUP_FILE).is_some_and(is_temp_tail)
    });
    let temporary = temp_name(BACKUP_FILE)?;
    base::replace(&dir, BACKUP_FILE, &temporary, encoded.as_bytes())?;
    Ok(J::obj([
        ("ok", J::Bool(true)),
        ("saved", count(saved)),
        ("dropped", count(dropped)),
    ]))
}

#[cfg(test)]
#[path = "settingsbackup_tests.rs"]
mod tests;
