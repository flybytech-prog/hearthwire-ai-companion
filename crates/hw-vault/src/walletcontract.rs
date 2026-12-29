//! The contract of the KDE Wallet tools (1.x core/walletkey.py), measured with kwallet
//! 6.31.0 over ksecretd: names, argv shapes and timeouts of kwallet-query, qdbus6 and
//! openssl are in this file and nowhere else. `contract::check` asks `fits` before a start.
//!
//! - `kwallet-query --write-password` stores its whole stdin without one last line feed;
//!   `--read-password` prints the value and a line feed. Both print their errors on stdout,
//!   so nothing takes such a pipe before the exit status is known.
//! - A locked wallet makes both of them, and `open`, wait for KDE Wallet's own password
//!   prompt. `keyDoesNotExist` answers without one.
//! - `isOpen` is false right after a login although the wallet is unlocked; the Secret
//!   Service property `Locked` tells the truth, without a prompt.
//! - Long option names only: gocryptfs makes `--f` of an `-f` in an `-extpass` value.

use std::ffi::{OsStr, OsString};
use std::path::Path;
use std::time::Duration;

pub const KWALLET_QUERY: &str = "kwallet-query";
/// Its name in a reply, whichever of `QDBUS_NAMES` is there.
pub const QDBUS: &str = "qdbus6";
/// In the order they are looked for; Fedora has only the second one.
pub const QDBUS_NAMES: [&str; 2] = [QDBUS, "qdbus-qt6"];
/// Only setting a key up needs it.
pub const OPENSSL: &str = "openssl";

/// The key's entry, in KDE Wallet's folder `FOLDER`; the keyring's item has the same name.
pub const ENTRY: &str = "encrypted-chat-folder";
/// Where a set-up keeps its new key until the new slot is keyed.
pub const ENTRY_NEW: &str = "encrypted-chat-folder.new";
pub const ENTRIES: [&str; 2] = [ENTRY, ENTRY_NEW];
const FOLDER: &str = "Hearthwire";
const APP_ID: &str = "Hearthwire";

pub const QUERY_TIMEOUT: Duration = Duration::from_secs(2);
pub const KEYGEN_TIMEOUT: Duration = Duration::from_secs(10);
/// For whatever may show KDE Wallet's own password prompt.
pub const PROMPT_TIMEOUT: Duration = Duration::from_secs(120);

const KWALLETD: &str = "org.kde.kwalletd6";
const KWALLETD_PATH: &str = "/modules/kwalletd6";
const INTERFACE: &str = "org.kde.KWallet.";
pub const SECRETS: &str = "org.freedesktop.secrets";
/// The collection the Secret Service calls the default one.
pub const DEFAULT_COLLECTION: &str = "/org/freedesktop/secrets/aliases/default";
pub const COLLECTIONS: &str = "/org/freedesktop/secrets/collection/";

fn argv<const N: usize>(program: &Path, words: [&str; N]) -> Vec<OsString> {
    let mut out = vec![program.as_os_str().to_owned()];
    out.extend(words.map(OsString::from));
    out
}

/// 32 random bytes as hex digits, on its stdout.
pub fn keygen(openssl: &Path) -> Vec<OsString> {
    argv(openssl, ["rand", "-hex", "32"])
}

/// Stores its stdin as `entry`.
pub fn write(query: &Path, wallet: &str, entry: &str) -> Vec<OsString> {
    let words = ["--folder", FOLDER, "--write-password", entry, wallet];
    argv(query, words)
}

/// Prints `entry`.
pub fn read(query: &Path, wallet: &str, entry: &str) -> Vec<OsString> {
    let words = ["--folder", FOLDER, "--read-password", entry, wallet];
    argv(query, words)
}

fn call<const N: usize>(qdbus: &Path, method: &str, words: [&str; N]) -> Vec<OsString> {
    let method = format!("{INTERFACE}{method}");
    let mut out = argv(qdbus, [KWALLETD, KWALLETD_PATH, &method]);
    out.extend(words.map(OsString::from));
    out
}

pub fn is_enabled(qdbus: &Path) -> Vec<OsString> {
    call(qdbus, "isEnabled", [])
}

pub fn local_wallet(qdbus: &Path) -> Vec<OsString> {
    call(qdbus, "localWallet", [])
}

pub fn key_does_not_exist(qdbus: &Path, wallet: &str, entry: &str) -> Vec<OsString> {
    call(qdbus, "keyDoesNotExist", [wallet, FOLDER, entry])
}

/// Answers with a handle.
pub fn open(qdbus: &Path, wallet: &str) -> Vec<OsString> {
    call(qdbus, "open", [wallet, "0", APP_ID])
}

pub fn remove_entry(qdbus: &Path, handle: &str, entry: &str) -> Vec<OsString> {
    call(qdbus, "removeEntry", [handle, FOLDER, entry, APP_ID])
}

/// Never forced: other programs keep using the wallet.
pub fn close(qdbus: &Path, handle: &str) -> Vec<OsString> {
    call(qdbus, "close", [handle, "false", APP_ID])
}

pub fn collection_label(qdbus: &Path, collection: &str) -> Vec<OsString> {
    argv(qdbus, [SECRETS, collection, "Label"])
}

pub fn collection_locked(qdbus: &Path, collection: &str) -> Vec<OsString> {
    argv(qdbus, [SECRETS, collection, "Locked"])
}

/// The Secret Service's path for the wallet `name`, when the name can be part of one.
pub fn collection(name: &str) -> Option<String> {
    let path = format!("{COLLECTIONS}{name}");
    is_collection(&path).then_some(path)
}

// --- the check -----------------------------------------------------------------------------

/// A name that is a wallet's and never an option.
pub fn is_wallet(name: &str) -> bool {
    let fits = |b: u8| b.is_ascii_alphanumeric() || b"._ -".contains(&b);
    (1..=64).contains(&name.len()) && !name.starts_with('-') && name.bytes().all(fits)
}

/// What `open` answers when it worked; -1 is a refusal.
pub fn is_handle(text: &str) -> bool {
    (1..=10).contains(&text.len()) && text.bytes().all(|b| b.is_ascii_digit())
}

fn is_collection(path: &str) -> bool {
    let element = |e: &str| {
        (1..=64).contains(&e.len()) && e.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
    };
    path == DEFAULT_COLLECTION || path.strip_prefix(COLLECTIONS).is_some_and(element)
}

/// A key moves between a pipe and one of our two entries.
fn is_transfer(args: &[&str]) -> bool {
    match args {
        [
            "--folder",
            FOLDER,
            "--write-password" | "--read-password",
            entry,
            wallet,
        ] => ENTRIES.contains(entry) && is_wallet(wallet),
        _ => false,
    }
}

fn is_question(args: &[&str]) -> bool {
    let (method, rest) = match args {
        [KWALLETD, KWALLETD_PATH, method, rest @ ..] => (method.strip_prefix(INTERFACE), rest),
        [SECRETS, path, "Label" | "Locked"] => return is_collection(path),
        _ => return false,
    };
    match (method, rest) {
        (Some("isEnabled" | "localWallet"), []) => true,
        (Some("keyDoesNotExist"), [wallet, FOLDER, entry]) => {
            is_wallet(wallet) && ENTRIES.contains(entry)
        }
        (Some("open"), [wallet, "0", APP_ID]) => is_wallet(wallet),
        (Some("removeEntry"), [handle, FOLDER, entry, APP_ID]) => {
            is_handle(handle) && ENTRIES.contains(entry)
        }
        (Some("close"), [handle, "false", APP_ID]) => is_handle(handle),
        _ => false,
    }
}

pub fn is_qdbus(program: &OsStr) -> bool {
    let name = Path::new(program).file_name().and_then(OsStr::to_str);
    name.is_some_and(|n| QDBUS_NAMES.contains(&n))
}

/// Whether `argv`, its program an absolute path, is one of the shapes above.
pub fn fits(argv: &[OsString]) -> bool {
    let words: Option<Vec<&str>> = argv.iter().map(|w| w.to_str()).collect();
    let Some([program, args @ ..]) = words.as_deref() else {
        return false;
    };
    match Path::new(program).file_name().and_then(OsStr::to_str) {
        Some(OPENSSL) => args == ["rand", "-hex", "32"],
        Some(KWALLET_QUERY) => is_transfer(args),
        _ => is_qdbus(OsStr::new(program)) && is_question(args),
    }
}

/// Whether gocryptfs may run `ask` for its key: the read of the real entry, never of the
/// staged one.
pub fn is_unlock_read(ask: &[OsString]) -> bool {
    let [program, .., wallet] = ask else {
        return false;
    };
    let (program, wallet) = (Path::new(program), wallet.to_str().unwrap_or_default());
    program.is_absolute() && fits(ask) && ask == read(program, wallet, ENTRY)
}

#[cfg(test)]
#[path = "walletcontract_tests.rs"]
mod tests;
