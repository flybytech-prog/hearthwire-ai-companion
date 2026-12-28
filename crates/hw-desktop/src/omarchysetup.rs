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

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use hw_contract::catalog::ProviderId;
use hw_contract::time::Timestamp;
use hw_core::dirops::{self, How};
use hw_core::storage::{FILE_MODE, Owner, PrivateDir};
use hw_core::tool::{Call, Done, requested};

use crate::agentspanel::{BAR_DIR, BAR_FILE, STATE_DIR, is_bar_temporary};
use crate::base::{
    self, Env, FOREIGN_WRITE, Fail, LockRule, OS_ERROR, Res, Sys, check_stop, delete,
    hidden_temp_name, is_temp_tail, open_shared, open_strict, os, read_strict, refuse, replace,
    replace_expected, sweep, unsafe_file, wait,
};
use crate::hash;
use crate::json::{J, Repeats, parse};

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

// --- the key -----------------------------------------------------------------------------

/// An unusual combination, so a clash is unlikely. A clash of this key only warns (status
/// `keyConflict`); any other key that clashes is refused.
const DEFAULT_KEY: &str = "SUPER+CTRL+ALT+U";
/// In canonical order, with Hyprland's modifier bits.
const MODIFIERS: [(&str, i64); 4] = [("SUPER", 64), ("CTRL", 4), ("ALT", 8), ("SHIFT", 1)];
const KEYS: [&str; 48] = [
    "A", "B", "C", "D", "E", "F", "G", "H", "I", "J", "K", "L", "M", "N", "O", "P", "Q", "R", "S",
    "T", "U", "V", "W", "X", "Y", "Z", "0", "1", "2", "3", "4", "5", "6", "7", "8", "9", "F1",
    "F2", "F3", "F4", "F5", "F6", "F7", "F8", "F9", "F10", "F11", "F12",
];

/// A valid key: only fixed tokens, never the input's bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Key {
    mask: i64,
    name: &'static str,
}

impl Key {
    /// The canonical form only: `(SUPER+)?(CTRL+)?(ALT+)?(SHIFT+)?` and `A-Z`, `0-9` or
    /// `F1-F12`, with at least one of SUPER, CTRL and ALT; CTRL with ALT never on F1-F12
    /// (the console switch).
    fn parse(text: &str) -> Option<Self> {
        let mut rest = text;
        let mut mask = 0;
        for (name, bit) in MODIFIERS {
            if let Some(r) = rest.strip_prefix(name).and_then(|r| r.strip_prefix('+')) {
                rest = r;
                mask |= bit;
            }
        }
        let name = KEYS.into_iter().find(|k| *k == rest)?;
        let main = mask & (64 | 4 | 8) != 0;
        let console = mask & (4 | 8) == (4 | 8) && name.len() > 1;
        (main && !console).then_some(Self { mask, name })
    }

    fn joined(self, with: &str) -> String {
        let held = MODIFIERS
            .into_iter()
            .filter(|(_, bit)| self.mask & bit != 0);
        let mut parts: Vec<&str> = held.map(|(n, _)| n).collect();
        parts.push(self.name);
        parts.join(with)
    }

    fn canonical(self) -> String {
        self.joined("+")
    }

    fn is_digit(self) -> bool {
        self.name.as_bytes()[0].is_ascii_digit()
    }

    /// Our module for this key.
    fn module(self) -> Vec<u8> {
        let lua = self.joined(" + ");
        format!(
            concat!(
                "{header}",
                "hl.bind(\"{lua}\", hl.dsp.exec_cmd(\"/usr/bin/hearthwire-hyprland --toggle\"), ",
                "{{ description = \"Hearthwire\" }})\n",
                "hl.window_rule({{ name = \"hearthwire-hyprland\", match = {{ class = \"hearthwire-hyprland\" }}, ",
                "float = true, center = true }})\n",
                "hl.window_rule({{ name = \"hearthwire-askpass\", match = {{ class = \"hearthwire-askpass\" }}, ",
                "float = true, center = true }})\n",
            ),
            header = MODULE_HEADER,
            lua = lua,
        )
        .into_bytes()
    }

    /// The key when `module` is exactly what `module()` makes for it.
    fn of_module(module: &[u8]) -> Option<Self> {
        let text = std::str::from_utf8(module).ok()?;
        let rest = text
            .strip_prefix(MODULE_HEADER)?
            .strip_prefix("hl.bind(\"")?;
        let key = Self::parse(&rest.split_once('"')?.0.replace(" + ", "+"))?;
        (key.module() == module).then_some(key)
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
/// Our module's first line: a hearthwire.lua that starts with it is ours, also once edited.
const MODULE_HEADER: &str =
    "-- Managed by Hearthwire; `hearthwire --omarchy-setup remove --keybind` deletes it.\n";
const BLOCK: &[u8] = b"\n-- >>> hearthwire (remove: hearthwire --omarchy-setup remove --keybind) >>>\nrequire(\"hypr.hearthwire\")\n-- <<< hearthwire <<<\n";
/// A marker line without the whole block is an edited block: never guessed at.
const MARKERS: [&[u8]; 2] = [b"-- >>> hearthwire", b"-- <<< hearthwire"];
const DESKTOP: &[u8] = b"[Desktop Entry]\nType=Application\nName=Hearthwire\nExec=/usr/bin/hearthwire-hyprland --background\nIcon=hearthwire\nX-Hearthwire-Managed=true\n";
const PLUGIN_ID: &str = "hearthwire.usage";
const OMARCHY_DIR: &str = "omarchy";
const PLUGINS_DIR: &str = "plugins";
const PLUGIN_DIR: &str = "hearthwire-usage";
const SHELL_CONFIG: &str = "shell.json";
const MANIFEST: usize = 0;
const BAR_FILES: [&str; 3] = ["manifest.json", "BarWidget.qml", "BarLogic.js"];
/// Omarchy's registry watches the folder: the manifest comes last, and goes first.
const BAR_WRITE_ORDER: [usize; 3] = [1, 2, MANIFEST];
const HYPRCTL: &str = "hyprctl";
const MENU_TOOL: &str = "omarchy-menu-keybindings";
const OMARCHY_TOOL: &str = "omarchy";
const CATALOG_TOOL: &str = "omarchy-plugin-catalog";
const SHELL_TOOL: &str = "omarchy-shell";
const AUTORELOAD_OPTION: &str = "misc:disable_autoreload";
const COLLECTOR_PREFIX: &str = "omarchy-agent-usage-";

const MAX_CONFIG: u64 = 1024 * 1024;
const MAX_MODULE: u64 = 64 * 1024;
const MAX_STATE: u64 = 16 * 1024;
const MAX_PLUGIN_FILE: u64 = 64 * 1024;
const MAX_OUTPUT: usize = 64 * 1024;
const MAX_BINDS: usize = 1024 * 1024;
const MAX_CATALOG: usize = 1024 * 1024;
const MAX_MENU: usize = 256 * 1024;
const KEEP_BACKUPS: usize = 3;
const MAX_BACKUPS_PER_SECOND: u32 = 100;

const fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

const HYPRCTL_TIMEOUT: Duration = ms(5_000);
const MENU_TIMEOUT: Duration = ms(15_000);
const OMARCHY_TIMEOUT: Duration = ms(15_000);
/// Before each look at the error lines after a change.
const CHECK_DELAYS: [Duration; 3] = [ms(1_000); 3];
/// Between two reload triggers of ours.
const WRITE_GAP: Duration = ms(1_000);
/// The reload at the end of a keybind undo: with three spaced writes it ends within the
/// app's 6 s after SIGTERM.
const UNDO_RELOAD_TIMEOUT: Duration = ms(1_000);
/// The undo's `omarchy plugin disable`.
const UNDO_TIMEOUT: Duration = ms(4_000);
const LOCK_WAIT: Duration = ms(20_000);
/// A new plugin folder is picked up in about 5 s; the catalog is polled this long, twice at
/// most.
const BAR_WAIT: Duration = ms(10_000);
const BAR_POLL: Duration = ms(500);
/// A keybind change starts writing only with this much left: our writes and the looks take
/// about 5 s.
const CHANGE_MINIMUM: Duration = ms(8_000);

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

fn count(data: &[u8], what: &[u8]) -> usize {
    let mut n = 0;
    let mut rest = data;
    while let Some(i) = find(rest, what) {
        n += 1;
        rest = &rest[i + what.len()..];
    }
    n
}

fn find(data: &[u8], what: &[u8]) -> Option<usize> {
    data.windows(what.len()).position(|w| w == what)
}

/// `config` without its first BLOCK.
fn without_block(config: &[u8]) -> Vec<u8> {
    match find(config, BLOCK) {
        Some(i) => [&config[..i], &config[i + BLOCK.len()..]].concat(),
        None => config.to_vec(),
    }
}

fn has_marker(config: &[u8]) -> bool {
    MARKERS.iter().any(|m| find(config, m).is_some())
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

// --- the state file ----------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
struct Keybind {
    key: String,
    sha: String,
}

/// The bar plugin's files we wrote: the sha256 per file, in `BAR_FILES` order.
type Hashes = [Option<String>; 3];

#[derive(Debug, Clone, PartialEq, Eq)]
enum Bar {
    Installed(Hashes),
    /// A cleanup left to do: what may still be on disk, so a later run knows those bytes as
    /// ours, also after a package upgrade. `enabled` is `Some(false)`, or `None` when nobody
    /// can tell.
    Cleanup(Hashes, Option<bool>),
}

impl Bar {
    fn hashes(&self) -> &Hashes {
        match self {
            Self::Installed(h) | Self::Cleanup(h, _) => h,
        }
    }
}

/// What the state file says we installed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct State {
    keybind: Option<Keybind>,
    autostart: Option<String>,
    bar: Option<Bar>,
}

fn sha_text(v: Option<&J>) -> Option<String> {
    let s = v?.as_str()?;
    (s.len() == 64 && base::is_hex(s)).then(|| s.to_owned())
}

fn parse_bar(v: &J) -> Option<Bar> {
    if v.get("pluginId").and_then(J::as_str) != Some(PLUGIN_ID) {
        return None;
    }
    let pending = v.has_exactly(&["pluginId", "files", "enabled", "pending"]);
    if !pending && !v.has_exactly(&["pluginId", "files"]) {
        return None;
    }
    let mut hashes = Hashes::default();
    let files = v.get("files")?.as_obj()?;
    for (name, value) in files {
        let i = BAR_FILES.iter().position(|n| n == name)?;
        hashes[i] = Some(sha_text(Some(value))?);
    }
    if !pending {
        return hashes
            .iter()
            .all(Option::is_some)
            .then_some(Bar::Installed(hashes));
    }
    let enabled = match v.get("enabled")? {
        J::Bool(false) => Some(false),
        J::Null => None,
        _ => return None,
    };
    let cleanup = v.get("pending").and_then(J::as_str) == Some("cleanup");
    cleanup.then_some(Bar::Cleanup(hashes, enabled))
}

impl State {
    /// Anything odd reads as nothing installed.
    fn parse(data: &[u8]) -> Self {
        let Some(v) = parse(data, 4, Repeats::LastWins) else {
            return Self::default();
        };
        if v.get("format").and_then(J::as_str) != Some("hearthwire-omarchy-setup")
            || v.get("version") != Some(&J::Int(1))
        {
            return Self::default();
        }
        let keybind = v.get("keybind").and_then(|k| {
            let key = Key::parse(k.get("key")?.as_str()?)?.canonical();
            let sha = sha_text(k.get("sha256"))?;
            k.has_exactly(&["key", "sha256"])
                .then_some(Keybind { key, sha })
        });
        let autostart = v.get("autostart").and_then(|a| {
            let sha = sha_text(a.get("sha256"))?;
            a.has_exactly(&["sha256"]).then_some(sha)
        });
        Self {
            keybind,
            autostart,
            bar: v.get("bar").and_then(parse_bar),
        }
    }

    fn text(&self) -> String {
        let bar = |b: &Bar| {
            let files = BAR_FILES.into_iter().zip(b.hashes());
            let files = files.filter_map(|(n, h)| h.as_ref().map(|h| (n, J::str(h))));
            let mut o = vec![("pluginId", J::str(PLUGIN_ID)), ("files", J::obj(files))];
            if let Bar::Cleanup(_, enabled) = b {
                o.push(("enabled", J::opt(enabled.map(J::Bool))));
                o.push(("pending", J::str("cleanup")));
            }
            J::obj(o)
        };
        let keybind = |k: &Keybind| J::obj([("key", J::str(&k.key)), ("sha256", J::str(&k.sha))]);
        J::obj([
            ("format", J::str("hearthwire-omarchy-setup")),
            ("version", J::Int(1)),
            ("keybind", J::opt(self.keybind.as_ref().map(keybind))),
            (
                "autostart",
                J::opt(
                    self.autostart
                        .as_ref()
                        .map(|s| J::obj([("sha256", J::str(s))])),
                ),
            ),
            ("bar", J::opt(self.bar.as_ref().map(bar))),
        ])
        .ascii()
    }
}

/// The state while a change runs: the folder (locked) and what is recorded.
struct Record {
    dir: PrivateDir,
    state: State,
}

impl Record {
    /// Writes the state with `change` applied; the state in memory moves only then.
    fn save(&mut self, change: impl FnOnce(&mut State)) -> Res<()> {
        let mut new = self.state.clone();
        change(&mut new);
        if new != self.state {
            let temporary = hidden_temp_name(STATE_NAME)?;
            replace(&self.dir, STATE_NAME, &temporary, new.text().as_bytes())?;
            self.state = new;
        }
        Ok(())
    }
}

/// The state for `status`: nothing is made; anything unreadable is "nothing installed".
fn read_state(env: &Env) -> State {
    let read = || {
        let dir = env.open(&env.state()?, &[STATE_DIR], false)?;
        let data = dir.map(|d| read_strict(&d, STATE_NAME, MAX_STATE));
        data.transpose()
    };
    let data = read().ok().flatten().flatten();
    State::parse(&data.unwrap_or_default())
}

// --- hyprctl -----------------------------------------------------------------------------

/// A bind as `hyprctl binds -j` or the menu lists it.
#[derive(Debug, PartialEq, Eq)]
struct Bind {
    /// Modifiers and key name in lower case; `None` for one listed without them (Lua
    /// functions, key codes): it is at no key.
    at: Option<(i64, String)>,
    ours: bool,
}

const OUR_DESCRIPTION: &str = "Hearthwire";

/// `hyprctl binds -j`; anything but a list is `os-error`. An entry without a key name or a
/// whole-number modmask is at no key, but one of ours is still ours (1.x `_our_bind`).
fn binds(run: &Run<'_>, tool: &Path, kind: Kind) -> Res<Vec<Bind>> {
    let limits = (MAX_BINDS, HYPRCTL_TIMEOUT);
    let out = run.tool(tool, &["binds", "-j"], limits, kind, None)?;
    let list = parse(&out, 8, Repeats::LastWins).ok_or(OS_ERROR)?;
    let at = |b: &J| {
        let key = b.get("key")?.as_str()?.to_lowercase();
        Some((b.get("modmask")?.as_int()?, key)).filter(|(_, key)| !key.is_empty())
    };
    let one = |b: &J| Bind {
        at: at(b),
        ours: b.get("description").and_then(J::as_str) == Some(OUR_DESCRIPTION),
    };
    Ok(list.as_arr().ok_or(OS_ERROR)?.iter().map(one).collect())
}

/// The binds Omarchy's own keybinding menu prints: it lists the Lua binds, which hyprctl
/// shows without a key. Missing, failing or not Omarchy: none (the other checks count).
fn menu_binds(run: &Run<'_>) -> Vec<Bind> {
    let read = || {
        let omarchy = omarchy_path(run)?;
        let tool = run.env.which(MENU_TOOL).ok()?;
        let limits = (MAX_MENU, MENU_TIMEOUT);
        let out = run.tool(&tool, &["--print"], limits, Kind::Plain, Some(&omarchy));
        String::from_utf8(out.ok()?).ok()
    };
    let text = read().unwrap_or_default();
    text.lines().filter_map(menu_line).collect()
}

/// `SUPER SHIFT + Y   → YouTube` (Omarchy 4.6), `SUPER + K    Keybindings` (older).
fn menu_line(line: &str) -> Option<Bind> {
    let line = line.trim();
    let word = |c: char| c.is_alphanumeric() || c == '_' || c == '+';
    let arrow = || {
        let i = line.find(|c: char| !word(c) && !c.is_whitespace())?;
        let head = line[..i].trim_end();
        let text = ["->", "\u{2192}", "=>"]
            .iter()
            .find_map(|a| line[i..].strip_prefix(a))?;
        let single = |part: &str| !part.is_empty() && part.chars().all(word);
        head.split(' ').all(single).then_some((head, text))
    };
    let gap = || {
        let i = line.find('\t').into_iter().chain(line.find("  ")).min()?;
        Some((&line[..i], &line[i..]))
    };
    let (keys, text) = arrow().or_else(gap).unwrap_or((line, ""));
    let mut names = Vec::new();
    for chunk in keys.split('+') {
        let before = names.len();
        names.extend(chunk.split_whitespace());
        if names.len() == before {
            return None; // Nothing between two `+`.
        }
    }
    let plain =
        |n: &&str| n.len() <= 32 && n.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
    if !names.iter().all(plain) {
        return None;
    }
    let key = names.pop()?;
    let mut mask = 0;
    for name in names {
        let bit = MODIFIERS
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))?
            .1;
        if mask & bit != 0 {
            return None;
        }
        mask |= bit;
    }
    Some(Bind {
        at: Some((mask, key.to_lowercase())),
        ours: text.trim() == OUR_DESCRIPTION,
    })
}

fn is_at(b: &Bind, key: Key) -> bool {
    b.at.as_ref()
        .is_some_and(|(mask, name)| *mask == key.mask && *name == key.name.to_lowercase())
}

/// Whether `binds` hold `key`; with `installed`, one bind of ours at it does not count.
fn clash(binds: &[Bind], key: Key, installed: bool) -> bool {
    let mut own = installed;
    binds.iter().filter(|b| is_at(b, key)).any(|b| {
        let skip = own && b.ours;
        own = own && !skip;
        !skip
    })
}

/// SUPER with a digit always counts as taken: Omarchy's workspace keys are Lua binds.
fn taken(binds: &[Bind], menu: &[Bind], key: Key, installed: bool) -> bool {
    (key.mask & 64 != 0 && key.is_digit())
        || clash(binds, key, installed)
        || clash(menu, key, installed)
}

/// Whether Hyprland shows our bind at `key` (`None`: anywhere, also at no key).
fn our_bind(binds: &[Bind], key: Option<Key>) -> bool {
    binds
        .iter()
        .any(|b| b.ours && key.is_none_or(|k| is_at(b, k)))
}

/// `hyprctl configerrors`: how often each non-empty line is there.
type Lines = BTreeMap<String, usize>;

fn error_lines(run: &Run<'_>, tool: &Path, kind: Kind) -> Res<Lines> {
    let out = run.hyprctl(tool, &["configerrors"], kind)?;
    let mut lines = Lines::new();
    for line in String::from_utf8_lossy(&out).lines().map(str::trim) {
        if !line.is_empty() {
            *lines.entry(line.to_owned()).or_default() += 1;
        }
    }
    Ok(lines)
}

/// Whether Hyprland reloads by itself when a config file changes. Anything unclear is "no":
/// we then reload ourselves. Taken for on while it is off, our change would never be loaded
/// and the check would pass without testing it.
fn autoreload(run: &Run<'_>, tool: &Path) -> Res<bool> {
    let args = ["getoption", AUTORELOAD_OPTION, "-j"];
    let out = match run.hyprctl(tool, &args, Kind::Stoppable) {
        Ok(out) => out,
        Err(Fail::Stopped) => return Err(Fail::Stopped),
        Err(Fail::Code(_)) => return Ok(false),
    };
    let reply = parse(&out, 4, Repeats::LastWins).unwrap_or(J::Null);
    if reply.get("option").and_then(J::as_str) != Some(AUTORELOAD_OPTION) {
        return Ok(false);
    }
    // 0.56 says `bool`, older ones `int`.
    let value = reply.get("bool").or_else(|| reply.get("int"));
    Ok(matches!(value, Some(J::Bool(false) | J::Int(0))))
}

/// Every config reload a change of ours causes: a write of hyprland.lua or of our module
/// (Hyprland reloads by itself), or `hyprctl reload` when that is off.
struct Reloads<'a> {
    run: &'a Run<'a>,
    tool: Option<PathBuf>,
    auto: bool,
    last: Option<Duration>,
}

impl<'a> Reloads<'a> {
    /// Asks for auto-reload once, before the first write: Hyprland is idle then.
    fn new(run: &'a Run<'a>, tool: Option<PathBuf>) -> Res<Self> {
        let auto = match &tool {
            Some(t) => autoreload(run, t)?,
            None => false,
        };
        Ok(Self {
            run,
            tool,
            auto,
            last: None,
        })
    }

    /// `WRITE_GAP` after the last trigger. Never cut by a stop signal: it is acted on at the
    /// next wait point, not between two writes that belong together.
    fn space(&self) {
        if let Some(last) = self.last {
            let left = (last + WRITE_GAP).saturating_sub(self.run.sys.mono());
            if !left.is_zero() {
                self.run.sys.sleep(left);
            }
        }
    }

    fn write<T>(&mut self, action: impl FnOnce() -> Res<T>) -> Res<T> {
        self.space();
        let done = action();
        self.last = Some(self.run.sys.mono());
        done
    }

    /// `hyprctl reload` when auto-reload is off or `force` (Hyprland did not load the change
    /// by itself; from then on it is not trusted). Its answer says nothing, but a missing
    /// hyprctl does.
    fn reload(&mut self, force: bool, undo: bool) -> Res<()> {
        let Some(tool) = self.tool.clone() else {
            return Ok(());
        };
        if force {
            self.auto = false;
        }
        if self.auto {
            return Ok(());
        }
        let (kind, limit) = if undo {
            (Kind::Undo, UNDO_RELOAD_TIMEOUT)
        } else {
            // A stop goes to the undo now, not after one more gap.
            check_stop(self.run.sys)?;
            (Kind::Stoppable, HYPRCTL_TIMEOUT)
        };
        self.space();
        let limits = (MAX_OUTPUT, limit);
        let done = self.run.tool(&tool, &["reload"], limits, kind, None);
        self.last = Some(self.run.sys.mono());
        match done {
            Err(f @ (Fail::Stopped | Fail::Code("missing-tool"))) => Err(f),
            _ => Ok(()),
        }
    }

    /// After an undo, best effort.
    fn settle(&mut self) {
        let _ = self.reload(false, true);
    }
}

/// After a change: `None` once Hyprland has it, else the error code. A line that is not in
/// `baseline` is `config-error-restored` (`None`, a remove: not looked at). Then `loaded`
/// must say that the binds show the change; if not, one reload of ours and the same looks
/// again. Every wait here ends at the deadline and on a stop signal.
fn settled(
    run: &Run<'_>,
    baseline: Option<&Lines>,
    reloads: &mut Reloads<'_>,
    loaded: &dyn Fn() -> Res<bool>,
) -> Res<Option<&'static str>> {
    for force in [false, true] {
        reloads.reload(force, false)?;
        for delay in CHECK_DELAYS {
            wait(run.sys, run.cap(delay)?)?;
            if let (Some(before), Some(tool)) = (baseline, &reloads.tool) {
                let now = error_lines(run, tool, Kind::Stoppable)?;
                let new =
                    |(line, n): (&String, &usize)| *n > before.get(line).copied().unwrap_or(0);
                if now.iter().any(new) {
                    return Ok(Some("config-error-restored"));
                }
            }
        }
        if loaded()? {
            return Ok(None);
        }
    }
    Ok(Some("os-error"))
}

// --- the keybind item --------------------------------------------------------------------

/// The opened `<config>/hypr` with what it holds right now.
struct Hypr {
    dir: PrivateDir,
    config: Vec<u8>,
    config_mode: u32,
    module: Option<Vec<u8>>,
}

/// `None` without the folder.
fn open_hypr(run: &Run<'_>) -> Res<Option<(Hypr, bool)>> {
    let Some(dir) = run.config(&[HYPR_DIR])? else {
        return Ok(None);
    };
    let config = read_strict(&dir, CONFIG_NAME, MAX_CONFIG)?;
    let there = config.is_some();
    let config_mode = os(dir.stat_at(CONFIG_NAME))?.map_or(FILE_MODE, |m| m.perm());
    let module = read_strict(&dir, MODULE_NAME, MAX_MODULE)?;
    let hypr = Hypr {
        dir,
        config: config.unwrap_or_default(),
        config_mode,
        module,
    };
    Ok(Some((hypr, there)))
}

impl Hypr {
    /// Puts the user's bytes back: the whole old file while it still holds what we wrote,
    /// else only our block out.
    fn restore_config(&self, written: &[u8], reloads: &mut Reloads<'_>) -> Res<()> {
        let Some(current) = read_strict(&self.dir, CONFIG_NAME, MAX_CONFIG)? else {
            return Ok(());
        };
        let old = if current == written {
            self.config.clone()
        } else if count(&current, BLOCK) == 1 {
            without_block(&current)
        } else {
            return Ok(());
        };
        let mode = self.config_mode;
        reloads.write(|| swap(&self.dir, CONFIG_NAME, &old, mode, Some(&current)))
    }

    fn module_is(&self, data: &[u8]) -> bool {
        let now = read_strict(&self.dir, MODULE_NAME, MAX_MODULE);
        now.is_ok_and(|m| m.as_deref() == Some(data))
    }
}

fn add_keybind(run: &Run<'_>, record: &mut Record, key: Option<&str>) -> Res<()> {
    if omarchy_path(run).is_none() || hyprland_kind(run)? != "lua" {
        return refuse("not-omarchy");
    }
    let Some((hypr, true)) = open_hypr(run)? else {
        return refuse("not-omarchy");
    };
    let blocks = count(&hypr.config, BLOCK);
    let mut adopt = false;
    if let Some(module) = &hypr.module {
        if blocks != 1 {
            return Err(UNSAFE);
        }
        let recorded = |r: &Record| {
            r.state
                .keybind
                .as_ref()
                .is_some_and(|k| k.sha == sha(module))
        };
        if !recorded(record) {
            // A kill between our writes and the state file left our exact module unrecorded:
            // it is ours byte for byte. Anything else is not ours, or edited since.
            let key = Key::of_module(module).ok_or(UNSAFE)?.canonical();
            let sha = sha(module);
            record.save(|s| s.keybind = Some(Keybind { key, sha }))?;
        }
    } else if blocks == 1 && !has_marker(&without_block(&hypr.config)) {
        adopt = true; // Our block stayed, our module went: it is made again.
    } else if has_marker(&hypr.config) {
        return Err(UNSAFE);
    }
    let key = key.and_then(Key::parse).ok_or(Fail::Code("bad-key"))?;
    let old = hypr.module.as_ref().and(record.state.keybind.as_ref());
    let old = old.and_then(|k| Key::parse(&k.key));
    if old == Some(key) {
        return Ok(());
    }
    let tool = run.env.which(HYPRCTL)?;
    let shown = binds(run, &tool, Kind::Plain)?;
    if taken(&shown, &menu_binds(run), key, false) && key.canonical() != DEFAULT_KEY {
        return refuse("key-taken");
    }
    let change = Change {
        run,
        hypr: &hypr,
        baseline: error_lines(run, &tool, Kind::Plain)?,
        tool,
        key,
        old,
    };
    match &hypr.module {
        None => change.install(record, adopt),
        Some(module) => change.replace(record, module),
    }
}

/// An add or change of the keybind, checked and ready to be written.
struct Change<'a> {
    run: &'a Run<'a>,
    hypr: &'a Hypr,
    tool: PathBuf,
    baseline: Lines,
    key: Key,
    old: Option<Key>,
}

impl Change<'_> {
    /// Nothing is changed after a stop signal, nor with too little time left to check it.
    fn start(&self) -> Res<Reloads<'_>> {
        check_stop(self.run.sys)?;
        let reloads = Reloads::new(self.run, Some(self.tool.clone()))?;
        self.run.require(CHANGE_MINIMUM)?;
        Ok(reloads)
    }

    /// Our module first, the block last (`adopt`: it is there already).
    fn install(&self, record: &mut Record, adopt: bool) -> Res<()> {
        let mut reloads = self.start()?;
        let hypr = self.hypr;
        let new = self.key.module();
        if !adopt {
            backup(self.run, &hypr.dir, CONFIG_NAME, &hypr.config)?;
        }
        reloads.write(|| os(hypr.dir.create_at(MODULE_NAME, &new, FILE_MODE)))?;
        let written = [hypr.config.as_slice(), BLOCK].concat();
        if !adopt {
            let old = Some(hypr.config.as_slice());
            let mode = hypr.config_mode;
            let swapped = reloads.write(|| swap(&hypr.dir, CONFIG_NAME, &written, mode, old));
            if swapped.is_err() {
                let _ = reloads.write(|| delete(&hypr.dir, MODULE_NAME));
                return swapped;
            }
        }
        self.check(record, &mut reloads, |reloads| {
            // Each step runs even when the one before it fails.
            if !adopt {
                let _ = hypr.restore_config(&written, reloads);
            }
            if hypr.module_is(&new) {
                let _ = reloads.write(|| delete(&hypr.dir, MODULE_NAME));
            }
        })
    }

    /// The block stays, our module is swapped.
    fn replace(&self, record: &mut Record, old: &[u8]) -> Res<()> {
        let mut reloads = self.start()?;
        let hypr = self.hypr;
        let new = self.key.module();
        backup(self.run, &hypr.dir, MODULE_NAME, old)?;
        reloads.write(|| swap(&hypr.dir, MODULE_NAME, &new, FILE_MODE, Some(old)))?;
        self.check(record, &mut reloads, |reloads| {
            if hypr.module_is(&new) {
                let back = || swap(&hypr.dir, MODULE_NAME, old, FILE_MODE, Some(&new));
                let _ = reloads.write(back);
            }
        })
    }

    /// Looks whether Hyprland took the change, then records it. A new error line, a change
    /// it did not load, a failure, the deadline or a stop signal runs `undo`.
    fn check(
        &self,
        record: &mut Record,
        reloads: &mut Reloads<'_>,
        undo: impl FnOnce(&mut Reloads<'_>),
    ) -> Res<()> {
        let loaded = || {
            let shown = binds(self.run, &self.tool, Kind::Stoppable)?;
            let old_gone = self.old.is_none_or(|k| !our_bind(&shown, Some(k)));
            Ok(our_bind(&shown, Some(self.key)) && old_gone)
        };
        let done = match settled(self.run, Some(&self.baseline), reloads, &loaded) {
            Ok(None) => {
                let key = self.key.canonical();
                let sha = sha(&self.key.module());
                record.save(|s| s.keybind = Some(Keybind { key, sha }))
            }
            Ok(Some(code)) => refuse(code),
            Err(f) => Err(f),
        };
        if done.is_err() {
            undo(reloads);
            reloads.settle();
        }
        match done {
            // A tool that went away in the middle of a change is os-error too.
            Err(Fail::Code(c)) if c != "config-error-restored" => Err(OS_ERROR),
            done => done,
        }
    }
}

/// Block out, module deleted, state cleared; then Hyprland must no longer show our bind.
fn remove_keybind(run: &Run<'_>, record: &mut Record) -> Res<()> {
    let mut reloads: Option<Reloads<'_>> = None;
    let mut gone = None;
    if let Some((hypr, _)) = open_hypr(run)? {
        let blocks = count(&hypr.config, BLOCK);
        if blocks > 1 || (blocks == 0 && has_marker(&hypr.config)) {
            return Err(UNSAFE);
        }
        let installed = record.state.keybind.as_ref();
        let ours = match (&hypr.module, installed) {
            (Some(m), Some(k)) => k.sha == sha(m),
            _ => false,
        };
        if let Some(m) = &hypr.module
            && !ours
            && !m.starts_with(MODULE_HEADER.as_bytes())
        {
            return Err(UNSAFE); // The user's own hearthwire.lua stays.
        }
        if blocks == 1 || hypr.module.is_some() {
            check_stop(run.sys)?;
            let r = reloads.insert(Reloads::new(run, run.env.which(HYPRCTL).ok())?);
            run.require(CHANGE_MINIMUM)?;
            // Our recorded key; for a module the user edited, any bind of ours.
            gone = installed.filter(|_| ours).and_then(|k| Key::parse(&k.key));
            // The block goes first: nothing requires the module then.
            if blocks == 1 {
                backup(run, &hypr.dir, CONFIG_NAME, &hypr.config)?;
                let cut = without_block(&hypr.config);
                let (mode, old) = (hypr.config_mode, Some(hypr.config.as_slice()));
                r.write(|| swap(&hypr.dir, CONFIG_NAME, &cut, mode, old))?;
            }
            if let Some(m) = &hypr.module {
                if !ours {
                    backup(run, &hypr.dir, MODULE_NAME, m)?; // The user's edits are kept.
                }
                r.write(|| delete(&hypr.dir, MODULE_NAME))?;
            }
        }
    }
    record.save(|s| s.keybind = None)?;
    let Some(mut reloads) = reloads else {
        return Ok(());
    };
    let Some(tool) = reloads.tool.clone() else {
        return Ok(());
    };
    // The files are gone and the state says so; nothing is put back. A bind Hyprland still
    // shows after a reload of ours is os-error. No Hyprland to ask: done.
    let loaded = || Ok(!our_bind(&binds(run, &tool, Kind::Stoppable)?, gone));
    match settled(run, None, &mut reloads, &loaded) {
        Ok(Some(_)) => Err(OS_ERROR),
        Err(Fail::Stopped) => Err(Fail::Stopped),
        Ok(None) | Err(Fail::Code(_)) => Ok(()),
    }
}

/// The installed key: recorded, our unedited module there and the block in once.
fn keybind_status(run: &Run<'_>, state: &State) -> Option<Key> {
    let installed = state.keybind.as_ref()?;
    let (hypr, _) = open_hypr(run).ok()??;
    let whole = sha(hypr.module.as_ref()?) == installed.sha && count(&hypr.config, BLOCK) == 1;
    Key::parse(&installed.key).filter(|_| whole)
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

// --- the bar item ------------------------------------------------------------------------

/// The plugin's files, in `BAR_FILES` order.
type Files = [Option<Vec<u8>>; 3];

fn hashes(files: &Files) -> Hashes {
    files.each_ref().map(|f| f.as_deref().map(sha))
}

/// The packaged files: a real folder and regular files of root's (or ours) that nobody else
/// may write; the manifest's id must be ours. A missing one is `missing-tool`.
fn packaged(run: &Run<'_>) -> Res<Files> {
    const MISSING: Fail = Fail::Code("missing-tool");
    let path = &run.places.package;
    let m = dirops::lstat(path)
        .ok()
        .flatten()
        .filter(dirops::Meta::is_dir);
    let m = m.ok_or(MISSING)?;
    let trusted = trusted_folder(path, run.env.owner).ok_or(UNSAFE)?;
    let dir = PrivateDir::open(path, &[], hw_core::storage::Access::Read, Owner(m.uid));
    let dir = dir.ok().flatten().ok_or(MISSING)?;
    if !os(dir.meta())?.same(&trusted) {
        return Err(UNSAFE);
    }
    let read = |name: &str| {
        let file = match dir.open_at(name, How::Read) {
            Ok(f) => f,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Err(MISSING),
            Err(_) => return Err(UNSAFE),
        };
        let m = dirops::meta(&file).map_err(|_| UNSAFE)?;
        let ours = m.uid == 0 || m.uid == run.env.owner.0;
        if !m.is_file() || !ours || m.perm() & FOREIGN_WRITE != 0 {
            return Err(UNSAFE);
        }
        let data = dirops::read_capped(&file, MAX_PLUGIN_FILE).map_err(|_| UNSAFE)?;
        data.ok_or(UNSAFE).map(Some)
    };
    let files = [
        read(BAR_FILES[0])?,
        read(BAR_FILES[1])?,
        read(BAR_FILES[2])?,
    ];
    let manifest = files[MANIFEST].as_deref().unwrap_or_default();
    let manifest = parse(manifest, 32, Repeats::LastWins).ok_or(OS_ERROR)?;
    if manifest.get("id").and_then(J::as_str) != Some(PLUGIN_ID) {
        return Err(OS_ERROR);
    }
    Ok(files)
}

/// Our plugin folder's files; any other entry is `unsafe-file` (never ours to delete).
fn plugin_files(plugin: Option<&PrivateDir>) -> Res<Files> {
    let Some(dir) = plugin else {
        return Ok(Files::default());
    };
    for e in os(dir.entries())? {
        let known = |n: &str| BAR_FILES.contains(&n) || is_setup_temporary(n);
        if !e.name.to_str().is_some_and(known) {
            return Err(UNSAFE);
        }
    }
    let read = |i: usize| read_strict(dir, BAR_FILES[i], MAX_PLUGIN_FILE);
    Ok([read(0)?, read(1)?, read(2)?])
}

/// Every file there is the packaged one or the one the state file names.
fn check_ours(current: &Files, installed: Option<&Bar>, packaged: Option<&Files>) -> Res<()> {
    for (i, data) in current.iter().enumerate() {
        let Some(data) = data else { continue };
        let known = installed.and_then(|b| b.hashes()[i].as_ref());
        let as_packaged = packaged.is_some_and(|p| p[i].as_ref() == Some(data));
        if !as_packaged && known != Some(&sha(data)) {
            return Err(UNSAFE);
        }
    }
    Ok(())
}

/// Omarchy's tools, from PATH only.
struct Tools {
    omarchy_path: PathBuf,
    omarchy: PathBuf,
    catalog: PathBuf,
    shell: PathBuf,
}

impl Tools {
    fn find(run: &Run<'_>, omarchy_path: PathBuf) -> Res<Self> {
        Ok(Self {
            omarchy_path,
            omarchy: run.env.which(OMARCHY_TOOL)?,
            catalog: run.env.which(CATALOG_TOOL)?,
            shell: run.env.which(SHELL_TOOL)?,
        })
    }

    fn lists_us(&self, run: &Run<'_>) -> Res<bool> {
        let limits = (MAX_CATALOG, OMARCHY_TIMEOUT);
        let path = Some(self.omarchy_path.as_path());
        let out = match run.tool(&self.catalog, &[], limits, Kind::Stoppable, path) {
            Ok(out) => out,
            Err(Fail::Stopped) => return Err(Fail::Stopped),
            Err(Fail::Code(_)) => return Ok(false),
        };
        let catalog = parse(&out, 16, Repeats::LastWins).unwrap_or(J::Null);
        let us = |i: &J| i.get("id").and_then(J::as_str) == Some(PLUGIN_ID);
        Ok(catalog.as_arr().is_some_and(|l| l.iter().any(us)))
    }

    /// Polls the catalog; not listed yet: one rescan, then again.
    fn await_catalog(&self, run: &Run<'_>) -> Res<()> {
        for again in [false, true] {
            if again {
                let limits = (MAX_OUTPUT, OMARCHY_TIMEOUT);
                let path = Some(self.omarchy_path.as_path());
                let args = ["shell", "rescanPlugins"];
                if run.tool(&self.shell, &args, limits, Kind::Stoppable, path) == Err(Fail::Stopped)
                {
                    return Err(Fail::Stopped);
                }
            }
            let until = run.until(BAR_WAIT);
            loop {
                if self.lists_us(run)? {
                    return Ok(());
                }
                let left = until.saturating_sub(run.sys.mono());
                if left.is_zero() {
                    break;
                }
                wait(run.sys, BAR_POLL.min(left))?;
            }
        }
        Err(OS_ERROR)
    }

    /// `omarchy plugin enable`, again while the shell has not picked the folder up yet.
    fn enable(&self, run: &Run<'_>) -> Res<()> {
        let until = run.until(BAR_WAIT);
        loop {
            match plugin(
                run,
                &self.omarchy,
                &self.omarchy_path,
                "enable",
                Kind::Stoppable,
            ) {
                Err(Fail::Code(_)) => {}
                done => return done,
            }
            let left = until.saturating_sub(run.sys.mono());
            if left.is_zero() {
                return Err(OS_ERROR);
            }
            wait(run.sys, BAR_POLL.min(left))?;
        }
    }
}

/// `omarchy plugin enable|disable` for our plugin.
fn plugin(run: &Run<'_>, tool: &Path, omarchy: &Path, verb: &str, kind: Kind) -> Res<()> {
    let limit = if kind == Kind::Undo {
        UNDO_TIMEOUT
    } else {
        OMARCHY_TIMEOUT
    };
    let args = ["plugin", verb, PLUGIN_ID];
    run.tool(tool, &args, (MAX_OUTPUT, limit), kind, Some(omarchy))
        .map(|_| ())
}

/// Writes the packaged files that differ, the manifest last. What was written before a
/// failure is in `written`, in that order.
fn write_files(
    dir: &PrivateDir,
    packaged: &Files,
    current: &Files,
    written: &mut Vec<usize>,
) -> Res<()> {
    for i in BAR_WRITE_ORDER {
        if current[i] != packaged[i] {
            let new = packaged[i].as_deref().unwrap_or_default();
            swap(dir, BAR_FILES[i], new, FILE_MODE, current[i].as_deref())?;
            written.push(i);
        }
    }
    Ok(())
}

/// Puts the written files back, the manifest first; the order it did it in.
fn unwrite_files(
    dir: &PrivateDir,
    packaged: &Files,
    current: &Files,
    written: &[usize],
) -> Vec<usize> {
    let order: Vec<usize> = written.iter().rev().copied().collect();
    for &i in &order {
        let _ = match &current[i] {
            None => delete(dir, BAR_FILES[i]),
            Some(old) => swap(dir, BAR_FILES[i], old, FILE_MODE, packaged[i].as_deref()),
        };
    }
    order
}

fn plugins_folder(run: &Run<'_>) -> Res<Option<PrivateDir>> {
    run.config(&[OMARCHY_DIR, PLUGINS_DIR]) // Omarchy's: never made by us.
}

fn add_bar(run: &Run<'_>, record: &mut Record) -> Res<()> {
    let omarchy = omarchy_path(run).ok_or(Fail::Code("not-omarchy"))?;
    let packaged = packaged(run)?;
    let tools = Tools::find(run, omarchy)?;
    let plugins = plugins_folder(run)?.ok_or(Fail::Code("not-omarchy"))?;
    let old_dir = open_strict(&plugins, PLUGIN_DIR)?;
    let current = plugin_files(old_dir.as_ref())?;
    check_ours(&current, record.state.bar.as_ref(), Some(&packaged))?;
    check_stop(run.sys)?; // Nothing is changed after a stop signal.
    let made = old_dir.is_none();
    let dir = match old_dir {
        Some(d) => d,
        None => {
            os(plugins.mkdir_at(PLUGIN_DIR))?;
            open_strict(&plugins, PLUGIN_DIR)?.ok_or(OS_ERROR)?
        }
    };
    let mut written = Vec::new();
    let mut enabling = false;
    let done = (|| {
        write_files(&dir, &packaged, &current, &mut written)?;
        // A cleanup left to do is no installed plugin: the whole catalog and enable path.
        // Installed already: an update, the files replaced in place, no disable or enable.
        if !matches!(record.state.bar, Some(Bar::Installed(_))) {
            tools.await_catalog(run)?;
            enabling = true;
            tools.enable(run)?;
        }
        record.save(|s| s.bar = Some(Bar::Installed(hashes(&packaged))))
    })();
    if done.is_ok() {
        return done;
    }
    // The undo disables first. When that fails after an enable was tried, the id may be in
    // shell.json; deleting our folder then would leave an orphan nobody can clean. So every
    // file stays, recorded as a cleanup left to do: the next Add adopts the files, Remove
    // disables first.
    let tool = &tools.omarchy;
    if enabling && plugin(run, tool, &tools.omarchy_path, "disable", Kind::Undo).is_err() {
        let mut on_disk = hashes(&current);
        for i in written {
            on_disk[i] = packaged[i].as_deref().map(sha);
        }
        let _ = record.save(|s| s.bar = Some(Bar::Cleanup(on_disk, None)));
        return done;
    }
    unwrite_files(&dir, &packaged, &current, &written);
    if made {
        let _ = plugins.rmdir_at(PLUGIN_DIR);
    }
    done
}

/// Our bar file and its temporaries in `<state>/hearthwire/bar`; the folder if empty. The
/// file holds usage numbers, so a delete that fails is `os-error`.
fn remove_bar_file(state: &PrivateDir) -> Res<()> {
    let bar = state.child(BAR_DIR, hw_core::storage::Access::Read);
    let Some(bar) = bar.map_err(|e| unsafe_file(e.into()))? else {
        return Ok(());
    };
    for e in os(bar.entries())? {
        if let Some(n) = e.name.to_str()
            && (n == BAR_FILE || is_bar_temporary(n))
        {
            delete(&bar, n)?;
        }
    }
    os(bar.sync())?;
    let _ = state.rmdir_at(BAR_DIR); // Not empty: a file that isn't ours stays.
    Ok(())
}

fn remove_bar(run: &Run<'_>, record: &mut Record) -> Res<()> {
    // Without a package (the app was uninstalled) the state still says what is ours.
    let packaged = packaged(run).ok();
    let plugins = plugins_folder(run)?;
    let dir = match &plugins {
        Some(p) => open_strict(p, PLUGIN_DIR)?,
        None => None,
    };
    let current = plugin_files(dir.as_ref())?;
    check_ours(&current, record.state.bar.as_ref(), packaged.as_ref())?;
    if dir.is_some() || record.state.bar.is_some() || shell_lists_us(run) {
        let omarchy = omarchy_path(run).ok_or(Fail::Code("not-omarchy"))?;
        check_stop(run.sys)?;
        // Disable FIRST; a failure leaves every file where it is.
        let tool = run.env.which(OMARCHY_TOOL)?;
        plugin(run, &tool, &omarchy, "disable", Kind::Plain)?;
    }
    if let (Some(dir), Some(plugins)) = (&dir, &plugins) {
        // Disabled is no longer installed: recorded before any delete, with what is on disk.
        // If a delete fails, a later run still knows those bytes as ours.
        record.save(|s| s.bar = Some(Bar::Cleanup(hashes(&current), Some(false))))?;
        let names = os(dir.entries())?; // Only our files and temporaries (plugin_files).
        let mut names: Vec<&str> = names.iter().filter_map(|e| e.name.to_str()).collect();
        names.sort_by_key(|n| *n != BAR_FILES[MANIFEST]);
        for name in names {
            os(dir.unlink_at(name))?;
        }
        os(dir.sync())?;
        os(plugins.rmdir_at(PLUGIN_DIR))?;
        os(plugins.sync())?;
    }
    record.save(|s| s.bar = None)?;
    remove_bar_file(&record.dir)
}

/// Whether Omarchy's shell.json (read only) names our plugin: in a bar section or in
/// `plugins`.
fn shell_lists_us(run: &Run<'_>) -> bool {
    let read = || {
        let dir = run.config(&[OMARCHY_DIR])?;
        let data = dir.map(|d| read_strict(&d, SHELL_CONFIG, MAX_CONFIG));
        data.transpose()
    };
    let data = read().ok().flatten().flatten().unwrap_or_default();
    let config = parse(&data, 16, Repeats::LastWins).unwrap_or(J::Null);
    let layout = config.get("bar").and_then(|b| b.get("layout"));
    let sections = layout.and_then(J::as_obj).unwrap_or_default();
    let lists = sections.iter().map(|(_, v)| v).chain(config.get("plugins"));
    let us =
        |e: &J| e.as_str() == Some(PLUGIN_ID) || e.get("id").and_then(J::as_str) == Some(PLUGIN_ID);
    lists.filter_map(J::as_arr).flatten().any(us)
}

/// (`bar`, `barOutdated`, `barOrphan`). `bar`: true when our files are there as recorded,
/// false when nothing of ours is there, null when nobody can tell.
fn bar_status(run: &Run<'_>, state: &State) -> (Option<bool>, bool, bool) {
    let read = || {
        let dir = match plugins_folder(run)? {
            Some(p) => open_strict(&p, PLUGIN_DIR)?,
            None => None,
        };
        plugin_files(dir.as_ref())
    };
    let Ok(current) = read() else {
        return (None, false, false);
    };
    let orphan = current[MANIFEST].is_none() && shell_lists_us(run);
    let known = match &state.bar {
        None => {
            let nothing = current.iter().all(Option::is_none);
            return (nothing.then_some(false), false, orphan);
        }
        Some(Bar::Cleanup(..)) => return (None, false, orphan),
        Some(Bar::Installed(known)) => known,
    };
    let there = hashes(&current) == *known;
    let outdated = there && packaged(run).is_ok_and(|p| hashes(&p) != *known);
    (there.then_some(true), outdated, orphan)
}

// --- operations --------------------------------------------------------------------------

/// Whether another bind has our installed key. `None` when hyprctl can't tell or the
/// deadline cut it short (the menu may not have answered).
fn key_conflict(run: &Run<'_>, key: Key) -> Option<bool> {
    let tool = run.env.which(HYPRCTL).ok()?;
    let shown = binds(run, &tool, Kind::Plain).ok()?;
    let menu = menu_binds(run);
    (!run.ended()).then(|| taken(&shown, &menu, key, true))
}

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
#[path = "omarchysetup_tests.rs"]
mod tests;
