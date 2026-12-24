//! Locks (plan §2.1 hw-core, §2.5).
//!
//! 1. `FileLock`: an exclusive `flock` on `$XDG_RUNTIME_DIR/hearthwire/<name>` (1.x
//!    `core/locking.py`): the folder and the file follow the storage rules (0700/0600,
//!    `O_NOFOLLOW`, owner check); the lock is polled every 100 ms until the timeout (1.x:
//!    30 s default, poll 0.1 s); a timeout is the fixed `LockError::Timeout`. The lock
//!    ends when the guard drops (closing the descriptor releases the flock).
//! 2. `MkdirLock`: other tools' directory locks, taken before Hearthwire refreshes a
//!    credential (plan §2.5): Claude Code's `<home>/.oauth_refresh.lock` and Omarchy's
//!    `<home>.lock`. `mkdir` is the atomic take; a lock folder whose mtime is older than
//!    `rules.stale` is stale and is removed and retaken; the holder refreshes the mtime
//!    every `stale / 2` (the `proper-lockfile` convention Claude Code uses). A symlink, a
//!    non-folder or a folder of another uid at the lock path is refused, never removed.
//!    1.x had no mkdir lock (build.md: the stale rules are new and an open question).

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
    /// No private place for the lock (no runtime folder, a symlink, a foreign file...).
    Unavailable(StorageError),
}

pub const MSG_LOCK_TIMEOUT: &str = "another process held the lock for too long";
pub const MSG_LOCK_UNAVAILABLE: &str = "the lock could not be taken safely";

impl LockError {
    pub fn message(self) -> &'static str {
        match self {
            Self::Timeout => MSG_LOCK_TIMEOUT,
            Self::Unavailable(_) => MSG_LOCK_UNAVAILABLE,
        }
    }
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
        let runtime = dirs.runtime_dir().map_err(LockError::Unavailable)?;
        let dir = PrivateDir::open(&runtime, &[APP_DIR], Access::Write, Owner::current())
            .map_err(LockError::Unavailable)?
            .ok_or(LockError::Unavailable(StorageError::Io))?;
        Self::acquire_in(&dir, name, timeout)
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

/// The stale and wait rules of a mkdir lock.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MkdirRules {
    /// A lock folder older than this (mtime) is stale.
    pub stale: Duration,
    /// How long `acquire` waits for a held lock.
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

/// Claude Code's refresh lock for the config folder `home` (`~/.claude`).
pub fn claude_refresh_lock(home: &Path) -> PathBuf {
    home.join(".oauth_refresh.lock")
}

/// Omarchy's account lock for `home`: the folder path plus `.lock` (`~/.claude.lock`).
pub fn omarchy_home_lock(home: &Path) -> Option<PathBuf> {
    let name = home.file_name()?;
    let mut n = name.to_os_string();
    n.push(".lock");
    Some(home.with_file_name(n))
}

/// What is at a mkdir-lock path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MkdirState {
    Free,
    Held,
    Stale,
}

/// Looks at `path` (lstat, never followed): free, held (fresh) or stale.
pub fn mkdir_lock_state(
    path: &Path,
    rules: MkdirRules,
    owner: Owner,
) -> Result<MkdirState, LockError> {
    let st = match rustix::fs::lstat(path) {
        Ok(st) => st,
        Err(Errno::NOENT) => return Ok(MkdirState::Free),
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
    let age = SystemTime::now().duration_since(mtime).unwrap_or_default();
    Ok(if age > rules.stale {
        MkdirState::Stale
    } else {
        MkdirState::Held
    })
}

/// A held mkdir lock: its mtime is refreshed every `stale / 2` until it drops; dropping
/// removes the folder (only if it is still the one we made).
#[derive(Debug)]
pub struct MkdirLock {
    path: PathBuf,
    ino: u64,
    stop: Option<mpsc::Sender<()>>,
    toucher: Option<JoinHandle<()>>,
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

impl MkdirLock {
    /// Takes the lock at `path` (its parent must exist), waiting up to `rules.timeout`.
    pub fn acquire(path: &Path, rules: MkdirRules, owner: Owner) -> Result<Self, LockError> {
        let deadline = Instant::now() + rules.timeout;
        loop {
            match rustix::fs::mkdir(path, Mode::from_raw_mode(0o700)) {
                Ok(()) => {
                    let st = rustix::fs::lstat(path).map_err(unavailable)?;
                    if FileType::from_raw_mode(st.st_mode) != FileType::Directory
                        || st.st_uid != owner.0
                    {
                        return Err(LockError::Unavailable(StorageError::WrongType));
                    }
                    return Ok(Self::held(path, st.st_ino, rules));
                }
                Err(Errno::EXIST) => {}
                Err(e) => return Err(unavailable(e)),
            }
            if mkdir_lock_state(path, rules, owner)? == MkdirState::Stale {
                // Only an empty folder is removed (rmdir); a race with another taker ends
                // with one of us holding the new folder and the other waiting.
                match rustix::fs::unlinkat(rustix::fs::CWD, path, AtFlags::REMOVEDIR) {
                    Ok(()) | Err(Errno::NOENT) => continue,
                    Err(_) => {}
                }
            }
            let now = Instant::now();
            if now >= deadline {
                return Err(LockError::Timeout);
            }
            std::thread::sleep(rules.poll.min(deadline - now));
        }
    }

    fn held(path: &Path, ino: u64, rules: MkdirRules) -> Self {
        let (tx, rx) = mpsc::channel::<()>();
        let p = path.to_path_buf();
        let every = rules.stale / 2;
        let toucher = std::thread::spawn(move || {
            while let Err(mpsc::RecvTimeoutError::Timeout) = rx.recv_timeout(every) {
                touch(&p);
            }
        });
        Self {
            path: path.to_path_buf(),
            ino,
            stop: Some(tx),
            toucher: Some(toucher),
        }
    }
}

impl Drop for MkdirLock {
    fn drop(&mut self) {
        drop(self.stop.take());
        if let Some(t) = self.toucher.take() {
            let _ = t.join();
        }
        if let Ok(st) = rustix::fs::lstat(&self.path)
            && st.st_ino == self.ino
            && FileType::from_raw_mode(st.st_mode) == FileType::Directory
        {
            let _ = rustix::fs::unlinkat(rustix::fs::CWD, &self.path, AtFlags::REMOVEDIR);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::XdgDirs;
    use crate::storage::tests::scratch;
    use std::ffi::OsString;
    use std::os::unix::fs::PermissionsExt;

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

    #[test]
    fn mkdir_lock_take_hold_release() {
        let s = scratch("mkdir");
        let home = s.join(".claude");
        std::fs::create_dir(&home).unwrap();
        let p = claude_refresh_lock(&home);
        assert_eq!(p, home.join(".oauth_refresh.lock"));
        assert_eq!(omarchy_home_lock(&home).unwrap(), s.join(".claude.lock"));
        let me = Owner::current();
        assert_eq!(mkdir_lock_state(&p, FAST, me), Ok(MkdirState::Free));
        let held = MkdirLock::acquire(&p, FAST, me).unwrap();
        assert!(p.is_dir());
        assert_eq!(mkdir_lock_state(&p, FAST, me), Ok(MkdirState::Held));
        // A fresh lock held by someone else blocks, then times out with the fixed error.
        let t0 = Instant::now();
        assert_eq!(
            MkdirLock::acquire(&p, FAST, me).map(|_| ()),
            Err(LockError::Timeout)
        );
        assert!(t0.elapsed() >= FAST.timeout);
        // The holder keeps it fresh past `stale` (mtime refreshed every stale/2).
        std::thread::sleep(Duration::from_millis(600));
        assert_eq!(
            mkdir_lock_state(&p, FAST, me),
            Ok(MkdirState::Held),
            "not refreshed"
        );
        drop(held);
        assert!(!p.exists(), "not removed on drop");
    }

    /// Dropping removes only the folder we made: one that replaced it stays.
    #[test]
    fn drop_leaves_a_replaced_mkdir_lock_alone() {
        let s = scratch("mkdir-replaced");
        let p = s.join(".oauth_refresh.lock");
        let held = MkdirLock::acquire(&p, FAST, Owner::current()).unwrap();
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
        let l = MkdirLock::acquire(&p, FAST, me).unwrap();
        assert_eq!(mkdir_lock_state(&p, FAST, me), Ok(MkdirState::Held));
        drop(l);
        // A stale folder with something inside is never deleted: we wait and time out.
        std::fs::create_dir(&p).unwrap();
        std::fs::write(p.join("x"), b"").unwrap();
        age(&p, 60);
        assert_eq!(
            MkdirLock::acquire(&p, FAST, me).map(|_| ()),
            Err(LockError::Timeout)
        );
        assert!(p.join("x").exists());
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
            MkdirLock::acquire(&p, FAST, me).map(|_| ()),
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
            MkdirLock::acquire(&q, FAST, me).map(|_| ()),
            Err(LockError::Unavailable(StorageError::Symlink))
        );
        let f = s.join("file.lock");
        std::fs::write(&f, b"").unwrap();
        assert_eq!(
            MkdirLock::acquire(&f, FAST, me).map(|_| ()),
            Err(LockError::Unavailable(StorageError::WrongType))
        );
        let d = s.join("theirs.lock");
        std::fs::create_dir(&d).unwrap();
        age(&d, 60);
        assert_eq!(
            MkdirLock::acquire(&d, FAST, Owner(me.0.wrapping_add(1))).map(|_| ()),
            Err(LockError::Unavailable(StorageError::NotOwned))
        );
        assert!(d.is_dir());
    }
}
