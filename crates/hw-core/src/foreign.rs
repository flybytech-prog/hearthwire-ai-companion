//! Files of other tools (036 review I1, audit I2): credential files Hearthwire reads but
//! does not own the format of (`~/.claude/.credentials.json`, Codex's `auth.json`, ...).
//!
//! `PrivateDir` is for Hearthwire's own files: it refuses links and resets folder modes
//! to 0700 on a write. That is wrong for another tool's folder. This module is the other
//! API, and the only one the providers use on other tools' files:
//!
//! - `read`: follows a symlink as 1.x `Path.read_text` did (a dotfiles-managed credential
//!   file is a link), opens without blocking (a FIFO never hangs the run), and takes only
//!   a regular file of the session user, at most `MAX_BYTES`. It never changes a mode and
//!   never writes. New in 2.0: the owner check (1.x read any readable file) and the cap.
//! - `open` (037b): the same open and checks as `read`, no size cap, for a reader that
//!   opens the file again by name (Cursor's SQLite database). The handle vouches only for
//!   itself: such a reader must check that the name it opens still holds the handle's
//!   file (cursor.rs does, before its open and after its reads).
//! - `stamp`: which sign-in a file holds, without reading it (1.x `file_login_stamp`).
//! - `replace` (only with refresh on, under the tool's own lock): 1.x
//!   `atomic_write_private(follow_symlinks=True, expected_text=...)`. A link is followed to
//!   its final target, which must be a regular file of ours; the target's folder must be
//!   ours. The current bytes must still be the expected ones (compare-before-write), then a
//!   0600 temp file in the target's folder (`O_EXCL|O_NOFOLLOW`) is written, fsynced and
//!   renamed over the target, so the link survives. The folder is never created, never
//!   chmodded and never otherwise changed.
//!
//! Each error has one fixed sentence; none names the path or the content.

use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::OwnedFd;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use rustix::fs::{AtFlags, FileType, Mode, OFlags};
use rustix::io::Errno;

use crate::secret::Secret;
use crate::storage::Owner;

/// The largest credential file read (1.x had no cap; the files are a few KiB).
pub const MAX_BYTES: u64 = 1024 * 1024;

/// Why another tool's file could not be read or replaced.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ForeignError {
    /// Not a regular file (a folder, a FIFO, a device), or a dangling or looping link.
    WrongType,
    /// The file or its folder belongs to another user.
    NotOwned,
    /// Larger than `MAX_BYTES`.
    TooLarge,
    /// The file no longer holds the bytes it was read with: nothing was written.
    Changed,
    /// A read or write failed.
    Io,
}

pub const MSG_FOREIGN_WRONG_TYPE: &str = "a sign-in file is not a regular file";
pub const MSG_FOREIGN_NOT_OWNED: &str = "a sign-in file belongs to another user";
pub const MSG_FOREIGN_TOO_LARGE: &str = "a sign-in file is too large";
pub const MSG_FOREIGN_CHANGED: &str = "a sign-in file changed meanwhile; nothing was written";
pub const MSG_FOREIGN_IO: &str = "a sign-in file could not be read or written";

impl ForeignError {
    pub fn message(self) -> &'static str {
        match self {
            Self::WrongType => MSG_FOREIGN_WRONG_TYPE,
            Self::NotOwned => MSG_FOREIGN_NOT_OWNED,
            Self::TooLarge => MSG_FOREIGN_TOO_LARGE,
            Self::Changed => MSG_FOREIGN_CHANGED,
            Self::Io => MSG_FOREIGN_IO,
        }
    }
}

const READ_FLAGS: OFlags = OFlags::RDONLY
    .union(OFlags::NONBLOCK)
    .union(OFlags::NOCTTY)
    .union(OFlags::CLOEXEC);

/// A regular file of the session user (any size), with its size.
fn ours(fd: OwnedFd, owner: Owner) -> Result<(File, u64), ForeignError> {
    let st = rustix::fs::fstat(&fd).map_err(|_| ForeignError::Io)?;
    if FileType::from_raw_mode(st.st_mode) != FileType::RegularFile {
        return Err(ForeignError::WrongType);
    }
    if st.st_uid != owner.0 {
        return Err(ForeignError::NotOwned);
    }
    let size = u64::try_from(st.st_size).unwrap_or(u64::MAX);
    Ok((File::from(fd), size))
}

/// `ours`, at most `MAX_BYTES`.
fn checked(fd: OwnedFd, owner: Owner) -> Result<(File, u64), ForeignError> {
    let (file, size) = ours(fd, owner)?;
    if size > MAX_BYTES {
        return Err(ForeignError::TooLarge);
    }
    Ok((file, size))
}

/// Reads at most `MAX_BYTES` into a buffer sized up front (no reallocation copies of the
/// secret bytes).
fn read_all(file: File, size: u64) -> Result<Secret<Vec<u8>>, ForeignError> {
    let cap = usize::try_from(size.min(MAX_BYTES)).unwrap_or(0) + 1;
    let mut out = Secret::new(Vec::with_capacity(cap));
    file.take(MAX_BYTES + 1)
        .read_to_end(out.expose_mut())
        .map_err(|_| ForeignError::Io)?;
    if out.expose().len() as u64 > MAX_BYTES {
        return Err(ForeignError::TooLarge);
    }
    Ok(out)
}

/// Opens another tool's file read-only, following a link as 1.x did, without blocking.
fn open_fd(path: &Path) -> Result<Option<OwnedFd>, ForeignError> {
    match rustix::fs::open(path, READ_FLAGS, Mode::empty()) {
        Ok(fd) => Ok(Some(fd)),
        Err(Errno::NOENT) => Ok(None),
        Err(Errno::LOOP | Errno::NOTDIR) => Err(ForeignError::WrongType),
        Err(_) => Err(ForeignError::Io),
    }
}

/// Reads another tool's file (module docs). `Ok(None)` when it does not exist.
pub fn read(path: &Path, owner: Owner) -> Result<Option<Secret<Vec<u8>>>, ForeignError> {
    let Some(fd) = open_fd(path)? else {
        return Ok(None);
    };
    let (file, size) = checked(fd, owner)?;
    read_all(file, size).map(Some)
}

/// Opens another tool's file for a reader that reads it itself (037b: Cursor's SQLite
/// `state.vscdb`): the same open and checks as `read` (a link followed as 1.x, a regular
/// file of the session user), read-only, with no size cap (the reader reads only what it
/// needs). `Ok(None)` when it does not exist. Nothing is read or changed here.
///
/// The checks cover this handle only. SQLite opens its file by name, and it takes even
/// `/proc/self/fd/N` as a name (it follows the link's text, 037b review M1), so a reader
/// like that must check that the name it opens still holds this handle's file (device
/// and inode), before its open and after its reads (cursor.rs `same_file`).
pub fn open(path: &Path, owner: Owner) -> Result<Option<File>, ForeignError> {
    let Some(fd) = open_fd(path)? else {
        return Ok(None);
    };
    ours(fd, owner).map(|(file, _)| Some(file))
}

/// True when `path` does not exist, following links (1.x `signed_out_file`: a dangling
/// link reads as `FileNotFoundError`, a sign-out).
pub fn is_missing(path: &Path) -> bool {
    matches!(rustix::fs::stat(path), Err(Errno::NOENT))
}

/// 1.x `file_login_stamp`: inode, mtime (ns) and size of the file a sign-in lives in,
/// following links (`os.stat`). `None` when it cannot be looked at.
pub fn stamp(path: &Path) -> Option<String> {
    let st = rustix::fs::stat(path).ok()?;
    let ns = i128::from(st.st_mtime) * 1_000_000_000 + i128::from(st.st_mtime_nsec);
    Some(format!("{}:{ns}:{}", st.st_ino, st.st_size))
}

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

/// The final target of `path`: itself, or (a link) its resolved target, which must exist
/// as a regular file of ours (1.x: dangling or looping links, non-files and foreign files
/// are refused).
fn target_of(path: &Path, owner: Owner) -> Result<PathBuf, ForeignError> {
    let st = rustix::fs::statat(rustix::fs::CWD, path, AtFlags::SYMLINK_NOFOLLOW).map_err(|e| {
        if e == Errno::NOENT {
            ForeignError::Changed
        } else {
            ForeignError::Io
        }
    })?;
    if FileType::from_raw_mode(st.st_mode) != FileType::Symlink {
        return Ok(path.to_path_buf());
    }
    let target = std::fs::canonicalize(path).map_err(|_| ForeignError::WrongType)?;
    let st = rustix::fs::stat(&target).map_err(|_| ForeignError::WrongType)?;
    if FileType::from_raw_mode(st.st_mode) != FileType::RegularFile {
        return Err(ForeignError::WrongType);
    }
    if st.st_uid != owner.0 {
        return Err(ForeignError::NotOwned);
    }
    Ok(target)
}

/// Replaces another tool's file with `bytes`, only while it still holds `expected`
/// (module docs). Call it under the tool's own lock, right after `MkdirLock::still_held`.
pub fn replace(
    path: &Path,
    bytes: &[u8],
    expected: &[u8],
    owner: Owner,
) -> Result<(), ForeignError> {
    let target = target_of(path, owner)?;
    let (Some(parent), Some(name)) = (target.parent(), target.file_name()) else {
        return Err(ForeignError::WrongType);
    };
    let dir = rustix::fs::open(
        if parent.as_os_str().is_empty() {
            Path::new(".")
        } else {
            parent
        },
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .map_err(|_| ForeignError::Io)?;
    let dst = rustix::fs::fstat(&dir).map_err(|_| ForeignError::Io)?;
    if dst.st_uid != owner.0 {
        return Err(ForeignError::NotOwned);
    }
    // Compare-before-write on the file in that folder, never followed now.
    let fd = match rustix::fs::openat(&dir, name, READ_FLAGS | OFlags::NOFOLLOW, Mode::empty()) {
        Ok(fd) => fd,
        Err(Errno::NOENT) => return Err(ForeignError::Changed),
        Err(Errno::LOOP) => return Err(ForeignError::WrongType),
        Err(_) => return Err(ForeignError::Io),
    };
    let (file, size) = checked(fd, owner)?;
    let current = read_all(file, size)?;
    if current.expose().as_slice() != expected {
        return Err(ForeignError::Changed);
    }
    let mut tries = 0;
    let (tmp, fd) = loop {
        let n = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let mut tmp = std::ffi::OsString::from(".");
        tmp.push(name);
        tmp.push(format!(".{}.{n:x}.tmp", std::process::id()));
        match rustix::fs::openat(
            &dir,
            tmp.as_os_str(),
            OFlags::WRONLY
                | OFlags::CREATE
                | OFlags::EXCL
                | OFlags::NOFOLLOW
                | OFlags::NOCTTY
                | OFlags::CLOEXEC,
            Mode::from_raw_mode(0o600),
        ) {
            Ok(fd) => break (tmp, fd),
            Err(Errno::EXIST) if tries < 8 => tries += 1,
            Err(_) => return Err(ForeignError::Io),
        }
    };
    let result = (|| -> Result<(), ForeignError> {
        // The mode on the handle itself (the umask may have cut it).
        rustix::fs::fchmod(&fd, Mode::from_raw_mode(0o600)).map_err(|_| ForeignError::Io)?;
        let mut f = File::from(fd);
        f.write_all(bytes).map_err(|_| ForeignError::Io)?;
        f.sync_all().map_err(|_| ForeignError::Io)?;
        drop(f);
        rustix::fs::renameat(&dir, tmp.as_os_str(), &dir, name).map_err(|_| ForeignError::Io)
    })();
    if result.is_err() {
        let _ = rustix::fs::unlinkat(&dir, tmp.as_os_str(), AtFlags::empty());
        return result;
    }
    let _ = rustix::fs::fsync(&dir);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::tests::scratch;
    use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};

    fn mode(p: &Path) -> u32 {
        std::fs::symlink_metadata(p).unwrap().permissions().mode() & 0o7777
    }

    #[test]
    fn read_follows_links_like_1x_but_takes_only_our_regular_files() {
        let s = scratch("foreign-read");
        let me = Owner::current();
        let f = s.join("creds.json");
        std::fs::write(&f, b"{\"a\":1}").unwrap();
        std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(read(&f, me).unwrap().unwrap().expose(), b"{\"a\":1}");
        // Reading never changes the mode.
        assert_eq!(mode(&f), 0o644);
        // A dotfiles link is followed.
        let l = s.join("link.json");
        symlink(&f, &l).unwrap();
        assert_eq!(read(&l, me).unwrap().unwrap().expose(), b"{\"a\":1}");
        assert!(read(&s.join("missing.json"), me).unwrap().is_none());
        // A dangling link reads as missing (1.x `read_text`: FileNotFoundError).
        let d = s.join("dangling.json");
        symlink(s.join("nowhere"), &d).unwrap();
        assert!(read(&d, me).unwrap().is_none());
        assert!(is_missing(&d));
        assert!(is_missing(&s.join("missing.json")));
        // A folder, a FIFO: refused at once (never waited on).
        assert_eq!(read(&s, me).map(|_| ()), Err(ForeignError::WrongType));
        let dfd = rustix::fs::open(&s, OFlags::RDONLY, Mode::empty()).unwrap();
        rustix::fs::mknodat(&dfd, "fifo", FileType::Fifo, Mode::from_raw_mode(0o600), 0).unwrap();
        assert_eq!(
            read(&s.join("fifo"), me).map(|_| ()),
            Err(ForeignError::WrongType)
        );
        // Another user's file.
        assert_eq!(
            read(&f, Owner(me.0.wrapping_add(1))).map(|_| ()),
            Err(ForeignError::NotOwned)
        );
        // Over the cap.
        let big = s.join("big.json");
        std::fs::write(&big, vec![b' '; usize::try_from(MAX_BYTES).unwrap() + 1]).unwrap();
        assert_eq!(read(&big, me).map(|_| ()), Err(ForeignError::TooLarge));
        assert_eq!(ForeignError::Changed.message(), MSG_FOREIGN_CHANGED);
    }

    /// 037b: `open` checks as `read` does (link followed, regular files of the session
    /// user only), has no size cap, and changes nothing.
    #[test]
    fn open_checks_like_read_without_the_cap() {
        let s = scratch("foreign-open");
        let me = Owner::current();
        let f = s.join("state.vscdb");
        std::fs::write(&f, vec![b'x'; usize::try_from(MAX_BYTES).unwrap() + 1]).unwrap();
        std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o644)).unwrap();
        let before = std::fs::metadata(&f).unwrap();
        let got = open(&f, me).unwrap().unwrap();
        let st = rustix::fs::fstat(&got).unwrap();
        assert_eq!(st.st_ino, before.ino());
        assert_eq!(mode(&f), 0o644);
        let l = s.join("link.vscdb");
        symlink(&f, &l).unwrap();
        assert!(open(&l, me).unwrap().is_some());
        assert!(open(&s.join("missing"), me).unwrap().is_none());
        assert_eq!(open(&s, me).map(|_| ()), Err(ForeignError::WrongType));
        assert_eq!(
            open(&f, Owner(me.0.wrapping_add(1))).map(|_| ()),
            Err(ForeignError::NotOwned)
        );
        let after = std::fs::metadata(&f).unwrap();
        assert_eq!(
            (
                after.mtime(),
                after.mtime_nsec(),
                after.ctime(),
                after.ctime_nsec()
            ),
            (
                before.mtime(),
                before.mtime_nsec(),
                before.ctime(),
                before.ctime_nsec()
            )
        );
    }

    #[test]
    fn replace_compares_first_keeps_the_link_and_never_touches_the_folder() {
        let s = scratch("foreign-write");
        let me = Owner::current();
        let home = s.join("tool");
        std::fs::create_dir(&home).unwrap();
        // Another tool's folder mode (umask 002): never reset to 0700.
        std::fs::set_permissions(&home, std::fs::Permissions::from_mode(0o775)).unwrap();
        let f = home.join("creds.json");
        std::fs::write(&f, b"old").unwrap();
        std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o644)).unwrap();
        // The bytes changed meanwhile: nothing is written.
        assert_eq!(
            replace(&f, b"new", b"other", me),
            Err(ForeignError::Changed)
        );
        assert_eq!(std::fs::read(&f).unwrap(), b"old");
        replace(&f, b"new", b"old", me).unwrap();
        assert_eq!(std::fs::read(&f).unwrap(), b"new");
        assert_eq!(mode(&f), 0o600);
        assert_eq!(mode(&home), 0o775, "the tool's folder mode was changed");
        // A dotfiles link: the target is replaced, the link survives.
        let dots = s.join("dotfiles");
        std::fs::create_dir(&dots).unwrap();
        let real = dots.join("creds.json");
        std::fs::write(&real, b"v1").unwrap();
        let link = home.join("linked.json");
        symlink(&real, &link).unwrap();
        replace(&link, b"v2", b"v1", me).unwrap();
        assert!(
            std::fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(std::fs::read(&real).unwrap(), b"v2");
        // Gone meanwhile: Changed, and nothing is created.
        let gone = home.join("gone.json");
        assert_eq!(replace(&gone, b"x", b"", me), Err(ForeignError::Changed));
        assert!(!gone.exists());
        // A dangling link, a link to a folder, a foreign owner: refused.
        let dl = home.join("dl.json");
        symlink(s.join("nowhere"), &dl).unwrap();
        assert_eq!(replace(&dl, b"x", b"", me), Err(ForeignError::WrongType));
        let fl = home.join("fl.json");
        symlink(&dots, &fl).unwrap();
        assert_eq!(replace(&fl, b"x", b"", me), Err(ForeignError::WrongType));
        assert_eq!(
            replace(&f, b"x", b"new", Owner(me.0.wrapping_add(1))),
            Err(ForeignError::NotOwned)
        );
        // No temp file is left behind.
        let left: Vec<_> = std::fs::read_dir(&home)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .filter(|n| n.ends_with(".tmp"))
            .collect();
        assert!(left.is_empty(), "{left:?}");
    }

    #[test]
    fn stamp_changes_with_a_rewrite() {
        let s = scratch("foreign-stamp");
        let f = s.join("c.json");
        std::fs::write(&f, b"a").unwrap();
        let a = stamp(&f).unwrap();
        let ino = std::fs::metadata(&f).unwrap().ino();
        assert!(a.starts_with(&format!("{ino}:")));
        std::fs::write(&f, b"ab").unwrap();
        assert_ne!(stamp(&f).unwrap(), a);
        assert!(stamp(&s.join("none")).is_none());
    }
}
