//! 1.x tests/test_vault.py, test_vault_app_mode.py and the stops of test_vault_signals.py
//! and test_vault_worker.py, on stand-ins with their own clock (testkit.rs).

use std::cell::Cell;
use std::os::unix::fs::symlink;

use super::*;
use crate::programs::{FINISH, LOOK};
use crate::testkit::{
    NEW, OLD, Rig, Unmount, Watch, World, at_every_look, chmod, mode, names, run_with, write,
};
use Operation::{
    AddKey, AutoUnlock, ChangePassphrase, Create, Destroy, Lock, RemoveKey, Status, Unlock,
    UnlockWallet,
};

const LOCKED: &str = r#"{"ok":true,"state":"locked","wallet":"unavailable","missing":["kwallet-query","qdbus6","openssl"]}"#;
const UNLOCKED: &str = r#"{"ok":true,"state":"unlocked","wallet":"unavailable","missing":["kwallet-query","qdbus6","openssl"]}"#;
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

/// The user's own variables reach the tools. That ours do not is `Step::start`'s work:
/// tests/processes.rs and crate `hearthwire`'s vault_cli.rs look at it.
#[test]
fn the_tools_get_the_users_environment() {
    let r = Rig::app("env");
    assert_eq!(r.say(Create), "ok");
    let names = r.fake.0.env_names.borrow();
    assert!(names.iter().any(|n| n == "XDG_RUNTIME_DIR"));
}

/// With it libsecret would keep the key in a file of its own, where busctl does not look.
/// gocryptfs hands its environment on to the secret-tool it starts.
#[test]
fn no_tool_gets_another_place_for_the_key() {
    for front in ["app", "plasma"] {
        let more = [(frontend::VARIABLE, front), ("SECRET_BACKEND", "file")];
        let r = Rig::with("backend", &more).locked().with_slot().with_key();
        for op in [Status, AddKey, UnlockWallet, Lock, RemoveKey, Destroy] {
            assert!(!r.say(op).contains("failed"), "{op:?}");
        }
        let names = r.fake.0.env_names.borrow();
        assert!(names.iter().any(|n| n == "XDG_RUNTIME_DIR"));
        assert!(!names.iter().any(|n| n == "SECRET_BACKEND"), "{front}");
    }
}

// --- create, unlock, lock ------------------------------------------------------------------

#[test]
fn create_makes_a_private_folder_and_opens_it() {
    let r = Rig::new("create");
    write(&r.keys().join("note"), "of an older folder");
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

/// A finished gocryptfs is not believed: only the mount table is. A mount of our folder that
/// fails the check does not stay; a stranger's is not ours to take down.
#[test]
fn a_mount_that_is_not_verified_is_taken_down() {
    for (from, to, theirs) in [
        ("fuse.gocryptfs", "fuse.other", true),
        ("data/hearthwire/vault", "data/other/vault", true),
        ("rw,user_id", "rw,allow_other,user_id", false),
        ("rw,nosuid", "rw,allow_root", false),
        ("user_id=", "user_id=9", false),
    ] {
        let r = Rig::new("unverified").locked();
        r.act().edit.set((from, to));
        assert_eq!(r.say(Unlock), "not-verified", "{to}");
        assert_eq!(r.tools_run().len(), if theirs { 1 } else { 2 }, "{to}");
        assert_eq!(r.mounted(), theirs, "{to}");
        // Sealed only when nothing is mounted there.
        assert_eq!(mode(&r.point()), if theirs { 0o700 } else { 0o500 });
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

/// Another program's dead mount, or a gocryptfs of another folder: never unmounted.
#[test]
fn a_strangers_dead_mount_is_left_alone() {
    for (from, to) in [
        ("fuse.gocryptfs", "fuse.sshfs"),
        (
            "/data/hearthwire/vault rw,user_id",
            "/data/other rw,user_id",
        ),
    ] {
        let r = Rig::new("dead-stranger").locked();
        r.mount_line(from, to);
        write(&r.point().with_file_name("dead"), "");
        for op in [Status, Create, Unlock, Lock, ChangePassphrase, Destroy] {
            assert_eq!(r.say(op), "not-verified", "{op:?}");
        }
        assert!(r.mounted() && r.tools_run().is_empty());
        assert!(r.cipher().join("abcdef").exists());
    }
}

/// gocryptfs writes a `_` for every comma into the table (N-e).
#[test]
fn an_own_dead_mount_of_a_folder_with_a_comma_is_cleaned_up() {
    for op in [Status, Lock] {
        let r = Rig::new("de,ad").locked();
        r.mount_line("de_ad", "de_ad");
        write(&r.point().with_file_name("dead"), "");
        assert_eq!(r.say(op), if op == Lock { "ok" } else { LOCKED });
        assert_eq!(r.tools_run(), ["fusermount3"]);
        assert!(!r.mounted());
    }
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
    std::fs::create_dir(r.root.join("data").join(base::FORMER_NAME)).unwrap();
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

/// Another session of the user has it open, at a mountpoint of its own: nothing goes, the key
/// neither.
#[test]
fn destroy_leaves_a_folder_that_is_open_elsewhere() {
    for r in [Rig::new("open,elsewhere"), Rig::app("open,elsewhere")] {
        let r = r.locked().with_slot().with_key();
        let table = r.root.join("mountinfo");
        let line = World::line(r.cipher().to_str().unwrap(), "/run/other/vault");
        write(&table, &line);
        assert_eq!(r.say(Destroy), "not-locked");
        assert!(r.cipher().join("abcdef").exists() && r.slot_works() && r.key_works());
        assert!(r.tools_run().is_empty() && r.asked().is_empty());
        // Another folder's does not count.
        write(
            &table,
            &line.replace("hearthwire/vault", "hearthwire/vault2"),
        );
        assert_eq!(r.say(Destroy), "ok");
        assert!(!r.cipher().exists());
    }
}

/// The passphrase works beside a slot, with gocryptfs's own config.
#[test]
fn the_passphrase_never_uses_the_slot() {
    for r in [Rig::new("beside-slot"), Rig::app("beside-slot")] {
        let r = r.locked().with_slot().with_key();
        assert_eq!(r.say(Unlock), "ok");
        assert!(!r.calls()[0].contains(&"-config".to_owned()));
        assert!(r.asked().is_empty());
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
        r#"{"ok":true,"state":"locked","wallet":"unavailable","keyring":"secret-service","keyringStorage":"unknown","missing":["secret-tool","openssl"]}"#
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

/// The first look at which a stop finds the mount up and gocryptfs not saying so yet.
fn first_undo() -> usize {
    (0..500)
        .find(|at| {
            let r = Rig::new("undo-probe").locked();
            r.fake.0.stop_at.set(Some(*at));
            r.say(Unlock);
            r.tools_run().contains(&"fusermount3".to_owned())
        })
        .unwrap()
}

/// The unmount of the undo is retried like any other, whatever the stop flag says.
#[test]
fn the_undo_of_a_mount_is_retried() {
    let first = first_undo();
    let r = Rig::new("undo").locked();
    r.fake.0.stop_at.set(Some(first));
    r.act().stuck.set(2);
    assert_eq!(r.say(Unlock), "stopped");
    assert!(!r.mounted());
    assert_eq!(mode(&r.point()), 0o500);
}

/// The files another session, with a runtime folder and so a lock of its own, has put into
/// the same data folder while our create dialog was open. Returns what is left.
fn create_beside(files: &[&str], code: i32, stop: bool) -> (Res<J>, Vec<String>) {
    let r = Rig::new("beside");
    r.act().init_code.set(code);
    let (cipher, clock) = (r.cipher(), &r.fake.0.clock);
    let start = clock.get();
    let did = Cell::new(false);
    let kit = Watch(&r.fake, &|| {
        if clock.get() > start + Duration::from_millis(50) && !did.replace(true) {
            for f in files {
                write(&cipher.join(f), "theirs");
            }
            if stop {
                r.fake.0.stop_at.set(Some(0));
            }
        }
    });
    let reply = run(Create, &r.env, &r.places, &kit);
    assert!(did.get());
    (reply, names(&cipher))
}

/// Data loss: a cancelled, failed or stopped `create` keeps a config that may be another's.
#[test]
fn a_create_never_deletes_another_sessions_config() {
    const CONF: &str = "gocryptfs.conf";
    const IV: &str = "gocryptfs.diriv";
    const TEMP: &str = "gocryptfs.conf.tmp";
    // Exit 9: our gocryptfs wrote nothing, so whatever is there is not ours.
    for files in [&[CONF, IV][..], &[CONF], &[TEMP], &[CONF, TEMP, IV]] {
        let (reply, left) = create_beside(files, 9, false);
        assert_eq!(reply, refuse("cancelled"));
        assert_eq!(left.len(), files.len(), "{files:?}: {left:?}");
    }
    // Failed or stopped: a whole folder stays, and one with a second writer in it.
    // A diriv alone, or beside a .tmp, was never ours either.
    for files in [
        &[CONF, IV][..],
        &[CONF, TEMP, IV],
        &[CONF, TEMP],
        &[IV],
        &[TEMP, IV],
    ] {
        for (code, stop, want) in [
            (1, false, Fail::Code("init-failed")),
            (1, true, Fail::Stopped),
            (-9, false, Fail::Code("init-failed")),
        ] {
            let (reply, left) = create_beside(files, code, stop);
            assert!(reply == Err(want) || (stop && reply.is_err()), "{reply:?}");
            assert_eq!(left.len(), files.len(), "{files:?} {code} {stop}: {left:?}");
        }
    }
}

/// Stopped before our gocryptfs started: it wrote nothing, so no file goes.
#[test]
fn a_create_that_never_started_deletes_no_file() {
    for theirs in [true, false] {
        let r = Rig::new("never-started");
        let cipher = r.cipher();
        let kit = Watch(&r.fake, &|| {
            // The folder is made right before the start; nothing else looks in between.
            if cipher.exists() && r.fake.0.stop_at.get().is_none() {
                if theirs {
                    write(&cipher.join("gocryptfs.conf.tmp"), "theirs");
                }
                r.fake.0.stop_at.set(Some(0));
            }
        });
        let reply = run(Create, &r.env, &r.places, &kit);
        assert_eq!(reply, Err(Fail::Stopped));
        assert!(r.tools_run().is_empty());
        assert_eq!(names(&cipher).len(), usize::from(theirs));
        assert_eq!(cipher.exists(), theirs);
    }
}

/// A config alone may be another session's that is just being made: it gets the time to
/// become whole.
#[test]
fn a_config_that_is_just_being_made_is_waited_for() {
    let r = Rig::new("being-made");
    r.act().init_code.set(1);
    let (cipher, clock) = (r.cipher(), &r.fake.0.clock);
    let start = clock.get();
    let kit = Watch(&r.fake, &|| {
        let since = clock.get() - start;
        if since > Duration::from_millis(50) {
            write(&cipher.join("gocryptfs.conf"), "theirs");
        }
        if since > Duration::from_millis(600) {
            write(&cipher.join("gocryptfs.diriv"), "theirs");
        }
    });
    let reply = run(Create, &r.env, &r.places, &kit);
    assert_eq!(reply, refuse("init-failed"));
    assert_eq!(names(&cipher), ["gocryptfs.conf", "gocryptfs.diriv"]);
}

/// What an unfinished `-init` of this run can have written goes; anything else stays (1.x
/// test_a_folder_with_more_than_temp_files_is_left_alone, but for the config alone).
#[test]
fn only_what_init_wrote_is_forgotten() {
    let vault = |r: &Rig, made| {
        let run = Programs {
            env: &r.env,
            mode: Mode::Plasma,
            kit: &r.fake,
        };
        let v = Vault {
            run,
            env: &r.env,
            places: &r.places,
            kit: &r.fake,
            mode: Mode::Plasma,
            tools: find_tools(run),
            keeper: Keeper::new(run),
            at: vaultmount::paths(&r.env).unwrap(),
        };
        v.forget_init(made);
    };
    for made in [true, false] {
        for one in ["gocryptfs.conf.tmp", "gocryptfs.conf"] {
            let r = Rig::new("forget");
            write(&r.cipher().join(one), "x");
            vault(&r, made);
            assert!(names(&r.cipher()).is_empty(), "{one}");
            assert_eq!(r.cipher().exists(), !made);
        }
    }
    for files in [
        &["gocryptfs.conf", "gocryptfs.conf.tmp"][..],
        &["gocryptfs.diriv"],
        &["other"],
        &["gocryptfs.conf.tmp", "other"],
        &["abcdef", "gocryptfs.conf"],
        &["gocryptfs.conf", "gocryptfs.diriv"],
    ] {
        let r = Rig::new("forget-more");
        for f in files {
            write(&r.cipher().join(f), "data");
        }
        vault(&r, true);
        assert_eq!(names(&r.cipher()), files);
    }
    let r = Rig::new("forget-link");
    std::fs::create_dir_all(r.cipher()).unwrap();
    symlink("/nowhere", r.cipher().join("gocryptfs.conf.tmp")).unwrap();
    vault(&r, true);
    assert_eq!(names(&r.cipher()), ["gocryptfs.conf.tmp"]);
}

/// Something else was mounted there while our dialog was open: it stays, whether our
/// gocryptfs then fails or we are stopped. A mount of our folder goes, also one that would
/// not pass the check.
#[test]
fn an_undone_unlock_leaves_only_a_strangers_mount() {
    // (gocryptfs's exit, stopped)
    for (code, stop) in [
        (9, false),
        (12, false),
        (1, false),
        (-9, false),
        (19, false),
        (0, true),
        (9, true),
    ] {
        for (from, to, theirs) in [
            ("data/hearthwire/vault", "data/other/vault", true),
            ("fuse.gocryptfs", "tmpfs", true),
            ("", "", false),
            ("rw,user_id", "rw,allow_other,user_id", false),
        ] {
            if code == 19 && !theirs {
                continue; // `busy` whoever's it is (above).
            }
            let r = Rig::new("strange").locked();
            r.act().mount_code.set(code);
            let line = World::line(r.cipher().to_str().unwrap(), r.point().to_str().unwrap());
            assert!(line.contains(from));
            let line = line.replacen(from, to, 1);
            let start = r.fake.0.clock.get();
            let did = Cell::new(false);
            let kit = Watch(&r.fake, &|| {
                let late = r.fake.0.clock.get() > start + Duration::from_millis(50);
                if late && !did.replace(true) {
                    std::fs::write(r.root.join("mountinfo"), &line).unwrap();
                    if stop {
                        r.fake.0.stop_at.set(Some(0));
                    }
                }
            });
            let reply = run(Unlock, &r.env, &r.places, &kit);
            let what = format!("{code} {stop} {to}: {reply:?}");
            if stop {
                assert_eq!(reply, Err(Fail::Stopped), "{what}");
            } else {
                assert!(reply.is_err(), "{what}");
                assert_eq!(reply == refuse("busy"), theirs, "{what}");
            }
            assert_eq!(r.mounted(), theirs, "{what}");
            assert_eq!(r.tools_run().len(), if theirs { 1 } else { 2 }, "{what}");
        }
    }
}

/// The lines of the mount table for our mountpoint, the top one last: what is mounted.
fn stack(r: &Rig) -> Vec<&'static str> {
    let text = std::fs::read_to_string(r.root.join("mountinfo")).unwrap();
    text.lines()
        .filter(|l| l.contains("/run/hearthwire/vault "))
        .map(|l| match l.contains("fuse.gocryptfs") {
            true if l.contains("data/other/vault") => "other",
            true => "ours",
            false => "tmpfs",
        })
        .collect()
}

/// Adds a line for our mountpoint on top of the mount table.
fn mount_on_top(r: &Rig, from: &str, to: &str) {
    let line = World::line(r.cipher().to_str().unwrap(), r.point().to_str().unwrap());
    assert!(line.contains(from));
    let table = r.root.join("mountinfo");
    let text = std::fs::read_to_string(&table).unwrap() + &line.replacen(from, to, 1);
    std::fs::write(table, text).unwrap();
}

/// R3-1, R3-2: the undo looks at the top mount and stops at the first that is not ours.
/// Whatever ended the unlock, a stranger's mount stays, and ours below it.
#[test]
fn the_undo_stops_at_a_strangers_mount() {
    // (gocryptfs's exit, stopped)
    for (code, stop) in [(0, true), (1, false), (9, false), (-9, false)] {
        for (first, then, left) in [
            // Ours came up and a stranger's went on top of it.
            (
                ("", ""),
                ("fuse.gocryptfs", "tmpfs"),
                &["ours", "tmpfs"][..],
            ),
            (
                ("", ""),
                ("data/hearthwire/vault", "data/other/vault"),
                &["ours", "other"],
            ),
            // Ours on top of a stranger's: only ours goes.
            (("fuse.gocryptfs", "tmpfs"), ("", ""), &["tmpfs"]),
            // Both of our folder.
            (("", ""), ("rw,user_id", "rw,allow_other,user_id"), &[]),
        ] {
            let r = Rig::new("stack").locked();
            r.act().mount_code.set(code);
            let reply = run_with(&r, Unlock, 20, || {
                mount_on_top(&r, first.0, first.1);
                mount_on_top(&r, then.0, then.1);
                if stop {
                    r.fake.0.stop_at.set(Some(0));
                }
            });
            let what = format!("{code} {stop} {first:?} {then:?}: {reply:?}");
            assert_eq!(reply == Err(Fail::Stopped), stop, "{what}");
            assert!(reply.is_err(), "{what}");
            assert_eq!(stack(&r), left, "{what}");
            // The bare mountpoint is sealed only when nothing at all is mounted there.
            let sealed = mode(&r.point()) == 0o500;
            assert_eq!(sealed, left.is_empty(), "{what}");
        }
    }
}

/// A stranger's mount that lands there while a busy unmount is retried ends the retries.
#[test]
fn the_undo_looks_again_before_every_unmount() {
    let r = Rig::new("look-again").locked();
    r.act().mount_code.set(1);
    r.act().stuck.set(1);
    mount_later(&r);
    assert_eq!(stack(&r), ["ours", "tmpfs"]);
    let unmounts = r.tools_run().into_iter().filter(|t| t == "fusermount3");
    assert_eq!(unmounts.count(), 1);
}

/// Ours comes up at 20 ms, gocryptfs fails at 100 ms, a stranger's lands in the first pause.
fn mount_later(r: &Rig) {
    let start = r.fake.0.clock.get();
    let step = Cell::new(0);
    let kit = Watch(&r.fake, &|| {
        let since = r.fake.0.clock.get() - start;
        if step.get() == 0 && since >= Duration::from_millis(20) {
            mount_on_top(r, "", "");
            step.set(1);
        } else if step.get() == 1 && since >= Duration::from_millis(400) {
            mount_on_top(r, "fuse.gocryptfs", "tmpfs");
            step.set(2);
        }
    });
    let reply = run(Unlock, &r.env, &r.places, &kit);
    assert_eq!(reply, refuse("mount-failed"));
    assert_eq!(step.get(), 2);
}

/// R3-1: something with files in it is mounted there while the `-init` dialog is open: the
/// mount after it is refused before gocryptfs starts, and that mount stays.
#[test]
fn a_create_leaves_a_mount_with_files_alone() {
    let r = Rig::new("with-files");
    let reply = run_with(&r, Create, 20, || {
        write(&r.point().join("theirs"), "x");
        mount_on_top(&r, "fuse.gocryptfs", "tmpfs");
    });
    assert_eq!(reply, refuse("mount-failed"));
    assert_eq!(stack(&r), ["tmpfs"]);
    assert_eq!(r.tools_run(), ["gocryptfs"], "only -init");
    assert!(r.point().join("theirs").exists());
    assert_eq!(names(&r.cipher()), ["gocryptfs.conf", "gocryptfs.diriv"]);
}

/// Exit 19 with something mounted there: no undo, also when it is a mount of our folder.
#[test]
fn an_exit_19_undoes_nothing() {
    for (from, to) in [("", ""), ("fuse.gocryptfs", "tmpfs")] {
        let r = Rig::new("nineteen-ours").locked();
        r.act().mount_code.set(19);
        let reply = run_with(&r, Unlock, 20, || mount_on_top(&r, from, to));
        assert_eq!(reply, refuse("busy"));
        assert_eq!(stack(&r).len(), 1);
        assert_eq!(r.tools_run(), ["gocryptfs"]);
        assert_eq!(mode(&r.point()), 0o700);
    }
}

/// gocryptfs writes a `_` for every comma of the folder's name into the mount table.
#[test]
fn a_folder_with_a_comma_in_its_path_opens() {
    let r = Rig::new("com,ma,s").locked();
    assert!(r.cipher().to_str().unwrap().contains(','));
    assert_eq!(r.say(Unlock), "ok");
    assert_eq!(r.say(Status), UNLOCKED);
    assert_eq!(r.say(Lock), "ok");
    assert!(!r.mounted());
    // And a stop takes its mount down.
    r.fake.0.looks.set(0);
    r.fake.0.stop_at.set(Some(first_undo()));
    assert_eq!(r.say(Unlock), "stopped");
    assert!(!r.mounted());
    assert!(r.tools_run().ends_with(&["fusermount3".to_owned()]));
}

/// N-f: the config is compared only after a stop. gocryptfs refuses the passphrase while
/// another session's change lands: that is no change of ours.
#[test]
fn a_failed_change_is_not_finished_by_another_sessions() {
    let r = Rig::new("others-change-fails").locked();
    r.act().passwd_code.set(12);
    // Later than the grace: the second dialog is open by then.
    r.act().wrong_after.set(1500);
    let reply = run_with(&r, ChangePassphrase, 1300, || {
        write(&r.root.join("next"), "theirs");
        std::fs::rename(r.root.join("next"), r.cipher().join("gocryptfs.conf")).unwrap();
    });
    assert_eq!(reply, refuse("wrong-passphrase"));
    assert_eq!(r.tools_run(), ["gocryptfs", "kdialog"]);
    assert_eq!(conf(&r), "theirs");
}

/// The mount table cannot be read at the undo: an unmount is tried all the same.
#[test]
fn a_stopped_unlock_without_a_mount_table_still_unmounts() {
    let mut r = Rig::new("no-table").locked();
    // A copy: the stand-ins need the table itself.
    r.places.mountinfo = r.root.join("view");
    std::fs::copy(r.root.join("mountinfo"), &r.places.mountinfo).unwrap();
    let start = r.fake.0.clock.get();
    let kit = Watch(&r.fake, &|| {
        if r.fake.0.clock.get() > start + Duration::from_millis(50) {
            let _ = std::fs::remove_file(r.root.join("view"));
            r.fake.0.stop_at.set(Some(0));
        }
    });
    let reply = run(Unlock, &r.env, &r.places, &kit);
    assert_eq!(reply, Err(Fail::Stopped));
    // Once, and nothing is sealed: what is there now is not known.
    assert_eq!(r.tools_run(), ["gocryptfs", "fusermount3"]);
    assert_eq!(mode(&r.point()), 0o700);
}

/// Whether it is unmounted is what the mount table says, not what fusermount3 returned.
#[test]
fn the_mount_table_decides_what_is_unmounted() {
    let r = Rig::new("says-so").locked();
    assert_eq!(r.say(Unlock), "ok");
    r.calls();
    r.act().unmount.set(Unmount::SaysSo);
    assert_eq!(r.say(Lock), "busy");
    assert_eq!(r.tools_run().len(), 3);
    assert!(r.mounted());
    r.act().unmount.set(Unmount::Grumbles);
    assert_eq!(r.say(Lock), "ok");
    assert_eq!(r.tools_run().len(), 1);
    assert_eq!(mode(&r.point()), 0o500);
}

#[test]
fn an_unmount_that_hangs_is_given_up() {
    let r = Rig::new("hung-unmount").locked();
    assert_eq!(r.say(Unlock), "ok");
    r.act().unmount.set(Unmount::Hangs);
    let t0 = r.fake.0.clock.get();
    assert_eq!(r.say(Lock), "os-error");
    let took = r.fake.0.clock.get() - t0;
    assert!(took >= TOOL_TIMEOUT && took < TOOL_TIMEOUT * 2, "{took:?}");
    assert_eq!(r.fake.0.cut.take(), ["fusermount3"]);
    assert!(r.mounted());
}

/// The undo itself fails: the folder stays open, and the next run says so.
#[test]
fn an_undo_that_cannot_unmount_hides_nothing() {
    let r = Rig::new("undo-stuck").locked();
    r.fake.0.stop_at.set(Some(first_undo()));
    r.act().stuck.set(100);
    assert_eq!(r.say(Unlock), "stopped");
    assert_eq!(
        r.tools_run(),
        ["gocryptfs", "fusermount3", "fusermount3", "fusermount3"]
    );
    r.fake.0.stop_at.set(None);
    assert_eq!(r.say(Status), UNLOCKED);
    r.act().stuck.set(0);
    assert_eq!(r.say(Lock), "ok");
}

/// The second dialog has answered but not ended: a stop ends gocryptfs first, and the reply
/// says what the config says, also when gocryptfs had just replaced it.
#[test]
fn a_stop_while_the_second_dialog_lingers_is_told_as_it_is() {
    let first = Cell::new(false);
    at_every_look(
        || {
            let r = Rig::new("lingers").locked();
            r.act().lingers.set(2000);
            r
        },
        ChangePassphrase,
        |r, reply, at| {
            let want = if reply == "ok" { NEW } else { OLD };
            assert_eq!(conf(r), want, "look {at}: {reply}");
            let cut = r.fake.0.cut.take();
            if cut.len() == 2 {
                assert_eq!(cut, ["gocryptfs", "kdialog"]);
                first.set(true);
            }
        },
    );
    assert!(first.get());
}

/// Another session changes the passphrase while our run is at a dialog, and we are stopped:
/// that is not our change.
#[test]
fn another_sessions_change_is_not_reported_as_ours() {
    // While the first dialog is open, and after it (the second one opens after a second).
    for (theirs, stop, dialogs) in [(20, 20, 0), (300, 1150, 1)] {
        let r = Rig::new("others-change").locked();
        let start = r.fake.0.clock.get();
        let did = Cell::new(false);
        let kit = Watch(&r.fake, &|| {
            let since = r.fake.0.clock.get() - start;
            if since >= Duration::from_millis(theirs) && !did.replace(true) {
                write(&r.root.join("next"), "theirs");
                std::fs::rename(r.root.join("next"), r.cipher().join("gocryptfs.conf")).unwrap();
            }
            if since >= Duration::from_millis(stop) && r.fake.0.stop_at.get().is_none() {
                r.fake.0.stop_at.set(Some(0));
            }
        });
        let reply = run(ChangePassphrase, &r.env, &r.places, &kit);
        assert_eq!(reply, Err(Fail::Stopped), "{theirs}");
        assert_eq!(conf(&r), "theirs");
        assert_eq!(r.tools_run().len(), 1 + dialogs);
    }
}

/// No reply names a path.
#[test]
fn no_reply_has_a_path() {
    let r = Rig::new("paths").with_wallet();
    let mut all = String::new();
    for op in [
        Status,
        Create,
        Status,
        Lock,
        Unlock,
        Lock,
        ChangePassphrase,
        AddKey,
        AddKey,
        UnlockWallet,
        AutoUnlock,
        RemoveKey,
        Destroy,
    ] {
        all += &r.say(op);
    }
    assert!(!all.contains('/') && !all.contains("hw-vault"), "{all}");
}
