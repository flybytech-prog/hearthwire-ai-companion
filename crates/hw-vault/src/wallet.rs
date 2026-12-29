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
use crate::store::{AfterStop, FAILED, Reading, Store};
use crate::walletcontract::{
    self as tools, DEFAULT_COLLECTION, ENTRIES, ENTRY, ENTRY_NEW, KEYGEN_TIMEOUT, KWALLET_QUERY,
    OPENSSL, PROMPT_TIMEOUT, QDBUS, QDBUS_NAMES, QUERY_TIMEOUT,
};

pub struct Wallet<'a> {
    run: Programs<'a>,
    query: Option<PathBuf>,
    qdbus: Option<PathBuf>,
    openssl: Option<PathBuf>,
}

/// KDE Wallet's wallet of this name.
struct Opened<'w, 'a> {
    tools: &'w Wallet<'a>,
    name: String,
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

    fn query(&self) -> Res<&Path> {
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

    /// Whether the wallet is locked, as the Secret Service sees it: the default collection
    /// when it has the wallet's name, else the collection of that name. Asks for no password.
    fn is_closed(&self, wallet: &str) -> Option<bool> {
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

    /// Once KDE Wallet is there and enabled.
    pub fn open(&self) -> Res<impl Store> {
        self.need()?;
        match self.is_enabled() {
            Some(true) => {}
            Some(false) => return refuse("wallet-disabled"),
            None => return Err(FAILED),
        }
        let name = self.ask(tools::local_wallet, QUERY_TIMEOUT);
        let name = name.filter(|n| tools::is_wallet(n)).ok_or(FAILED)?;
        Ok(Opened { tools: self, name })
    }

    /// Waits for `p` and ends it, so nothing of it is left when its result is used.
    fn finish(&self, mut p: Box<dyn Proc>, timeout: Duration) -> Res<Option<i32>> {
        self.run.wait(&mut *p, Some(timeout), true)
    }

    /// For `destroy`: deletes the entries of a wallet that can be asked. One that is off or
    /// not there, or without its tools, is no error; an entry that may remain is. So it is also
    /// tried when the wallet does not say whether it is there: no later run would.
    pub fn forget(&self) -> Res<()> {
        let Ok(wallet) = self.open() else {
            return Ok(());
        };
        let done = ENTRIES.map(|entry| match wallet.is_gone(entry) {
            Some(true) => Ok(()),
            Some(false) => wallet.overwrite_and_delete(entry, AfterStop::MayAsk),
            None => wallet.delete(entry, AfterStop::MayAsk),
        });
        done.into_iter().collect()
    }
}

/// Whether kwalletd keeps a file for the wallet `name` (`<data>/kwalletd/<name>.kwl`), under
/// its raw name or with `%20` for a space. A link to a file counts (dotfile managers).
fn has_wallet_file(data: &Path, name: &str) -> bool {
    let is = |name: &str| data.join("kwalletd").join(format!("{name}.kwl")).is_file();
    is(name) || is(&name.replace(' ', "%20"))
}

impl Store for Opened<'_, '_> {
    fn is_gone(&self, entry: &str) -> Option<bool> {
        let question = |q: &Path| tools::key_does_not_exist(q, &self.name, entry);
        self.tools.yes_or_no(question)
    }

    fn takes_a_key(&self, data: &Path) -> Res<()> {
        if has_wallet_file(data, &self.name) {
            Ok(())
        } else {
            // Enabled, but never made: not a wallet that failed.
            refuse("wallet-missing")
        }
    }

    fn write_new(&self, entry: &str) -> Res<()> {
        let (openssl, query) = (self.tools.openssl()?, self.tools.query()?);
        let run = &self.tools.run;
        let (reader, writer) = os(std::io::pipe())?;
        let ends = Ends {
            stdin: None,
            stdout: Some(writer.into()),
        };
        // openssl first: without it kwallet-query would store an empty value.
        let made = run.start(&tools::keygen(openssl), Known::default(), ends)?;
        let ends = Ends {
            stdin: Some(reader.into()),
            stdout: None,
        };
        let argv = tools::write(query, &self.name, entry);
        let stored = run.start(&argv, Known::default(), ends)?;
        let made = self.tools.finish(made, KEYGEN_TIMEOUT)?;
        if self.tools.finish(stored, PROMPT_TIMEOUT)? != Some(0) {
            return Err(FAILED);
        }
        if made == Some(0) {
            Ok(())
        } else {
            refuse("wallet-write-failed")
        }
    }

    fn entry_pipe(&self, entry: &str) -> Res<OwnedFd> {
        let (reader, writer) = os(std::io::pipe())?;
        let ends = Ends {
            stdin: None,
            stdout: Some(writer.into()),
        };
        let argv = tools::read(self.tools.query()?, &self.name, entry);
        let p = self.tools.run.start(&argv, Known::default(), ends)?;
        match self.tools.finish(p, PROMPT_TIMEOUT)? {
            Some(0) => Ok(reader.into()),
            _ => Err(FAILED),
        }
    }

    fn commit(&self) -> Res<()> {
        let ends = Ends {
            stdin: Some(self.entry_pipe(ENTRY_NEW)?),
            stdout: None,
        };
        let run = &self.tools.run;
        let argv = tools::write(self.tools.query()?, &self.name, ENTRY);
        let mut p = run.start(&argv, Known::default(), ends)?;
        let code = run.wait_or_finish(&mut *p, Some(PROMPT_TIMEOUT), || true)?;
        if code == Some(0) { Ok(()) } else { Err(FAILED) }
    }

    fn delete(&self, entry: &str, after: AfterStop) -> Res<()> {
        let wallet = self.tools;
        if after == AfterStop::NoPrompt
            && wallet.run.kit.stopped()
            && wallet.is_closed(&self.name) == Some(true)
        {
            return Err(Fail::Stopped);
        }
        let handle = wallet.ask(|q| tools::open(q, &self.name), PROMPT_TIMEOUT);
        let handle = handle.filter(|h| tools::is_handle(h)).ok_or(FAILED)?;
        wallet.ask(|q| tools::remove_entry(q, &handle, entry), PROMPT_TIMEOUT);
        wallet.ask(|q| tools::close(q, &handle), QUERY_TIMEOUT);
        // Whatever these said: gone is what the wallet says now.
        match self.is_gone(entry) {
            Some(true) => Ok(()),
            _ => Err(FAILED),
        }
    }

    fn reading(&self, automatic: bool) -> Res<Reading> {
        if automatic && self.tools.is_closed(&self.name) != Some(false) {
            return refuse("wallet-closed");
        }
        match self.is_gone(ENTRY) {
            Some(false) => {}
            Some(true) => return refuse("not-set-up"),
            None => return Err(FAILED),
        }
        Ok(Reading {
            argv: tools::read(self.tools.query()?, &self.name, ENTRY),
            // KDE Wallet may ask for its own password.
            limit: PROMPT_TIMEOUT,
            late: FAILED,
        })
    }
}
