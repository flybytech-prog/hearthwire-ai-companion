//! Storage rules (plan §2.5): session user only.
//!
//! - Every folder Hearthwire creates is 0700, every file 0600.
//! - A file is written to a temp file in the same folder (`O_CREAT|O_EXCL|O_NOFOLLOW`,
//!   0600), fsynced, renamed over the old name, and then the folder is fsynced. A failed
//!   write leaves the old file whole and removes the temp file.
//! - Every folder below the XDG base and every file is opened with `O_NOFOLLOW` and
//!   owner-checked on the opened handle (no check-then-open gap).
//! - Compare-before-write: a file that already holds the new bytes is not rewritten.
//! - Reads have a size cap.
//!
//! 1.x behaviour kept (core/webdata.py `open_base`/`open_child_dir`, core/storage.py):
//! the XDG base itself is the user's choice and may be a symlink, so it is followed, but it
//! must be ours; a folder below it that has the wrong mode is reset to 0700 on a write
//! (fixed, as `open_child_dir(create=True)`), and left alone on a read.
//! 2.0 differences (build.md): a symlink at a file is refused on read and on write (1.x
//! `follow_symlinks=False` replaced the link); a file writable by group or others is
//! refused on read (it may hold someone else's bytes); paths come from the `Dirs` trait.
//!
//! Wrong modes, what is fixed and what is refused (036 decision 2):
//! - a folder of ours below the base with another mode: reset to 0700 on a write, left
//!   alone on a read;
//! - a file of ours with another mode than 0600 that is not writable by group or others
//!   (0644, 0400, 0700, ...): read normally; on a write it is replaced by a fresh 0600 file,
//!   and when it already holds the new bytes (the "unchanged" path) its mode is set to
//!   0600 on the opened handle;
//! - a file of ours writable by group or others (0664, 0666, 0620, ...): refused on a read;
//!   on a write it counts as "present, contents unknown": `Expect::Any` replaces it by a
//!   fresh 0600 file (atomic rename, never written through), `Expect::Absent` and
//!   `Expect::Current` give `Conflict`;
//! - refused always, never replaced: a symlink at the file or a folder, a file or folder
//!   of another uid, a non-regular file.

use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use rustix::fs::{AtFlags, FileType, Mode, OFlags};
use rustix::io::Errno;

/// The folder name below each XDG base (the same as 1.3.x).
pub const APP_DIR: &str = "hearthwire";
/// Mode of every folder Hearthwire creates.
pub const DIR_MODE: u32 = 0o700;
/// Mode of every file Hearthwire writes.
pub const FILE_MODE: u32 = 0o600;

/// The uid every file and folder must belong to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Owner(pub u32);

impl Owner {
    /// This process's real uid (1.x `os.getuid()`).
    pub fn current() -> Self {
        Self(rustix::process::getuid().as_raw())
    }
}

/// Why a storage operation was refused. Each has one fixed sentence (`message`): no
/// path, no file content.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StorageError {
    /// A symlink where a file or folder must be.
    Symlink,
    /// Not owned by the session user.
    NotOwned,
    /// A file writable by group or others.
    UnsafeMode,
    /// Not a regular file / not a folder.
    WrongType,
    /// Larger than the read cap.
    TooLarge,
    /// A name that is not one plain file name.
    BadName,
    /// No usable base folder (unset and no home, or not absolute).
    NoBase,
    /// `XDG_RUNTIME_DIR` unset, relative, or not ours with mode 0700.
    RuntimeDirRefused,
    /// Compare-before-write found other bytes than the caller expected.
    Conflict,
    /// Any other operating-system error.
    Io,
}

pub const MSG_STORAGE_SYMLINK: &str = "a stored file or folder is a symbolic link";
pub const MSG_STORAGE_NOT_OWNED: &str = "a stored file or folder belongs to another user";
pub const MSG_STORAGE_UNSAFE_MODE: &str = "a stored file is writable by other users";
pub const MSG_STORAGE_WRONG_TYPE: &str = "a stored file or folder has the wrong type";
pub const MSG_STORAGE_TOO_LARGE: &str = "a stored file is too large";
pub const MSG_STORAGE_BAD_NAME: &str = "a stored file name is invalid";
pub const MSG_STORAGE_NO_BASE: &str = "the data folder could not be found";
pub const MSG_STORAGE_RUNTIME: &str = "the runtime folder is missing or not private";
pub const MSG_STORAGE_CONFLICT: &str = "a stored file changed meanwhile; nothing was written";
pub const MSG_STORAGE_IO: &str = "a stored file could not be read or written";

impl StorageError {
    pub fn message(self) -> &'static str {
        match self {
            Self::Symlink => MSG_STORAGE_SYMLINK,
            Self::NotOwned => MSG_STORAGE_NOT_OWNED,
            Self::UnsafeMode => MSG_STORAGE_UNSAFE_MODE,
            Self::WrongType => MSG_STORAGE_WRONG_TYPE,
            Self::TooLarge => MSG_STORAGE_TOO_LARGE,
            Self::BadName => MSG_STORAGE_BAD_NAME,
            Self::NoBase => MSG_STORAGE_NO_BASE,
            Self::RuntimeDirRefused => MSG_STORAGE_RUNTIME,
            Self::Conflict => MSG_STORAGE_CONFLICT,
            Self::Io => MSG_STORAGE_IO,
        }
    }
}

fn from_errno(e: Errno) -> StorageError {
    if e == Errno::LOOP {
        StorageError::Symlink
    } else if e == Errno::NOTDIR {
        StorageError::WrongType
    } else {
        StorageError::Io
    }
}

fn from_io(_: io::Error) -> StorageError {
    StorageError::Io
}

// ---------------------------------------------------------------------------------------
// Dirs (rev 3: a trait, so another OS gets its own folders later; Linux = XDG only).

/// Where Hearthwire's files live. Each method returns the **base** folder (the app
/// folder `APP_DIR` goes below it).
pub trait Dirs {
    fn home(&self) -> Result<PathBuf, StorageError>;
    fn data_home(&self) -> Result<PathBuf, StorageError>;
    fn config_home(&self) -> Result<PathBuf, StorageError>;
    fn cache_home(&self) -> Result<PathBuf, StorageError>;
    fn state_home(&self) -> Result<PathBuf, StorageError>;
    /// The runtime folder, only when it is absolute, a real folder (not a symlink),
    /// owned by us and mode exactly 0700 (1.x vault.py `runtime_dir`); else refused.
    fn runtime_dir(&self) -> Result<PathBuf, StorageError>;
}

/// The Linux `Dirs`: the XDG variables, with the 1.x fallbacks.
///
/// - `XDG_DATA_HOME` / `XDG_CONFIG_HOME` / `XDG_CACHE_HOME` / `XDG_STATE_HOME`: used when
///   set, non-empty and absolute; else `~/.local/share`, `~/.config`, `~/.cache`,
///   `~/.local/state` (1.x `data_base`, `config_base`, legacy `cache_base`, agentspanel).
/// - home: `HOME` when absolute; else the passwd entry of our uid (from `/etc/passwd`).
#[derive(Debug, Clone)]
pub struct XdgDirs {
    vars: Vec<(OsString, OsString)>,
    owner: Owner,
    passwd: PathBuf,
}

impl XdgDirs {
    /// From this process's environment.
    pub fn from_env() -> Self {
        Self::from_vars(std::env::vars_os(), Owner::current())
    }

    /// From an explicit variable list (tests, the env capture).
    pub fn from_vars(vars: impl IntoIterator<Item = (OsString, OsString)>, owner: Owner) -> Self {
        Self {
            vars: vars.into_iter().collect(),
            owner,
            passwd: PathBuf::from("/etc/passwd"),
        }
    }

    /// Uses another passwd file (tests only need this; the default is `/etc/passwd`).
    pub fn with_passwd(mut self, path: PathBuf) -> Self {
        self.passwd = path;
        self
    }

    /// The value of `name`, when set.
    pub fn var(&self, name: &str) -> Option<&OsStr> {
        self.vars
            .iter()
            .rev()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_os_str())
    }

    fn absolute(&self, name: &str) -> Option<PathBuf> {
        let v = self.var(name)?;
        let p = Path::new(v);
        (!v.is_empty() && p.is_absolute()).then(|| p.to_path_buf())
    }

    fn base(&self, name: &str, rel: &[&str]) -> Result<PathBuf, StorageError> {
        if let Some(p) = self.absolute(name) {
            return Ok(p);
        }
        let mut p = self.home()?;
        for r in rel {
            p.push(r);
        }
        Ok(p)
    }
}

/// The home folder of `uid` in a passwd file (field 6), when absolute.
pub fn passwd_field(passwd: &Path, uid: u32, field: usize) -> Option<PathBuf> {
    let text = std::fs::read(passwd).ok()?;
    if text.len() > 4 * 1024 * 1024 {
        return None;
    }
    let want = uid.to_string();
    for line in text.split(|b| *b == b'\n') {
        let parts: Vec<&[u8]> = line.split(|b| *b == b':').collect();
        if parts.len() == 7 && parts[2] == want.as_bytes() {
            let v = Path::new(OsStr::from_bytes(parts[field]));
            return v.is_absolute().then(|| v.to_path_buf());
        }
    }
    None
}

impl Dirs for XdgDirs {
    fn home(&self) -> Result<PathBuf, StorageError> {
        self.absolute("HOME")
            .or_else(|| passwd_field(&self.passwd, self.owner.0, 5))
            .ok_or(StorageError::NoBase)
    }
    fn data_home(&self) -> Result<PathBuf, StorageError> {
        self.base("XDG_DATA_HOME", &[".local", "share"])
    }
    fn config_home(&self) -> Result<PathBuf, StorageError> {
        self.base("XDG_CONFIG_HOME", &[".config"])
    }
    fn cache_home(&self) -> Result<PathBuf, StorageError> {
        self.base("XDG_CACHE_HOME", &[".cache"])
    }
    fn state_home(&self) -> Result<PathBuf, StorageError> {
        self.base("XDG_STATE_HOME", &[".local", "state"])
    }
    fn runtime_dir(&self) -> Result<PathBuf, StorageError> {
        let p = self
            .absolute("XDG_RUNTIME_DIR")
            .ok_or(StorageError::RuntimeDirRefused)?;
        let st = rustix::fs::lstat(&p).map_err(|_| StorageError::RuntimeDirRefused)?;
        if FileType::from_raw_mode(st.st_mode) != FileType::Directory
            || st.st_uid != self.owner.0
            || st.st_mode & 0o7777 != DIR_MODE
        {
            return Err(StorageError::RuntimeDirRefused);
        }
        Ok(p)
    }
}

// ---------------------------------------------------------------------------------------
// Private folders and files.

/// One plain file or folder name: not empty, no `/`, no NUL, not `.` or `..`.
pub fn plain_name(name: &str) -> Result<(), StorageError> {
    if name.is_empty() || name == "." || name == ".." || name.contains(['/', '\0']) {
        return Err(StorageError::BadName);
    }
    Ok(())
}

/// Read or write access to a folder chain.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    /// Open only; a missing folder is `Ok(None)`; nothing is changed.
    Read,
    /// Create missing folders 0700 and reset an existing folder's mode to 0700.
    Write,
}

/// An opened folder of ours (base + components), held by its handle.
#[derive(Debug)]
pub struct PrivateDir {
    fd: OwnedFd,
    owner: Owner,
}

/// What `write` did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Written {
    /// The file was replaced (or created).
    Replaced,
    /// The file already held exactly these bytes: nothing was written.
    Unchanged,
}

/// The compare-before-write rule of one write.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Expect<'a> {
    /// Write unless the file already holds the new bytes.
    Any,
    /// Write only if the file is missing (else `Conflict`, unless it holds the new bytes).
    Absent,
    /// Write only if the file still holds exactly these bytes (1.x `expected_text`).
    Current(&'a [u8]),
}

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

/// Stops after `n` bytes with an error: the partial-write test's fault (None = no fault).
type Fault = Option<usize>;

impl PrivateDir {
    /// Opens `base` (followed: the user's choice, but it must be ours), then each
    /// component below it with `O_NOFOLLOW`, owner-checked. With `Access::Write` missing
    /// folders are created 0700 (the base with its parents) and a component's wrong mode
    /// is reset to 0700. With `Access::Read` a missing folder gives `Ok(None)`.
    pub fn open(
        base: &Path,
        components: &[&str],
        access: Access,
        owner: Owner,
    ) -> Result<Option<Self>, StorageError> {
        if !base.is_absolute() {
            return Err(StorageError::NoBase);
        }
        for c in components {
            plain_name(c)?;
        }
        if access == Access::Write {
            std::fs::DirBuilder::new()
                .recursive(true)
                .mode(DIR_MODE)
                .create(base)
                .map_err(from_io)?;
        }
        let fd = match rustix::fs::open(
            base,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
            Mode::empty(),
        ) {
            Ok(fd) => fd,
            Err(Errno::NOENT) if access == Access::Read => return Ok(None),
            Err(e) => return Err(from_errno(e)),
        };
        let st = rustix::fs::fstat(&fd).map_err(from_errno)?;
        if st.st_uid != owner.0 {
            return Err(StorageError::NotOwned);
        }
        let mut dir = Self { fd, owner };
        for c in components {
            match dir.child(c, access)? {
                Some(d) => dir = d,
                None => return Ok(None),
            }
        }
        Ok(Some(dir))
    }

    /// The folder `name` below this one (rules as in `open`).
    pub fn child(&self, name: &str, access: Access) -> Result<Option<Self>, StorageError> {
        plain_name(name)?;
        if access == Access::Write {
            match rustix::fs::mkdirat(&self.fd, name, Mode::from_raw_mode(DIR_MODE)) {
                Ok(()) | Err(Errno::EXIST) => {}
                Err(e) => return Err(from_errno(e)),
            }
        }
        let fd = match rustix::fs::openat(
            &self.fd,
            name,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        ) {
            Ok(fd) => fd,
            Err(Errno::NOENT) if access == Access::Read => return Ok(None),
            // O_DIRECTORY|O_NOFOLLOW on a symlink says ENOTDIR: tell the two apart.
            Err(e) if e == Errno::NOTDIR || e == Errno::LOOP => {
                return Err(
                    match rustix::fs::statat(&self.fd, name, AtFlags::SYMLINK_NOFOLLOW) {
                        Ok(st) if FileType::from_raw_mode(st.st_mode) == FileType::Symlink => {
                            StorageError::Symlink
                        }
                        _ => StorageError::WrongType,
                    },
                );
            }
            Err(e) => return Err(from_errno(e)),
        };
        let st = rustix::fs::fstat(&fd).map_err(from_errno)?;
        if st.st_uid != self.owner.0 {
            return Err(StorageError::NotOwned);
        }
        if access == Access::Write && st.st_mode & 0o7777 != DIR_MODE {
            rustix::fs::fchmod(&fd, Mode::from_raw_mode(DIR_MODE)).map_err(from_errno)?;
        }
        Ok(Some(Self {
            fd,
            owner: self.owner,
        }))
    }

    /// The folder's handle (for `openat`-style callers such as the locks).
    pub fn fd(&self) -> &OwnedFd {
        &self.fd
    }

    /// The uid this folder was checked against.
    pub fn owner(&self) -> Owner {
        self.owner
    }

    /// Opens `name` read-only: a regular file of ours, not writable by group or others,
    /// at most `max_bytes`. `Ok(None)` when it does not exist.
    fn open_file(&self, name: &str, max_bytes: u64) -> Result<Option<File>, StorageError> {
        let Some((file, st)) = self.open_ours(name)? else {
            return Ok(None);
        };
        if st.st_mode & 0o022 != 0 {
            return Err(StorageError::UnsafeMode);
        }
        if u64::try_from(st.st_size).unwrap_or(u64::MAX) > max_bytes {
            return Err(StorageError::TooLarge);
        }
        Ok(Some(file))
    }

    /// Opens `name` read-only (`O_NOFOLLOW`, non-blocking): a regular file of ours, any
    /// mode. `Ok(None)` when it does not exist.
    fn open_ours(&self, name: &str) -> Result<Option<(File, rustix::fs::Stat)>, StorageError> {
        plain_name(name)?;
        let fd = match rustix::fs::openat(
            &self.fd,
            name,
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::NOCTTY | OFlags::CLOEXEC,
            Mode::empty(),
        ) {
            Ok(fd) => fd,
            Err(Errno::NOENT) => return Ok(None),
            Err(e) => return Err(from_errno(e)),
        };
        let st = rustix::fs::fstat(&fd).map_err(from_errno)?;
        if FileType::from_raw_mode(st.st_mode) != FileType::RegularFile {
            return Err(StorageError::WrongType);
        }
        if st.st_uid != self.owner.0 {
            return Err(StorageError::NotOwned);
        }
        Ok(Some((File::from(fd), st)))
    }

    /// Reads `name` (rules of `open_file`). `Ok(None)` when it does not exist.
    pub fn read(&self, name: &str, max_bytes: u64) -> Result<Option<Vec<u8>>, StorageError> {
        let Some(file) = self.open_file(name, max_bytes)? else {
            return Ok(None);
        };
        read_capped(file, max_bytes).map(Some)
    }

    /// A folder handle that is already checked (dirops.rs).
    pub(crate) fn from_checked(fd: OwnedFd, owner: Owner) -> Self {
        Self { fd, owner }
    }

    pub(crate) fn into_fd(self) -> OwnedFd {
        self.fd
    }
}

/// Reads at most `max_bytes` from `file`; more is `TooLarge` (the file may have grown
/// since `open_file` looked at its size).
fn read_capped(file: File, max_bytes: u64) -> Result<Vec<u8>, StorageError> {
    {
        let mut out = Vec::new();
        file.take(max_bytes.saturating_add(1))
            .read_to_end(&mut out)
            .map_err(from_io)?;
        if out.len() as u64 > max_bytes {
            return Err(StorageError::TooLarge);
        }
        Ok(out)
    }
}

impl PrivateDir {
    /// Writes `bytes` to `name` atomically (module rules), after the compare of `expect`.
    /// The current file is read with the cap `max(bytes.len(), current cap)`; an existing
    /// file that is a symlink or not ours is refused, not replaced; one of ours with a
    /// wrong mode is handled as the module docs say.
    pub fn write(
        &self,
        name: &str,
        bytes: &[u8],
        expect: Expect<'_>,
    ) -> Result<Written, StorageError> {
        self.write_inner(name, bytes, expect, None)
    }

    fn write_inner(
        &self,
        name: &str,
        bytes: &[u8],
        expect: Expect<'_>,
        fault: Fault,
    ) -> Result<Written, StorageError> {
        plain_name(name)?;
        let cap = match expect {
            Expect::Current(c) => c.len().max(bytes.len()),
            _ => bytes.len(),
        } as u64;
        // None = missing; Some(None) = present, ours, but its bytes are unknown (larger
        // than anything compared with, or writable by others): still ours to replace;
        // Some(Some(b)) = its bytes.
        let mut handle = None;
        let current: Option<Option<Vec<u8>>> = match self.open_ours(name)? {
            None => None,
            Some((_, st)) if st.st_mode & 0o022 != 0 => Some(None),
            Some((_, st)) if u64::try_from(st.st_size).unwrap_or(u64::MAX) > cap => Some(None),
            Some((file, st)) => {
                let fix = st.st_mode & 0o7777 != FILE_MODE;
                let dup = if fix {
                    Some(file.try_clone().map_err(from_io)?)
                } else {
                    None
                };
                match read_capped(file, cap) {
                    Ok(b) => {
                        handle = dup;
                        Some(Some(b))
                    }
                    Err(StorageError::TooLarge) => Some(None),
                    Err(e) => return Err(e),
                }
            }
        };
        let same = |want: &[u8]| matches!(&current, Some(Some(b)) if b.as_slice() == want);
        if same(bytes) {
            // Unchanged bytes, but a mode of ours that is not 0600 (0644 ...): fix it on
            // the handle that was owner-checked and read (decision 2, audit L1).
            if let Some(f) = handle {
                rustix::fs::fchmod(&f, Mode::from_raw_mode(FILE_MODE)).map_err(from_errno)?;
            }
            return Ok(Written::Unchanged);
        }
        match expect {
            Expect::Any => {}
            Expect::Absent if current.is_none() => {}
            Expect::Current(c) if same(c) => {}
            _ => return Err(StorageError::Conflict),
        }
        self.replace(name, bytes, fault)?;
        Ok(Written::Replaced)
    }

    fn temp_name(name: &str) -> String {
        #[cfg(test)]
        if let Some(fixed) = tests::FIXED_TEMP.with(std::cell::Cell::get) {
            return fixed.to_owned();
        }
        let n = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let t = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.subsec_nanos());
        format!(".{name}.{}.{t:08x}{n:x}.tmp", std::process::id())
    }

    /// temp (0600, `O_EXCL|O_NOFOLLOW`) + write + fsync + rename + folder fsync.
    fn replace(&self, name: &str, bytes: &[u8], fault: Fault) -> Result<(), StorageError> {
        let mut tries = 0;
        let (tmp, fd) = loop {
            let tmp = Self::temp_name(name);
            match rustix::fs::openat(
                &self.fd,
                tmp.as_str(),
                OFlags::WRONLY
                    | OFlags::CREATE
                    | OFlags::EXCL
                    | OFlags::NOFOLLOW
                    | OFlags::NOCTTY
                    | OFlags::CLOEXEC,
                Mode::from_raw_mode(FILE_MODE),
            ) {
                Ok(fd) => break (tmp, fd),
                Err(Errno::EXIST) if tries < 8 => tries += 1,
                Err(e) => return Err(from_errno(e)),
            }
        };
        let result = (|| -> Result<(), StorageError> {
            // The mode on the handle itself (the umask may have cut it).
            rustix::fs::fchmod(&fd, Mode::from_raw_mode(FILE_MODE)).map_err(from_errno)?;
            let mut file = File::from(fd);
            match fault {
                None => file.write_all(bytes).map_err(from_io)?,
                Some(n) => {
                    file.write_all(&bytes[..n.min(bytes.len())])
                        .map_err(from_io)?;
                    return Err(StorageError::Io);
                }
            }
            file.sync_all().map_err(from_io)?;
            drop(file);
            rustix::fs::renameat(&self.fd, tmp.as_str(), &self.fd, name).map_err(from_errno)?;
            Ok(())
        })();
        if result.is_err() {
            let _ = rustix::fs::unlinkat(&self.fd, tmp.as_str(), AtFlags::empty());
            return result;
        }
        rustix::fs::fsync(&self.fd).map_err(from_errno)
    }

    /// Removes `name` (a file of ours; a missing file is fine).
    pub fn remove(&self, name: &str) -> Result<(), StorageError> {
        plain_name(name)?;
        match rustix::fs::statat(&self.fd, name, AtFlags::SYMLINK_NOFOLLOW) {
            Err(Errno::NOENT) => return Ok(()),
            Err(e) => return Err(from_errno(e)),
            Ok(st) if st.st_uid != self.owner.0 => return Err(StorageError::NotOwned),
            Ok(_) => {}
        }
        match rustix::fs::unlinkat(&self.fd, name, AtFlags::empty()) {
            Ok(()) | Err(Errno::NOENT) => Ok(()),
            Err(e) => Err(from_errno(e)),
        }
    }

    /// The names in this folder (any type, `.` and `..` left out; a name that is not
    /// UTF-8 is left out too). Nothing is opened or followed (037c: the 1.x Antigravity
    /// cache's temporary files are found by name).
    pub fn names(&self) -> Result<Vec<String>, StorageError> {
        let dir = rustix::fs::Dir::read_from(&self.fd).map_err(from_errno)?;
        let mut out = Vec::new();
        for entry in dir {
            let entry = entry.map_err(from_errno)?;
            let Ok(name) = entry.file_name().to_str() else {
                continue;
            };
            if name != "." && name != ".." {
                out.push(name.to_owned());
            }
        }
        Ok(out)
    }

    /// The handle as `AsFd` (for `flock` and friends).
    pub fn as_fd(&self) -> std::os::fd::BorrowedFd<'_> {
        self.fd.as_fd()
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};

    std::thread_local! {
        /// A fixed temp name for one test thread (`a_planted_temp_name_is_never_followed`).
        pub(crate) static FIXED_TEMP: std::cell::Cell<Option<&'static str>> = const { std::cell::Cell::new(None) };
    }

    /// A new scratch folder under TMPDIR (never the real HOME or XDG folders).
    pub(crate) fn scratch(tag: &str) -> PathBuf {
        let n = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let d = std::env::temp_dir().join(format!("hw-core-{tag}-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o700)).unwrap();
        d
    }

    /// The same folder, checked against another uid (a "foreign owner" without chown).
    pub(crate) fn with_owner(d: PrivateDir, owner: Owner) -> PrivateDir {
        PrivateDir { fd: d.fd, owner }
    }

    fn me() -> Owner {
        Owner::current()
    }

    fn mode(p: &Path) -> u32 {
        std::fs::symlink_metadata(p).unwrap().mode() & 0o7777
    }

    fn app(base: &Path) -> PrivateDir {
        PrivateDir::open(base, &[APP_DIR, "sub"], Access::Write, me())
            .unwrap()
            .unwrap()
    }

    #[test]
    fn write_makes_0700_folders_and_0600_files() {
        let base = scratch("modes").join("data");
        let d = app(&base);
        assert_eq!(d.write("f.json", b"{}", Expect::Any), Ok(Written::Replaced));
        assert_eq!(mode(&base.join(APP_DIR)), 0o700);
        assert_eq!(mode(&base.join(APP_DIR).join("sub")), 0o700);
        assert_eq!(mode(&base.join(APP_DIR).join("sub").join("f.json")), 0o600);
        assert_eq!(d.read("f.json", 10).unwrap().unwrap(), b"{}");
        // Nothing but the file itself is left in the folder (no temp file).
        let names: Vec<_> = std::fs::read_dir(base.join(APP_DIR).join("sub"))
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, ["f.json"]);
    }

    /// `names` lists every entry by name only (a link is listed, never followed), and
    /// the listing reads the handle's folder, not the path.
    #[test]
    fn names_lists_entries_without_following_anything() {
        let base = scratch("names");
        let d = app(&base);
        d.write("a.json", b"{}", Expect::Any).unwrap();
        let folder = base.join(APP_DIR).join("sub");
        std::fs::create_dir(folder.join("dir")).unwrap();
        symlink("/nonexistent", folder.join("link")).unwrap();
        let mut got = d.names().unwrap();
        got.sort();
        assert_eq!(got, ["a.json", "dir", "link"]);
        // The path is swapped for another folder: the handle still lists its own.
        std::fs::rename(&folder, base.join(APP_DIR).join("moved")).unwrap();
        std::fs::create_dir(&folder).unwrap();
        let mut again = d.names().unwrap();
        again.sort();
        assert_eq!(again, ["a.json", "dir", "link"]);
    }

    #[test]
    fn read_of_missing_things_is_none_and_creates_nothing() {
        let base = scratch("missing");
        assert!(
            PrivateDir::open(&base, &[APP_DIR], Access::Read, me())
                .unwrap()
                .is_none()
        );
        assert!(!base.join(APP_DIR).exists(), "a read created a folder");
        let d = app(&base);
        assert_eq!(d.read("absent.json", 10), Ok(None));
    }

    #[test]
    fn symlink_at_the_file_is_refused() {
        let base = scratch("link-file");
        let d = app(&base);
        let target = base.join("target.txt");
        std::fs::write(&target, b"theirs").unwrap();
        symlink(&target, base.join(APP_DIR).join("sub").join("f.json")).unwrap();
        assert_eq!(d.read("f.json", 100), Err(StorageError::Symlink));
        assert_eq!(
            d.write("f.json", b"ours", Expect::Any),
            Err(StorageError::Symlink)
        );
        assert_eq!(std::fs::read(&target).unwrap(), b"theirs", "link followed");
    }

    #[test]
    fn symlink_at_a_folder_is_refused() {
        let base = scratch("link-dir");
        let elsewhere = base.join("elsewhere");
        std::fs::create_dir(&elsewhere).unwrap();
        std::fs::create_dir(base.join(APP_DIR)).unwrap();
        symlink(&elsewhere, base.join(APP_DIR).join("sub")).unwrap();
        for access in [Access::Read, Access::Write] {
            assert_eq!(
                PrivateDir::open(&base, &[APP_DIR, "sub"], access, me()).map(|_| ()),
                Err(StorageError::Symlink),
                "{access:?}"
            );
        }
        assert_eq!(std::fs::read_dir(&elsewhere).unwrap().count(), 0);
        // The app folder itself as a link, too.
        let base2 = scratch("link-app");
        symlink(&elsewhere, base2.join(APP_DIR)).unwrap();
        assert_eq!(
            PrivateDir::open(&base2, &[APP_DIR], Access::Write, me()).map(|_| ()),
            Err(StorageError::Symlink)
        );
        // The XDG base may be a link (the user's choice, 1.x open_base): followed.
        let base3 = scratch("link-base");
        symlink(&elsewhere, base3.join("data")).unwrap();
        assert!(
            PrivateDir::open(&base3.join("data"), &[APP_DIR], Access::Write, me())
                .unwrap()
                .is_some()
        );
    }

    #[test]
    fn foreign_owner_is_refused() {
        let base = scratch("owner");
        let d = app(&base);
        d.write("f.json", b"x", Expect::Any).unwrap();
        let other = Owner(me().0.wrapping_add(1));
        // The base is checked first (and on its own).
        assert_eq!(
            PrivateDir::open(&base, &[APP_DIR], Access::Read, other).map(|_| ()),
            Err(StorageError::NotOwned)
        );
        for access in [Access::Read, Access::Write] {
            assert_eq!(
                PrivateDir::open(&base, &[], access, other).map(|_| ()),
                Err(StorageError::NotOwned)
            );
        }
        // A folder and a file that are not ours (seen as another uid would see them).
        let base_fd = PrivateDir::open(&base, &[], Access::Read, me())
            .unwrap()
            .unwrap();
        let foreign_view = PrivateDir {
            fd: base_fd.fd,
            owner: other,
        };
        assert_eq!(
            foreign_view.child(APP_DIR, Access::Read).map(|_| ()),
            Err(StorageError::NotOwned)
        );
        let sub = PrivateDir {
            fd: d.fd,
            owner: other,
        };
        assert_eq!(sub.read("f.json", 10), Err(StorageError::NotOwned));
        assert_eq!(
            sub.write("f.json", b"y", Expect::Any),
            Err(StorageError::NotOwned)
        );
        assert_eq!(sub.remove("f.json"), Err(StorageError::NotOwned));
    }

    /// Wrong modes (module docs, decision 2): a folder of ours is reset to 0700 on a write
    /// (1.x open_child_dir create=True) and left alone on a read; a 0644 file is replaced
    /// by a 0600 one on the next write; a file writable by group or others is refused on a
    /// read and replaced by a fresh 0600 file on an `Any` write (never written through).
    #[test]
    fn wrong_modes_are_fixed_or_refused() {
        let base = scratch("mode-fix");
        let d = app(&base);
        drop(d);
        let sub = base.join(APP_DIR).join("sub");
        std::fs::set_permissions(&sub, std::fs::Permissions::from_mode(0o755)).unwrap();
        PrivateDir::open(&base, &[APP_DIR, "sub"], Access::Read, me())
            .unwrap()
            .unwrap();
        assert_eq!(mode(&sub), 0o755, "a read changed the mode");
        let d = app(&base);
        assert_eq!(mode(&sub), 0o700, "a write did not reset the folder");

        std::fs::write(sub.join("f.json"), b"old").unwrap();
        std::fs::set_permissions(sub.join("f.json"), std::fs::Permissions::from_mode(0o644))
            .unwrap();
        assert_eq!(d.read("f.json", 10).unwrap().unwrap(), b"old");
        d.write("f.json", b"new", Expect::Any).unwrap();
        assert_eq!(mode(&sub.join("f.json")), 0o600);

        let f = sub.join("f.json");
        for bad in [0o620, 0o602, 0o666, 0o664] {
            std::fs::write(&f, b"z").unwrap();
            std::fs::set_permissions(&f, std::fs::Permissions::from_mode(bad)).unwrap();
            assert_eq!(
                d.read("f.json", 10),
                Err(StorageError::UnsafeMode),
                "{bad:o}"
            );
            // Contents unknown: Absent / Current are a conflict, even for the same bytes.
            assert_eq!(
                d.write("f.json", b"z", Expect::Absent),
                Err(StorageError::Conflict),
                "{bad:o}"
            );
            assert_eq!(
                d.write("f.json", b"y", Expect::Current(b"z")),
                Err(StorageError::Conflict),
                "{bad:o}"
            );
            assert_eq!(mode(&f), bad, "a refused write changed the file");
            // Any: a fresh 0600 file by rename (a new inode, not written through), even
            // when it held the same bytes.
            let hard = sub.join("hardlink");
            let _ = std::fs::remove_file(&hard);
            std::fs::hard_link(&f, &hard).unwrap();
            assert_eq!(d.write("f.json", b"z", Expect::Any), Ok(Written::Replaced));
            assert_eq!(mode(&f), 0o600, "{bad:o}");
            assert_eq!(d.read("f.json", 10).unwrap().unwrap(), b"z");
            assert_ne!(
                std::fs::metadata(&f).unwrap().ino(),
                std::fs::metadata(&hard).unwrap().ino(),
                "written through the old inode"
            );
            assert_eq!(mode(&hard), bad);
        }
    }

    /// Audit L1: the compare-before-write "unchanged" path fixes a mode of ours that is
    /// not 0600 (0644 ...) on the opened handle, without rewriting the file.
    #[test]
    fn unchanged_bytes_still_fix_the_mode() {
        let base = scratch("mode-unchanged");
        let d = app(&base);
        let f = base.join(APP_DIR).join("sub").join("f.json");
        d.write("f.json", b"same", Expect::Any).unwrap();
        let ino = std::fs::metadata(&f).unwrap().ino();
        for loose in [0o644, 0o640, 0o604, 0o400, 0o700] {
            std::fs::set_permissions(&f, std::fs::Permissions::from_mode(loose)).unwrap();
            assert_eq!(
                d.write("f.json", b"same", Expect::Any),
                Ok(Written::Unchanged),
                "{loose:o}"
            );
            assert_eq!(mode(&f), 0o600, "{loose:o}");
            assert_eq!(std::fs::metadata(&f).unwrap().ino(), ino, "rewritten");
        }
        // Current(same) is unchanged too, and fixes the mode.
        std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(
            d.write("f.json", b"same", Expect::Current(b"same")),
            Ok(Written::Unchanged)
        );
        assert_eq!(mode(&f), 0o600);
        // A foreign file is still refused on this path, its mode untouched.
        std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o644)).unwrap();
        let foreign = with_owner(d, Owner(me().0.wrapping_add(1)));
        assert_eq!(
            foreign.write("f.json", b"same", Expect::Any),
            Err(StorageError::NotOwned)
        );
        assert_eq!(mode(&f), 0o644);
    }

    #[test]
    fn a_partial_write_leaves_the_old_file_whole() {
        let base = scratch("partial");
        let d = app(&base);
        d.write("f.json", b"old-content", Expect::Any).unwrap();
        let r = d.write_inner("f.json", b"new-content-longer", Expect::Any, Some(5));
        assert_eq!(r, Err(StorageError::Io));
        assert_eq!(d.read("f.json", 100).unwrap().unwrap(), b"old-content");
        let names: Vec<_> = std::fs::read_dir(base.join(APP_DIR).join("sub"))
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, ["f.json"], "temp file left behind");
    }

    #[test]
    fn oversize_read_is_refused() {
        let base = scratch("big");
        let d = app(&base);
        d.write("f.json", &[b'a'; 11], Expect::Any).unwrap();
        assert_eq!(d.read("f.json", 11).unwrap().unwrap().len(), 11);
        assert_eq!(d.read("f.json", 10), Err(StorageError::TooLarge));
        // The size check at open, on its own.
        assert_eq!(
            d.open_file("f.json", 10).map(|_| ()),
            Err(StorageError::TooLarge)
        );
        // The cap while reading, on its own: the file grows after it was opened.
        let f = d.open_file("f.json", 11).unwrap().unwrap();
        std::fs::OpenOptions::new()
            .append(true)
            .open(base.join(APP_DIR).join("sub").join("f.json"))
            .unwrap()
            .write_all(b"grown")
            .unwrap();
        assert_eq!(read_capped(f, 11), Err(StorageError::TooLarge));
    }

    /// A link planted at the temp name is never followed or truncated (O_EXCL|O_NOFOLLOW).
    #[test]
    fn a_planted_temp_name_is_never_followed() {
        let base = scratch("tmplink");
        let d = app(&base);
        let outside = base.join("outside");
        std::fs::write(&outside, b"keep").unwrap();
        let dir = base.join(APP_DIR).join("sub");
        symlink(&outside, dir.join(".f.json.planted.tmp")).unwrap();
        FIXED_TEMP.with(|c| c.set(Some(".f.json.planted.tmp")));
        let r = d.write("f.json", b"new", Expect::Any);
        FIXED_TEMP.with(|c| c.set(None));
        assert!(r.is_err());
        assert_eq!(std::fs::read(&outside).unwrap(), b"keep");
        assert!(std::fs::symlink_metadata(dir.join("f.json")).is_err());
    }

    #[test]
    fn non_regular_files_are_refused() {
        let base = scratch("fifo");
        let d = app(&base);
        rustix::fs::mknodat(&d.fd, "fifo", FileType::Fifo, Mode::from_raw_mode(0o600), 0).unwrap();
        assert_eq!(d.read("fifo", 10), Err(StorageError::WrongType));
        std::fs::create_dir(base.join(APP_DIR).join("sub").join("dir")).unwrap();
        assert_eq!(d.read("dir", 10), Err(StorageError::WrongType));
    }

    #[test]
    fn compare_before_write() {
        let base = scratch("cmp");
        let d = app(&base);
        let p = base.join(APP_DIR).join("sub").join("f.json");
        assert_eq!(
            d.write("f.json", b"a", Expect::Absent),
            Ok(Written::Replaced)
        );
        let ino = std::fs::metadata(&p).unwrap().ino();
        assert_eq!(d.write("f.json", b"a", Expect::Any), Ok(Written::Unchanged));
        assert_eq!(std::fs::metadata(&p).unwrap().ino(), ino, "rewritten");
        assert_eq!(
            d.write("f.json", b"b", Expect::Absent),
            Err(StorageError::Conflict)
        );
        assert_eq!(
            d.write("f.json", b"b", Expect::Current(b"other")),
            Err(StorageError::Conflict)
        );
        assert_eq!(d.read("f.json", 10).unwrap().unwrap(), b"a");
        assert_eq!(
            d.write("f.json", b"b", Expect::Current(b"a")),
            Ok(Written::Replaced)
        );
        assert_ne!(std::fs::metadata(&p).unwrap().ino(), ino);
        // A current file larger than anything compared is still replaced (Any).
        std::fs::write(&p, vec![b'x'; 4096]).unwrap();
        assert_eq!(d.write("f.json", b"c", Expect::Any), Ok(Written::Replaced));
        assert_eq!(d.read("f.json", 10).unwrap().unwrap(), b"c");
        d.remove("f.json").unwrap();
        d.remove("f.json").unwrap();
        assert_eq!(d.read("f.json", 10), Ok(None));
    }

    #[test]
    fn names_must_be_plain() {
        let base = scratch("names");
        let d = app(&base);
        for bad in ["", ".", "..", "a/b", "../x", "a\0b"] {
            assert_eq!(d.read(bad, 1), Err(StorageError::BadName), "{bad:?}");
            assert_eq!(d.write(bad, b"x", Expect::Any), Err(StorageError::BadName));
            assert_eq!(
                PrivateDir::open(&base, &[bad], Access::Write, me()).map(|_| ()),
                Err(StorageError::BadName)
            );
        }
        assert_eq!(
            PrivateDir::open(Path::new("rel"), &[], Access::Read, me()).map(|_| ()),
            Err(StorageError::NoBase)
        );
    }

    fn dirs(vars: &[(&str, &str)], passwd: &Path) -> XdgDirs {
        XdgDirs::from_vars(
            vars.iter()
                .map(|(k, v)| (OsString::from(k), OsString::from(v))),
            me(),
        )
        .with_passwd(passwd.to_path_buf())
    }

    /// The same paths as 1.3.x: absolute XDG values win, unset or relative fall back.
    #[test]
    fn xdg_paths_and_fallbacks() {
        let s = scratch("xdg");
        let pw = s.join("passwd");
        std::fs::write(
            &pw,
            format!(
                "root:x:0:0::/root:/bin/sh\nme:x:{}:100::/pw/home:/bin/zsh\n",
                me().0
            ),
        )
        .unwrap();
        let d = dirs(
            &[
                ("HOME", "/h"),
                ("XDG_DATA_HOME", "/d"),
                ("XDG_CONFIG_HOME", "/c"),
                ("XDG_CACHE_HOME", "/k"),
                ("XDG_STATE_HOME", "/s"),
            ],
            &pw,
        );
        assert_eq!(d.data_home().unwrap(), Path::new("/d"));
        assert_eq!(d.config_home().unwrap(), Path::new("/c"));
        assert_eq!(d.cache_home().unwrap(), Path::new("/k"));
        assert_eq!(d.state_home().unwrap(), Path::new("/s"));
        for v in [None, Some(""), Some("relative/dir")] {
            let mut vars = vec![("HOME", "/h")];
            if let Some(v) = v {
                vars.extend([
                    ("XDG_DATA_HOME", v),
                    ("XDG_CONFIG_HOME", v),
                    ("XDG_CACHE_HOME", v),
                    ("XDG_STATE_HOME", v),
                ]);
            }
            let d = dirs(&vars, &pw);
            assert_eq!(
                d.data_home().unwrap(),
                Path::new("/h/.local/share"),
                "{v:?}"
            );
            assert_eq!(d.config_home().unwrap(), Path::new("/h/.config"));
            assert_eq!(d.cache_home().unwrap(), Path::new("/h/.cache"));
            assert_eq!(d.state_home().unwrap(), Path::new("/h/.local/state"));
        }
        // HOME unset or relative: the passwd entry of our uid.
        for vars in [&[][..], &[("HOME", "rel")][..]] {
            assert_eq!(dirs(vars, &pw).home().unwrap(), Path::new("/pw/home"));
        }
        assert_eq!(
            dirs(&[], &s.join("no-passwd")).data_home(),
            Err(StorageError::NoBase)
        );
    }

    #[test]
    fn runtime_dir_must_be_ours_and_0700() {
        let s = scratch("runtime");
        let pw = s.join("passwd");
        let rt = s.join("rt");
        std::fs::create_dir(&rt).unwrap();
        std::fs::set_permissions(&rt, std::fs::Permissions::from_mode(0o700)).unwrap();
        let rts = rt.to_str().unwrap();
        assert_eq!(
            dirs(&[("XDG_RUNTIME_DIR", rts)], &pw)
                .runtime_dir()
                .unwrap(),
            rt
        );
        let refused = |vars: &[(&str, &str)]| dirs(vars, &pw).runtime_dir();
        assert_eq!(refused(&[]), Err(StorageError::RuntimeDirRefused));
        assert_eq!(
            refused(&[("XDG_RUNTIME_DIR", "")]),
            Err(StorageError::RuntimeDirRefused)
        );
        assert_eq!(
            refused(&[("XDG_RUNTIME_DIR", "rel/rt")]),
            Err(StorageError::RuntimeDirRefused)
        );
        let missing = s.join("missing");
        assert_eq!(
            refused(&[("XDG_RUNTIME_DIR", missing.to_str().unwrap())]),
            Err(StorageError::RuntimeDirRefused)
        );
        for bad in [0o755, 0o750, 0o701, 0o1700] {
            std::fs::set_permissions(&rt, std::fs::Permissions::from_mode(bad)).unwrap();
            assert_eq!(
                refused(&[("XDG_RUNTIME_DIR", rts)]),
                Err(StorageError::RuntimeDirRefused),
                "{bad:o}"
            );
        }
        std::fs::set_permissions(&rt, std::fs::Permissions::from_mode(0o700)).unwrap();
        let link = s.join("rt-link");
        symlink(&rt, &link).unwrap();
        assert_eq!(
            refused(&[("XDG_RUNTIME_DIR", link.to_str().unwrap())]),
            Err(StorageError::RuntimeDirRefused)
        );
        let foreign = XdgDirs::from_vars(
            [(OsString::from("XDG_RUNTIME_DIR"), OsString::from(rts))],
            Owner(me().0.wrapping_add(1)),
        );
        assert_eq!(foreign.runtime_dir(), Err(StorageError::RuntimeDirRefused));
        let file = s.join("rt-file");
        std::fs::write(&file, b"").unwrap();
        assert_eq!(
            refused(&[("XDG_RUNTIME_DIR", file.to_str().unwrap())]),
            Err(StorageError::RuntimeDirRefused)
        );
    }
}
