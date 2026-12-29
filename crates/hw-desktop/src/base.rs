//! What every desktop command shares: the refusal codes, the environment, the system
//! (clock, waits, tools) behind a trait, and the small file steps on hw-core's folders.
//!
//! A refusal is a fixed code (1.x `HelperError`), never a path, a value or the system's
//! text. Every folder is opened through `PrivateDir` (no link followed below the base, the
//! owner checked on the handle), every file through `PrivateDir::open_at`.

use std::ffi::{OsStr, OsString};
use std::fs::{File, TryLockError};
use std::io;
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

use hw_core::dirops::{self, How, Meta};
use hw_core::storage::{Access, Dirs, FILE_MODE, Owner, PrivateDir, StorageError, XdgDirs};
use hw_core::tool;

use crate::json::J;

/// Why a command did not finish.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fail {
    /// `{"ok":false,"error":<code>}`.
    Code(&'static str),
    /// A stop signal came at a wait point (1.x `termination.Stopped`); the step is undone.
    Stopped,
}

pub type Res<T> = Result<T, Fail>;

pub const OS_ERROR: Fail = Fail::Code("os-error");

/// `Err` with a code.
pub fn refuse<T>(code: &'static str) -> Res<T> {
    Err(Fail::Code(code))
}

impl From<StorageError> for Fail {
    fn from(e: StorageError) -> Self {
        Self::Code(match e {
            StorageError::Symlink => "symlink",
            StorageError::WrongType => "not-directory",
            StorageError::NotOwned => "not-owned",
            _ => "os-error",
        })
    }
}

/// ELOOP, whatever the open was refused for a link.
pub fn is_loop(e: &io::Error) -> bool {
    e.raw_os_error() == Some(40)
}

/// 1.x `_file_error`: `symlink` for a link, else `os-error`.
pub fn file_error(e: &io::Error) -> Fail {
    Fail::Code(if is_loop(e) { "symlink" } else { "os-error" })
}

pub fn os<T>(r: io::Result<T>) -> Res<T> {
    r.map_err(|_| OS_ERROR)
}

/// The reply of a refusal.
pub fn error_reply(code: &str) -> J {
    J::obj([("ok", J::Bool(false)), ("error", J::str(code))])
}

/// Turns a refusal into its reply: a code outside `known` is `os-error`; a stop goes on up.
pub fn reply(r: Res<J>, known: &[&str]) -> Res<J> {
    match r {
        Ok(j) => Ok(j),
        Err(Fail::Code(c)) => Ok(error_reply(if known.contains(&c) { c } else { "os-error" })),
        Err(Fail::Stopped) => Err(Fail::Stopped),
    }
}

// --- the environment ---------------------------------------------------------------------

/// The helper's environment and the session user (tests give their own).
#[derive(Debug, Clone)]
pub struct Env {
    pub dirs: XdgDirs,
    pub vars: Vec<(OsString, OsString)>,
    pub owner: Owner,
}

impl Env {
    pub fn from_process() -> Self {
        Self::new(std::env::vars_os(), Owner::current())
    }

    pub fn new(vars: impl IntoIterator<Item = (OsString, OsString)>, owner: Owner) -> Self {
        let vars: Vec<_> = vars.into_iter().collect();
        Self {
            dirs: XdgDirs::from_vars(vars.iter().cloned(), owner),
            vars,
            owner,
        }
    }

    pub fn var(&self, name: &str) -> Option<&OsStr> {
        self.dirs.var(name)
    }

    /// The search path, `""` when unset or not text.
    pub fn path(&self) -> &str {
        self.var("PATH").and_then(OsStr::to_str).unwrap_or("")
    }

    /// The first program `name` on PATH (absolute folders only), else `missing-tool`.
    pub fn which(&self, name: &str) -> Res<PathBuf> {
        hw_core::program::find(name, self.path()).ok_or(Fail::Code("missing-tool"))
    }

    pub fn data(&self) -> Res<PathBuf> {
        Ok(self.dirs.data_home()?)
    }

    pub fn config(&self) -> Res<PathBuf> {
        Ok(self.dirs.config_home()?)
    }

    pub fn state(&self) -> Res<PathBuf> {
        Ok(self.dirs.state_home()?)
    }

    /// `<base>/names...`: `None` when a part is missing and not `create`.
    pub fn open(&self, base: &Path, names: &[&str], create: bool) -> Res<Option<PrivateDir>> {
        let access = if create { Access::Write } else { Access::Read };
        Ok(PrivateDir::open(base, names, access, self.owner)?)
    }
}

/// The exit status after a stop signal (1.x `termination.EXIT_CODE`).
pub const STOPPED: u8 = 143;

/// The product's former name (1.x core/legacy.py). Its data folder waits for the 1.x
/// installer's one-time move; 2.0 never moves it (plan Q7).
pub const FORMER_NAME: &str = "hearthside";

/// 1.x `refuse_legacy_data`: `legacy-data` while the former name's data folder exists, so
/// no new folder is made that the move would then clash with. Anything unclear counts.
pub fn refuse_former_data(env: &Env) -> Res<()> {
    match dirops::lstat(&env.data()?.join(FORMER_NAME)) {
        Ok(None) => Ok(()),
        _ => refuse("legacy-data"),
    }
}

// --- the system --------------------------------------------------------------------------

/// The clock, the waits, the stop flag and the tools (Linux: `Linux`; tests: a fake with its
/// own time, so nothing sleeps).
pub trait Sys {
    /// Seconds since 1970.
    fn unix(&self) -> i64;
    /// A clock that only goes forward.
    fn mono(&self) -> Duration;
    fn sleep(&self, d: Duration);
    /// Whether a stop signal came.
    fn stopped(&self) -> bool;
    /// Runs a tool to its end.
    fn run(&self, call: tool::Call<'_>) -> tool::Done;
}

/// The real system.
#[derive(Debug)]
pub struct Linux {
    start: std::time::Instant,
}

impl Default for Linux {
    fn default() -> Self {
        Self {
            start: std::time::Instant::now(),
        }
    }
}

impl Sys for Linux {
    fn unix(&self) -> i64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .ok()
            .and_then(|d| i64::try_from(d.as_secs()).ok())
            .unwrap_or(0)
    }
    fn mono(&self) -> Duration {
        self.start.elapsed()
    }
    fn sleep(&self, d: Duration) {
        std::thread::sleep(d);
    }
    fn stopped(&self) -> bool {
        tool::requested()
    }
    fn run(&self, call: tool::Call<'_>) -> tool::Done {
        tool::run(call)
    }
}

/// The longest wait between two looks at the stop flag (1.x `POLL_INTERVAL`).
const STOP_POLL: Duration = Duration::from_millis(50);

/// `Stopped` once a stop signal has come.
pub fn check_stop(sys: &dyn Sys) -> Res<()> {
    if sys.stopped() {
        Err(Fail::Stopped)
    } else {
        Ok(())
    }
}

/// Waits `d`; ends early with `Stopped` when a stop signal comes.
pub fn wait(sys: &dyn Sys, d: Duration) -> Res<()> {
    check_stop(sys)?;
    let until = sys.mono() + d;
    loop {
        let left = until.saturating_sub(sys.mono());
        if left.is_zero() {
            return Ok(());
        }
        sys.sleep(left.min(STOP_POLL));
        check_stop(sys)?;
    }
}

// --- files -------------------------------------------------------------------------------

/// How a lock file is waited for.
#[derive(Debug, Clone, Copy)]
pub struct LockRule {
    pub wait: Duration,
    pub poll: Duration,
    /// Take away any permission bit beyond 0600.
    pub tighten: bool,
    /// A stop signal ends the wait.
    pub stoppable: bool,
}

/// The rule of the usage history and the http list (1.x `_locked`).
pub const SHORT_LOCK: LockRule = LockRule {
    wait: Duration::from_secs(2),
    poll: Duration::from_millis(50),
    tighten: true,
    stoppable: false,
};

/// A held lock: the flock goes when it is dropped.
#[derive(Debug)]
pub struct Held(#[allow(dead_code)] File);

/// Holds the lock file `name` (made 0600 when missing); `busy` once `rule.wait` is over.
pub fn lock(dir: &PrivateDir, name: &str, rule: LockRule, sys: &dyn Sys) -> Res<Held> {
    let file = dir.open_at(name, How::Lock).map_err(|e| file_error(&e))?;
    let m = os(dirops::meta(&file))?;
    if !m.is_file() {
        return Err(OS_ERROR);
    }
    if m.uid != dir.owner().0 {
        return refuse("not-owned");
    }
    if rule.tighten && m.perm() != FILE_MODE {
        os(dirops::chmod(&file, FILE_MODE))?;
    }
    flock(file, true, rule, sys)
}

/// Takes the `flock` on an open file, exclusive or shared.
pub fn flock(file: File, exclusive: bool, rule: LockRule, sys: &dyn Sys) -> Res<Held> {
    let until = sys.mono() + rule.wait;
    loop {
        let got = if exclusive {
            file.try_lock()
        } else {
            file.try_lock_shared()
        };
        match got {
            Ok(()) => return Ok(Held(file)),
            Err(TryLockError::WouldBlock) => {}
            Err(TryLockError::Error(_)) => return Err(OS_ERROR),
        }
        if sys.mono() >= until {
            return refuse("busy");
        }
        if rule.stoppable {
            wait(sys, rule.poll)?;
        } else {
            sys.sleep(rule.poll);
        }
    }
}

/// Opens `name` for reading; `None` when missing, `symlink` for a link.
pub fn open_read(dir: &PrivateDir, name: &str) -> Res<Option<(File, Meta)>> {
    match dir.open_at(name, How::Read) {
        Ok(f) => {
            let m = os(dirops::meta(&f))?;
            Ok(Some((f, m)))
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(file_error(&e)),
    }
}

/// A regular file of ours, read whole; one over `cap` reads as empty (1.x `_read_file` of
/// the usage history and the http list). `tighten`: take away group and other bits.
pub fn read_or_empty(
    dir: &PrivateDir,
    name: &str,
    cap: u64,
    tighten: bool,
) -> Res<Option<Vec<u8>>> {
    let Some((file, m)) = open_read(dir, name)? else {
        return Ok(None);
    };
    if !m.is_file() {
        return Err(OS_ERROR);
    }
    if m.uid != dir.owner().0 {
        return refuse("not-owned");
    }
    if tighten && m.perm() & !FILE_MODE != 0 {
        os(dirops::chmod(&file, m.perm() & FILE_MODE))?;
    }
    if m.size > cap {
        return Ok(Some(Vec::new()));
    }
    Ok(Some(
        os(dirops::read_capped(&file, cap))?.unwrap_or_default(),
    ))
}

/// Replaces `name` atomically: a new temporary (0600), fsync, rename, fsync of the folder.
/// `temporary` is the file's own 1.x name pattern, so a crash's leftover is swept by either
/// version. A failure leaves the old file and no temporary.
pub fn replace(dir: &PrivateDir, name: &str, temporary: &str, data: &[u8]) -> Res<()> {
    os(dir.create_at(temporary, data, FILE_MODE))?;
    if dir
        .rename_at(temporary, name)
        .and_then(|()| dir.sync())
        .is_err()
    {
        let _ = dir.unlink_at(temporary);
        return Err(OS_ERROR);
    }
    Ok(())
}

/// Group or others may write: the entries of such a folder could be swapped under us.
pub const FOREIGN_WRITE: u32 = 0o022;

/// 1.x omarchysetup `_open_folder`: `base` followed (the user's choice, but ours), then
/// every name below it a real folder of ours that nobody else may write, else
/// `unsafe-file`; `None` when one is missing. No mode is changed. `create_last` makes only
/// the last folder (0700).
pub fn open_shared(
    env: &Env,
    base: &Path,
    names: &[&str],
    create_last: bool,
) -> Res<Option<PrivateDir>> {
    let Some(mut dir) = env.open(base, &[], false).map_err(unsafe_file)? else {
        return Ok(None);
    };
    for (i, name) in names.iter().enumerate() {
        if create_last && i + 1 == names.len() {
            os(dir.mkdir_at(name))?;
        }
        let Some(child) = open_strict(&dir, name)? else {
            return Ok(None);
        };
        dir = child;
    }
    Ok(Some(dir))
}

/// The folder `name`: real, ours, written by nobody else, else `unsafe-file`.
pub fn open_strict(dir: &PrivateDir, name: &str) -> Res<Option<PrivateDir>> {
    let child = dir
        .child(name, Access::Read)
        .map_err(|e| unsafe_file(e.into()))?;
    let Some(child) = child else {
        return Ok(None);
    };
    if os(child.meta())?.perm() & FOREIGN_WRITE != 0 {
        return refuse("unsafe-file");
    }
    Ok(Some(child))
}

/// 1.x omarchysetup `_unsafe`: a link, a stranger's or no folder is `unsafe-file`.
pub fn unsafe_file(f: Fail) -> Fail {
    match f {
        Fail::Code("symlink" | "not-owned" | "not-directory") => Fail::Code("unsafe-file"),
        f => f,
    }
}

/// A regular file of ours of at most `cap` bytes; `None` when missing, else `unsafe-file`
/// (1.x omarchysetup `_read`). Nothing is changed.
pub fn read_strict(dir: &PrivateDir, name: &str, cap: u64) -> Res<Option<Vec<u8>>> {
    const ENXIO: i32 = 6;
    let file = match dir.open_at(name, How::Read) {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) if is_loop(&e) || e.raw_os_error() == Some(ENXIO) => return refuse("unsafe-file"),
        Err(_) => return Err(OS_ERROR),
    };
    let m = os(dirops::meta(&file))?;
    if !m.is_file() || m.uid != dir.owner().0 || m.size > cap {
        return refuse("unsafe-file");
    }
    match os(dirops::read_capped(&file, cap))? {
        Some(data) => Ok(Some(data)),
        None => refuse("unsafe-file"),
    }
}

/// Replaces `name` atomically only while it still holds `expected` (`None`: is missing), at
/// `mode`; changed meanwhile is `unsafe-file` (1.x omarchysetup `_replace`).
pub fn replace_expected(
    dir: &PrivateDir,
    name: &str,
    temporary: &str,
    data: &[u8],
    mode: u32,
    expected: Option<&[u8]>,
    cap: u64,
) -> Res<()> {
    os(dir.create_at(temporary, data, mode))?;
    let done = (|| {
        if read_strict(dir, name, cap)?.as_deref() != expected {
            return refuse("unsafe-file");
        }
        os(dir.rename_at(temporary, name))?;
        os(dir.sync())
    })();
    if done.is_err() {
        let _ = dir.unlink_at(temporary);
    }
    done
}

/// `<name>.<16 hex>.tmp`: the temporary of the 1.x data files.
pub fn temp_name(name: &str) -> Res<String> {
    Ok(format!("{name}.{}.tmp", os(dirops::random_hex())?))
}

/// The path without links, also when its last folders do not exist yet (Python's
/// `realpath`): the first vault `create` must name the cipher folder as every later run
/// does.
pub fn real_path(p: &Path) -> PathBuf {
    if let Ok(done) = std::fs::canonicalize(p) {
        return done;
    }
    match (p.parent(), p.components().next_back()) {
        (Some(parent), Some(Component::Normal(last))) => real_path(parent).join(last),
        _ => p.to_owned(),
    }
}

/// `.<name>.<16 hex>.tmp`: the temporary of the 1.x records and state files.
pub fn hidden_temp_name(name: &str) -> Res<String> {
    Ok(format!(".{}", temp_name(name)?))
}

/// Whether `rest` is `.<16 lowercase hex>.tmp`.
pub fn is_temp_tail(rest: &str) -> bool {
    rest.strip_prefix('.')
        .and_then(|r| r.strip_suffix(".tmp"))
        .is_some_and(|h| h.len() == 16 && is_hex(h))
}

/// Lowercase hex digits only.
pub fn is_hex(s: &str) -> bool {
    s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// Unlinks every entry whose name `is_stale` takes (best effort; under the lock).
pub fn sweep(dir: &PrivateDir, is_stale: impl Fn(&str) -> bool) {
    for e in dir.entries().unwrap_or_default() {
        if let Some(n) = e.name.to_str()
            && is_stale(n)
        {
            let _ = dir.unlink_at(n);
        }
    }
}

/// Deletes `name` (a link itself, never its target); already gone is fine.
pub fn delete(dir: &PrivateDir, name: &str) -> Res<()> {
    match dir.unlink_at(name) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(OS_ERROR),
        _ => Ok(()),
    }
}

/// A plain decimal without sign or leading zero, at most `max`.
pub fn plain_int(text: &str, max: u64) -> Option<u64> {
    let digits = !text.is_empty() && text.len() <= 10 && text.bytes().all(|b| b.is_ascii_digit());
    if !digits || (text.len() > 1 && text.starts_with('0')) {
        return None;
    }
    text.parse().ok().filter(|n| *n <= max)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::{Fake, chmod, home_env, mode, scratch, tree, write};

    /// Every stored file is written this way: a private new file renamed over the old one,
    /// and a failure leaves the old one and no temporary.
    #[test]
    fn replace_is_atomic_and_private() {
        let root = scratch("base-replace");
        let env = home_env(&root, &[]);
        let dir = env.open(&root, &["x"], true).unwrap().unwrap();
        write(&root.join("x/f"), b"old");
        replace(&dir, "f", &temp_name("f").unwrap(), b"new").unwrap();
        assert_eq!(std::fs::read(root.join("x/f")).unwrap(), b"new");
        assert_eq!(mode(&root.join("x/f")), 0o600);
        // The name is a folder: the rename fails.
        std::fs::create_dir(root.join("x/d")).unwrap();
        let r = replace(&dir, "d", &temp_name("d").unwrap(), b"new");
        assert_eq!(r, Err(OS_ERROR));
        assert_eq!(tree(&root.join("x")), ["d", "f"]);
        // A name that is taken is never opened (O_EXCL).
        write(&root.join("x/f.tmp"), b"theirs");
        assert_eq!(replace(&dir, "f", "f.tmp", b"newer"), Err(OS_ERROR));
        assert_eq!(std::fs::read(root.join("x/f")).unwrap(), b"new");
    }

    /// `lock`, `read_strict` and `replace_expected`: whose file it is, its mode, and what it
    /// still holds.
    #[test]
    fn a_file_is_ours_private_and_as_expected() {
        let root = scratch("base-strict");
        let env = home_env(&root, &[]);
        let dir = env.open(&root, &["x"], true).unwrap().unwrap();
        let other = dir.expecting(Owner(env.owner.0 + 1)).unwrap();
        for p in ["x/l", "x/f"] {
            write(&root.join(p), b"data");
            chmod(&root.join(p), 0o666);
        }
        let sys = Fake::at(0);
        let theirs = lock(&other, "l", SHORT_LOCK, &sys).err();
        assert_eq!(theirs, Some(Fail::Code("not-owned")));
        assert_eq!(mode(&root.join("x/l")), 0o666);
        lock(&dir, "l", SHORT_LOCK, &sys).unwrap();
        assert_eq!(mode(&root.join("x/l")), 0o600);

        let odd = refuse("unsafe-file");
        assert_eq!(read_strict(&dir, "f", 4), Ok(Some(b"data".to_vec())));
        assert_eq!(read_strict(&dir, "f", 3), odd);
        assert_eq!(read_strict(&other, "f", 4), odd);
        assert_eq!(read_strict(&dir, "none", 4), Ok(None));

        let put = |expected| replace_expected(&dir, "f", "t", b"new", 0o600, expected, 9);
        for expected in [Some(&b"older"[..]), None] {
            assert_eq!(put(expected), refuse("unsafe-file"));
            assert_eq!(std::fs::read(root.join("x/f")).unwrap(), b"data");
        }
        assert_eq!(put(Some(b"data")), Ok(()));
        assert_eq!(std::fs::read(root.join("x/f")).unwrap(), b"new");
        assert_eq!(tree(&root.join("x")), ["f", "l"]);
    }

    #[test]
    fn a_wait_ends_with_a_stop_signal() {
        let sys = Fake::at(0);
        assert_eq!(wait(&sys, Duration::from_secs(3)), Ok(()));
        assert_eq!(sys.mono.get(), Duration::from_secs(1003));
        sys.stop_at.set(Some(Duration::from_secs(1004)));
        assert_eq!(wait(&sys, Duration::from_secs(60)), Err(Fail::Stopped));
        assert_eq!(sys.mono.get(), Duration::from_secs(1004), "within one look");
    }

    #[test]
    fn small_rules() {
        assert_eq!(plain_int("0", 9), Some(0));
        assert_eq!(plain_int("2147483648", 1 << 31), Some(1 << 31));
        for bad in [
            "",
            "00",
            "07",
            "+1",
            "-1",
            " 1",
            "1_0",
            "2147483649",
            "12345678901",
            "x",
        ] {
            assert_eq!(plain_int(bad, 1 << 31), None, "{bad:?}");
        }
        assert!(is_temp_tail(".0123456789abcdef.tmp"));
        for bad in [
            ".0123456789ABCDEF.tmp",
            ".0123.tmp",
            "0123456789abcdef.tmp",
            ".tmp",
        ] {
            assert!(!is_temp_tail(bad), "{bad}");
        }
        // A code a command does not know is os-error; a stop goes on up.
        let r = |f| reply(Err(f), &["busy"]).map(|j| j.text());
        assert_eq!(
            r(Fail::Code("busy")),
            Ok(r#"{"ok":false,"error":"busy"}"#.into())
        );
        assert_eq!(
            r(Fail::Code("x")),
            Ok(r#"{"ok":false,"error":"os-error"}"#.into())
        );
        assert_eq!(r(Fail::Stopped), Err(Fail::Stopped));
    }
}
