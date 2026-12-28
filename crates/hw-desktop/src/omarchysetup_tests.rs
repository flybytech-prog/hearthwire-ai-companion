//! 1.x tests/test_omarchy_setup.py, test_omarchy_bar_setup.py, test_omarchy_deadline.py and
//! test_omarchy_keys.py. Hyprland and Omarchy's tools are a model (`World`) that reads the
//! files as the real ones do; the clock is the fake one, so no case waits and each deadline
//! or stop signal comes at an exact step.
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::fs;
use std::os::unix::fs::symlink;

use super::bar::*;
use super::keybind::*;
use super::state::*;
use super::*;
use crate::json::{Repeats, parse};
use crate::testkit::{Fake, as_stranger, chmod, env_of, mode, scratch, tree, write};

const NOW: i64 = 1_796_042_096; // 2026-11-30T12:34:56Z
const STOCK: &[u8] =
    b"-- Omarchy\nrequire(\"default.hypr.omarchy\")\n\nrequire(\"hypr.bindings\")\n";
const DEFAULT: &str = "SUPER+SHIFT+U";
const BINDS: &str = include_str!("../../../tests/fixtures/omarchy_binds.json");
const RUNTIME: &str = include_str!("../../../tests/fixtures/omarchy_configerrors_runtime.txt");
const SYNTAX: &str = include_str!("../../../tests/fixtures/omarchy_configerrors_syntax.txt");
const USER: &str = include_str!("../../../tests/fixtures/omarchy_configerrors_user.txt");
const AUTO_ON: &str = include_str!("../../../tests/fixtures/omarchy_getoption_autoreload_on.json");
const AUTO_OFF: &str =
    include_str!("../../../tests/fixtures/omarchy_getoption_autoreload_off.json");
const VECTORS: &[u8] = include_bytes!("../../../tests/fixtures/omarchy_keys.json");
const PACKAGE: [&[u8]; 3] = [
    include_bytes!("../../../app/omarchy-bar/hearthwire-usage/manifest.json"),
    include_bytes!("../../../app/omarchy-bar/hearthwire-usage/BarWidget.qml"),
    include_bytes!("../../../app/omarchy-bar/hearthwire-usage/BarLogic.js"),
];
const STOCK_SHELL: &str = r#"{"bar":{"layout":{"right":[{"id":"omarchy.tray"}]}},"version":1}"#;
const ENABLED_SHELL: &str =
    r#"{"bar":{"layout":{"right":[{"id":"omarchy.tray"},{"id":"hearthwire.usage"}]}},"version":1}"#;
const CATALOG: &str = "omarchy-plugin-catalog";
const RESCAN: &str = "omarchy-shell shell rescanPlugins";
const ENABLE: &str = "omarchy plugin enable hearthwire.usage";
const DISABLE: &str = "omarchy plugin disable hearthwire.usage";
const BINDS_CALL: &str = "hyprctl binds -j";
const ERRORS_CALL: &str = "hyprctl configerrors";
const OPTION_CALL: &str = "hyprctl getoption misc:disable_autoreload -j";
const RELOAD: &str = "hyprctl reload";
const MENU: &str = "omarchy-menu-keybindings --print";

/// Written out by hand (1.x tests), never built with the module's code.
fn golden_module(lua: &str) -> Vec<u8> {
    format!(
        "-- Managed by Hearthwire; `hearthwire --omarchy-setup remove --keybind` deletes it.\n\
         hl.bind(\"{lua}\", hl.dsp.exec_cmd(\"/usr/bin/hearthwire-hyprland --toggle\"), {{ description = \"Hearthwire\" }})\n\
         hl.window_rule({{ name = \"hearthwire-hyprland\", match = {{ class = \"hearthwire-hyprland\" }}, float = true, center = true }})\n\
         hl.window_rule({{ name = \"hearthwire-askpass\", match = {{ class = \"hearthwire-askpass\" }}, float = true, center = true }})\n"
    )
    .into_bytes()
}

fn default_module() -> Vec<u8> {
    golden_module("SUPER + SHIFT + U")
}

fn with_block(config: &[u8]) -> Vec<u8> {
    [
        config,
        b"\n-- >>> hearthwire (remove: hearthwire --omarchy-setup remove --keybind) >>>\n",
        b"require(\"hypr.hearthwire\")\n-- <<< hearthwire <<<\n",
    ]
    .concat()
}

/// What Hyprland has loaded.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Loads {
    /// It reloads on every write.
    Disk,
    /// Only at a `hyprctl reload`.
    Reload,
    Never,
    /// The binds list alone, no bind of ours added.
    Fixed,
}

type When = Box<dyn Fn() -> bool>;
type OnCall = Box<dyn Fn(&str)>;

struct World {
    root: PathBuf,
    env: Env,
    places: Places,
    loads: Cell<Loads>,
    loaded: RefCell<Vec<u8>>,
    binds: RefCell<String>,
    errors: RefCell<String>,
    /// Shown while our module is loaded, has the trigger, from this look on.
    module_errors: RefCell<Option<(String, &'static str, usize)>>,
    option: RefCell<String>,
    menu: RefCell<Option<(Vec<u8>, i32)>>,
    /// Per command: the calls that exit 1 (and do nothing), and the time each call takes.
    fails: RefCell<HashMap<&'static str, std::ops::Range<usize>>>,
    slow: RefCell<HashMap<&'static str, Duration>>,
    catalog_never: Cell<bool>,
    counts: RefCell<HashMap<String, usize>>,
    calls: RefCell<Vec<String>>,
    /// The clock jumps past every deadline / a stop signal comes, once this holds.
    jump_when: RefCell<Option<When>>,
    stop_when: RefCell<Option<When>>,
    /// Runs inside a tool call.
    on_call: RefCell<Option<OnCall>>,
    /// (time, what) for each write Hyprland reloads on and each reload of ours.
    triggers: RefCell<Vec<(Duration, &'static str)>>,
    seen: RefCell<(Vec<u8>, Option<Vec<u8>>)>,
    unix: Cell<i64>,
    /// When the last run ended, on its own clock from 1000 s.
    ended: Cell<Duration>,
}

impl World {
    fn new(tag: &str) -> Self {
        let root = scratch(&format!("setup-{tag}"));
        let config = root.join("home/.config");
        write(&config.join("hypr/hyprland.lua"), STOCK);
        chmod(&config.join("hypr/hyprland.lua"), 0o644);
        write(&config.join("omarchy/shell.json"), STOCK_SHELL.as_bytes());
        fs::create_dir_all(config.join("omarchy/plugins")).unwrap();
        for d in ["hypr", "omarchy", "omarchy/plugins"] {
            chmod(&config.join(d), 0o755);
        }
        fs::create_dir(root.join("omarchy")).unwrap();
        chmod(&root.join("omarchy"), 0o755);
        for tool in [HYPRCTL, OMARCHY_TOOL, CATALOG_TOOL, SHELL_TOOL] {
            executable(&root.join("bin").join(tool), 0o755);
        }
        let package = root.join("package");
        for (name, data) in BAR_FILES.into_iter().zip(PACKAGE) {
            write(&package.join(name), data);
            chmod(&package.join(name), 0o644);
        }
        chmod(&package, 0o755);
        let text = |p: &str| root.join(p).display().to_string();
        let env = env_of(&[
            ("HOME", &text("home")),
            ("OMARCHY_PATH", &text("omarchy")),
            ("PATH", &text("bin")),
        ]);
        let places = Places {
            omarchy: root.join("absent"),
            package,
        };
        Self {
            root,
            env,
            places,
            loads: Cell::new(Loads::Disk),
            loaded: RefCell::default(),
            binds: RefCell::new(BINDS.into()),
            errors: RefCell::new("\n\n".into()),
            module_errors: RefCell::default(),
            option: RefCell::new(AUTO_ON.into()),
            menu: RefCell::default(),
            fails: RefCell::default(),
            slow: RefCell::default(),
            catalog_never: Cell::new(false),
            counts: RefCell::default(),
            calls: RefCell::default(),
            jump_when: RefCell::default(),
            stop_when: RefCell::default(),
            on_call: RefCell::default(),
            triggers: RefCell::default(),
            seen: RefCell::default(),
            unix: Cell::new(NOW),
            ended: Cell::default(),
        }
    }

    fn set(&mut self, name: &str, value: &str) {
        let mut vars = self.env.vars.clone();
        vars.retain(|(k, _)| k != name);
        vars.push((name.into(), value.into()));
        self.env = Env::new(vars, self.env.owner);
    }

    fn at(&self, name: &str) -> PathBuf {
        self.root.join("home/.config").join(name)
    }
    fn config(&self) -> PathBuf {
        self.at("hypr/hyprland.lua")
    }
    fn module(&self) -> PathBuf {
        self.at("hypr/hearthwire.lua")
    }
    fn desktop(&self) -> PathBuf {
        self.at("autostart/hearthwire-hyprland.desktop")
    }
    fn plugin(&self) -> PathBuf {
        self.at("omarchy/plugins/hearthwire-usage")
    }
    fn shell(&self) -> PathBuf {
        self.at("omarchy/shell.json")
    }
    fn state_dir(&self) -> PathBuf {
        self.root.join("home/.local/state/hearthwire")
    }
    fn state_file(&self) -> PathBuf {
        self.state_dir().join("omarchy-setup.json")
    }
    fn bar_file(&self) -> PathBuf {
        self.state_dir().join("bar/usage.json")
    }

    fn state(&self) -> State {
        State::parse(&fs::read(self.state_file()).unwrap_or_default())
    }
    fn key(&self) -> Option<String> {
        self.state().keybind.map(|k| k.key.canonical())
    }

    // --- the tools -----------------------------------------------------------------------

    /// Our module as Hyprland would load it now: only while hyprland.lua requires it.
    fn on_disk(&self) -> Vec<u8> {
        let config = fs::read(self.config()).unwrap_or_default();
        if find(&config, b"require(\"hypr.hearthwire\")").is_none() {
            return Vec::new();
        }
        fs::read(self.module()).unwrap_or_default()
    }

    fn loads(&self, how: Loads) {
        *self.loaded.borrow_mut() = self.on_disk();
        self.loads.set(how);
    }

    fn off(&self) {
        *self.option.borrow_mut() = AUTO_OFF.into();
    }

    fn slow(&self, command: &'static str, seconds: f64) {
        let time = Duration::from_secs_f64(seconds);
        self.slow.borrow_mut().insert(command, time);
    }

    fn fails(&self, command: &'static str, from: usize) {
        self.fails.borrow_mut().insert(command, from..usize::MAX);
    }

    fn fix(&self) {
        self.fails.borrow_mut().clear();
        self.slow.borrow_mut().clear();
        *self.module_errors.borrow_mut() = None;
        *self.on_call.borrow_mut() = None;
    }

    fn breaks(&self, text: &str, trigger: &'static str, from: usize) {
        *self.module_errors.borrow_mut() = Some((text.into(), trigger, from));
    }

    fn during(&self, command: &'static str, act: impl Fn() + 'static) {
        let act = move |c: &str| {
            if c == command {
                act();
            }
        };
        *self.on_call.borrow_mut() = Some(Box::new(act));
    }

    fn tool(&self, sys: &Fake<'_>, call: &Call<'_>) -> Done {
        let name = call.exe.file_name().unwrap().to_str().unwrap();
        assert_eq!(call.exe, self.root.join("bin").join(name), "PATH only");
        let command = [&[name], call.args].concat().join(" ");
        if name != HYPRCTL {
            // The checked path, once, whatever the inherited spelling was.
            let given: Vec<_> = call
                .env
                .iter()
                .filter(|(k, _)| k == "OMARCHY_PATH")
                .collect();
            assert_eq!(given.len(), 1);
            assert_eq!(Path::new(&given[0].1), self.root.join("omarchy"));
        }
        let n = *self
            .counts
            .borrow_mut()
            .entry(command.clone())
            .and_modify(|n| *n += 1)
            .or_insert(1);
        self.calls.borrow_mut().push(command.clone());
        if command == RELOAD {
            self.triggers.borrow_mut().push((sys.mono.get(), "reload"));
            if self.loads.get() == Loads::Reload {
                *self.loaded.borrow_mut() = self.on_disk();
            }
        }
        if let Some(act) = self.on_call.borrow().as_ref() {
            act(&command);
        }
        self.look(sys);
        let takes = self.slow.borrow().get(command.as_str()).copied();
        let takes = takes.unwrap_or_default();
        if call.stop.is_some()
            && let Some(at) = sys.stop_at.get()
            && at <= sys.mono.get() + takes
        {
            sys.mono.set(at.max(sys.mono.get()));
            return Done::Stopped;
        }
        let limit = call.timeout.unwrap();
        if takes >= limit {
            sys.pass(limit + ms(300)); // The hung tool's own end.
            return Done::TimedOut;
        }
        sys.pass(takes);
        let fails = self.fails.borrow();
        let failed = fails.get(command.as_str()).is_some_and(|r| r.contains(&n));
        let (out, code) = if failed {
            (Vec::new(), 1)
        } else {
            self.output(&command, n)
        };
        if out.len() > call.max_out {
            return Done::TooMuch;
        }
        Done::Exited {
            code: Some(code),
            out,
        }
    }

    fn output(&self, command: &str, n: usize) -> (Vec<u8>, i32) {
        let loaded = match self.loads.get() {
            Loads::Disk => self.on_disk(),
            Loads::Fixed => Vec::new(),
            Loads::Reload | Loads::Never => self.loaded.borrow().clone(),
        };
        let loaded = String::from_utf8(loaded).unwrap();
        match command {
            BINDS_CALL => {
                let mut text = self.binds.borrow().clone();
                let bound = loaded.split_once("hl.bind(\"");
                if let Some(lua) = bound.and_then(|(_, r)| r.split_once('"')) {
                    let key = Key::parse(&lua.0.replace(" + ", "+")).unwrap();
                    let ours = format!(
                        r#"{{"modmask":{},"key":"{}","description":"Hearthwire"}}]"#,
                        key.mask, key.name
                    );
                    if let Some(rest) = text.trim_end().strip_suffix(']') {
                        let comma = if rest.trim_end().ends_with('[') {
                            ""
                        } else {
                            ","
                        };
                        text = format!("{rest}{comma}{ours}");
                    }
                }
                (text.into_bytes(), 0)
            }
            ERRORS_CALL => {
                let mut text = self.errors.borrow().clone();
                if let Some((more, trigger, from)) = self.module_errors.borrow().as_ref()
                    && !loaded.is_empty()
                    && loaded.contains(trigger)
                    && n >= *from
                {
                    text.push_str(more);
                }
                (text.into_bytes(), 0)
            }
            OPTION_CALL => (self.option.borrow().clone().into_bytes(), 0),
            RELOAD => (b"ok".to_vec(), 0),
            MENU => self.menu.borrow().clone().unwrap(),
            CATALOG => {
                let there = self.plugin().join("manifest.json").exists();
                let text = if there && !self.catalog_never.get() {
                    r#"[{"id":"omarchy.tray"},{"id":"hearthwire.usage","kinds":["bar-widget"]}]"#
                } else {
                    r#"[{"id":"omarchy.tray"}]"#
                };
                (text.into(), 0)
            }
            RESCAN => (Vec::new(), 0),
            ENABLE => {
                fs::write(self.shell(), ENABLED_SHELL).unwrap();
                (Vec::new(), 0)
            }
            DISABLE => {
                // Without our folder it no longer finds the id.
                if self.plugin().join("manifest.json").exists() {
                    fs::write(self.shell(), STOCK_SHELL).unwrap();
                }
                (Vec::new(), 0)
            }
            other => panic!("not a command of ours: {other}"),
        }
    }

    /// Runs at every step that asks for the time: records writes, moves the clock.
    fn look(&self, sys: &Fake<'_>) {
        let now = (
            fs::read(self.config()).unwrap_or_default(),
            fs::read(self.module()).ok(),
        );
        let mut seen = self.seen.borrow_mut();
        if now.0 != seen.0 {
            self.triggers.borrow_mut().push((sys.mono.get(), "config"));
        }
        if now.1 != seen.1 {
            let what = match (&seen.1, &now.1) {
                (None, _) => "module made",
                (_, None) => "module gone",
                _ => "module changed",
            };
            self.triggers.borrow_mut().push((sys.mono.get(), what));
        }
        *seen = now;
        if self.jump_when.borrow().as_ref().is_some_and(|w| w()) {
            *self.jump_when.borrow_mut() = None;
            sys.pass(ms(1_000_000));
        }
        if self.stop_when.borrow().as_ref().is_some_and(|w| w()) {
            *self.stop_when.borrow_mut() = None;
            sys.stop_at.set(Some(sys.mono.get()));
        }
    }

    // --- runs ----------------------------------------------------------------------------

    fn go(&self, op: &Operation) -> Res<J> {
        *self.seen.borrow_mut() = (
            fs::read(self.config()).unwrap_or_default(),
            fs::read(self.module()).ok(),
        );
        self.calls.borrow_mut().clear();
        self.counts.borrow_mut().clear();
        self.triggers.borrow_mut().clear();
        let sys = Fake::with_tools(self.unix.get(), |sys, call| self.tool(sys, call));
        let sys = sys.watched(|sys| self.look(sys));
        let done = run(op, &self.env, &self.places, &sys);
        self.ended.set(sys.mono.get() - ms(1_000_000));
        done
    }

    fn reply(&self, op: &Operation) -> String {
        self.go(op).unwrap().text()
    }
    fn status(&self) -> String {
        self.reply(&Operation::Status)
    }
    fn add(&self, key: &str) -> String {
        self.reply(&Operation::Add(Item::Keybind, Some(key.into())))
    }
    fn add_item(&self, item: Item) -> String {
        self.reply(&Operation::Add(item, None))
    }
    fn remove(&self, item: Item) -> String {
        self.reply(&Operation::Remove(item))
    }

    fn calls(&self) -> Vec<String> {
        self.calls.borrow().clone()
    }
    fn count_of(&self, command: &str) -> usize {
        self.calls.borrow().iter().filter(|c| *c == command).count()
    }

    /// Every entry of the home and the Omarchy folder: mode, and bytes or link target.
    fn picture(&self) -> Vec<(String, u32, Vec<u8>)> {
        let one = |name: String| {
            let p = self.root.join(&name);
            let m = fs::symlink_metadata(&p).unwrap();
            let data = if m.is_symlink() {
                fs::read_link(&p)
                    .unwrap()
                    .display()
                    .to_string()
                    .into_bytes()
            } else if m.is_file() {
                fs::read(&p).unwrap()
            } else {
                Vec::new()
            };
            (name, mode(&p), data)
        };
        let all = tree(&self.root).into_iter();
        // The state folder and its lock may be new.
        all.filter(|n| !n.starts_with("home/.local"))
            .map(one)
            .collect()
    }

    fn backups(&self, name: &str) -> Vec<String> {
        let start = format!("{name}.hearthwire-backup-");
        let mut names = tree(&self.at("hypr"));
        names.retain(|n| n.starts_with(&start));
        names
    }
}

fn executable(p: &Path, bits: u32) {
    write(p, b"#!/bin/sh\nexit 1\n");
    chmod(p, bits);
}

fn error(code: &str) -> String {
    format!(r#"{{"ok":false,"error":"{code}"}}"#)
}

/// A status reply.
#[derive(Clone)]
struct Status {
    key: Option<&'static str>,
    conflict: &'static str,
    autostart: bool,
    bar: &'static str,
    outdated: bool,
    orphan: bool,
}

const FRESH: Status = Status {
    key: None,
    conflict: "null",
    autostart: false,
    bar: "false",
    outdated: false,
    orphan: false,
};
const BAR: Status = Status {
    bar: "true",
    ..FRESH
};

const fn bound(key: &'static str) -> Status {
    Status {
        key: Some(key),
        conflict: "false",
        ..FRESH
    }
}

impl Status {
    fn text(&self) -> String {
        let key = self.key.map_or("null".into(), |k| format!("\"{k}\""));
        format!(
            r#"{{"ok":true,"omarchy":true,"hyprland":"lua","keybind":{},"key":{key},"keyConflict":{},"autostart":{},"bar":{},"barOutdated":{},"barOrphan":{},"collectors":[]}}"#,
            self.key.is_some(),
            self.conflict,
            self.autostart,
            self.bar,
            self.outdated,
            self.orphan,
        )
    }
}

fn same(got: &str, want: &Status) {
    assert_eq!(got, want.text());
}

fn read(p: &Path) -> Vec<u8> {
    fs::read(p).unwrap()
}

// --- status ------------------------------------------------------------------------------

#[test]
fn status_on_a_fresh_omarchy() {
    let w = World::new("fresh");
    same(&w.status(), &FRESH);
    assert!(w.calls().is_empty());
    assert!(
        !w.root.join("home/.local").exists(),
        "status writes nothing"
    );
}

#[test]
fn status_names_the_hyprland_config() {
    let w = World::new("kind");
    let kind = |w: &World| w.go(&Operation::Status).unwrap().get("hyprland").cloned();
    fs::remove_file(w.config()).unwrap();
    assert_eq!(kind(&w), Some(J::str("none")));
    write(
        &w.at("hypr/hyprland.conf"),
        b"bind = SUPER, W, killactive\n",
    );
    assert_eq!(kind(&w), Some(J::str("conf")));
    symlink(w.root.join("elsewhere.lua"), w.config()).unwrap();
    assert_eq!(kind(&w), Some(J::str("lua")));
}

// --- the keybind -------------------------------------------------------------------------

#[test]
fn add_a_keybind() {
    let w = World::new("add");
    let reply = w.add(DEFAULT);
    same(&reply, &bound(DEFAULT));
    assert_eq!(read(&w.module()), default_module());
    assert_eq!(mode(&w.module()), 0o600);
    assert_eq!(read(&w.config()), with_block(STOCK));
    assert_eq!(mode(&w.config()), 0o644);
    let backup = "hyprland.lua.hearthwire-backup-20261130T123456Z";
    assert_eq!(w.backups(CONFIG_NAME), [backup]);
    assert_eq!(read(&w.at("hypr").join(backup)), STOCK);
    assert_eq!(mode(&w.at("hypr").join(backup)), 0o600);
    assert_eq!(
        String::from_utf8(read(&w.state_file())).unwrap(),
        format!(
            r#"{{"format":"hearthwire-omarchy-setup","version":1,"keybind":{{"key":"{DEFAULT}","sha256":"{}"}},"autostart":null,"bar":null}}"#,
            sha(&default_module())
        )
    );
    assert_eq!(mode(&w.state_file()), 0o600);
    assert_eq!(mode(&w.state_dir()), 0o700);
    // The binds after the looks show our bind; the last look is the status's.
    let want = [
        BINDS_CALL,
        ERRORS_CALL,
        OPTION_CALL,
        ERRORS_CALL,
        ERRORS_CALL,
        ERRORS_CALL,
        BINDS_CALL,
        BINDS_CALL,
    ];
    assert_eq!(w.calls(), want);
    assert_eq!(
        tree(&w.at("hypr")),
        ["hearthwire.lua", "hyprland.lua", backup]
    );
    assert_eq!(w.status(), reply);
    // A key and a bar entry 1.x wrote (its key order after a second change) read the same.
    let one_x = String::from_utf8(read(&w.state_file())).unwrap();
    let (a, b) = (format!(r#""key":"{DEFAULT}","#), sha(&default_module()));
    let turned = one_x
        .replace(&a, "")
        .replace(&b, &format!(r#"{b}","key":"{DEFAULT}"#));
    assert_ne!(turned, one_x);
    assert_eq!(State::parse(turned.as_bytes()), w.state());
}

#[test]
fn add_then_remove_is_byte_identical() {
    let cases: [&[u8]; 6] = [
        STOCK,
        &STOCK[..STOCK.len() - 1],
        b"",
        b"-- one line, no newline",
        b"a\r\nb\r\n",
        "\n\n\n-- caf\u{e9} \u{2603}".as_bytes(),
    ];
    let w = World::new("identical");
    // A line the user added later stays, wherever it is.
    let later: [&[u8]; 3] = [b"", b"-- added later\n", b"\n\nx = 1"];
    for original in cases {
        for more in later {
            fs::write(w.config(), original).unwrap();
            chmod(&w.config(), 0o640);
            same(&w.add(DEFAULT), &bound(DEFAULT));
            assert_eq!(read(&w.config()), with_block(original));
            fs::write(w.config(), [&with_block(original), more].concat()).unwrap();
            same(&w.remove(Item::Keybind), &FRESH);
            assert_eq!(read(&w.config()), [original, more].concat());
            assert_eq!(mode(&w.config()), 0o640);
            assert!(!w.module().exists());
            assert_eq!(w.key(), None);
        }
    }
}

#[test]
fn change_the_key() {
    let w = World::new("change");
    w.add(DEFAULT);
    same(&w.add("SUPER+CTRL+U"), &bound("SUPER+CTRL+U"));
    assert_eq!(read(&w.module()), golden_module("SUPER + CTRL + U"));
    assert_eq!(mode(&w.module()), 0o600);
    assert_eq!(read(&w.config()), with_block(STOCK), "the block stays");
    let kept = w.backups(MODULE_NAME);
    assert_eq!(kept.len(), 1);
    assert_eq!(read(&w.at("hypr").join(&kept[0])), default_module());
    assert_eq!(w.key().as_deref(), Some("SUPER+CTRL+U"));
    // The same key again: nothing but the status's look.
    let before = w.picture();
    same(&w.add("SUPER+CTRL+U"), &bound("SUPER+CTRL+U"));
    assert_eq!(w.calls(), [BINDS_CALL]);
    assert_eq!(w.picture(), before);
    same(&w.remove(Item::Keybind), &FRESH);
    assert_eq!(read(&w.config()), STOCK);
}

#[test]
fn remove_when_nothing_is_installed() {
    let w = World::new("remove-none");
    let before = w.picture();
    same(&w.remove(Item::Keybind), &FRESH);
    assert!(w.calls().is_empty());
    assert_eq!(w.picture(), before);
    assert_eq!(tree(&w.state_dir()), ["omarchy-setup.lock"]);
    assert_eq!(mode(&w.state_dir()), 0o700);
    assert_eq!(mode(&w.state_dir().join("omarchy-setup.lock")), 0o600);
}

#[test]
fn remove_handles_what_the_user_left() {
    let w = World::new("remove-odd");
    // Our module, edited: the edits are kept as a backup.
    w.add(DEFAULT);
    let edited = [default_module(), b"-- my own line\n".to_vec()].concat();
    fs::write(w.module(), &edited).unwrap();
    same(&w.remove(Item::Keybind), &FRESH);
    assert!(!w.module().exists());
    assert_eq!(read(&w.config()), STOCK);
    let kept = w.backups(MODULE_NAME);
    assert_eq!(read(&w.at("hypr").join(&kept[0])), edited);
    // The block without its module.
    w.add(DEFAULT);
    fs::remove_file(w.module()).unwrap();
    same(&w.remove(Item::Keybind), &FRESH);
    assert_eq!(read(&w.config()), STOCK);
    // The user's own hearthwire.lua stays.
    fs::write(w.module(), "-- mine, not Hearthwire's\n").unwrap();
    let before = w.picture();
    assert_eq!(w.remove(Item::Keybind), error("unsafe-file"));
    assert_eq!(w.picture(), before);
}

/// Three of ours stay; a name that is not exactly ours, and a link, are not counted.
#[test]
fn backups_keep_our_newest_three() {
    let w = World::new("backups");
    let hypr = w.at("hypr");
    write(&hypr.join("hyprland.lua.hearthwire-backup-my-own"), b"mine");
    let link = hypr.join("hyprland.lua.hearthwire-backup-19990101T000000Z");
    symlink("nowhere", &link).unwrap();
    for n in 0..4 {
        // Two pairs of runs in the same second: numbered, never sorted as the oldest.
        w.unix.set(NOW + n / 2);
        w.add(DEFAULT);
        w.remove(Item::Keybind);
    }
    let start = "hyprland.lua.hearthwire-backup-";
    let want: Vec<String> = [
        "19990101T000000Z",
        "20261130T123457Z.1",
        "20261130T123457Z.2",
        "20261130T123457Z.3",
        "my-own",
    ]
    .iter()
    .map(|n| format!("{start}{n}"))
    .collect();
    assert_eq!(w.backups(CONFIG_NAME), want);
    assert!(fs::symlink_metadata(&link).unwrap().is_symlink());
}

// --- the key -----------------------------------------------------------------------------

fn vectors(which: &str) -> Vec<String> {
    let all = parse(VECTORS, 4, Repeats::Refuse).unwrap();
    let list = all.get(which).and_then(J::as_arr).unwrap();
    let list: Vec<String> = list.iter().filter_map(J::as_str).map(Into::into).collect();
    assert!(list.len() >= 28);
    list
}

#[test]
fn golden_keys() {
    for (key, lua, mask) in [
        ("SUPER+SHIFT+U", "SUPER + SHIFT + U", 65),
        ("SUPER+CTRL+U", "SUPER + CTRL + U", 68),
        ("CTRL+ALT+1", "CTRL + ALT + 1", 12),
        ("ALT+F4", "ALT + F4", 8),
        ("CTRL+SHIFT+A", "CTRL + SHIFT + A", 5),
        (
            "SUPER+CTRL+ALT+SHIFT+Z",
            "SUPER + CTRL + ALT + SHIFT + Z",
            77,
        ),
        ("SUPER+F11", "SUPER + F11", 64),
    ] {
        let k = Key::parse(key).unwrap();
        assert_eq!(k.module(), golden_module(lua));
        assert_eq!(k.mask, mask);
        assert_eq!(k.canonical(), key);
        assert_eq!(Key::of_module(&k.module()), Some(k));
        // Taken by a bind with that mask and name, in any case.
        let low = k.name.to_lowercase();
        let bind = |mask| Bind {
            at: Some((mask, low.clone())),
            ours: false,
        };
        assert!(taken(&[bind(mask)], &[], k, false), "{key}");
        assert!(!taken(&[bind(mask ^ 1)], &[], k, false), "{key}");
    }
}

/// Every valid vector is itself again; every invalid one is `bad-key`, with no tool run, no
/// file changed and nothing of the value in the reply.
#[test]
fn the_key_grammar() {
    for key in vectors("valid") {
        assert_eq!(Key::parse(&key).unwrap().canonical(), key);
    }
    let w = World::new("bad-key");
    let before = w.picture();
    let sentinel = "SUPER+U\") os.execute(\"SENTINEL".to_owned();
    for key in vectors("invalid").into_iter().chain([sentinel]) {
        assert_eq!(w.add(&key), error("bad-key"), "{key:?}");
        assert!(w.calls().is_empty());
    }
    assert_eq!(w.add_item(Item::Keybind), error("bad-key"));
    assert_eq!(w.picture(), before);
}

#[test]
fn a_taken_key_changes_nothing() {
    let w = World::new("taken");
    let before = w.picture();
    // Close window; a lower-case name; a function key; a private browser; then the digits,
    // which are always Omarchy's workspace keys.
    for key in [
        "SUPER+W",
        "SUPER+CTRL+E",
        "SUPER+ALT+SHIFT+F5",
        "SUPER+SHIFT+B",
        "SUPER+0",
        "SUPER+CTRL+ALT+5",
    ] {
        assert_eq!(w.add(key), error("key-taken"), "{key}");
        assert_eq!(w.calls(), [BINDS_CALL]);
        assert_eq!(w.picture(), before);
    }
    // A key code, a string or a bool as the mask, or no object: never a clash. A digit
    // without SUPER is free.
    for key in [
        "SUPER+SHIFT+H",
        "SUPER+SHIFT+J",
        "SUPER+U",
        "CTRL+ALT+1",
        "ALT+0",
    ] {
        assert!(w.add(key).contains(&format!(r#""key":"{key}""#)), "{key}");
    }
    let before = w.picture();
    assert_eq!(w.add("SUPER+W"), error("key-taken"));
    assert_eq!(w.picture(), before, "the installed key stays");
}

/// The default key installs even when it is taken, and the status says so.
#[test]
fn the_default_key_only_warns() {
    let w = World::new("default-key");
    *w.binds.borrow_mut() = r#"[{"modmask":76,"key":"u","description":"Other"}]"#.into();
    let conflict = Status {
        conflict: "true",
        ..bound(DEFAULT_KEY)
    };
    same(&w.add(DEFAULT_KEY), &conflict);
    assert_eq!(read(&w.module()), golden_module("SUPER + CTRL + ALT + U"));
}

#[test]
fn a_conflict_with_the_installed_key_is_reported() {
    let w = World::new("conflict");
    w.add(DEFAULT);
    w.loads(Loads::Fixed);
    let ours = r#"{"modmask":65,"key":"U","description":"Hearthwire"}"#;
    let mine = r#"{"modmask":65,"key":"u","description":"Mine"}"#;
    let other = r#"{"modmask":64,"key":"U","description":"Hearthwire"}"#;
    for (list, want) in [
        (vec![ours], "false"),
        (vec![], "false"),
        (vec![ours, mine], "true"),
        (vec![mine], "true"),
        (vec![ours, ours], "true"),
        (vec![other], "false"),
    ] {
        *w.binds.borrow_mut() = format!("[{}]", list.join(","));
        let want = Status {
            conflict: want,
            ..bound(DEFAULT)
        };
        same(&w.status(), &want);
    }
    let cannot_tell = Status {
        conflict: "null",
        ..bound(DEFAULT)
    };
    w.fails(BINDS_CALL, 1);
    same(&w.status(), &cannot_tell);
    w.fix();
    fs::remove_file(w.root.join("bin/hyprctl")).unwrap();
    same(&w.status(), &cannot_tell);
}

// --- a change is undone ------------------------------------------------------------------

/// The user's bytes and mode are back, our module is gone or the old one is back.
fn undone(w: &World, had: Option<&str>) {
    let (config, module) = match had {
        None => (STOCK.to_vec(), None),
        Some(lua) => (with_block(STOCK), Some(golden_module(lua))),
    };
    assert_eq!(read(&w.config()), config);
    assert_eq!(mode(&w.config()), 0o644);
    assert_eq!(fs::read(w.module()).ok(), module);
    assert_eq!(w.key().is_some(), had.is_some());
    let names = tree(&w.at("hypr"));
    assert!(names.iter().all(|n| !n.contains(".tmp")), "{names:?}");
}

#[test]
fn a_new_config_error_restores() {
    let w = World::new("restore");
    // A two-line syntax error, a runtime error, one that shows only at the third look.
    for (text, from) in [(SYNTAX, 0), (RUNTIME, 0), (RUNTIME, 4)] {
        w.breaks(text, "", from);
        assert_eq!(w.add(DEFAULT), error("config-error-restored"));
        undone(&w, None);
        assert_eq!(w.count_of(RELOAD), 0, "never on top of Hyprland's own");
        same(&w.status(), &FRESH);
    }
    w.fix();
    w.add(DEFAULT);
    w.breaks(RUNTIME, "SUPER + CTRL + U", 0);
    assert_eq!(w.add("SUPER+CTRL+U"), error("config-error-restored"));
    undone(&w, Some("SUPER + SHIFT + U"));
    same(&w.status(), &bound(DEFAULT));
}

#[test]
fn an_error_from_before_is_not_ours() {
    let w = World::new("user-error");
    *w.errors.borrow_mut() = USER.into();
    same(&w.add(DEFAULT), &bound(DEFAULT));
    w.remove(Item::Keybind);
    // The same line once more is new.
    w.breaks(USER, "", 0);
    assert_eq!(w.add(DEFAULT), error("config-error-restored"));
    undone(&w, None);
    // Unreadable error lines after the change.
    w.fix();
    w.fails(ERRORS_CALL, 2);
    assert_eq!(w.add(DEFAULT), error("os-error"));
    undone(&w, None);
}

/// A state file that can't be written: nothing is left unrecorded.
#[test]
fn a_failed_state_write_undoes_the_change() {
    let w = World::new("state-write");
    w.off();
    let block = |w: &World| {
        let (file, aside) = (w.state_file(), w.root.join("aside"));
        w.during(ERRORS_CALL, move || {
            if !file.is_dir() {
                let _ = fs::rename(&file, &aside);
                fs::create_dir(&file).unwrap();
            }
        });
    };
    let restore = |w: &World| {
        w.fix();
        fs::remove_dir(w.state_file()).unwrap();
        let _ = fs::rename(w.root.join("aside"), w.state_file());
    };
    block(&w);
    assert_eq!(w.add(DEFAULT), error("os-error"));
    assert_eq!(w.calls().last().unwrap(), RELOAD);
    restore(&w);
    undone(&w, None);
    w.add(DEFAULT);
    block(&w);
    assert_eq!(w.add("SUPER+CTRL+U"), error("os-error"));
    restore(&w);
    undone(&w, Some("SUPER + SHIFT + U"));
    assert_eq!(w.key().as_deref(), Some(DEFAULT));
}

/// hyprland.lua swapped for a link during the check: its restore fails, the module goes.
#[test]
fn a_failed_restore_still_removes_the_module() {
    let w = World::new("failed-restore");
    w.off();
    w.breaks(RUNTIME, "", 0);
    let (config, moved) = (w.config(), w.at("hypr/moved.lua"));
    w.during(RELOAD, move || {
        if !moved.exists() {
            fs::rename(&config, &moved).unwrap();
            symlink(&moved, &config).unwrap();
        }
    });
    assert_eq!(w.add(DEFAULT), error("config-error-restored"));
    assert!(!w.module().exists());
    assert_eq!(w.calls().last().unwrap(), RELOAD);
    assert_eq!(read(&w.at("hypr/moved.lua")), with_block(STOCK));
}

// --- refusals ----------------------------------------------------------------------------

#[test]
fn unsafe_files_are_refused() {
    let big = vec![b'-'; 1024 * 1024 + 1];
    let marker = [
        STOCK,
        b"-- >>> hearthwire (remove: hearthwire --omarchy-setup remove --keybind) >>>\n",
    ]
    .concat();
    let end = [STOCK, b"-- <<< hearthwire <<<\n"].concat();
    let stray = [with_block(STOCK).as_slice(), b"-- <<< hearthwire <<<\n"].concat();
    let relink = |p: &Path, to: &Path| {
        fs::rename(p, to).unwrap();
        symlink(to, p).unwrap();
    };
    type Break<'a> = &'a dyn Fn(&World);
    let cases: [(&str, Break<'_>); 11] = [
        ("a linked config", &|w| {
            relink(&w.config(), &w.root.join("dot"));
        }),
        ("a linked folder", &|w| {
            relink(&w.at("hypr"), &w.root.join("dot"));
        }),
        ("a group-writable folder", &|w| chmod(&w.at("hypr"), 0o775)),
        ("a world-writable folder", &|w| chmod(&w.at("hypr"), 0o757)),
        ("an oversized config", &|w| write(&w.config(), &big)),
        ("a module of the user's", &|w| {
            write(&w.module(), b"-- mine\n");
        }),
        ("a linked module", &|w| {
            symlink("nowhere", w.module()).unwrap();
        }),
        ("a marker without the block", &|w| {
            write(&w.config(), &marker);
        }),
        ("an end marker", &|w| write(&w.config(), &end)),
        ("the block and a stray marker", &|w| {
            write(&w.config(), &stray);
        }),
        ("a folder as config", &|w| {
            fs::remove_file(w.config()).unwrap();
            fs::create_dir(w.config()).unwrap();
        }),
    ];
    for (name, act) in cases {
        let w = World::new("refused");
        act(&w);
        let before = w.picture();
        assert_eq!(w.add(DEFAULT), error("unsafe-file"), "{name}");
        assert_eq!(w.picture(), before, "{name}");
        assert!(w.calls().is_empty(), "{name}");
    }
}

/// Another user's files: the config folder's base already, before anything is read.
#[test]
fn a_strangers_folder_is_refused() {
    let mut w = World::new("stranger");
    w.env = as_stranger(&w.env);
    let before = tree(&w.root);
    for op in [
        Operation::Add(Item::Keybind, Some(DEFAULT.into())),
        Operation::Add(Item::Autostart, None),
        Operation::Remove(Item::Bar),
    ] {
        // The state folder's base is the first to be a stranger's.
        fs::create_dir_all(w.root.join("home/.local/state")).unwrap();
        assert_eq!(w.reply(&op), error("unsafe-file"));
        fs::remove_dir_all(w.root.join("home/.local")).unwrap();
        assert_eq!(tree(&w.root), before);
    }
    // Neither the user's nor root's: not Omarchy, and no package.
    let omarchy = w.root.join("omarchy");
    let me = Owner::current();
    assert!(trusted_folder(&omarchy, me).is_some());
    assert!(trusted_folder(&omarchy, w.env.owner).is_none());
}

#[test]
fn edited_files_are_refused() {
    let w = World::new("edited");
    w.add(DEFAULT);
    fs::write(w.module(), [default_module(), b"-- x\n".to_vec()].concat()).unwrap();
    let before = w.picture();
    assert_eq!(w.add("SUPER+CTRL+U"), error("unsafe-file"));
    assert_eq!(w.picture(), before);
    fs::write(w.module(), default_module()).unwrap();
    let edited = String::from_utf8(with_block(STOCK)).unwrap();
    let edited = edited.replace("require(\"hypr.hearth", "-- require(\"hypr.hearth");
    for config in [edited.into_bytes(), with_block(&with_block(STOCK))] {
        fs::write(w.config(), config).unwrap();
        let before = w.picture();
        assert_eq!(w.remove(Item::Keybind), error("unsafe-file"));
        assert_eq!(w.picture(), before);
    }
}

/// No backup, no change (here: a clock no backup name can hold).
#[test]
fn a_backup_comes_before_any_change() {
    let w = World::new("no-backup");
    w.unix.set(i64::MAX);
    let before = w.picture();
    assert_eq!(w.add(DEFAULT), error("os-error"));
    assert_eq!(w.picture(), before);
}

#[test]
fn not_omarchy() {
    type Break<'a> = &'a dyn Fn(&mut World);
    let cases: [(&str, bool, Break<'_>); 7] = [
        ("no config", true, &|w| fs::remove_file(w.config()).unwrap()),
        ("only hyprland.conf", true, &|w| {
            fs::rename(w.config(), w.at("hypr/hyprland.conf")).unwrap();
        }),
        ("missing", false, &|w| {
            fs::remove_dir(w.root.join("omarchy")).unwrap();
        }),
        ("a link", false, &|w| {
            fs::rename(w.root.join("omarchy"), w.root.join("real")).unwrap();
            symlink("real", w.root.join("omarchy")).unwrap();
        }),
        ("writable", false, &|w| {
            chmod(&w.root.join("omarchy"), 0o775);
        }),
        ("a file", false, &|w| {
            fs::remove_dir(w.root.join("omarchy")).unwrap();
            write(&w.root.join("omarchy"), b"");
        }),
        ("dots", false, &|w| {
            let path = format!("{}/omarchy/../omarchy", w.root.display());
            w.set("OMARCHY_PATH", &path);
        }),
    ];
    for (name, omarchy, act) in cases {
        let mut w = World::new("not-omarchy");
        act(&mut w);
        let before = w.picture();
        assert_eq!(w.add(DEFAULT), error("not-omarchy"), "{name}");
        assert_eq!(w.picture(), before, "{name}");
        assert!(w.calls().is_empty());
        let shown = w.go(&Operation::Status).unwrap();
        assert_eq!(shown.get("omarchy"), Some(&J::Bool(omarchy)), "{name}");
    }
}

#[test]
fn omarchy_path_resolution() {
    let mut w = World::new("resolution");
    let there = |w: &World| {
        let shown = w.go(&Operation::Status).unwrap();
        shown.get("omarchy").and_then(J::as_bool).unwrap()
    };
    let path = w.root.join("omarchy").display().to_string();
    w.set("OMARCHY_PATH", &format!("{path}/"));
    assert!(there(&w), "a trailing slash is the same folder");
    for value in ["/", "//", "/./", ".."] {
        w.set("OMARCHY_PATH", value);
        assert!(!there(&w), "{value}");
    }
    // Not absolute: the default place.
    w.places.omarchy = path.into();
    for value in ["relative/omarchy", "", "~/omarchy"] {
        w.set("OMARCHY_PATH", value);
        assert!(there(&w), "{value}");
    }
    assert_eq!(Places::default().omarchy, Path::new("/usr/share/omarchy"));
}

#[test]
fn a_failing_or_missing_hyprctl_changes_nothing() {
    let w = World::new("hyprctl");
    let before = w.picture();
    let refused = |w: &World| {
        assert_eq!(w.add(DEFAULT), error("os-error"));
        assert_eq!(w.picture(), before);
        w.fix();
    };
    w.fails(BINDS_CALL, 1);
    refused(&w);
    w.slow(BINDS_CALL, 5.0);
    refused(&w);
    assert_eq!(w.ended.get(), ms(5300), "its own limit");
    let huge = format!("[{}{{}}]", "{},".repeat(400_000));
    for text in [huge.as_str(), "[{", "{}", ""] {
        *w.binds.borrow_mut() = text.into();
        refused(&w);
    }
    fs::remove_file(w.root.join("bin/hyprctl")).unwrap();
    let before = w.picture();
    assert_eq!(w.add(DEFAULT), error("missing-tool"));
    assert_eq!(w.picture(), before);
}

#[test]
fn a_busy_lock_or_a_linked_state_folder() {
    let w = World::new("lock");
    fs::create_dir_all(w.state_dir()).unwrap();
    let held = fs::File::create(w.state_dir().join(LOCK_NAME)).unwrap();
    held.lock().unwrap();
    assert_eq!(w.add(DEFAULT), error("os-error"));
    assert_eq!(w.ended.get(), LOCK_WAIT);
    assert!(w.calls().is_empty() && !w.module().exists());
    drop(held);
    fs::remove_dir_all(w.state_dir()).unwrap();
    let elsewhere = w.root.join("elsewhere");
    fs::create_dir(&elsewhere).unwrap();
    symlink(&elsewhere, w.state_dir()).unwrap();
    assert_eq!(w.add(DEFAULT), error("unsafe-file"));
    assert!(tree(&elsewhere).is_empty() && !w.module().exists());
    // A link in place of the lock file.
    fs::remove_file(w.state_dir()).unwrap();
    fs::create_dir(w.state_dir()).unwrap();
    symlink(elsewhere.join("x"), w.state_dir().join(LOCK_NAME)).unwrap();
    assert_eq!(w.add(DEFAULT), error("unsafe-file"));
    assert!(tree(&elsewhere).is_empty());
}

#[test]
fn a_killed_runs_temporaries_are_swept() {
    let w = World::new("temporaries");
    let hex = "0123456789abcdef";
    let old = [
        w.at(&format!("hypr/.hyprland.lua.hearthwire-{hex}.tmp")),
        w.at(&format!("hypr/.hearthwire.lua.hearthwire-{hex}.tmp")),
        w.at(&format!("autostart/.{DESKTOP_NAME}.hearthwire-{hex}.tmp")),
        w.state_dir().join(format!(".{STATE_NAME}.{hex}.tmp")),
    ];
    let not_ours = w.at(&format!("hypr/.other.lua.hearthwire-{hex}.tmp"));
    for p in old.iter().chain([&not_ours]) {
        write(p, b"x");
    }
    chmod(&w.at("autostart"), 0o700);
    w.remove(Item::Autostart);
    assert!(old.iter().all(|p| !p.exists()) && not_ours.exists());
    // Exactly the names `setup_temp` makes.
    let made = setup_temp(CONFIG_NAME).unwrap();
    assert!(is_setup_temporary(&made) && made.starts_with(".hyprland.lua.hearthwire-"));
}

#[test]
fn xdg_folders_are_used_only_when_absolute() {
    let mut w = World::new("xdg");
    let other = w.root.join("other");
    write(&other.join("hypr/hyprland.lua"), b"-- xdg\n");
    chmod(&other.join("hypr"), 0o755);
    w.set("XDG_CONFIG_HOME", &other.display().to_string());
    w.set("XDG_STATE_HOME", &w.root.join("st").display().to_string());
    // The model reads the home's files, so Hyprland "never loads" this one: undone there.
    assert_eq!(w.add(DEFAULT), error("os-error"));
    assert_eq!(read(&other.join("hypr/hyprland.lua")), b"-- xdg\n");
    assert_eq!(tree(&other.join("hypr")).len(), 2, "with its backup");
    assert!(w.root.join("st/hearthwire/omarchy-setup.lock").exists());
    assert_eq!(read(&w.config()), STOCK);
    w.set("XDG_CONFIG_HOME", "relative");
    w.set("XDG_STATE_HOME", "relative");
    same(&w.add(DEFAULT), &bound(DEFAULT));
    assert!(w.state_file().exists());
}

// --- adoption ----------------------------------------------------------------------------

#[test]
fn our_own_leftovers_are_adopted() {
    // Our block without its module: made again, the block and its file stay as they are.
    let w = World::new("adopt");
    fs::write(w.config(), with_block(STOCK)).unwrap();
    same(&w.add(DEFAULT), &bound(DEFAULT));
    assert_eq!(read(&w.config()), with_block(STOCK));
    assert_eq!(read(&w.module()), default_module());
    assert!(w.backups(CONFIG_NAME).is_empty(), "not changed, no backup");
    fs::remove_file(w.module()).unwrap();
    w.breaks(SYNTAX, "", 0);
    assert_eq!(w.add(DEFAULT), error("config-error-restored"));
    assert_eq!(read(&w.config()), with_block(STOCK));
    assert!(!w.module().exists());
    w.fix();
    // A kill between our writes and the state file.
    w.add(DEFAULT);
    fs::remove_file(w.state_file()).unwrap();
    same(&w.add(DEFAULT), &bound(DEFAULT));
    assert_eq!(w.key().as_deref(), Some(DEFAULT));
    // A state entry of another key (a killed change): the module says which it is.
    let text = String::from_utf8(read(&w.state_file())).unwrap();
    let other = sha(&golden_module("SUPER + J"));
    let text = text
        .replace(DEFAULT, "SUPER+J")
        .replace(&sha(&default_module()), &other);
    fs::write(w.state_file(), text).unwrap();
    same(&w.add("SUPER+CTRL+U"), &bound("SUPER+CTRL+U"));
    // Not exactly ours: refused.
    let ours = String::from_utf8(default_module()).unwrap();
    for odd in [
        format!("{ours}-- edited\n"),
        ours.replace("SUPER + SHIFT", "SHIFT + SUPER"),
        ours.replacen("center = true", "center = false", 1),
    ] {
        let w = World::new("not-adopted");
        fs::write(w.config(), with_block(STOCK)).unwrap();
        fs::write(w.module(), odd).unwrap();
        let before = w.picture();
        assert_eq!(w.add(DEFAULT), error("unsafe-file"));
        assert_eq!(w.picture(), before);
    }
}

// --- autostart ---------------------------------------------------------------------------

const ON: Status = Status {
    autostart: true,
    ..FRESH
};

/// The bytes 1.x writes.
const DESKTOP_1X: &str = "[Desktop Entry]\nType=Application\nName=Hearthwire\nExec=/usr/bin/hearthwire-hyprland --background\nIcon=hearthwire\nX-Hearthwire-Managed=true\n";

#[test]
fn autostart_add_and_remove() {
    let w = World::new("autostart");
    for _ in 0..2 {
        same(&w.add_item(Item::Autostart), &ON);
        assert_eq!(read(&w.desktop()), DESKTOP_1X.as_bytes());
        assert_eq!(mode(&w.desktop()), 0o600);
        assert_eq!(mode(&w.at("autostart")), 0o700);
        assert_eq!(w.state().autostart, Some(sha(DESKTOP_1X.as_bytes())));
    }
    for _ in 0..2 {
        same(&w.remove(Item::Autostart), &FRESH);
        assert!(!w.desktop().exists() && w.at("autostart").is_dir());
        assert_eq!(w.state().autostart, None);
    }
    assert!(w.calls().is_empty());
    // An existing folder keeps its mode and its other files; the same bytes are adopted.
    chmod(&w.at("autostart"), 0o755);
    write(&w.at("autostart/other.desktop"), b"x");
    write(&w.desktop(), DESKTOP_1X.as_bytes());
    same(&w.add_item(Item::Autostart), &ON);
    assert_eq!(mode(&w.at("autostart")), 0o755);
    assert_eq!(
        tree(&w.at("autostart")),
        ["hearthwire-hyprland.desktop", "other.desktop"]
    );
}

#[test]
fn autostart_needs_no_omarchy_and_no_hyprctl() {
    let mut w = World::new("autostart-alone");
    fs::remove_dir_all(w.root.join("bin")).unwrap();
    w.set("OMARCHY_PATH", "/nowhere/omarchy");
    assert!(w.add_item(Item::Autostart).contains(r#""autostart":true"#));
}

/// A file that came after the look is never replaced.
#[test]
fn a_new_file_never_replaces_one() {
    let w = World::new("exclusive");
    let dir = w.env.open(&w.root, &["x"], true).unwrap().unwrap();
    create_exclusive(&dir, "f", b"ours").unwrap();
    assert_eq!(create_exclusive(&dir, "f", b"newer"), Err(UNSAFE));
    assert_eq!(read(&w.root.join("x/f")), b"ours");
    assert_eq!(tree(&w.root.join("x")), ["f"]);
}

#[test]
fn autostart_refuses_what_is_not_ours() {
    let w = World::new("autostart-foreign");
    let refused = |w: &World| {
        let before = w.picture();
        assert_eq!(w.remove(Item::Autostart), error("unsafe-file"));
        assert_eq!(w.add_item(Item::Autostart), error("unsafe-file"));
        assert_eq!(w.picture(), before);
    };
    fs::create_dir(w.at("autostart")).unwrap();
    chmod(&w.at("autostart"), 0o700);
    // Someone's file; then ours, edited.
    write(&w.desktop(), b"[Desktop Entry]\nExec=other\n");
    refused(&w);
    fs::remove_file(w.desktop()).unwrap();
    w.add_item(Item::Autostart);
    write(
        &w.desktop(),
        format!("{DESKTOP_1X}X-Edited=true\n").as_bytes(),
    );
    refused(&w);
    // A link, even to the right bytes.
    fs::rename(w.desktop(), w.root.join("target")).unwrap();
    write(&w.root.join("target"), DESKTOP_1X.as_bytes());
    symlink(w.root.join("target"), w.desktop()).unwrap();
    refused(&w);
    // An open folder, a linked one.
    fs::remove_file(w.desktop()).unwrap();
    chmod(&w.at("autostart"), 0o777);
    refused(&w);
    fs::rename(w.at("autostart"), w.root.join("auto")).unwrap();
    chmod(&w.root.join("auto"), 0o700);
    symlink(w.root.join("auto"), w.at("autostart")).unwrap();
    refused(&w);
    // An older release's file, as the state names it, is ours: rewritten.
    let w = World::new("autostart-older");
    w.add_item(Item::Autostart);
    let old = DESKTOP_1X.replace("Icon=hearthwire", "Icon=hearthwire-old");
    let state = String::from_utf8(read(&w.state_file())).unwrap();
    let state = state.replace(&sha(DESKTOP_1X.as_bytes()), &sha(old.as_bytes()));
    fs::write(w.state_file(), state).unwrap();
    fs::write(w.desktop(), old).unwrap();
    same(&w.add_item(Item::Autostart), &ON);
    assert_eq!(read(&w.desktop()), DESKTOP_1X.as_bytes());
}

// --- collectors --------------------------------------------------------------------------

/// Looked at, never opened: the ones in Omarchy's folder can't even be read here.
#[test]
fn omarchys_collectors() {
    let w = World::new("collectors");
    let theirs = w.root.join("omarchy/bin");
    executable(&w.root.join("bin/omarchy-agent-usage-claude"), 0o755);
    executable(&theirs.join("omarchy-agent-usage-agy"), 0o111);
    executable(&theirs.join("omarchy-agent-usage-grok"), 0o111);
    executable(&theirs.join("omarchy-agent-usage-codex"), 0o644);
    fs::create_dir(theirs.join("omarchy-agent-usage-cursor")).unwrap();
    executable(&theirs.join("omarchy-agent-usage-antigravity"), 0o755);
    executable(&theirs.join("omarchy-agent-usage-qwen"), 0o755);
    let list = r#""collectors":["claude","antigravity","grok"]}"#;
    assert!(w.status().ends_with(list));
    chmod(&w.root.join("omarchy"), 0o775);
    assert!(w.status().ends_with(r#""collectors":["claude"]}"#));
}

// --- the menu ----------------------------------------------------------------------------

fn add_menu(w: &World, text: impl Into<Vec<u8>>) {
    executable(&w.root.join("bin").join(MENU_TOOL), 0o755);
    *w.menu.borrow_mut() = Some((text.into(), 0));
    *w.binds.borrow_mut() = "[]".into();
}

#[test]
fn menu_lines() {
    let bind = |mask, key: &str, ours| {
        Some(Bind {
            at: Some((mask, key.into())),
            ours,
        })
    };
    for (line, want) in [
        (
            "SUPER + K                  Keybindings",
            bind(64, "k", false),
        ),
        ("SUPER + RETURN\tTerminal", bind(64, "return", false)),
        (
            "SUPER SHIFT + U          \u{2192} A Lua bind",
            bind(65, "u", false),
        ),
        ("SUPER + SHIFT + U -> Hearthwire", bind(65, "u", true)),
        ("super ctrl + u => Hearthwire", bind(68, "u", true)),
        ("SUPER + Y \u{2192} Hearthwire", bind(64, "y", true)),
        ("SUPER + Y  Hearthwire", bind(64, "y", true)),
        (
            "SUPER + K  Keybindings -> not a key part",
            bind(64, "k", false),
        ),
        ("XF86AudioMute  Mute", bind(0, "xf86audiomute", false)),
        // Skipped: two parts, an unknown or repeated modifier, an odd key, nothing at all.
        (
            "SUPER\tCTRL + J\tnot a combination",
            bind(0, "super", false),
        ),
        ("HYPER + U          unknown", None),
        ("SUPER + SUPER + U  twice", None),
        ("SUPER + <U>        odd key", None),
        ("SUPER + + U        gap", None),
        ("SUPER +            none", None),
        ("", None),
        ("just some words here", None),
    ] {
        assert_eq!(menu_line(line), want, "{line:?}");
    }
}

#[test]
fn a_key_the_menu_lists_is_taken() {
    let mut w = World::new("menu");
    // The tool gets the checked path (asserted in the model), not this spelling.
    w.set("OMARCHY_PATH", &format!("{}/omarchy/", w.root.display()));
    add_menu(
        &w,
        "SUPER SHIFT + U    \u{2192} A Lua bind\nSUPER + K    Keybindings\n",
    );
    let before = w.picture();
    for key in [DEFAULT, "SUPER+K"] {
        assert_eq!(w.add(key), error("key-taken"));
        assert_eq!(w.calls(), [BINDS_CALL, MENU]);
    }
    assert_eq!(w.picture(), before);
    same(&w.add("SUPER+CTRL+U"), &bound("SUPER+CTRL+U"));
    // Our own line counts once, whatever is around it.
    let (ours, mine) = (
        "SUPER CTRL + U   \u{2192} Hearthwire\n",
        "CTRL SUPER + U   \u{2192} Mine\n",
    );
    for (text, conflict) in [
        (ours.to_owned(), "false"),
        (format!("{ours}{mine}"), "true"),
        (format!("{mine}{ours}"), "true"),
        (format!("{ours}SUPER + U  \u{2192} Other\n"), "false"),
    ] {
        *w.menu.borrow_mut() = Some((text.into_bytes(), 0));
        let want = Status {
            conflict,
            ..bound("SUPER+CTRL+U")
        };
        same(&w.status(), &want);
    }
}

/// Failing, garbled, slow or endless: ignored, the other checks still count. One planted in
/// Omarchy's folder never runs (the model asserts the path).
#[test]
fn without_a_working_menu_the_other_checks_count() {
    let line = "SUPER + SHIFT + U    listed\n";
    let huge = format!("{line}{}", "SUPER + K    padding\n".repeat(16_000));
    for (n, text) in [
        line.as_bytes(),
        b"SUPER + SHIFT + U  \xff\n",
        huge.as_bytes(),
        b"",
    ]
    .into_iter()
    .enumerate()
    {
        let w = World::new("menu-broken");
        add_menu(&w, text);
        match n {
            0 => w.fails(MENU, 1),
            2 => assert!(huge.len() > MAX_MENU),
            3 => w.slow(MENU, 99.0),
            _ => {}
        }
        assert_eq!(w.add("SUPER+3"), error("key-taken"));
        same(&w.add(DEFAULT), &bound(DEFAULT));
    }
    let w = World::new("menu-planted");
    *w.binds.borrow_mut() = "[]".into();
    executable(&w.root.join("omarchy/bin").join(MENU_TOOL), 0o755);
    same(&w.add(DEFAULT), &bound(DEFAULT));
    assert_eq!(w.count_of(MENU), 0);
}

// --- reloads -----------------------------------------------------------------------------

/// Add, change, remove, an undone add, an add again, an undone change and a remove.
fn every_change(w: &World, mut each: impl FnMut(&str, &str)) {
    let bad = error("config-error-restored");
    let steps: [(&str, String); 7] = [
        ("add", bound(DEFAULT).text()),
        ("change", bound("SUPER+CTRL+U").text()),
        ("remove", FRESH.text()),
        ("undone add", bad.clone()),
        ("add again", bound(DEFAULT).text()),
        ("undone change", bad),
        ("remove again", FRESH.text()),
    ];
    for (name, want) in steps {
        w.fix();
        if name.starts_with("undone") {
            w.breaks(RUNTIME, "", 0);
        }
        if name == "undone change" {
            w.breaks(RUNTIME, "SUPER + CTRL + U", 0);
        }
        let reply = if name.starts_with("remove") {
            w.remove(Item::Keybind)
        } else if name.ends_with("change") {
            w.add("SUPER+CTRL+U")
        } else {
            w.add(DEFAULT)
        };
        assert_eq!(reply, want, "{name}");
        each(name, &reply);
    }
    undone(w, None);
}

/// Auto-reload on: no reload of ours after any change or undo. Off: one per change, and one
/// more after an undo. Two triggers are never closer than the gap.
#[test]
fn reloads_are_sent_only_when_needed_and_spaced() {
    let w = World::new("reloads");
    for off in [false, true] {
        if off {
            w.off();
        }
        every_change(&w, |name, _| {
            let want = match (off, name.starts_with("undone")) {
                (false, _) => 0,
                (true, undone) => 1 + usize::from(undone),
            };
            assert_eq!(w.count_of(RELOAD), want, "{name}");
            if want == 2 {
                assert_eq!(w.calls().last().unwrap(), RELOAD);
            }
            let triggers = w.triggers.borrow();
            for pair in triggers.windows(2) {
                assert!(pair[1].0 - pair[0].0 >= WRITE_GAP, "{name}: {pair:?}");
            }
            if name.starts_with("remove") {
                let what: Vec<_> = triggers.iter().map(|t| t.1).take(2).collect();
                assert_eq!(what, ["config", "module gone"]);
            }
            // Auto-reload is asked for once, before the first write.
            assert_eq!(w.count_of(OPTION_CALL), 1, "{name}");
        });
    }
    // Before the first write: the question can still see the old files.
    let w = World::new("option-first");
    let module = w.module();
    w.during(OPTION_CALL, move || assert!(!module.exists()));
    w.add(DEFAULT);
}

#[test]
fn an_unclear_auto_reload_counts_as_off() {
    let on = AUTO_ON;
    let w = World::new("option");
    let check = |w: &World, name: &str, want: usize| {
        same(&w.add(DEFAULT), &bound(DEFAULT));
        assert_eq!(w.count_of(RELOAD), want, "{name}");
        w.fix();
        w.remove(Item::Keybind);
    };
    for (text, want) in [
        (on, 0),
        (AUTO_OFF, 1),
        (
            r#"{"option":"misc:disable_autoreload","int":0,"set":false}"#,
            0,
        ),
        (
            r#"{"option":"misc:disable_autoreload","int":1,"set":true}"#,
            1,
        ),
        ("no such option", 1),
        ("", 1),
        (r#"{"option":"misc:vfr","bool":false,"set":false}"#, 1),
        (r#"{"option":"misc:disable_autoreload","set":false}"#, 1),
        (r#"{"option":"misc:disable_autoreload","bool":"false"}"#, 1),
        (
            r#"{"option":"misc:disable_autoreload","int":2,"set":true}"#,
            1,
        ),
        (r#"[{"option":"misc:disable_autoreload","bool":false}]"#, 1),
        (
            r#"{"option":"misc:disable_autoreload","bool":false,"x":[[[[[]]]]]}"#,
            1,
        ),
    ] {
        *w.option.borrow_mut() = text.into();
        check(&w, text, want);
    }
    *w.option.borrow_mut() = on.into();
    w.fails(OPTION_CALL, 1);
    check(&w, "exit 1", 1);
    w.slow(OPTION_CALL, 9.0);
    check(&w, "slow", 1);
}

/// Hyprland loads our module only at a reload: exactly one of ours, then it is there.
#[test]
fn a_change_loaded_only_at_a_reload_gets_one() {
    let w = World::new("late-load");
    w.loads(Loads::Reload);
    same(&w.add(DEFAULT), &bound(DEFAULT));
    assert_eq!(w.count_of(RELOAD), 1);
    same(&w.add("SUPER+CTRL+U"), &bound("SUPER+CTRL+U"));
    assert_eq!(w.count_of(RELOAD), 1);
    same(&w.remove(Item::Keybind), &FRESH);
    assert_eq!(w.count_of(RELOAD), 1);
    // An error that shows only after that reload.
    w.add(DEFAULT);
    w.breaks(RUNTIME, "SUPER + CTRL + U", 0);
    assert_eq!(w.add("SUPER+CTRL+U"), error("config-error-restored"));
    assert_eq!(w.calls().last().unwrap(), RELOAD);
    undone(&w, Some("SUPER + SHIFT + U"));
}

#[test]
fn a_change_hyprland_never_loads_is_undone() {
    let w = World::new("never");
    let twice = |w: &World| {
        assert_eq!(w.count_of(RELOAD), 2, "the second look's and the undo's");
        assert_eq!(w.calls().last().unwrap(), RELOAD);
    };
    w.loads(Loads::Never);
    assert_eq!(w.add(DEFAULT), error("os-error"));
    twice(&w);
    undone(&w, None);
    w.loads(Loads::Disk);
    w.add(DEFAULT);
    w.loads(Loads::Never);
    assert_eq!(w.add("SUPER+CTRL+U"), error("os-error"));
    twice(&w);
    undone(&w, Some("SUPER + SHIFT + U"));
    // A remove stays done, but says so.
    assert_eq!(w.remove(Item::Keybind), error("os-error"));
    assert_eq!(w.count_of(RELOAD), 1);
    undone(&w, None);
    same(&w.status(), &FRESH);
    // Another bind at our key is not ours.
    *w.binds.borrow_mut() = r#"[{"modmask":76,"key":"u","description":"Other"}]"#.into();
    w.loads(Loads::Never);
    assert_eq!(w.add(DEFAULT_KEY), error("os-error"));
    undone(&w, None);
    // An edited module's key is unknown: any bind of ours still shown counts.
    w.loads(Loads::Disk);
    *w.binds.borrow_mut() = "[]".into();
    w.add(DEFAULT);
    w.loads(Loads::Never);
    let edited = [default_module(), b"-- edited\n".to_vec()].concat();
    fs::write(w.module(), edited).unwrap();
    assert_eq!(w.remove(Item::Keybind), error("os-error"));
    undone(&w, None);
}

/// Hyprland lists our bind without a key name or a whole-number modmask (as it lists Lua
/// functions): at no key, but still ours, so an edited module's remove is not done yet.
#[test]
fn a_bind_of_ours_without_a_key_is_still_ours() {
    for (i, odd) in [
        r#""modmask":0,"key":"""#,
        r#""modmask":65,"key":null"#,
        r#""modmask":65"#,
        r#""modmask":65.0,"key":"U""#,
        r#""key":"U""#,
    ]
    .iter()
    .enumerate()
    {
        let w = World::new(&format!("keyless-{i}"));
        let listed = |name: &str| format!(r#"[7,{{{odd},"description":"{name}"}}]"#);
        let edited = [default_module(), b"-- edited\n".to_vec()].concat();
        // The module's own key is known: nothing of ours is at it any more.
        w.add(DEFAULT);
        *w.binds.borrow_mut() = listed("Hearthwire");
        same(&w.remove(Item::Keybind), &FRESH);
        // An edited module's key is not.
        *w.binds.borrow_mut() = "[]".into();
        w.add(DEFAULT);
        fs::write(w.module(), &edited).unwrap();
        *w.binds.borrow_mut() = listed("Hearthwire");
        assert_eq!(w.remove(Item::Keybind), error("os-error"), "{odd}");
        assert_eq!(w.count_of(RELOAD), 1, "{odd}");
        undone(&w, None);
        // The same entry of somebody else is nothing of ours.
        *w.binds.borrow_mut() = "[]".into();
        w.add(DEFAULT);
        fs::write(w.module(), &edited).unwrap();
        *w.binds.borrow_mut() = listed("Other");
        same(&w.remove(Item::Keybind), &FRESH);
        assert_eq!(w.count_of(RELOAD), 0, "{odd}");
    }
}

#[test]
fn the_old_key_must_be_gone() {
    let w = World::new("old-key");
    w.add(DEFAULT);
    *w.binds.borrow_mut() = r#"[{"modmask":65,"key":"U","description":"Hearthwire"}]"#.into();
    assert_eq!(w.add("SUPER+CTRL+U"), error("os-error"));
    undone(&w, Some("SUPER + SHIFT + U"));
}

#[test]
fn a_remove_works_without_a_hyprland_to_ask() {
    let w = World::new("sessionless");
    w.add(DEFAULT);
    w.fails(BINDS_CALL, 1);
    same(&w.remove(Item::Keybind), &FRESH);
    undone(&w, None);
    w.fix();
    w.add(DEFAULT);
    fs::remove_file(w.root.join("bin/hyprctl")).unwrap();
    same(&w.remove(Item::Keybind), &FRESH);
    undone(&w, None);
}

// --- a stop signal -----------------------------------------------------------------------

/// The app quits during the check: undone, with a reload of its own the signal never cuts.
#[test]
fn a_stop_signal_during_the_check_undoes_the_add() {
    let w = World::new("stop");
    w.off();
    let config = w.config();
    let fired = Cell::new(false);
    *w.stop_when.borrow_mut() = Some(Box::new(move || {
        // From the second look on: our block is there, and the reload was sent.
        let there = has_marker(&fs::read(&config).unwrap());
        there && fired.replace(there)
    }));
    let op = Operation::Add(Item::Keybind, Some(DEFAULT.into()));
    assert_eq!(w.go(&op), Err(Fail::Stopped));
    assert_eq!(w.calls().last().unwrap(), RELOAD);
    undone(&w, None);
    // A signal that came before anything was written changes nothing.
    let w = World::new("stop-first");
    let before = w.picture();
    *w.stop_when.borrow_mut() = Some(Box::new(|| true));
    assert_eq!(w.go(&op), Err(Fail::Stopped));
    assert_eq!(w.picture(), before);
}

/// Right after our module is made, with auto-reload off and a hung reload: the block still
/// follows a full gap later, then the undo; from the signal to the end within the app's 6 s.
#[test]
fn a_stop_between_two_writes_fits_the_apps_grace() {
    let w = World::new("stop-between");
    w.off();
    w.slow(RELOAD, 30.0);
    let module = w.module();
    *w.stop_when.borrow_mut() = Some(Box::new(move || module.exists()));
    let op = Operation::Add(Item::Keybind, Some(DEFAULT.into()));
    assert_eq!(w.go(&op), Err(Fail::Stopped));
    undone(&w, None);
    let triggers = w.triggers.borrow();
    let what: Vec<_> = triggers.iter().map(|t| t.1).collect();
    assert_eq!(
        what,
        ["module made", "config", "config", "module gone", "reload"]
    );
    for pair in triggers.windows(2) {
        assert!(pair[1].0 - pair[0].0 >= WRITE_GAP);
    }
    let took = w.ended.get() + ms(1_000_000) - triggers[0].0;
    assert_eq!(took, ms(5_300), "4 gaps, the cut reload, its end");
}

// --- the deadline ------------------------------------------------------------------------

/// The app's limits (OmarchySetup.js timeoutMs, pinned in the crate's sync test): 65 s for a
/// change, 75 s and 60 s for the bar, 20 s for a status. Each run ends 5 s before.
#[test]
fn the_deadlines_fit_the_app_limits() {
    let gap_and_undo = WRITE_GAP * 4 + UNDO_RELOAD_TIMEOUT + ms(300);
    let margin = ms(5_000);
    let limit = |op| time_limit(&op);
    let change = limit(Operation::Add(Item::Keybind, None));
    assert_eq!(change, limit(Operation::Remove(Item::Keybind)));
    assert_eq!(change, limit(Operation::Add(Item::Autostart, None)));
    assert!(change + gap_and_undo + margin <= ms(65_000));
    let add = limit(Operation::Add(Item::Bar, None));
    assert!(add + UNDO_TIMEOUT + ms(300) + margin <= ms(75_000));
    assert!(limit(Operation::Remove(Item::Bar)) + ms(300) + margin <= ms(60_000));
    assert!(limit(Operation::Status) + ms(300) + margin <= ms(20_000));
}

/// The deadline passes at an exact write: the same undo as for a stop signal, and its own
/// reload is still sent.
#[test]
fn a_change_whose_deadline_passes_is_undone() {
    let w = World::new("deadline");
    w.off();
    let config = w.config();
    let blocked = move || has_marker(&fs::read(&config).unwrap());
    *w.jump_when.borrow_mut() = Some(Box::new(blocked));
    assert_eq!(w.add(DEFAULT), error("os-error"));
    assert_eq!(w.calls(), [BINDS_CALL, ERRORS_CALL, OPTION_CALL, RELOAD]);
    undone(&w, None);
    // A change: our module was swapped just before.
    w.add(DEFAULT);
    let module = w.module();
    let swapped = move || fs::read(&module).unwrap() != default_module();
    *w.jump_when.borrow_mut() = Some(Box::new(swapped));
    assert_eq!(w.add("SUPER+CTRL+U"), error("os-error"));
    assert_eq!(w.calls().last().unwrap(), RELOAD);
    undone(&w, Some("SUPER + SHIFT + U"));
    // A remove has nothing to undo: done, and it says so.
    w.loads(Loads::Never);
    let module = w.module();
    *w.jump_when.borrow_mut() = Some(Box::new(move || !module.exists()));
    same(&w.remove(Item::Keybind), &FRESH);
    undone(&w, None);
}

/// With less than the minimum left, no write is started; with exactly that, it is.
#[test]
fn a_change_with_too_little_time_left_is_never_started() {
    let add = |key: &str| Operation::Add(Item::Keybind, Some(key.into()));
    for (installed, op) in [
        (false, add(DEFAULT)),
        (true, add("SUPER+CTRL+U")),
        (true, Operation::Remove(Item::Keybind)),
    ] {
        for (left, starts) in [(CHANGE_MINIMUM - ms(1), false), (CHANGE_MINIMUM, true)] {
            let w = World::new("minimum");
            if installed {
                w.add(DEFAULT);
            }
            let picture = w.picture();
            let sys = Fake::with_tools(NOW, |s, c| w.tool(s, c));
            let run = Run {
                env: &w.env,
                places: &w.places,
                sys: &sys,
                deadline: sys.mono.get() + left,
            };
            let done = change(&run, &op);
            if starts {
                assert_eq!(done, Ok(()));
            } else {
                assert_eq!(done, Err(OS_ERROR));
                assert_eq!(w.picture(), picture);
            }
        }
    }
}

/// Slow tools, each inside its own limit: the run ends by its deadline plus the undo.
#[test]
fn the_slowest_cases_end_by_their_deadline() {
    let slow_hyprland = |w: &World| {
        w.off();
        w.loads(Loads::Never);
        for c in [BINDS_CALL, ERRORS_CALL, OPTION_CALL, RELOAD] {
            w.slow(c, 4.5);
        }
    };
    // One gap already started, the undo (three gaps and its own cut reload), two hung ends.
    let undo = WRITE_GAP * 4 + UNDO_RELOAD_TIMEOUT + ms(600);
    let within = |w: &World, op: &Operation, more: Duration| {
        let end = time_limit(op) + more;
        assert!(w.ended.get() <= end, "{:?} > {end:?}", w.ended.get());
    };
    let add = Operation::Add(Item::Keybind, Some("SUPER+CTRL+U".into()));
    for had in [None, Some("SUPER + SHIFT + U")] {
        let w = World::new("slow-change");
        if had.is_some() {
            w.add(DEFAULT);
        }
        slow_hyprland(&w);
        assert_eq!(w.reply(&add), error("os-error"));
        within(&w, &add, undo);
        undone(&w, had);
    }
    // A remove: its check is cut by the deadline, the files are gone.
    let w = World::new("slow-remove");
    w.add(DEFAULT);
    slow_hyprland(&w);
    let op = Operation::Remove(Item::Keybind);
    let reply = w.reply(&op);
    assert!(reply == FRESH.text() || reply == error("os-error"));
    within(&w, &op, ms(300));
    undone(&w, None);
    // A status whose menu is cut can't tell about a conflict: null, never false.
    let w = World::new("slow-status");
    w.add(DEFAULT);
    let line = "SUPER SHIFT + U  \u{2192} Mine\n";
    add_menu(&w, line);
    w.slow(BINDS_CALL, 4.0);
    w.slow(MENU, 14.0);
    let unclear = Status {
        conflict: "null",
        ..bound(DEFAULT)
    };
    same(&w.status(), &unclear);
    within(&w, &Operation::Status, ms(300));
    // The lock wait counts too.
    let w = World::new("slow-lock");
    fs::create_dir_all(w.state_dir()).unwrap();
    let held = fs::File::create(w.state_dir().join(LOCK_NAME)).unwrap();
    held.lock().unwrap();
    let sys = Fake::with_tools(NOW, |s, c| w.tool(s, c));
    let run = Run {
        env: &w.env,
        places: &w.places,
        sys: &sys,
        deadline: sys.mono.get() + ms(1_000),
    };
    let op = Operation::Add(Item::Autostart, None);
    assert_eq!(change(&run, &op), Err(OS_ERROR));
    assert_eq!(sys.mono.get(), ms(1_001_000));
    assert!(!w.desktop().exists());
}

// --- the bar -----------------------------------------------------------------------------

fn installed_bar(w: &World) {
    for (name, data) in BAR_FILES.into_iter().zip(PACKAGE) {
        assert_eq!(read(&w.plugin().join(name)), data);
        assert_eq!(mode(&w.plugin().join(name)), 0o600);
    }
    assert_eq!(mode(&w.plugin()), 0o700);
    assert_eq!(tree(&w.plugin()).len(), 3);
}

/// Undone: our new folder is gone, shell.json is as before, nothing is recorded.
fn no_bar(w: &World) {
    assert!(!w.plugin().exists());
    assert_eq!(read(&w.shell()), STOCK_SHELL.as_bytes());
    assert_eq!(w.state().bar, None);
}

fn upgrade(w: &World) {
    for name in BAR_FILES {
        let p = w.places.package.join(name);
        fs::write(&p, [read(&p), b"\n".to_vec()].concat()).unwrap();
    }
}

#[test]
fn add_and_remove_the_bar() {
    let w = World::new("bar");
    same(&w.add_item(Item::Bar), &BAR);
    assert_eq!(w.calls(), [CATALOG, ENABLE]);
    installed_bar(&w);
    let files: Vec<String> = BAR_FILES
        .into_iter()
        .zip(PACKAGE)
        .map(|(n, d)| format!(r#""{n}":"{}""#, sha(d)))
        .collect();
    let state = String::from_utf8(read(&w.state_file())).unwrap();
    let want = format!(
        r#""bar":{{"pluginId":"hearthwire.usage","files":{{{}}}}}}}"#,
        files.join(",")
    );
    assert!(state.ends_with(&want), "{state}");
    same(&w.status(), &BAR);
    assert!(
        w.calls().is_empty(),
        "a status runs none of Omarchy's tools"
    );
    // Remove disables while our folder is there, then deletes; the bar file goes too.
    write(&w.bar_file(), b"{}");
    write(
        &w.state_dir().join("bar/.usage.json.0123456789abcdef.tmp"),
        b"{",
    );
    let plugin = w.plugin();
    w.during(DISABLE, move || assert_eq!(tree(&plugin).len(), 3));
    same(&w.remove(Item::Bar), &FRESH);
    assert_eq!(w.calls(), [DISABLE]);
    no_bar(&w);
    assert!(!w.state_dir().join("bar").exists());
}

#[test]
fn the_catalog_is_polled_then_rescanned() {
    let w = World::new("bar-rescan");
    w.catalog_never.set(true);
    assert_eq!(w.add_item(Item::Bar), error("os-error"));
    assert_eq!(w.count_of(RESCAN), 1);
    assert_eq!(w.count_of(ENABLE), 0);
    assert_eq!(w.count_of(DISABLE), 0, "nothing was enabled");
    let polls = w.count_of(CATALOG);
    assert_eq!(polls, 2 * 21, "10 s, every half second, twice");
    no_bar(&w);
}

/// 1.x's flaky case, here at an exact step: whenever an enable was tried, the undo disables
/// (last) and our folder is gone; without a try there is nothing to disable.
#[test]
fn a_failed_enable_is_undone_whenever_it_ends() {
    // It keeps failing until its own limit ends the tries.
    let w = World::new("bar-enable-fails");
    w.fails(ENABLE, 1);
    assert_eq!(w.add_item(Item::Bar), error("os-error"));
    assert_eq!(w.count_of(ENABLE), 21);
    assert_eq!(w.calls().last().unwrap(), DISABLE);
    no_bar(&w);
    // The deadline passes at each step in turn.
    for (step, slow, disabled) in [
        ("the manifest is written", None, false),
        ("the catalog hangs", Some(CATALOG), false),
        ("the enable hangs", Some(ENABLE), true),
    ] {
        let w = World::new("bar-deadline");
        if let Some(command) = slow {
            w.slow(command, 99.0);
        } else {
            let manifest = w.plugin().join("manifest.json");
            *w.jump_when.borrow_mut() = Some(Box::new(move || manifest.exists()));
        }
        assert_eq!(w.add_item(Item::Bar), error("os-error"), "{step}");
        let calls = w.calls();
        assert_eq!(
            calls.last().is_some_and(|c| c == DISABLE),
            disabled,
            "{step}"
        );
        assert_eq!(w.count_of(ENABLE) > 0, disabled, "{step}");
        no_bar(&w);
        if slow.is_some() {
            // The hung call's end; the disable answers at once.
            let limit = time_limit(&Operation::Add(Item::Bar, None)) + ms(300);
            assert!(w.ended.get() <= limit, "{step}: {:?}", w.ended.get());
        }
    }
    // It fails twice while the shell catches up.
    let w = World::new("bar-enable-late");
    w.fails.borrow_mut().insert(ENABLE, 1..3);
    same(&w.add_item(Item::Bar), &BAR);
    assert_eq!(w.count_of(ENABLE), 3);
    assert_eq!(w.count_of(DISABLE), 0);
}

#[test]
fn a_stop_signal_undoes_the_bar_add() {
    // While the catalog hangs (acted on at once), and during the enable.
    for (command, tried) in [(CATALOG, false), (ENABLE, true)] {
        let w = World::new("bar-stop");
        w.slow(command, 9.0);
        let calls = std::rc::Rc::new(Cell::new(false));
        let seen = calls.clone();
        w.during(command, move || seen.set(true));
        *w.stop_when.borrow_mut() = Some(Box::new(move || calls.get()));
        let op = Operation::Add(Item::Bar, None);
        assert_eq!(w.go(&op), Err(Fail::Stopped));
        assert_eq!(w.ended.get(), Duration::ZERO, "at once");
        assert_eq!(w.calls().last().unwrap() == DISABLE, tried);
        no_bar(&w);
    }
}

/// Already stopped: the plugin folder is not even made (Omarchy watches the place).
#[test]
fn a_stop_before_the_bar_add_makes_nothing() {
    let w = World::new("bar-stop-first");
    let (plugin, made) = (w.plugin(), std::rc::Rc::new(Cell::new(false)));
    let seen = made.clone();
    *w.stop_when.borrow_mut() = Some(Box::new(|| true));
    *w.jump_when.borrow_mut() = Some(Box::new(move || {
        seen.set(seen.get() || plugin.exists());
        false
    }));
    assert_eq!(w.go(&Operation::Add(Item::Bar, None)), Err(Fail::Stopped));
    assert!(!made.get());
    no_bar(&w);
}

/// The undo's disable fails too: the files stay, recorded as a cleanup left to do. After a
/// package upgrade Add still adopts them and Remove still finishes.
#[test]
fn a_failed_rollback_survives_an_upgrade() {
    for then_add in [true, false] {
        let w = World::new("bar-rollback");
        w.fails(ENABLE, 1);
        w.fails(DISABLE, 1);
        assert_eq!(w.add_item(Item::Bar), error("os-error"));
        installed_bar(&w);
        let old: Hashes = PACKAGE.map(|d| Some(sha(d)));
        assert_eq!(w.state().bar, Some(Bar::Cleanup(old, None)));
        w.fix();
        upgrade(&w);
        finish(&w, then_add);
    }
}

fn finish(w: &World, add: bool) {
    let unclear = Status {
        bar: "null",
        ..FRESH
    };
    same(&w.status(), &unclear);
    if add {
        same(&w.add_item(Item::Bar), &BAR);
        assert_eq!(w.calls(), [CATALOG, ENABLE], "the whole path");
    } else {
        same(&w.remove(Item::Bar), &FRESH);
        assert_eq!(w.calls(), [DISABLE]);
        no_bar(w);
    }
}

/// Disabled, then a delete fails half way: the state still knows what is on disk.
#[test]
fn a_partly_failed_remove_survives_an_upgrade() {
    for then_add in [true, false] {
        let w = World::new("bar-partial");
        w.add_item(Item::Bar);
        // Swapped for a folder after the files were read, so it can't be unlinked.
        let logic = w.plugin().join("BarLogic.js");
        let at = logic.clone();
        w.during(DISABLE, move || {
            fs::remove_file(&at).unwrap();
            fs::create_dir(&at).unwrap();
        });
        assert_eq!(w.remove(Item::Bar), error("os-error"));
        let old: Hashes = PACKAGE.map(|d| Some(sha(d)));
        assert_eq!(w.state().bar, Some(Bar::Cleanup(old, Some(false))));
        assert!(!w.plugin().join("manifest.json").exists(), "it goes first");
        w.fix();
        fs::remove_dir(&logic).unwrap();
        write(&logic, PACKAGE[2]);
        upgrade(&w);
        finish(&w, then_add);
    }
}

#[test]
fn a_failed_disable_keeps_everything() {
    let w = World::new("bar-disable");
    w.add_item(Item::Bar);
    w.fails(DISABLE, 1);
    let before = w.picture();
    assert_eq!(w.remove(Item::Bar), error("os-error"));
    assert_eq!(w.picture(), before);
    assert!(matches!(w.state().bar, Some(Bar::Installed(_))));
}

/// The manifest is written last and taken back first: the folder is looked at after each
/// step of the undo, so Omarchy never sees a manifest whose files are gone.
#[test]
fn the_order_of_the_plugin_files() {
    let w = World::new("bar-order");
    fs::create_dir(w.plugin()).unwrap();
    chmod(&w.plugin(), 0o700);
    write(&w.plugin().join("BarWidget.qml"), b"old");
    let env = &w.env;
    let dir = env.open(&w.plugin(), &[], false).unwrap().unwrap();
    let packaged = PACKAGE.map(|d| Some(d.to_vec()));
    let current = plugin_files(Some(&dir)).unwrap();
    let mut written = Vec::new();
    write_files(&dir, &packaged, &current, &mut written).unwrap();
    assert_eq!(written, [1, 2, MANIFEST]);
    assert_eq!(plugin_files(Some(&dir)).unwrap(), packaged);
    let mut undo = unwrite_files(&dir, &packaged, &current, &written);
    let mut now = packaged.clone();
    for i in [MANIFEST, 2, 1] {
        assert!(undo.next().is_some());
        now[i].clone_from(&current[i]);
        assert_eq!(plugin_files(Some(&dir)).unwrap(), now);
    }
    assert!(undo.next().is_none());
    assert_eq!(now, current);
    // Nothing differs: nothing is written.
    let mut none = Vec::new();
    write_files(&dir, &current, &current, &mut none).unwrap();
    assert!(none.is_empty());
}

#[test]
fn an_update_replaces_the_files_in_place() {
    let w = World::new("bar-update");
    w.add_item(Item::Bar);
    let newer = [PACKAGE[2], b"\n// newer\n"].concat();
    fs::write(w.places.package.join("BarLogic.js"), &newer).unwrap();
    let outdated = Status {
        outdated: true,
        ..BAR
    };
    same(&w.status(), &outdated);
    same(&w.add_item(Item::Bar), &BAR);
    assert!(w.calls().is_empty(), "no catalog, no disable or enable");
    assert_eq!(read(&w.plugin().join("BarLogic.js")), newer);
    // The package is newer again: the state says the old files are ours.
    upgrade(&w);
    same(&w.remove(Item::Bar), &FRESH);
    no_bar(&w);
    // The package is gone (the app was uninstalled): the same.
    w.add_item(Item::Bar);
    fs::remove_dir_all(&w.places.package).unwrap();
    same(&w.remove(Item::Bar), &FRESH);
    no_bar(&w);
}

#[test]
fn a_plugin_folder_that_is_not_ours_is_refused() {
    type Break<'a> = &'a dyn Fn(&World);
    let cases: [(&str, Break<'_>); 4] = [
        ("edited", &|w| {
            write(&w.plugin().join("BarWidget.qml"), b"// mine\n");
        }),
        ("an extra file", &|w| {
            write(&w.plugin().join("Extra.qml"), b"");
        }),
        ("a linked file", &|w| {
            let p = w.plugin().join("BarLogic.js");
            fs::remove_file(&p).unwrap();
            symlink(w.places.package.join("BarLogic.js"), p).unwrap();
        }),
        ("an open folder", &|w| chmod(&w.plugin(), 0o777)),
    ];
    for (name, act) in cases {
        let w = World::new("bar-foreign");
        w.add_item(Item::Bar);
        act(&w);
        let before = w.picture();
        assert_eq!(w.add_item(Item::Bar), error("unsafe-file"), "{name}");
        assert_eq!(w.remove(Item::Bar), error("unsafe-file"), "{name}");
        assert_eq!(w.picture(), before, "{name}");
        assert!(w.calls().is_empty(), "{name}");
        assert!(w.status().contains(r#""bar":null"#), "{name}");
    }
    // Someone else's plugin at our name; a link; our exact files left unrecorded.
    let w = World::new("bar-foreign-2");
    write(
        &w.plugin().join("manifest.json"),
        br#"{"id":"someone.else"}"#,
    );
    chmod(&w.plugin(), 0o700);
    let before = w.picture();
    assert_eq!(w.add_item(Item::Bar), error("unsafe-file"));
    assert_eq!(w.picture(), before);
    fs::remove_dir_all(w.plugin()).unwrap();
    let elsewhere = w.root.join("elsewhere");
    fs::create_dir(&elsewhere).unwrap();
    symlink(&elsewhere, w.plugin()).unwrap();
    assert_eq!(w.add_item(Item::Bar), error("unsafe-file"));
    assert!(tree(&elsewhere).is_empty());
    fs::remove_file(w.plugin()).unwrap();
    for (name, data) in BAR_FILES.into_iter().zip(PACKAGE) {
        write(&w.plugin().join(name), data);
    }
    chmod(&w.plugin(), 0o700);
    same(&w.add_item(Item::Bar), &BAR);
}

#[test]
fn a_bad_package_or_a_missing_tool_changes_nothing() {
    type Break<'a> = &'a dyn Fn(&World);
    let file = |w: &World, n: &str| w.places.package.join(n);
    let cases: [(&str, &str, Break<'_>); 12] = [
        ("no package", "missing-tool", &|w| {
            fs::remove_dir_all(&w.places.package).unwrap();
        }),
        ("a linked package", "missing-tool", &|w| {
            fs::rename(&w.places.package, w.root.join("moved")).unwrap();
            symlink(w.root.join("moved"), &w.places.package).unwrap();
        }),
        ("an open package", "unsafe-file", &|w| {
            chmod(&w.places.package, 0o775);
        }),
        ("a missing file", "missing-tool", &|w| {
            fs::remove_file(file(w, "BarLogic.js")).unwrap();
        }),
        ("a linked file", "unsafe-file", &|w| {
            fs::rename(file(w, "BarLogic.js"), w.root.join("moved")).unwrap();
            symlink(w.root.join("moved"), file(w, "BarLogic.js")).unwrap();
        }),
        ("an open file", "unsafe-file", &|w| {
            chmod(&file(w, "BarWidget.qml"), 0o666);
        }),
        ("a big file", "unsafe-file", &|w| {
            write(&file(w, "BarLogic.js"), &vec![b'x'; 64 * 1024 + 1]);
        }),
        ("a foreign manifest", "os-error", &|w| {
            write(&file(w, "manifest.json"), br#"{"id":"someone.else"}"#);
        }),
        ("no omarchy", "missing-tool", &|w| planted(w, "omarchy")),
        ("no catalog", "missing-tool", &|w| planted(w, CATALOG_TOOL)),
        ("no shell tool", "missing-tool", &|w| planted(w, SHELL_TOOL)),
        ("no plugins folder", "not-omarchy", &|w| {
            fs::remove_dir(w.at("omarchy/plugins")).unwrap();
        }),
    ];
    for (name, code, act) in cases {
        let w = World::new("bar-package");
        act(&w);
        let before = w.picture();
        assert_eq!(w.add_item(Item::Bar), error(code), "{name}");
        assert_eq!(w.picture(), before, "{name}");
        assert!(w.calls().is_empty(), "{name}");
    }
}

/// The tool is only in Omarchy's own folder, where nothing is ever run.
fn planted(w: &World, tool: &str) {
    fs::remove_file(w.root.join("bin").join(tool)).unwrap();
    executable(&w.root.join("omarchy/bin").join(tool), 0o755);
}

/// Our folder deleted while enabled: the id stays in shell.json; the status says so, and we
/// never write that file.
#[test]
fn an_orphan_is_reported_never_edited() {
    let w = World::new("bar-orphan");
    w.add_item(Item::Bar);
    fs::remove_dir_all(w.plugin()).unwrap();
    let orphan = Status {
        orphan: true,
        ..FRESH
    };
    let unclear = Status {
        bar: "null",
        ..orphan
    };
    same(&w.status(), &unclear);
    for _ in 0..2 {
        same(&w.remove(Item::Bar), &orphan);
        assert_eq!(w.calls(), [DISABLE]);
        assert_eq!(read(&w.shell()), ENABLED_SHELL.as_bytes());
    }
    // In `plugins`, as a string.
    write(&w.shell(), br#"{"plugins":["hearthwire.usage"]}"#);
    same(&w.status(), &orphan);
    write(&w.shell(), br#"{"plugins":["other"],"bar":{"layout":[]}}"#);
    same(&w.status(), &FRESH);
}

/// The bar file holds usage numbers: it goes also when nothing is installed and without any
/// tool, and a delete that fails is said.
#[test]
fn remove_deletes_the_bar_file() {
    let w = World::new("bar-file");
    fs::remove_dir_all(w.root.join("bin")).unwrap();
    write(&w.bar_file(), b"{}");
    write(&w.state_dir().join("bar/notes.txt"), b"mine");
    same(&w.remove(Item::Bar), &FRESH);
    assert_eq!(tree(&w.state_dir().join("bar")), ["notes.txt"]);
    fs::create_dir(w.bar_file()).unwrap();
    assert_eq!(w.remove(Item::Bar), error("os-error"));
    fs::remove_dir_all(w.state_dir().join("bar")).unwrap();
    let elsewhere = w.root.join("elsewhere");
    write(&elsewhere.join("usage.json"), b"theirs");
    symlink(&elsewhere, w.state_dir().join("bar")).unwrap();
    assert_eq!(w.remove(Item::Bar), error("unsafe-file"));
    assert_eq!(read(&elsewhere.join("usage.json")), b"theirs");
}

/// The bytes 1.x writes, for every kind of entry (055: the key is held parsed).
#[test]
fn the_state_files_bytes_come_back_the_same() {
    let sha = "0a".repeat(32);
    let cleanup = r#"{"pluginId":"hearthwire.usage","files":{"BarLogic.js":"SHA"},"enabled":null,"pending":"cleanup"}"#;
    for (key, bar) in [
        ("SUPER+CTRL+ALT+U", "null"),
        ("SUPER+CTRL+ALT+SHIFT+0", cleanup),
        ("ALT+SHIFT+F12", "null"),
        ("CTRL+Z", cleanup),
    ] {
        let text = format!(
            r#"{{"format":"hearthwire-omarchy-setup","version":1,"keybind":{{"key":"{key}","sha256":"SHA"}},"autostart":{{"sha256":"SHA"}},"bar":{bar}}}"#
        )
        .replace("SHA\"", &format!("{sha}\""));
        let state = State::parse(text.as_bytes());
        assert!(state.keybind.is_some(), "{key}");
        assert_eq!(state.text(), text);
    }
    // Not in its one form: no keybind.
    for key in ["CTRL+SUPER+U", "super+u", "SUPER + U", "U", ""] {
        let text = format!(
            r#"{{"format":"hearthwire-omarchy-setup","version":1,"keybind":{{"key":"{key}","sha256":"{sha}"}},"autostart":null,"bar":null}}"#
        );
        assert_eq!(State::parse(text.as_bytes()), State::default(), "{key}");
    }
}

#[test]
fn the_state_file_takes_only_exact_entries() {
    let a = "a".repeat(64);
    let files = format!(r#"{{"BarLogic.js":"{a}"}}"#);
    let whole = format!(r#"{{"manifest.json":"{a}","BarWidget.qml":"{a}","BarLogic.js":"{a}"}}"#);
    let id = r#""pluginId":"hearthwire.usage""#;
    let read = |bar: &str| {
        let text = format!(
            r#"{{"format":"hearthwire-omarchy-setup","version":1,"keybind":null,"autostart":null,"bar":{bar}}}"#
        );
        State::parse(text.as_bytes()).bar
    };
    let good = |enabled: &str| {
        format!(r#"{{{id},"files":{files},"enabled":{enabled},"pending":"cleanup"}}"#)
    };
    let one: Hashes = [None, None, Some(a.clone())];
    assert_eq!(
        read(&good("false")),
        Some(Bar::Cleanup(one.clone(), Some(false)))
    );
    assert_eq!(read(&good("null")), Some(Bar::Cleanup(one, None)));
    let all = [Some(a.clone()), Some(a.clone()), Some(a.clone())];
    let installed = format!(r#"{{{id},"files":{whole}}}"#);
    assert_eq!(read(&installed), Some(Bar::Installed(all)));
    for odd in [
        good("true"),
        good("0"),
        good("false").replace("cleanup", "later"),
        good("false").replace("BarLogic.js", "Other.qml"),
        good("false").replace(r#""enabled":false,"#, ""),
        good("false").replace(&a, &"A".repeat(64)),
        format!(r#"{{{id},"files":{files}}}"#),
        installed.replace("hearthwire.usage", "someone.else"),
        installed.replace(r#""files""#, r#""extra":1,"files""#),
        "[]".into(),
        "null".into(),
    ] {
        assert_eq!(read(&odd), None, "{odd}");
    }
    // Every other oddity reads as nothing installed.
    for odd in ["", "[]", "{", r#"{"format":"other","version":1}"#, "\u{0}"] {
        assert_eq!(State::parse(odd.as_bytes()), State::default());
    }
}

/// A reply holds fixed words and the key: no path, no file's bytes.
#[test]
fn replies_hold_no_path() {
    let w = World::new("replies");
    let all = [
        w.status(),
        w.add(DEFAULT),
        w.add("SUPER+W"),
        w.add("bad"),
        w.add_item(Item::Autostart),
        w.add_item(Item::Bar),
        w.remove(Item::Bar),
        w.remove(Item::Autostart),
        w.remove(Item::Keybind),
    ]
    .concat();
    for word in ["/", ".lua", "hl.bind", "Desktop", "usage"] {
        assert!(!all.contains(word), "{word}");
    }
}
