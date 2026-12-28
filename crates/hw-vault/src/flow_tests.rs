//! 1.x tests/test_vault.py, test_vault_app_mode.py and the stops of test_vault_signals.py
//! and test_vault_worker.py, on stand-ins with their own clock (testkit.rs).

use std::cell::Cell;
use std::os::unix::fs::symlink;

use super::*;
use crate::testkit::{NEW, OLD, Rig, chmod, mode, names, write};
use Operation::{ChangePassphrase, Create, Destroy, Lock, Slot, Status, Unlock};

const LOCKED: &str = r#"{"ok":true,"state":"locked","wallet":"unavailable"}"#;
const UNLOCKED: &str = r#"{"ok":true,"state":"unlocked","wallet":"unavailable"}"#;
const ABSENT: &str = r#"{"ok":true,"state":"absent"}"#;
const DAMAGED: &str = r#"{"ok":true,"state":"damaged"}"#;

fn unavailable(missing: &str) -> String {
    format!(r#"{{"ok":true,"state":"unavailable","missing":[{missing}]}}"#)
}

fn conf(r: &Rig) -> String {
    std::fs::read_to_string(r.cipher().join("gocryptfs.conf")).unwrap()
}

// --- the tools ---------------------------------------------------------------------------

#[test]
fn missing_tools_are_named_in_order_and_refuse_the_rest() {
    let r = Rig::new("tools").locked();
    r.act().version.set("gocryptfs v1.8.0; x\n");
    assert_eq!(r.say(Status), unavailable(r#""gocryptfs-v2""#));
    for op in [Create, Unlock, ChangePassphrase] {
        assert_eq!(r.say(op), "missing-tool");
    }
    r.act().version.set("gocryptfs v2.0\n");
    for (gone, list) in [
        ("fusermount3", r#""fusermount3""#),
        ("kdialog", r#""kdialog","fusermount3""#),
        ("gocryptfs", r#""gocryptfs","kdialog","fusermount3""#),
    ] {
        std::fs::remove_file(r.root.join("bin").join(gone)).unwrap();
        assert_eq!(r.say(Status), unavailable(list));
        for op in [Create, Unlock] {
            assert_eq!(r.say(op), "missing-tool", "{gone}");
        }
        // A change needs no fusermount3.
        let change = if gone == "fusermount3" {
            "ok"
        } else {
            "missing-tool"
        };
        assert_eq!(r.say(ChangePassphrase), change);
    }
    assert!(!r.mounted());
}

#[test]
fn a_relative_path_entry_is_not_searched() {
    let mut r = Rig::new("relative");
    for var in &mut r.env.vars {
        if var.0 == "PATH" {
            var.1 = "bin:.".into();
        }
    }
    r.env = Env::new(r.env.vars.clone(), r.env.owner);
    let all = r#""gocryptfs","kdialog","fusermount3""#;
    assert_eq!(r.say(Status), unavailable(all));
}

#[test]
fn the_runtime_folder_must_be_private() {
    let r = Rig::new("runtime").locked();
    chmod(&r.root.join("run"), 0o755);
    for op in [Status, Create, Unlock, Lock, ChangePassphrase, Destroy] {
        assert_eq!(r.say(op), "no-runtime-dir");
    }
    assert!(r.tools_run().is_empty());
}

#[test]
fn an_unknown_front_end_runs_nothing() {
    let r = Rig::with("front", &[(frontend::VARIABLE, "kde")]).locked();
    for op in [Status, Create, Unlock, Lock, ChangePassphrase, Destroy] {
        assert_eq!(r.say(op), "bad-frontend");
    }
    assert!(r.tools_run().is_empty());
}

/// Nothing of ours is for the tools (1.x test_vault_child_env.py; `Step::start` drops it
/// once more).
#[test]
fn the_tools_get_the_users_environment() {
    let r = Rig::app("env");
    assert_eq!(r.say(Create), "ok");
    let names = r.fake.0.env_names.borrow();
    assert!(names.iter().any(|n| n == "XDG_RUNTIME_DIR"));
}

// --- create, unlock, lock ------------------------------------------------------------------

#[test]
fn create_makes_a_private_folder_and_opens_it() {
    let r = Rig::new("create");
    write(&r.keys().join("wallet.conf"), "of an older folder");
    assert_eq!(r.say(Status), ABSENT);
    assert_eq!(r.say(Create), "ok");
    let calls = r.calls();
    let first: Vec<_> = calls.iter().map(|c| (&*c[0], &*c[1])).collect();
    assert_eq!(first, [("gocryptfs", "-init"), ("gocryptfs", "-q")]);
    assert_eq!(calls[0].last().unwrap(), r.cipher().to_str().unwrap());
    assert_eq!(calls[1].last().unwrap(), r.point().to_str().unwrap());
    assert_eq!(mode(&r.cipher()), 0o700);
    assert_eq!(mode(r.cipher().parent().unwrap()), 0o700);
    assert!(!r.keys().exists());
    assert_eq!(r.say(Status), UNLOCKED);
    for (op, word) in [(Create, "exists"), (Unlock, "ok")] {
        assert_eq!(r.say(op), word);
    }
    assert!(r.tools_run().is_empty());
    assert_eq!(r.say(Lock), "ok");
    assert_eq!(r.say(Create), "exists");
}

#[test]
fn a_failed_init_leaves_nothing() {
    for (code, word) in [
        (9, "cancelled"),
        (1, "init-failed"),
        (6, "exists"),
        (-9, "init-failed"),
    ] {
        let r = Rig::new("init-code");
        r.act().init_code.set(code);
        assert_eq!(r.say(Create), word);
        assert_eq!(r.tools_run(), ["gocryptfs"]);
        // 6 says the folder is in use: then it is not ours to delete.
        assert_eq!(r.cipher().exists(), code == 6);
        assert!(!r.mounted());
    }
}

/// An empty folder that was there before stays there.
#[test]
fn an_empty_cipher_folder_is_absent_and_is_kept() {
    let r = Rig::new("empty");
    std::fs::create_dir_all(r.cipher()).unwrap();
    assert_eq!(r.say(Status), ABSENT);
    assert_eq!(r.say(Unlock), "absent");
    r.act().init_code.set(9);
    assert_eq!(r.say(Create), "cancelled");
    assert!(r.cipher().exists());
    r.act().init_code.set(0);
    assert_eq!(r.say(Create), "ok");
}

#[test]
fn unlock_maps_the_exit_codes_and_seals() {
    for (code, word) in [
        (9, "cancelled"),
        (12, "wrong-passphrase"),
        (6, "absent"),
        (11, "absent"),
        (10, "mount-failed"),
        (19, "mount-failed"),
        (1, "mount-failed"),
        (-15, "mount-failed"),
    ] {
        let r = Rig::new("unlock-code").locked();
        r.act().mount_code.set(code);
        assert_eq!(r.say(Unlock), word);
        assert_eq!(mode(&r.point()), 0o500);
        assert_eq!(r.tools_run(), ["gocryptfs"]);
    }
}

/// Exit 19 with something mounted now: somebody else's, so it is left alone.
#[test]
fn an_exit_19_with_a_mount_there_is_busy() {
    let mut r = Rig::new("nineteen").locked();
    r.act().mount_code.set(19);
    // The table changes while gocryptfs runs.
    r.places.mountinfo = r.root.join("table");
    std::fs::write(r.root.join("table"), "").unwrap();
    let line = crate::testkit::World::line("/other", r.point().to_str().unwrap());
    let (table, clock) = (r.root.join("table"), &r.fake.0.clock);
    let start = clock.get();
    let kit = Watch(&r.fake, &|| {
        if clock.get() > start + Duration::from_millis(50) {
            std::fs::write(&table, &line).unwrap();
        }
    });
    let reply = run(Unlock, &r.env, &r.places, &kit);
    assert_eq!(reply, refuse("busy"));
    assert_eq!(r.tools_run(), ["gocryptfs"]);
    assert_eq!(std::fs::read_to_string(r.root.join("table")).unwrap(), line);
}

/// A fake whose every wait is watched.
struct Watch<'a>(&'a crate::testkit::Fake, &'a dyn Fn());

impl Sys for Watch<'_> {
    fn unix(&self) -> i64 {
        self.0.unix()
    }
    fn mono(&self) -> Duration {
        self.0.mono()
    }
    fn sleep(&self, d: Duration) {
        self.0.sleep(d);
        (self.1)();
    }
    fn stopped(&self) -> bool {
        self.0.stopped()
    }
    fn run(&self, call: Call<'_>) -> Done {
        self.0.run(call)
    }
}

impl Kit for Watch<'_> {
    fn start(
        &self,
        argv: &[OsString],
        env: &[(OsString, OsString)],
        ends: Ends,
    ) -> Option<Box<dyn Proc>> {
        self.0.start(argv, env, ends)
    }
    fn own_path(&self) -> Option<PathBuf> {
        self.0.own_path()
    }
    fn lstat(&self, path: &Path) -> Option<Meta> {
        self.0.lstat(path)
    }
}

/// The stand-in itself checks that the mountpoint is 0700 and empty when it is started.
#[test]
fn the_mountpoint_is_sealed_whenever_nothing_is_mounted() {
    let r = Rig::new("seal").locked();
    for _ in 0..2 {
        assert_eq!(r.say(Unlock), "ok");
        assert_eq!(r.say(Status), UNLOCKED);
        assert_eq!(r.say(Lock), "ok");
        assert_eq!(mode(&r.point()), 0o500);
        assert_eq!(r.say(Status), LOCKED);
    }
    // Locking a locked folder is success, and seals too.
    chmod(&r.point(), 0o700);
    r.calls();
    assert_eq!(r.say(Lock), "ok");
    assert_eq!(mode(&r.point()), 0o500);
    assert!(r.tools_run().is_empty());
}

#[test]
fn only_a_chats_own_leftovers_are_cleared() {
    let r = Rig::new("leftovers").locked();
    let web = r.point().join("web");
    write(&web.join("applet-7-g0/site-claude/x"), "tmpfs");
    write(&web.join("applet-12-g3/y"), "tmpfs");
    chmod(r.point().parent().unwrap(), 0o700);
    chmod(&r.point(), 0o500);
    assert_eq!(r.say(Unlock), "ok");
    assert_eq!(r.say(Lock), "ok");
    r.calls();

    for odd in [
        "file",
        "web/other",
        "web/applet-07-g0",
        "web/applet-7-g",
        "web/applet-7-g0x",
        "web/applet--1-g0",
    ] {
        let r = Rig::new("odd").locked();
        std::fs::create_dir_all(r.point().join("web/applet-1-g1")).unwrap();
        std::fs::create_dir_all(r.point().join(odd)).unwrap();
        chmod(r.point().parent().unwrap(), 0o700);
        assert_eq!(r.say(Unlock), "mount-failed", "{odd}");
        assert!(r.point().join(odd).exists());
        assert!(r.point().join("web/applet-1-g1").exists());
        assert!(r.tools_run().is_empty());
    }
    // A link or a file with a good name.
    let r = Rig::new("odd-link").locked();
    write(&r.root.join("outside/keep"), "x");
    std::fs::create_dir_all(r.point().join("web")).unwrap();
    symlink(r.root.join("outside"), r.point().join("web/applet-1-g1")).unwrap();
    chmod(r.point().parent().unwrap(), 0o700);
    assert_eq!(r.say(Unlock), "mount-failed");
    assert!(r.root.join("outside/keep").exists());
}

#[test]
fn links_are_never_followed() {
    let r = Rig::new("link-point").locked();
    std::fs::create_dir_all(r.root.join("run/hearthwire")).unwrap();
    std::fs::create_dir(r.root.join("elsewhere")).unwrap();
    symlink(r.root.join("elsewhere"), r.point()).unwrap();
    assert_eq!(r.say(Unlock), "symlink");
    assert!(r.tools_run().is_empty());
    std::fs::remove_file(r.point()).unwrap();

    let r = Rig::new("link-cipher");
    std::fs::create_dir(r.root.join("elsewhere")).unwrap();
    symlink(r.root.join("elsewhere"), r.root.join("data/hearthwire")).unwrap();
    for op in [Status, Create, Unlock, Destroy] {
        assert_eq!(r.say(op), "symlink");
    }
    let r = Rig::new("link-conf").locked();
    let conf = r.cipher().join("gocryptfs.conf");
    std::fs::rename(&conf, r.root.join("conf")).unwrap();
    symlink(r.root.join("conf"), &conf).unwrap();
    assert_eq!(r.say(Unlock), "symlink");
    // The lock file too.
    let r = Rig::new("link-lock").locked();
    std::fs::create_dir_all(r.root.join("run/hearthwire")).unwrap();
    symlink(r.root.join("x"), r.root.join("run/hearthwire/vault.lock")).unwrap();
    assert_eq!(r.say(Status), "symlink");
    assert!(!r.root.join("x").exists());
}

#[test]
fn a_folder_without_its_config_is_damaged() {
    let r = Rig::new("damaged");
    write(&r.cipher().join("abcdef"), "x");
    assert_eq!(r.say(Status), DAMAGED);
    for op in [Create, Unlock, ChangePassphrase] {
        assert_eq!(r.say(op), "damaged");
    }
    assert!(r.tools_run().is_empty());
    assert_eq!(r.say(Destroy), "ok");
    assert_eq!(r.say(Status), ABSENT);
}

/// A finished gocryptfs is not believed: only the mount table is, and what is not ours in
/// it does not stay.
#[test]
fn a_mount_that_is_not_verified_is_taken_down() {
    for (from, to) in [
        ("fuse.gocryptfs", "fuse.other"),
        ("data/hearthwire/vault", "data/other/vault"),
        ("rw,user_id", "rw,allow_other,user_id"),
        ("rw,nosuid", "rw,allow_root"),
        ("user_id=", "user_id=9"),
    ] {
        let r = Rig::new("unverified").locked();
        r.act().edit.set((from, to));
        assert_eq!(r.say(Unlock), "not-verified", "{to}");
        assert_eq!(r.tools_run(), ["gocryptfs", "fusermount3"]);
        assert!(!r.mounted());
        assert_eq!(mode(&r.point()), 0o500);
    }
    // Not another file system.
    let mut r = Rig::new("same-device").locked();
    r.places.other_device = |_, _| false;
    assert_eq!(r.say(Unlock), "not-verified");
    assert!(!r.mounted());
    // Nothing in the table at all.
    let r = Rig::new("no-line").locked();
    r.act().shows.set(false);
    assert_eq!(r.say(Unlock), "mount-failed");
    assert_eq!(mode(&r.point()), 0o500);
}

/// A foreign mount that was there before: refused, and never unmounted.
#[test]
fn a_foreign_mount_is_left_alone() {
    for (from, to) in [
        ("fuse.gocryptfs", "tmpfs"),
        ("rw,user_id", "rw,allow_other,user_id"),
    ] {
        let r = Rig::new("foreign").locked();
        r.mount_line(from, to);
        for op in [Status, Create, Unlock, Lock, ChangePassphrase, Destroy] {
            assert_eq!(r.say(op), "not-verified");
        }
        assert!(r.mounted() && r.tools_run().is_empty());
        assert!(r.cipher().join("abcdef").exists());
    }
}

#[test]
fn a_dead_mount_is_cleaned_up() {
    let dead = |r: &Rig| {
        r.mount_line("", "");
        write(&r.point().with_file_name("dead"), "");
    };
    for (op, word) in [
        (Status, LOCKED),
        (Lock, "ok"),
        (Unlock, "ok"),
        (Destroy, "ok"),
    ] {
        let r = Rig::new("dead").locked();
        dead(&r);
        assert_eq!(r.say(op), word, "{op:?}");
        assert_eq!(r.tools_run()[0], "fusermount3");
        assert_eq!(r.mounted(), op == Unlock);
    }
    let r = Rig::new("dead-stuck").locked();
    dead(&r);
    r.act().stuck.set(100);
    for op in [Status, Unlock, Lock, Destroy] {
        assert_eq!(r.say(op), "stale-mount");
    }
    assert!(r.cipher().join("abcdef").exists());
}

#[test]
fn lock_retries_then_says_busy_and_never_forces() {
    let r = Rig::new("busy").locked();
    assert_eq!(r.say(Unlock), "ok");
    r.calls();
    let naps = |r: &Rig| -> Vec<Duration> {
        let naps = r.fake.0.slept.take();
        naps.into_iter().filter(|d| *d > LOOK).collect()
    };
    naps(&r);
    r.act().stuck.set(3);
    assert_eq!(r.say(Lock), "busy");
    assert_eq!(naps(&r), UNMOUNT_RETRIES);
    let point = r.point().display().to_string();
    let want = ["fusermount3", "-u", &point].map(String::from).to_vec();
    assert_eq!(r.calls(), vec![want; 3]);
    assert!(r.mounted());
    assert_ne!(mode(&r.point()), 0o500, "the root of a mount is not sealed");
    r.act().stuck.set(2);
    assert_eq!(r.say(Lock), "ok");
    assert!(!r.mounted());
}

#[test]
fn a_held_lock_is_busy_or_waited_for() {
    let r = Rig::new("held").locked();
    assert_eq!(r.say(Lock), "ok");
    let file = std::fs::File::open(r.root.join("run/hearthwire/vault.lock")).unwrap();
    file.lock().unwrap();
    for op in [Status, Lock, Destroy] {
        assert_eq!(r.say(op), "busy");
        let slept: Duration = r.fake.0.slept.take().iter().sum();
        assert_eq!(slept, Duration::from_secs(5));
    }
    // These wait as long as it takes; a stop ends that.
    for op in [Create, Unlock, ChangePassphrase] {
        r.fake.0.looks.set(0);
        r.fake.0.stop_at.set(Some(10_000));
        assert_eq!(r.say(op), "stopped");
        assert!(r.fake.0.slept.take().iter().sum::<Duration>() > Duration::from_secs(300));
    }
    assert!(r.tools_run().is_empty());
}

/// The name of the first release's data folder (1.x `legacy-data`).
#[test]
fn old_data_that_waits_stops_a_new_folder() {
    let r = Rig::new("legacy").locked();
    std::fs::create_dir(r.root.join("data").join(base::former_folder())).unwrap();
    assert_eq!(r.say(Create), "legacy-data");
    assert_eq!(r.say(Unlock), "legacy-data");
    assert_eq!(r.say(Status), LOCKED);
    assert_eq!(r.say(Lock), "ok");
    assert_eq!(r.say(Destroy), "ok");
}

// --- change-passphrase ---------------------------------------------------------------------

#[test]
fn a_change_runs_two_dialogs_and_one_gocryptfs() {
    let r = Rig::new("change").locked();
    write(&r.root.join("run/hearthwire/passwd.status"), "0");
    write(&r.root.join("run/hearthwire/passwd.status.tmp"), "0");
    // Left by a power cut: gocryptfs would refuse to write its own.
    write(&r.cipher().join("gocryptfs.conf.tmp"), "cut");
    assert_eq!(r.say(ChangePassphrase), "ok");
    assert_eq!(conf(&r), NEW);
    assert_eq!(r.tools_run(), ["gocryptfs", "kdialog"]);
    assert_eq!(names(&r.root.join("run/hearthwire")), ["vault.lock"]);
    assert!(!r.cipher().join("gocryptfs.conf.tmp").exists());
}

#[test]
fn a_wrong_or_missing_passphrase_changes_nothing() {
    // (first dialog, gocryptfs, after ms, second dialog, reply, tools)
    let both = &["gocryptfs", "kdialog"][..];
    let one = &both[..1];
    for (first, code, after, second, word, tools) in [
        (0, 12, 300, 0, "wrong-passphrase", one),
        // Slower than the grace: the second dialog is closed again.
        (0, 12, 1200, 0, "wrong-passphrase", both),
        (1, 0, 0, 0, "cancelled", one),
        // However long gocryptfs takes to say so.
        (1, 0, 2000, 0, "cancelled", one),
        (0, 0, 0, 1, "cancelled", both),
        (0, 11, 5, 0, "absent", one),
        (0, 24, 300, 0, "os-error", one),
    ] {
        let r = Rig::new("wrong").locked();
        let act = r.act();
        act.first_code.set(first);
        act.passwd_code.set(code);
        act.wrong_after.set(after);
        act.second_code.set(second);
        assert_eq!(r.say(ChangePassphrase), word);
        assert_eq!(r.tools_run(), tools, "{first} {code} {after} {second}");
        assert_eq!(conf(&r), OLD);
        assert_eq!(names(&r.root.join("run/hearthwire")), ["vault.lock"]);
        // A killed run left this: it is not this run's answer.
        write(&r.root.join("run/hearthwire/passwd.status"), "0");
        assert_eq!(r.say(ChangePassphrase), word);
        assert_eq!(r.tools_run(), tools, "with an old marker");
        let cut = r.fake.0.cut.take();
        assert_eq!(cut.is_empty(), after != 1200, "{cut:?}");
    }
}

#[test]
fn a_change_needs_a_locked_folder_and_our_own_file() {
    let r = Rig::new("change-state");
    assert_eq!(r.say(ChangePassphrase), "absent");
    let r = Rig::new("change-open").locked();
    assert_eq!(r.say(Unlock), "ok");
    r.calls();
    assert_eq!(r.say(ChangePassphrase), "not-locked");
    assert_eq!(r.say(Destroy), "not-locked");
    assert_eq!(r.say(Lock), "ok");
    r.calls();
    // Replaced by an upgrade meanwhile: before any dialog.
    r.act().own.replace(None);
    assert_eq!(r.say(ChangePassphrase), "missing-tool");
    assert!(r.tools_run().is_empty());
}

/// A marker that is not a file of ours with a small number ends the change.
#[test]
fn an_odd_marker_is_refused() {
    let r = Rig::new("marker").locked();
    assert_eq!(r.say(Lock), "ok");
    let app = r
        .env
        .open(&r.root.join("run"), &["hearthwire"], false)
        .unwrap()
        .unwrap();
    let marker = r.root.join("run/hearthwire/passwd.status");
    assert_eq!(read_marker(&app), Ok(None));
    write(&marker, "255");
    assert_eq!(read_marker(&app), Ok(Some(255)));
    for bad in ["", "x", "1000", "-1", " 0"] {
        write(&marker, bad);
        assert_eq!(read_marker(&app), Err(OS_ERROR), "{bad:?}");
    }
    write(&marker, "0");
    let other = hw_core::storage::Owner(r.env.owner.0 + 1);
    assert_eq!(read_marker(&app.expecting(other).unwrap()), Err(OS_ERROR));
    std::fs::rename(&marker, r.root.join("real")).unwrap();
    symlink(r.root.join("real"), &marker).unwrap();
    assert_eq!(read_marker(&app), refuse("symlink"));
}

// --- destroy and the slots -----------------------------------------------------------------

#[test]
fn destroy_deletes_the_folder_and_nothing_else() {
    let r = Rig::new("destroy").locked();
    let app = r.root.join("data/hearthwire");
    write(&r.root.join("outside/keep"), "x");
    symlink(r.root.join("outside"), r.cipher().join("link")).unwrap();
    write(&r.keys().join("note"), "x");
    write(&app.join("usage-history.json"), "kept");
    assert_eq!(r.say(Unlock), "ok");
    assert_eq!(r.say(Lock), "ok");
    assert_eq!(r.say(Destroy), "ok");
    assert_eq!(names(&app), ["usage-history.json"]);
    assert_eq!(names(&r.root.join("run/hearthwire")), ["vault.lock"]);
    assert!(r.root.join("outside/keep").exists());
    assert_eq!(r.say(Destroy), "ok");
    assert_eq!(r.say(Status), ABSENT);
}

/// The slot's key is in the wallet: until 2.0 can remove it there, nothing goes.
#[test]
fn destroy_refuses_while_a_slot_is_there() {
    for app in [false, true] {
        for slot in [
            "wallet.conf",
            "wallet.conf.old",
            "wallet.conf.new",
            "secret-service.conf",
            "secret-service.conf.old",
            "secret-service.conf.new",
        ] {
            let r = if app {
                Rig::app("slot")
            } else {
                Rig::new("slot")
            }
            .locked();
            write(&r.keys().join(slot), "x");
            assert_eq!(r.say(Destroy), "not-yet", "{slot}");
            assert!(r.keys().join(slot).exists());
            assert!(r.cipher().join("abcdef").exists());
        }
    }
    // A key folder that is a link: only the link goes.
    let r = Rig::new("slot-link").locked();
    write(&r.root.join("outside/wallet.conf"), "x");
    symlink(r.root.join("outside"), r.keys()).unwrap();
    assert_eq!(r.say(Destroy), "ok");
    assert!(r.root.join("outside/wallet.conf").exists());
    assert!(std::fs::symlink_metadata(r.keys()).is_err());
}

#[test]
fn a_slot_command_does_nothing() {
    for r in [Rig::new("slots").locked(), Rig::app("slots").locked()] {
        write(&r.keys().join("wallet.conf"), "x");
        assert_eq!(r.say(Slot), "not-yet");
        assert!(r.tools_run().is_empty() && r.fake.0.looks.get() == 0);
        assert!(
            r.fake.0.env_names.borrow().is_empty(),
            "not even the version"
        );
        assert_eq!(names(&r.keys()), ["wallet.conf"]);
        assert!(!r.root.join("run/hearthwire").exists());
        // The passphrase works beside a slot, with gocryptfs's own config.
        assert_eq!(r.say(Unlock), "ok");
        assert!(!r.calls()[0].contains(&"-config".to_owned()));
    }
}

// --- app mode ------------------------------------------------------------------------------

#[test]
fn the_app_uses_only_its_own_dialog() {
    let r = Rig::app("app");
    std::fs::remove_file(r.root.join("bin/kdialog")).unwrap();
    for op in [Create, Lock, Unlock, Lock, ChangePassphrase] {
        assert_eq!(r.say(op), "ok");
    }
    for call in r.fake.0.calls.borrow().iter() {
        let asks = call.iter().any(|w| w == "--title");
        let ours = call.iter().any(|w| w == ASKPASS_PATH);
        assert_eq!(asks, ours, "{call:?}");
        assert!(!call.iter().any(|w| w.contains("kdialog")));
    }
    assert_eq!(
        r.say(Status),
        r#"{"ok":true,"state":"locked","wallet":"unavailable","keyring":"secret-service","keyringStorage":"unknown"}"#
    );
}

/// kdialog and a program of that name on PATH are there: neither stands in.
#[test]
fn an_untrusted_app_dialog_is_missing() {
    let r = Rig::app("untrusted").locked();
    write(&r.root.join("bin/hearthwire-askpass"), "");
    chmod(&r.root.join("bin/hearthwire-askpass"), 0o755);
    r.act().trusted.set(false);
    assert_eq!(r.say(Status), unavailable(r#""hearthwire-askpass""#));
    for op in [Create, Unlock, ChangePassphrase] {
        assert_eq!(r.say(op), "missing-tool");
    }
    assert!(r.tools_run().is_empty());
}

// --- a stop at every step --------------------------------------------------------------------

/// Runs `op` on a fresh rig once for each look at the stop flag, the stop at that look, and
/// once without. `check` gets the rig, the reply and the look.
fn at_every_look(make: impl Fn() -> Rig, op: Operation, check: impl Fn(&Rig, &str, usize)) {
    let mut at = 0;
    loop {
        let r = make();
        r.fake.0.stop_at.set(Some(at));
        let reply = r.say(op);
        check(&r, &reply, at);
        // The lock is free again, no marker is left, the mountpoint is sealed.
        assert!(!r.say(Status).contains("busy"));
        let files = names(&r.root.join("run/hearthwire"));
        assert!(
            files.iter().all(|f| f == "vault" || f == "vault.lock"),
            "{files:?}"
        );
        if !r.mounted() && r.point().exists() {
            assert_eq!(mode(&r.point()), 0o500, "look {at}");
        }
        if r.fake.0.looks.get() <= at {
            break; // It ended before this look: the undisturbed run.
        }
        at += 1;
    }
    assert!(at > 5, "only {at} looks");
}

#[test]
fn a_stop_at_any_step_of_unlock_leaves_it_locked_or_open() {
    let seen = [Cell::new(false), Cell::new(false)];
    at_every_look(
        || Rig::new("stop-unlock").locked(),
        Unlock,
        |r, reply, at| {
            assert!(["ok", "stopped"].contains(&reply), "look {at}: {reply}");
            assert_eq!(r.mounted(), reply == "ok", "look {at}");
            assert_eq!(conf(r), OLD);
            let tools = r.tools_run();
            let unmounts = tools.iter().filter(|t| *t == "fusermount3").count();
            if reply == "ok" {
                assert_eq!(unmounts, 0);
            } else if tools.contains(&"gocryptfs".to_owned()) {
                // Undone only what had not ended by itself.
                assert_eq!(r.fake.0.cut.take(), ["gocryptfs"], "look {at}");
            }
            seen[usize::from(unmounts > 0)].set(true);
        },
    );
    assert!(
        seen.iter().all(Cell::get),
        "no stop after the mount came up"
    );
}

#[test]
fn a_stop_at_any_step_of_create_leaves_nothing_or_a_whole_folder() {
    let seen: [Cell<bool>; 2] = Default::default();
    at_every_look(
        || Rig::new("stop-create"),
        Create,
        |r, reply, at| {
            assert!(["ok", "stopped"].contains(&reply), "look {at}: {reply}");
            assert_eq!(r.mounted(), reply == "ok", "look {at}");
            let whole = names(&r.cipher()) == ["gocryptfs.conf", "gocryptfs.diriv"];
            assert!(
                whole || !r.cipher().exists(),
                "look {at}: {:?}",
                names(&r.cipher())
            );
            assert!(whole || reply == "stopped");
            seen[usize::from(whole)].set(reply == "stopped" || seen[usize::from(whole)].get());
        },
    );
    assert!(seen.iter().all(Cell::get));
}

#[test]
fn a_stop_at_any_step_of_a_change_leaves_the_old_or_the_new_passphrase() {
    let finished = Cell::new(0);
    at_every_look(
        || Rig::new("stop-change").locked(),
        ChangePassphrase,
        |r, reply, at| {
            // Finished says ok, undone says interrupted: never the wrong way round.
            let want = if reply == "ok" { NEW } else { OLD };
            assert!(["ok", "stopped"].contains(&reply), "look {at}: {reply}");
            assert_eq!(conf(r), want, "look {at}");
            assert!(!r.cipher().join("gocryptfs.conf.tmp").exists(), "look {at}");
            finished.set(finished.get() + usize::from(reply == "ok"));
        },
    );
    assert!(finished.get() > 1, "a change that writes was cut off");
}

/// Past its last question gocryptfs gets 10 seconds, not for ever.
#[test]
fn a_gocryptfs_that_never_finishes_is_cut_off_and_undone() {
    for op in [Create, ChangePassphrase] {
        let make = || {
            let r = Rig::new("hangs");
            let r = if op == Create { r } else { r.locked() };
            r.act().hangs.set(true);
            r
        };
        // Late enough: it has written its first file by then.
        let r = make();
        r.fake.0.stop_at.set(Some(200));
        let t0 = r.fake.0.clock.get();
        assert_eq!(r.say(op), "stopped", "{op:?}");
        let took = r.fake.0.clock.get() - t0;
        assert!(took >= FINISH && took < Duration::from_secs(60), "{took:?}");
        assert_eq!(r.fake.0.cut.take(), ["gocryptfs"]);
        if op == Create {
            assert!(!r.cipher().exists());
        } else {
            assert_eq!(conf(&r), OLD);
            assert!(!r.cipher().join("gocryptfs.conf.tmp").exists());
        }
    }
}

/// The unmount of the undo is retried like any other, whatever the stop flag says.
#[test]
fn the_undo_of_a_mount_is_retried() {
    // The first look at which the mount is up and gocryptfs has not said so.
    let first = (0..500)
        .find(|at| {
            let r = Rig::new("undo-probe").locked();
            r.fake.0.stop_at.set(Some(*at));
            r.say(Unlock);
            r.tools_run().contains(&"fusermount3".to_owned())
        })
        .unwrap();
    let r = Rig::new("undo").locked();
    r.fake.0.stop_at.set(Some(first));
    r.act().stuck.set(2);
    assert_eq!(r.say(Unlock), "stopped");
    assert!(!r.mounted());
    assert_eq!(mode(&r.point()), 0o500);
}

/// What an unfinished `-init` wrote goes; a folder with anything else in it stays whole.
#[test]
fn only_what_init_wrote_is_forgotten() {
    let vault = |r: &Rig, made| {
        let v = Vault {
            env: &r.env,
            places: &r.places,
            kit: &r.fake,
            mode: Mode::Plasma,
            tools: find_tools(&r.env, Mode::Plasma, &r.fake).unwrap(),
            at: vaultmount::paths(&r.env).unwrap(),
        };
        v.forget_init(made);
    };
    for made in [true, false] {
        let r = Rig::new("forget");
        for f in ["gocryptfs.conf.tmp", "gocryptfs.conf", "gocryptfs.diriv"] {
            write(&r.cipher().join(f), "x");
        }
        vault(&r, made);
        assert!(names(&r.cipher()).is_empty());
        assert_eq!(r.cipher().exists(), !made);
    }
    let r = Rig::new("forget-more");
    write(&r.cipher().join("gocryptfs.conf"), "x");
    write(&r.cipher().join("abcdef"), "data");
    vault(&r, true);
    assert_eq!(names(&r.cipher()), ["abcdef", "gocryptfs.conf"]);
    let r = Rig::new("forget-link");
    std::fs::create_dir_all(r.cipher()).unwrap();
    symlink("/nowhere", r.cipher().join("gocryptfs.conf.tmp")).unwrap();
    vault(&r, true);
    assert_eq!(names(&r.cipher()), ["gocryptfs.conf.tmp"]);
}

/// No reply names a path.
#[test]
fn no_reply_has_a_path() {
    let r = Rig::new("paths");
    let mut all = String::new();
    for op in [
        Status,
        Create,
        Status,
        Lock,
        Unlock,
        Lock,
        ChangePassphrase,
        Destroy,
        Slot,
    ] {
        all += &r.say(op);
    }
    assert!(!all.contains('/') && !all.contains("hw-vault"), "{all}");
}
