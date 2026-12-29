//! Where the key of a slot is kept, and what both places have in common.
//!
//! The Plasma widget keeps it in KDE Wallet (wallet.rs), the app in the Secret Service's
//! keyring (keyring.rs). A front end gets a `Keeper` of its own kind only, so it has no way to
//! the other one's store.

use std::ffi::OsString;
use std::os::fd::OwnedFd;
use std::path::Path;
use std::time::Duration;

use hw_desktop::base::{Fail, Res};
use hw_desktop::frontend::Mode;
use hw_desktop::json::J;
use hw_desktop::vaultmount::{KEYRING_SLOT, WALLET_SLOT};

use crate::keyring::Keyring;
use crate::programs::Programs;
use crate::wallet::Wallet;
use crate::walletcontract::{ENTRIES, ENTRY_NEW};

/// The store did not answer or refused; after a delete: an entry may remain.
pub const FAILED: Fail = Fail::Code("wallet-failed");

/// Whether deleting an entry may bring up the store's password prompt after a stop.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum AfterStop {
    /// The files are gone: finish.
    MayAsk,
    /// Leave the entry; a later run deletes it.
    NoPrompt,
}

/// How gocryptfs gets the key at a mount.
pub struct Reading {
    /// What it runs for it.
    pub argv: Vec<OsString>,
    /// The mount with it is given up after this, with that error.
    pub limit: Duration,
    pub late: Fail,
}

/// A store that is there and answered. The key itself is only ever in a pipe.
pub trait Store {
    /// Whether `entry` is missing; asks for no password. `None`: not known.
    fn is_gone(&self, entry: &str) -> Option<bool>;

    /// Whether a first set-up can work here.
    fn takes_a_key(&self, _data: &Path) -> Res<()> {
        Ok(())
    }

    /// A new random key as `entry`. After an error `entry` may hold nothing, or half a key:
    /// callers delete it, except `add_key` after a store that did not answer; the next set-up
    /// or removal does it then.
    fn write_new(&self, entry: &str) -> Res<()>;

    /// `entry` in a pipe, once its reader said it is the value.
    fn entry_pipe(&self, entry: &str) -> Res<OwnedFd>;

    /// Copies the staged key to the real entry. Once that write has begun a stop lets it
    /// finish, so the entry and the slot stay a pair.
    fn commit(&self) -> Res<()>;

    /// After `commit`: false when the store is known to have a second entry that an unlock could
    /// read instead.
    fn is_settled(&self) -> bool {
        true
    }

    /// Deletes `entry`; ok only when the store says it is gone.
    fn delete(&self, entry: &str, after: AfterStop) -> Res<()>;

    /// How an unlock reads the key, once it is there. `automatic`: only when no password
    /// prompt can come up.
    fn reading(&self, automatic: bool) -> Res<Reading>;

    /// Overwrites `entry` with a new value (best effort: needs openssl, and not after a
    /// stop), then deletes it.
    fn overwrite_and_delete(&self, entry: &str, after: AfterStop) -> Res<()> {
        let _ = self.write_new(entry);
        self.delete(entry, after)
    }

    /// Deletes both entries where they are there; whether one was. An error: one may remain.
    fn remove_entries(&self, after: AfterStop) -> Res<bool> {
        let (mut removed, mut failed) = (false, false);
        for entry in ENTRIES {
            match self.is_gone(entry) {
                Some(true) => {}
                Some(false) => match self.overwrite_and_delete(entry, after) {
                    Ok(()) => removed = true,
                    Err(Fail::Stopped) => return Err(Fail::Stopped),
                    Err(_) => failed = true,
                },
                None => failed = true,
            }
        }
        if failed { Err(FAILED) } else { Ok(removed) }
    }

    /// Deletes the staged entry when it is there; best effort.
    fn drop_staged(&self) {
        if self.is_gone(ENTRY_NEW) == Some(false) {
            let _ = self.overwrite_and_delete(ENTRY_NEW, AfterStop::NoPrompt);
        }
    }
}

/// The store of this run's front end, and its tools.
pub enum Keeper<'a> {
    Wallet(Wallet<'a>),
    Keyring(Keyring<'a>),
}

impl<'a> Keeper<'a> {
    pub fn new(run: Programs<'a>) -> Self {
        match run.mode {
            Mode::Plasma => Self::Wallet(Wallet::new(run)),
            Mode::App => Self::Keyring(Keyring::new(run)),
        }
    }

    /// The names of its slot's files.
    pub fn slot(&self) -> [&'static str; 3] {
        match self {
            Self::Wallet(_) => WALLET_SLOT,
            Self::Keyring(_) => KEYRING_SLOT,
        }
    }

    /// For `status`; without openssl the slot still opens the folder.
    pub fn missing(&self) -> Vec<&'static str> {
        match self {
            Self::Wallet(w) => w.missing(),
            Self::Keyring(k) => k.missing(),
        }
    }

    /// What every job with it needs.
    pub fn need(&self) -> Res<()> {
        match self {
            Self::Wallet(w) => w.need(),
            Self::Keyring(k) => k.need(),
        }
    }

    /// What a set-up needs.
    pub fn need_all(&self) -> Res<()> {
        match self {
            Self::Wallet(w) => w.need_all(),
            Self::Keyring(k) => k.need_all(),
        }
    }

    /// Whether it is there and can be used; asks for no password.
    pub fn answers(&self) -> bool {
        match self {
            Self::Wallet(w) => w.is_enabled() == Some(true),
            Self::Keyring(k) => k.default_locked().is_some(),
        }
    }

    /// What `status` says about the store itself.
    pub fn about(&self) -> Vec<(&'static str, J)> {
        match self {
            Self::Wallet(_) => Vec::new(),
            Self::Keyring(k) => vec![
                ("keyring", J::str("secret-service")),
                ("keyringStorage", J::str(k.storage().word())),
            ],
        }
    }

    pub fn open(&self) -> Res<Box<dyn Store + '_>> {
        match self {
            Self::Wallet(w) => Ok(Box::new(w.open()?)),
            Self::Keyring(k) => Ok(Box::new(k.open()?)),
        }
    }

    /// For `destroy`: deletes the entries.
    pub fn forget(&self) -> Res<()> {
        match self {
            Self::Wallet(w) => w.forget(),
            Self::Keyring(k) => k.forget(),
        }
    }
}
