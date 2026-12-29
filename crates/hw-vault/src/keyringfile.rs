//! How gnome-keyring keeps the default keyring on the disk (1.x core/secretkey.py
//! `keyring_default`): the name in `<data>/keyrings/default`, and the first bytes of that
//! keyring's file. What follows them is never read. Another Secret Service has no such files,
//! or old ones; whatever is odd is `Unknown`, and the front end warns then too.

use hw_core::dirops;
use hw_core::storage::PrivateDir;
use hw_desktop::base::{Env, open_read};

const FOLDER: &str = "keyrings";
const DEFAULT: &str = "default";
/// The one it makes itself, without a `default` file.
const FALLBACK: &str = "login";
const MAX_NAME_FILE: u64 = 256;
const HEAD: usize = 32;
const PLAIN: &[u8] = b"[keyring]";
const ENCRYPTED: &[u8] = b"GnomeKeyring\n\r\0\n";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Storage {
    /// Without a password: this keyring opens by itself, and whoever reads the file has what
    /// is in it.
    Plain(String),
    Encrypted,
    Unknown,
}

impl Storage {
    pub fn word(&self) -> &'static str {
        match self {
            Self::Plain(_) => "plain",
            Self::Encrypted => "encrypted",
            Self::Unknown => "unknown",
        }
    }
}

pub fn storage(env: &Env) -> Storage {
    let look = || {
        let keyrings = env.open(&env.data().ok()?, &[FOLDER], false).ok()??;
        let name = default_name(&keyrings)?;
        let head = head(&keyrings, &format!("{name}.keyring"))?;
        if head.starts_with(PLAIN) {
            Some(Storage::Plain(name))
        } else if head.starts_with(ENCRYPTED) {
            Some(Storage::Encrypted)
        } else {
            None
        }
    };
    look().unwrap_or(Storage::Unknown)
}

fn default_name(keyrings: &PrivateDir) -> Option<String> {
    let Some((file, m)) = open_read(keyrings, DEFAULT).ok()? else {
        return Some(FALLBACK.to_owned());
    };
    if !m.is_file() || m.uid != keyrings.owner().0 {
        return None;
    }
    let text = dirops::read_capped(&file, MAX_NAME_FILE).ok()??;
    let name = String::from_utf8(text).ok()?;
    let name = name.strip_suffix('\n').unwrap_or(&name);
    is_name(name).then(|| name.to_owned())
}

fn is_name(name: &str) -> bool {
    let fits = |b: u8| b.is_ascii_alphanumeric() || b"_.-".contains(&b);
    (1..=64).contains(&name.len()) && !name.starts_with(['.', '-']) && name.bytes().all(fits)
}

fn head(keyrings: &PrivateDir, name: &str) -> Option<Vec<u8>> {
    let (file, m) = open_read(keyrings, name).ok()??;
    if !m.is_file() || m.uid != keyrings.owner().0 {
        return None;
    }
    dirops::read_head::<HEAD>(&file).ok()
}

#[cfg(test)]
#[path = "keyringfile_tests.rs"]
mod tests;
