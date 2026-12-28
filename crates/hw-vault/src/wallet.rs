//! KDE Wallet as the keeper of a slot's key (1.x core/walletkey.py).
//!
//! The key never passes through this process: openssl writes it into `kwallet-query
//! --write-password`, and `kwallet-query --read-password` into gocryptfs or into another
//! write, through pipes whose ends are only handed over. A tool that failed gets its pipe
//! closed, never handed on. KDE Wallet has no access rule per program: while the wallet is
//! unlocked, every program of the user can read the entry.

use std::os::fd::OwnedFd;
use std::path::{Path, PathBuf};
use std::time::Duration;

use hw_desktop::base::{Fail, Res, os, refuse};

use crate::contract::Known;
use crate::programs::{Ends, MISSING, Proc, Programs};
use crate::walletcontract::{
    self as tools, DEFAULT_COLLECTION, ENTRIES, ENTRY, ENTRY_NEW, KEYGEN_TIMEOUT, KWALLET_QUERY,
    OPENSSL, PROMPT_TIMEOUT, QDBUS, QDBUS_NAMES, QUERY_TIMEOUT,
};

/// The wallet did not answer or refused; after a delete: an entry may remain.
pub const FAILED: Fail = Fail::Code("wallet-failed");

pub struct Wallet<'a> {
    run: Programs<'a>,
    query: Option<PathBuf>,
    qdbus: Option<PathBuf>,
    openssl: Option<PathBuf>,
}

/// Whether deleting an entry may bring up KDE Wallet's password prompt after a stop.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum AfterStop {
    /// The files are gone: finish.
    MayAsk,
    /// Leave the entry; a later run deletes it.
    NoPrompt,
}

impl<'a> Wallet<'a> {
    pub fn new(run: Programs<'a>) -> Self {
        let find = |name| run.find(name);
        Self {
            run,
            query: find(KWALLET_QUERY),
            qdbus: QDBUS_NAMES.into_iter().find_map(find),
            openssl: find(OPENSSL),
        }
    }

    /// For `status`; without the last one the wallet still unlocks.
    pub fn missing(&self) -> Vec<&'static str> {
        [
            (&self.query, KWALLET_QUERY),
            (&self.qdbus, QDBUS),
            (&self.openssl, OPENSSL),
        ]
        .into_iter()
        .filter_map(|(tool, name)| tool.is_none().then_some(name))
        .collect()
    }

    pub fn query(&self) -> Res<&Path> {
        self.query.as_deref().ok_or(MISSING)
    }

    fn qdbus(&self) -> Res<&Path> {
        self.qdbus.as_deref().ok_or(MISSING)
    }

    fn openssl(&self) -> Res<&Path> {
        self.openssl.as_deref().ok_or(MISSING)
    }

    /// What every job with the wallet needs.
    pub fn need(&self) -> Res<()> {
        self.query()?;
        self.qdbus().map(drop)
    }

    /// What a set-up needs.
    pub fn need_all(&self) -> Res<()> {
        self.need()?;
        self.openssl().map(drop)
    }

    // --- questions ------------------------------------------------------------------------

    fn ask(
        &self,
        argv: impl FnOnce(&Path) -> Vec<std::ffi::OsString>,
        timeout: Duration,
    ) -> Option<String> {
        let answer = self.run.ask(&argv(self.qdbus.as_deref()?), timeout)?;
        Some(answer.trim().to_owned())
    }

    fn yes_or_no(&self, argv: impl FnOnce(&Path) -> Vec<std::ffi::OsString>) -> Option<bool> {
        self.ask(argv, QUERY_TIMEOUT)?.parse().ok()
    }

    /// `None`: no answer.
    pub fn is_enabled(&self) -> Option<bool> {
        self.yes_or_no(tools::is_enabled)
    }

    /// Whether `entry` is missing; asks for no password.
    pub fn is_gone(&self, wallet: &str, entry: &str) -> Option<bool> {
        self.yes_or_no(|q| tools::key_does_not_exist(q, wallet, entry))
    }

    /// Whether the wallet is locked, as the Secret Service sees it: the default collection
    /// when it has the wallet's name, else the collection of that name. Asks for no password.
    pub fn is_closed(&self, wallet: &str) -> Option<bool> {
        let label = self.ask(
            |q| tools::collection_label(q, DEFAULT_COLLECTION),
            QUERY_TIMEOUT,
        );
        let path = if label.as_deref() == Some(wallet) {
            DEFAULT_COLLECTION.to_owned()
        } else {
            tools::collection(wallet)?
        };
        self.yes_or_no(|q| tools::collection_locked(q, &path))
    }

    /// The wallet's name, once KDE Wallet is there and enabled.
    pub fn name(&self) -> Res<String> {
        self.need()?;
        match self.is_enabled() {
            Some(true) => {}
            Some(false) => return refuse("wallet-disabled"),
            None => return Err(FAILED),
        }
        let name = self.ask(tools::local_wallet, QUERY_TIMEOUT);
        name.filter(|n| tools::is_wallet(n)).ok_or(FAILED)
    }

    // --- the key, from pipe to pipe -------------------------------------------------------

    /// Waits for `p` and ends it, so nothing of it is left when its result is used.
    fn finish(&self, mut p: Box<dyn Proc>, timeout: Duration) -> Res<Option<i32>> {
        self.run.wait(&mut *p, Some(timeout), true)
    }

    /// A new random key as `entry`. After an error `entry` may hold nothing, or half a key: every
    /// caller deletes it then.
    pub fn write_new(&self, wallet: &str, entry: &str) -> Res<()> {
        let (openssl, query) = (self.openssl()?, self.query()?);
        let (reader, writer) = os(std::io::pipe())?;
        let ends = Ends {
            stdin: None,
            stdout: Some(writer.into()),
        };
        // openssl first: without it kwallet-query would store an empty value.
        let made = self
            .run
            .start(&tools::keygen(openssl), Known::default(), ends)?;
        let ends = Ends {
            stdin: Some(reader.into()),
            stdout: None,
        };
        let argv = tools::write(query, wallet, entry);
        let stored = self.run.start(&argv, Known::default(), ends)?;
        let made = self.finish(made, KEYGEN_TIMEOUT)?;
        if self.finish(stored, PROMPT_TIMEOUT)? != Some(0) {
            return Err(FAILED);
        }
        if made == Some(0) {
            Ok(())
        } else {
            refuse("wallet-write-failed")
        }
    }

    /// `entry` in a pipe, once kwallet-query said it is the value and no error text.
    pub fn entry_pipe(&self, wallet: &str, entry: &str) -> Res<OwnedFd> {
        let (reader, writer) = os(std::io::pipe())?;
        let ends = Ends {
            stdin: None,
            stdout: Some(writer.into()),
        };
        let argv = tools::read(self.query()?, wallet, entry);
        let p = self.run.start(&argv, Known::default(), ends)?;
        match self.finish(p, PROMPT_TIMEOUT)? {
            Some(0) => Ok(reader.into()),
            _ => Err(FAILED),
        }
    }

    /// Copies the staged key to the real entry. Once that write has begun a stop lets it
    /// finish, so the entry and the slot stay a pair.
    pub fn commit(&self, wallet: &str) -> Res<()> {
        let ends = Ends {
            stdin: Some(self.entry_pipe(wallet, ENTRY_NEW)?),
            stdout: None,
        };
        let argv = tools::write(self.query()?, wallet, ENTRY);
        let mut p = self.run.start(&argv, Known::default(), ends)?;
        let code = self
            .run
            .wait_or_finish(&mut *p, Some(PROMPT_TIMEOUT), || true)?;
        if code == Some(0) { Ok(()) } else { Err(FAILED) }
    }

    // --- deleting -------------------------------------------------------------------------

    fn delete(&self, wallet: &str, entry: &str, after: AfterStop) -> Res<()> {
        if after == AfterStop::NoPrompt
            && self.run.kit.stopped()
            && self.is_closed(wallet) == Some(true)
        {
            return Err(Fail::Stopped);
        }
        let handle = self.ask(|q| tools::open(q, wallet), PROMPT_TIMEOUT);
        let handle = handle.filter(|h| tools::is_handle(h)).ok_or(FAILED)?;
        self.ask(|q| tools::remove_entry(q, &handle, entry), PROMPT_TIMEOUT);
        self.ask(|q| tools::close(q, &handle), QUERY_TIMEOUT);
        // Whatever these said: gone is what the wallet says now.
        match self.is_gone(wallet, entry) {
            Some(true) => Ok(()),
            _ => Err(FAILED),
        }
    }

    /// Overwrites `entry` with a new value (best effort: needs openssl, and not after a
    /// stop), then deletes it.
    fn overwrite_and_delete(&self, wallet: &str, entry: &str, after: AfterStop) -> Res<()> {
        let _ = self.write_new(wallet, entry);
        self.delete(wallet, entry, after)
    }

    /// Deletes both entries where they are there; whether one was. An error: one may remain.
    pub fn remove_entries(&self, wallet: &str, after: AfterStop) -> Res<bool> {
        let (mut removed, mut failed) = (false, false);
        for entry in ENTRIES {
            match self.is_gone(wallet, entry) {
                Some(true) => {}
                Some(false) => match self.overwrite_and_delete(wallet, entry, after) {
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
    pub fn drop_staged(&self, wallet: &str) {
        if self.is_gone(wallet, ENTRY_NEW) == Some(false) {
            let _ = self.overwrite_and_delete(wallet, ENTRY_NEW, AfterStop::NoPrompt);
        }
    }

    /// For `destroy`: deletes the entries of a wallet that can be asked. One that is off or
    /// not there, or without its tools, is no error; an entry that may remain is.
    pub fn forget(&self) -> Res<()> {
        let Ok(name) = self.name() else {
            return Ok(());
        };
        let there = |e: &str| self.is_gone(&name, e) == Some(false);
        if ENTRIES.iter().any(|e| there(e)) {
            self.remove_entries(&name, AfterStop::MayAsk)?;
        }
        Ok(())
    }
}
