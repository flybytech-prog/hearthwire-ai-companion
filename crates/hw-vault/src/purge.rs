//! `--web-data purge`, for the uninstaller: deletes the encrypted folder with every saved
//! sign-in, its key slots and the key in KDE Wallet (1.x core/vault.py `purge`).
//!
//! It runs as every `--vault` operation: in a worker that finishes also when the front is
//! killed. Unlike 1.x it says ok only once the wallet entry is known to be gone; else the
//! slot's file stays, so that another run tries again.

use std::path::{Path, PathBuf};

use hw_core::storage::{APP_DIR, Access, XdgDirs};
use hw_desktop::base::{self, Env, Res, check_stop, real_path, refuse};
use hw_desktop::frontend::{self, Mode};
use hw_desktop::json::J;
use hw_desktop::mountinfo::{self, Mount};
use hw_desktop::vaultmount::{
    self, KEYS_DIR, LOCK, Places, VAULT_DIR, WALLET_SLOT, is_from, runtime, vault_lock,
};

use crate::programs::{Kit, Programs};
use crate::store::{AfterStop, FAILED, Store as _};
use crate::wallet::Wallet;

/// The usable runtime folders: the session's and systemd's default.
fn runtimes(env: &Env, places: &Places) -> Vec<PathBuf> {
    let default = places.default_runtime.clone();
    let default = [("XDG_RUNTIME_DIR".into(), default.into())];
    let default = XdgDirs::from_vars(default, env.owner);
    let mut out: Vec<PathBuf> = runtime(&env.dirs).into_iter().collect();
    out.extend(runtime(&default).ok().filter(|d| !out.contains(d)));
    out
}

fn below(base: &Path) -> PathBuf {
    base.join(APP_DIR).join(VAULT_DIR)
}

/// Refused while anything is mounted at a mountpoint of ours or from the cipher folder, or
/// while something odd stands in the way, or when a stop came: then nothing goes. After the
/// first delete a stop only skips the overwrite of the entry.
pub fn purge(env: &Env, places: &Places, kit: &dyn Kit) -> Res<J> {
    base::refuse_former_data(env)?;
    let mode = frontend::mode(env)?;
    let runtimes = runtimes(env, places);
    // With the vault lock, so an unlock cannot race the delete.
    let _held = match runtimes.first() {
        Some(r) => Some(vault_lock(env, r, LOCK, kit)?),
        None => None,
    };
    let data = env.data()?;
    let ciphers = [below(&data), below(&real_path(&data))];
    let points: Vec<PathBuf> = runtimes.iter().map(|r| below(r)).collect();
    let mounted = |m: &Mount| {
        ciphers.iter().any(|c| is_from(m, c)) || points.iter().any(|p| vaultmount::is_at(m, p))
    };
    if mountinfo::read(&places.mountinfo)?.iter().any(mounted) {
        return refuse("not-locked");
    }

    let mut removed = Vec::new();
    let reply = |removed| J::obj([("ok", J::Bool(true)), ("removed", J::strs(removed))]);
    let Some(base) = env.open(&data, &[], false)? else {
        return Ok(reply(removed));
    };
    let Some(app) = base.child(APP_DIR, Access::Read)? else {
        return Ok(reply(removed));
    };
    // Everything is looked at before anything is deleted.
    let vault = app.child(VAULT_DIR, Access::Read)?;
    let keys = app.child(KEYS_DIR, Access::Read)?;
    let slot = keys.as_ref().is_some_and(|k| holds(k, WALLET_SLOT));
    check_stop(kit)?;
    if vault.is_some() {
        app.remove_tree(VAULT_DIR.as_ref())?;
        removed.push(VAULT_DIR);
    }
    // The app never touches KDE Wallet: that entry is the widget's.
    let entry = slot && mode == Mode::Plasma && {
        let wallet = Wallet::new(Programs { env, mode, kit });
        let store = wallet.open().map_err(|_| FAILED)?;
        store.remove_entries(AfterStop::MayAsk)?
    };
    if keys.is_some() {
        app.remove_tree(KEYS_DIR.as_ref())?;
        removed.push(KEYS_DIR);
    }
    if entry {
        removed.push("wallet-entry");
    }
    let _ = base.rmdir_at(APP_DIR); // Not empty: other files of ours stay.
    Ok(reply(removed))
}

/// Whether the key folder holds one of these slot files: a regular file of ours. Only then
/// does the entry belong to this data folder.
pub fn holds(keys: &hw_core::storage::PrivateDir, names: [&str; 3]) -> bool {
    let ours = |m: hw_core::dirops::Meta| m.is_file() && m.uid == keys.owner().0;
    let is = |name: &str| keys.stat_at(name).ok().flatten().is_some_and(ours);
    names.into_iter().any(is)
}

#[cfg(test)]
#[path = "purge_tests.rs"]
mod tests;
