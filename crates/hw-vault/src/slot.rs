//! The files of a key slot in `<data>/hearthwire/vault-keys` (0700): a copy of
//! `gocryptfs.conf` whose master key is wrapped with the key in its store (store.rs). No tool runs
//! here. gocryptfs rewrites every config as 0400, and only such a file of ours is a slot.

use std::path::{Path, PathBuf};

use hw_core::dirops;
use hw_core::storage::{APP_DIR, FILE_MODE, PrivateDir};
use hw_desktop::base::{self, Env, Fail, OS_ERROR, Res, open_read, os, refuse};
use hw_desktop::vaultmount::{KEYS_DIR, VAULT_DIR};

use crate::contract::CONF_FILE;

const SLOT_MODE: u32 = 0o400;
/// Far above any `gocryptfs.conf`.
const MAX_CONF: u64 = 64 * 1024;

pub const WRITE_FAILED: Fail = Fail::Code("wallet-write-failed");

/// One slot's names (`Keeper::slot`) in the opened key folder.
pub struct Slot {
    keys: PrivateDir,
    /// The slot gocryptfs mounts with.
    file: &'static str,
    /// The one before it, while a set-up swaps.
    old: &'static str,
    /// The copy being keyed.
    new: &'static str,
}

/// The path of `name` in the key folder, as gocryptfs gets it.
pub fn path(data: &Path, name: &str) -> PathBuf {
    data.join(APP_DIR).join(KEYS_DIR).join(name)
}

/// Whether the key folder holds one of these slot files: a regular file of ours. Only then
/// does the entry belong to this data folder.
pub fn holds(keys: &PrivateDir, names: [&str; 3]) -> bool {
    let ours = |m: dirops::Meta| m.is_file() && m.uid == keys.owner().0;
    let is = |name: &str| keys.stat_at(name).ok().flatten().is_some_and(ours);
    names.into_iter().any(is)
}

impl Slot {
    /// `None` when there is no key folder and not `create`.
    pub fn open(
        env: &Env,
        data: &Path,
        names: [&'static str; 3],
        create: bool,
    ) -> Res<Option<Self>> {
        let [file, old, new] = names;
        let keys = env.open(data, &[APP_DIR, KEYS_DIR], create)?;
        Ok(keys.map(|keys| Self {
            keys,
            file,
            old,
            new,
        }))
    }

    /// Whether gocryptfs may mount with it.
    pub fn is_ready(&self) -> Res<bool> {
        let m = os(self.keys.stat_at(self.file))?;
        let owner = self.keys.owner().0;
        Ok(m.is_some_and(|m| m.is_file() && m.uid == owner && m.perm() == SLOT_MODE))
    }

    fn exists(&self) -> Res<bool> {
        Ok(os(self.keys.stat_at(self.file))?.is_some())
    }

    /// Deletes the copy and what gocryptfs writes beside it.
    pub fn clear_new(&self) -> Res<()> {
        self.delete(self.new)?;
        self.delete(&format!("{}.tmp", self.new))
    }

    /// Clears what an interrupted set-up left. Of two slots the current one is the newer.
    pub fn clear_leftovers(&self) -> Res<()> {
        self.clear_new()?;
        if self.exists()? {
            self.delete(self.old)?;
        }
        Ok(())
    }

    pub fn remove(&self) -> Res<()> {
        self.clear_new()?;
        self.delete(self.old)?;
        self.delete(self.file)
    }

    fn delete(&self, name: &str) -> Res<()> {
        match os(self.keys.stat_at(name))? {
            Some(m) if m.is_dir() => refuse("not-directory"),
            _ => base::delete(&self.keys, name),
        }
    }

    /// Copies `gocryptfs.conf` to the staged name. Its master key is wrapped with the
    /// passphrase; the copy is as private as the file itself.
    pub fn stage(&self, env: &Env, data: &Path) -> Res<()> {
        let absent = Fail::Code("absent");
        let cipher = env.open(data, &[APP_DIR, VAULT_DIR], false)?;
        let conf = open_read(&cipher.ok_or(absent)?, CONF_FILE)?;
        let (file, m) = conf.ok_or(absent)?;
        if !m.is_file() || m.uid != env.owner.0 {
            return Err(OS_ERROR);
        }
        let text = os(dirops::read_capped(&file, MAX_CONF))?.unwrap_or_default();
        if text.is_empty() {
            return Err(OS_ERROR);
        }
        let made = self.keys.create_at(self.new, &text, FILE_MODE);
        made.map_err(|_| WRITE_FAILED)
    }

    /// Makes the keyed copy 0400 and has it on the disk.
    fn seal_new(&self) -> Res<()> {
        let sealed = || -> Res<()> {
            let (file, m) = open_read(&self.keys, self.new)?.ok_or(OS_ERROR)?;
            if !m.is_file() || m.uid != self.keys.owner().0 || m.size == 0 {
                return Err(OS_ERROR);
            }
            os(dirops::chmod(&file, SLOT_MODE))?;
            os(file.sync_all())
        };
        sealed().map_err(|_| WRITE_FAILED)
    }

    /// Puts the keyed copy in the slot's place and keeps the old slot beside it until `then`
    /// is done. If anything fails the old slot is back, or there is none, as before.
    pub fn swap_in(&self, then: impl FnOnce() -> Res<()>) -> Res<()> {
        self.seal_new()?;
        let had_old = self.exists()?;
        let swapped = (|| {
            if had_old {
                self.keys.rename_at(self.file, self.old)?;
            }
            #[cfg(test)]
            tests::between(&self.keys);
            self.keys.rename_at(self.new, self.file)?;
            self.keys.sync()
        })();
        let done = swapped.map_err(|_| WRITE_FAILED).and_then(|()| then());
        if done.is_err() {
            // One rename, or one unlink: whichever step failed, no moment is without a slot
            // that had one.
            let _ = if had_old {
                self.keys.rename_at(self.old, self.file)
            } else {
                self.keys.unlink_at(self.file)
            };
        } else {
            self.delete(self.old)?;
        }
        let _ = self.keys.sync();
        done
    }
}

#[cfg(test)]
#[path = "slot_tests.rs"]
mod tests;
