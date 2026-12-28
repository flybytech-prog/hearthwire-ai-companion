//! Another tool's own CLI, run isolated (037c, plan Q5: Antigravity's `agy`).
//!
//! - `Scratch`: a new private folder `$XDG_RUNTIME_DIR/hearthwire/<tag>-<pid>-<n>/` (0700,
//!   made with `mkdirat`, each part opened `O_NOFOLLOW` and owner-checked, as every
//!   folder of ours), with `home/` (the child's HOME), `tmp/` (its TMPDIR) and `bin/` (the
//!   stubs that go first on its PATH). `link` puts one symbolic link below `home/` (the
//!   tool's own folder, read through by the tool itself: nothing is copied); `stub` writes
//!   a do-nothing program (`#!/bin/sh` + `exit 0`, 0700); `empty_file` makes an empty
//!   0600 file (037 decision 21: a stand-in, never a link). Dropping it removes the whole
//!   folder; a link is removed as a link, its target is never entered (std's
//!   `remove_dir_all` never follows links). Without a private runtime folder there is no
//!   scratch folder and nothing runs. A folder a killed helper left (its drop never ran)
//!   is removed by the next `create` of the same tag, once its pid is gone (review L4).
//! - `run`: an argv list (no shell), an exact environment (`env::apply_child_env`:
//!   nothing inherited, `HEARTHWIRE_*` dropped), stdin from /dev/null, spawned through
//!   `hw_sys::spawn::spawn_supervised` (a new session and so a new process group: no
//!   controlling terminal, PDEATHSIG, a cleared signal mask, no inherited fd but 0-2:
//!   037 audit L1). stdout is read
//!   (non-blocking, every 10 ms) up to `max_bytes`, into one buffer that never grows;
//!   stderr (037d) the same way into its own buffer of `STDERR_MAX_BYTES`, which is only
//!   looked at for the stop text and never handed out. At the deadline, and also at a
//!   normal exit, the whole process group (pgid == pid after setsid) gets SIGKILL before
//!   the child is reaped. After the exit only what is in the pipes is read, for
//!   `DRAIN_GRACE` (200 ms): a process that left the session and holds a pipe cannot
//!   turn an answer into a timeout (037c review M1). Both buffers are `Secret`s: they may
//!   hold account data and are never printed.
//! - The stop text (037d, vm-agy finding 1): a program that writes `stop_on` (ASCII, any
//!   case) on either stream is not waited for: its group is killed at once, as at the
//!   deadline, and the run is `Ran::Stopped` (a not-signed-in `agy` asks for a sign-in on
//!   stderr and then waits 60 s for a pasted code).
//! - Cleanup (review M1): with `adopt_orphans` on (the helper, for a usage run), every
//!   process of the run whose parent died becomes the helper's child. After each run,
//!   on the deadline and on a normal exit, those known to be the run's (in its group,
//!   in a group one of them leads, or started with the run's own `HOME=` entry) are
//!   killed and reaped; other children are left. A group gets its signal only while
//!   its leader is an unreaped child of ours (its number cannot be reused before the
//!   reap; review L9). `reap_adopted`, at the end of the usage
//!   run, kills and reaps whatever child is left (one that changed its environment).
//! - `Slots`: at most N runs at once (review L6).

use std::ffi::OsString;
use std::io::{Read, Write};
use std::os::fd::{AsFd, OwnedFd};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

use rustix::fs::{Mode, OFlags};
use rustix::io::Errno;
use rustix::process::{Pid, Signal, WaitId, WaitIdOptions};

use crate::secret::Secret;
use crate::storage::{APP_DIR, Access, Dirs, Owner, PrivateDir, StorageError, plain_name};

/// A stub program: does nothing, succeeds.
pub const STUB: &[u8] = b"#!/bin/sh\nexit 0\n";
const STUB_MODE: u32 = 0o700;
/// The mode of an `empty_file` stand-in.
pub const STAND_IN_MODE: u32 = 0o600;

static SEQ: AtomicU64 = AtomicU64::new(0);

/// A private scratch folder for one isolated run (module docs). Removed on drop.
#[derive(Debug)]
pub struct Scratch {
    root: PathBuf,
    home: PrivateDir,
    bin: PrivateDir,
    owner: Owner,
}

fn io_error(e: &std::io::Error) -> StorageError {
    match e.raw_os_error().map(Errno::from_raw_os_error) {
        Some(Errno::LOOP) => StorageError::Symlink,
        Some(Errno::EXIST) => StorageError::Conflict,
        _ => StorageError::Io,
    }
}

fn errno(e: Errno) -> StorageError {
    io_error(&std::io::Error::from(e))
}

impl Scratch {
    /// A new folder `<runtime>/hearthwire/<tag>-<pid>-<n>` with `home/`, `tmp/`, `bin/`.
    pub fn create(dirs: &dyn Dirs, owner: Owner, tag: &str) -> Result<Self, StorageError> {
        plain_name(tag)?;
        let base = dirs.runtime_dir()?;
        let app = PrivateDir::open(&base, &[APP_DIR], Access::Write, owner)?
            .ok_or(StorageError::NoBase)?;
        sweep_stale(&app, &base.join(APP_DIR), tag, owner);
        for _ in 0..16 {
            let name = format!(
                "{tag}-{}-{}",
                std::process::id(),
                SEQ.fetch_add(1, Ordering::Relaxed)
            );
            // A name that is taken (a run of an earlier process with this pid) is never
            // reused: only a folder made here is ours to fill and remove.
            match rustix::fs::mkdirat(app.fd(), name.as_str(), Mode::from_raw_mode(0o700)) {
                Ok(()) => {}
                Err(Errno::EXIST) => continue,
                Err(e) => return Err(errno(e)),
            }
            let root = base.join(APP_DIR).join(&name);
            let parts = (|| {
                let dir = app.child(&name, Access::Write)?.ok_or(StorageError::Io)?;
                let home = dir.child("home", Access::Write)?.ok_or(StorageError::Io)?;
                let bin = dir.child("bin", Access::Write)?.ok_or(StorageError::Io)?;
                dir.child("tmp", Access::Write)?.ok_or(StorageError::Io)?;
                Ok((home, bin))
            })();
            return match parts {
                Ok((home, bin)) => Ok(Self {
                    root,
                    home,
                    bin,
                    owner,
                }),
                Err(e) => {
                    // The folder made above is removed again.
                    let _ = std::fs::remove_dir_all(&root);
                    Err(e)
                }
            };
        }
        Err(StorageError::Conflict)
    }

    /// The child's HOME.
    pub fn home(&self) -> PathBuf {
        self.root.join("home")
    }

    /// The child's TMPDIR.
    pub fn tmp(&self) -> PathBuf {
        self.root.join("tmp")
    }

    /// The folder of the stubs (first on the child's PATH).
    pub fn bin(&self) -> PathBuf {
        self.root.join("bin")
    }

    /// A symbolic link `home/<folders...>/<name>` to the absolute `target`; the folders
    /// are made 0700. Nothing is read from or written to `target`.
    pub fn link(&self, folders: &[&str], name: &str, target: &Path) -> Result<(), StorageError> {
        plain_name(name)?;
        if !target.is_absolute() {
            return Err(StorageError::BadName);
        }
        let dir = self.folder(folders)?;
        let at = dir.as_ref().unwrap_or(&self.home);
        rustix::fs::symlinkat(target, at.fd(), name).map_err(errno)
    }

    /// `home/<folders...>`, the folders made 0700 (`None`: `home/` itself).
    fn folder(&self, folders: &[&str]) -> Result<Option<PrivateDir>, StorageError> {
        let mut dir: Option<PrivateDir> = None;
        for f in folders {
            let parent = dir.as_ref().unwrap_or(&self.home);
            let next = parent.child(f, Access::Write)?.ok_or(StorageError::Io)?;
            dir = Some(next);
        }
        Ok(dir)
    }

    /// 037 decision 21: an empty private file `home/<folders...>/<name>` (0600), made new
    /// (`O_EXCL`: never over another file, never through a link), of the session user.
    /// A stand-in for another tool's empty marker: the child may write it, and only this
    /// copy changes.
    pub fn empty_file(&self, folders: &[&str], name: &str) -> Result<(), StorageError> {
        plain_name(name)?;
        let dir = self.folder(folders)?;
        let at = dir.as_ref().unwrap_or(&self.home);
        let fd = rustix::fs::openat(
            at.fd(),
            name,
            OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::from_raw_mode(STAND_IN_MODE),
        )
        .map_err(errno)?;
        // The umask may have taken bits away; no other bit is ever added.
        rustix::fs::fchmod(&fd, Mode::from_raw_mode(STAND_IN_MODE)).map_err(errno)?;
        let st = rustix::fs::fstat(&fd).map_err(errno)?;
        if rustix::fs::FileType::from_raw_mode(st.st_mode) != rustix::fs::FileType::RegularFile {
            return Err(StorageError::WrongType);
        }
        if st.st_uid != self.owner.0 {
            return Err(StorageError::NotOwned);
        }
        Ok(())
    }

    /// `bin/<name>`: the do-nothing `STUB`, 0700, made new (never over another file).
    pub fn stub(&self, name: &str) -> Result<(), StorageError> {
        plain_name(name)?;
        let fd = rustix::fs::openat(
            self.bin.fd(),
            name,
            OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::from_raw_mode(STUB_MODE),
        )
        .map_err(errno)?;
        // The umask may have taken bits away.
        rustix::fs::fchmod(&fd, Mode::from_raw_mode(STUB_MODE)).map_err(errno)?;
        let mut f = std::fs::File::from(fd);
        f.write_all(STUB).map_err(|e| io_error(&e))?;
        f.sync_all().map_err(|e| io_error(&e))?;
        let st = rustix::fs::fstat(f.as_fd()).map_err(errno)?;
        if st.st_uid != self.owner.0 {
            return Err(StorageError::NotOwned);
        }
        Ok(())
    }
}

/// `<pid>` of a `<tag>-<pid>-<n>` name (digits only), else `None`.
fn stale_pid(name: &str, tag: &str) -> Option<u32> {
    let rest = name.strip_prefix(tag)?.strip_prefix('-')?;
    let (pid, n) = rest.split_once('-')?;
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    (digits(pid) && digits(n)).then(|| pid.parse().ok())?
}

/// 037c review L4: the scratch folders a helper left when it was killed (SIGTERM from
/// the app: its drop never ran) are removed. Only in our own `<runtime>/hearthwire/`
/// (`app`, at `root`), only `<tag>-<pid>-<n>` names whose pid is gone (`ESRCH`; a live
/// pid, of whatever process, this one included, keeps its folder), only a folder (not
/// a link, looked at without following) of the session user. `remove_dir_all` removes a
/// link inside as a link and never enters its target.
fn sweep_stale(app: &PrivateDir, root: &Path, tag: &str, owner: Owner) {
    for name in app.names().unwrap_or_default() {
        let Some(pid) = stale_pid(&name, tag) else {
            continue;
        };
        let Some(p) = i32::try_from(pid).ok().and_then(Pid::from_raw) else {
            continue;
        };
        // This process is alive too, so its own runs' folders are kept.
        if rustix::process::test_kill_process(p) != Err(Errno::SRCH) {
            continue;
        }
        let ours = rustix::fs::statat(
            app.fd(),
            name.as_str(),
            rustix::fs::AtFlags::SYMLINK_NOFOLLOW,
        )
        .is_ok_and(|st| {
            rustix::fs::FileType::from_raw_mode(st.st_mode) == rustix::fs::FileType::Directory
                && st.st_uid == owner.0
        });
        if ours {
            let _ = std::fs::remove_dir_all(root.join(&name));
        }
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        // Links are removed as links (std never follows them here).
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// The absolute folders of a search path (`a:b:c`), each once, in order; a relative or
/// empty entry is left out (it would depend on the working folder).
pub fn search_dirs(search_path: &str) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    for e in search_path.split(':') {
        let p = PathBuf::from(e);
        if p.is_absolute() && !out.contains(&p) {
            out.push(p);
        }
    }
    out
}

/// The first `<dir>/<name>` of `search_path`'s absolute folders that is an executable
/// regular file (a link followed, as a shell finds a program).
pub fn find(name: &str, search_path: &str) -> Option<PathBuf> {
    plain_name(name).ok()?;
    search_dirs(search_path).into_iter().find_map(|d| {
        let p = d.join(name);
        is_executable_file(&p).then_some(p)
    })
}

/// A regular file this process may execute; a link is followed.
pub(crate) fn is_executable_file(p: &Path) -> bool {
    std::fs::metadata(p).is_ok_and(|m| m.is_file())
        && rustix::fs::access(p, rustix::fs::Access::EXEC_OK).is_ok()
}

/// The user's own session bus for a run that is allowed it (037d, decision 19): the
/// helper's `DBUS_SESSION_BUS_ADDRESS` (`address`), only when it is exactly
/// `unix:path=<P>` with `P` absolute, of plain characters (letters, digits, `-`, `_`,
/// `.`, `/`), without `.` or `..` parts, below `runtime` (the checked runtime folder), with
/// no link on the way, and `P` a socket of `owner` (looked at without following it).
/// Anything else (an abstract socket, `unix:dir=`, `tcp:`, several addresses, a
/// `guid`, an escape) is refused: `None`, and the run gets no bus. The address handed on
/// is rebuilt from `P`.
pub fn session_bus(address: &str, runtime: &Path, owner: Owner) -> Option<OsString> {
    use std::path::Component;
    let text = address.strip_prefix("unix:path=")?;
    let plain = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'/');
    if !text.bytes().all(plain) {
        return None;
    }
    let path = Path::new(text);
    let mut rebuilt = PathBuf::from("/");
    let mut parts = path.components();
    if parts.next() != Some(Component::RootDir) {
        return None;
    }
    for c in parts {
        let Component::Normal(n) = c else {
            return None;
        };
        rebuilt.push(n);
    }
    // No `//`, no trailing `/`: the text is exactly the rebuilt path.
    if rebuilt.as_os_str() != path.as_os_str()
        || !rebuilt.starts_with(runtime)
        || rebuilt == runtime
    {
        return None;
    }
    // No link between the runtime folder and the socket.
    let parent = rebuilt.parent()?;
    if std::fs::canonicalize(parent).ok()? != parent {
        return None;
    }
    let st = rustix::fs::lstat(&rebuilt).ok()?;
    let socket = rustix::fs::FileType::from_raw_mode(st.st_mode) == rustix::fs::FileType::Socket;
    (socket && st.st_uid == owner.0).then(|| OsString::from(format!("unix:path={text}")))
}

/// What one run gave.
#[derive(Debug)]
pub enum Ran {
    /// It ran to its end within the deadline.
    Exited {
        /// Exit status 0.
        success: bool,
        /// stdout, at most `max_bytes` (`over_cap` says whether there was more).
        out: Secret<Vec<u8>>,
        over_cap: bool,
    },
    /// The deadline passed: the whole group was killed.
    TimedOut,
    /// It could not be started.
    NotStarted,
    /// It wrote the stop text (`run`'s `stop_on`) on stdout or stderr: the whole group was
    /// killed at once, without waiting for its end or the deadline. Nothing it wrote is
    /// kept.
    Stopped,
}

/// How long the pipe is still read after the program exited (037c review M1). What it
/// wrote before its exit is in the pipe already; a process that left its session (a
/// detached helper or server) may hold the pipe open for good, so the end of the output
/// is not waited for.
pub const DRAIN_GRACE: Duration = Duration::from_millis(200);
/// How often the pipe and the exit are looked at.
const POLL: Duration = Duration::from_millis(10);
/// The most of stderr read (037d): it is only looked at for `run`'s stop text.
pub const STDERR_MAX_BYTES: usize = 64 * 1024;
/// The longest a cleanup (`contain`, `reap_adopted`) goes on.
const CLEANUP_LIMIT: Duration = Duration::from_secs(1);
/// The most of a process's environment read to know it (`carries`).
const MAX_ENVIRON: u64 = 1024 * 1024;

/// Makes this process adopt orphans (`hw_sys::spawn::adopt_orphans`, 037c review M1): a
/// process a run started whose parent died becomes this process's child, so `run`'s
/// cleanup can find, kill and reap it. The helper turns it on for a usage run.
pub fn adopt_orphans() -> std::io::Result<()> {
    hw_sys::spawn::adopt_orphans()
}

/// One process, as `/proc/<pid>/stat` shows it.
struct Proc {
    pid: Pid,
    zombie: bool,
    pgrp: i32,
}

fn raw(pid: Pid) -> i32 {
    pid.as_raw_nonzero().get()
}

/// The children of this process (`/proc`; one that ends meanwhile is left out).
fn children() -> Vec<Proc> {
    let me = raw(rustix::process::getpid());
    let Ok(rd) = std::fs::read_dir("/proc") else {
        return Vec::new();
    };
    rd.filter_map(|e| e.ok()?.file_name().to_str()?.parse::<i32>().ok())
        .filter_map(|n| {
            let text = std::fs::read_to_string(format!("/proc/{n}/stat")).ok()?;
            // After "pid (comm) ": state ppid pgrp ...; comm may hold ") ".
            let (_, rest) = text.rsplit_once(") ")?;
            let mut f = rest.split_whitespace();
            let state = f.next()?;
            let ppid: i32 = f.next()?.parse().ok()?;
            let pgrp: i32 = f.next()?.parse().ok()?;
            (ppid == me).then_some(Proc {
                pid: Pid::from_raw(n)?,
                zombie: matches!(state, "Z" | "X"),
                pgrp,
            })
        })
        .collect()
}

/// Whether the environment `pid` started with holds the entry `marker` exactly.
fn carries(pid: Pid, marker: &[u8]) -> bool {
    let Ok(f) = std::fs::File::open(format!("/proc/{}/environ", raw(pid))) else {
        return false;
    };
    let mut env = Vec::new();
    if f.take(MAX_ENVIRON).read_to_end(&mut env).is_err() {
        return false;
    }
    env.split(|b| *b == 0).any(|e| e == marker)
}

/// The run's mark: its `HOME=<value>` entry (a `Scratch` HOME is new for every run).
fn home_marker(env: &[(OsString, OsString)]) -> Option<Vec<u8>> {
    use std::os::unix::ffi::OsStrExt;
    let (k, v) = env.iter().find(|(k, v)| k == "HOME" && !v.is_empty())?;
    let mut m = k.as_bytes().to_vec();
    m.push(b'=');
    m.extend_from_slice(v.as_bytes());
    Some(m)
}

/// Kills and reaps `p` (a child of this process); a group it leads goes too.
fn kill_and_reap(p: &Proc) {
    if !p.zombie {
        if p.pgrp == raw(p.pid) {
            kill_group(p.pid);
        }
        let _ = rustix::process::kill_process(p.pid, Signal::KILL);
    }
    let _ = rustix::process::waitid(
        WaitId::Pid(p.pid),
        WaitIdOptions::EXITED | WaitIdOptions::NOHANG,
    );
}

/// After a run (037c review M1): what it left outside its own process group. With
/// `adopt_orphans` on, a process of the run whose parent died is a child of this
/// process. Those known to be the run's, i.e. in the run's group or in a group one of
/// them leads, or started with the run's own `HOME=` entry (`marker`), are killed with
/// their groups and reaped, in rounds until none is left (at most `CLEANUP_LIMIT`).
/// Any other child of this process is left alone. Whether anything is left comes only
/// from the list of children: `groups` is only for the membership test (review L9).
fn contain(group: Pid, marker: Option<&[u8]>) {
    let until = Instant::now() + CLEANUP_LIMIT;
    let mut groups = vec![raw(group)];
    loop {
        let mut left = false;
        for p in children() {
            let ours = groups.contains(&p.pgrp)
                || (!p.zombie && marker.is_some_and(|m| carries(p.pid, m)));
            if !ours {
                continue;
            }
            left = true;
            if p.pgrp == raw(p.pid) && !groups.contains(&p.pgrp) {
                groups.push(p.pgrp);
            }
            kill_and_reap(&p);
        }
        // No signal to a group by its number here (review L9): its leader may be reaped
        // already and the number free for another process. The run's group got its kill
        // in `run` and each escapee group in `kill_and_reap`, both while the leader was
        // an unreaped child; what was in them is a child of ours now (next round).
        if !left || Instant::now() >= until {
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// The end of a usage run (037c review M1): when this process adopts orphans, every
/// child it still has is killed (with the group it leads) and reaped. Only for a caller
/// with no child of its own left (the helper, once every reading is in): what is left
/// then is what a run left behind and `contain` could not tell to be the run's (one that
/// changed its environment). Without `adopt_orphans` nothing is done.
pub fn reap_adopted() {
    if !hw_sys::spawn::adopts_orphans() {
        return;
    }
    let until = Instant::now() + CLEANUP_LIMIT;
    loop {
        let kids = children();
        if kids.is_empty() || Instant::now() >= until {
            break;
        }
        for p in &kids {
            kill_and_reap(p);
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// A limit on how many runs go on at once (037c review L6): `take` waits for a free
/// slot; the slot is free again when its `Slot` is dropped.
#[derive(Debug)]
pub struct Slots {
    max: usize,
    used: Mutex<usize>,
    freed: Condvar,
}

/// One taken slot of `Slots`.
#[derive(Debug)]
pub struct Slot<'a>(&'a Slots);

impl Slots {
    /// At most `max` (at least 1) at once.
    pub const fn new(max: usize) -> Self {
        Self {
            max: if max == 0 { 1 } else { max },
            used: Mutex::new(0),
            freed: Condvar::new(),
        }
    }

    /// Waits for a free slot and takes it.
    pub fn take(&self) -> Slot<'_> {
        let mut used = self.used.lock().unwrap_or_else(PoisonError::into_inner);
        while *used >= self.max {
            used = self
                .freed
                .wait(used)
                .unwrap_or_else(PoisonError::into_inner);
        }
        *used += 1;
        Slot(self)
    }
}

impl Drop for Slot<'_> {
    fn drop(&mut self) {
        let mut used = self.0.used.lock().unwrap_or_else(PoisonError::into_inner);
        *used = used.saturating_sub(1);
        self.0.freed.notify_one();
    }
}

/// Every process of the group `pid` leads (setsid: pgid == pid) gets SIGKILL.
fn kill_group(pid: Pid) {
    let _ = rustix::process::kill_process_group(pid, Signal::KILL);
}

/// Reads what the pipe holds now into `out[*len..]`. The pipe is closed (`None`) at its
/// end, and once more than `max_bytes` came (the writer then gets EPIPE and ends).
fn read_available(pipe: &mut Option<OwnedFd>, out: &mut [u8], len: &mut usize, max_bytes: usize) {
    let Some(fd) = pipe.as_ref() else {
        return;
    };
    loop {
        if *len > max_bytes {
            *pipe = None;
            return;
        }
        match rustix::io::read(fd, &mut out[*len..]) {
            Ok(0) => {
                *pipe = None;
                return;
            }
            Ok(n) => *len += n,
            Err(Errno::INTR) => {}
            // AGAIN: nothing more for now; another error ends the output.
            Err(Errno::AGAIN) => return,
            Err(_) => {
                *pipe = None;
                return;
            }
        }
    }
}

/// Whether `text` holds `needle` (ASCII, any case) in a part that ends after `from`: only
/// what came since the last look is searched, plus the bytes a split needle needs.
fn holds(text: &[u8], from: usize, needle: &[u8]) -> bool {
    if needle.is_empty() || text.len() < needle.len() {
        return false;
    }
    let start = from.saturating_sub(needle.len() - 1);
    text[start..]
        .windows(needle.len())
        .any(|w| w.eq_ignore_ascii_case(needle))
}

/// Runs `exe` with `args` (module docs). `env` is the child's whole environment. When
/// `stop_on` is not empty and the program writes it (ASCII, any case) on stdout or stderr,
/// the run ends at once (`Ran::Stopped`).
pub fn run(
    exe: &Path,
    args: &[&str],
    env: &[(OsString, OsString)],
    cwd: &Path,
    timeout: Duration,
    max_bytes: usize,
    stop_on: &[u8],
) -> Ran {
    let mut cmd = Command::new(exe);
    cmd.args(args)
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    crate::env::apply_child_env(&mut cmd, env.iter().cloned());
    // Not `process_group(0)`: setsid in hw-sys makes the child its own group leader.
    let Ok(mut child) = hw_sys::spawn::spawn_supervised(cmd, None) else {
        return Ran::NotStarted;
    };
    let pid = Pid::from_child(&child);
    let marker = home_marker(env);
    let deadline = Instant::now() + timeout;
    let mut pipe = child.stdout.take().map(OwnedFd::from);
    let mut err_pipe = child.stderr.take().map(OwnedFd::from);
    let nonblocking = |p: &Option<OwnedFd>| {
        p.as_ref()
            .is_some_and(|fd| rustix::io::ioctl_fionbio(fd, true).is_ok())
    };
    if !nonblocking(&pipe) || !nonblocking(&err_pipe) {
        kill_group(pid);
        let _ = child.kill();
        let _ = child.wait();
        contain(pid, marker.as_deref());
        return Ran::NotStarted;
    }
    // The whole buffers up front: they never grow, so no copy of the output is left
    // behind in freed memory (each `Secret` zeroizes its one buffer).
    let mut out = Secret::new(vec![0u8; max_bytes.saturating_add(1)]);
    let mut err = Secret::new(vec![0u8; STDERR_MAX_BYTES + 1]);
    let (mut len, mut err_len) = (0, 0);
    let mut exited = false;
    let mut stopped = false;
    let mut drain_until = deadline;
    loop {
        let (seen, err_seen) = (len, err_len);
        read_available(&mut pipe, out.expose_mut(), &mut len, max_bytes);
        read_available(
            &mut err_pipe,
            err.expose_mut(),
            &mut err_len,
            STDERR_MAX_BYTES,
        );
        if holds(&out.expose()[..len], seen, stop_on)
            || holds(&err.expose()[..err_len], err_seen, stop_on)
        {
            stopped = true;
            break;
        }
        let now = Instant::now();
        if exited {
            if (pipe.is_none() && err_pipe.is_none()) || now >= drain_until {
                break;
            }
        } else {
            // Exited, not reaped yet (WNOWAIT): the group id cannot be reused before the kill.
            let w = rustix::process::waitid(
                WaitId::Pid(pid),
                WaitIdOptions::EXITED | WaitIdOptions::NOHANG | WaitIdOptions::NOWAIT,
            );
            match w {
                Ok(Some(_)) => {
                    exited = true;
                    // Whatever it left in its group goes now, before the reap.
                    kill_group(pid);
                    // Then only what is in the pipes already, for a short grace.
                    drain_until = (now + DRAIN_GRACE).min(deadline);
                    continue;
                }
                Ok(None) if now < deadline => {}
                Err(Errno::INTR) => continue,
                _ => break,
            }
        }
        std::thread::sleep(POLL);
    }
    drop(pipe);
    drop(err_pipe);
    if !exited {
        // The deadline or the stop text: the whole group, before the reap.
        kill_group(pid);
    }
    let status = child.wait();
    // What it left outside its group (a detached helper, a server): killed and reaped.
    contain(pid, marker.as_deref());
    // stderr is only looked at, never handed out (it is zeroized here).
    drop(err);
    if stopped {
        return Ran::Stopped;
    }
    if !exited {
        return Ran::TimedOut;
    }
    let Ok(status) = status else {
        return Ran::TimedOut;
    };
    let over_cap = len > max_bytes;
    out.expose_mut().truncate(len.min(max_bytes));
    Ran::Exited {
        success: status.success(),
        out,
        over_cap,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::XdgDirs;
    use crate::storage::tests::scratch;
    use std::os::unix::fs::{MetadataExt, PermissionsExt};

    fn dirs(s: &Path) -> XdgDirs {
        let rt = s.join("rt");
        std::fs::create_dir_all(&rt).unwrap();
        std::fs::set_permissions(&rt, std::fs::Permissions::from_mode(0o700)).unwrap();
        XdgDirs::from_vars(
            [(OsString::from("XDG_RUNTIME_DIR"), rt.into_os_string())],
            Owner::current(),
        )
    }

    fn script(dir: &Path, name: &str, body: &str) -> PathBuf {
        let p = dir.join(name);
        std::fs::write(&p, format!("#!/bin/sh\n{body}")).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        p
    }

    /// The scratch folder: private, its parts in place, the link points at its target,
    /// the stub runs and does nothing; dropping it removes everything of ours and never
    /// enters the link's target.
    #[test]
    fn the_scratch_folder_is_private_and_removed_without_following_links() {
        let s = scratch("prog-scratch");
        let d = dirs(&s);
        let target = s.join("tool-folder");
        std::fs::create_dir(&target).unwrap();
        std::fs::write(target.join("keep.json"), b"{}").unwrap();
        let sc = Scratch::create(&d, Owner::current(), "agy").unwrap();
        let root = sc.home().parent().unwrap().to_path_buf();
        assert!(root.starts_with(s.join("rt").join(APP_DIR)));
        for p in [&root, &sc.home(), &sc.tmp(), &sc.bin()] {
            let m = std::fs::symlink_metadata(p).unwrap();
            assert!(m.is_dir());
            assert_eq!(m.mode() & 0o777, 0o700, "{}", p.display());
            assert_eq!(m.uid(), Owner::current().0);
        }
        sc.link(&[".gemini"], "antigravity-cli", &target).unwrap();
        let l = sc.home().join(".gemini/antigravity-cli");
        assert_eq!(std::fs::read_link(&l).unwrap(), target);
        assert_eq!(
            std::fs::symlink_metadata(sc.home().join(".gemini"))
                .unwrap()
                .mode()
                & 0o777,
            0o700
        );
        sc.stub("xdg-open").unwrap();
        let stub = sc.bin().join("xdg-open");
        assert_eq!(std::fs::read(&stub).unwrap(), STUB);
        assert_eq!(std::fs::metadata(&stub).unwrap().mode() & 0o777, 0o700);
        // Another test thread's fork can hold the stub's write descriptor for a moment
        // (until its exec): ETXTBSY then, and only then, is retried.
        let ran = (0..50)
            .find_map(|_| match std::process::Command::new(&stub).status() {
                Err(e) if e.kind() == std::io::ErrorKind::ExecutableFileBusy => {
                    std::thread::sleep(Duration::from_millis(20));
                    None
                }
                r => Some(r),
            })
            .expect("the stub stayed busy");
        assert!(ran.unwrap().success());
        // Never over another file, never a relative target or a bad name.
        assert_eq!(sc.stub("xdg-open"), Err(StorageError::Conflict));
        assert_eq!(
            sc.link(&[], "x", Path::new("rel")),
            Err(StorageError::BadName)
        );
        assert_eq!(sc.link(&[], "../x", &target), Err(StorageError::BadName));
        drop(sc);
        assert!(!root.exists(), "the scratch folder is left");
        assert_eq!(std::fs::read(target.join("keep.json")).unwrap(), b"{}");
        // Without a private runtime folder there is no scratch folder.
        let none = XdgDirs::from_vars([], Owner::current());
        assert!(Scratch::create(&none, Owner::current(), "agy").is_err());
        assert!(Scratch::create(&d, Owner::current(), "a/b").is_err());
    }

    /// 037 decision 21: `empty_file` makes a new, empty, 0600 regular file of ours below
    /// `home/` (its folders 0700); never over a file, a link or a
    /// folder that is there (the link's target is untouched), never a bad name.
    #[test]
    fn an_empty_stand_in_file_is_new_private_and_never_through_a_link() {
        let s = scratch("prog-standin");
        let d = dirs(&s);
        let sc = Scratch::create(&d, Owner::current(), "agy").unwrap();
        sc.empty_file(&[".gemini"], "marker").unwrap();
        let f = sc.home().join(".gemini/marker");
        let m = std::fs::symlink_metadata(&f).unwrap();
        assert!(m.file_type().is_file());
        assert_eq!((m.len(), m.mode() & 0o7777), (0, STAND_IN_MODE));
        assert_eq!(STAND_IN_MODE, 0o600);
        assert_eq!(m.uid(), Owner::current().0);
        let g = std::fs::symlink_metadata(sc.home().join(".gemini")).unwrap();
        assert_eq!(g.mode() & 0o777, 0o700);
        // Never over what is there: a file, a link (its target stays as it was), a folder.
        assert_eq!(
            sc.empty_file(&[".gemini"], "marker"),
            Err(StorageError::Conflict)
        );
        let target = s.join("users-own");
        std::fs::write(&target, b"keep").unwrap();
        sc.link(&[".gemini"], "linked", &target).unwrap();
        assert!(sc.empty_file(&[".gemini"], "linked").is_err());
        assert_eq!(std::fs::read(&target).unwrap(), b"keep");
        std::fs::create_dir(sc.home().join("dir")).unwrap();
        assert!(sc.empty_file(&[], "dir").is_err());
        assert_eq!(sc.empty_file(&[], "../x"), Err(StorageError::BadName));
        assert_eq!(sc.empty_file(&["a/b"], "x"), Err(StorageError::BadName));
        // At the top of `home/` too.
        sc.empty_file(&[], "top").unwrap();
        assert_eq!(std::fs::metadata(sc.home().join("top")).unwrap().len(), 0);
        let root = sc.home().parent().unwrap().to_path_buf();
        drop(sc);
        assert!(!root.exists());
        assert_eq!(std::fs::read(&target).unwrap(), b"keep");
    }

    /// The argv as given (no shell), the exact environment (`HEARTHWIRE_*` dropped),
    /// stdin closed, the working folder, the exit status and the output.
    #[test]
    fn run_passes_the_argv_and_the_exact_environment() {
        let s = scratch("prog-run");
        let exe = script(
            &s,
            "tool",
            "printf '%s|' \"$@\" > \"$0.argv\"\nenv > \"$0.env\"\npwd > \"$0.cwd\"\nread line && echo stdin-open > \"$0.stdin\"\nprintf '{\"ok\":1}'\nexit 3\n",
        );
        let env = vec![
            (OsString::from("HOME"), s.clone().into_os_string()),
            (OsString::from("HEARTHWIRE_X"), OsString::from("1")),
        ];
        let r = run(
            &exe,
            &["-p", "/usage", "a b", "$(x)"],
            &env,
            &s,
            Duration::from_secs(10),
            1024,
            b"",
        );
        let Ran::Exited {
            success,
            out,
            over_cap,
        } = r
        else {
            panic!("{r:?}");
        };
        assert!(!success);
        assert!(!over_cap);
        assert_eq!(out.expose(), b"{\"ok\":1}");
        let argv = std::fs::read_to_string(s.join("tool.argv")).unwrap();
        assert_eq!(argv, "-p|/usage|a b|$(x)|");
        let envs = std::fs::read_to_string(s.join("tool.env")).unwrap();
        assert!(!envs.contains("HEARTHWIRE_"), "{envs}");
        assert!(envs.contains(&format!("HOME={}", s.display())));
        assert_eq!(
            std::fs::read_to_string(s.join("tool.cwd")).unwrap().trim(),
            s.to_str().unwrap()
        );
        assert!(!s.join("tool.stdin").exists(), "stdin was open");
        assert!(matches!(
            run(
                &s.join("missing"),
                &[],
                &[],
                &s,
                Duration::from_secs(1),
                10,
                b""
            ),
            Ran::NotStarted
        ));
    }

    /// The output cap: more than `max_bytes` is cut, and said so.
    #[test]
    fn run_caps_the_output() {
        let s = scratch("prog-cap");
        let exe = script(
            &s,
            "loud",
            "i=0\nwhile [ $i -lt 300 ]; do printf 'xxxxxxxxxx'; i=$((i+1)); done\n",
        );
        match run(&exe, &[], &[], &s, Duration::from_secs(10), 1000, b"") {
            Ran::Exited { out, over_cap, .. } => {
                assert!(over_cap);
                assert_eq!(out.expose().len(), 1000);
            }
            r => panic!("{r:?}"),
        }
    }

    /// Far more output than the cap (more than a pipe holds): the reader closes the pipe
    /// at the cap, so the program's next write fails (EPIPE) and it ends at once; the
    /// run is "over the cap", not a timeout.
    #[test]
    fn run_drains_output_past_the_cap() {
        let s = scratch("prog-drain");
        let exe = script(
            &s,
            "flood",
            "i=0\nwhile [ $i -lt 20000 ]; do printf 'xxxxxxxxxx'; i=$((i+1)); done\n",
        );
        match run(&exe, &[], &[], &s, Duration::from_secs(20), 1000, b"") {
            Ran::Exited { out, over_cap, .. } => {
                assert!(over_cap);
                assert_eq!(out.expose().len(), 1000);
            }
            r => panic!("{r:?}"),
        }
    }

    /// The deadline: the program and everything it started in its group are killed,
    /// and a process it left behind after a normal exit is killed too.
    #[test]
    fn run_kills_the_whole_group() {
        let s = scratch("prog-kill");
        let path = OsString::from("/usr/bin:/bin");
        let env = vec![(OsString::from("PATH"), path)];
        let slow = script(&s, "slow", "sleep 30 &\necho $! > \"$0.child\"\nsleep 30\n");
        let t0 = Instant::now();
        assert!(matches!(
            run(&slow, &[], &env, &s, Duration::from_millis(500), 100, b""),
            Ran::TimedOut
        ));
        assert!(
            t0.elapsed() < Duration::from_secs(5),
            "the deadline was not kept"
        );
        let gone = |f: &str| {
            let pid: i32 = std::fs::read_to_string(s.join(f))
                .unwrap()
                .trim()
                .parse()
                .unwrap();
            let t = Instant::now();
            while t.elapsed() < Duration::from_secs(5) {
                if rustix::process::test_kill_process(Pid::from_raw(pid).unwrap()).is_err()
                    || std::fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|st| {
                        st.rsplit_once(") ")
                            .is_some_and(|(_, r)| r.starts_with('Z'))
                    })
                {
                    return true;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            false
        };
        assert!(
            gone("slow.child"),
            "a process of the group survived the deadline"
        );
        // A normal exit that leaves a process behind in its group: killed too.
        let leaves = script(
            &s,
            "leaves",
            "sleep 30 > /dev/null &\necho $! > \"$0.child\"\nprintf done\n",
        );
        match run(&leaves, &[], &env, &s, Duration::from_secs(10), 100, b"") {
            Ran::Exited { success, out, .. } => {
                assert!(success);
                assert_eq!(out.expose(), b"done");
            }
            r => panic!("{r:?}"),
        }
        assert!(
            gone("leaves.child"),
            "a process left after the exit survived"
        );
        // The group goes at the exit, before the drain: a late write of a process it
        // left in its group is never read as part of the answer.
        let late = script(&s, "late", "(sleep 0.1; printf LATE) &\nprintf done\n");
        match run(&late, &[], &env, &s, Duration::from_secs(10), 100, b"") {
            Ran::Exited { out, .. } => assert_eq!(out.expose(), b"done"),
            r => panic!("{r:?}"),
        }
    }

    /// The four stderr lines of a real `agy` 1.6.0 that is not signed in (vm-agy.md A13,
    /// the URL replaced), after which it waits 60 s for a pasted code.
    const AUTH_PROMPT: &str = "Authentication required. Please visit the URL to log in:\n  \
        https://example.invalid/sign-in\nWaiting for authentication (timeout 60s)...\n\
        Or, paste the authorization code here and press Enter:\n";

    /// 037d (vm-agy finding 1): the stop text on stderr (or stdout), in any case, ends the
    /// run at once: `Stopped`, the whole group killed (the waiting program and what it
    /// started), long before the deadline. Without a stop text the run waits as before.
    #[test]
    fn the_stop_text_ends_the_run_at_once() {
        let s = scratch("prog-stop");
        let env = vec![(OsString::from("PATH"), OsString::from(SYS_PATH))];
        let cases = [
            ("err", format!("printf '%s' '{AUTH_PROMPT}' >&2")),
            ("out", format!("printf '%s' '{AUTH_PROMPT}'")),
            (
                "upper",
                "printf 'AUTHENTICATION REQUIRED.\\n' >&2".to_owned(),
            ),
            // Split over two writes: the text is still found.
            (
                "split",
                "printf 'Authentica' >&2; sleep 0.3; printf 'tion required\\n' >&2".to_owned(),
            ),
        ];
        let mut pids = Vec::new();
        for (name, write) in &cases {
            let exe = script(
                &s,
                name,
                &format!("sleep 30 &\necho $! > \"$0.child\"\n{write}\nsleep 30\n"),
            );
            pids.push(s.join(format!("{name}.child")));
            let _cleanup = KillNamed(vec![s.join(format!("{name}.child"))]);
            let t0 = Instant::now();
            let r = run(
                &exe,
                &[],
                &env,
                &s,
                Duration::from_secs(20),
                1024,
                b"authentication required",
            );
            let took = t0.elapsed();
            assert!(matches!(r, Ran::Stopped), "{name}: {r:?} after {took:?}");
            assert!(took < Duration::from_secs(3), "{name}: it waited {took:?}");
            let child = pid_in(&s.join(format!("{name}.child"))).unwrap();
            assert!(reaped(child), "{name}: a process of the group survived");
        }
        // No stop text given: the same program runs to the deadline.
        let exe = script(
            &s,
            "nostop",
            &format!("printf '%s' '{AUTH_PROMPT}' >&2\nexec sleep 30\n"),
        );
        let r = run(&exe, &[], &env, &s, Duration::from_millis(600), 1024, b"");
        assert!(matches!(r, Ran::TimedOut), "{r:?}");
        // A text that only looks alike does not stop it.
        let exe = script(
            &s,
            "near",
            "printf 'authentication not required\\n' >&2\nprintf '{\"ok\":1}'\n",
        );
        match run(
            &exe,
            &[],
            &env,
            &s,
            Duration::from_secs(10),
            1024,
            b"authentication required",
        ) {
            Ran::Exited { success, out, .. } => {
                assert!(success);
                assert_eq!(out.expose(), b"{\"ok\":1}");
            }
            r => panic!("{r:?}"),
        }
    }

    /// 037d: stderr is read into its own capped buffer, never mixed into stdout; far more
    /// stderr than the cap neither hangs the run nor reaches the output.
    #[test]
    fn stderr_is_read_apart_and_capped() {
        let s = scratch("prog-stderr");
        let env = vec![(OsString::from("PATH"), OsString::from(SYS_PATH))];
        let exe = script(
            &s,
            "both",
            "printf 'on stderr\\n' >&2\nprintf '{\"ok\":1}'\nprintf 'more stderr\\n' >&2\n",
        );
        match run(
            &exe,
            &[],
            &env,
            &s,
            Duration::from_secs(10),
            1024,
            b"x-never",
        ) {
            Ran::Exited { success, out, .. } => {
                assert!(success);
                assert_eq!(out.expose(), b"{\"ok\":1}");
            }
            r => panic!("{r:?}"),
        }
        // 200 KiB on stderr (more than a pipe holds and more than the cap).
        let flood = script(
            &s,
            "flood",
            "i=0\nwhile [ $i -lt 20000 ]; do printf 'xxxxxxxxxx' >&2; i=$((i+1)); done\nprintf done\n",
        );
        let t0 = Instant::now();
        let r = run(
            &flood,
            &[],
            &env,
            &s,
            Duration::from_secs(20),
            1024,
            b"x-never",
        );
        assert!(
            t0.elapsed() < Duration::from_secs(10),
            "{r:?} after {:?}",
            t0.elapsed()
        );
        assert!(matches!(r, Ran::Exited { .. }), "{r:?}");
        const { assert!(STDERR_MAX_BYTES >= 4096 && STDERR_MAX_BYTES <= 64 * 1024) };
        // An endless flood: past the cap the pipe is closed, so the writer gets EPIPE
        // (SIGPIPE) and the run ends long before its deadline; stderr is never read
        // without bound.
        let endless = script(
            &s,
            "endless",
            "while :; do printf 'xxxxxxxxxxxxxxxx' >&2; done\n",
        );
        let t0 = Instant::now();
        let r = run(
            &endless,
            &[],
            &env,
            &s,
            Duration::from_secs(30),
            1024,
            b"x-never",
        );
        assert!(
            t0.elapsed() < Duration::from_secs(10),
            "{r:?} after {:?}",
            t0.elapsed()
        );
        assert!(matches!(r, Ran::Exited { success: false, .. }), "{r:?}");
    }

    /// 037c review L4: a scratch folder left by a helper that was killed (its drop never
    /// ran) goes on the next `Scratch::create` of that tag. Only a `<tag>-<pid>-<n>`
    /// folder of the session user whose pid is gone; never one of a live pid (this
    /// process's own runs, pid 1), never a link (its target is never entered), never
    /// another name.
    #[test]
    fn stale_scratch_folders_of_dead_helpers_are_swept() {
        use std::os::unix::fs::{DirBuilderExt, symlink};
        let s = scratch("prog-sweep");
        let d = dirs(&s);
        drop(Scratch::create(&d, Owner::current(), "agy").unwrap());
        let app = s.join("rt").join(APP_DIR);
        let target = s.join("agy-own-folder");
        std::fs::create_dir(&target).unwrap();
        std::fs::write(target.join("keep"), b"agy's own").unwrap();
        // No process has this pid (above every pid_max).
        let dead = 2_147_483_000_u32;
        let mkdir = |p: &Path| {
            std::fs::DirBuilder::new()
                .mode(0o700)
                .recursive(true)
                .create(p)
                .unwrap();
        };
        let stale = app.join(format!("agy-{dead}-0"));
        mkdir(&stale.join("home/.gemini"));
        symlink(&target, stale.join("home/.gemini/antigravity-cli")).unwrap();
        let kept: Vec<PathBuf> = [
            format!("agy-{}-999999", std::process::id()),
            "agy-1-0".to_owned(),
            format!("other-{dead}-0"),
            format!("agy-{dead}-x"),
            format!("agy-+{dead}-0"),
        ]
        .iter()
        .map(|n| app.join(n))
        .collect();
        for k in &kept {
            mkdir(k);
        }
        let link = app.join(format!("agy-{dead}-1"));
        symlink(&target, &link).unwrap();
        let sc = Scratch::create(&d, Owner::current(), "agy").unwrap();
        assert!(!stale.exists(), "the stale folder is left");
        assert_eq!(std::fs::read(target.join("keep")).unwrap(), b"agy's own");
        for k in &kept {
            assert!(k.is_dir(), "{} was removed", k.display());
        }
        assert!(std::fs::symlink_metadata(&link).unwrap().is_symlink());
        assert!(sc.home().is_dir());
    }

    /// 037c review L6: `Slots` lets at most its number run at once; 0 counts as 1.
    #[test]
    fn slots_let_at_most_max_run_at_once() {
        use std::sync::atomic::AtomicUsize;
        let slots = Slots::new(2);
        let (now, peak) = (AtomicUsize::new(0), AtomicUsize::new(0));
        std::thread::scope(|sc| {
            for _ in 0..6 {
                sc.spawn(|| {
                    let _slot = slots.take();
                    let n = now.fetch_add(1, Ordering::SeqCst) + 1;
                    peak.fetch_max(n, Ordering::SeqCst);
                    std::thread::sleep(Duration::from_millis(50));
                    now.fetch_sub(1, Ordering::SeqCst);
                });
            }
        });
        assert_eq!(peak.load(Ordering::SeqCst), 2);
        assert_eq!(Slots::new(0).max, 1);
    }

    /// The pids named in `files` (one number each), for the checks and the cleanup.
    fn pid_in(file: &Path) -> Option<Pid> {
        let text = std::fs::read_to_string(file).ok()?;
        Pid::from_raw(text.trim().parse().ok()?)
    }

    /// True once `pid` is gone for good: no process and no zombie (`ESRCH`), within 3 s.
    fn reaped(pid: Pid) -> bool {
        let t = Instant::now();
        while t.elapsed() < Duration::from_secs(3) {
            if rustix::process::test_kill_process(pid) == Err(Errno::SRCH) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        false
    }

    /// Test cleanup: SIGKILL to each process (and the group it leads) named in a pid file
    /// below `dir`, whatever the test's outcome; only a process whose command line is one
    /// of the test's (`sleep`, `sh`) is touched, so a reused pid is left alone.
    struct KillNamed(Vec<PathBuf>);
    impl Drop for KillNamed {
        fn drop(&mut self) {
            for f in &self.0 {
                let Some(pid) = pid_in(f) else { continue };
                let cmd = std::fs::read(format!("/proc/{}/cmdline", pid.as_raw_nonzero()))
                    .unwrap_or_default();
                let ours = cmd.starts_with(b"sleep")
                    || cmd.starts_with(b"/usr/bin/sleep")
                    || cmd.starts_with(b"sh\0")
                    || cmd.starts_with(b"/bin/sh");
                if ours {
                    let _ = rustix::process::kill_process_group(pid, Signal::KILL);
                    let _ = rustix::process::kill_process(pid, Signal::KILL);
                }
            }
        }
    }

    const SYS_PATH: &str = "/usr/bin:/bin";

    /// 037c review M1 (1): a process that left the run's session (`setsid`, as a detached
    /// helper or server does) and still holds stdout must not turn a good answer into a
    /// timeout. Once the program has exited, what is in the pipe is read (a short grace)
    /// and the answer is kept, well before the deadline.
    #[test]
    fn run_returns_the_answer_when_an_escapee_holds_stdout() {
        let s = scratch("prog-escapee-out");
        let exe = script(
            &s,
            "tool",
            "setsid sh -c 'echo $$ > \"$0.child\"; exec sleep 20' \"$0\" &\n\
             while [ ! -s \"$0.child\" ]; do :; done\n\
             printf '{\"ok\":1}'\n",
        );
        let _cleanup = KillNamed(vec![s.join("tool.child")]);
        let env = vec![
            (OsString::from("PATH"), OsString::from(SYS_PATH)),
            (OsString::from("HOME"), s.clone().into_os_string()),
        ];
        let t0 = Instant::now();
        let r = run(&exe, &[], &env, &s, Duration::from_secs(5), 100, b"");
        let took = t0.elapsed();
        match r {
            Ran::Exited {
                success: true,
                out,
                over_cap: false,
            } => assert_eq!(out.expose(), b"{\"ok\":1}"),
            r => panic!("{r:?} after {took:?}"),
        }
        assert!(
            took < Duration::from_secs(2),
            "it waited for the escapee: {took:?}"
        );
    }

    const ROLE: &str = "HW_CORE_TEST_ESCAPEE_ROLE";

    /// The subprocess half of `an_escaped_descendant_is_killed` (only with `ROLE` set to
    /// its scratch folder): this process adopts orphans, as the helper does, and writes
    /// what it saw to `<folder>/result`.
    #[test]
    fn escapee_role() {
        let Some(dir) = std::env::var_os(ROLE) else {
            return;
        };
        let s = PathBuf::from(dir);
        adopt_orphans().unwrap();
        let env = vec![
            (OsString::from("PATH"), OsString::from(SYS_PATH)),
            (OsString::from("HOME"), s.join("run-home").into_os_string()),
        ];
        // A child of this process that is no part of any run: never touched by a run.
        let mut other = Command::new("sleep").arg("30").spawn().unwrap();
        // A normal exit that leaves: `a`, in its own session, with its child `b`; and `f`,
        // in its own session with another HOME (no part of this run that can be told).
        let leaves = script(
            &s,
            "leaves",
            "setsid sh -c 'echo $$ > \"$0.a\"; sleep 30 & echo $! > \"$0.b\"; wait' \"$0\" &\n\
             HOME=/nonexistent setsid sh -c 'echo $$ > \"$0.f\"; exec sleep 30' \"$0\" &\n\
             while [ ! -s \"$0.a\" ] || [ ! -s \"$0.b\" ] || [ ! -s \"$0.f\" ]; do :; done\n\
             printf done\n",
        );
        let r = run(&leaves, &[], &env, &s, Duration::from_secs(10), 100, b"");
        let exited = matches!(r, Ran::Exited { success: true, .. });
        let state = |f: &str, want_gone: bool| {
            let pid = pid_in(&s.join(f)).unwrap();
            if want_gone {
                if reaped(pid) { "gone" } else { "alive" }
            } else if rustix::process::test_kill_process(pid).is_ok() {
                "alive"
            } else {
                "gone"
            }
        };
        let (a, b, f) = (
            state("leaves.a", true),
            state("leaves.b", true),
            state("leaves.f", false),
        );
        // The deadline: a program that hangs after leaving `a`.
        let hangs = script(
            &s,
            "hangs",
            "setsid sh -c 'echo $$ > \"$0.a\"; exec sleep 30' \"$0\" &\n\
             while [ ! -s \"$0.a\" ]; do :; done\n\
             sleep 30\n",
        );
        let r = run(&hangs, &[], &env, &s, Duration::from_millis(800), 100, b"");
        let timed_out = matches!(r, Ran::TimedOut);
        let t = state("hangs.a", true);
        let other_alive = other.try_wait().unwrap().is_none();
        let _ = other.kill();
        let _ = other.wait();
        // The end of a usage run: every child left (here `f`) is killed and reaped.
        reap_adopted();
        let fin = state("leaves.f", true);
        std::fs::write(
            s.join("result"),
            format!(
                "exited={exited} a={a} b={b} f={f} other_alive={other_alive} \
                 timed_out={timed_out} t={t} final={fin}"
            ),
        )
        .unwrap();
    }

    /// 037c review M1 (2): the helper adopts orphans (`adopt_orphans`, the subreaper
    /// flag), so a process of the run that left its session is still found: after a
    /// normal exit and after the deadline, every process of the run (known by the run's
    /// own HOME, or by a group the run's processes lead) is killed and reaped. A child of
    /// the helper that is no part of the run, and a process that cannot be told to be
    /// the run's, are left; `reap_adopted` at the end of the usage run takes the rest.
    #[test]
    fn an_escaped_descendant_is_killed() {
        let s = scratch("prog-escapee");
        let _cleanup = KillNamed(
            ["leaves.a", "leaves.b", "leaves.f", "hangs.a"]
                .iter()
                .map(|f| s.join(f))
                .collect(),
        );
        let st = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "program::tests::escapee_role",
                "--nocapture",
                "--test-threads=1",
            ])
            .env(ROLE, &s)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .unwrap();
        assert!(st.success(), "the role failed");
        assert_eq!(
            std::fs::read_to_string(s.join("result")).unwrap(),
            "exited=true a=gone b=gone f=alive other_alive=true \
             timed_out=true t=gone final=gone"
        );
    }

    /// The code of the top-level function that starts with `head` (up to its `}`).
    fn body<'a>(code: &'a str, head: &str) -> &'a str {
        let at = code
            .find(head)
            .unwrap_or_else(|| panic!("{head} not found"));
        let rest = &code[at..];
        &rest[..rest.find("\n}\n").expect("the function's end")]
    }

    /// Review L9: a process group gets a signal only while its leader is an unreaped
    /// child of this process, so its number cannot have gone to another process. Once
    /// a leader is reaped and its group empty, the number is free; a later
    /// `kill(-N, ...)` could hit a foreign group. So: no probe of a group by number; the
    /// one `kill_process_group` is in `kill_group`; `kill_group` is called only from
    /// `kill_and_reap` (before the `waitid` that reaps that leader) and from `run` (never
    /// after a `child.wait()`); `contain` and `reap_adopted` signal only through
    /// `kill_and_reap`, i.e. children of the current snapshot, none reaped yet.
    #[test]
    fn no_group_is_signalled_after_its_leader_is_reaped() {
        let src = include_str!("program.rs");
        let code: String = src[..src.find("#[cfg(test)]").expect("the test module")]
            .lines()
            .filter(|l| !l.trim_start().starts_with("//"))
            .map(|l| format!("{l}\n"))
            .collect();
        let code = code.as_str();
        assert!(
            !code.contains("test_kill_process_group"),
            "a group is probed by its number"
        );
        assert_eq!(code.matches("kill_process_group(").count(), 1);
        assert!(body(code, "fn kill_group(").contains("kill_process_group("));
        assert_eq!(code.matches("rustix::process::kill_process(").count(), 1);

        let kar = body(code, "fn kill_and_reap(");
        let run = body(code, "pub fn run(");
        let calls = code.matches("kill_group(").count() - 1; // less `fn kill_group(`
        assert_eq!(
            kar.matches("kill_group(").count() + run.matches("kill_group(").count(),
            calls,
            "kill_group is called outside kill_and_reap and run"
        );
        let reap = kar.find("waitid(").expect("kill_and_reap reaps");
        assert!(!kar[reap..].contains("kill_"), "a kill after the reap");
        assert!(kar.contains("rustix::process::kill_process("));
        for f in ["fn contain(", "pub fn reap_adopted("] {
            let b = body(code, f);
            assert!(b.contains("kill_and_reap("), "{f}");
            assert!(
                !b.replace("kill_and_reap(", "").contains("kill"),
                "{f} signals on its own"
            );
        }
        // In `run`: nothing is signalled after a reap of the leader.
        let waits: Vec<usize> = run.match_indices("child.wait()").map(|(i, _)| i).collect();
        assert_eq!(waits.len(), 2);
        for (n, &w) in waits.iter().enumerate() {
            let after = &run[w..];
            let upto = if n + 1 < waits.len() {
                &after[..after.find("return ").expect("the early return")]
            } else {
                after
            };
            assert!(!upto.contains("kill"), "a kill after child.wait()");
        }
    }

    /// A socket inode at `path` (mknod: no bind, no listener).
    fn socket_at(path: &Path) {
        rustix::fs::mknodat(
            rustix::fs::CWD,
            path,
            rustix::fs::FileType::Socket,
            Mode::from_raw_mode(0o600),
            0,
        )
        .unwrap();
    }

    /// 037d (decision 19): only `unix:path=` of a socket of ours below the runtime folder
    /// is passed on; every other form, place or file is refused.
    #[test]
    fn only_a_bus_socket_of_ours_in_the_runtime_folder_is_passed_on() {
        let s = scratch("prog-bus");
        let rt = s.join("rt");
        std::fs::create_dir_all(rt.join("sub")).unwrap();
        std::fs::create_dir_all(s.join("elsewhere")).unwrap();
        socket_at(&rt.join("bus"));
        socket_at(&rt.join("sub/bus"));
        socket_at(&s.join("elsewhere/bus"));
        std::fs::write(rt.join("file"), b"").unwrap();
        std::os::unix::fs::symlink(rt.join("bus"), rt.join("link")).unwrap();
        std::os::unix::fs::symlink(s.join("elsewhere"), rt.join("dirlink")).unwrap();
        let me = Owner::current();
        let r = rt.display().to_string();
        let ok = |a: &str| session_bus(a, &rt, me).map(|v| v.into_string().unwrap());
        assert_eq!(
            ok(&format!("unix:path={r}/bus")),
            Some(format!("unix:path={r}/bus"))
        );
        assert_eq!(
            ok(&format!("unix:path={r}/sub/bus")),
            Some(format!("unix:path={r}/sub/bus"))
        );
        for bad in [
            String::new(),
            "disabled:".to_owned(),
            format!("unix:path={r}/bus,guid=0123456789abcdef0123456789abcdef"),
            format!("unix:path={r}/bus;unix:path={r}/bus"),
            format!("unix:abstract={r}/bus"),
            format!("unix:dir={r}"),
            format!("unix:tmpdir={r}"),
            "tcp:host=localhost,port=1234".to_owned(),
            format!("unix:path=//{}/bus", r.trim_start_matches('/')),
            format!("unix:path={r}/./bus"),
            format!("unix:path={r}/sub/../bus"),
            format!("unix:path={r}/bus/"),
            format!("unix:path={r}/b%75s"),
            format!("unix:path={r}"),
            format!("unix:path={r}/missing"),
            format!("unix:path={r}/file"),
            format!("unix:path={r}/link"),
            format!("unix:path={r}/dirlink/bus"),
            format!("unix:path={}/elsewhere/bus", s.display()),
            format!("unix:path={r}x/bus"),
            "unix:path=relative/bus".to_owned(),
            format!(" unix:path={r}/bus"),
            format!("UNIX:path={r}/bus"),
        ] {
            assert_eq!(ok(&bad), None, "{bad}");
        }
        // Another owner's socket is refused.
        assert_eq!(
            session_bus(
                &format!("unix:path={r}/bus"),
                &rt,
                Owner(me.0.wrapping_add(1))
            ),
            None
        );
    }

    /// Only absolute folders count; the first executable regular file wins; a folder,
    /// a file without the exec bit or a name with a slash is no program.
    #[test]
    fn find_takes_the_first_executable_of_the_absolute_folders() {
        use std::os::unix::fs::PermissionsExt;
        let s = crate::storage::tests::scratch("find");
        let (a, b, c) = (s.join("a"), s.join("b"), s.join("c"));
        for d in [&a, &b, &c] {
            std::fs::create_dir(d).unwrap();
        }
        std::fs::write(a.join("agy"), b"x").unwrap();
        std::fs::set_permissions(a.join("agy"), std::fs::Permissions::from_mode(0o600)).unwrap();
        std::fs::create_dir(b.join("agy")).unwrap();
        std::fs::write(c.join("agy"), b"x").unwrap();
        std::fs::set_permissions(c.join("agy"), std::fs::Permissions::from_mode(0o700)).unwrap();
        let path = format!(
            "rel::{}:{}:{}:{}",
            a.display(),
            b.display(),
            c.display(),
            a.display()
        );
        assert_eq!(find("agy", &path), Some(c.join("agy")));
        assert_eq!(find("../c/agy", &path), None);
        assert_eq!(find("agy", "rel:bin"), None);
        assert_eq!(search_dirs(&path), vec![a, b, c]);
    }
}
