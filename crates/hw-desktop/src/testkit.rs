//! Test helpers: a scratch folder, an environment, a system with its own clock.
//!
//! No test of this binary may start a process: a forked child holds every open lock file
//! until its exec, and under the fake clock a lock wait ends at once. Tests that need a
//! FIFO (`mkfifo`) are in tests/special_files.rs.
use std::cell::{Cell, RefCell};
use std::ffi::OsString;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use hw_core::storage::Owner;
use hw_core::tool::{Call, Done};

use crate::base::{Env, Sys};

/// A new empty folder (0700).
pub fn scratch(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("hw-desktop-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    chmod(&d, 0o700);
    std::fs::canonicalize(d).unwrap()
}

pub fn chmod(p: &Path, mode: u32) {
    std::fs::set_permissions(p, std::fs::Permissions::from_mode(mode)).unwrap();
}

pub fn mode(p: &Path) -> u32 {
    std::fs::symlink_metadata(p).unwrap().permissions().mode() & 0o7777
}

/// Writes a file, its folders made as needed.
pub fn write(p: &Path, data: &[u8]) {
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, data).unwrap();
}

pub fn env_of(vars: &[(&str, &str)]) -> Env {
    Env::new(
        vars.iter()
            .map(|(k, v)| (OsString::from(k), OsString::from(v))),
        Owner::current(),
    )
}

/// A home with the four XDG folders below `root`, plus `more`.
pub fn home_env(root: &Path, more: &[(&str, &str)]) -> Env {
    let s = |n: &str| root.join(n).display().to_string();
    for n in ["home", "data", "config", "state"] {
        std::fs::create_dir_all(root.join(n)).unwrap();
    }
    let (h, d, c, st) = (s("home"), s("data"), s("config"), s("state"));
    let mut v = vec![
        ("HOME", h.as_str()),
        ("XDG_DATA_HOME", d.as_str()),
        ("XDG_CONFIG_HOME", c.as_str()),
        ("XDG_STATE_HOME", st.as_str()),
    ];
    v.extend_from_slice(more);
    env_of(&v)
}

/// The same environment as another user would have it (their uid owns nothing here).
pub fn as_stranger(env: &Env) -> Env {
    Env::new(env.vars.iter().cloned(), Owner(Owner::current().0 + 1))
}

/// Every path below `root`, sorted.
pub fn tree(root: &Path) -> Vec<String> {
    fn go(d: &Path, root: &Path, out: &mut Vec<String>) {
        for e in std::fs::read_dir(d).unwrap().flatten() {
            let p = e.path();
            out.push(p.strip_prefix(root).unwrap().display().to_string());
            if e.file_type().unwrap().is_dir() {
                go(&p, root, out);
            }
        }
    }
    let mut out = Vec::new();
    go(root, root, &mut out);
    out.sort();
    out
}

type Tool<'a> = Box<dyn Fn(&Fake<'a>, &Call<'_>) -> Done + 'a>;
type Hook<'a> = Box<dyn Fn(&Fake<'a>) + 'a>;

/// A system whose clock moves only when something waits; no test sleeps.
pub struct Fake<'a> {
    pub unix: Cell<i64>,
    pub mono: Cell<Duration>,
    /// The clock at which a stop signal comes.
    pub stop_at: Cell<Option<Duration>>,
    pub slept: RefCell<Vec<Duration>>,
    tool: Tool<'a>,
    hook: Option<Hook<'a>>,
}

impl<'a> Fake<'a> {
    pub fn at(unix: i64) -> Self {
        Self::with_tools(unix, |_, _| Done::NotStarted)
    }

    pub fn with_tools(unix: i64, tool: impl Fn(&Fake<'a>, &Call<'_>) -> Done + 'a) -> Self {
        Self {
            unix: Cell::new(unix),
            mono: Cell::new(Duration::from_secs(1000)),
            stop_at: Cell::new(None),
            slept: RefCell::new(Vec::new()),
            tool: Box::new(tool),
            hook: None,
        }
    }

    /// `hook` runs whenever the code asks for the time, waits, looks for a stop signal or
    /// runs a tool: it can look at the files and move the clock at an exact step.
    pub fn watched(mut self, hook: impl Fn(&Fake<'a>) + 'a) -> Self {
        self.hook = Some(Box::new(hook));
        self
    }

    fn look(&self) {
        if let Some(hook) = &self.hook {
            hook(self);
        }
    }

    pub fn pass(&self, d: Duration) {
        self.mono.set(self.mono.get() + d);
    }
}

impl Sys for Fake<'_> {
    fn unix(&self) -> i64 {
        self.unix.get()
    }
    fn mono(&self) -> Duration {
        self.look();
        self.mono.get()
    }
    fn sleep(&self, d: Duration) {
        self.look();
        self.slept.borrow_mut().push(d);
        self.pass(d);
    }
    fn stopped(&self) -> bool {
        self.look();
        self.stop_at.get().is_some_and(|t| self.mono.get() >= t)
    }
    fn run(&self, call: Call<'_>) -> Done {
        self.look();
        (self.tool)(self, &call)
    }
}
