//! The encrypted chat folder as 2.0 may use it today: read-only checks of a mount 1.x made,
//! and `--web-data purge`. Unlocking, locking and setting up are task 039; nothing here
//! runs a tool or changes a mount.
//!
//! `verified` is 1.x vault.py `verified_mount`: under the vault lock, the top-most mount at
//! `<runtime>/hearthwire/vault` must be our own gocryptfs mount of our own cipher folder,
//! open to nobody else, and its root really another file system. Anything else, a dead
//! mount included, is `not-verified`.

use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use hw_core::dirops::Meta;
use hw_core::storage::{APP_DIR, Access, Dirs, Owner, PrivateDir, XdgDirs};

use crate::base::{self, Env, Fail, Held, LockRule, OS_ERROR, Res, Sys, os, refuse};
use crate::frontend::{self, Mode};
use crate::json::J;
use crate::mountinfo::{self, MOUNTINFO, Mount};

const VAULT_DIR: &str = "vault";
const KEYS_DIR: &str = "vault-keys";
const LOCK_FILE: &str = "vault.lock";
/// The KDE Wallet slot of a data folder, and what an interrupted set-up leaves of it.
const WALLET_SLOT: [&str; 3] = ["wallet.conf", "wallet.conf.old", "wallet.conf.new"];

const LOCK: LockRule = LockRule {
    wait: Duration::from_secs(5),
    poll: Duration::from_millis(100),
    tighten: false,
    stoppable: true,
};

/// What tests replace.
#[derive(Debug, Clone)]
pub struct Places {
    pub mountinfo: PathBuf,
    /// Where systemd puts the runtime folder: purge looks there too.
    pub default_runtime: PathBuf,
    pub proc: PathBuf,
    /// Whether a mount root is on another file system than its parent.
    pub other_device: fn(&Meta, &Meta) -> bool,
}

impl Places {
    pub fn real(owner: Owner) -> Self {
        Self {
            mountinfo: MOUNTINFO.into(),
            default_runtime: format!("/run/user/{}", owner.0).into(),
            proc: "/proc".into(),
            other_device: |root, parent| root.dev != parent.dev,
        }
    }
}

/// A verified mount: its root, held together with the vault lock.
#[derive(Debug)]
pub struct Verified {
    pub root: PrivateDir,
    /// The mountpoint's path, for comparing with what `/proc` shows.
    pub path: PathBuf,
    _held: Held,
}

fn real(p: &Path) -> PathBuf {
    std::fs::canonicalize(p).unwrap_or_else(|_| p.to_owned())
}

/// The resolved runtime folder, else `no-runtime-dir`.
fn runtime(dirs: &XdgDirs) -> Res<PathBuf> {
    let missing = Fail::Code("no-runtime-dir");
    let dir = dirs.runtime_dir().map_err(|_| missing)?;
    std::fs::canonicalize(dir).map_err(|_| missing)
}

/// Holds `<runtime>/hearthwire/vault.lock`; gives that folder.
fn vault_lock(env: &Env, runtime: &Path, sys: &dyn Sys) -> Res<(PrivateDir, Held)> {
    let app = env.open(runtime, &[APP_DIR], true)?.ok_or(OS_ERROR)?;
    let held = base::lock(&app, LOCK_FILE, LOCK, sys)?;
    Ok((app, held))
}

/// Whether `m` is our own gocryptfs mount of `cipher`, shared with nobody.
fn is_ours(m: &Mount, cipher: &Path, owner: Owner) -> bool {
    let split = |o: &'_ [u8]| -> Vec<Vec<u8>> { o.split(|b| *b == b',').map(Vec::from).collect() };
    let supers = split(&m.super_options);
    let shared = |o: &Vec<u8>| {
        let name = o.split(|b| *b == b'=').next();
        name == Some(b"allow_other") || name == Some(b"allow_root")
    };
    m.kind == b"fuse.gocryptfs"
        && m.source == cipher.as_os_str().as_bytes()
        && supers.contains(&format!("user_id={}", owner.0).into_bytes())
        && !supers.iter().chain(&split(&m.options)).any(shared)
}

/// The unlocked folder's root, checked (module docs).
pub fn verified(env: &Env, places: &Places, sys: &dyn Sys) -> Res<Verified> {
    let not_verified = Fail::Code("not-verified");
    frontend::mode(env)?;
    let runtime = runtime(&env.dirs)?;
    let path = runtime.join(APP_DIR).join(VAULT_DIR);
    let cipher = real(&env.data()?).join(APP_DIR).join(VAULT_DIR);
    let (app, held) = vault_lock(env, &runtime, sys)?;
    let mounts = mountinfo::read(&places.mountinfo)?;
    let at = |m: &&Mount| m.point == path.as_os_str().as_bytes();
    let top = mounts.iter().rfind(at).ok_or(not_verified)?;
    if !is_ours(top, &cipher, env.owner) {
        return Err(not_verified);
    }
    // A dead mount (ENOTCONN), a link or a stranger's folder: all the same.
    let Ok(Some(root)) = app.child(VAULT_DIR, Access::Read) else {
        return Err(not_verified);
    };
    let same = match (root.meta(), app.meta()) {
        (Ok(r), Ok(a)) => !(places.other_device)(&r, &a),
        _ => true,
    };
    if same {
        return Err(not_verified);
    }
    Ok(Verified {
        root,
        path,
        _held: held,
    })
}

/// Whether anything at all is mounted at the encrypted folder's mountpoint.
pub fn is_mounted(env: &Env, places: &Places) -> Res<bool> {
    let path = runtime(&env.dirs)?.join(APP_DIR).join(VAULT_DIR);
    let mounts = mountinfo::read(&places.mountinfo)?;
    Ok(mounts
        .iter()
        .any(|m| m.point == path.as_os_str().as_bytes()))
}

// --- purge -------------------------------------------------------------------------------

/// The usable runtime folders: the session's and systemd's default.
fn runtimes(env: &Env, places: &Places) -> Vec<PathBuf> {
    let default = [(
        "XDG_RUNTIME_DIR".into(),
        places.default_runtime.clone().into(),
    )];
    let default = XdgDirs::from_vars(default, env.owner);
    let mut out: Vec<PathBuf> = [&env.dirs, &default]
        .iter()
        .filter_map(|d| runtime(d).ok())
        .collect();
    out.dedup();
    out
}

/// `--web-data purge` (the uninstaller): deletes the encrypted folder with every saved
/// sign-in and its key slots. Refused while anything is mounted at a mountpoint of ours or
/// from the cipher folder, or while something odd stands in the way (then nothing goes).
///
/// The KDE Wallet entry is 039's: when this folder had a wallet slot, the reply after the
/// delete is `wallet-failed`, 1.x's code for "only the wallet entry may remain". App mode
/// never touches the wallet, as in 1.x.
pub fn purge(env: &Env, places: &Places, sys: &dyn Sys) -> Res<J> {
    base::refuse_former_data(env)?;
    let runtimes = runtimes(env, places);
    let app_mode = frontend::mode(env)? == Mode::App;
    // With the vault lock, so an unlock cannot race the delete.
    let _held = match runtimes.first() {
        Some(r) => Some(vault_lock(env, r, sys)?),
        None => None,
    };
    let data = env.data()?;
    let below = |base: &Path| base.join(APP_DIR).join(VAULT_DIR);
    let ciphers = [below(&data), below(&real(&data))];
    let is = |field: &[u8], p: &Path| field == p.as_os_str().as_bytes();
    let mounted = |m: &Mount| {
        ciphers.iter().any(|c| is(&m.source, c)) || runtimes.iter().any(|r| is(&m.point, &below(r)))
    };
    if mountinfo::read(&places.mountinfo)?.iter().any(mounted) {
        return refuse("not-locked");
    }

    let removed =
        |names: Vec<&str>| Ok(J::obj([("ok", J::Bool(true)), ("removed", J::strs(names))]));
    let Some(base) = env.open(&data, &[], false)? else {
        return removed(Vec::new());
    };
    let Some(app) = base.child(APP_DIR, Access::Read)? else {
        return removed(Vec::new());
    };
    // Everything is looked at before anything is deleted.
    let mut present = Vec::new();
    let mut wallet = false;
    for name in [VAULT_DIR, KEYS_DIR] {
        if let Some(dir) = app.child(name, Access::Read)? {
            let ours = |m: Meta| m.is_file() && m.uid == env.owner.0;
            let slot = |n: &&str| dir.stat_at(n).ok().flatten().is_some_and(ours);
            wallet |= name == KEYS_DIR && WALLET_SLOT.iter().any(slot);
            present.push(name);
        }
    }
    for name in &present {
        app.remove_tree(name.as_ref())?;
    }
    let _ = base.rmdir_at(APP_DIR); // Not empty: other files of ours stay.
    if wallet && !app_mode {
        return refuse("wallet-failed");
    }
    removed(present)
}

/// The mount root's folder `path` as the kernel names it, checked against its handle.
pub(crate) fn resolved(path: &Path, dir: &PrivateDir) -> Res<PathBuf> {
    let by_path = os(hw_core::dirops::stat(path))?;
    if !by_path.same(&os(dir.meta())?) {
        return Err(OS_ERROR);
    }
    os(std::fs::canonicalize(path))
}

#[cfg(test)]
#[path = "vaultmount_tests.rs"]
pub(crate) mod tests;
