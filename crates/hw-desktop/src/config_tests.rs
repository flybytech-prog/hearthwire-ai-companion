//! 1.x tests/test_appletconfig.py and tests/test_appconfig.py.
use super::*;
use crate::testkit::{as_stranger, chmod, home_env, scratch, tree, write};
use std::os::unix::fs::symlink;
use std::path::PathBuf;

const APPLET: u64 = 21;
/// Written by Plasma for 1.x (tests/fixtures, sanitized).
const APPLETSRC_1X: &[u8] = include_bytes!("../../../tests/fixtures/plasma-appletsrc");
/// Written by the 1.x app.
const APP_1X: &[u8] = include_bytes!("../../../tests/fixtures/app-settings.json");

fn all_keys() -> Vec<&'static str> {
    CONFIG_ENTRIES.iter().map(|e| e.0).collect()
}

/// `[Containments][2][Applets][21]` with its plugin and its General lines.
fn widget_of(at: &str, plugin: Option<&str>, general: Option<&[&str]>) -> String {
    let mut t = format!("{at}\nimmutability=1\n");
    if let Some(p) = plugin {
        t += &format!("plugin={p}\n");
    }
    if let Some(lines) = general {
        t += &format!("\n{at}[Configuration][General]\n");
        for l in lines {
            t += &format!("{l}\n");
        }
    }
    t
}

fn widget(general: &[&str]) -> String {
    widget_of(
        "[Containments][2][Applets][21]",
        Some(PLUGIN),
        Some(general),
    )
}

fn windowed(general: &[&str]) -> String {
    widget_of("[Applets][21]", Some(PLUGIN), Some(general))
}

struct Fx {
    root: PathBuf,
    env: Env,
}

fn fx(tag: &str) -> Fx {
    let root = scratch(tag);
    let env = home_env(&root, &[]);
    Fx { root, env }
}

/// The value of `key`: `?` when it is unusable.
fn value(r: &Res<Applied>, key: &str) -> String {
    let all = r.as_ref().unwrap();
    let v = &all.iter().find(|(k, _)| k == key).unwrap().1;
    v.as_ref().map_or("?".into(), J::text)
}

/// The keys whose value is not the default.
fn changed(r: &Res<Applied>) -> Vec<String> {
    r.as_ref()
        .unwrap()
        .iter()
        .filter(|(k, v)| *v != Some(default_of(kind_of(k).unwrap())))
        .map(|(k, _)| format!("{k}={}", value(r, k)))
        .collect()
}

impl Fx {
    fn rc(&self, name: &str, text: impl AsRef<[u8]>) {
        write(&self.root.join("config").join(name), text.as_ref());
    }
    fn src(&self, text: impl AsRef<[u8]>) {
        self.rc(APPLETSRC, text);
    }
    fn widget(&self) -> Res<Applied> {
        widget_settings(&self.env, APPLET, &all_keys())
    }
    fn mode_of(&self) -> String {
        value(&self.widget(), "usageMode")
    }
    fn app_folder(&self) -> PathBuf {
        self.root.join("config/hearthwire-hyprland")
    }
    fn app(&self) -> Res<Applied> {
        app_settings(&self.env, &all_keys())
    }
    fn put_app(&self, data: impl AsRef<[u8]>, folder: u32, file: u32) {
        let _ = std::fs::remove_dir_all(self.app_folder());
        write(&self.app_folder().join("settings.json"), data.as_ref());
        chmod(&self.app_folder().join("settings.json"), file);
        chmod(&self.app_folder(), folder);
    }
}

fn code(r: &Res<Applied>) -> &'static str {
    match r {
        Err(Fail::Code(c)) => c,
        _ => "read",
    }
}

#[test]
fn values_are_decoded_as_kconfig_does() {
    for (raw, want) in [
        (&b"plain"[..], &b"plain"[..]),
        (b"", b""),
        (b"\\s", b" "),
        (b"\\sa\\s", b" a "),
        (b"a\\tb\\nc\\rd", b"a\tb\nc\rd"),
        (b"a\\\\b", b"a\\b"),
        (b"a\\\\sb", b"a\\sb"),
        (b"\\\\\\\\", b"\\\\"),
        (b"a\\;b\\,c", b"a\\;b\\,c"),
        (b"\\x41\\x2f\\x2F", b"A//"),
        (b"\\x00", b"\x00"),
        (b"\\xc3\\xbc", "\u{fc}".as_bytes()),
        (b"\\xZZ", b"xZZ"),
        (b"\\x4", b"x4"),
        (b"\\x", b"x"),
        (b"\\q", b"\\q"),
        (b"end\\", b"end\\"),
        (b"\\x41\\x", b"Ax"),
    ] {
        assert_eq!(decode_value(raw), want, "{raw:?}");
    }
    let v = |k, raw: &[u8]| widget_value(k, raw).map_or("?".into(), |j| j.text());
    for (raw, want) in [
        (&b"\\s x \\s"[..], "\"  x  \""),
        (b"\\xff", "?"),
        (b"\xc3", "?"),
        (b"", "\"\""),
    ] {
        assert_eq!(v(Str(""), raw), want);
    }
    for (raw, want) in [
        ("300", "300"),
        ("-5", "-5"),
        ("+7", "7"),
        ("0", "0"),
        ("", "?"),
        ("3.0", "?"),
        ("0x10", "?"),
        ("1_000", "?"),
        ("\u{663}", "?"),
        ("12345678901", "?"),
    ] {
        assert_eq!(v(Int(0), raw.as_bytes()), want, "{raw}");
    }
    for (raw, want) in [
        ("true", "true"),
        ("TRUE", "true"),
        ("on", "true"),
        ("yes", "true"),
        ("1", "true"),
        ("false", "false"),
        ("Off", "false"),
        ("no", "false"),
        ("0", "false"),
        ("", "?"),
        ("maybe", "?"),
        ("2", "?"),
    ] {
        assert_eq!(v(Bool(true), raw.as_bytes()), want, "{raw}");
    }
    let many = vec!["x"; 1001].join(",");
    let long = "x".repeat(513);
    for (raw, want) in [
        (&b""[..], "[]"),
        (b"http://a.example:80,b", r#"["http://a.example:80","b"]"#),
        (b"a\\,b,c", r#"["a,b","c"]"#),
        (b"a\\\\,b", r#"["a\\","b"]"#),
        (b",", r#"["",""]"#),
        (b"\xff", "?"),
        (many.as_bytes(), "?"),
        (long.as_bytes(), "?"),
    ] {
        assert_eq!(v(List, raw), want);
    }
    assert_ne!(v(List, &many.as_bytes()[2..]), "?");
    assert_ne!(v(List, &long.as_bytes()[1..]), "?");
}

/// A file Plasma wrote for 1.x reads as 1.x read it.
#[test]
fn a_1x_widgets_settings_read_as_applied() {
    let f = fx("cfg-1x");
    f.src(APPLETSRC_1X);
    assert_eq!(
        changed(&f.widget()),
        [
            "refreshInterval=900",
            "configSchemaVersion=3",
            "initialSetupComplete=true",
            r#"chatSites="[\"claude\",\"local\",\"ollama\"]""#,
            r#"chatDefaultSite="local""#,
            r#"chatCustomUrls="{\"claude\":\"https://claude.example.org/new?q=1;x\",\"local\":\"http://localhost:8080/\"}""#,
            r#"chatSignInStorage="encrypted""#,
            "tooltipShowsUsage=false",
            r##"usageWarnColor="#AA0000""##,
            r#"panelRing="codex.weekly""#,
            "usageHistoryEnabled=true",
        ]
    );
}

#[test]
fn lines_groups_and_suffixes() {
    let f = fx("cfg-lines");
    f.src(widget(&[
        "usageMode[de]=used",
        "usageMode[$e]=$(touch /tmp/never)",
        "usageCompact[$i]=true",
        "panelRing [$e]=off",
    ]));
    assert!(changed(&f.widget()).is_empty());
    f.src(
        widget(&[
            "  usageMode = used  ",
            "# panelRing=off",
            "refreshInterval=60",
            "no equals sign",
            "refreshInterval=900",
            "=orphan",
        ]) + "\n[Containments][2][Applets][21][Configuration][General]\nusageCompact=true\r\n",
    );
    assert_eq!(
        changed(&f.widget()),
        [
            r#"usageMode="used""#,
            "refreshInterval=900",
            "usageCompact=true"
        ]
    );
    // A malformed header starts a group nobody reads.
    f.src(
        widget(&["usageMode=used"])
            + "[Containments][2][Applets][21][Configuration][General\npanelRing=off\n",
    );
    assert_eq!(changed(&f.widget()), [r#"usageMode="used""#]);
    // Another widget's group; no General group; other bytes elsewhere; bad UTF-8 here.
    let other = widget(&["usageMode=used"]).replace("[21]", "[22]");
    f.src(other + &widget_of("[Containments][2][Applets][21]", Some(PLUGIN), None));
    assert!(changed(&f.widget()).is_empty());
    let mut raw = b"[Other]\nx=\xff\x00\n[Bad \xff]\n".to_vec();
    raw.extend(widget(&["usageMode=used"]).bytes());
    raw.extend(b"chatDefaultSite=\xff\npanelRing=\\xfe\n");
    f.src(raw);
    let r = f.widget();
    assert_eq!(
        (value(&r, "chatDefaultSite"), value(&r, "panelRing")),
        ("?".into(), "?".into())
    );
    assert_eq!(value(&r, "usageMode"), "\"used\"");
}

#[test]
fn which_widget_is_ours() {
    let f = fx("cfg-which");
    let used = ["usageMode=used"];
    let at = |g: &str, p: Option<&str>, l: Option<&[&str]>| widget_of(g, p, l);
    let two = "[Containments][2][Applets][21]";
    let three = "[Containments][3][Applets][21]";
    let ok = [
        widget(&used),
        at(
            "[Containments][999][Applets][21]",
            Some(PLUGIN),
            Some(&used),
        ),
        at(
            "[Containments][2][Applets][0021]",
            Some(PLUGIN),
            Some(&used),
        ),
        widget(&used) + &widget(&["panelRing=off"]),
        at(two, Some(&PLUGIN.replacen('.', "\\x2e", 1)), Some(&used)),
    ];
    for t in ok {
        f.src(&t);
        assert_eq!(f.mode_of(), "\"used\"", "{t}");
    }
    let refused = [
        String::new(),
        widget(&used).replace("[21]", "[22]"),
        widget(&used).replace("[21]", "[210]"),
        at(two, Some("org.kde.plasma.clock"), Some(&used)),
        at(two, None, Some(&used)),
        at(two, Some(&format!("{PLUGIN}x")), Some(&used)),
        at(
            two,
            None,
            Some(&["usageMode=used", &format!("plugin={PLUGIN}")]),
        ),
        format!("{two}[Configuration][General]\nusageMode=used\n"),
        windowed(&used), // The top-level form counts only in plasmawindowedrc.
        // Two widgets with the id.
        widget(&used) + &at(three, Some(PLUGIN), Some(&["usageMode=remaining"])),
        widget(&used) + &at(three, Some("org.kde.plasma.clock"), None),
        widget(&used) + &at("[Containments][2][Applets][021]", Some(PLUGIN), None),
        widget(&used) + &format!("{three}[Configuration][General]\nusageMode=x\n"),
    ];
    for t in refused {
        f.src(&t);
        assert_eq!(code(&f.widget()), "applet-not-found", "{t}");
    }
    let none = fx("cfg-none");
    assert_eq!(code(&none.widget()), "applet-not-found");
    std::fs::remove_dir(none.root.join("config")).unwrap();
    assert_eq!(code(&none.widget()), "applet-not-found");
    assert!(!none.root.join("config").exists());
}

#[test]
fn the_windowed_file_is_the_fallback() {
    let f = fx("cfg-win");
    let (used, rest) = (["usageMode=used"], ["usageMode=remaining"]);
    f.rc(WINDOWED_RC, windowed(&used));
    assert_eq!(f.mode_of(), "\"used\"", "no appletsrc");
    f.src(widget(&rest).replace("[21]", "[22]"));
    assert_eq!(f.mode_of(), "\"used\"", "not in appletsrc");
    f.src(widget_of(
        "[Containments][2][Applets][21]",
        Some("org.kde.plasma.pager"),
        Some(&["panelRing=off"]),
    ));
    assert_eq!(
        changed(&f.widget()),
        [r#"usageMode="used""#],
        "a foreign id"
    );
    f.src(windowed(&rest));
    assert_eq!(f.mode_of(), "\"used\"");
    // appletsrc wins when it has the widget; two there are never settled by this file.
    f.src(widget(&["usageMode=used"]));
    f.rc(WINDOWED_RC, windowed(&rest));
    assert_eq!(f.mode_of(), "\"used\"");
    f.src(widget(&used) + &widget(&used).replace("[2]", "[3]"));
    assert_eq!(code(&f.widget()), "applet-not-found");
    std::fs::remove_file(f.root.join("config").join(APPLETSRC)).unwrap();
    for (t, want) in [
        (widget(&used), "read"),
        (
            windowed(&used) + &windowed(&used).replace("[21]", "[021]"),
            "applet-not-found",
        ),
        (windowed(&used) + &widget(&used), "applet-not-found"),
        (
            windowed(&used).replace(PLUGIN, "org.kde.x"),
            "applet-not-found",
        ),
    ] {
        f.rc(WINDOWED_RC, &t);
        assert_eq!(code(&f.widget()), want, "{t}");
    }
}

/// A link, a stranger's file or folder, another kind of file, or a too large one.
#[test]
fn an_unsafe_rc_file_is_refused() {
    for name in [APPLETSRC, WINDOWED_RC] {
        let f = fx("cfg-unsafe");
        let at = f.root.join("config").join(name);
        let text = if name == APPLETSRC {
            widget(&["usageMode=used"])
        } else {
            f.src(widget(&[]).replace(PLUGIN, "org.kde.plasma.pager"));
            windowed(&["usageMode=used"])
        };
        write(&f.root.join("real"), text.as_bytes());
        symlink(f.root.join("real"), &at).unwrap();
        assert_eq!(code(&f.widget()), "settings-unreadable", "link");
        std::fs::remove_file(&at).unwrap();
        std::fs::create_dir(&at).unwrap();
        assert_eq!(code(&f.widget()), "settings-unreadable", "folder");
        std::fs::remove_dir(&at).unwrap();
        // The cap, exactly.
        let max = usize::try_from(MAX_RC_BYTES).unwrap();
        let mut big = text.into_bytes();
        big.resize(max, b'\n');
        write(&at, &big);
        assert_eq!(code(&f.widget()), "read");
        big.push(b'\n');
        write(&at, &big);
        assert_eq!(code(&f.widget()), "settings-unreadable", "large");
    }
    let f = fx("cfg-stranger");
    f.src(widget(&["usageMode=used"]));
    let theirs = as_stranger(&f.env);
    assert_eq!(
        code(&widget_settings(&theirs, APPLET, &["usageMode"])),
        "settings-unreadable"
    );
    // Their file in our folder.
    let ours = PrivateDir::open(
        &f.root.join("config"),
        &[],
        hw_core::storage::Access::Read,
        f.env.owner,
    )
    .unwrap()
    .unwrap();
    assert!(read_ours(&ours, APPLETSRC, MAX_RC_BYTES).unwrap().is_some());
    let other = ours.expecting(theirs.owner).unwrap();
    assert_eq!(
        read_ours(&other, APPLETSRC, MAX_RC_BYTES).err(),
        Some(Fail::Code("settings-unreadable"))
    );
    // Reading changes nothing.
    let before = std::fs::metadata(f.root.join("config").join(APPLETSRC)).unwrap();
    let _ = f.widget();
    let after = std::fs::metadata(f.root.join("config").join(APPLETSRC)).unwrap();
    assert_eq!(before.modified().unwrap(), after.modified().unwrap());
    assert_eq!(tree(&f.root.join("config")), [APPLETSRC]);
}

// --- the app -----------------------------------------------------------------------------

fn doc(settings: &str) -> String {
    format!(
        r#"{{"format":"hearthwire-app-settings","version":1,"settings":{settings},"app":{{"background":true}}}}"#
    )
}

/// A file the 1.x app wrote.
#[test]
fn a_1x_app_file_reads_as_applied() {
    let f = fx("app-1x");
    f.put_app(APP_1X, 0o700, 0o600);
    let r = f.app();
    assert_eq!(value(&r, "refreshInterval"), "900");
    assert_eq!(value(&r, "usageMode"), "\"used\"");
    assert_eq!(value(&r, "alertLowEnabled"), "true");
    assert_eq!(value(&r, "chatDefaultSite"), "\"claude\"");
    assert_eq!(value(&r, "providerMetrics"), "\"{}\"", "a default");
    assert_eq!(value(&r, SESSION_BUS_KEY), "\"\"");
    assert_eq!(r.unwrap().len(), CONFIG_ENTRIES.len(), "no other key");
    f.put_app(doc(r#"{"sessionBus":"antigravity"}"#), 0o700, 0o600);
    assert_eq!(changed(&f.app()), [r#"sessionBus="antigravity""#]);
    f.put_app(doc("{}"), 0o700, 0o600);
    assert!(changed(&f.app()).is_empty());
}

#[test]
fn a_value_of_the_wrong_type_is_unusable() {
    let f = fx("app-type");
    for (key, bad) in [
        ("refreshInterval", "true"),
        ("refreshInterval", "300.0"),
        ("refreshInterval", "\"300\""),
        ("refreshInterval", "null"),
        ("refreshInterval", "2147483648"),
        ("refreshInterval", "-2147483649"),
        ("alertLowEnabled", "1"),
        ("alertLowEnabled", "\"true\""),
        ("usageMode", "5"),
        ("usageMode", "null"),
        ("usageMode", "[\"used\"]"),
        ("chatHttpWarnedSites", "\"x\""),
        ("chatHttpWarnedSites", "[1]"),
    ] {
        f.put_app(doc(&format!("{{\"{key}\":{bad}}}")), 0o700, 0o600);
        assert_eq!(value(&f.app(), key), "?", "{key} {bad}");
    }
    f.put_app(doc(r#"{"refreshInterval":-2147483648}"#), 0o700, 0o600);
    assert_eq!(value(&f.app(), "refreshInterval"), "-2147483648");
}

#[test]
fn an_unsafe_app_file_is_refused() {
    let good = doc(r#"{"usageMode":"used"}"#);
    let f = fx("app-unsafe");
    for (folder, file) in [(0o700, 0o600), (0o700, 0o400), (0o2700, 0o600)] {
        f.put_app(&good, folder, file);
        assert_eq!(code(&f.app()), "read", "{folder:o} {file:o}");
    }
    for file in [0o620, 0o602, 0o640, 0o604, 0o644, 0o700, 0o610] {
        f.put_app(&good, 0o700, file);
        assert_eq!(code(&f.app()), "settings-unreadable", "file {file:o}");
    }
    for folder in [0o770, 0o703, 0o740, 0o704, 0o755, 0o710, 0o701] {
        f.put_app(&good, folder, 0o600);
        assert_eq!(code(&f.app()), "settings-unreadable", "folder {folder:o}");
    }
    f.put_app(&good, 0o700, 0o600);
    assert_eq!(
        code(&app_settings(&as_stranger(&f.env), &["usageMode"])),
        "settings-unreadable"
    );
    let at = f.app_folder().join("settings.json");
    std::fs::rename(&at, f.root.join("elsewhere")).unwrap();
    symlink(f.root.join("elsewhere"), &at).unwrap();
    assert_eq!(code(&f.app()), "settings-unreadable", "a link");
    std::fs::remove_file(&at).unwrap();
    std::fs::create_dir(&at).unwrap();
    assert_eq!(code(&f.app()), "settings-unreadable", "a folder");
    let big = good.clone() + &" ".repeat(1024 * 1024 + 1 - good.len());
    f.put_app(&big[..1024 * 1024], 0o700, 0o600);
    assert_eq!(code(&f.app()), "read");
    f.put_app(&big, 0o700, 0o600);
    assert_eq!(code(&f.app()), "settings-unreadable", "large");
    // The folder a link, or a file.
    std::fs::rename(f.app_folder(), f.root.join("moved")).unwrap();
    symlink(f.root.join("moved"), f.app_folder()).unwrap();
    assert_eq!(code(&f.app()), "settings-unreadable");
    std::fs::remove_file(f.app_folder()).unwrap();
    write(&f.app_folder(), b"{}");
    assert_eq!(code(&f.app()), "settings-unreadable");
}

#[test]
fn another_format_is_bad_data() {
    let f = fx("app-format");
    assert_eq!(code(&f.app()), "bad-data", "no folder");
    std::fs::create_dir(f.app_folder()).unwrap();
    chmod(&f.app_folder(), 0o700);
    assert_eq!(code(&f.app()), "bad-data", "no file");
    let head = r#"{"format":"hearthwire-app-settings","version":1"#;
    for bad in [
        String::new(),
        "{".into(),
        "[]".into(),
        format!(r#"{head},"settings":{{}},"settings":{{}}}}"#),
        doc(r#"{"usageMode":"a","usageMode":"b"}"#),
        doc(r#"{"x":NaN}"#),
        doc(r#"{"x":[[[[[1]]]]]}"#),
        doc("{}").replace("app-settings", "settings"),
        doc("{}").replace(":1,", ":2,"),
        doc("{}").replace(":1,", ":true,"),
        doc("{}").replace(":1,", ":\"1\","),
        doc("{}").replace(":1,", ":1.0,"),
        doc("[]"),
        format!("{head}}}"),
        format!(r#"{head},"settings":{{}},"app":[]}}"#),
        format!(r#"{head},"settings":{{}},"extra":1}}"#),
        r#"{"version":1,"settings":{}}"#.into(),
    ] {
        f.put_app(&bad, 0o700, 0o600);
        assert_eq!(code(&f.app()), "bad-data", "{bad}");
    }
    f.put_app(b"{\"format\":\"\xff\"}", 0o700, 0o600);
    assert_eq!(code(&f.app()), "bad-data");
    f.put_app(format!(r#"{head},"settings":{{}}}}"#), 0o700, 0o600);
    assert_eq!(code(&f.app()), "read", "no app object");
}
