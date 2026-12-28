//! The operations on the key slot: `add-key`, `remove-key`, `unlock --method wallet` and
//! `auto-unlock` (1.x core/vault.py `add_key` and what follows it).

use std::path::Path;

use hw_desktop::base::{self, Fail, LockRule, OS_ERROR, Res, refuse};
use hw_desktop::json::J;
use hw_desktop::vaultmount::{LOCK, WALLET_SLOT};

use super::{Key, PATIENT, State, Vault, done};
use crate::contract::{self, Known, Phase};
use crate::programs::Ends;
use crate::slot::{self, Slot};
use crate::wallet::{AfterStop, FAILED};
use crate::walletcontract::{ENTRY, ENTRY_NEW};

impl Vault<'_> {
    pub(super) fn slot(&self, create: bool) -> Res<Option<Slot>> {
        Slot::open(self.env, &self.at.data, WALLET_SLOT, create)
    }

    pub(super) fn unlock_wallet(&self) -> Res<J> {
        self.open_with_wallet(PATIENT, false)
    }

    pub(super) fn auto_unlock(&self) -> Res<J> {
        self.open_with_wallet(LOCK, true)
    }

    fn open_with_wallet(&self, rule: LockRule, automatic: bool) -> Res<J> {
        self.need_mount()?;
        self.wallet.need()?;
        base::refuse_former_data(self.env)?;
        let (app, _held) = self.lock_folder(rule)?;
        match self.settle(&app)? {
            State::Unlocked => {}
            State::Locked => {
                let name = self.wallet_for_unlock(automatic)?;
                self.mount(&app, Key::Wallet(&name))?;
            }
            state => return refuse(state.word()),
        }
        done()
    }

    /// The wallet's name, once slot and entry are there. `automatic`: only while the wallet
    /// is known to be unlocked, so that no password prompt comes up.
    fn wallet_for_unlock(&self, automatic: bool) -> Res<String> {
        let not_set_up = Fail::Code("not-set-up");
        let name = self.wallet.name()?;
        if !self.slot(false)?.ok_or(not_set_up)?.is_ready()? {
            return Err(not_set_up);
        }
        if automatic && self.wallet.is_closed(&name) != Some(false) {
            return refuse("wallet-closed");
        }
        match self.wallet.is_gone(&name, ENTRY) {
            Some(false) => Ok(name),
            Some(true) => Err(not_set_up),
            None => Err(FAILED),
        }
    }

    /// Everything is staged beside a working slot first, and swapped in at the end.
    pub(super) fn add_key(&self) -> Res<J> {
        self.gocryptfs()?;
        self.dialog()?;
        self.wallet.need_all()?;
        base::refuse_former_data(self.env)?;
        let (app, _held) = self.lock_folder(PATIENT)?;
        match self.settle(&app)? {
            State::Locked | State::Unlocked => {}
            state => return refuse(state.word()),
        }
        let name = self.wallet.name()?;
        if !has_wallet_file(&self.at.data, &name) {
            // Enabled, but never made: not a wallet that failed.
            return refuse("wallet-missing");
        }
        let slot = self.slot(true)?.ok_or(OS_ERROR)?;
        slot.clear_leftovers()?;
        let r = slot
            .stage(self.env, &self.at.data)
            .and_then(|()| self.key_the_copy(&name))
            .and_then(|()| slot.swap_in(|| self.wallet.commit(&name)));
        let cleared = slot.clear_new();
        // A wallet that did not answer is not asked again; the next set-up or removal
        // deletes what is staged.
        if r != Err(FAILED) {
            self.wallet.drop_staged(&name);
        }
        r.and(cleared).and_then(|()| done())
    }

    /// Stages a new key in the wallet and has gocryptfs wrap the copy's master key with it.
    fn key_the_copy(&self, name: &str) -> Res<()> {
        self.wallet.write_new(name, ENTRY_NEW)?;
        let ends = Ends {
            stdin: Some(self.wallet.entry_pipe(name, ENTRY_NEW)?),
            stdout: None,
        };
        let config = slot::path(&self.at.data, WALLET_SLOT[2]);
        let argv = contract::rekey(self.gocryptfs()?, &config, self.dialog()?, &self.at.cipher);
        let known = Known {
            config: Some(&config),
            ..Known::default()
        };
        let mut p = self.run.start(&argv, known, ends)?;
        match self.run.wait(&mut *p, None, true)?.unwrap_or(-1) {
            0 => Ok(()),
            code => refuse(contract::exit_error(Phase::Rekey, code)),
        }
    }

    /// The slot goes first in every case; an error after that says that an entry may remain.
    pub(super) fn remove_key(&self) -> Res<J> {
        let _held = self.lock_folder(PATIENT)?;
        if let Some(slot) = self.slot(false)? {
            slot.remove()?;
        }
        let name = self.wallet.name()?;
        self.wallet.remove_entries(&name, AfterStop::NoPrompt)?;
        done()
    }
}

/// Whether kwalletd keeps a file for the wallet `name` (`<data>/kwalletd/<name>.kwl`), under
/// its raw name or with `%20` for a space. A link to a file counts (dotfile managers).
fn has_wallet_file(data: &Path, name: &str) -> bool {
    let is = |name: &str| data.join("kwalletd").join(format!("{name}.kwl")).is_file();
    is(name) || is(&name.replace(' ', "%20"))
}

#[cfg(test)]
#[path = "keyslot_tests.rs"]
mod tests;
