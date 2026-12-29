//! Task 039: `--vault`, `--version` and `--help` through the real program, with stub tools in
//! a scratch home. A mount cannot be shown to it (it reads the kernel's table), so the flows
//! with an open folder are in hw-vault (tests/processes.rs); this is the command line, the
//! split into two processes, and that none of them can be looked into.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant};

use hw_desktop::frontend;

struct Home(PathBuf);

impl Drop for Home {
    fn drop(&mut self) {
        let _ = fs::write(self.0.join("go"), "");
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// gocryptfs runs its extpass words with a pipe, as the real one; kdialog waits for `go`.
const GOCRYPTFS: &str = r#"#!/bin/sh
[ "$1" = -version ] && { echo "gocryptfs v2.6.1; stub"; exit 0; }
echo "$PPID" > "$HOME/worker"
while [ $# -gt 0 ]; do
  if [ "$1" = -extpass ]; then set -- "$@" "$2"; n=$((n+1)); shift 2
  elif [ -n "$n" ]; then break
  else shift; fi
done
shift "$(($# - n))"
answer=$("$@") || exit 9
exit 12
"#;
const KDIALOG: &str = r#"#!/bin/sh
echo "$PPID" > "$HOME/asker"
env > "$HOME/env"
i=0
while [ ! -e "$HOME/go" ] && [ $i -lt 1500 ]; do sleep 0.02; i=$((i+1)); done
echo word
"#;

impl Home {
    fn new() -> Self {
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let d = std::env::temp_dir().join(format!("hw-vault-cli-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(d.join("bin")).unwrap();
        fs::create_dir(d.join("rt")).unwrap();
        fs::set_permissions(d.join("rt"), fs::Permissions::from_mode(0o700)).unwrap();
        Self(d)
    }

    fn with_tools() -> Self {
        let h = Self::new();
        for name in ["env", "sleep"] {
            std::os::unix::fs::symlink(
                Path::new("/usr/bin").join(name),
                h.0.join("bin").join(name),
            )
            .unwrap();
        }
        for (name, text) in [
            ("gocryptfs", GOCRYPTFS),
            ("kdialog", KDIALOG),
            ("fusermount3", "#!/bin/sh\nexit 1\n"),
        ] {
            let p = h.0.join("bin").join(name);
            fs::write(&p, text).unwrap();
            fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
        }
        let cipher = h.0.join("data/hearthwire/vault");
        fs::create_dir_all(&cipher).unwrap();
        fs::write(cipher.join("gocryptfs.conf"), "{}").unwrap();
        h
    }

    /// KDE Wallet's tools: enabled, open, without our entry. What was asked is in `asked`.
    fn with_wallet(self) -> Self {
        const QDBUS: &str = r#"#!/bin/sh
echo "$3" >> "$HOME/asked"
[ -z "$DBUS_SESSION_BUS_ADDRESS" ] || echo bus >> "$HOME/asked"
case "$3" in
  *isEnabled|*keyDoesNotExist) echo true ;;
  *localWallet) echo kdewallet ;;
  *) exit 1 ;;
esac
"#;
        const FAILS: &str = "#!/bin/sh\necho \"${0##*/}\" >> \"$HOME/asked\"\nexit 1\n";
        for (name, text) in [
            ("qdbus6", QDBUS),
            ("kwallet-query", FAILS),
            ("openssl", FAILS),
        ] {
            let p = self.0.join("bin").join(name);
            fs::write(&p, text).unwrap();
            fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
        }
        self
    }

    /// The keyring's: unlocked, without our item. secret-tool and openssl must not run.
    fn with_keyring(self) -> Self {
        const BUSCTL: &str = r#"#!/bin/sh
[ -z "$DBUS_SESSION_BUS_ADDRESS" ] || echo bus >> "$HOME/asked"
case " $* " in
  *" Locked ") echo Locked >> "$HOME/asked"; echo "b false" ;;
  *" SearchItems "*) echo SearchItems >> "$HOME/asked"; echo "aoao 0 0" ;;
  *) echo "$*" >> "$HOME/asked"; exit 1 ;;
esac
"#;
        const FAILS: &str = "#!/bin/sh\necho \"${0##*/}\" >> \"$HOME/asked\"\nexit 1\n";
        for (name, text) in [("busctl", BUSCTL), ("secret-tool", FAILS)] {
            let p = self.0.join("bin").join(name);
            fs::write(&p, text).unwrap();
            fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
        }
        self
    }

    fn asked(&self) -> String {
        let p = self.0.join("asked");
        let text = fs::read_to_string(&p).unwrap_or_default();
        let _ = fs::remove_file(p);
        text
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_hearthwire"));
        c.args(args)
            .env_clear()
            .env("HOME", &self.0)
            // Nothing but the stand-ins: never the real wallet's tools, and never a bus.
            .env("PATH", self.0.join("bin"))
            .env("DBUS_SESSION_BUS_ADDRESS", "")
            .env("XDG_DATA_HOME", self.0.join("data"))
            .env("XDG_RUNTIME_DIR", self.0.join("rt"))
            .env("HEARTHWIRE_FRONTEND", "plasma")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        c
    }

    fn number(&self, file: &str) -> Option<u32> {
        fs::read_to_string(self.0.join(file))
            .ok()?
            .trim()
            .parse()
            .ok()
    }
}

fn text(out: &Output, code: i32) -> &str {
    assert_eq!(out.status.code(), Some(code));
    assert!(out.stderr.is_empty());
    std::str::from_utf8(&out.stdout).unwrap()
}

fn error(code: &str) -> String {
    format!("{{\"ok\":false,\"error\":\"{code}\"}}\n")
}

/// scripts/install.sh and packaging/check-install.sh read the version this way: that alone,
/// whatever the environment says.
#[test]
fn the_version_and_the_help() {
    let h = Home::new();
    for frontend in ["plasma", "app", "nonsense"] {
        let run = |args: &[&str]| {
            let mut c = h.command(args);
            c.env("HEARTHWIRE_FRONTEND", frontend);
            c.output().unwrap()
        };
        let version = run(&["--version"]);
        assert_eq!(text(&version, 0), concat!(env!("CARGO_PKG_VERSION"), "\n"));
        let long = run(&["--help"]);
        assert!(text(&long, 0).starts_with("usage: hearthwire "));
        assert_eq!(run(&["-h"]).stdout, long.stdout);
    }
    assert_eq!(fs::read_dir(h.0.join("rt")).unwrap().count(), 0);
}

#[test]
fn the_replies_of_a_locked_folder() {
    let h = Home::with_tools();
    fs::write(h.0.join("go"), "").unwrap();
    let say = |args: &[&str]| {
        let out = h.command(&[&["--vault"], args].concat()).output().unwrap();
        text(&out, 0).to_owned()
    };
    let locked = r#"{"ok":true,"state":"locked","wallet":"unavailable","missing":["kwallet-query","qdbus6","openssl"]}"#;
    assert_eq!(say(&["status"]).trim_end(), locked);
    assert_eq!(say(&["create"]), error("exists"));
    assert_eq!(say(&["unlock"]), error("wrong-passphrase"));
    assert_eq!(
        say(&["unlock", "--method=passphrase"]),
        error("wrong-passphrase")
    );
    assert_eq!(say(&["change-passphrase"]), error("wrong-passphrase"));
    assert_eq!(say(&["lock"]), "{\"ok\":true}\n");
    for args in SLOT_LINES {
        assert_eq!(say(args), error("missing-tool"));
    }
    assert_eq!(say(&["destroy"]), "{\"ok\":true}\n");
    assert_eq!(say(&["status"]), "{\"ok\":true,\"state\":\"absent\"}\n");
    // An unknown front end: exit 2, before anything runs.
    let mut c = h.command(&["--vault", "create"]);
    c.env("HEARTHWIRE_FRONTEND", "kde");
    assert_eq!(text(&c.output().unwrap(), 2), error("bad-frontend"));
    assert!(!h.0.join("data/hearthwire/vault").exists());
}

const SLOT_LINES: [&[&str]; 4] = [
    &["unlock", "--method=wallet"],
    &["add-key", "--method=wallet"],
    &["remove-key", "--method=wallet"],
    &["auto-unlock"],
];

/// The slot's commands reach the tools of this front end's store through the real program,
/// and never the other's.
#[test]
fn the_slot_commands() {
    let h = Home::with_tools().with_wallet().with_keyring();
    let say = |args: &[&str], frontend: &str| {
        let mut c = h.command(&[&["--vault"], args].concat());
        let out = c.env("HEARTHWIRE_FRONTEND", frontend).output().unwrap();
        text(&out, 0).trim_end().to_owned()
    };
    let off = r#"{"ok":true,"state":"locked","wallet":"off","keyring":"secret-service","keyringStorage":"unknown"}"#;
    // Its own dialog is a file of root's, or nothing that asks for the passphrase works. The
    // gate runs the second branch (the app is not installed there); the reply of the first one
    // is also in hw-vault's flow/keyring_tests.rs, `the_keyring_in_a_status`.
    let dialog = Path::new(frontend::ASKPASS_PATH);
    if frontend::trusted_program(dialog, &frontend::real_lstat) {
        assert_eq!(say(&["status"], "app"), off);
        assert_eq!(h.asked(), "Locked\n");
    } else {
        let gone = r#"{"ok":true,"state":"unavailable","missing":["hearthwire-askpass"]}"#;
        assert_eq!(say(&["status"], "app"), gone);
        assert_eq!(say(SLOT_LINES[1], "app"), error("missing-tool").trim_end());
        assert_eq!(h.asked(), "");
    }
    let search = "SearchItems\n";
    for (args, reply, more) in [
        (SLOT_LINES[0], error("not-set-up"), String::new()),
        (SLOT_LINES[2], "{\"ok\":true}\n".into(), search.repeat(2)),
        (SLOT_LINES[3], error("not-set-up"), String::new()),
    ] {
        assert_eq!(say(args, "app"), reply.trim_end());
        assert_eq!(h.asked(), format!("Locked\n{more}"), "{args:?}");
    }

    let off = r#"{"ok":true,"state":"locked","wallet":"off"}"#;
    assert_eq!(say(&["status"], "plasma"), off);
    let [enabled, name, gone] =
        ["isEnabled", "localWallet", "keyDoesNotExist"].map(|m| format!("org.kde.KWallet.{m}\n"));
    assert_eq!(h.asked(), enabled);
    let both = format!("{enabled}{name}");
    for (args, word) in [
        (SLOT_LINES[0], "not-set-up"),
        (SLOT_LINES[1], "wallet-missing"),
        (SLOT_LINES[3], "not-set-up"),
    ] {
        assert_eq!(say(args, "plasma"), error(word).trim_end());
        assert_eq!(h.asked(), both, "{args:?}");
    }
    assert_eq!(say(SLOT_LINES[2], "plasma"), r#"{"ok":true}"#);
    assert_eq!(h.asked(), format!("{both}{gone}{gone}"));
}

/// `--web-data purge` runs in the worker too. Here only with data of the former name in the
/// way: past that it would look at this session's real runtime folder (hw-vault's
/// tests/processes.rs has the rest, with folders of its own).
#[test]
fn a_purge_is_refused_before_it_deletes() {
    let h = Home::with_tools().with_wallet();
    let slot = h.0.join("data/hearthwire/vault-keys/wallet.conf");
    fs::create_dir_all(slot.parent().unwrap()).unwrap();
    fs::write(&slot, "x").unwrap();
    let former = hw_desktop::base::FORMER_NAME;
    fs::create_dir_all(h.0.join("data").join(former)).unwrap();
    let out = h.command(&["--web-data", "purge"]).output().unwrap();
    assert_eq!(text(&out, 0), error("legacy-data"));
    assert!(slot.exists() && h.0.join("data/hearthwire/vault/gocryptfs.conf").exists());
    assert_eq!(h.asked(), "");
}

/// Which of a process's memory, environment and open files another program of the user may
/// look at.
fn open_to_us(pid: u32) -> Vec<&'static str> {
    let p = PathBuf::from(format!("/proc/{pid}"));
    assert!(p.exists(), "it is gone");
    let mem = fs::File::open(p.join("mem")).is_ok();
    let environ = fs::read(p.join("environ")).is_ok();
    let fds = fs::read_dir(p.join("fd")).is_ok();
    [(mem, "mem"), (environ, "environ"), (fds, "fd")]
        .into_iter()
        .filter_map(|(open, name)| open.then_some(name))
        .collect()
}

fn until(what: &str, is: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(20);
    while !is() {
        assert!(Instant::now() < end, "never: {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn is_ours(pid: u32, word: &str) -> bool {
    let line = fs::read(format!("/proc/{pid}/cmdline")).unwrap_or_default();
    String::from_utf8_lossy(&line)
        .split('\0')
        .any(|w| w == word)
}

/// The front, the worker and, in a change, the relay: all closed while a dialog is open. The
/// dialog's own environment has no variable of ours.
#[test]
fn no_process_of_a_vault_run_can_be_looked_into() {
    for (op, asker) in [("unlock", "gocryptfs"), ("change-passphrase", "relay")] {
        let h = Home::with_tools();
        let child: Child = h.command(&["--vault", op]).spawn().unwrap();
        until("the dialog", || h.0.join("env").exists());
        let worker = h.number("worker").unwrap();
        assert_ne!(worker, child.id(), "no second process");
        assert!(is_ours(worker, "--vault-worker"));
        for pid in [child.id(), worker] {
            assert_eq!(open_to_us(pid), [""; 0], "{op}");
        }
        let asking = h.number("asker").unwrap();
        if asker == "relay" {
            assert!(is_ours(asking, "--vault-relay"));
            assert_eq!(open_to_us(asking), [""; 0]);
        } else {
            // An ordinary program can be looked into (the test has teeth).
            assert_eq!(open_to_us(asking), ["mem", "environ", "fd"]);
        }
        fs::write(h.0.join("go"), "").unwrap();
        let out = child.wait_with_output().unwrap();
        assert_eq!(text(&out, 0), error("wrong-passphrase"));
        let env = fs::read_to_string(h.0.join("env")).unwrap();
        assert!(!env.contains("HEARTHWIRE_"));
    }
}

/// SIGKILL of the real front: gocryptfs and the dialog go, the lock is free.
#[test]
fn a_killed_front_leaves_nothing_running() {
    for op in ["unlock", "change-passphrase"] {
        let h = Home::with_tools();
        let mut child = h.command(&["--vault", op]).spawn().unwrap();
        until("the dialog", || h.0.join("env").exists());
        let pids = [h.number("worker").unwrap(), h.number("asker").unwrap()];
        child.kill().unwrap();
        child.wait().unwrap();
        let gone = |pid: u32| {
            fs::read_to_string(format!("/proc/{pid}/stat")).map_or(true, |s| s.contains(") Z "))
        };
        until("the end of the run", || pids.iter().all(|p| gone(*p)));
        let lock = h.0.join("rt/hearthwire/vault.lock");
        fs::File::open(lock).unwrap().try_lock().unwrap();
        assert!(!h.0.join("rt/hearthwire/passwd.status").exists());
        let point = h.0.join("rt/hearthwire/vault");
        if Path::new(&point).exists() {
            let mode = fs::metadata(&point).unwrap().permissions().mode() & 0o7777;
            assert_eq!(mode, 0o500);
        }
    }
}
