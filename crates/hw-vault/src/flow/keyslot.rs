//! The operations on the key slot: `add-key`, `remove-key`, `unlock --method wallet` and
//! `auto-unlock` (1.x core/vault.py `add_key` and what follows it), the same steps for either
//! store of the key (store.rs).

use hw_desktop::base::{self, Fail, LockRule, OS_ERROR, Res, refuse};
use hw_desktop::json::J;
use hw_desktop::vaultmount::LOCK;

use super::{Key, PATIENT, State, Vault, done};
use crate::contract::{self, Known, Phase};
use crate::programs::Ends;
use crate::slot::{self, Slot, WRITE_FAILED};
use crate::store::{AfterStop, FAILED, Reading, Store};
use crate::walletcontract::ENTRY_NEW;

impl Vault<'_> {
    pub(super) fn slot(&self, create: bool) -> Res<Option<Slot>> {
        Slot::open(self.env, &self.at.data, self.keeper.slot(), create)
    }

    pub(super) fn unlock_wallet(&self) -> Res<J> {
        self.open_with_wallet(PATIENT, false)
    }

    pub(super) fn auto_unlock(&self) -> Res<J> {
        self.open_with_wallet(LOCK, true)
    }

    fn open_with_wallet(&self, rule: LockRule, automatic: bool) -> Res<J> {
        self.need_mount()?;
        self.keeper.need()?;
        base::refuse_former_data(self.env)?;
        let (app, _held) = self.lock_folder(rule)?;
        match self.settle(&app)? {
            State::Unlocked => {}
            State::Locked => {
                let reading = self.reading(automatic)?;
                self.mount(&app, Key::Slot(&reading))?;
            }
            state => return refuse(state.word()),
        }
        done()
    }

    /// How gocryptfs gets the key, once slot and entry are there. `automatic`: only when no
    /// password prompt comes up.
    fn reading(&self, automatic: bool) -> Res<Reading> {
        let not_set_up = Fail::Code("not-set-up");
        let store = self.keeper.open()?;
        if !self.slot(false)?.ok_or(not_set_up)?.is_ready()? {
            return Err(not_set_up);
        }
        store.reading(automatic)
    }

    /// Everything is staged beside a working slot first, and swapped in at the end.
    pub(super) fn add_key(&self) -> Res<J> {
        self.gocryptfs()?;
        self.dialog()?;
        self.keeper.need_all()?;
        base::refuse_former_data(self.env)?;
        let (app, _held) = self.lock_folder(PATIENT)?;
        match self.settle(&app)? {
            State::Locked | State::Unlocked => {}
            state => return refuse(state.word()),
        }
        let store = self.keeper.open()?;
        store.takes_a_key(&self.at.data)?;
        let slot = self.slot(true)?.ok_or(OS_ERROR)?;
        slot.clear_leftovers()?;
        // A failure leaves no copy, and no key was made: the store is not asked, so no prompt
        // comes up.
        slot.stage(self.env, &self.at.data)?;
        let r = self
            .key_the_copy(&*store)
            .and_then(|()| slot.swap_in(|| store.commit()));
        let cleared = slot.clear_new();
        // A store that did not answer is not asked again; the next set-up or removal
        // deletes what is staged.
        if r != Err(FAILED) {
            store.drop_staged();
        }
        r.and(cleared)?;
        // The old key is overwritten by now, so the new slot stays: it works as soon as the
        // second entry is gone.
        if !store.is_settled() {
            return Err(WRITE_FAILED);
        }
        done()
    }

    /// Stages a new key in the store and has gocryptfs wrap the copy's master key with it.
    fn key_the_copy(&self, store: &dyn Store) -> Res<()> {
        store.write_new(ENTRY_NEW)?;
        let ends = Ends {
            stdin: Some(store.entry_pipe(ENTRY_NEW)?),
            stdout: None,
        };
        let [_, _, copy] = self.keeper.slot();
        let config = slot::path(&self.at.data, copy);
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
        let store = self.keeper.open()?;
        store.remove_entries(AfterStop::NoPrompt)?;
        done()
    }
}

#[cfg(test)]
#[path = "keyslot_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "keyring_tests.rs"]
mod keyring_tests;
