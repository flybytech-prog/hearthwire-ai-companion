//! Locks (plan §2.1 hw-core, §2.5).
//!
//! 1. `FileLock`: an exclusive `flock` on `$XDG_RUNTIME_DIR/hearthwire/<name>` (1.x
//!    `core/locking.py`): the folder and the file follow the storage rules (0700/0600,
//!    `O_NOFOLLOW`, owner check); the lock is polled every 100 ms until the timeout (1.x:
//!    30 s default, poll 0.1 s); a timeout is the fixed `LockError::Timeout`. The lock
//!    ends when the guard drops (closing the descriptor releases the flock).
//! 2. `MkdirLock`: other tools' directory locks, taken before Hearthwire refreshes a
//!    credential (plan §2.5): Claude Code's `<home>/.oauth_refresh.lock` and its
//!    `<home resolved>.lock` (proper-lockfile's, which Omarchy's account switch takes too;
//!    `ToolLock::login_folder` makes it, 037d). `mkdir` is the atomic take. A symlink, a non-folder or a folder of
//!    another uid at the lock path is refused, never removed. 1.x had no mkdir lock.
//!    - Hearthwire's own takers are serialised: a `FileLock` (flock) in the runtime folder
//!      (`guard`) is held from before the first `mkdir` until the `MkdirLock` drops. A
//!      flock cannot go stale, so two Hearthwire processes never both hold the lock.
//!    - Stale takeover (036 review M2, audit M1): a lock folder whose mtime is older than
//!      `rules.stale` looks stale. It is removed only after it was seen stale twice, with
//!      the same device, inode and mtime, at least `stale / 2` apart (monotonic clock),
//!      and looked at once more just before the `rmdir`. Only an empty folder is removed.
//!    - The holder refreshes the mtime every `stale / 4` (a woken-up holder touches its
//!      lock before any taker's second look, see the suspend note in build.md).
//!    - What stays open: a foreign taker (Claude Code's `proper-lockfile`) has its own
//!      remove-then-mkdir step. Between our last look and our `rmdir` it can replace the
//!      folder, and then our `rmdir` removes its fresh, empty lock. The window is a few
//!      system calls wide. `MkdirLock::still_held` (call it right before writing the
//!      credential) and compare-before-write stay the last line of defence.
//!    - The held folder is known by device, inode **and birth time** (`statx`, 036 audit
//!      N2): a file system that hands a freed inode number to the next `mkdir` (ext4) can
//!      give a foreign taker's new folder our inode number, but not our birth time. Where
//!      the birth time is not reported, the lock is not taken (`Unavailable`, the fresh
//!      folder is removed again) and `still_held` says `Lost`: fail closed. `still_held`,
//!      `Drop` and the toucher all compare the full identity.
//!    - The second stale look waits `stale / 2` plus a margin of `stale / 10` (audit I-b).
//!    - Each lock path has one fixed guard name (the tool's prefix and a hash of the lock
//!      path, `guard_name`; 037 review-a I2: one guard per home, so two accounts refresh
//!      side by side) and the locks of one refresh are taken in one fixed order (audit
//!      I-a): use `ToolLock::claude_refresh` and `ToolLock::login_folder` (each pairs the
//!      lock path with its guard), the `<home resolved>.lock` outside, the
//!      `.oauth_refresh.lock` inside (`hw_providers::refresh`).
//! 3. `SharedFlock`: a shared `flock` on another tool's existing lock file (037d:
//!    Omarchy's `accounts/.claude.lock`, taken shared by its readers and exclusive by its
//!    writers). Read-only, never created, no link followed, a regular file of the session
//!    user; polled every 100 ms until the timeout.

use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime};

use rustix::fs::{AtFlags, FileType, FlockOperation, Mode, OFlags, Timespec, Timestamps};
use rustix::io::Errno;

use crate::storage::{
    APP_DIR, Access, Dirs, FILE_MODE, Owner, PrivateDir, StorageError, plain_name,
};

/// 1.x `_POLL_INTERVAL`.
pub const POLL: Duration = Duration::from_millis(100);
/// 1.x `credential_lock` / `read_lock` default timeout.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LockError {
    /// Another process held the lock until the timeout.
    Timeout,
    /// The mkdir lock folder is no longer the one we made (`MkdirLock::still_held`).
    Lost,
    /// No private place for the lock (no runtime folder, a symlink, a foreign file...).
    Unavailable(StorageError),
}

pub const MSG_LOCK_TIMEOUT: &str = "another process held the lock for too long";
pub const MSG_LOCK_UNAVAILABLE: &str = "the lock could not be taken safely";
pub const MSG_LOCK_LOST: &str = "another process took over the lock";

impl LockError {
    pub fn message(self) -> &'static str {
        match self {
            Self::Timeout => MSG_LOCK_TIMEOUT,
            Self::Lost => MSG_LOCK_LOST,
            Self::Unavailable(_) => MSG_LOCK_UNAVAILABLE,
        }
    }
}

/// `$XDG_RUNTIME_DIR/hearthwire`, created 0700 when missing.
fn runtime_app_dir(dirs: &dyn Dirs) -> Result<PrivateDir, LockError> {
    let runtime = dirs.runtime_dir().map_err(LockError::Unavailable)?;
    PrivateDir::open(&runtime, &[APP_DIR], Access::Write, Owner::current())
        .map_err(LockError::Unavailable)?
        .ok_or(LockError::Unavailable(StorageError::Io))
}

fn unavailable(e: Errno) -> LockError {
    LockError::Unavailable(if e == Errno::LOOP {
        StorageError::Symlink
    } else {
        StorageError::Io
    })
}

/// A held `flock`. Dropping it releases the lock.
#[derive(Debug)]
pub struct FileLock {
    _file: File,
}

impl FileLock {
    /// Takes `$XDG_RUNTIME_DIR/hearthwire/<name>` exclusively, waiting up to `timeout`.
    pub fn acquire(dirs: &dyn Dirs, name: &str, timeout: Duration) -> Result<Self, LockError> {
        Self::acquire_in(&runtime_app_dir(dirs)?, name, timeout)
    }

    /// Takes `<dir>/<name>` exclusively (the lock file is created 0600 when missing).
    pub fn acquire_in(dir: &PrivateDir, name: &str, timeout: Duration) -> Result<Self, LockError> {
        plain_name(name).map_err(LockError::Unavailable)?;
        let fd = rustix::fs::openat(
            dir.fd(),
            name,
            OFlags::RDWR | OFlags::CREATE | OFlags::NOFOLLOW | OFlags::NOCTTY | OFlags::CLOEXEC,
            Mode::from_raw_mode(FILE_MODE),
        )
        .map_err(unavailable)?;
        let st = rustix::fs::fstat(&fd).map_err(unavailable)?;
        if FileType::from_raw_mode(st.st_mode) != FileType::RegularFile {
            return Err(LockError::Unavailable(StorageError::WrongType));
        }
        if st.st_uid != dir.owner().0 {
            return Err(LockError::Unavailable(StorageError::NotOwned));
        }
        if st.st_mode & 0o7777 != FILE_MODE {
            rustix::fs::fchmod(&fd, Mode::from_raw_mode(FILE_MODE)).map_err(unavailable)?;
        }
        let deadline = Instant::now() + timeout;
        loop {
            match rustix::fs::flock(&fd, FlockOperation::NonBlockingLockExclusive) {
                Ok(()) => {
                    return Ok(Self {
                        _file: File::from(fd),
                    });
                }
                Err(e) if e == Errno::WOULDBLOCK || e == Errno::AGAIN || e == Errno::ACCESS => {}
                Err(e) => return Err(unavailable(e)),
            }
            let now = Instant::now();
            if now >= deadline {
                return Err(LockError::Timeout);
            }
            std::thread::sleep(POLL.min(deadline - now));
        }
    }
}

/// A held shared `flock` on another tool's lock file (037d: Omarchy's registry lock
/// `accounts/.claude.lock`, which its readers take shared). Dropping it releases it.
#[derive(Debug)]
pub struct SharedFlock {
    _file: File,
}

impl SharedFlock {
    /// Takes `path` shared, waiting up to `timeout` while another process holds it
    /// exclusively. `Ok(None)`: there is no such file (nobody to agree with). The file is
    /// opened read-only, never created, never through a link (`O_NOFOLLOW`), without
    /// blocking (a FIFO never hangs), and must be a regular file of `owner`; else
    /// `Unavailable`. A timeout is `Timeout`.
    pub fn acquire_foreign(
        path: &Path,
        owner: Owner,
        timeout: Duration,
    ) -> Result<Option<Self>, LockError> {
        let fd = match rustix::fs::open(
            path,
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::NOCTTY | OFlags::CLOEXEC,
            Mode::empty(),
        ) {
            Ok(fd) => fd,
            Err(Errno::NOENT) => return Ok(None),
            Err(e) => return Err(unavailable(e)),
        };
        let st = rustix::fs::fstat(&fd).map_err(unavailable)?;
        if FileType::from_raw_mode(st.st_mode) != FileType::RegularFile {
            return Err(LockError::Unavailable(StorageError::WrongType));
        }
        if st.st_uid != owner.0 {
            return Err(LockError::Unavailable(StorageError::NotOwned));
        }
        let deadline = Instant::now() + timeout;
        loop {
            match rustix::fs::flock(&fd, FlockOperation::NonBlockingLockShared) {
                Ok(()) => {
                    return Ok(Some(Self {
                        _file: File::from(fd),
                    }));
                }
                Err(e) if e == Errno::WOULDBLOCK || e == Errno::AGAIN => {}
                Err(e) => return Err(unavailable(e)),
            }
            // A writer holds it: poll until the wait is over.
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(LockError::Timeout);
            }
            std::thread::sleep(POLL.min(left));
        }
    }
}

/// The stale and wait rules of a mkdir lock.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MkdirRules {
    /// A lock folder older than this (mtime) looks stale; it is taken over only after it
    /// was seen stale twice, `stale / 2` apart (module docs).
    pub stale: Duration,
    /// How long `acquire` waits in all (the guard flock and the lock folder).
    pub timeout: Duration,
    pub poll: Duration,
}

impl MkdirRules {
    /// Claude Code (`proper-lockfile` defaults: stale 10 s, mtime update every 5 s) and the
    /// 1.x lock timeout (30 s, poll 0.1 s). Omarchy's `<home>.lock` uses the same rules.
    pub const DEFAULT: Self = Self {
        stale: Duration::from_secs(10),
        timeout: DEFAULT_TIMEOUT,
        poll: POLL,
    };
}

/// The guard flock (in `$XDG_RUNTIME_DIR/hearthwire/`) of Claude Code's refresh lock:
/// the name's prefix; `ToolLock` adds the lock path's fixed hash (037 review-a I2).
pub const CLAUDE_REFRESH_GUARD: &str = "claude-refresh.lock";
/// The guard flock of a login folder's `<folder>.lock` (the prefix, as above; the name
/// is the one of 036).
pub const LOGIN_FOLDER_GUARD: &str = "omarchy-home.lock";

/// FNV-1a, 64 bits: a fixed, short name for a path (no crate). A collision only makes
/// two homes share one guard, which serialises them as one global guard did: never
/// unsafe, only slower.
fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

/// The guard flock of the lock at `path` for the tool whose guard is `tool_guard`
/// (`CLAUDE_REFRESH_GUARD`, `LOGIN_FOLDER_GUARD`): `<prefix>-<16 hex>.lock`, the hex over
/// the lock path with its folder resolved (a linked folder names the same lock). Fixed
/// per tool and path, never chosen by a caller (audit I-a), so the takers of one lock in
/// any Hearthwire process share one guard, and two homes never wait on each other.
pub fn guard_name(tool_guard: &str, path: &Path) -> String {
    let prefix = tool_guard.strip_suffix(".lock").unwrap_or(tool_guard);
    let canon = match (path.parent(), path.file_name()) {
        (Some(dir), Some(name)) => {
            std::fs::canonicalize(dir).map_or_else(|_| path.to_path_buf(), |d| d.join(name))
        }
        _ => path.to_path_buf(),
    };
    format!(
        "{prefix}-{:016x}.lock",
        fnv1a64(canon.as_os_str().as_encoded_bytes())
    )
}

/// Claude Code's refresh lock for the config folder `home` (`~/.claude`).
pub fn claude_refresh_lock(home: &Path) -> PathBuf {
    home.join(".oauth_refresh.lock")
}

/// The `<folder>.lock` next to `home`: the folder path plus `.lock` (`~/.claude.lock`).
/// Claude Code (proper-lockfile) and Omarchy's account switch take it for the resolved
/// folder that holds a Claude login (037d, vm-agy Part B 5; the name is from 036, when it
/// was taken for Omarchy's registry homes).
pub fn login_folder_lock(home: &Path) -> Option<PathBuf> {
    let name = home.file_name()?;
    let mut n = name.to_os_string();
    n.push(".lock");
    Some(home.with_file_name(n))
}

/// One tool's mkdir lock with the guard flock that always goes with it (audit I-a: the
/// guard name is fixed per tool and lock path, never chosen by the caller; 037 review-a
/// I2: one guard per lock path, so two accounts' refreshes never wait on each other).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolLock {
    pub path: PathBuf,
    /// `guard_name(<the tool's guard>, path)`.
    pub guard: String,
}

impl ToolLock {
    /// Claude Code's `<home>/.oauth_refresh.lock` with its `CLAUDE_REFRESH_GUARD` guard.
    pub fn claude_refresh(home: &Path) -> Self {
        let path = claude_refresh_lock(home);
        Self {
            guard: guard_name(CLAUDE_REFRESH_GUARD, &path),
            path,
        }
    }

    /// The `<folder>.lock` next to the folder that holds a Claude login, with its
    /// `LOGIN_FOLDER_GUARD` guard (`None` for a path without a file name, such as `/`).
    /// Claude Code's own (proper-lockfile) lock, which Omarchy's account switch takes too;
    /// not an Omarchy lock (review-d L4: called `omarchy_home` until 037d round 2; the
    /// guard's file name is unchanged).
    pub fn login_folder(home: &Path) -> Option<Self> {
        let path = login_folder_lock(home)?;
        Some(Self {
            guard: guard_name(LOGIN_FOLDER_GUARD, &path),
            path,
        })
    }

    /// Takes this lock (`MkdirLock::acquire` with the lock's own guard).
    pub fn acquire(
        &self,
        dirs: &dyn Dirs,
        rules: MkdirRules,
        owner: Owner,
    ) -> Result<MkdirLock, LockError> {
        MkdirLock::acquire(dirs, &self.guard, &self.path, rules, owner)
    }
}

/// The identity of one lock folder as seen once: device, inode and mtime.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Seen {
    dev: u64,
    ino: u64,
    mtime: (i64, i64),
}

/// The identity of the folder this lock made (036 audit N2): device, inode and birth
/// time from `statx` (never followed). `btime` is `None` where the file system does not
/// report it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Ident {
    dev: (u32, u32),
    ino: u64,
    btime: Option<(i64, u32)>,
    dir: bool,
}

#[cfg(test)]
pub(crate) mod hooks {
    use std::path::{Path, PathBuf};
    use std::sync::Mutex;

    /// A path whose looks report another device and inode.
    type Alias = (PathBuf, (u32, u32), u64);

    /// Paths whose `statx` result is changed (keyed by path, so parallel tests do not see
    /// each other's): an inode number reported for the path (the reuse case), or no birth
    /// time.
    pub static INO_ALIAS: Mutex<Vec<Alias>> = Mutex::new(Vec::new());
    pub static NO_BTIME: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

    pub fn alias(path: &Path) -> Option<((u32, u32), u64)> {
        INO_ALIAS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .iter()
            .find(|(p, _, _)| p == path)
            .map(|(_, d, i)| (*d, *i))
    }

    pub fn no_btime(path: &Path) -> bool {
        NO_BTIME
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .iter()
            .any(|p| p == path)
    }
}

/// statx of `path` (never followed); `None` when it cannot be looked at.
fn ident(path: &Path) -> Option<Ident> {
    use rustix::fs::{StatxFlags, statx};
    let st = statx(
        rustix::fs::CWD,
        path,
        AtFlags::SYMLINK_NOFOLLOW,
        StatxFlags::BASIC_STATS | StatxFlags::BTIME,
    )
    .ok()?;
    let has_btime = StatxFlags::from_bits_retain(st.stx_mask).contains(StatxFlags::BTIME);
    #[allow(unused_mut)]
    let mut id = Ident {
        dev: (st.stx_dev_major, st.stx_dev_minor),
        ino: st.stx_ino,
        btime: has_btime.then_some((st.stx_btime.tv_sec, st.stx_btime.tv_nsec)),
        dir: FileType::from_raw_mode(u32::from(st.stx_mode)) == FileType::Directory,
    };
    #[cfg(test)]
    {
        if let Some((dev, ino)) = hooks::alias(path) {
            id.dev = dev;
            id.ino = ino;
        }
        if hooks::no_btime(path) {
            id.btime = None;
        }
    }
    Some(id)
}

/// True when `path` is still exactly the folder `mine` (device, inode, birth time; a
/// missing birth time never matches).
fn same_folder(path: &Path, mine: &Ident) -> bool {
    mine.btime.is_some() && ident(path).is_some_and(|now| now.dir && now == *mine)
}

/// lstat of `path` (never followed): `None` when missing; refused when not a folder of
/// `owner`.
fn look(path: &Path, owner: Owner) -> Result<Option<(Seen, SystemTime)>, LockError> {
    let st = match rustix::fs::lstat(path) {
        Ok(st) => st,
        Err(Errno::NOENT) => return Ok(None),
        Err(e) => return Err(unavailable(e)),
    };
    match FileType::from_raw_mode(st.st_mode) {
        FileType::Directory => {}
        FileType::Symlink => return Err(LockError::Unavailable(StorageError::Symlink)),
        _ => return Err(LockError::Unavailable(StorageError::WrongType)),
    }
    if st.st_uid != owner.0 {
        return Err(LockError::Unavailable(StorageError::NotOwned));
    }
    let mtime = SystemTime::UNIX_EPOCH
        + Duration::new(
            u64::try_from(st.st_mtime).unwrap_or(0),
            u32::try_from(st.st_mtime_nsec).unwrap_or(0),
        );
    let seen = Seen {
        dev: st.st_dev,
        ino: st.st_ino,
        mtime: (st.st_mtime, i64::try_from(st.st_mtime_nsec).unwrap_or(0)),
    };
    Ok(Some((seen, mtime)))
}

/// `Some(seen)` when the folder at `path` looks stale now.
fn look_stale(path: &Path, rules: MkdirRules, owner: Owner) -> Result<Option<Seen>, LockError> {
    Ok(look(path, owner)?.and_then(|(seen, mtime)| {
        let age = SystemTime::now().duration_since(mtime).unwrap_or_default();
        (age > rules.stale).then_some(seen)
    }))
}

/// A held mkdir lock: its mtime is refreshed every `stale / 4` until it drops; dropping
/// removes the folder (only if it is still the one we made), then releases the guard.
#[derive(Debug)]
pub struct MkdirLock {
    path: PathBuf,
    owner: Owner,
    ident: Ident,
    stop: Option<mpsc::Sender<()>>,
    toucher: Option<JoinHandle<()>>,
    /// Hearthwire's own takers wait here (module docs). Dropped after the folder.
    _guard: FileLock,
}

fn touch(path: &Path) {
    let now = Timespec {
        tv_sec: 0,
        tv_nsec: rustix::fs::UTIME_NOW,
    };
    let _ = rustix::fs::utimensat(
        rustix::fs::CWD,
        path,
        &Timestamps {
            last_access: now,
            last_modification: now,
        },
        AtFlags::SYMLINK_NOFOLLOW,
    );
}

#[cfg(test)]
std::thread_local! {
    /// Runs between the second stale look and the last look before the `rmdir`
    /// (`a_lock_replaced_before_the_rmdir_survives`).
    static BEFORE_RMDIR: std::cell::Cell<Option<fn(&Path)>> = const { std::cell::Cell::new(None) };
}

impl MkdirLock {
    /// Takes the lock at `path` (its parent must exist), waiting up to `rules.timeout`.
    /// `guard` names the flock in `$XDG_RUNTIME_DIR/hearthwire/` that serialises
    /// Hearthwire's own takers (`CLAUDE_REFRESH_GUARD`, `LOGIN_FOLDER_GUARD`). Without a
    /// private runtime folder the lock is `Unavailable` (fail closed).
    pub fn acquire(
        dirs: &dyn Dirs,
        guard: &str,
        path: &Path,
        rules: MkdirRules,
        owner: Owner,
    ) -> Result<Self, LockError> {
        Self::acquire_in(&runtime_app_dir(dirs)?, guard, path, rules, owner)
    }

    /// `acquire` with the guard flock in `guard_dir`.
    pub fn acquire_in(
        guard_dir: &PrivateDir,
        guard: &str,
        path: &Path,
        rules: MkdirRules,
        owner: Owner,
    ) -> Result<Self, LockError> {
        let deadline = Instant::now() + rules.timeout;
        let guard = FileLock::acquire_in(guard_dir, guard, rules.timeout)?;
        // The first stale look: what was seen, and when (monotonic, so a wall-clock jump
        // or a suspend of this process does not shorten the wait).
        let mut first: Option<(Seen, Instant)> = None;
        loop {
            match rustix::fs::mkdir(path, Mode::from_raw_mode(0o700)) {
                Ok(()) => {
                    let st = rustix::fs::lstat(path).map_err(unavailable)?;
                    if FileType::from_raw_mode(st.st_mode) != FileType::Directory
                        || st.st_uid != owner.0
                    {
                        return Err(LockError::Unavailable(StorageError::WrongType));
                    }
                    let Some(id) = ident(path).filter(|i| i.dir && i.btime.is_some()) else {
                        // No birth time: the folder could not be told from a successor
                        // later (N2), so the lock is not taken. Our fresh, empty folder
                        // goes again.
                        let _ = rustix::fs::unlinkat(rustix::fs::CWD, path, AtFlags::REMOVEDIR);
                        return Err(LockError::Unavailable(StorageError::Io));
                    };
                    return Ok(Self::held(path, owner, id, rules, guard));
                }
                Err(Errno::EXIST) => {}
                Err(e) => return Err(unavailable(e)),
            }
            match look_stale(path, rules, owner)? {
                None => first = None,
                Some(seen) => match first {
                    Some((before, at))
                        if before == seen && at.elapsed() >= rules.stale / 2 + rules.stale / 10 =>
                    {
                        #[cfg(test)]
                        if let Some(hook) = BEFORE_RMDIR.with(std::cell::Cell::get) {
                            hook(path);
                        }
                        // The last look, right before the removal: still the very folder
                        // seen stale twice (a fresh lock has a new inode or a new mtime).
                        first = None;
                        if look_stale(path, rules, owner)? == Some(seen) {
                            // Only an empty folder goes (rmdir).
                            match rustix::fs::unlinkat(rustix::fs::CWD, path, AtFlags::REMOVEDIR) {
                                Ok(()) | Err(Errno::NOENT) => continue,
                                Err(_) => {}
                            }
                        }
                    }
                    Some((before, _)) if before == seen => {}
                    _ => first = Some((seen, Instant::now())),
                },
            }
            let now = Instant::now();
            if now >= deadline {
                return Err(LockError::Timeout);
            }
            std::thread::sleep(rules.poll.min(deadline - now));
        }
    }

    fn held(path: &Path, owner: Owner, id: Ident, rules: MkdirRules, guard: FileLock) -> Self {
        let (tx, rx) = mpsc::channel::<()>();
        let p = path.to_path_buf();
        let every = rules.stale / 4;
        let toucher = std::thread::spawn(move || {
            while let Err(mpsc::RecvTimeoutError::Timeout) = rx.recv_timeout(every) {
                // Only our own folder is kept fresh (device, inode and birth time).
                if same_folder(&p, &id) {
                    touch(&p);
                }
            }
        });
        Self {
            path: path.to_path_buf(),
            owner,
            ident: id,
            stop: Some(tx),
            toucher: Some(toucher),
            _guard: guard,
        }
    }

    /// 037: call right before writing the credential. `Ok` while the lock folder is still
    /// the one this lock made (same device, inode and birth time, a folder of ours); else
    /// `Lost` and nothing may be written. A birth time that is not reported is `Lost`.
    pub fn still_held(&self) -> Result<(), LockError> {
        match look(&self.path, self.owner) {
            Ok(Some(_)) if same_folder(&self.path, &self.ident) => Ok(()),
            _ => Err(LockError::Lost),
        }
    }
}

impl Drop for MkdirLock {
    fn drop(&mut self) {
        drop(self.stop.take());
        if let Some(t) = self.toucher.take() {
            let _ = t.join();
        }
        if same_folder(&self.path, &self.ident) {
            let _ = rustix::fs::unlinkat(rustix::fs::CWD, &self.path, AtFlags::REMOVEDIR);
        }
        // `_guard` drops after this body: the folder is gone before the next taker runs.
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::XdgDirs;
    use crate::storage::tests::scratch;
    use std::ffi::OsString;
    use std::os::unix::fs::{MetadataExt, PermissionsExt};

    fn runtime(tag: &str) -> (PathBuf, XdgDirs) {
        let s = scratch(tag);
        let rt = s.join("rt");
        std::fs::create_dir(&rt).unwrap();
        std::fs::set_permissions(&rt, std::fs::Permissions::from_mode(0o700)).unwrap();
        let d = XdgDirs::from_vars(
            [(
                OsString::from("XDG_RUNTIME_DIR"),
                rt.clone().into_os_string(),
            )],
            Owner::current(),
        );
        (rt, d)
    }

    #[test]
    fn a_held_lock_blocks_then_times_out() {
        let (rt, d) = runtime("flock");
        let held = FileLock::acquire(&d, "claude.lock", Duration::from_millis(50)).unwrap();
        let t0 = Instant::now();
        let r = FileLock::acquire(&d, "claude.lock", Duration::from_millis(300));
        assert_eq!(r.map(|_| ()), Err(LockError::Timeout));
        assert!(t0.elapsed() >= Duration::from_millis(300), "did not wait");
        assert!(
            t0.elapsed() < Duration::from_secs(2),
            "waited past the timeout"
        );
        assert_eq!(LockError::Timeout.message(), MSG_LOCK_TIMEOUT);
        // Another name is another lock.
        assert!(FileLock::acquire(&d, "codex.lock", Duration::ZERO).is_ok());
        drop(held);
        // Not ZERO: a child that a parallel test forks may hold a copy of the descriptor
        // for a moment, until its exec closes it (CLOEXEC).
        let again = FileLock::acquire(&d, "claude.lock", Duration::from_secs(2));
        assert!(again.is_ok(), "{again:?}");
        let p = rt.join(APP_DIR).join("claude.lock");
        assert_eq!(
            std::fs::metadata(&p).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert_eq!(
            std::fs::metadata(rt.join(APP_DIR))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o700
        );
    }

    #[test]
    fn a_lock_released_in_time_is_taken() {
        let (_rt, d) = runtime("flock-wait");
        let held = FileLock::acquire(&d, "x.lock", Duration::ZERO).unwrap();
        let t = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(200));
            drop(held);
        });
        assert!(FileLock::acquire(&d, "x.lock", Duration::from_secs(5)).is_ok());
        t.join().unwrap();
    }

    #[test]
    fn a_symlinked_or_foreign_lock_file_is_refused() {
        let (rt, d) = runtime("flock-link");
        std::fs::create_dir(rt.join(APP_DIR)).unwrap();
        std::fs::set_permissions(rt.join(APP_DIR), std::fs::Permissions::from_mode(0o700)).unwrap();
        let target = rt.join("elsewhere");
        std::fs::write(&target, b"").unwrap();
        std::os::unix::fs::symlink(&target, rt.join(APP_DIR).join("a.lock")).unwrap();
        assert_eq!(
            FileLock::acquire(&d, "a.lock", Duration::ZERO).map(|_| ()),
            Err(LockError::Unavailable(StorageError::Symlink))
        );
        // The lock folder as a symlink.
        let (rt2, d2) = runtime("flock-dirlink");
        let other = rt2.join("other");
        std::fs::create_dir(&other).unwrap();
        std::os::unix::fs::symlink(&other, rt2.join(APP_DIR)).unwrap();
        assert_eq!(
            FileLock::acquire(&d2, "a.lock", Duration::ZERO).map(|_| ()),
            Err(LockError::Unavailable(StorageError::Symlink))
        );
        // No private runtime folder: unavailable, no fallback folder.
        let none = XdgDirs::from_vars([], Owner::current());
        assert_eq!(
            FileLock::acquire(&none, "a.lock", Duration::ZERO).map(|_| ()),
            Err(LockError::Unavailable(StorageError::RuntimeDirRefused))
        );
        // A lock file of another uid (seen as that uid would see ours).
        let (_rt3, d3) = runtime("flock-owner");
        drop(FileLock::acquire(&d3, "a.lock", Duration::ZERO).unwrap());
        let dir = PrivateDir::open(
            &d3.runtime_dir().unwrap(),
            &[APP_DIR],
            Access::Read,
            Owner::current(),
        )
        .unwrap()
        .unwrap();
        let foreign =
            crate::storage::tests::with_owner(dir, Owner(Owner::current().0.wrapping_add(1)));
        assert_eq!(
            FileLock::acquire_in(&foreign, "a.lock", Duration::ZERO).map(|_| ()),
            Err(LockError::Unavailable(StorageError::NotOwned))
        );
        assert_eq!(
            FileLock::acquire(&d, "../x", Duration::ZERO).map(|_| ()),
            Err(LockError::Unavailable(StorageError::BadName))
        );
    }

    const FAST: MkdirRules = MkdirRules {
        stale: Duration::from_millis(400),
        timeout: Duration::from_millis(300),
        poll: Duration::from_millis(20),
    };
    /// FAST with room for a takeover (two stale looks `stale / 2` apart).
    const TAKE: MkdirRules = MkdirRules {
        timeout: Duration::from_secs(2),
        ..FAST
    };

    /// A guard folder of its own: a taker that is not serialised with any other (as
    /// another tool, or another Hearthwire user of a different guard, would be).
    fn guard_dir(tag: &str) -> PrivateDir {
        let s = scratch(tag);
        PrivateDir::open(&s, &[], Access::Write, Owner::current())
            .unwrap()
            .unwrap()
    }

    fn take(path: &Path, rules: MkdirRules, owner: Owner) -> Result<MkdirLock, LockError> {
        MkdirLock::acquire_in(&guard_dir("guard"), "t.lock", path, rules, owner)
    }

    fn age(path: &Path, secs: i64) {
        let t = Timespec {
            tv_sec: (SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap()
                .as_secs() as i64)
                - secs,
            tv_nsec: 0,
        };
        rustix::fs::utimensat(
            rustix::fs::CWD,
            path,
            &Timestamps {
                last_access: t,
                last_modification: t,
            },
            AtFlags::SYMLINK_NOFOLLOW,
        )
        .unwrap();
    }

    /// What is at a mkdir-lock path.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum MkdirState {
        Free,
        Held,
        Stale,
    }

    /// Looks at `path` (lstat, never followed): free, held (fresh) or stale-looking.
    fn mkdir_lock_state(
        path: &Path,
        rules: MkdirRules,
        owner: Owner,
    ) -> Result<MkdirState, LockError> {
        if look(path, owner)?.is_none() {
            return Ok(MkdirState::Free);
        }
        Ok(match look_stale(path, rules, owner)? {
            Some(_) => MkdirState::Stale,
            None => MkdirState::Held,
        })
    }

    #[test]
    fn mkdir_lock_take_hold_release() {
        let s = scratch("mkdir");
        let home = s.join(".claude");
        std::fs::create_dir(&home).unwrap();
        let p = claude_refresh_lock(&home);
        assert_eq!(p, home.join(".oauth_refresh.lock"));
        assert_eq!(login_folder_lock(&home).unwrap(), s.join(".claude.lock"));
        let me = Owner::current();
        assert_eq!(mkdir_lock_state(&p, FAST, me), Ok(MkdirState::Free));
        let held = take(&p, FAST, me).unwrap();
        assert!(p.is_dir());
        assert_eq!(mkdir_lock_state(&p, FAST, me), Ok(MkdirState::Held));
        // A fresh lock held by someone else blocks, then times out with the fixed error.
        let t0 = Instant::now();
        assert_eq!(take(&p, FAST, me).map(|_| ()), Err(LockError::Timeout));
        assert!(t0.elapsed() >= FAST.timeout);
        // The holder keeps it fresh past `stale` (mtime refreshed every stale/4): it never
        // looks stale while held.
        let t1 = Instant::now();
        while t1.elapsed() < FAST.stale * 3 {
            assert_eq!(
                mkdir_lock_state(&p, FAST, me),
                Ok(MkdirState::Held),
                "not refreshed"
            );
            std::thread::sleep(Duration::from_millis(25));
        }
        drop(held);
        assert!(!p.exists(), "not removed on drop");
    }

    /// Dropping removes only the folder we made: one that replaced it stays.
    #[test]
    fn drop_leaves_a_replaced_mkdir_lock_alone() {
        let s = scratch("mkdir-replaced");
        let p = s.join(".oauth_refresh.lock");
        let held = take(&p, FAST, Owner::current()).unwrap();
        std::fs::remove_dir(&p).unwrap();
        // Hold a second inode so the new folder cannot reuse the old inode number.
        std::fs::create_dir(s.join("spacer")).unwrap();
        std::fs::create_dir(&p).unwrap();
        drop(held);
        assert!(p.is_dir(), "another taker's lock was removed");
    }

    #[test]
    fn a_stale_mkdir_lock_is_taken_over() {
        let s = scratch("mkdir-stale");
        let p = s.join("home.lock");
        std::fs::create_dir(&p).unwrap();
        age(&p, 60);
        let me = Owner::current();
        assert_eq!(mkdir_lock_state(&p, FAST, me), Ok(MkdirState::Stale));
        let t0 = Instant::now();
        let l = take(&p, TAKE, me).unwrap();
        assert!(
            t0.elapsed() >= FAST.stale / 2,
            "taken over on the first stale look"
        );
        assert_eq!(mkdir_lock_state(&p, FAST, me), Ok(MkdirState::Held));
        assert_eq!(l.still_held(), Ok(()));
        drop(l);
        // A stale folder with something inside is never deleted: we wait and time out.
        std::fs::create_dir(&p).unwrap();
        std::fs::write(p.join("x"), b"").unwrap();
        age(&p, 60);
        assert_eq!(take(&p, TAKE, me).map(|_| ()), Err(LockError::Timeout));
        assert!(p.join("x").exists());
    }

    /// Review M2: a fresh lock that replaces the stale one between our second look and
    /// the `rmdir` survives (the last look sees a new inode or mtime).
    #[test]
    fn a_lock_replaced_before_the_rmdir_survives() {
        fn replace(p: &Path) {
            std::fs::remove_dir(p).unwrap();
            // Hold a second inode so the new folder cannot reuse the old inode number.
            let _ = std::fs::create_dir(p.with_extension("spacer"));
            std::fs::create_dir(p).unwrap();
        }
        let s = scratch("mkdir-swap");
        let p = s.join("home.lock");
        std::fs::create_dir(&p).unwrap();
        age(&p, 60);
        let me = Owner::current();
        BEFORE_RMDIR.with(|c| c.set(Some(replace)));
        let r = take(&p, TAKE, me);
        BEFORE_RMDIR.with(|c| c.set(None));
        assert_eq!(r.map(|_| ()), Err(LockError::Timeout));
        assert!(p.is_dir(), "the other taker's fresh lock was removed");
    }

    /// The suspend case (audit M1): a holder whose touch comes late (it just woke up) but
    /// within `stale / 2` of our first stale look keeps its lock.
    #[test]
    fn a_holder_that_touches_in_time_keeps_its_lock() {
        let s = scratch("mkdir-wake");
        let p = s.join("home.lock");
        std::fs::create_dir(&p).unwrap();
        age(&p, 60);
        let ino = std::fs::metadata(&p).unwrap().ino();
        let p2 = p.clone();
        let holder = std::thread::spawn(move || {
            std::thread::sleep(FAST.stale / 8);
            touch(&p2);
        });
        let r = take(
            &p,
            MkdirRules {
                timeout: FAST.stale,
                ..FAST
            },
            Owner::current(),
        );
        holder.join().unwrap();
        assert_eq!(r.map(|_| ()), Err(LockError::Timeout));
        assert_eq!(
            std::fs::metadata(&p).unwrap().ino(),
            ino,
            "a live lock was taken"
        );
    }

    /// Review M2 / audit M1: many Hearthwire takers of one stale lock, many rounds: never
    /// two holders at once.
    #[test]
    fn concurrent_takers_of_a_stale_lock_never_both_hold() {
        use std::sync::atomic::{AtomicU32, Ordering};
        use std::sync::{Arc, Barrier};
        const THREADS: usize = 6;
        const ROUNDS: usize = 12;
        let s = scratch("mkdir-race");
        let p = Arc::new(s.join("home.lock"));
        let rules = MkdirRules {
            stale: Duration::from_millis(100),
            timeout: Duration::from_secs(10),
            poll: Duration::from_millis(5),
        };
        let inside = Arc::new(AtomicU32::new(0));
        let overlaps = Arc::new(AtomicU32::new(0));
        let guard = scratch("mkdir-race-guard");
        for _ in 0..ROUNDS {
            std::fs::create_dir(&*p).unwrap();
            age(&p, 60);
            let start = Arc::new(Barrier::new(THREADS));
            let hs: Vec<_> = (0..THREADS)
                .map(|_| {
                    let (p, inside, overlaps, start) = (
                        Arc::clone(&p),
                        Arc::clone(&inside),
                        Arc::clone(&overlaps),
                        Arc::clone(&start),
                    );
                    let guard = guard.clone();
                    std::thread::spawn(move || {
                        let g = PrivateDir::open(&guard, &[], Access::Write, Owner::current())
                            .unwrap()
                            .unwrap();
                        start.wait();
                        let l = MkdirLock::acquire_in(&g, "race.lock", &p, rules, Owner::current())
                            .unwrap();
                        if inside.fetch_add(1, Ordering::SeqCst) != 0 {
                            overlaps.fetch_add(1, Ordering::SeqCst);
                        }
                        std::thread::sleep(Duration::from_millis(2));
                        inside.fetch_sub(1, Ordering::SeqCst);
                        assert_eq!(l.still_held(), Ok(()));
                        drop(l);
                    })
                })
                .collect();
            for h in hs {
                h.join().unwrap();
            }
            assert!(!p.exists());
        }
        assert_eq!(overlaps.load(Ordering::SeqCst), 0, "two holders at once");
    }

    /// `still_held` (for 037, right before the credential write): `Lost` once the folder
    /// is not ours any more.
    #[test]
    fn still_held_sees_a_lost_lock() {
        let s = scratch("mkdir-lost");
        let p = s.join("home.lock");
        let l = take(&p, FAST, Owner::current()).unwrap();
        assert_eq!(l.still_held(), Ok(()));
        std::fs::remove_dir(&p).unwrap();
        assert_eq!(l.still_held(), Err(LockError::Lost));
        std::fs::create_dir(s.join("spacer")).unwrap();
        std::fs::create_dir(&p).unwrap();
        assert_eq!(l.still_held(), Err(LockError::Lost));
        assert_eq!(LockError::Lost.message(), MSG_LOCK_LOST);
        drop(l);
        assert!(p.is_dir());
        // Without a private runtime folder there is no guard: unavailable, fail closed.
        let none = XdgDirs::from_vars([], Owner::current());
        assert_eq!(
            MkdirLock::acquire(
                &none,
                CLAUDE_REFRESH_GUARD,
                &s.join("x.lock"),
                FAST,
                Owner::current()
            )
            .map(|_| ()),
            Err(LockError::Unavailable(StorageError::RuntimeDirRefused))
        );
        assert!(!s.join("x.lock").exists());
    }

    /// 036 audit N2: a successor folder that got our inode number (ext4 hands a freed
    /// inode number to the next mkdir; simulated by a hook) is not ours: `still_held` is
    /// `Lost`, the toucher leaves it alone and `Drop` keeps it.
    #[test]
    fn a_successor_with_our_inode_number_is_not_ours() {
        let s = scratch("mkdir-reuse");
        let p = s.join("home.lock");
        let me = Owner::current();
        let l = take(&p, FAST, me).unwrap();
        let mine = ident(&p).unwrap();
        assert!(
            mine.btime.is_some(),
            "the scratch file system reports no birth time"
        );
        std::fs::remove_dir(&p).unwrap();
        // A coarse clock gives two folders made within one tick the same birth time.
        std::thread::sleep(Duration::from_millis(30));
        std::fs::create_dir(&p).unwrap();
        hooks::INO_ALIAS
            .lock()
            .unwrap()
            .push((p.clone(), mine.dev, mine.ino));
        let now = ident(&p).unwrap();
        assert_eq!((now.dev, now.ino), (mine.dev, mine.ino), "the hook is off");
        assert_eq!(l.still_held(), Err(LockError::Lost));
        age(&p, 60);
        std::thread::sleep(FAST.stale);
        assert_eq!(
            mkdir_lock_state(&p, FAST, me),
            Ok(MkdirState::Stale),
            "the toucher kept another taker's folder fresh"
        );
        drop(l);
        hooks::INO_ALIAS.lock().unwrap().retain(|(q, _, _)| q != &p);
        assert!(p.is_dir(), "another taker's lock was removed");
    }

    /// N2: where no birth time is reported the lock is not taken (and the fresh folder is
    /// gone again); a held lock whose birth time stops being reported is `Lost`.
    #[test]
    fn without_a_birth_time_the_lock_fails_closed() {
        let s = scratch("mkdir-nobtime");
        let p = s.join("home.lock");
        let me = Owner::current();
        hooks::NO_BTIME.lock().unwrap().push(p.clone());
        assert_eq!(
            take(&p, FAST, me).map(|_| ()),
            Err(LockError::Unavailable(StorageError::Io))
        );
        assert!(!p.exists(), "the fresh folder was left behind");
        hooks::NO_BTIME.lock().unwrap().retain(|q| q != &p);
        let l = take(&p, FAST, me).unwrap();
        assert_eq!(l.still_held(), Ok(()));
        hooks::NO_BTIME.lock().unwrap().push(p.clone());
        assert_eq!(l.still_held(), Err(LockError::Lost));
        drop(l);
        hooks::NO_BTIME.lock().unwrap().retain(|q| q != &p);
        // Not provably ours at drop time: left for the stale rule.
        assert!(p.is_dir());
    }

    /// N2, defence in depth: an identity without a birth time never matches, not even
    /// the very same folder looked at with no birth time either (`acquire` already
    /// refuses such a lock; this pins `same_folder` on its own).
    #[test]
    fn an_identity_without_a_birth_time_never_matches() {
        let s = scratch("mkdir-ident");
        let p = s.join("home.lock");
        std::fs::create_dir(&p).unwrap();
        let mine = ident(&p).unwrap();
        assert!(same_folder(&p, &mine));
        hooks::NO_BTIME.lock().unwrap().push(p.clone());
        let blind = ident(&p).unwrap();
        assert_eq!(blind.btime, None);
        let matched = same_folder(&p, &blind);
        hooks::NO_BTIME.lock().unwrap().retain(|q| q != &p);
        assert!(
            !matched,
            "two identities without a birth time compared equal"
        );
    }

    /// Audit I-b: the second stale look waits `stale / 2` plus a margin.
    #[test]
    fn the_second_stale_look_has_a_margin() {
        let s = scratch("mkdir-margin");
        let p = s.join("home.lock");
        std::fs::create_dir(&p).unwrap();
        age(&p, 60);
        let t0 = Instant::now();
        let l = take(&p, TAKE, Owner::current()).unwrap();
        assert!(
            t0.elapsed() >= FAST.stale / 2 + FAST.stale / 10,
            "taken over without the margin"
        );
        drop(l);
    }

    /// Audit I-a: each tool lock carries its own fixed guard.
    #[test]
    fn tool_locks_pair_the_path_with_its_guard() {
        let home = Path::new("/hw/.claude");
        let c = ToolLock::claude_refresh(home);
        assert_eq!(c.path, Path::new("/hw/.claude/.oauth_refresh.lock"));
        assert_eq!(c.guard, guard_name(CLAUDE_REFRESH_GUARD, &c.path));
        let o = ToolLock::login_folder(home).unwrap();
        assert_eq!(o.path, Path::new("/hw/.claude.lock"));
        assert_eq!(o.guard, guard_name(LOGIN_FOLDER_GUARD, &o.path));
        assert_ne!(c.guard, o.guard);
        assert_eq!(ToolLock::login_folder(Path::new("/")), None);
    }

    /// 037 review-a I2: the guard flock is per lock path. Two homes of one tool (two
    /// accounts in one run) take their locks side by side; a second taker of the same
    /// home still waits on the first one's guard.
    #[test]
    fn each_home_has_its_own_guard() {
        let (_rt, d) = runtime("guard-per-home");
        let s = scratch("guard-per-home-homes");
        let (a, b) = (s.join("a/.claude"), s.join("b/.claude"));
        for h in [&a, &b] {
            std::fs::create_dir_all(h).unwrap();
        }
        let me = Owner::current();
        for (la, lb) in [
            (ToolLock::claude_refresh(&a), ToolLock::claude_refresh(&b)),
            (
                ToolLock::login_folder(&a).unwrap(),
                ToolLock::login_folder(&b).unwrap(),
            ),
        ] {
            assert_ne!(la.guard, lb.guard);
            let held = la.acquire(&d, FAST, me).unwrap();
            let t0 = Instant::now();
            let other = lb.acquire(&d, FAST, me);
            assert!(other.is_ok(), "the other home's lock waited on this one");
            assert!(t0.elapsed() < FAST.timeout, "the other home waited");
            drop(other);
            // The same home: the guard (and the lock folder) are held.
            assert_eq!(
                la.acquire(&d, FAST, me).map(|_| ()),
                Err(LockError::Timeout)
            );
            drop(held);
            assert!(la.acquire(&d, FAST, me).is_ok());
        }
    }

    /// The guard name is a fixed derivation from the tool and the lock path (audit I-a):
    /// the same lock gives the same name, through a linked folder too; the name is one
    /// plain file name.
    #[test]
    fn guard_names_are_fixed_per_tool_and_path() {
        let s = scratch("guard-names");
        let h = s.join("home/.codex");
        std::fs::create_dir_all(&h).unwrap();
        std::os::unix::fs::symlink(s.join("home"), s.join("linked")).unwrap();
        let o = ToolLock::login_folder(&h).unwrap();
        assert_eq!(o.guard, ToolLock::login_folder(&h).unwrap().guard);
        assert_eq!(
            o.guard,
            ToolLock::login_folder(&s.join("linked/.codex"))
                .unwrap()
                .guard
        );
        assert!(o.guard.starts_with("omarchy-home-") && o.guard.ends_with(".lock"));
        let c = ToolLock::claude_refresh(&h);
        assert!(c.guard.starts_with("claude-refresh-") && c.guard.ends_with(".lock"));
        assert_ne!(
            ToolLock::claude_refresh(&s.join("home/other")).guard,
            c.guard
        );
        for g in [&o.guard, &c.guard] {
            assert!(plain_name(g).is_ok() && g.len() < 64, "{g}");
        }
    }

    /// 037d: a shared flock on another tool's lock file. Readers share it; an exclusive
    /// holder (a writer) makes it wait, then time out; a missing file is no lock; a link,
    /// a folder, a FIFO or another owner's file is refused; the file is never created or
    /// written.
    #[test]
    fn a_shared_flock_on_a_foreign_file() {
        let s = scratch("shared-flock");
        let f = s.join(".claude.lock");
        std::fs::write(&f, b"").unwrap();
        let me = Owner::current();
        let short = Duration::from_millis(300);
        let a = SharedFlock::acquire_foreign(&f, me, short)
            .unwrap()
            .unwrap();
        // Another reader shares it at once.
        let t0 = Instant::now();
        let b = SharedFlock::acquire_foreign(&f, me, short)
            .unwrap()
            .unwrap();
        assert!(t0.elapsed() < short);
        // A writer cannot take it while readers hold it.
        let w = File::open(&f).unwrap();
        assert_eq!(
            rustix::fs::flock(&w, FlockOperation::NonBlockingLockExclusive),
            Err(Errno::WOULDBLOCK)
        );
        drop((a, b));
        rustix::fs::flock(&w, FlockOperation::NonBlockingLockExclusive).unwrap();
        // A writer holds it: the reader waits, then times out (a wait that never ends
        // fails here, it does not hang the test).
        let t0 = Instant::now();
        let (tx, rx) = std::sync::mpsc::channel();
        let path = f.clone();
        std::thread::spawn(move || {
            let _ = tx.send(SharedFlock::acquire_foreign(&path, me, short).err());
        });
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(5)),
            Ok(Some(LockError::Timeout)),
            "the wait must end at its timeout"
        );
        assert!(t0.elapsed() >= short);
        // Released meanwhile: taken.
        let w2 = File::open(&f).unwrap();
        drop(w);
        let h = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            drop(w2);
        });
        assert!(
            SharedFlock::acquire_foreign(&f, me, Duration::from_secs(5))
                .unwrap()
                .is_some()
        );
        h.join().unwrap();
        // No file: no lock, and none is made.
        let missing = s.join("missing.lock");
        assert!(
            SharedFlock::acquire_foreign(&missing, me, short)
                .unwrap()
                .is_none()
        );
        assert!(!missing.exists());
        // Refused: a link, a folder, a FIFO, another owner.
        std::os::unix::fs::symlink(&f, s.join("link.lock")).unwrap();
        std::fs::create_dir(s.join("dir.lock")).unwrap();
        rustix::fs::mknodat(
            rustix::fs::CWD,
            s.join("fifo.lock"),
            FileType::Fifo,
            Mode::from_raw_mode(0o600),
            0,
        )
        .unwrap();
        for bad in ["link.lock", "dir.lock", "fifo.lock"] {
            assert!(
                matches!(
                    SharedFlock::acquire_foreign(&s.join(bad), me, short),
                    Err(LockError::Unavailable(_))
                ),
                "{bad}"
            );
        }
        assert!(matches!(
            SharedFlock::acquire_foreign(&f, Owner(me.0.wrapping_add(1)), short),
            Err(LockError::Unavailable(_))
        ));
        assert_eq!(std::fs::read(&f).unwrap(), b"");
    }

    /// The guard: a second Hearthwire taker waits on the flock while the lock is held.
    #[test]
    fn the_guard_flock_is_held_with_the_lock() {
        let (rt, d) = runtime("mkdir-guard");
        let s = scratch("mkdir-guard-home");
        let p = s.join("home.lock");
        let me = Owner::current();
        let l = MkdirLock::acquire(&d, CLAUDE_REFRESH_GUARD, &p, FAST, me).unwrap();
        assert!(rt.join(APP_DIR).join(CLAUDE_REFRESH_GUARD).is_file());
        assert_eq!(
            FileLock::acquire(&d, CLAUDE_REFRESH_GUARD, Duration::ZERO).map(|_| ()),
            Err(LockError::Timeout)
        );
        drop(l);
        assert!(!p.exists());
        assert!(FileLock::acquire(&d, CLAUDE_REFRESH_GUARD, Duration::from_secs(2)).is_ok());
    }

    #[test]
    fn a_symlinked_mkdir_lock_path_is_refused() {
        let s = scratch("mkdir-link");
        let target = s.join("target");
        std::fs::create_dir(&target).unwrap();
        let p = s.join("home.lock");
        std::os::unix::fs::symlink(&target, &p).unwrap();
        age(&target, 60);
        let me = Owner::current();
        assert_eq!(
            take(&p, FAST, me).map(|_| ()),
            Err(LockError::Unavailable(StorageError::Symlink))
        );
        assert_eq!(
            mkdir_lock_state(&p, FAST, me),
            Err(LockError::Unavailable(StorageError::Symlink))
        );
        assert!(target.is_dir(), "the link target was removed");
        // A dangling link, a plain file, another uid's folder: refused too.
        let q = s.join("dangling.lock");
        std::os::unix::fs::symlink(s.join("nowhere"), &q).unwrap();
        assert_eq!(
            take(&q, FAST, me).map(|_| ()),
            Err(LockError::Unavailable(StorageError::Symlink))
        );
        let f = s.join("file.lock");
        std::fs::write(&f, b"").unwrap();
        assert_eq!(
            take(&f, FAST, me).map(|_| ()),
            Err(LockError::Unavailable(StorageError::WrongType))
        );
        let d = s.join("theirs.lock");
        std::fs::create_dir(&d).unwrap();
        age(&d, 60);
        assert_eq!(
            take(&d, FAST, Owner(me.0.wrapping_add(1))).map(|_| ()),
            Err(LockError::Unavailable(StorageError::NotOwned))
        );
        assert!(d.is_dir());
    }
}
