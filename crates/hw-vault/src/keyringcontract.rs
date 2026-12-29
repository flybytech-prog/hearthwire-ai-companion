//! The contract of the Secret Service's tools (1.x core/secretkey.py), measured with
//! gnome-keyring 51.1 and libsecret 0.21.8: names, argv shapes, timeouts and answers of
//! secret-tool and busctl are in this file and nowhere else. `contract::check` asks `fits`
//! before a start in app mode.
//!
//! - `secret-tool store` keeps its whole stdin, a last line feed too, and stores an empty one
//!   without a word. `lookup` prints the value, on some systems with a line feed.
//! - `lookup` and `clear` say 1 for a missing item and for a failure alike.
//! - A locked keyring makes `store`, `lookup` and `clear` wait for its password prompt; one
//!   without a password opens by itself. busctl's questions never bring a prompt.
//! - Never `secret-tool search`: it prints secrets.

use std::ffi::{OsStr, OsString};
use std::fmt::Write as _;
use std::path::Path;
use std::time::Duration;

use crate::walletcontract::{
    self, COLLECTIONS, DEFAULT_COLLECTION, ENTRIES, ENTRY, OPENSSL, SECRETS,
};

pub const SECRET_TOOL: &str = "secret-tool";
/// Part of systemd, so never named as missing.
pub const BUSCTL: &str = "busctl";

/// A little more than busctl's own limit, `BUS_LIMIT`.
pub const QUERY_TIMEOUT: Duration = Duration::from_secs(3);
/// For a read at the start of the app: a keyring that opens by itself takes no time, so
/// anything longer is a prompt or a keyring that is stuck.
pub const AUTO_TIMEOUT: Duration = Duration::from_secs(10);
/// openssl's hex digits, without the line feed.
pub const KEY_LENGTH: usize = 64;

/// One word, so no part of it can be an option.
const LABEL: &str = "--label=Hearthwire encrypted chat folder";
const APPLICATION: &str = "hearthwire";
const BUS_LIMIT: &str = "--timeout=2";
const SECRETS_PATH: &str = "/org/freedesktop/secrets";
const COLLECTION: &str = "org.freedesktop.Secret.Collection";
const SERVICE: &str = "org.freedesktop.Secret.Service";

/// `words`, then the attributes of `item`, which has the name of the wallet's entry.
fn about(program: &Path, words: &[&str], item: &str) -> Vec<OsString> {
    let ours = ["application", APPLICATION, "item", item];
    let mut out = vec![program.as_os_str().to_owned()];
    out.extend(words.iter().chain(&ours).map(OsString::from));
    out
}

/// Stores its stdin as `item`; an item that is there is replaced.
pub fn store(tool: &Path, item: &str) -> Vec<OsString> {
    about(tool, &["store", LABEL], item)
}

/// Prints `item`.
pub fn lookup(tool: &Path, item: &str) -> Vec<OsString> {
    about(tool, &["lookup"], item)
}

pub fn clear(tool: &Path, item: &str) -> Vec<OsString> {
    about(tool, &["clear"], item)
}

/// Whether the default collection is locked; an error when there is none.
pub fn default_locked(busctl: &Path) -> Vec<OsString> {
    let mut out = vec![busctl.as_os_str().to_owned()];
    let property = [DEFAULT_COLLECTION, COLLECTION, "Locked"];
    out.extend(["--user", BUS_LIMIT, "get-property", SECRETS].map(OsString::from));
    out.extend(property.map(OsString::from));
    out
}

/// The paths of the items with the attributes of `item`, never what is in them.
pub fn search(busctl: &Path, item: &str) -> Vec<OsString> {
    let call = [
        "--user",
        BUS_LIMIT,
        "call",
        SECRETS,
        SECRETS_PATH,
        SERVICE,
        "SearchItems",
        "a{ss}",
        "2",
    ];
    about(busctl, &call, item)
}

// --- the answers ---------------------------------------------------------------------------

pub fn boolean(answer: &str) -> Option<bool> {
    match answer.trim() {
        "b true" => Some(true),
        "b false" => Some(false),
        _ => None,
    }
}

/// The paths of the items found.
#[derive(Debug, PartialEq, Eq)]
pub struct Items {
    pub unlocked: Vec<String>,
    /// In a keyring that is locked.
    pub locked: Vec<String>,
}

impl Items {
    pub fn all(self) -> Vec<String> {
        [self.unlocked, self.locked].concat()
    }
}

/// Whether the staged item is the only one, and at most one real one is there, in the same
/// keyring.
pub fn is_unambiguous(staged: &[String], real: &[String]) -> bool {
    let keyring = |item: &str| item.rsplit_once('/').map(|(k, _)| k.to_owned());
    match (staged, real) {
        ([_], []) => true,
        ([staged], [real]) => keyring(staged) == keyring(real),
        _ => false,
    }
}

/// `aoao <n> <paths> <m> <paths>`: the unlocked items, then the locked ones.
pub fn items(answer: &str) -> Option<Items> {
    let mut words = answer.split_ascii_whitespace();
    if words.next() != Some("aoao") {
        return None;
    }
    let mut group = || -> Option<Vec<String>> {
        let count = words.next().filter(|n| is_count(n))?;
        let count = count.parse::<u16>().ok()?;
        let path = |word: &str| {
            let path = word.strip_prefix('"')?.strip_suffix('"')?;
            is_item(path).then(|| path.to_owned())
        };
        (0..count).map(|_| words.next().and_then(path)).collect()
    };
    let (unlocked, locked) = (group()?, group()?);
    words.next().is_none().then_some(Items { unlocked, locked })
}

fn is_count(word: &str) -> bool {
    (1..=4).contains(&word.len()) && word.bytes().all(|b| b.is_ascii_digit())
}

fn is_item(path: &str) -> bool {
    let element = |e: &str| {
        (1..=255).contains(&e.len()) && e.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
    };
    path.strip_prefix(COLLECTIONS)
        .and_then(|rest| rest.split_once('/'))
        .is_some_and(|(collection, item)| element(collection) && element(item))
}

/// What the path of every item in the keyring `name` starts with. libsecret writes each byte
/// but letters and digits as `_` and two hex digits.
pub fn collection(name: &str) -> String {
    let mut out = COLLECTIONS.to_owned();
    for b in name.bytes() {
        if b.is_ascii_alphanumeric() {
            out.push(char::from(b));
        } else {
            let _ = write!(out, "_{b:02x}");
        }
    }
    out.push('/');
    out
}

// --- the check -----------------------------------------------------------------------------

fn name_of(program: &OsStr) -> Option<&str> {
    Path::new(program).file_name().and_then(OsStr::to_str)
}

pub fn is_busctl(program: &OsStr) -> bool {
    name_of(program) == Some(BUSCTL)
}

/// Whether `argv`, its program an absolute path, is one of the shapes above, or openssl's.
pub fn fits(argv: &[OsString]) -> bool {
    let Some(program) = argv.first() else {
        return false;
    };
    let path = Path::new(program);
    let one_of = |shapes: &[fn(&Path, &str) -> Vec<OsString>]| {
        let mut all = shapes.iter().flat_map(|s| ENTRIES.map(|e| s(path, e)));
        all.any(|shape| argv == shape)
    };
    match name_of(program) {
        Some(OPENSSL) => argv == walletcontract::keygen(path),
        Some(SECRET_TOOL) => one_of(&[store, lookup, clear]),
        Some(BUSCTL) => argv == default_locked(path) || one_of(&[search]),
        _ => false,
    }
}

/// Whether gocryptfs may run `ask` for its key: the lookup of the real item, never of the
/// staged one.
pub fn is_unlock_lookup(ask: &[OsString]) -> bool {
    let Some(program) = ask.first().map(Path::new) else {
        return false;
    };
    program.is_absolute() && fits(ask) && ask == lookup(program, ENTRY)
}

#[cfg(test)]
#[path = "keyringcontract_tests.rs"]
mod tests;
