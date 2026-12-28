//! Task 038: the desktop tables equal the widget's, the app's and 1.x's own (1.x
//! test_applet_config_sync.py, test_settings_backup_sync.py and the table cases of
//! test_settingsbackup.py). `sessionBus` is the one key only 2.0 has until 040.

mod common;

use common::root;
use hw_desktop::backuprules::{BACKUP_KEYS, EXCLUDED_KEYS, WEB_SITES, validate};
use hw_desktop::config::{CONFIG_ENTRIES, Kind, SESSION_BUS_IDS, SESSION_BUS_KEY, default_of};
use hw_desktop::json::J;
use hw_desktop::unitables::{FORMAT_PRIVATE, LETTER_DIGIT};

fn read(path: &str) -> String {
    std::fs::read_to_string(root().join(path)).unwrap()
}

/// What is between `start` and the next `end`.
fn between<'a>(text: &'a str, start: &str, end: &str) -> &'a str {
    let (_, rest) = text.split_once(start).unwrap_or_else(|| panic!("{start}"));
    rest.split_once(end).unwrap_or_else(|| panic!("{end}")).0
}

/// The double-quoted strings.
fn quoted(text: &str) -> Vec<&str> {
    text.split('"').skip(1).step_by(2).collect()
}

/// (name, type, default) of every entry of group General.
fn main_xml(xml: &str) -> Vec<(String, String, String)> {
    assert_eq!(xml.matches("<group ").count(), 1);
    xml.split("<entry ")
        .skip(1)
        .map(|e| {
            let e = e.split_once("</entry>").unwrap().0;
            let default = between(e, "<default>", "</default>");
            let text = default.replace("&quot;", "\"").replace("&amp;", "&");
            let attribute = |n: &str| between(e, &format!("{n}=\""), "\"").to_owned();
            (attribute("name"), attribute("type"), text)
        })
        .collect()
}

fn table() -> Vec<(String, String, String)> {
    let ours = CONFIG_ENTRIES.iter().filter(|e| e.0 != SESSION_BUS_KEY);
    ours.map(|(name, kind)| {
        let (kind, text) = match *kind {
            Kind::Str(s) => ("String", s.to_owned()),
            Kind::Int(n) => ("Int", n.to_string()),
            Kind::Bool(b) => ("Bool", b.to_string()),
            Kind::List => ("StringList", String::new()),
            Kind::OllamaUrl => (
                "String",
                default_of(Kind::OllamaUrl).as_str().unwrap().to_owned(),
            ),
        };
        ((*name).to_owned(), kind.to_owned(), text)
    })
    .collect()
}

#[test]
fn the_config_table_equals_main_xml() {
    let xml = read("plasmoid/contents/config/main.xml");
    assert_eq!(main_xml(&xml), table());
    // A default, a type and a new key are each seen.
    for (old, new) in [
        ("<default>300<", "<default>600<"),
        (
            "\"refreshInterval\" type=\"Int\"",
            "\"refreshInterval\" type=\"String\"",
        ),
        (
            "</group>",
            "<entry name=\"x\" type=\"Int\"><default>1</default></entry></group>",
        ),
    ] {
        assert!(xml.contains(old));
        assert_ne!(main_xml(&xml.replacen(old, new, 1)), table(), "{old}");
    }
}

/// Every setting is either in a backup or left out on purpose, in the same lists and the
/// same order as 1.x's helper and the widget's own check.
#[test]
fn the_backup_keys_are_the_same_everywhere() {
    let mut listed: Vec<&str> = BACKUP_KEYS.iter().chain(&EXCLUDED_KEYS).copied().collect();
    let mut known: Vec<&str> = CONFIG_ENTRIES.iter().map(|e| e.0).collect();
    listed.sort_unstable();
    known.sort_unstable();
    assert_eq!(listed, known, "each key once, in one of the two lists");
    let (last, backup) = BACKUP_KEYS.split_last().unwrap();
    assert_eq!(*last, SESSION_BUS_KEY);
    let widget = read("plasmoid/contents/ui/SettingsBackup.js");
    let helper = read("src/hearthwire/core/settingsbackup.py");
    let uncommented = |text: &str| {
        let lines = text.lines().map(|l| l.split('#').next().unwrap());
        lines.collect::<Vec<_>>().join("\n")
    };
    for (name, keys) in [
        ("BACKUP_KEYS", backup),
        ("EXCLUDED_KEYS", &EXCLUDED_KEYS[..]),
    ] {
        let js = between(&widget, &format!("var {name} = ["), "\n]");
        assert_eq!(quoted(js), keys, "SettingsBackup.js {name}");
        let py = uncommented(between(&helper, &format!("\n{name} = ("), "\n)"));
        assert_eq!(quoted(&py), keys, "settingsbackup.py {name}");
    }
}

/// `sessionBus` in a backup takes exactly what `--session-bus` takes.
#[test]
fn the_session_bus_setting_is_what_the_option_takes() {
    let cli = read("crates/hearthwire/src/cli.rs");
    assert!(cli.contains("any(|p| *p != ProviderId::Antigravity)"));
    assert_eq!(SESSION_BUS_IDS, ["antigravity"]);
    let ok = |v: &str| {
        let v = J::str(v);
        let (kept, dropped) = validate(|k| (k == SESSION_BUS_KEY).then_some(&v), 1);
        assert_eq!(kept.len() + dropped, 1);
        kept.len() == 1
    };
    assert!(ok("") && ok("antigravity"));
    for bad in [
        "claude",
        "antigravity,antigravity",
        "antigravity,",
        "all",
        " ",
    ] {
        assert!(!ok(bad), "{bad}");
    }
}

fn ranges(text: &str) -> Vec<(u32, u32)> {
    let hex = |s| u32::from_str_radix(s, 16).unwrap();
    text.split(',')
        .map(|r| r.split_once('-').unwrap_or((r, r)))
        .map(|(a, b)| (hex(a), hex(b)))
        .collect()
}

#[test]
fn the_name_tables_are_the_same_everywhere() {
    let widget = read("plasmoid/contents/ui/ChatSites.js");
    let helper = read("src/hearthwire/core/settingsbackup.py");
    for (name, ours) in [
        ("FORMAT_PRIVATE_RANGES", &FORMAT_PRIVATE[..]),
        ("LETTER_DIGIT_RANGES", &LETTER_DIGIT[..]),
    ] {
        let js = quoted(between(&widget, &format!("var {name} ="), "\nvar ")).concat();
        let js = js.split(char::is_whitespace).next().unwrap().to_owned();
        assert_eq!(ranges(&js), ours, "ChatSites.js {name}");
        let py = quoted(between(&helper, &format!("\n{name} = ("), "\n)")).concat();
        assert_eq!(ranges(&py), ours, "settingsbackup.py {name}");
    }
}

#[test]
fn the_chat_sites_and_limits_are_the_widgets() {
    let sites = read("plasmoid/contents/ui/ChatSites.js");
    let list = between(&sites, "var sites = [", "\n]");
    let field = |name: &str| -> Vec<String> {
        let lines = list.lines().filter_map(|l| l.trim().strip_prefix(name));
        lines.map(|l| quoted(l)[0].to_owned()).collect()
    };
    let ours = |i: usize| WEB_SITES.map(|s| [s.0, s.1][i].to_owned()).to_vec();
    assert_eq!(field("id: "), ours(0));
    assert_eq!(field("name: "), ours(1));
    let ollama = read("plasmoid/contents/ui/OllamaChat.js");
    let entry = between(&ollama, "var ENTRY = Object.freeze({", "})");
    assert_eq!(quoted(entry)[..2], ["ollama", "Ollama"]);
    let max = hw_desktop::httpwarned::MAX_ORIGINS;
    assert!(sites.contains(&format!("var MAX_WARNED_SITES = {max}\n")));
    let chars = hw_desktop::httpwarned::MAX_ORIGIN_CHARS;
    assert!(sites.contains(&format!("item.length > {chars})")));
}

/// The limits the setup's own deadlines are measured against (hw-desktop's
/// `the_deadlines_fit_the_app_limits`).
#[test]
fn the_apps_setup_limits_are_as_assumed() {
    let js = read("app/qml/Hearthwire/App/OmarchySetup.js");
    let body = between(&js, "function timeoutMs(op, item) {", "\n}");
    let numbers: Vec<&str> = body
        .lines()
        .filter_map(|l| l.trim().strip_prefix("return "))
        .collect();
    assert_eq!(numbers, ["75000", "60000", "20000", "65000"]);
}
