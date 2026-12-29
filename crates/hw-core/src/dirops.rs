//! Single-name file operations below an opened folder (task 038): the primitives the
//! desktop commands (hw-desktop) build 1.x's own file formats from.
//!
//! `PrivateDir::read`/`write` (storage.rs) hold the usual storage rules. The 1.x desktop
//! files need the steps one by one (their own temporary names, a hard link that never
//! replaces, a lock file next to the data, a backup before a change), so each step is here
//! as one call on the opened folder's handle:
//!
//! - every name is one plain file name (`plain_name`); nothing is opened by path;
//! - no link is ever followed (`O_NOFOLLOW`, `AT_SYMLINK_NOFOLLOW`), no FIFO blocks an open;
//! - every open is close-on-exec; every new file is `O_EXCL` with the mode asked for;
//! - the result says what was opened (`Meta`), so the caller checks type, owner and links on
//!   the handle, not on a name.
//!
//! The error is the operating system's (`io::Error`): the callers map it to 1.x's codes and
//! never show its text.

use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::{AsFd, BorrowedFd};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::Path;

use rustix::fs::{AtFlags, FileType, Mode, OFlags};
use rustix::io::Errno;

use crate::secret::Secret;
use crate::storage::{DIR_MODE, FILE_MODE, Owner, PrivateDir, StorageError, plain_name};

/// What a name or handle is (`fstat` / `lstat`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Meta {
    pub dev: u64,
    pub ino: u64,
    /// The whole `st_mode` (type and permission bits).
    pub mode: u32,
    pub uid: u32,
    /// Hard links (`st_nlink`).
    pub links: u64,
    pub size: u64,
}

impl Meta {
    fn of(st: &rustix::fs::Stat) -> Self {
        // The field types differ between architectures; `From`/`try_from` keep it portable.
        #[allow(clippy::useless_conversion)]
        Self {
            dev: u64::from(st.st_dev),
            ino: u64::from(st.st_ino),
            mode: u32::from(st.st_mode),
            uid: st.st_uid,
            links: u64::from(st.st_nlink),
            size: u64::try_from(st.st_size).unwrap_or(u64::MAX),
        }
    }

    fn kind(&self) -> FileType {
        FileType::from_raw_mode(self.mode)
    }

    pub fn is_file(&self) -> bool {
        self.kind() == FileType::RegularFile
    }

    pub fn is_dir(&self) -> bool {
        self.kind() == FileType::Directory
    }

    pub fn is_symlink(&self) -> bool {
        self.kind() == FileType::Symlink
    }

    /// The permission bits with set-id and sticky (1.x `stat.S_IMODE`).
    pub fn perm(&self) -> u32 {
        self.mode & 0o7777
    }

    /// The same file (device and inode).
    pub fn same(&self, other: &Self) -> bool {
        (self.dev, self.ino) == (other.dev, other.ino)
    }
}

/// How `open_at` opens a name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum How {
    /// Read only.
    Read,
    /// Read and write, never created (a lock probe).
    ReadWrite,
    /// Read and write, created 0600 when missing (a lock file).
    Lock,
    /// A new file only (`O_EXCL`), 0600, readable and writable.
    New,
}

const COMMON: OFlags = OFlags::NOFOLLOW
    .union(OFlags::CLOEXEC)
    .union(OFlags::NOCTTY)
    .union(OFlags::NONBLOCK);

/// The deepest folder nesting `remove_tree` deletes (each level holds one descriptor).
pub const MAX_TREE_DEPTH: usize = 512;

fn checked(name: &str) -> io::Result<()> {
    plain_name(name).map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))
}

/// What an opened file is.
pub fn meta(file: impl AsFd) -> io::Result<Meta> {
    Ok(Meta::of(&rustix::fs::fstat(file)?))
}

/// `lstat` of a path: a link itself, never its target. `None` when it does not exist.
pub fn lstat(path: &Path) -> io::Result<Option<Meta>> {
    match rustix::fs::lstat(path) {
        Ok(st) => Ok(Some(Meta::of(&st))),
        Err(Errno::NOENT) => Ok(None),
        Err(e) => Err(e.into()),
    }
}

/// `stat` of a path, links followed.
pub fn stat(path: &Path) -> io::Result<Meta> {
    Ok(Meta::of(&rustix::fs::stat(path)?))
}

/// Opens a path read-only; its last component may not be a link and never blocks.
pub fn open_path(path: &Path) -> io::Result<File> {
    let fd = rustix::fs::open(path, OFlags::RDONLY | COMMON, Mode::empty())?;
    Ok(File::from(fd))
}

/// Sets the permission bits on an open file.
pub fn chmod(file: impl AsFd, mode: u32) -> io::Result<()> {
    Ok(rustix::fs::fchmod(file, Mode::from_raw_mode(mode))?)
}

/// Reads at most `max` bytes from the start; `None` when there are more.
pub fn read_capped(file: &File, max: u64) -> io::Result<Option<Vec<u8>>> {
    use std::io::Seek;
    let mut f = file;
    f.seek(io::SeekFrom::Start(0))?;
    let mut out = Vec::new();
    f.take(max.saturating_add(1)).read_to_end(&mut out)?;
    Ok((out.len() as u64 <= max).then_some(out))
}

/// The first bytes of a file, at most `N`, in one read: nothing after them is ever read.
pub fn read_head<const N: usize>(mut file: &File) -> io::Result<Vec<u8>> {
    let mut out = [0u8; N];
    let n = file.read(&mut out)?;
    Ok(out[..n].to_vec())
}

/// `N` random bytes from the kernel.
pub fn random<const N: usize>() -> io::Result<[u8; N]> {
    let mut out = [0u8; N];
    let f = File::open("/dev/urandom")?;
    (&f).read_exact(&mut out)?;
    Ok(out)
}

/// 16 lowercase hex digits (1.x `os.urandom(8).hex()`), for a temporary's name.
pub fn random_hex() -> io::Result<String> {
    use std::fmt::Write as _;
    let mut s = String::with_capacity(16);
    for b in random::<8>()? {
        let _ = write!(s, "{b:02x}");
    }
    Ok(s)
}

/// Whether another process holds a POSIX (`fcntl`) or `flock` lock on `file` (opened for
/// writing). Each probe lock is released at once; any error counts as held.
///
/// Never probe a file on which this process itself holds a POSIX lock: a POSIX lock belongs
/// to the process, not to the open file, so the probe would find it free, and closing ANY
/// descriptor of that file drops it. No Hearthwire code takes a POSIX lock (its own locks
/// are `flock`, lock.rs); the only caller probes Chromium's `LOCK` files (hw-desktop
/// webdata). A source test (tests/desktop_policy.rs, crate `hearthwire`) pins both.
pub fn is_locked(file: &File) -> bool {
    use rustix::fs::FlockOperation as Op;
    if rustix::fs::fcntl_lock(file, Op::NonBlockingLockExclusive).is_err() {
        return true;
    }
    if rustix::fs::fcntl_lock(file, Op::Unlock).is_err()
        || rustix::fs::flock(file, Op::NonBlockingLockExclusive).is_err()
    {
        return true;
    }
    rustix::fs::flock(file, Op::Unlock).is_err()
}

/// Whether the process `pid` exists (1.x `os.kill(pid, 0)`); anything unclear is "yes".
pub fn process_exists(pid: i32) -> bool {
    let Some(pid) = rustix::process::Pid::from_raw(pid) else {
        return true;
    };
    rustix::process::test_kill_process(pid) != Err(Errno::SRCH)
}

/// One entry of a listing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub name: OsString,
    pub is_dir: bool,
    pub is_file: bool,
}

impl PrivateDir {
    /// What this folder is.
    pub fn meta(&self) -> io::Result<Meta> {
        meta(self.fd())
    }

    /// `lstat` of `name` in this folder; `None` when it is missing.
    pub fn stat_at(&self, name: &str) -> io::Result<Option<Meta>> {
        checked(name)?;
        self.stat_os(OsStr::new(name))
    }

    fn stat_os(&self, name: &OsStr) -> io::Result<Option<Meta>> {
        stat_in(self.fd().as_fd(), name)
    }

    /// Opens `name` (module rules). Nothing is checked but the name: look at `meta`.
    pub fn open_at(&self, name: &str, how: How) -> io::Result<File> {
        open_in(self.fd().as_fd(), name, how)
    }

    /// A new file `name` with `data` at exactly `mode`, fsynced; removed again on a failure.
    pub fn create_at(&self, name: &str, data: &[u8], mode: u32) -> io::Result<()> {
        let mut file = self.open_at(name, How::New)?;
        let written = (|| {
            chmod(&file, mode)?;
            file.write_all(data)?;
            file.sync_all()
        })();
        if written.is_err() {
            let _ = self.unlink_at(name);
        }
        written
    }

    /// Renames `from` over `to`, both in this folder.
    pub fn rename_at(&self, from: &str, to: &str) -> io::Result<()> {
        checked(from)?;
        checked(to)?;
        Ok(rustix::fs::renameat(self.fd(), from, self.fd(), to)?)
    }

    /// A hard link `to` for `from`, both in this folder: never replaces an existing name.
    pub fn link_at(&self, from: &str, to: &str) -> io::Result<()> {
        checked(from)?;
        checked(to)?;
        Ok(rustix::fs::linkat(
            self.fd(),
            from,
            self.fd(),
            to,
            AtFlags::empty(),
        )?)
    }

    /// Unlinks `name` (a link itself, never its target).
    pub fn unlink_at(&self, name: &str) -> io::Result<()> {
        checked(name)?;
        Ok(rustix::fs::unlinkat(self.fd(), name, AtFlags::empty())?)
    }

    /// Removes the empty folder `name`.
    pub fn rmdir_at(&self, name: &str) -> io::Result<()> {
        checked(name)?;
        Ok(rustix::fs::unlinkat(self.fd(), name, AtFlags::REMOVEDIR)?)
    }

    /// Makes the folder `name` 0700 when it is missing; an existing one keeps its mode.
    pub fn mkdir_at(&self, name: &str) -> io::Result<()> {
        checked(name)?;
        match rustix::fs::mkdirat(self.fd(), name, Mode::from_raw_mode(DIR_MODE)) {
            Ok(()) | Err(Errno::EXIST) => Ok(()),
            Err(e) => Err(e.into()),
        }
    }

    /// fsync of the folder.
    pub fn sync(&self) -> io::Result<()> {
        Ok(rustix::fs::fsync(self.fd())?)
    }

    /// Another handle on the same folder.
    pub fn dup(&self) -> io::Result<Self> {
        Ok(Self::from_checked(
            rustix::io::fcntl_dupfd_cloexec(self.fd(), 3)?,
            self.owner(),
        ))
    }

    /// This folder with another owner expected of what is in it. For tests: a stranger's
    /// file in our folder cannot be made without root.
    pub fn expecting(&self, owner: Owner) -> io::Result<Self> {
        let fd = rustix::io::fcntl_dupfd_cloexec(self.fd(), 3)?;
        Ok(Self::from_checked(fd, owner))
    }

    /// Every entry but `.` and `..`, any name; nothing is opened or followed.
    pub fn entries(&self) -> io::Result<Vec<Entry>> {
        let mut out = Vec::new();
        for e in rustix::fs::Dir::read_from(self.fd())? {
            out.extend(entry(self.fd().as_fd(), &e?)?);
        }
        Ok(out)
    }

    /// The entries one by one (`Listing`).
    pub fn list(self) -> io::Result<Listing> {
        let owner = self.owner();
        let stream = rustix::fs::Dir::new(self.into_fd())?;
        Ok(Listing { stream, owner })
    }

    /// Opens the folder `name` below this one for reading, whatever its bytes are (a
    /// listing's name); never through a link, never changed. No owner check: the caller
    /// looks at `meta()` if it matters.
    pub fn open_dir_os(&self, name: &OsStr) -> io::Result<Self> {
        open_dir_in(self.fd().as_fd(), name, self.owner())
    }

    /// Deletes `name` and everything below it (1.x `webdata.remove_entry`): a link is
    /// unlinked, never followed; each folder is opened with `O_NOFOLLOW` relative to its
    /// parent's handle, so a folder swapped for a link meanwhile is refused. The top
    /// folder of another user is `NotOwned` (folders below it are not looked at, as in 1.x);
    /// a missing name is fine.
    pub fn remove_tree(&self, name: &OsStr) -> Result<(), StorageError> {
        single(name).map_err(|_| StorageError::BadName)?;
        let Some(m) = self.stat_os(name).map_err(|_| StorageError::Io)? else {
            return Ok(());
        };
        if m.is_dir() && m.uid != self.owner().0 {
            return Err(StorageError::NotOwned);
        }
        self.remove_inner(name, m.is_dir(), 0)
            .map_err(|_| StorageError::Io)
    }

    fn remove_inner(&self, name: &OsStr, is_dir: bool, depth: usize) -> io::Result<()> {
        let gone = |r: Result<(), Errno>| match r {
            Ok(()) | Err(Errno::NOENT) => Ok(()),
            Err(e) => Err(io::Error::from(e)),
        };
        if !is_dir {
            return gone(rustix::fs::unlinkat(self.fd(), name, AtFlags::empty()));
        }
        if depth >= MAX_TREE_DEPTH {
            return Err(io::Error::from(io::ErrorKind::InvalidData));
        }
        let child = match self.open_dir_os(name) {
            Ok(c) => c,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e),
        };
        for e in child.entries()? {
            child.remove_inner(&e.name, e.is_dir, depth + 1)?;
        }
        drop(child);
        gone(rustix::fs::unlinkat(self.fd(), name, AtFlags::REMOVEDIR))
    }

    /// Reads the key file `name`: a regular file of ours, no permission bit for group or
    /// others, exactly `N` bytes, and one hard link (036 review I5: a second name could
    /// carry the key out of this folder). All of it is checked on the opened handle.
    /// `None` when it does not exist; nothing is ever repaired.
    pub fn read_key<const N: usize>(
        &self,
        name: &str,
    ) -> Result<Option<Secret<[u8; N]>>, KeyError> {
        let file = match self.open_at(name, How::Read) {
            Ok(f) => f,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => {
                let odd = [Errno::LOOP, Errno::ACCESS, Errno::NXIO, Errno::ISDIR];
                let unusable = odd
                    .iter()
                    .any(|o| e.raw_os_error() == Some(o.raw_os_error()));
                return Err(if unusable {
                    KeyError::Unusable
                } else {
                    KeyError::Io
                });
            }
        };
        let m = meta(&file).map_err(|_| KeyError::Io)?;
        if !m.is_file()
            || m.uid != self.owner().0
            || m.perm() & 0o077 != 0
            || m.size != N as u64
            || m.links != 1
        {
            return Err(KeyError::Unusable);
        }
        let mut key = Secret::new([0u8; N]);
        (&file)
            .read_exact(key.expose_mut())
            .map_err(|_| KeyError::Io)?;
        Ok(Some(key))
    }
}

/// A folder of ours whose entries are read one by one: one descriptor and a small buffer,
/// however many there are. For a folder whose size somebody else decides.
#[derive(Debug)]
pub struct Listing {
    stream: rustix::fs::Dir,
    owner: Owner,
}

impl Listing {
    /// The next entry but `.` and `..`, any name; nothing is opened or followed.
    pub fn next_entry(&mut self) -> Option<io::Result<Entry>> {
        loop {
            let e = match self.stream.read()? {
                Ok(e) => e,
                Err(e) => return Some(Err(e.into())),
            };
            let one = self.stream.fd().map_err(io::Error::from);
            if let Some(e) = one.and_then(|fd| entry(fd, &e)).transpose() {
                return Some(e);
            }
        }
    }

    /// As `PrivateDir::open_at`.
    pub fn open_at(&self, name: &str, how: How) -> io::Result<File> {
        open_in(self.stream.fd()?, name, how)
    }

    /// As `PrivateDir::open_dir_os`, for listing it.
    pub fn open_dir_os(&self, name: &OsStr) -> io::Result<Self> {
        open_dir_in(self.stream.fd()?, name, self.owner)?.list()
    }
}

/// A listed entry of the folder `dir`, `None` for `.` and `..`.
fn entry(dir: BorrowedFd<'_>, e: &rustix::fs::DirEntry) -> io::Result<Option<Entry>> {
    let raw = e.file_name().to_bytes();
    if raw == b"." || raw == b".." {
        return Ok(None);
    }
    let name = OsString::from_vec(raw.to_vec());
    let kind = match e.file_type() {
        FileType::Unknown => stat_in(dir, &name)?.map(|m| m.kind()),
        k => Some(k),
    };
    Ok(Some(Entry {
        is_dir: kind == Some(FileType::Directory),
        is_file: kind == Some(FileType::RegularFile),
        name,
    }))
}

fn stat_in(dir: BorrowedFd<'_>, name: &OsStr) -> io::Result<Option<Meta>> {
    match rustix::fs::statat(dir, name, AtFlags::SYMLINK_NOFOLLOW) {
        Ok(st) => Ok(Some(Meta::of(&st))),
        Err(Errno::NOENT) => Ok(None),
        Err(e) => Err(e.into()),
    }
}

fn open_in(dir: BorrowedFd<'_>, name: &str, how: How) -> io::Result<File> {
    checked(name)?;
    let (flags, mode) = match how {
        How::Read => (OFlags::RDONLY, 0),
        How::ReadWrite => (OFlags::RDWR, 0),
        How::Lock => (OFlags::RDWR | OFlags::CREATE, FILE_MODE),
        How::New => (OFlags::RDWR | OFlags::CREATE | OFlags::EXCL, FILE_MODE),
    };
    let fd = rustix::fs::openat(dir, name, flags | COMMON, Mode::from_raw_mode(mode))?;
    Ok(File::from(fd))
}

/// Opens a folder without an owner check: `owner` is only what the handle expects of what
/// is in it.
fn open_dir_in(dir: BorrowedFd<'_>, name: &OsStr, owner: Owner) -> io::Result<PrivateDir> {
    single(name)?;
    let fd = rustix::fs::openat(
        dir,
        name,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )?;
    Ok(PrivateDir::from_checked(fd, owner))
}

/// Why `read_key` gave no key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyError {
    /// The file is there but not one we trust.
    Unusable,
    Io,
}

/// One component: not empty, no `/`, not `.` or `..`.
fn single(name: &OsStr) -> io::Result<()> {
    let b = name.as_bytes();
    if b.is_empty() || b == b"." || b == b".." || b.contains(&b'/') || b.contains(&0) {
        return Err(io::Error::from(io::ErrorKind::InvalidInput));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::{Access, Owner};
    use std::os::unix::fs::{PermissionsExt, symlink};
    use std::path::PathBuf;

    fn scratch(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("hw-dirops-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir(&d).unwrap();
        d
    }

    fn open(d: &Path) -> PrivateDir {
        PrivateDir::open(d, &[], Access::Read, Owner::current())
            .unwrap()
            .unwrap()
    }

    #[test]
    fn a_link_is_never_followed_and_a_fifo_never_blocks() {
        let d = scratch("follow");
        let dir = open(&d);
        std::fs::write(d.join("real"), b"x").unwrap();
        symlink(d.join("real"), d.join("link")).unwrap();
        for how in [How::Read, How::ReadWrite, How::Lock] {
            assert!(dir.open_at("link", how).is_err(), "{how:?}");
            assert!(dir.open_at("real", how).is_ok(), "{how:?}");
        }
        assert!(dir.open_at("link", How::New).is_err());
        assert!(dir.open_at("real", How::New).is_err(), "O_EXCL");
        assert!(dir.stat_at("link").unwrap().unwrap().is_symlink());
        assert_eq!(
            open_path(&d.join("link"))
                .err()
                .and_then(|e| e.raw_os_error()),
            Some(Errno::LOOP.raw_os_error())
        );
        rustix::fs::mknodat(
            dir.fd(),
            "fifo",
            FileType::Fifo,
            Mode::from_raw_mode(0o600),
            0,
        )
        .unwrap();
        let f = dir.open_at("fifo", How::Read).unwrap();
        assert!(!meta(&f).unwrap().is_file());
        for bad in ["", ".", "..", "a/b", "../x"] {
            assert!(dir.open_at(bad, How::New).is_err(), "{bad:?}");
            assert!(dir.unlink_at(bad).is_err(), "{bad:?}");
        }
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn create_sets_the_mode_and_link_never_replaces() {
        let d = scratch("create");
        let dir = open(&d);
        dir.create_at("a", b"one", 0o640).unwrap();
        let m = dir.stat_at("a").unwrap().unwrap();
        assert_eq!((m.perm(), m.links, m.size), (0o640, 1, 3));
        dir.create_at("b", b"two", 0o600).unwrap();
        assert!(dir.link_at("a", "b").is_err(), "a link replaced a file");
        assert_eq!(std::fs::read(d.join("b")).unwrap(), b"two");
        dir.link_at("a", "c").unwrap();
        assert_eq!(dir.stat_at("a").unwrap().unwrap().links, 2);
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// 036 review I5, and the other rules of a key file.
    #[test]
    fn a_key_with_a_second_name_or_an_odd_shape_is_refused() {
        let d = scratch("key");
        let dir = open(&d);
        let read = |dir: &PrivateDir| dir.read_key::<4>("key").map(|k| k.map(|k| *k.expose()));
        assert_eq!(read(&dir), Ok(None));
        dir.create_at("key", b"keys", 0o600).unwrap();
        assert_eq!(read(&dir), Ok(Some(*b"keys")));

        dir.link_at("key", "other").unwrap();
        assert_eq!(read(&dir), Err(KeyError::Unusable));
        assert_eq!(dir.read("key", 9), Ok(Some(b"keys".to_vec()))); // Other files: no such rule.
        dir.unlink_at("other").unwrap();
        for mode in [0o640, 0o604, 0o620, 0o000] {
            let to = std::fs::Permissions::from_mode(mode);
            std::fs::set_permissions(d.join("key"), to).unwrap();
            assert_eq!(read(&dir), Err(KeyError::Unusable), "{mode:o}");
        }
        std::fs::set_permissions(d.join("key"), std::fs::Permissions::from_mode(0o600)).unwrap();
        let stranger = dir.expecting(Owner(dir.owner().0 + 1)).unwrap();
        assert_eq!(read(&stranger), Err(KeyError::Unusable));
        assert!(dir.read_key::<3>("key").is_err() && dir.read_key::<5>("key").is_err());

        std::fs::rename(d.join("key"), d.join("real")).unwrap();
        symlink("real", d.join("key")).unwrap();
        assert_eq!(read(&dir), Err(KeyError::Unusable));
        dir.unlink_at("key").unwrap();
        dir.mkdir_at("key").unwrap();
        assert_eq!(read(&dir), Err(KeyError::Unusable));
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn remove_tree_never_follows_a_link_or_takes_a_foreign_folder() {
        let d = scratch("tree");
        std::fs::create_dir_all(d.join("out/keep")).unwrap();
        std::fs::write(d.join("out/keep/f"), b"x").unwrap();
        std::fs::create_dir_all(d.join("t/a/b")).unwrap();
        std::fs::write(d.join("t/a/b/f"), b"x").unwrap();
        symlink(d.join("out"), d.join("t/a/link")).unwrap();
        symlink(d.join("out"), d.join("toplink")).unwrap();
        let dir = open(&d);
        let other = PrivateDir::from_checked(
            rustix::io::fcntl_dupfd_cloexec(dir.fd(), 3).unwrap(),
            Owner(Owner::current().0 + 1),
        );
        assert_eq!(
            other.remove_tree(OsStr::new("t")),
            Err(StorageError::NotOwned)
        );
        assert!(d.join("t/a/b/f").exists());
        // A folder swapped for a link after the listing said "folder".
        assert!(dir.open_dir_os(OsStr::new("toplink")).is_err());
        dir.remove_tree(OsStr::new("t")).unwrap();
        dir.remove_tree(OsStr::new("toplink")).unwrap();
        dir.remove_tree(OsStr::new("missing")).unwrap();
        assert!(!d.join("t").exists() && !d.join("toplink").is_symlink());
        assert!(d.join("out/keep/f").exists(), "a link was followed");
        for bad in ["", ".", "..", "out/keep"] {
            assert_eq!(
                dir.remove_tree(OsStr::new(bad)),
                Err(StorageError::BadName),
                "{bad:?}"
            );
        }
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn locks_of_another_handle_are_seen() {
        let d = scratch("lock");
        let dir = open(&d);
        let a = dir.open_at("l", How::Lock).unwrap();
        assert_eq!(a.metadata().unwrap().permissions().mode() & 0o777, 0o600);
        let b = dir.open_at("l", How::ReadWrite).unwrap();
        assert!(!is_locked(&b));
        a.try_lock().unwrap();
        assert!(is_locked(&b), "a flock of another open file");
        a.unlock().unwrap();
        assert!(!is_locked(&b));
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn small_helpers() {
        let h = random_hex().unwrap();
        assert!(
            h.len() == 16
                && h.bytes()
                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        );
        assert_ne!(h, random_hex().unwrap());
        assert!(process_exists(i32::try_from(std::process::id()).unwrap()));
        assert!(!process_exists(i32::MAX));
        let d = scratch("read");
        let dir = open(&d);
        dir.create_at("f", b"12345", 0o600).unwrap();
        let f = dir.open_at("f", How::Read).unwrap();
        assert_eq!(read_capped(&f, 5).unwrap(), Some(b"12345".to_vec()));
        assert_eq!(read_capped(&f, 4).unwrap(), None);
        assert_eq!(read_capped(&f, 5).unwrap(), Some(b"12345".to_vec()));
        // Only the head was read: what follows is still to come.
        let f = dir.open_at("f", How::Read).unwrap();
        assert_eq!(read_head::<3>(&f).unwrap(), b"123");
        assert_eq!(read_head::<32>(&f).unwrap(), b"45");
        assert!(read_head::<3>(&f).unwrap().is_empty());
        std::fs::remove_dir_all(&d).unwrap();
    }
}
