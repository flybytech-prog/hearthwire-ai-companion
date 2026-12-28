//! The settings a front end applies, read only (1.x core/appletconfig.py and
//! core/appconfig.py): one Plasma widget's from Plasma's own rc file, or the app's from its
//! `settings.json`. The helper reads them itself, so no setting passes through argv.
//!
//! - Widget N: `[Containments][C][Applets][N][Configuration][General]` of
//!   `plasma-org.kde.plasma.desktop-appletsrc`, else of `plasmawindowedrc` (which also has
//!   the top-level `[Applets][N]`). The widget must say `plugin=<our id>`; another plugin's
//!   settings are never read, and two widgets of one id are refused, never guessed.
//! - The app: `hearthwire-hyprland/settings.json`, the folder at most 0700 and the file at
//!   most 0600, any more open is refused.
//!
//! A key that is not there has its `main.xml` default (`CONFIG_ENTRIES`). A value that
//! cannot be taken as it is is `None`; the backup drops and counts it. Never writes.

use std::path::Path;

use hw_core::dirops::Meta;
use hw_core::storage::PrivateDir;

use crate::base::{Env, Fail, Res, open_read, os, refuse};
use crate::frontend::APP_NAME;
use crate::json::{self, J, Repeats};

/// Linux with Plasma 6: the desktop's and panels' file, then plasmawindowed's.
pub const APPLETSRC: &str = "plasma-org.kde.plasma.desktop-appletsrc";
pub const WINDOWED_RC: &str = "plasmawindowedrc";
pub const PLUGIN: &str = "io.github.flybytechprog.hearthwire";
const MAX_RC_BYTES: u64 = 4 * 1024 * 1024;
/// The app's writer refuses to save more than this.
const MAX_APP_BYTES: u64 = 1024 * 1024;
const APP_FILE: &str = "settings.json";
const APP_FORMAT: &str = "hearthwire-app-settings";
/// The nesting of any settings document (1.x settingsbackup.MAX_JSON_DEPTH).
pub const MAX_JSON_DEPTH: usize = 4;
const MAX_LIST_ENTRIES: usize = 1000;
const MAX_LIST_ENTRY_CHARS: usize = 512;

/// The `main.xml` types in use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Str(&'static str),
    Int(i64),
    Bool(bool),
    /// A string list with an empty default.
    List,
    /// `chatOllamaUrl`: a String whose default is `default_ollama_url`.
    OllamaUrl,
}

/// The providers whose program may be given the user's session bus (037 decision 19), as
/// `--session-bus` takes them.
pub const SESSION_BUS_IDS: [&str; 1] = ["antigravity"];
/// 038 decision 3: a comma list of `SESSION_BUS_IDS`, `""` = none. `main.xml` and the app's
/// ConfigStore get it with its switch in 040; until then it is always at its default.
pub const SESSION_BUS_KEY: &str = "sessionBus";

use Kind::{Bool, Int, List, OllamaUrl, Str};

/// Every setting with its type and default: `main.xml`'s group General, in its order
/// (pinned by crates/hearthwire/tests/desktop_sync.rs), plus `sessionBus`.
pub static CONFIG_ENTRIES: [(&str, Kind); 45] = [
    (
        "trackedProviders",
        Str(r#"["claude","codex","cursor","antigravity","copilot","devin","grok"]"#),
    ),
    ("providerMetrics", Str("{}")),
    ("usageMode", Str("remaining")),
    ("refreshInterval", Int(300)),
    ("configSchemaVersion", Int(2)),
    ("initialSetupComplete", Bool(false)),
    (
        "chatSites",
        Str(r#"["claude","chatgpt","grok","gemini","copilot","mscopilot"]"#),
    ),
    ("chatDefaultSite", Str("claude")),
    ("chatCustomUrls", Str("{}")),
    ("chatSignInStorage", Str("memory")),
    ("chatProfileGeneration", Int(0)),
    ("chatProfileLayout", Int(0)),
    ("chatPendingSiteClears", Str("")),
    ("chatUserSites", Str("[]")),
    ("chatSiteOrder", Str("")),
    ("chatAutoLockMinutes", Int(0)),
    ("chatVaultUnlock", Str("passphrase")),
    ("chatKeepOpen", Bool(false)),
    ("chatOllamaUrl", OllamaUrl),
    ("popupDefaultTab", Str("chat")),
    ("showUsageTab", Bool(true)),
    ("showChatTab", Bool(true)),
    ("popupSize", Str("normal")),
    ("tooltipShowsUsage", Bool(true)),
    ("tooltipMetrics", Str("")),
    ("shortcutOpens", Str("popup")),
    ("chatSiteZoom", Str("{}")),
    // Read only by --chat-http-warned import, never by a backup.
    ("chatHttpWarnedSites", List),
    ("alertLowEnabled", Bool(false)),
    ("alertLowPercent", Int(20)),
    ("alertResetEnabled", Bool(false)),
    ("providerOrder", Str("")),
    ("usageCompact", Bool(false)),
    ("usageWarnPercent", Int(60)),
    ("usageCriticalPercent", Int(85)),
    ("usageNormalColor", Str("")),
    ("usageWarnColor", Str("")),
    ("usageCriticalColor", Str("")),
    ("panelRing", Str("auto")),
    ("middleClickOpens", Str("refresh")),
    ("usageHistoryEnabled", Bool(false)),
    ("usageHistoryClearOwed", Bool(false)),
    ("backupAutoExport", Bool(false)),
    ("backupRestoreAt", Str("")),
    (SESSION_BUS_KEY, Str("")),
];

/// The default of `chatOllamaUrl`: the chat page's own Ollama on this computer. A setting's
/// text, never a request of the helper's, so it is not a URL constant of the workspace
/// (tests/url_hosts.rs) and is joined here.
pub fn default_ollama_url() -> String {
    ["http://", "127.0.0.1:11434"].concat()
}

fn kind_of(key: &str) -> Option<Kind> {
    CONFIG_ENTRIES.iter().find(|e| e.0 == key).map(|e| e.1)
}

pub fn default_of(kind: Kind) -> J {
    match kind {
        Str(s) => J::str(s),
        Int(n) => J::Int(n),
        Bool(b) => J::Bool(b),
        List => J::Arr(Vec::new()),
        OllamaUrl => J::Str(default_ollama_url()),
    }
}

/// Each asked key with its applied value (`None`: present, but not usable).
pub type Applied = Vec<(String, Option<J>)>;

// --- the files ---------------------------------------------------------------------------

/// The bytes and metadata of a regular file of ours, at most `max`; `None` when missing;
/// any other is `settings-unreadable`.
fn read_ours(dir: &PrivateDir, name: &str, max: u64) -> Res<Option<(Vec<u8>, Meta)>> {
    let unreadable = Fail::Code("settings-unreadable");
    let found = open_read(dir, name).map_err(|e| {
        if e == Fail::Code("symlink") {
            unreadable
        } else {
            e
        }
    })?;
    let Some((file, m)) = found else {
        return Ok(None);
    };
    if !m.is_file() || m.uid != dir.owner().0 || m.size > max {
        return Err(unreadable);
    }
    let data = os(hw_core::dirops::read_capped(&file, max))?.ok_or(unreadable)?;
    Ok(Some((data, m)))
}

/// `<base>/names...`; a link, a stranger's folder or a file there is `settings-unreadable`.
fn open_settings(env: &Env, base: &Path, names: &[&str]) -> Res<Option<PrivateDir>> {
    env.open(base, names, false).map_err(|e| match e {
        Fail::Code("os-error") | Fail::Stopped => e,
        Fail::Code(_) => Fail::Code("settings-unreadable"),
    })
}

/// The applied value of each of `keys` for widget `applet`.
pub fn widget_settings(env: &Env, applet: u64, keys: &[&str]) -> Res<Applied> {
    let not_found = Fail::Code("applet-not-found");
    let dir = open_settings(env, &env.config()?, &[])?.ok_or(not_found)?;
    for name in [APPLETSRC, WINDOWED_RC] {
        let Some((data, _)) = read_ours(&dir, name, MAX_RC_BYTES)? else {
            continue;
        };
        if let Some(entries) = find_applet(&data, applet, name == WINDOWED_RC)? {
            return Ok(widget_applied(&entries, keys));
        }
    }
    Err(not_found)
}

/// The applied value of each of `keys` in the app's settings file. `bad-data` when it is
/// missing or not exactly the format.
pub fn app_settings(env: &Env, keys: &[&str]) -> Res<Applied> {
    let missing = Fail::Code("bad-data");
    let unreadable = Fail::Code("settings-unreadable");
    let dir = open_settings(env, &env.config()?, &[APP_NAME])?.ok_or(missing)?;
    // Any permission bit beyond the ones the app's writer sets (a group read included).
    if os(dir.meta())?.mode & 0o777 & !0o700 != 0 {
        return Err(unreadable);
    }
    let (data, m) = read_ours(&dir, APP_FILE, MAX_APP_BYTES)?.ok_or(missing)?;
    if m.mode & 0o777 & !0o600 != 0 {
        return Err(unreadable);
    }
    let settings = parse_app_document(&data).ok_or(missing)?;
    let value = |key: &str, kind| match settings.iter().find(|(k, _)| k == key) {
        Some((_, v)) => app_value(kind, v),
        None => Some(default_of(kind)),
    };
    Ok(applied(keys, value))
}

fn applied(keys: &[&str], value: impl Fn(&str, Kind) -> Option<J>) -> Applied {
    keys.iter()
        .filter_map(|k| kind_of(k).map(|kind| ((*k).to_owned(), value(k, kind))))
        .collect()
}

/// The `settings` object of an app settings document.
fn parse_app_document(data: &[u8]) -> Option<Vec<(String, J)>> {
    let doc = json::parse(data, MAX_JSON_DEPTH, Repeats::Refuse)?;
    let known = ["format", "version", "settings", "app"];
    if !doc
        .as_obj()?
        .iter()
        .all(|(k, _)| known.contains(&k.as_str()))
        || doc.get("format")?.as_str() != Some(APP_FORMAT)
        || doc.get("version")?.as_int() != Some(1)
        || doc.get("app").is_some_and(|a| a.as_obj().is_none())
    {
        return None;
    }
    doc.get("settings")?.as_obj().map(<[_]>::to_vec)
}

/// `v` when it has the JSON type of `kind`.
fn app_value(kind: Kind, v: &J) -> Option<J> {
    let ok = match kind {
        Bool(_) => v.as_bool().is_some(),
        Int(_) => v.as_int().is_some_and(|n| i32::try_from(n).is_ok()),
        Str(_) | OllamaUrl => v.as_str().is_some(),
        List => v.as_arr().is_some_and(|a| {
            a.len() <= MAX_LIST_ENTRIES
                && a.iter().all(|i| {
                    i.as_str()
                        .is_some_and(|s| s.chars().count() <= MAX_LIST_ENTRY_CHARS)
                })
        }),
    };
    ok.then(|| v.clone())
}

// --- KConfig's syntax --------------------------------------------------------------------

/// KConfigIniBackend::printableToString, byte for byte: `\s \t \n \r \\ \xHH`; `\;` and
/// `\,` stay as written, a bad `\x` gives `x`, any other escape keeps its backslash.
fn decode_value(raw: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(raw.len());
    let mut i = 0;
    while i < raw.len() {
        if raw[i] != b'\\' {
            out.push(raw[i]);
            i += 1;
            continue;
        }
        i += 1;
        match raw.get(i) {
            None => out.push(b'\\'),
            Some(b's') => out.push(b' '),
            Some(b't') => out.push(b'\t'),
            Some(b'n') => out.push(b'\n'),
            Some(b'r') => out.push(b'\r'),
            Some(b'\\') => out.push(b'\\'),
            Some(b'x') => {
                let digit = |k: usize| raw.get(k).and_then(|b| char::from(*b).to_digit(16));
                if let (Some(a), Some(b)) = (digit(i + 1), digit(i + 2)) {
                    out.extend(u8::try_from(a * 16 + b));
                    i += 2;
                } else {
                    out.push(b'x');
                }
            }
            Some(other) => out.extend([b'\\', *other]),
        }
        i += 1;
    }
    out
}

/// The parts of a `[a][b][c]` group header; `None` when it is not one.
fn header(line: &[u8]) -> Option<Vec<&[u8]>> {
    let mut rest = line;
    let mut out = Vec::new();
    while !rest.is_empty() {
        let inner = rest.strip_prefix(b"[")?;
        let end = inner.iter().position(|b| *b == b'[' || *b == b']')?;
        if inner[end] == b'[' {
            return None;
        }
        out.push(&inner[..end]);
        rest = &inner[end + 1..];
    }
    (!out.is_empty()).then_some(out)
}

/// `(containment, applet, the rest)` of a widget's group. `windowed` also takes the
/// top-level `[Applets][N]`.
type Group<'a> = (Option<&'a [u8]>, &'a [u8], Vec<&'a [u8]>);

fn applet_group<'a>(parts: &[&'a [u8]], windowed: bool) -> Option<Group<'a>> {
    let digits = |b: &[u8]| !b.is_empty() && b.iter().all(u8::is_ascii_digit);
    let (containment, rest) = match parts {
        [b"Containments", c, rest @ ..] if digits(c) => (Some(*c), rest),
        rest if windowed => (None, rest),
        _ => return None,
    };
    match rest {
        [b"Applets", n, more @ ..] if digits(n) => Some((containment, *n, more.to_vec())),
        _ => None,
    }
}

type Entries = Vec<(Vec<u8>, Vec<u8>)>;

/// The raw General entries of widget `applet`, the last line of a key last; `None` when no
/// widget of this file has the id or it is another plugin's; `applet-not-found` when two
/// have it (leading zeros name the same widget).
fn find_applet(content: &[u8], applet: u64, windowed: bool) -> Res<Option<Entries>> {
    let wanted = applet.to_string();
    let ours = |group: &Group<'_>| {
        let zeros = group.1.iter().take_while(|b| **b == b'0').count();
        let id = &group.1[zeros.min(group.1.len() - 1)..];
        id == wanted.as_bytes()
    };
    let lines = || content.split(|b| *b == b'\n').map(<[u8]>::trim_ascii);
    let groups = |line| {
        header(line)
            .and_then(|p| applet_group(&p, windowed))
            .filter(ours)
    };
    let mut owner: Option<(Option<&[u8]>, &[u8])> = None;
    for g in lines().filter(|l| l.starts_with(b"[")).filter_map(groups) {
        let this = (g.0, g.1);
        if owner.is_some_and(|o| o != this) {
            return refuse("applet-not-found");
        }
        owner = Some(this);
    }
    if owner.is_none() {
        return Ok(None);
    }
    let mut group = None;
    let mut plugin = None;
    let mut entries = Entries::new();
    for line in lines() {
        if line.starts_with(b"[") {
            group = groups(line); // A malformed header starts a group nobody reads.
            continue;
        }
        let Some((_, _, rest)) = &group else { continue };
        let Some(eq) = line.iter().position(|b| *b == b'=') else {
            continue;
        };
        let (key, value) = (line[..eq].trim_ascii(), line[eq + 1..].trim_ascii());
        // A comment, or a key with a suffix (`key[de]`, `key[$e]`), is another key: nobody
        // asks for it.
        match rest.as_slice() {
            [] if key == b"plugin" => plugin = Some(decode_value(value)),
            [b"Configuration", b"General"] => entries.push((key.to_vec(), value.to_vec())),
            _ => {}
        }
    }
    // Another plugin's widget is never read; the caller may try the next file.
    Ok((plugin.as_deref() == Some(PLUGIN.as_bytes())).then_some(entries))
}

fn widget_applied(entries: &Entries, keys: &[&str]) -> Applied {
    applied(keys, |key, kind| {
        match entries.iter().rev().find(|(k, _)| k == key.as_bytes()) {
            Some((_, raw)) => widget_value(kind, raw),
            None => Some(default_of(kind)),
        }
    })
}

/// The value KConfig would hand the widget, or `None`.
fn widget_value(kind: Kind, raw: &[u8]) -> Option<J> {
    let text = |raw: &[u8]| String::from_utf8(decode_value(raw)).ok();
    match kind {
        Str(_) | OllamaUrl => text(raw).map(J::Str),
        Int(_) => {
            let t = text(raw)?;
            let digits = t.strip_prefix(['+', '-']).unwrap_or(&t);
            let plain =
                (1..=10).contains(&digits.len()) && digits.bytes().all(|b| b.is_ascii_digit());
            plain.then(|| t.parse().ok().map(J::Int))?
        }
        Bool(_) => match text(raw)?.to_ascii_lowercase().as_str() {
            "true" | "on" | "yes" | "1" => Some(J::Bool(true)),
            "false" | "off" | "no" | "0" => Some(J::Bool(false)),
            _ => None,
        },
        List => string_list(raw),
    }
}

/// A KConfig string list: items joined by `,`, a literal comma written `\,`.
fn string_list(raw: &[u8]) -> Option<J> {
    if raw.is_empty() {
        return Some(J::Arr(Vec::new()));
    }
    let mut items = Vec::new();
    let (mut start, mut i) = (0, 0);
    while i < raw.len() {
        match raw[i] {
            b'\\' => i += 1, // An escaped byte never splits.
            b',' => {
                items.push(&raw[start..i]);
                start = i + 1;
            }
            _ => {}
        }
        i += 1;
    }
    items.push(&raw[start..]);
    if items.len() > MAX_LIST_ENTRIES {
        return None;
    }
    let read = |item: &&[u8]| {
        let t = String::from_utf8(decode_value(item)).ok()?;
        let t = t.replace("\\,", ",");
        (t.chars().count() <= MAX_LIST_ENTRY_CHARS).then_some(J::Str(t))
    };
    items.iter().map(read).collect::<Option<_>>().map(J::Arr)
}

#[cfg(test)]
#[path = "config_tests.rs"]
mod tests;
