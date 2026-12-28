//! The keybind item: the key, Hyprland's binds and error lines, our module and block.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use hw_core::storage::{FILE_MODE, PrivateDir};

use super::state::{Keybind, Record, State};
use super::{
    CONFIG_NAME, HYPR_DIR, HYPRCTL, HYPRCTL_TIMEOUT, Kind, MAX_CONFIG, MAX_MODULE, MAX_OUTPUT,
    MODULE_NAME, Run, UNSAFE, backup, hyprland_kind, ms, omarchy_path, sha, swap,
};
use crate::base::{Fail, OS_ERROR, Res, check_stop, delete, os, read_strict, refuse, wait};
use crate::json::{J, Repeats, parse};

// --- the key -----------------------------------------------------------------------------

/// An unusual combination, so a clash is unlikely. A clash of this key only warns (status
/// `keyConflict`); any other key that clashes is refused.
pub(super) const DEFAULT_KEY: &str = "SUPER+CTRL+ALT+U";
/// In canonical order, with Hyprland's modifier bits.
const MODIFIERS: [(&str, i64); 4] = [("SUPER", 64), ("CTRL", 4), ("ALT", 8), ("SHIFT", 1)];
const KEYS: [&str; 48] = [
    "A", "B", "C", "D", "E", "F", "G", "H", "I", "J", "K", "L", "M", "N", "O", "P", "Q", "R", "S",
    "T", "U", "V", "W", "X", "Y", "Z", "0", "1", "2", "3", "4", "5", "6", "7", "8", "9", "F1",
    "F2", "F3", "F4", "F5", "F6", "F7", "F8", "F9", "F10", "F11", "F12",
];

/// A valid key: only fixed tokens, never the input's bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Key {
    pub(super) mask: i64,
    pub(super) name: &'static str,
}

impl Key {
    /// The canonical form only: `(SUPER+)?(CTRL+)?(ALT+)?(SHIFT+)?` and `A-Z`, `0-9` or
    /// `F1-F12`, with at least one of SUPER, CTRL and ALT; CTRL with ALT never on F1-F12
    /// (the console switch).
    pub(super) fn parse(text: &str) -> Option<Self> {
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

    pub(super) fn canonical(self) -> String {
        self.joined("+")
    }

    fn is_digit(self) -> bool {
        self.name.as_bytes()[0].is_ascii_digit()
    }

    /// Our module for this key.
    pub(super) fn module(self) -> Vec<u8> {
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
    pub(super) fn of_module(module: &[u8]) -> Option<Self> {
        let text = std::str::from_utf8(module).ok()?;
        let rest = text
            .strip_prefix(MODULE_HEADER)?
            .strip_prefix("hl.bind(\"")?;
        let key = Self::parse(&rest.split_once('"')?.0.replace(" + ", "+"))?;
        (key.module() == module).then_some(key)
    }
}

// --- fixed names and bytes ---------------------------------------------------------------

/// Our module's first line: a hearthwire.lua that starts with it is ours, also once edited.
const MODULE_HEADER: &str =
    "-- Managed by Hearthwire; `hearthwire --omarchy-setup remove --keybind` deletes it.\n";
const BLOCK: &[u8] = b"\n-- >>> hearthwire (remove: hearthwire --omarchy-setup remove --keybind) >>>\nrequire(\"hypr.hearthwire\")\n-- <<< hearthwire <<<\n";
/// A marker line without the whole block is an edited block: never guessed at.
const MARKERS: [&[u8]; 2] = [b"-- >>> hearthwire", b"-- <<< hearthwire"];
pub(super) const MENU_TOOL: &str = "omarchy-menu-keybindings";
const AUTORELOAD_OPTION: &str = "misc:disable_autoreload";

const MAX_BINDS: usize = 1024 * 1024;
pub(super) const MAX_MENU: usize = 256 * 1024;

const MENU_TIMEOUT: Duration = ms(15_000);
/// Before each look at the error lines after a change.
const CHECK_DELAYS: [Duration; 3] = [ms(1_000); 3];
/// Between two reload triggers of ours.
pub(super) const WRITE_GAP: Duration = ms(1_000);
/// The reload at the end of a keybind undo: with three spaced writes it ends within the
/// app's 6 s after SIGTERM.
pub(super) const UNDO_RELOAD_TIMEOUT: Duration = ms(1_000);
/// A keybind change starts writing only with this much left: our writes and the looks take
/// about 5 s.
pub(super) const CHANGE_MINIMUM: Duration = ms(8_000);

fn count(data: &[u8], what: &[u8]) -> usize {
    let mut n = 0;
    let mut rest = data;
    while let Some(i) = find(rest, what) {
        n += 1;
        rest = &rest[i + what.len()..];
    }
    n
}

pub(super) fn find(data: &[u8], what: &[u8]) -> Option<usize> {
    data.windows(what.len()).position(|w| w == what)
}

/// `config` without its first BLOCK.
fn without_block(config: &[u8]) -> Vec<u8> {
    match find(config, BLOCK) {
        Some(i) => [&config[..i], &config[i + BLOCK.len()..]].concat(),
        None => config.to_vec(),
    }
}

pub(super) fn has_marker(config: &[u8]) -> bool {
    MARKERS.iter().any(|m| find(config, m).is_some())
}

// --- hyprctl -----------------------------------------------------------------------------

/// A bind as `hyprctl binds -j` or the menu lists it.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Bind {
    /// Modifiers and key name in lower case; `None` for one listed without them (Lua
    /// functions, key codes): it is at no key.
    pub(super) at: Option<(i64, String)>,
    pub(super) ours: bool,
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
pub(super) fn menu_line(line: &str) -> Option<Bind> {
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
pub(super) fn taken(binds: &[Bind], menu: &[Bind], key: Key, installed: bool) -> bool {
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

pub(super) fn add_keybind(run: &Run<'_>, record: &mut Record, key: Option<&str>) -> Res<()> {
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
pub(super) fn remove_keybind(run: &Run<'_>, record: &mut Record) -> Res<()> {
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
pub(super) fn keybind_status(run: &Run<'_>, state: &State) -> Option<Key> {
    let installed = state.keybind.as_ref()?;
    let (hypr, _) = open_hypr(run).ok()??;
    let whole = sha(hypr.module.as_ref()?) == installed.sha && count(&hypr.config, BLOCK) == 1;
    Key::parse(&installed.key).filter(|_| whole)
}

/// Whether another bind has our installed key. `None` when hyprctl can't tell or the
/// deadline cut it short (the menu may not have answered).
pub(super) fn key_conflict(run: &Run<'_>, key: Key) -> Option<bool> {
    let tool = run.env.which(HYPRCTL).ok()?;
    let shown = binds(run, &tool, Kind::Plain).ok()?;
    let menu = menu_binds(run);
    (!run.ended()).then(|| taken(&shown, &menu, key, true))
}
