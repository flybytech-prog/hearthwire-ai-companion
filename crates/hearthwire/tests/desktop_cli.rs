//! Task 038: the desktop commands through the real program (1.x tests: the `cli` cases of
//! test_{webdata,promptstore,usagehistory,settingsbackup,http_warned,port_owner,
//! droppedfile,frontend,installinfo,agents_panel,omarchy_setup,cli_options}.py). Each run
//! gets its own scratch HOME, a cleared environment and no bus or display.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

const BAD_ARGS: &str = "hearthwire: unknown, repeated or invalid option\n";
const APP_ID: &str = "2147483648";
const FRONTEND: &str = "HEARTHWIRE_FRONTEND";

struct Home(PathBuf);

impl Drop for Home {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

impl Home {
    fn new() -> Self {
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let d = std::env::temp_dir().join(format!("hw-desk-cli-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        for name in ["bin", "rt"] {
            fs::create_dir_all(d.join(name)).unwrap();
        }
        fs::set_permissions(d.join("rt"), fs::Permissions::from_mode(0o700)).unwrap();
        Self(d)
    }

    fn command(&self, args: &[&str], env: &[(&str, &str)]) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_hearthwire"));
        c.args(args)
            .env_clear()
            .env("HOME", &self.0)
            .env("SHELL", "/bin/true")
            .env("PATH", self.0.join("bin"))
            // Never the session's own (the default is /run/user/<uid>).
            .env("XDG_RUNTIME_DIR", self.0.join("rt"))
            .envs(env.iter().copied())
            .current_dir(&self.0)
            .stdin(Stdio::null());
        c
    }

    fn output(&self, args: &[&str], env: &[(&str, &str)]) -> Output {
        self.command(args, env).output().expect("run hearthwire")
    }

    /// Exit 0, one line, nothing on stderr.
    fn run_as(&self, args: &[&str], env: &[(&str, &str)]) -> String {
        let out = self.output(args, env);
        assert_eq!(out.status.code(), Some(0), "{args:?}");
        assert!(out.stderr.is_empty(), "{args:?}");
        let text = String::from_utf8(out.stdout).unwrap();
        let line = text.strip_suffix('\n').expect("one line").to_owned();
        assert!(!line.contains('\n'));
        line
    }

    fn run(&self, args: &[&str]) -> String {
        self.run_as(args, &[])
    }

    fn app(&self, args: &[&str]) -> String {
        self.run_as(args, &[(FRONTEND, "app")])
    }

    /// Everything below the home but `bin` and `rt`: names, modes and bytes.
    fn files(&self) -> Vec<(PathBuf, u32, Vec<u8>)> {
        let mut out = Vec::new();
        list(&self.0, &mut out);
        out.retain(|(p, _, _)| *p != self.0.join("bin") && *p != self.0.join("rt"));
        out.sort();
        out
    }
}

fn list(d: &Path, out: &mut Vec<(PathBuf, u32, Vec<u8>)>) {
    for e in fs::read_dir(d).unwrap() {
        let p = e.unwrap().path();
        let m = fs::symlink_metadata(&p).unwrap();
        out.push((p.clone(), mode(&p), fs::read(&p).unwrap_or_default()));
        if m.is_dir() {
            list(&p, out);
        }
    }
}

fn mode(p: &Path) -> u32 {
    fs::symlink_metadata(p).unwrap().permissions().mode() & 0o7777
}

fn error(code: &str) -> String {
    format!(r#"{{"ok":false,"error":"{code}"}}"#)
}

fn write(p: &Path, data: &str, bits: u32) {
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, data).unwrap();
    fs::set_permissions(p, fs::Permissions::from_mode(bits)).unwrap();
}

// --- usage errors ------------------------------------------------------------------------

/// Every bad command line of the 1.x tests, words split at spaces.
const BAD: &str = "\
--web-data prepare --store encrypted --applet -1 --generation 0
--web-data prepare --store encrypted --applet 2147483649 --generation 0
--web-data prepare --store encrypted --applet 1_0 --generation 0
--web-data prepare --store encrypted --applet +1 --generation 0
--web-data prepare --store encrypted --applet 0x1 --generation 0
--web-data prepare --store encrypted --applet \u{661} --generation 0
--web-data prepare --store encrypted --applet ../x --generation 0
--web-data prepare --store encrypted --applet 0 --generation 0
--web-data prepare --store encrypted --applet 1
--web-data prepare --store encrypted --generation 0
--web-data prepare --applet 1 --generation 0
--web-data prepare --store memory --applet 1 --generation 0
--web-data prepare --store folder --applet 1 --generation 0
--web-data prepare --store= --applet 1 --generation 0
--web-data prepare --store encrypted --applet 1 --generation 0 --keep 0
--web-data remove --store folder --applet 1
--web-data remove --store encrypted --applet 1 --generation 0
--web-data delete --store encrypted --applet 1
--web-data prepare --store encrypted --applet 1 --generation 0 --catalog
--web-data prepare --store encrypted --applet 1 --generation 0 --detect
--web-data prepare --store encrypted --applet 1 --generation 0 --json
--web-data prepare --store encrypted --applet 1 --generation 0 --providers claude
--web-data prepare --store encrypted --applet 1 --generation 0 --vault status
--web-data prepare --store encrypted --applet 1 --generation 0 --path /tmp
--applet 1
--catalog --store encrypted
--web-data purge --store encrypted
--web-data purge --applet 1
--web-data purge --generation 0
--web-data purge --keep 0
--web-data purge --vault status
--web-data purge --catalog
--web-data purge --json
--web-data purge extra
--web-data prune --store encrypted --applet 1 --generation 0
--web-data prune --store encrypted --applet 1 --known claude
--web-data prune --store encrypted --generation 0 --known claude
--web-data prune --applet 1 --generation 0 --known claude
--web-data prune --store encrypted --applet 1 --generation 0 --known claude --keep 0
--web-data prune --store encrypted --applet 1 --generation 0 --known claude --sites claude
--web-data prune --store encrypted --applet 1 --generation 0 --known claude --site claude
--web-data prune --store folder --applet 1 --generation 0 --known claude
--web-data remove-site --store encrypted --applet 1 --generation 0
--web-data remove-site --store encrypted --applet 1 --site claude
--web-data remove-site --store encrypted --applet 1 --generation 0 --site claude --keep 0
--web-data remove-site --store encrypted --applet 1 --generation 0 --site claude --known claude
--web-data remove-site --store encrypted --applet 1 --generation 0 --site claude --site x
--web-data remove-site --store encrypted --applet 1 --generation 0 --site claude --json
--web-data prepare --store encrypted --applet 1 --generation 0 --known claude
--web-data prepare --store encrypted --applet 1 --generation 0 --site claude
--web-data prepare --store encrypted --applet 1 --sites claude
--web-data remove --store encrypted --applet 1 --sites claude
--web-data remove --store encrypted --applet 1 --known claude
--web-data remove --store encrypted --applet 1 --site claude
--web-data purge --sites claude
--web-data purge --known claude
--web-data purge --site claude
--sites claude
--known claude
--site claude
--catalog --site claude
--vault status --known claude
--vault
--vault open
--vault add-key
--vault remove-key --method passphrase
--vault status --method wallet
--vault status --catalog
--method wallet
--vault-worker 1 --vault status
--vault-worker
--vault-relay
--vault-relay /run/passwd.status /usr/bin/kdialog
--vault status --vault-worker 1
--prompts list --site claude
--usage-history read --applet 1 --sites claude
--web-data prepare --store encrypted --applet 01 --generation 0
--web-data prepare --store encrypted --applet 00 --generation 0
--web-data prepare --store encrypted --applet 1 --generation 00
--web-data prepare --store encrypted --applet 1 --generation 007
--web-data remove --store encrypted --applet 1 --keep 01
--web-data prepare --store encrypted --applet 1 --generation 0 --sites claude --sites gemini
--web-data prune --store encrypted --applet 1 --generation 0 --known claude --know gemini
--web-data prepare --store encrypted --applet 1 --applet 2 --generation 0
--web-data prepare --store encrypted --applet 1 --generation 0 --gen 1
--web-data prepare --store encrypted --store encrypted --applet 1 --generation 0
--web-data prepare --web-data remove --store encrypted --applet 1 --generation 0
--web-data purge --web-data purge
--prompts add
--prompts add --kind other
--prompts list --kind prompt
--prompts list --id 1
--prompts replace
--prompts remove --id 0
--prompts remove --id -1
--prompts remove --id 2147483649
--prompts remove --id 1 --model m
--prompts set-persona --model m
--prompts set-persona --model m --id 1 --none
--prompts set-persona --id 1
--prompts set-persona --model -m --none
--prompts set-persona --model=-m --none
--prompts set-persona --model= --none
--prompts list --none
--kind prompt
--id 1
--model m
--none
--prompts list --vault status
--prompts list --catalog
--prompts list --applet 1
--prompts list --port-owner 11434
--prompts list --read-dropped 2f
--prompts list --web-data purge
--usage-history record --applet 7
--usage-history read --applet 7 --sample claude.session=1
--usage-history clear --applet 7 --sample claude.session=1
--sample claude.session=1
--usage-history nope --applet 7
--usage-history read --applet 7 --json
--usage-history read --applet 7 --providers claude
--usage-history read --applet 7 --catalog
--usage-history read --applet 7 --settings-backup status
--usage-history read --applet 7 --port-owner 11434
--usage-history read --applet 7 --vault status
--usage-history read --applet 7 --store encrypted
--usage-history read --applet 7 --generation 1
--usage-history read
--usage-history record --sample claude.session=1
--usage-history clear
--usage-history read --applet 0
--usage-history read --applet 2147483649
--usage-history read --applet 07x
--usage-history read --applet 12345678901
--usage-history read --all
--usage-history record --all --sample claude.session=1
--usage-history clear --all --applet 7
--all
--settings-backup status --all
--settings-backup export
--settings-backup nope
--settings-backup status --json
--settings-backup status --detect
--settings-backup status --store encrypted
--settings-backup status --prompts list
--settings-backup status --read-dropped 2f61
--settings-backup export --applet 7 --sample claude.session=1
--settings-backup export --applet 7 --generation 1
--settings-backup export --applet 7 --usage-history read
--settings-backup export --applet 7 --all
--settings-backup export --applet 0
--settings-backup export --applet x
--settings-backup status --applet 0
--chat-http-warned add
--chat-http-warned add --origin https://a.lan:443
--chat-http-warned add --origin http://a.lan:80/
--chat-http-warned list --origin http://a.lan:80
--chat-http-warned clear --origin http://a.lan:80
--chat-http-warned import --origin http://a.lan:80 --applet 21
--origin http://a.lan:80
--chat-http-warned import
--chat-http-warned import --applet 0
--chat-http-warned list --applet 21
--chat-http-warned add --origin http://a.lan:80 --applet 21
--chat-http-warned nope
--chat-http-warned list --json
--chat-http-warned list --providers claude
--chat-http-warned list --usage-history read --applet 7
--chat-http-warned list --settings-backup status
--chat-http-warned list --store encrypted
--chat-http-warned list --chat-http-warned list
--chat-http-warned add --origin http://a.lan:80 --origin http://b.lan:80
--chat-http list
--chat-http-warned add --orig http://a.lan:80
--port-owner 0
--port-owner 65536
--port-owner abc
--port-owner -1
--port-owner +80
--port-owner=
--port-owner 1_000
--port-owner 011434
--port-owner 0x2caa
--port-owner \u{663}\u{663}
--port-owner 11434 --json
--providers=claude --port-owner 11434
--port-owner 11434 --catalog
--port-owner 11434 --vault status
--port-owner 11434 --web-data purge
--port-owner 11434 --store encrypted
--port-owner 11434 --applet 1
--port-owner 11434 --keep 0
--port-owner 11434 --port-owner 11434
--port-owner 11434 --port-owner=8080
--address 192.168.1.20
--address 192.168.1.20 --json
--address 192.168.1.20 --install-info
--port-owner 3000 --address 192.168.1.20 --address 192.168.1.20
--port-owner 3000 --address 8.8.8.8
--port-owner 3000 --address fd00::20
--port-owner 3000 --address [FD00::20]
--port-owner 3000 --address 127.0.0.1
--port-owner 3000 --address [fd00:ec2::254]
--port-owner 3000 --address 192.168.1.020
--port-owner 3000 --address=
--port-owner 3000 --address
--read-dropped=
--read-dropped 2F746d70
--read-dropped 2f7
--read-dropped zz
--read-dropped 746d70
--read-dropped 2f0074
--read-dropped=-2f
--read-dropped 0x2f
--read-dropped 2f --vault status
--read-dropped 2f --json
--read-dropped 2f --store encrypted
--read-dropped 2f --method wallet
--install-info --json
--install-info --detect
--install-info --providers claude
--install-info --applet 1
--install-info --port-owner 11434
--install-info --usage-history read --applet 1
--install-info=yes
--keep-providers=claude
--agents-panel clear --keep-providers=claude,claude
--agents-panel clear --keep-providers=
--agents-panel clear --keep-providers=Claude
--agents-panel clear --keep-providers=none,claude
--agents-panel stale --keep-providers=claude
--agents-panel list
--agents-panel clear --json
--agents-panel clear --providers=claude
--agents-panel clear --omarchy-setup status
--agents-panel clear --agents-panel clear
--agents-panel clear --keep 1
--agents-panel clear --keep-provider=claude
--agents-panel clear --keep-providers=claude --keep-providers=codex
--omarchy-setup add
--omarchy-setup remove
--omarchy-setup add --keybind
--omarchy-setup add --keybind --autostart --key SUPER+U
--omarchy-setup remove --keybind --bar
--omarchy-setup status --keybind
--omarchy-setup status --key SUPER+U
--omarchy-setup remove --keybind --key SUPER+U
--omarchy-setup add --autostart --key SUPER+U
--keybind
--autostart
--bar
--key SUPER+U
--omarchy-setup add --keybind --key SUPER+U --key SUPER+I
--omarchy-setup add --keybind --keybind --key SUPER+U
--omarchy-setup status --omarchy-setup status
--omarchy-setup list
--omarchy-setup status --json
--omarchy-setup status --providers=claude
--omarchy-setup status --prompts list
--omarchy-setup status --applet 1
--omarchy-setup status --install-info
--omarchy-setup status --catalog
--omarchy status
--omarchy-setup add --key-bind --key SUPER+U
--install-info --schema=3
--install-info --http-allow=a.lan
--install-info --refresh=codex
--install-info --session-bus=antigravity
--detect --detect
--det
--addr 192.168.1.20
--port-own 3000
--frontend app --catalog
--frontend=app --catalog
--app --catalog
--askpass /tmp/x --catalog";

/// Refused before anything runs, whatever the front end; the values are never said.
#[test]
fn bad_command_lines_run_nothing() {
    let h = Home::new();
    let check = |args: &[&str], env: &[(&str, &str)]| {
        let out = h.output(args, env);
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        assert!(out.stdout.is_empty(), "{args:?}");
        let err = String::from_utf8(out.stderr).unwrap();
        assert_eq!(err, BAD_ARGS, "{args:?}");
    };
    assert!(BAD.lines().count() > 200);
    for line in BAD.lines() {
        check(&line.split(' ').collect::<Vec<_>>(), &[]);
    }
    // Values with a space, a line end, or that are too long.
    let long = "x".repeat(201);
    for args in [
        &["--port-owner", " 80"][..],
        &["--port-owner", "80 "],
        &["--read-dropped", "2f\n"],
        &["--read-dropped", "2f 74"],
        &["--usage-history", "read", "--applet", " 7"],
        &["--prompts", "set-persona", "--none", "--model", "a b"],
        &["--prompts", "set-persona", "--none", "--model", &long],
        &["--read-dropped", &"2f".repeat(4097)],
        // An option is never another one's value.
        &[
            "--usage-history",
            "record",
            "--applet",
            "7",
            "--sample",
            "--all",
        ],
        &["--omarchy-setup", "add", "--keybind", "--key", "--bar"],
    ] {
        check(args, &[]);
        check(args, &[(FRONTEND, "nonsense")]);
    }
    assert!(h.files().is_empty());
}

/// 1.x test_bad_site_id_lists_are_usage_errors.
#[test]
fn bad_site_ids_are_usage_errors() {
    let h = Home::new();
    let many: Vec<String> = (0..208).map(|n| format!("user-{n:08x}")).collect();
    let many = many.join(",");
    let base = ["--store=encrypted", "--applet=1", "--generation=0"];
    let one = ["ollama", "", "Claude", "user-deadbee", "site-claude", ".."];
    let list = [
        "claude,ollama",
        "claude,claude",
        ",",
        "claude,",
        ",claude",
        "claude ,chatgpt",
        "claude;chatgpt",
        "user-DEADBEEF",
        "../claude",
        &many,
    ];
    for (op, option) in [
        ("prepare", "--sites"),
        ("prune", "--known"),
        ("remove-site", "--site"),
    ] {
        for value in one.iter().chain(&list) {
            let last = format!("{option}={value}");
            let args = [&["--web-data", op], &base[..], &[&last]].concat();
            let out = h.output(&args, &[]);
            assert_eq!(out.status.code(), Some(2), "{option} {value}");
            assert!(out.stdout.is_empty());
        }
    }
    assert!(h.files().is_empty());
}

/// Settings in argv (1.x audit M1) and the 1.0 migration (plan Q7), in every form.
#[test]
fn data_and_migrate_are_refused() {
    let h = Home::new();
    let secret = "7b2270726976617465227d";
    let data =
        "hearthwire: --data is not accepted; --settings-backup export reads the settings itself\n";
    let gone = "hearthwire: --migrate is gone; 1.3 moves the data of release 1.0\n";
    // The name is what a failure prints, never the arguments (CodeQL: cleartext logging).
    for (name, args, line) in [
        ("--data alone", &["--data", secret][..], data),
        ("--data=", &["--data="], data),
        (
            "--data after status",
            &["--settings-backup", "status", "--data", secret],
            data,
        ),
        (
            "--data after import",
            &["--settings-backup", "import", "--data", secret],
            data,
        ),
        (
            "--data after export",
            &[
                "--settings-backup",
                "export",
                "--applet=7",
                "--data",
                secret,
            ],
            data,
        ),
        ("--migrate status", &["--migrate", "status"], gone),
        ("--migrate run", &["--migrate", "run"], gone),
        ("--migrate=run", &["--migrate=run", "--install-info"], gone),
        ("--migrate alone", &["--migrate"], gone),
    ] {
        for env in [&[][..], &[(FRONTEND, "app")], &[(FRONTEND, "nonsense")]] {
            let out = h.output(args, env);
            assert_eq!(out.status.code(), Some(2), "{name}");
            assert!(out.stdout.is_empty(), "{name}");
            assert_eq!(String::from_utf8(out.stderr).unwrap(), line);
        }
    }
    assert!(h.files().is_empty());
}

// --- the front end -----------------------------------------------------------------------

#[test]
fn an_unknown_front_end_runs_nothing() {
    let h = Home::new();
    for value in ["nonsense-secret", "", "App", "app ", "plasma\n"] {
        for line in [
            "--catalog",
            "--detect",
            "--json",
            "--json --providers=claude",
            "--settings-backup status",
            "--usage-history record --applet 3 --sample claude.session=5",
            "--web-data purge",
            "--install-info",
            "--prompts list",
            "--omarchy-setup add --autostart",
            "--agents-panel clear",
            "--chat-http-warned clear",
            "--port-owner 11434",
        ] {
            let args: Vec<&str> = line.split(' ').collect();
            let out = h.output(&args, &[(FRONTEND, value)]);
            assert_eq!(out.status.code(), Some(2), "{line}");
            assert!(out.stderr.is_empty(), "{line}");
            let want = error("bad-frontend") + "\n";
            assert_eq!(String::from_utf8(out.stdout).unwrap(), want, "{line}");
        }
    }
    assert!(h.files().is_empty());
}

/// Every command that takes `--applet`, with the other front end's id.
#[test]
fn each_front_end_refuses_the_others_ids() {
    let h = Home::new();
    let commands = [
        "--usage-history read",
        "--usage-history record --sample claude.session=5",
        "--usage-history clear",
        "--settings-backup status",
        "--settings-backup export",
        "--settings-backup import",
        "--web-data prepare --store encrypted --generation 0",
        "--web-data prune --store encrypted --generation 0 --known claude",
        "--web-data remove-site --store encrypted --generation 0 --site claude",
        "--web-data remove --store encrypted",
        "--chat-http-warned import",
    ];
    for command in commands {
        let base: Vec<&str> = command.split(' ').collect();
        let with = |id| [&base[..], &["--applet", id]].concat();
        let not_found = error("applet-not-found");
        assert_eq!(h.run(&with(APP_ID)), not_found, "{command}");
        for id in ["1", "7", "2147483647"] {
            assert_eq!(h.app(&with(id)), not_found, "{command}");
        }
    }
    assert!(h.files().is_empty());
}

#[test]
fn usage_history_round_trip() {
    let h = Home::new();
    let args = |op, id| ["--usage-history", op, "--applet", id];
    let record = |id| [&args("record", id)[..], &["--sample", "claude.session=5"]].concat();
    assert!(h.run(&record("7")).starts_with(r#"{"ok":true,"#));
    assert!(h.app(&record(APP_ID)).starts_with(r#"{"ok":true,"#));
    let folder = h.0.join(".local/share/hearthwire/usage-history");
    let names = || {
        let mut n: Vec<String> = fs::read_dir(&folder)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        n.sort();
        n
    };
    let app_file = format!("applet-{APP_ID}.json");
    assert_eq!(names(), [&app_file, "applet-7.json", "history.lock"]);
    assert_eq!(mode(&folder), 0o700);
    for n in names() {
        assert_eq!(mode(&folder.join(n)), 0o600);
    }
    assert!(h.run(&args("read", "7")).contains("claude"));
    let bad = [&args("record", "7")[..], &["--sample=claude.session=x"]].concat();
    assert_eq!(h.run(&bad), error("bad-sample"));
    // The app clears its own only.
    assert_eq!(
        h.app(&["--usage-history", "clear", "--all"]),
        error("applet-not-found")
    );
    assert_eq!(names().len(), 3);
    h.app(&args("clear", APP_ID));
    assert_eq!(names(), ["applet-7.json", "history.lock"]);
    h.run(&["--usage-history", "clear", "--all"]);
    assert!(!folder.exists());
}

// --- the other commands ------------------------------------------------------------------

#[test]
fn detect_names_the_installed_providers() {
    let h = Home::new();
    let ids = |text: &str| {
        let v = hw_contract::parse_json_value(text.as_bytes()).unwrap();
        assert_eq!(v["providers"], hw_contract::JsonValue::Array(vec![]));
        assert_eq!(v["catalog"].as_array().unwrap().len(), 7);
        v["installed_provider_ids"].to_string()
    };
    assert_eq!(ids(&h.run(&["--detect"])), "[]");
    fs::create_dir(h.0.join(".codex")).unwrap();
    write(&h.0.join("bin/claude"), "", 0o755);
    let before = h.files();
    assert_eq!(ids(&h.run(&["--detect"])), r#"["claude","codex"]"#);
    assert_eq!(
        ids(&h.app(&["--detect", "--json"])),
        r#"["claude","codex"]"#
    );
    assert_eq!(ids(&h.run(&["--detect", "--catalog"])), "[]");
    assert_eq!(h.files(), before);
}

#[test]
fn the_port_owner_is_one_word() {
    let h = Home::new();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port().to_string();
    let owner = |word| format!(r#"{{"ok":true,"owner":"{word}"}}"#);
    assert_eq!(h.run(&["--port-owner", &port]), owner("self"));
    drop(listener);
    assert_eq!(h.run(&["--port-owner", &port]), owner("none"));
    // TEST-NET-like: a home address this machine does not have.
    let args = ["--port-owner", &port, "--address=10.255.255.254"];
    assert_eq!(h.run(&args), owner("remote"));
}

#[test]
fn a_dropped_file_and_the_install_info() {
    let h = Home::new();
    let file = h.0.join("note.txt");
    write(&file, "a \"quoted\" line\n", 0o644);
    let hex: String = file
        .to_str()
        .unwrap()
        .bytes()
        .map(|b| format!("{b:02x}"))
        .collect();
    assert_eq!(
        h.run(&["--read-dropped", &hex]),
        r#"{"ok":true,"text":"a \"quoted\" line\n"}"#
    );
    let gone = format!("{hex}ff");
    let reply = h.run(&["--read-dropped", &gone]);
    assert!(reply.starts_with(r#"{"ok":false,"error":""#) && !reply.contains('/'));
    let info = h.run(&["--install-info"]);
    assert!(
        info.starts_with(r#"{"ok":true,"#) && !info.contains('/'),
        "{info}"
    );
}

#[test]
fn the_confirmed_http_sites() {
    let h = Home::new();
    let list = |sites: &str| format!(r#"{{"ok":true,"origins":[{sites}]}}"#);
    let run = |args: &[&str]| h.run(&[&["--chat-http-warned"], args].concat());
    assert_eq!(run(&["list"]), list(""));
    let one = list(r#""http://a.lan:80""#);
    assert_eq!(run(&["add", "--origin", "http://a.lan:80"]), one);
    assert_eq!(run(&["list"]), one);
    assert_eq!(run(&["clear"]), list(""));
    assert_eq!(run(&["list"]), list(""));
}

/// A pipe with no room left: the first byte written to it waits. (The handle that keeps it
/// open, the child's end.)
fn full_pipe(h: &Home, name: &str) -> (fs::File, Stdio) {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    const O_NONBLOCK: i32 = 0o4000;
    let p = h.0.join(name);
    assert!(Command::new("mkfifo").arg(&p).status().unwrap().success());
    let mut open = fs::File::options();
    open.read(true).write(true).custom_flags(O_NONBLOCK);
    let mut keep = open.open(&p).unwrap();
    for size in [4096, 1] {
        while keep.write(&vec![b'x'; size]).is_ok() {}
    }
    let end = fs::File::options().write(true).open(&p).unwrap();
    (keep, end.into())
}

/// Which of a process's memory, environment and open files its parent may look at.
fn open_to_its_parent(pid: u32) -> Vec<&'static str> {
    let denied = std::io::ErrorKind::PermissionDenied;
    let p = PathBuf::from(format!("/proc/{pid}"));
    let read = |name: &str| fs::File::open(p.join(name)).map(drop);
    [
        ("mem", read("mem")),
        ("environ", read("environ")),
        ("fd", fs::read_dir(p.join("fd")).map(drop)),
    ]
    .into_iter()
    .filter(|(_, r)| !r.as_ref().is_err_and(|e| e.kind() == denied))
    .map(|(name, _)| name)
    .collect()
}

/// What its parent may look at of `child`, a process that waits for us, once that is `want`
/// for a while (or after 4 seconds). The kernel hides every process for a moment while its
/// program starts, so one look says nothing.
fn settles(child: &mut std::process::Child, want: &[&str]) -> Vec<&'static str> {
    let until = std::time::Instant::now() + std::time::Duration::from_secs(4);
    let mut same = 0;
    loop {
        let open = open_to_its_parent(child.id());
        same = if open == want { same + 1 } else { 0 };
        if same == 10 || std::time::Instant::now() > until {
            // (An ended process shows nothing either.)
            assert!(child.try_wait().unwrap().is_none(), "it did not wait");
            return open;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

/// Runs the helper up to its first output, which waits: nothing of it can be looked at.
fn closed_at_its_reply(args: &[&str]) {
    let h = Home::new();
    let (out, err) = (full_pipe(&h, "out"), full_pipe(&h, "err"));
    let mut child = h
        .command(args, &[])
        .stdout(out.1)
        .stderr(err.1)
        .spawn()
        .unwrap();
    assert_eq!(settles(&mut child, &[]), [""; 0], "{args:?}");
    child.kill().unwrap();
    child.wait().unwrap();
}

/// No other program of the user, not even the parent, can look into the helper, whatever it
/// was asked: the first thing it does, so also when its arguments are refused.
#[test]
fn no_run_can_be_looked_into() {
    // An ordinary program can be (the test has teeth).
    let mut plain = Command::new("sleep").arg("30").spawn().unwrap();
    let all = ["mem", "environ", "fd"];
    assert_eq!(settles(&mut plain, &all), all);
    plain.kill().unwrap();
    plain.wait().unwrap();
    for args in [
        &["--no-such-option"][..],
        &["--detect"],
        &["--install-info"],
        &["--version"],
        &["--vault", "status"],
    ] {
        closed_at_its_reply(args);
    }
}

/// A usage run holds sign-in tokens: here its numbers are read and not yet printed.
#[cfg(feature = "test-transport")]
#[test]
fn a_usage_run_cannot_be_looked_into() {
    let scenario = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/scenarios/claude_ok");
    let fixtures = format!("--test-fixtures={}", scenario.display());
    closed_at_its_reply(&["--json", &fixtures]);
}

/// `--prompts` holds the text of the prompts: closed before it reads any (here it still
/// waits for the vault lock). Its own reads of /proc go on.
#[test]
fn a_prompts_run_cannot_be_looked_into() {
    let h = Home::new();
    let lock = h.0.join("rt/hearthwire/vault.lock");
    write(&lock, "", 0o600);
    fs::set_permissions(lock.parent().unwrap(), fs::Permissions::from_mode(0o700)).unwrap();
    let held = fs::File::options().write(true).open(&lock).unwrap();
    held.lock().unwrap();
    let mut child = h
        .command(&["--prompts", "list"], &[])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    assert_eq!(settles(&mut child, &[]), [""; 0]);
    drop(held);
    let out = child.wait_with_output().unwrap();
    assert_eq!(out.status.code(), Some(0));
    // From the mount table.
    assert_eq!(out.stdout, (error("locked") + "\n").into_bytes());
    assert!(out.stderr.is_empty());
}

/// A program the helper starts is an ordinary one again: its /proc files are the user's.
#[test]
fn a_program_the_helper_starts_is_an_ordinary_one() {
    let h = Home::new();
    hyprctl(
        &h,
        "stat -c %u \"/proc/$$/environ\" >> \"$HOME/whose\"; exit 1",
    );
    let out = add_key(&h).output().unwrap();
    assert_eq!(out.stdout, (error("os-error") + "\n").into_bytes());
    let me = std::os::unix::fs::MetadataExt::uid(&fs::metadata(&h.0).unwrap());
    let whose = fs::read_to_string(h.0.join("whose")).unwrap();
    assert!(whose.lines().count() > 0);
    assert!(whose.lines().all(|l| l == me.to_string()), "{whose}");
}

/// The chat folder is locked here: nothing is made, and no text box opens.
#[test]
fn a_locked_chat_folder() {
    let h = Home::new();
    let base = ["--store=encrypted", "--applet=1"];
    for op in [&["prepare", "--generation=0"][..], &["remove"]] {
        let reply = h.run(&[&["--web-data"], op, &base[..]].concat());
        assert!(
            reply.starts_with(r#"{"ok":false,"error":""#),
            "{op:?}: {reply}"
        );
    }
    assert_eq!(h.run(&["--prompts", "list"]), error("locked"));
    let add = ["--prompts", "add", "--kind=prompt"];
    assert_eq!(h.run(&add), error("missing-tool"));
    // A text box that would say it was opened.
    let script = "#!/bin/sh\n: > \"$HOME/opened\"\n";
    write(&h.0.join("bin/kdialog"), script, 0o755);
    assert_eq!(h.run(&add), error("locked"));
    assert!(!h.0.join("opened").exists());
    assert!(h.files().iter().all(|f| !f.0.ends_with("vault-encrypted")));
}

/// Export (Plasma's own config), status, import; then the app's.
#[test]
fn a_settings_backup() {
    let h = Home::new();
    let rc = "[Containments][3][Applets][7]\nplugin=io.github.flybytechprog.hearthwire\n\n\
        [Containments][3][Applets][7][Configuration][General]\nchatDefaultSite=grok\n";
    let config = h.0.join(".config/plasma-org.kde.plasma.desktop-appletsrc");
    write(&config, rc, 0o600);
    let run = |args: &[&str]| h.run(&[&["--settings-backup"], args].concat());
    assert_eq!(run(&["status"]), r#"{"ok":true,"exists":false}"#);
    let made = run(&["export", "--applet", "7"]);
    assert!(made.starts_with(r#"{"ok":true"#), "{made}");
    assert!(run(&["status", "--applet", "7"]).starts_with(r#"{"ok":true,"exists":true"#));
    let back = run(&["import"]);
    assert!(back.contains(r#""chatDefaultSite":"grok""#), "{back}");
    let home = h.0.to_str().unwrap();
    assert!(!(made + &back).contains(home));
    assert_eq!(run(&["export", "--applet", "8"]), error("applet-not-found"));
}

#[test]
fn the_omarchy_setup_and_agents_panel_commands() {
    let h = Home::new();
    let status = h.run(&["--omarchy-setup", "status"]);
    assert!(status.starts_with(r#"{"ok":true,"omarchy":"#));
    assert_eq!(h.app(&["--omarchy-setup", "status"]), status);
    let key = "SUPER+U\") os.execute(\"SENTINEL";
    let args = ["--omarchy-setup", "add", "--keybind", "--key", key];
    assert_eq!(h.run(&args), error("not-omarchy"));
    fs::create_dir(h.0.join(".config")).unwrap();
    let on = h.run(&["--omarchy-setup", "add", "--autostart"]);
    assert!(on.contains(r#""autostart":true"#));
    let off = h.app(&["--omarchy-setup", "remove", "--autostart"]);
    assert_eq!(off, status);

    let usage = h.0.join(".local/state/omarchy/agents/usage");
    let ours = usage.join("hearthwire-claude.json");
    let theirs = usage.join("claude.json");
    write(&ours, "{}", 0o600);
    write(&theirs, "{}", 0o600);
    let clear = "--agents-panel";
    h.run(&[clear, "clear", "--keep-providers=claude"]);
    assert!(ours.exists());
    assert!(h.app(&[clear, "stale"]).starts_with(r#"{"ok":true"#));
    h.app(&[clear, "clear"]);
    assert!(!ours.exists() && theirs.exists());
}

// --- a stop signal, core files, exit codes -------------------------------------------------

/// `hyprctl` as a real program: it notes its core limits, then acts as `then` says.
fn hyprctl(h: &Home, then: &str) {
    write(
        &h.0.join(".config/hypr/hyprland.lua"),
        "-- Omarchy\nrequire(\"default.hypr.omarchy\")\n",
        0o644,
    );
    fs::create_dir(h.0.join("omarchy")).unwrap();
    let script =
        format!("#!/bin/sh\necho \"$(ulimit -Sc) $(ulimit -Hc) $1\" >> \"$HOME/calls\"\n{then}\n");
    write(&h.0.join("bin/hyprctl"), &script, 0o755);
}

fn add_key(h: &Home) -> Command {
    let mut c = h.command(
        &["--omarchy-setup", "add", "--keybind", "--key=SUPER+SHIFT+U"],
        &[],
    );
    c.env("OMARCHY_PATH", h.0.join("omarchy"));
    c.env(
        "PATH",
        format!("{}:/usr/bin:/bin", h.0.join("bin").display()),
    );
    c
}

/// A quit app during a change: the undo, the fixed reply and exit 143.
#[test]
fn a_stop_signal_undoes_and_says_so() {
    let h = Home::new();
    // The question about error lines after the change never ends.
    hyprctl(
        &h,
        "case \"$1\" in binds) echo '[]';; configerrors) \
         if test -e \"$HOME/.config/hypr/hearthwire.lua\"; then : > \"$HOME/there\"; sleep 30; fi;; \
         *) exit 1;; esac",
    );
    let config = h.0.join(".config/hypr/hyprland.lua");
    let before = fs::read(&config).unwrap();
    let child = add_key(&h)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while !h.0.join("there").exists() {
        assert!(std::time::Instant::now() < until, "the check never came");
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_ne!(fs::read(&config).unwrap(), before);
    let kill = format!("kill -TERM {}", child.id());
    assert!(
        Command::new("/bin/sh")
            .args(["-c", &kill])
            .status()
            .unwrap()
            .success()
    );
    let out = child.wait_with_output().unwrap();
    assert_eq!(out.status.code(), Some(143));
    assert_eq!(
        String::from_utf8(out.stdout).unwrap(),
        error("interrupted") + "\n"
    );
    assert!(out.stderr.is_empty());
    assert_eq!(fs::read(&config).unwrap(), before);
    assert!(!h.0.join(".config/hypr/hearthwire.lua").exists());
    // No tool of ours could leave a core file.
    let calls = fs::read_to_string(h.0.join("calls")).unwrap();
    assert!(calls.lines().all(|l| l.starts_with("0 0 ")), "{calls}");
}

/// Started with SIGCHLD ignored (as some desktops do), a tool's exit code still counts.
#[test]
fn an_inherited_ignored_sigchld_loses_no_exit_code() {
    let h = Home::new();
    hyprctl(&h, "exit 1");
    let plain = add_key(&h).output().unwrap();
    assert_eq!(plain.stdout, (error("os-error") + "\n").into_bytes());
    // The key is taken only when the call is known to have ended well.
    let taken = "echo '[{\"modmask\":65,\"key\":\"U\",\"description\":\"Mine\"}]'";
    write(
        &h.0.join("bin/hyprctl"),
        &format!("#!/bin/sh\n{taken}\n"),
        0o755,
    );
    let mut c = add_key(&h);
    let mut sh = Command::new("/bin/sh");
    sh.arg("-c")
        .arg("trap '' CHLD; exec \"$0\" \"$@\"")
        .arg(c.get_program())
        .args(c.get_args())
        .env_clear()
        .envs(c.get_envs().filter_map(|(k, v)| Some((k, v?))))
        .current_dir(&h.0);
    let want = (error("key-taken") + "\n").into_bytes();
    assert_eq!(sh.output().unwrap().stdout, want);
    assert_eq!(c.output().unwrap().stdout, want);
}

// --- the files after a usage run ---------------------------------------------------------

/// The records and the bar file come after the reply of a `--providers` run in app mode,
/// and change neither the reply nor the exit status.
#[cfg(feature = "test-transport")]
#[test]
fn a_usage_run_writes_what_the_app_asked_for() {
    let scenario =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/scenarios/synthetic_claude_ok");
    let fixtures = format!("--test-fixtures={}", scenario.display());
    let app = (FRONTEND, "app");
    let panel = ("HEARTHWIRE_AGENTS_PANEL", "claude");
    let bar = ("HEARTHWIRE_OMARCHY_BAR", "1");
    let list = "--providers=claude";
    let run = |args: &[&str], env: &[(&str, &str)]| {
        let h = Home::new();
        let usage = h.0.join(".local/state/omarchy/agents/usage");
        fs::create_dir_all(&usage).unwrap();
        let out = h.run_as(&[&[fixtures.as_str(), "--json"], args].concat(), env);
        let record = fs::read_to_string(usage.join("hearthwire-claude.json")).ok();
        let bar = h.0.join(".local/state/hearthwire/bar/usage.json");
        let modes = bar.exists().then(|| mode(&bar));
        (out, record, modes)
    };
    let plain = run(&[list], &[app]).0;
    let (out, record, modes) = run(&[list], &[app, panel, bar]);
    assert_eq!(out, plain);
    assert_eq!(modes, Some(0o600));
    let record = record.unwrap();
    // The recorded run's own time, not today's.
    let when = plain.split("\"generated_at\":\"").nth(1).unwrap();
    assert!(record.contains(&when[..16]), "{record}");
    for (args, env) in [
        (&[list][..], &[panel, bar][..]),
        (&[list], &[(FRONTEND, "plasma"), panel, bar]),
        (&[], &[app, panel, bar]),
        (&["--catalog", list], &[app, panel, bar]),
        (&["--detect", list], &[app, panel, bar]),
        (&[list], &[app, ("HEARTHWIRE_AGENTS_PANEL", "Claude")]),
        (&[list], &[app, ("HEARTHWIRE_OMARCHY_BAR", "true")]),
    ] {
        let (_, record, modes) = run(args, env);
        assert!(record.is_none() && modes.is_none(), "{args:?} {env:?}");
    }
}
