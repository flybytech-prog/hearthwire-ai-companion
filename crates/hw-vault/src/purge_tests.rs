//! 1.x tests/test_webdata.py (purge) and tests/test_walletkey.py (purge and the wallet).

use std::cell::Cell;
use std::os::unix::fs::symlink;
use std::time::Duration;

use hw_desktop::base::Fail;

use super::*;
use crate::flow::Operation::{Lock, Purge, Unlock};
use crate::testkit::{Rig, World, at_every_look, chmod, names, write};
use crate::testwallet::Prompt;
use crate::walletcontract::{ENTRY, ENTRY_NEW};

const VAULT: &str = r#"{"ok":true,"removed":["vault"]}"#;
const FILES: &str = r#"{"ok":true,"removed":["vault","vault-keys"]}"#;
const ALL: &str = r#"{"ok":true,"removed":["vault","vault-keys","wallet-entry"]}"#;
const NOTHING: &str = r#"{"ok":true,"removed":[]}"#;

fn slot_rig(tag: &str) -> Rig {
    Rig::new(tag).locked().with_slot().with_staged()
}

fn without_runtime(r: &mut Rig) {
    let mut vars = r.env.vars.clone();
    vars.retain(|(k, _)| k != "XDG_RUNTIME_DIR");
    r.env = Env::new(vars, r.env.owner);
}

#[test]
fn purge_deletes_the_encrypted_folder_only() {
    let r = Rig::new("purge").locked();
    let app = r.root.join("data/hearthwire");
    write(&r.root.join("outside/precious"), "keep");
    symlink(r.root.join("outside"), r.cipher().join("link")).unwrap();
    write(&app.join("vault-keys/recovery.conf"), "x");
    write(&app.join("web/old"), "unknown: left alone");
    assert_eq!(r.say(Purge), FILES);
    assert_eq!(names(&app), ["web"]);
    assert!(app.join("web/old").exists());
    assert!(r.root.join("outside/precious").exists());

    // An empty app folder goes too; then there is nothing left to name.
    std::fs::remove_dir_all(app.join("web")).unwrap();
    assert_eq!(r.say(Purge), NOTHING);
    assert!(!app.exists());
    assert_eq!(r.say(Purge), NOTHING);
    // No tool ran, not even for a version.
    assert!(r.fake.0.env_names.borrow().is_empty() && r.tools_run().is_empty());
}

#[test]
fn purge_refuses_while_anything_is_mounted() {
    let mut r = Rig::new("purge-mounted").locked().with_slot();
    let table = r.root.join("mountinfo");
    let (cipher, point) = (r.cipher(), r.point());
    let line = |at: &str| World::line(cipher.to_str().unwrap(), at);
    let ours = line(point.to_str().unwrap());
    let elsewhere = line("/somewhere/else");
    let foreign = format!(
        "901 30 0:99 / {} rw - fuse.other other rw\n",
        point.display()
    );
    for (name, text) in [
        ("our folder at its mountpoint", &ours),
        ("our folder elsewhere", &elsewhere),
        ("another mount at our mountpoint", &foreign),
    ] {
        write(&table, text);
        assert_eq!(r.say(Purge), "not-locked", "{name}");
        assert!(r.cipher().join("abcdef").exists() && r.slot_works());
    }
    // Without a runtime folder in the environment: systemd's default, and the source.
    let run = r.root.join("run");
    without_runtime(&mut r);
    write(&table, &elsewhere);
    assert_eq!(r.say(Purge), "not-locked");
    r.places.default_runtime = run;
    let tmpfs = format!("1 1 0:9 / {} rw - tmpfs x rw\n", point.display());
    write(&table, &tmpfs);
    assert_eq!(r.say(Purge), "not-locked");
    std::fs::remove_file(&table).unwrap();
    assert_eq!(r.say(Purge), "os-error");
    assert!(r.slot_works() && r.asked().is_empty());
    write(&table, "");
    assert_eq!(r.say(Purge), ALL);
}

/// gocryptfs writes a `_` for every comma into the table (N-e).
#[test]
fn purge_sees_a_mount_of_a_folder_with_a_comma() {
    let r = Rig::new("pur,ge").locked();
    let line = World::line(r.cipher().to_str().unwrap(), "/somewhere/else");
    assert!(line.contains("pur_ge"));
    write(&r.root.join("mountinfo"), &line);
    assert_eq!(r.say(Purge), "not-locked");
    // The same folder, unlocked and locked by the helper.
    write(&r.root.join("mountinfo"), "");
    assert_eq!(r.say(Unlock), "ok");
    assert_eq!(r.say(Purge), "not-locked");
    assert_eq!(r.say(Lock), "ok");
    assert_eq!(r.say(Purge), VAULT);
}

#[test]
fn purge_deletes_nothing_when_something_odd_is_in_the_way() {
    let r = slot_rig("purge-odd");
    let app = r.root.join("data/hearthwire");
    let keys = r.keys();
    std::fs::rename(&keys, r.root.join("keys")).unwrap();
    symlink(r.root.join("keys"), &keys).unwrap();
    assert_eq!(r.say(Purge), "symlink");
    std::fs::remove_file(&keys).unwrap();
    write(&keys, "a file");
    assert_eq!(r.say(Purge), "not-directory");
    assert!(r.cipher().join("abcdef").exists());
    std::fs::remove_file(&keys).unwrap();

    let former = r.root.join("data").join(base::FORMER_NAME);
    std::fs::create_dir(&former).unwrap();
    assert_eq!(r.say(Purge), "legacy-data");
    std::fs::remove_dir(former).unwrap();
    std::fs::rename(&app, r.root.join("moved")).unwrap();
    symlink(r.root.join("moved"), &app).unwrap();
    assert_eq!(r.say(Purge), "symlink");
    assert!(r.root.join("moved/vault/abcdef").exists());
    assert!(r.asked().is_empty() && r.wallet().names().len() == 2);
}

/// Another run holds the vault lock: nothing goes.
#[test]
fn purge_waits_for_the_vault_lock_and_gives_up() {
    let r = slot_rig("purge-busy");
    assert_eq!(r.say(Lock), "ok"); // It makes the lock's file.
    let lock = std::fs::File::open(r.root.join("run/hearthwire/vault.lock")).unwrap();
    lock.lock().unwrap();
    assert_eq!(r.say(Purge), "busy");
    assert!(r.slot_works() && r.asked().is_empty());
}

/// 1.x test_purge_removes_vault_keys_and_the_entry, test_a_slot_of_this_folder_makes_…,
/// test_every_removal_clears_a_leftover_staging_entry and _need_no_openssl.
#[test]
fn purge_deletes_the_wallet_entries_too() {
    for slot in WALLET_SLOT {
        for openssl in [true, false] {
            let r = slot_rig("purge-wallet");
            let _ = std::fs::rename(r.keys().join("wallet.conf"), r.keys().join(slot));
            write(&r.keys().join("secret-service.conf"), "the app's");
            if !openssl {
                std::fs::remove_file(r.root.join("bin/openssl")).unwrap();
            }
            // The slot's file is there until the entry is gone.
            r.wallet().probe.set(Some(r.keys().join(slot)));
            assert_eq!(r.say(Purge), ALL, "{slot}");
            assert_eq!(r.wallet().probed.get(), Some(true));
            assert!(r.wallet().names().is_empty());
            assert!(!r.root.join("data/hearthwire").exists());
            assert_eq!(r.tools_run().is_empty(), !openssl, "overwritten first");
            assert_eq!(r.say(Purge), NOTHING);
        }
    }
    // Without a runtime folder, and without gocryptfs.
    let mut r = slot_rig("purge-bare");
    std::fs::remove_file(r.root.join("bin/gocryptfs")).unwrap();
    without_runtime(&mut r);
    assert_eq!(r.say(Purge), ALL);
}

/// There was a slot, but never an entry, or not any more: ok, and none is named.
#[test]
fn purge_names_the_entry_only_when_it_deleted_one() {
    let r = slot_rig("purge-no-entry");
    r.wallet().entries.borrow_mut().clear();
    assert_eq!(r.say(Purge), FILES);
    assert!(r.tools_run().is_empty());
}

/// Stricter than 1.x (test_purge_without_wallet_tools_only_deletes_files): ok means that the
/// entry is gone. Otherwise the slot's file stays, and the next run deletes the rest.
#[test]
fn purge_never_says_ok_while_an_entry_may_be_left() {
    type Change = fn(&Rig);
    let no_query: Change = |r| std::fs::remove_file(r.root.join("bin/kwallet-query")).unwrap();
    let no_qdbus: Change = |r| std::fs::remove_file(r.root.join("bin/qdbus6")).unwrap();
    let cases: [Change; 11] = [
        no_query,
        no_qdbus,
        |r| r.wallet().enabled.set(Some("false\n")),
        |r| r.wallet().enabled.set(None),
        |r| r.wallet().name.set(None),
        |r| r.wallet().name.set(Some("a/b\n")),
        |r| r.wallet().tells_keys.set(false),
        |r| r.wallet().removes.set(false),
        |r| r.wallet().handle.set("-1\n"),
        |r| r.wallet().sleeps.set(true),
        |r| {
            r.wallet().locked.set(true);
            r.wallet().prompt.set(Prompt::Cancels);
        },
    ];
    for (i, change) in cases.into_iter().enumerate() {
        let r = slot_rig("purge-fails");
        write(&r.keys().join("secret-service.conf"), "the app's");
        change(&r);
        assert_eq!(r.say(Purge), "wallet-failed", "case {i}");
        assert!(!r.cipher().exists(), "case {i}");
        assert_eq!(names(&r.keys()), ["secret-service.conf", "wallet.conf"]);
        assert_eq!(r.wallet().names(), [ENTRY, ENTRY_NEW], "case {i}");
        // Again, the same; and with the wallet back the rest goes.
        assert_eq!(r.say(Purge), "wallet-failed", "case {i}");
        let w = r.wallet();
        w.enabled.set(Some("true\n"));
        w.name.set(Some("kdewallet\n"));
        w.handle.set("7\n");
        w.tells_keys.set(true);
        w.removes.set(true);
        w.sleeps.set(false);
        w.prompt.set(Prompt::Opens);
        for tool in ["kwallet-query", "qdbus6"] {
            write(&r.root.join("bin").join(tool), "");
            chmod(&r.root.join("bin").join(tool), 0o755);
        }
        let rest = r#"{"ok":true,"removed":["vault-keys","wallet-entry"]}"#;
        assert_eq!(r.say(Purge), rest, "case {i}");
        assert!(r.wallet().names().is_empty());
        assert!(!r.root.join("data/hearthwire").exists());
    }
}

/// One of the two entries cannot be deleted: the other one still goes.
#[test]
fn purge_tries_both_entries() {
    let r = slot_rig("purge-one");
    r.wallet().keeps.set(ENTRY);
    assert_eq!(r.say(Purge), "wallet-failed");
    assert_eq!(r.wallet().names(), [ENTRY]);
}

/// A prompt nobody answers does not hold the uninstaller for ever.
#[test]
fn purge_gives_an_unanswered_prompt_up() {
    let r = slot_rig("purge-prompt");
    r.wallet().locked.set(true);
    r.wallet().prompt.set(Prompt::Waits);
    let start = r.fake.0.clock.get();
    assert_eq!(r.say(Purge), "wallet-failed");
    // Each entry: the overwrite's prompt and the delete's.
    let took = r.fake.0.clock.get() - start;
    assert!(took < Duration::from_secs(4 * 121), "{took:?}");
}

/// 1.x test_purge_without_a_slot_leaves_a_lone_staging_entry and
/// test_stray_vault_keys_leave_the_wallet_untouched.
#[test]
fn purge_asks_no_wallet_without_a_slot_of_this_folder() {
    for (kind, want) in [
        ("none", VAULT),
        ("empty", FILES),
        ("note", FILES),
        ("link", FILES),
        ("folder", FILES),
    ] {
        let r = slot_rig("purge-stray");
        std::fs::remove_dir_all(r.keys()).unwrap();
        let slot = r.keys().join("wallet.conf");
        match kind {
            "none" => {}
            "empty" => std::fs::create_dir(r.keys()).unwrap(),
            "note" => write(&r.keys().join("notes.txt"), "x"),
            "folder" => std::fs::create_dir_all(&slot).unwrap(),
            _ => {
                std::fs::create_dir(r.keys()).unwrap();
                write(&r.root.join("elsewhere"), "{}");
                symlink(r.root.join("elsewhere"), &slot).unwrap();
            }
        }
        assert_eq!(r.say(Purge), want, "{kind}");
        assert_eq!(r.wallet().names(), [ENTRY, ENTRY_NEW]);
        assert!(r.asked().is_empty() && r.tools_run().is_empty());
        assert_eq!(r.root.join("elsewhere").exists(), kind == "link");
    }
}

/// The entry is the widget's: the app does not touch it, and does not name it.
#[test]
fn purge_in_the_app_never_asks_the_wallet() {
    let r = Rig::app("purge-app").locked().with_slot();
    assert_eq!(r.say(Purge), FILES);
    assert_eq!(r.wallet().names(), [ENTRY]);
    assert!(r.asked().is_empty() && r.tools_run().is_empty());
}

/// Before the first delete: nothing went. After it: everything goes, without the overwrite.
#[test]
fn a_stop_at_any_step_of_purge() {
    for locked in [false, true] {
        let seen: [Cell<bool>; 2] = Default::default();
        at_every_look(
            || {
                let r = slot_rig("stop-purge");
                r.wallet().locked.set(locked);
                r
            },
            Purge,
            |r, reply, at| {
                let stopped = reply == "stopped";
                assert!(stopped || reply == ALL, "look {at}: {reply}");
                let whole = r.cipher().join("abcdef").exists() && r.slot_works();
                assert_eq!(whole, stopped, "look {at}");
                assert_eq!(r.wallet().names().len(), if stopped { 2 } else { 0 });
                assert_eq!(r.wallet().late_keys.get(), 0, "look {at}");
                if stopped {
                    assert!(r.asked().is_empty(), "look {at}");
                }
                seen[usize::from(!stopped && r.fake.0.looks.get() > at)].set(true);
            },
        );
        assert!(seen.iter().all(Cell::get));
    }
    let r = slot_rig("stop-first");
    r.fake.0.stop_at.set(Some(0));
    assert_eq!(r.run(Purge), Err(Fail::Stopped));
}
