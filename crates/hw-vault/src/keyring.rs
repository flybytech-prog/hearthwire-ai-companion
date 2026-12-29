//! The Secret Service keyring as the keeper of the app's slot key (1.x core/secretkey.py).
//!
//! The key never passes through this process: every tool writes it into a pipe, and
//! `exact_key` has the kernel move it on to the next one's. It only counts the bytes, so that
//! an empty or cut-off key is never stored and never used. The keyring has no access rule per
//! program: while it is unlocked, every program of the user can read the item.

use std::io::PipeReader;
use std::os::fd::OwnedFd;
use std::path::{Path, PathBuf};
use std::time::Duration;

use hw_desktop::base::{Fail, OS_ERROR, Res, os, refuse};
use rustix::io::ioctl_fionread;
use rustix::pipe::{SpliceFlags, splice};

use crate::contract::Known;
use crate::keyringcontract::{
    self as tools, AUTO_TIMEOUT, BUSCTL, Items, KEY_LENGTH, QUERY_TIMEOUT, SECRET_TOOL,
};
use crate::keyringfile::{self, Storage};
use crate::programs::{Ends, FINISH, MISSING, Programs};
use crate::store::{AfterStop, FAILED, Reading, Store};
use crate::walletcontract::{ENTRY, ENTRY_NEW, KEYGEN_TIMEOUT, OPENSSL, PROMPT_TIMEOUT, keygen};

const WRITE_FAILED: Fail = Fail::Code("wallet-write-failed");
const CLOSED: Fail = Fail::Code("wallet-closed");

pub struct Keyring<'a> {
    run: Programs<'a>,
    tool: Option<PathBuf>,
    busctl: Option<PathBuf>,
    openssl: Option<PathBuf>,
}

/// A fresh pipe with exactly the key that waits in `source`, whose writer is done. What
/// follows the key, a line feed, stays behind unread; any other length is refused.
fn exact_key(source: &PipeReader) -> Res<OwnedFd> {
    let waiting = ioctl_fionread(source).map_err(|_| OS_ERROR)?;
    if ![KEY_LENGTH, KEY_LENGTH + 1]
        .iter()
        .any(|n| *n as u64 == waiting)
    {
        return Err(OS_ERROR);
    }
    let (key, writer) = os(std::io::pipe())?;
    let mut left = KEY_LENGTH;
    while left > 0 {
        let moved = splice(source, None, &writer, None, left, SpliceFlags::empty());
        let moved = moved.ok().filter(|n| *n > 0).ok_or(OS_ERROR)?;
        left = left.saturating_sub(moved);
    }
    Ok(key.into())
}

impl<'a> Keyring<'a> {
    pub fn new(run: Programs<'a>) -> Self {
        Self {
            run,
            tool: run.find(SECRET_TOOL),
            busctl: run.find(BUSCTL),
            openssl: run.find(OPENSSL),
        }
    }

    pub fn missing(&self) -> Vec<&'static str> {
        [(&self.tool, SECRET_TOOL), (&self.openssl, OPENSSL)]
            .into_iter()
            .filter_map(|(tool, name)| tool.is_none().then_some(name))
            .collect()
    }

    fn tool(&self) -> Res<&Path> {
        self.tool.as_deref().ok_or(MISSING)
    }

    fn openssl(&self) -> Res<&Path> {
        self.openssl.as_deref().ok_or(MISSING)
    }

    pub fn need(&self) -> Res<()> {
        self.tool()?;
        self.busctl.as_ref().map(drop).ok_or(MISSING)
    }

    pub fn need_all(&self) -> Res<()> {
        self.need()?;
        self.openssl().map(drop)
    }

    // --- questions ------------------------------------------------------------------------

    /// Whether the default collection is locked. `None`: no Secret Service, or none that has
    /// one. Asks for no password.
    pub fn default_locked(&self) -> Option<bool> {
        let argv = tools::default_locked(self.busctl.as_deref()?);
        tools::boolean(&self.run.ask(&argv, QUERY_TIMEOUT)?)
    }

    /// The items named `entry`, also in a locked keyring. Asks for no password.
    fn items(&self, entry: &str) -> Option<Items> {
        let argv = tools::search(self.busctl.as_deref()?, entry);
        tools::items(&self.run.ask(&argv, QUERY_TIMEOUT)?)
    }

    pub fn storage(&self) -> Storage {
        keyringfile::storage(self.run.env)
    }

    /// The default keyring, as its items' paths start, when it opens without a password.
    fn plain_default(&self) -> Option<String> {
        match self.storage() {
            Storage::Plain(name) => Some(tools::collection(&name)),
            _ => None,
        }
    }

    /// Whether using `entry` is known to bring up a password prompt: it is in a locked keyring
    /// that does not open by itself. Without an answer about it the default one's lock counts.
    fn asks_for_a_password(&self, entry: &str) -> bool {
        match self.items(entry) {
            Some(i) => !i.locked.is_empty() && !self.opens_by_itself(&i.locked),
            None => self.default_locked() == Some(true),
        }
    }

    /// Whether all of these items are in the default keyring, and that has no password.
    fn opens_by_itself(&self, items: &[String]) -> bool {
        let plain = self.plain_default();
        plain.is_some_and(|p| items.iter().all(|i| i.starts_with(&p)))
    }

    /// Whether the staged item is the only one of its name, and no other keyring has a real one.
    /// `secret-tool store` writes to the default keyring, but a lookup takes the first item it
    /// finds in any: with a second one the slot could get a key that is not ours, or a later
    /// unlock the wrong one. The staged item says which keyring the default one is. No answer
    /// is no.
    fn is_unambiguous(&self) -> bool {
        let found = |entry| self.items(entry).map(Items::all);
        let (Some(staged), Some(real)) = (found(ENTRY_NEW), found(ENTRY)) else {
            return false;
        };
        tools::is_unambiguous(&staged, &real)
    }

    /// Once the Secret Service answers and has a default collection.
    pub fn open(&self) -> Res<impl Store> {
        self.need()?;
        match self.default_locked() {
            Some(_) => Ok(Opened(self)),
            None => refuse("wallet-disabled"),
        }
    }

    /// For `destroy`: deletes the items, also without a default collection. Without the tools
    /// nobody can be asked, which is no error; an item that may remain is.
    pub fn forget(&self) -> Res<()> {
        if self.need().is_err() {
            return Ok(());
        }
        Opened(self).remove_entries(AfterStop::MayAsk).map(drop)
    }

    // --- the key, from pipe to pipe -------------------------------------------------------

    /// The key a program prints, once it ended well; `error` for everything else.
    fn key_from(&self, argv: &[std::ffi::OsString], limit: Duration, error: Fail) -> Res<OwnedFd> {
        let (reader, writer) = os(std::io::pipe())?;
        let ends = Ends {
            stdin: None,
            stdout: Some(writer.into()),
        };
        let mut p = self.run.start(argv, Known::default(), ends)?;
        match self.run.wait(&mut *p, Some(limit), true)? {
            Some(0) => exact_key(&reader).map_err(|_| error),
            _ => Err(error),
        }
    }

    /// Stores what waits in `key`. `finish`: a stop lets it end, once it has begun.
    fn store(&self, key: OwnedFd, entry: &str, finish: bool) -> Res<()> {
        let ends = Ends {
            stdin: Some(key),
            stdout: None,
        };
        let argv = tools::store(self.tool()?, entry);
        let mut p = self.run.start(&argv, Known::default(), ends)?;
        let code = self
            .run
            .wait_or_finish(&mut *p, Some(PROMPT_TIMEOUT), || finish)?;
        if code == Some(0) {
            Ok(())
        } else {
            Err(WRITE_FAILED)
        }
    }

    /// `secret-tool clear`; what it did, only a question tells. Once stopped, it is not waited
    /// for longer than `FINISH`.
    fn clear(&self, entry: &str, after: AfterStop) -> Res<()> {
        let stopped = self.run.kit.stopped();
        if stopped && after == AfterStop::NoPrompt && self.asks_for_a_password(entry) {
            return Err(Fail::Stopped);
        }
        let argv = tools::clear(self.tool()?, entry);
        let mut p = self.run.begin(&argv, Known::default(), Ends::default())?;
        let limit = if stopped { FINISH } else { PROMPT_TIMEOUT };
        self.run.wait(&mut *p, Some(limit), !stopped).map(drop)
    }
}

/// The keyring once it answered, or for `forget`.
struct Opened<'k, 'a>(&'k Keyring<'a>);

impl Store for Opened<'_, '_> {
    fn is_gone(&self, entry: &str) -> Option<bool> {
        let items = self.0.items(entry)?;
        Some(items.unlocked.is_empty() && items.locked.is_empty())
    }

    fn write_new(&self, entry: &str) -> Res<()> {
        let made = keygen(self.0.openssl()?);
        let key = self.0.key_from(&made, KEYGEN_TIMEOUT, WRITE_FAILED)?;
        self.0.store(key, entry, false)
    }

    /// Only ever the staged one, for the slot's copy and for `commit`: so an old item in another
    /// keyring is seen before the passphrase is asked for, and again before the real item is
    /// overwritten.
    fn entry_pipe(&self, entry: &str) -> Res<OwnedFd> {
        if !self.0.is_unambiguous() {
            return Err(WRITE_FAILED);
        }
        let lookup = tools::lookup(self.0.tool()?, entry);
        self.0.key_from(&lookup, PROMPT_TIMEOUT, FAILED)
    }

    fn commit(&self) -> Res<()> {
        let key = self.entry_pipe(ENTRY_NEW)?;
        self.0.store(key, ENTRY, true)
    }

    fn is_settled(&self) -> bool {
        let found = self.0.items(ENTRY).map(Items::all);
        found.is_none_or(|i| i.len() < 2)
    }

    fn delete(&self, entry: &str, after: AfterStop) -> Res<()> {
        match self.0.clear(entry, after) {
            // Stopped while it waited: once more, now with the limit of a stopped run. Or
            // stopped before it began, as it would ask for a password: refused again.
            Err(Fail::Stopped) => self.0.clear(entry, after)?,
            done => done?,
        }
        match self.is_gone(entry) {
            Some(true) => Ok(()),
            _ => Err(FAILED),
        }
    }

    /// `automatic`: gnome-keyring starts locked after every login, and opens without a prompt
    /// only when it is the plain default one. So while that is locked it alone may hold our
    /// item, and a locked item may be in no other keyring at any time.
    fn reading(&self, automatic: bool) -> Res<Reading> {
        let closed = automatic && self.0.default_locked() != Some(false);
        if closed && self.0.plain_default().is_none() {
            return Err(CLOSED);
        }
        let items = self.0.items(ENTRY).ok_or(FAILED)?;
        if items.unlocked.is_empty() && items.locked.is_empty() {
            return refuse("not-set-up");
        }
        let opens = |items: &[String]| items.is_empty() || self.0.opens_by_itself(items);
        if automatic && !(opens(&items.locked) && (!closed || opens(&items.unlocked))) {
            return Err(CLOSED);
        }
        let (limit, late) = if automatic {
            (AUTO_TIMEOUT, CLOSED)
        } else {
            (PROMPT_TIMEOUT, FAILED)
        };
        Ok(Reading {
            argv: tools::lookup(self.0.tool()?, ENTRY),
            limit,
            late,
        })
    }
}

#[cfg(test)]
#[path = "keyring_tests.rs"]
mod tests;
