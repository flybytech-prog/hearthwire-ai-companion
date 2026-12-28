//! `--omarchy-setup status|add|remove` with one item (keybind, autostart or bar plugin):
//! the Omarchy extras of the hearthwire-hyprland app (1.x core/omarchysetup.py).
//!
//! No network, no credentials. A reply is the status or a fixed code. Files:
//!
//! ```text
//! <config>/hypr/hyprland.lua      the user's; we append and cut BLOCK only
//! <config>/hypr/hearthwire.lua    ours, 0600, the module with the key
//! <config>/hypr/*.hearthwire-backup-<UTC>[.<n>]   0600, our newest 3 of each kind
//! <config>/autostart/hearthwire-hyprland.desktop  ours, 0600
//! <config>/omarchy/plugins/hearthwire-usage/      ours, 0700: the packaged bar plugin
//! <state>/hearthwire/bar/usage.json       the bar file (agentspanel); goes with the bar item
//! <state>/hearthwire/omarchy-setup.json   0600, what we installed (key, sha256 values)
//! <state>/hearthwire/omarchy-setup.lock   0600, empty; its flock serializes setup runs
//! ```
//!
//! - The key is accepted only in its canonical form and reaches the module only through
//!   fixed tokens: no input byte is copied into a file.
//! - Every file is opened below a handle on its folder. A link, a file or folder of someone
//!   else, a folder others may write, an oversized file, or a file of ours the user edited is
//!   `unsafe-file` and nothing changes. A backup comes before any change.
//! - Hyprland reloads on a write, and `hyprctl reload` says `ok` even for a broken module.
//!   So after a change the error lines are compared three times a second apart with those
//!   from before, and the binds must show the change. Otherwise the old bytes come back.
//! - Two reload triggers of ours are never closer than `WRITE_GAP`: Hyprland 0.56 can
//!   deadlock on two reloads in quick succession while a config error is shown.
//! - A run has one deadline, shared by the lock wait and every tool call and wait. When it
//!   passes in the middle of a change, or a stop signal comes, the change is undone; an undo
//!   has its own short limits.
//! - The bar plugin is disabled before its files go: a folder deleted while enabled leaves
//!   an id in Omarchy's shell.json that nothing removes any more. We only ever read that file.
//! - `$OMARCHY_PATH` must be a real folder of root's or the user's that nobody else may
//!   write. Nothing below it is opened or run; tools come from PATH only.
//!
//! The clock, the waits and the tools come in through `base::Sys`, so every deadline case is
//! tested without waiting.

mod bar;
mod keybind;
mod state;

use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use hw_contract::catalog::ProviderId;
use hw_contract::time::Timestamp;
use hw_core::dirops;
use hw_core::storage::{FILE_MODE, Owner, PrivateDir};
use hw_core::tool::{Call, Done, requested};

use crate::agentspanel::STATE_DIR;
use crate::base::{
    self, Env, FOREIGN_WRITE, Fail, LockRule, OS_ERROR, Res, Sys, check_stop, delete,
    hidden_temp_name, is_temp_tail, open_shared, os, read_strict, refuse, replace_expected, sweep,
    unsafe_file,
};
use crate::hash;
use crate::json::J;

use bar::{add_bar, bar_status, remove_bar};
use keybind::{add_keybind, key_conflict, keybind_status, remove_keybind};
use state::{Record, State, read_state};

const ERRORS: [&str; 7] = [
    "not-omarchy",
    "unsafe-file",
    "key-taken",
    "bad-key",
    "config-error-restored",
    "missing-tool",
    "os-error",
];
const UNSAFE: Fail = Fail::Code("unsafe-file");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Item {
    Keybind,
    Autostart,
    Bar,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Operation {
    Status,
    /// The key goes with `Item::Keybind` only; it is checked here (`bad-key`).
    Add(Item, Option<String>),
    Remove(Item),
}

/// Where Omarchy and our packaged plugin are.
#[derive(Debug, Clone)]
pub struct Places {
    /// Without an absolute `$OMARCHY_PATH`.
    pub omarchy: PathBuf,
    pub package: PathBuf,
}

impl Default for Places {
    fn default() -> Self {
        Self {
            omarchy: "/usr/share/omarchy".into(),
            package: "/usr/share/hearthwire-hyprland/omarchy-bar/hearthwire-usage".into(),
        }
    }
}

// --- fixed names and bytes ---------------------------------------------------------------

const HYPR_DIR: &str = "hypr";
const CONFIG_NAME: &str = "hyprland.lua";
const LEGACY_CONFIG_NAME: &str = "hyprland.conf";
const MODULE_NAME: &str = "hearthwire.lua";
const AUTOSTART_DIR: &str = "autostart";
const DESKTOP_NAME: &str = "hearthwire-hyprland.desktop";
const STATE_NAME: &str = "omarchy-setup.json";
const LOCK_NAME: &str = "omarchy-setup.lock";
const DESKTOP: &[u8] = b"[Desktop Entry]\nType=Application\nName=Hearthwire\nExec=/usr/bin/hearthwire-hyprland --background\nIcon=hearthwire\nX-Hearthwire-Managed=true\n";
const PLUGIN_ID: &str = "hearthwire.usage";
const OMARCHY_DIR: &str = "omarchy";
const PLUGINS_DIR: &str = "plugins";
const PLUGIN_DIR: &str = "hearthwire-usage";
const MANIFEST: usize = 0;
const BAR_FILES: [&str; 3] = ["manifest.json", "BarWidget.qml", "BarLogic.js"];
const HYPRCTL: &str = "hyprctl";
const COLLECTOR_PREFIX: &str = "omarchy-agent-usage-";

const MAX_CONFIG: u64 = 1024 * 1024;
const MAX_MODULE: u64 = 64 * 1024;
const MAX_STATE: u64 = 16 * 1024;
const MAX_OUTPUT: usize = 64 * 1024;
const KEEP_BACKUPS: usize = 3;
const MAX_BACKUPS_PER_SECOND: u32 = 100;

const fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

const HYPRCTL_TIMEOUT: Duration = ms(5_000);
const LOCK_WAIT: Duration = ms(20_000);

/// The run's deadline: the app's limit for the call (OmarchySetup.js `timeoutMs`) minus
/// about 5 s, the undo and one gap already started.
fn time_limit(op: &Operation) -> Duration {
    match op {
        Operation::Status => ms(14_000),
        Operation::Add(Item::Bar, _) => ms(64_000),
        Operation::Remove(Item::Bar) => ms(54_000),
        _ => ms(53_000),
    }
}

// --- the run: deadline and tools ---------------------------------------------------------

struct Run<'a> {
    env: &'a Env,
    places: &'a Places,
    sys: &'a dyn Sys,
    /// On `sys.mono()`.
    deadline: Duration,
}

/// How a tool call may end early.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Plain,
    /// A stop signal ends it at once (`Stopped`).
    Stoppable,
    /// An undo: after the deadline too, never interrupted, with its own short limit.
    Undo,
}

impl Run<'_> {
    /// `d`, or what is left of the run; `os-error` once the deadline has passed.
    fn cap(&self, d: Duration) -> Res<Duration> {
        let left = self.deadline.saturating_sub(self.sys.mono());
        if left.is_zero() {
            return Err(OS_ERROR);
        }
        Ok(d.min(left))
    }

    /// A time `d` from now, never past the deadline.
    fn until(&self, d: Duration) -> Duration {
        (self.sys.mono() + d).min(self.deadline)
    }

    fn ended(&self) -> bool {
        self.sys.mono() >= self.deadline
    }

    /// A change that could not finish is never started.
    fn require(&self, d: Duration) -> Res<()> {
        if self.deadline.saturating_sub(self.sys.mono()) < d {
            return Err(OS_ERROR);
        }
        Ok(())
    }

    /// The tool's output after a 0 exit; anything else is `os-error`. `args` are always
    /// fixed words. `omarchy`: the checked path, for Omarchy's own scripts.
    fn tool(
        &self,
        exe: &Path,
        args: &[&str],
        (limit, timeout): (usize, Duration),
        kind: Kind,
        omarchy: Option<&Path>,
    ) -> Res<Vec<u8>> {
        let timeout = if kind == Kind::Undo {
            timeout
        } else {
            self.cap(timeout)?
        };
        if kind == Kind::Stoppable {
            check_stop(self.sys)?;
        }
        let mut vars: Vec<(OsString, OsString)> = self.env.vars.clone();
        if let Some(path) = omarchy {
            vars.retain(|(k, _)| k != "OMARCHY_PATH");
            vars.push(("OMARCHY_PATH".into(), path.into()));
        }
        let done = self.sys.run(Call {
            exe,
            args,
            env: &vars,
            timeout: Some(timeout),
            max_out: limit,
            out: None,
            stop: (kind == Kind::Stoppable).then_some(requested as fn() -> bool),
        });
        match done {
            Done::Exited { code: Some(0), out } => Ok(out),
            Done::Stopped => Err(Fail::Stopped),
            Done::NotStarted => refuse("missing-tool"),
            _ => Err(OS_ERROR),
        }
    }

    fn hyprctl(&self, exe: &Path, args: &[&str], kind: Kind) -> Res<Vec<u8>> {
        self.tool(exe, args, (MAX_OUTPUT, HYPRCTL_TIMEOUT), kind, None)
    }

    /// `<config>/names...`, checked (`open_shared`).
    fn config(&self, names: &[&str]) -> Res<Option<PrivateDir>> {
        open_shared(self.env, &self.env.config()?, names, false)
    }
}

// --- Omarchy and its collectors ----------------------------------------------------------

/// A real folder of root's or the user's that nobody else may write.
fn trusted_folder(path: &Path, owner: Owner) -> Option<dirops::Meta> {
    let m = dirops::lstat(path).ok()??;
    let ours = m.uid == 0 || m.uid == owner.0;
    (m.is_dir() && ours && m.perm() & FOREIGN_WRITE == 0).then_some(m)
}

/// `$OMARCHY_PATH` when absolute, else the packaged place, if it is a trusted folder.
fn omarchy_path(run: &Run<'_>) -> Option<PathBuf> {
    let given = run.env.var("OMARCHY_PATH").and_then(|v| v.to_str());
    let path = match given {
        Some(v) if v.starts_with('/') => {
            let v = v.trim_end_matches('/');
            let normal = |part: &str| !matches!(part, "" | "." | "..");
            if !v.starts_with('/') || !v[1..].split('/').all(normal) {
                return None;
            }
            PathBuf::from(v)
        }
        _ => run.places.omarchy.clone(),
    };
    trusted_folder(&path, run.env.owner)?;
    Some(path)
}

/// The providers Omarchy has a usage collector for: on PATH, or an executable file in
/// `<omarchy>/bin`, which is looked at and never opened.
fn collectors(run: &Run<'_>, omarchy: Option<&Path>) -> Vec<&'static str> {
    let has = |id: &&ProviderId| {
        let short = match id {
            ProviderId::Antigravity => "agy",
            id => id.as_str(),
        };
        let name = format!("{COLLECTOR_PREFIX}{short}");
        run.env.which(&name).is_ok()
            || omarchy
                .and_then(|o| dirops::stat(&o.join("bin").join(&name)).ok())
                .is_some_and(|m| m.is_file() && m.perm() & 0o111 != 0)
    };
    ProviderId::ALL
        .iter()
        .filter(has)
        .map(|id| id.as_str())
        .collect()
}

/// `lua` when hyprland.lua is there, whatever it is; `conf` with only hyprland.conf.
fn hyprland_kind(run: &Run<'_>) -> Res<&'static str> {
    let folder = run.env.config()?.join(HYPR_DIR);
    let there = |name: &str| matches!(dirops::lstat(&folder.join(name)), Ok(Some(_)));
    Ok(if there(CONFIG_NAME) {
        "lua"
    } else if there(LEGACY_CONFIG_NAME) {
        "conf"
    } else {
        "none"
    })
}

// --- small file steps --------------------------------------------------------------------

fn sha(data: &[u8]) -> String {
    hash::hex(&hash::digest(data))
}

/// `.<name>.hearthwire-<16 hex>.tmp`: the temporary of a file of the user's folders.
fn setup_temp(name: &str) -> Res<String> {
    hidden_temp_name(name).map(|t| {
        let tail = t.len() - ".0123456789abcdef.tmp".len();
        format!("{}.hearthwire-{}", &t[..tail], &t[tail + 1..])
    })
}

/// A temporary a killed run left in one of our folders.
fn is_setup_temporary(name: &str) -> bool {
    let Some(rest) = name.strip_prefix('.') else {
        return false;
    };
    let names = [CONFIG_NAME, MODULE_NAME, DESKTOP_NAME];
    let ours = |n: &str| {
        rest.strip_prefix(n)
            .and_then(|r| r.strip_prefix(".hearthwire-"))
            .is_some_and(|r| is_temp_tail(&format!(".{r}")))
    };
    names.into_iter().chain(BAR_FILES).any(ours)
        || rest.strip_prefix(STATE_NAME).is_some_and(is_temp_tail)
}

fn swap(dir: &PrivateDir, name: &str, data: &[u8], mode: u32, expected: Option<&[u8]>) -> Res<()> {
    let temporary = setup_temp(name)?;
    replace_expected(dir, name, &temporary, data, mode, expected, MAX_CONFIG)
}

/// A new file with all of `data` or nothing: a temporary, then a hard link, which never
/// replaces a file.
fn create_exclusive(dir: &PrivateDir, name: &str, data: &[u8]) -> Res<()> {
    let temporary = setup_temp(name)?;
    os(dir.create_at(&temporary, data, FILE_MODE))?;
    let linked = dir.link_at(&temporary, name).and_then(|()| dir.sync());
    let _ = dir.unlink_at(&temporary);
    match linked {
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Err(UNSAFE),
        r => os(r),
    }
}

/// Backups of `name`, ours and regular: ((stamp, number), entry), oldest first.
fn backups(dir: &PrivateDir, name: &str) -> Res<Vec<((String, u32), String)>> {
    let order = |entry: &str| {
        let rest = entry
            .strip_prefix(name)?
            .strip_prefix(".hearthwire-backup-")?;
        let (stamp, n) = rest
            .split_once('.')
            .map_or((rest, None), |(s, n)| (s, Some(n)));
        let digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
        let b = stamp.as_bytes();
        let stamped = b.len() == 16
            && b[8] == b'T'
            && b[15] == b'Z'
            && digits(&stamp[..8])
            && digits(&stamp[9..15]);
        let number = match n {
            None => 0,
            Some(n) if matches!(n.len(), 1 | 2) && digits(n) && !n.starts_with('0') => {
                n.parse().ok()?
            }
            Some(_) => return None,
        };
        stamped.then(|| (stamp.to_owned(), number))
    };
    let mut out = Vec::new();
    for e in os(dir.entries())? {
        let Some(entry) = e.name.to_str() else {
            continue;
        };
        if let Some(o) = order(entry)
            && let Ok(Some(m)) = dir.stat_at(entry)
            && m.is_file()
            && m.uid == dir.owner().0
        {
            out.push((o, entry.to_owned()));
        }
    }
    out.sort();
    Ok(out)
}

/// `<name>.hearthwire-backup-<UTC>`, 0600, a new file; a later one in the same second is
/// numbered after the highest there. Then only our newest three stay.
fn backup(run: &Run<'_>, dir: &PrivateDir, name: &str, data: &[u8]) -> Res<()> {
    let now = Timestamp::from_unix(run.sys.unix(), 0).ok_or(OS_ERROR)?;
    let stamp = now.to_iso_z().replace(['-', ':'], "");
    let same = |((s, n), _): &((String, u32), String)| (*s == stamp).then_some(*n + 1);
    let number = backups(dir, name)?
        .iter()
        .filter_map(same)
        .max()
        .unwrap_or(0);
    if number >= MAX_BACKUPS_PER_SECOND {
        return Err(OS_ERROR);
    }
    let mut entry = format!("{name}.hearthwire-backup-{stamp}");
    if number > 0 {
        entry = format!("{entry}.{number}");
    }
    os(dir.create_at(&entry, data, FILE_MODE))?;
    let all = backups(dir, name)?;
    for (_, old) in &all[..all.len().saturating_sub(KEEP_BACKUPS)] {
        let _ = dir.unlink_at(old);
    }
    Ok(())
}

// --- the autostart item ------------------------------------------------------------------

fn add_autostart(run: &Run<'_>, record: &mut Record) -> Res<()> {
    let config = run.env.config()?;
    let dir = open_shared(run.env, &config, &[AUTOSTART_DIR], true)?.ok_or(OS_ERROR)?;
    match read_strict(&dir, DESKTOP_NAME, MAX_MODULE)? {
        None => create_exclusive(&dir, DESKTOP_NAME, DESKTOP)?,
        Some(current) if current == DESKTOP => {}
        // The file the state names (an older Hearthwire's, unedited) is ours too.
        Some(current) if record.state.autostart.as_deref() == Some(&sha(&current)) => {
            swap(&dir, DESKTOP_NAME, DESKTOP, FILE_MODE, Some(&current))?;
        }
        Some(_) => return Err(UNSAFE),
    }
    record.save(|s| s.autostart = Some(sha(DESKTOP)))
}

/// The desktop file, with its folder.
fn autostart_file(run: &Run<'_>) -> Res<Option<(PrivateDir, Vec<u8>)>> {
    let Some(dir) = run.config(&[AUTOSTART_DIR])? else {
        return Ok(None);
    };
    let data = read_strict(&dir, DESKTOP_NAME, MAX_MODULE)?;
    Ok(data.map(|d| (dir, d)))
}

fn remove_autostart(run: &Run<'_>, record: &mut Record) -> Res<()> {
    if let Some((dir, current)) = autostart_file(run)? {
        if record.state.autostart.as_deref() != Some(&sha(&current)) {
            return Err(UNSAFE);
        }
        delete(&dir, DESKTOP_NAME)?;
        os(dir.sync())?;
    }
    record.save(|s| s.autostart = None)
}

fn autostart_status(run: &Run<'_>, state: &State) -> bool {
    let file = autostart_file(run).ok().flatten();
    file.is_some_and(|(_, data)| state.autostart.as_deref() == Some(&sha(&data)))
}

// --- operations --------------------------------------------------------------------------

fn status(run: &Run<'_>) -> Res<J> {
    let omarchy = omarchy_path(run);
    let state = read_state(run.env);
    let key = keybind_status(run, &state);
    let (bar, outdated, orphan) = bar_status(run, &state);
    let bool_or_null = |b: Option<bool>| J::opt(b.map(J::Bool));
    Ok(J::obj([
        ("ok", J::Bool(true)),
        ("omarchy", J::Bool(omarchy.is_some())),
        ("hyprland", J::str(hyprland_kind(run)?)),
        ("keybind", J::Bool(key.is_some())),
        ("key", J::opt(key.map(|k| J::str(k.canonical())))),
        (
            "keyConflict",
            bool_or_null(key.and_then(|k| key_conflict(run, k))),
        ),
        ("autostart", J::Bool(autostart_status(run, &state))),
        ("bar", bool_or_null(bar)),
        ("barOutdated", J::Bool(outdated)),
        ("barOrphan", J::Bool(orphan)),
        ("collectors", J::strs(collectors(run, omarchy.as_deref()))),
    ]))
}

/// One add or remove under the setup lock.
fn change(run: &Run<'_>, op: &Operation) -> Res<()> {
    let dir = run.env.open(&run.env.state()?, &[STATE_DIR], true);
    let dir = dir.map_err(unsafe_file)?.ok_or(OS_ERROR)?;
    let rule = LockRule {
        wait: run.cap(LOCK_WAIT)?,
        poll: ms(50),
        tighten: false,
        stoppable: true,
    };
    let _held = base::lock(&dir, LOCK_NAME, rule, run.sys).map_err(|f| match f {
        Fail::Code("busy") => OS_ERROR,
        Fail::Code(_) => UNSAFE,
        Fail::Stopped => f,
    })?;
    sweep(&dir, is_setup_temporary);
    let state = State::parse(&read_strict(&dir, STATE_NAME, MAX_STATE)?.unwrap_or_default());
    let mut record = Record { dir, state };
    let folders: [&[&str]; 3] = [
        &[HYPR_DIR],
        &[AUTOSTART_DIR],
        &[OMARCHY_DIR, PLUGINS_DIR, PLUGIN_DIR],
    ];
    for names in folders {
        // One that is unsafe is refused below, by the item that needs it.
        if let Ok(Some(d)) = run.config(names) {
            sweep(&d, is_setup_temporary);
        }
    }
    match op {
        Operation::Status => Ok(()),
        Operation::Add(Item::Keybind, key) => add_keybind(run, &mut record, key.as_deref()),
        Operation::Add(Item::Autostart, _) => add_autostart(run, &mut record),
        Operation::Add(Item::Bar, _) => add_bar(run, &mut record),
        Operation::Remove(Item::Keybind) => remove_keybind(run, &mut record),
        Operation::Remove(Item::Autostart) => remove_autostart(run, &mut record),
        Operation::Remove(Item::Bar) => remove_bar(run, &mut record),
    }
}

/// `--omarchy-setup`: the status, after the change if one was asked for. Replies hold fixed
/// words, booleans and the canonical key only; never a path or a file's bytes.
pub fn run(op: &Operation, env: &Env, places: &Places, sys: &dyn Sys) -> Res<J> {
    let run = Run {
        env,
        places,
        sys,
        deadline: sys.mono() + time_limit(op),
    };
    let done = || {
        if *op != Operation::Status {
            change(&run, op)?;
        }
        status(&run)
    };
    base::reply(done(), &ERRORS)
}

#[cfg(test)]
#[path = "../omarchysetup_tests.rs"]
mod tests;
