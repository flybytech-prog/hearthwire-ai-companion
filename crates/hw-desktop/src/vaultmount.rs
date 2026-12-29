//! The encrypted chat folder's places, its lock and the one check of its mount, for every
//! command that uses it. Unlocking, locking, setting up and `--web-data purge` are in
//! hw-vault (039), on the same functions; nothing here runs a tool or changes a mount.
//!
//! `verified` is 1.x vault.py `verified_mount`: under the vault lock, the top-most mount at
//! `<runtime>/hearthwire/vault` must be our own gocryptfs mount of our own cipher folder,
//! open to nobody else, and its root really another file system. Anything else, a dead
//! mount included, is `not-verified`.

use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use hw_core::dirops::Meta;
use hw_core::storage::{APP_DIR, Dirs, Owner, PrivateDir, XdgDirs};

use crate::base::{self, Env, Fail, Held, LockRule, OS_ERROR, Res, Sys, os, real_path};
use crate::frontend;
use crate::mountinfo::{self, MOUNTINFO, Mount};

pub const VAULT_DIR: &str = "vault";
pub const KEYS_DIR: &str = "vault-keys";
const LOCK_FILE: &str = "vault.lock";
/// The KDE Wallet slot of a data folder, and what an interrupted set-up leaves of it.
pub const WALLET_SLOT: [&str; 3] = ["wallet.conf", "wallet.conf.old", "wallet.conf.new"];
/// The same for the app's keyring slot.
pub const KEYRING_SLOT: [&str; 3] = [
    "secret-service.conf",
    "secret-service.conf.old",
    "secret-service.conf.new",
];

pub const LOCK: LockRule = LockRule {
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
    /// Opens the mountpoint below the app folder.
    pub open_root: fn(&PrivateDir) -> io::Result<PrivateDir>,
}

impl Places {
    pub fn real(owner: Owner) -> Self {
        Self {
            mountinfo: MOUNTINFO.into(),
            default_runtime: format!("/run/user/{}", owner.0).into(),
            proc: "/proc".into(),
            other_device: |root, parent| root.dev != parent.dev,
            open_root: |app| app.open_dir_os(VAULT_DIR.as_ref()),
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

/// Where the encrypted folder is, links resolved.
#[derive(Debug, Clone)]
pub struct Paths {
    /// The base of the data folder.
    pub data: PathBuf,
    pub cipher: PathBuf,
    pub runtime: PathBuf,
    pub mountpoint: PathBuf,
}

pub fn paths(env: &Env) -> Res<Paths> {
    let runtime = runtime(&env.dirs)?;
    let data = real_path(&env.data()?);
    let below = |base: &Path| base.join(APP_DIR).join(VAULT_DIR);
    Ok(Paths {
        cipher: below(&data),
        mountpoint: below(&runtime),
        data,
        runtime,
    })
}

/// The resolved runtime folder, else `no-runtime-dir`.
pub fn runtime(dirs: &XdgDirs) -> Res<PathBuf> {
    let missing = Fail::Code("no-runtime-dir");
    let dir = dirs.runtime_dir().map_err(|_| missing)?;
    std::fs::canonicalize(dir).map_err(|_| missing)
}

/// Holds `<runtime>/hearthwire/vault.lock`; gives that folder.
pub fn vault_lock(
    env: &Env,
    runtime: &Path,
    rule: LockRule,
    sys: &dyn Sys,
) -> Res<(PrivateDir, Held)> {
    let app = env.open(runtime, &[APP_DIR], true)?.ok_or(OS_ERROR)?;
    let held = base::lock(&app, LOCK_FILE, rule, sys)?;
    Ok((app, held))
}

pub fn is_at(m: &Mount, point: &Path) -> bool {
    m.point == point.as_os_str().as_bytes()
}

/// The top-most mount at `point`.
pub fn top_mount(places: &Places, point: &Path) -> Res<Option<Mount>> {
    let mounts = mountinfo::read(&places.mountinfo)?;
    Ok(mounts.into_iter().rfind(|m| is_at(m, point)))
}

/// What is behind the mountpoint while something is mounted there.
#[derive(Debug)]
pub enum Root {
    /// A folder of ours on a file system of its own.
    Ours(PrivateDir),
    /// The mount's program is gone (ENOTCONN).
    Dead,
    /// Anything else: a link, a stranger's folder, no other file system.
    Odd,
}

pub fn mount_root(app: &PrivateDir, places: &Places) -> Root {
    const ENOTCONN: i32 = 107;
    let root = match (places.open_root)(app) {
        Ok(root) => root,
        Err(e) if e.raw_os_error() == Some(ENOTCONN) => return Root::Dead,
        Err(_) => return Root::Odd,
    };
    match (root.meta(), app.meta()) {
        (Ok(r), Ok(a)) if r.uid == app.owner().0 && (places.other_device)(&r, &a) => {
            Root::Ours(root)
        }
        _ => Root::Odd,
    }
}

/// Whether the mount table's source of `m` names `cipher`. gocryptfs writes its cipher
/// folder there with a `_` for every `,` (mount.go: a comma would start another mount
/// option; seen with 2.6.1, the same code in 2.7.0), so `a,b` and `a_b` look the same.
pub fn is_from(m: &Mount, cipher: &Path) -> bool {
    let path = cipher.as_os_str().as_bytes();
    let written = path.iter().map(|b| if *b == b',' { b'_' } else { *b });
    m.source == path || m.source.iter().copied().eq(written)
}

/// Whether something is mounted from the encrypted folder of `data`, at any place in our mount
/// table, or at one of `points`: then nothing of that folder may be deleted.
pub fn is_in_use(places: &Places, data: &Path, points: &[PathBuf]) -> Res<bool> {
    let ciphers = [data.to_owned(), real_path(data)].map(|d| d.join(APP_DIR).join(VAULT_DIR));
    let used =
        |m: &Mount| ciphers.iter().any(|c| is_from(m, c)) || points.iter().any(|p| is_at(m, p));
    Ok(mountinfo::read(&places.mountinfo)?.iter().any(used))
}

/// Whether `m` is a gocryptfs mount of `cipher`, whoever may use it.
pub fn is_of(m: &Mount, cipher: &Path) -> bool {
    m.kind == b"fuse.gocryptfs" && is_from(m, cipher)
}

/// Whether `m` is our own gocryptfs mount of `cipher`, shared with nobody.
pub fn is_ours(m: &Mount, cipher: &Path, owner: Owner) -> bool {
    let split = |o: &'_ [u8]| -> Vec<Vec<u8>> { o.split(|b| *b == b',').map(Vec::from).collect() };
    let supers = split(&m.super_options);
    let shared = |o: &Vec<u8>| {
        let name = o.split(|b| *b == b'=').next();
        name == Some(b"allow_other") || name == Some(b"allow_root")
    };
    is_of(m, cipher)
        && supers.contains(&format!("user_id={}", owner.0).into_bytes())
        && !supers.iter().chain(&split(&m.options)).any(shared)
}

/// The unlocked folder's root, checked (module docs).
pub fn verified(env: &Env, places: &Places, sys: &dyn Sys) -> Res<Verified> {
    let not_verified = Fail::Code("not-verified");
    frontend::mode(env)?;
    let at = paths(env)?;
    let (app, held) = vault_lock(env, &at.runtime, LOCK, sys)?;
    let top = top_mount(places, &at.mountpoint)?.ok_or(not_verified)?;
    if !is_ours(&top, &at.cipher, env.owner) {
        return Err(not_verified);
    }
    let Root::Ours(root) = mount_root(&app, places) else {
        return Err(not_verified);
    };
    Ok(Verified {
        root,
        path: at.mountpoint,
        _held: held,
    })
}

/// Whether anything at all is mounted at the encrypted folder's mountpoint.
pub fn is_mounted(env: &Env, places: &Places) -> Res<bool> {
    let path = runtime(&env.dirs)?.join(APP_DIR).join(VAULT_DIR);
    Ok(top_mount(places, &path)?.is_some())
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
