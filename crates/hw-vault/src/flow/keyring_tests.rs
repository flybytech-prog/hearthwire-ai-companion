//! 1.x tests/test_vault_secret_service.py: the key slot of the app, on stand-ins with their
//! own clock (testkeyring.rs). What both stores share is also in keyslot_tests.rs.

use std::cell::Cell;
use std::os::unix::fs::{MetadataExt, symlink};
use std::path::PathBuf;
use std::time::Duration;

use super::*;
use crate::flow::{Operation, run};
use crate::programs::FINISH;
use crate::testkeyring::{ELSEWHERE, ENCRYPTED, PLAIN};
use crate::testkit::{Rig, Watch, at_every_look, chmod, mode, names, run_with, write};
use crate::testwallet::Prompt;
use crate::walletcontract::{ENTRY, ENTRY_NEW};
use Operation::{
    AddKey, AutoUnlock, Create, Destroy, Lock, Purge, RemoveKey, Status, Unlock, UnlockWallet,
};

const PROMPT: Duration = Duration::from_secs(120);

fn ring_rig(tag: &str) -> Rig {
    Rig::app(tag).locked().with_keyring()
}

fn slot_rig(tag: &str) -> Rig {
    Rig::app(tag).locked().with_key()
}

fn slot_file(r: &Rig) -> PathBuf {
    r.keys().join("secret-service.conf")
}

fn item(r: &Rig, entry: &str) -> Option<String> {
    r.ring().entries.borrow().get(entry).cloned()
}

fn remove_tool(r: &Rig, tool: &str) {
    std::fs::remove_file(r.root.join("bin").join(tool)).unwrap();
}

fn elapsed(r: &Rig) -> Duration {
    r.fake.0.clock.get() - Duration::from_secs(1000)
}

/// `openssl`, or secret-tool's verb and item; gocryptfs by its first flag.
fn steps(r: &Rig) -> Vec<String> {
    let step = |c: &Vec<String>| match &*c[0] {
        "secret-tool" => format!("{} {}", c[1], c.last().unwrap()),
        "gocryptfs" => c[1].clone(),
        name => name.to_owned(),
    };
    r.calls().iter().map(step).collect()
}

fn said(state: &str, wallet: &str, storage: &str) -> String {
    format!(
        r#"{{"ok":true,"state":"{state}","wallet":"{wallet}","keyring":"secret-service","keyringStorage":"{storage}"}}"#
    )
}

// --- status ----------------------------------------------------------------------------------

/// 1.x test_app_status_reports_the_keyring_and_its_storage, _set_up_after_add_key_…,
/// _without_a_folder_has_no_keyring_fields.
#[test]
fn the_keyring_in_a_status() {
    let r = Rig::app("status").with_keyring();
    assert_eq!(r.say(Status), r#"{"ok":true,"state":"absent"}"#);
    assert!(r.asked().is_empty());
    let r = r.locked();
    assert_eq!(r.say(Status), said("locked", "off", "unknown"));
    for (head, word) in [(PLAIN, "plain"), (ENCRYPTED, "encrypted")] {
        r.keyring_file(head);
        assert_eq!(r.say(Status), said("locked", "off", word));
    }
    assert_eq!(r.asked(), ["get-property"; 3]);
    let r = slot_rig("status-slot");
    r.keyring_file(PLAIN);
    assert_eq!(r.say(Status), said("locked", "set-up", "plain"));
    assert_eq!(r.say(UnlockWallet), "ok");
    assert_eq!(r.say(Status), said("unlocked", "set-up", "plain"));
    r.calls();
    remove_tool(&r, "gocryptfs");
    let want = r#"{"ok":true,"state":"unavailable","missing":["gocryptfs"]}"#;
    assert_eq!(r.say(Status), want);
    assert!(r.tools_run().is_empty());
}

/// 1.x test_app_status_wallet_and_missing.
#[test]
fn a_status_without_an_answer_or_a_tool() {
    type Change = fn(&Rig);
    let cases: [(Change, &str, &str); 10] = [
        (
            |r| remove_tool(r, "secret-tool"),
            "unavailable",
            r#""secret-tool""#,
        ),
        // busctl comes with systemd and is never named.
        (|r| remove_tool(r, "busctl"), "unavailable", ""),
        // Only a set-up needs it.
        (|r| remove_tool(r, "openssl"), "set-up", r#""openssl""#),
        (
            |r| {
                remove_tool(r, "openssl");
                remove_tool(r, "secret-tool");
            },
            "unavailable",
            r#""secret-tool","openssl""#,
        ),
        (|r| r.ring().tells_locked.set(false), "unavailable", ""),
        (|r| r.ring().no_bus.set(true), "unavailable", ""),
        (|r| r.ring().sleeps.set(true), "unavailable", ""),
        (
            |r| r.ring().raw_locked.set(Some("s false\n")),
            "unavailable",
            "",
        ),
        (|r| r.ring().locked.set(true), "set-up", ""),
        (|r| chmod(&slot_file(r), 0o600), "off", ""),
    ];
    for (i, (change, word, missing)) in cases.into_iter().enumerate() {
        let r = slot_rig("status-tools");
        change(&r);
        let mut want = said("locked", word, "unknown");
        if !missing.is_empty() {
            want.truncate(want.len() - 1);
            want += &format!(r#","missing":[{missing}]}}"#);
        }
        assert_eq!(r.say(Status), want, "case {i}");
        assert!(r.tools_run().is_empty() && r.ring().prompts.get() == 0);
        assert!(elapsed(&r) < Duration::from_secs(4));
    }
}

/// The question does not hold the vault lock.
#[test]
fn a_status_asks_the_keyring_outside_the_lock() {
    let r = slot_rig("status-lock");
    let lock = r.root.join("run/hearthwire/vault.lock");
    r.ring().probe.set(Some(lock));
    assert_eq!(r.say(Status), said("locked", "set-up", "unknown"));
    assert_eq!(r.ring().probed.get(), Some(true));
}

// --- add-key ---------------------------------------------------------------------------------

/// 1.x test_add_key_moves_the_key_fd_to_fd_and_unlock_uses_it.
#[test]
fn a_set_up_with_the_keyring_and_an_unlock_with_it() {
    for line_feed in [false, true] {
        let r = ring_rig("add");
        r.ring().line_feed.set(line_feed);
        assert_eq!(r.say(AddKey), "ok");
        assert_eq!(
            steps(&r),
            [
                "openssl",
                "store encrypted-chat-folder.new",
                "lookup encrypted-chat-folder.new",
                "-passwd",
                "lookup encrypted-chat-folder.new",
                "store encrypted-chat-folder",
                // The staged one is overwritten before it goes.
                "openssl",
                "store encrypted-chat-folder.new",
                "clear encrypted-chat-folder.new",
            ]
        );
        assert!(r.key_works());
        assert_eq!(r.ring().names(), [ENTRY]);
        // Never the line feed.
        assert_eq!(r.ring().lengths.take(), [64, 64, 64]);
        assert_eq!(names(&r.keys()), ["secret-service.conf"]);
        assert_eq!((mode(&r.keys()), mode(&slot_file(&r))), (0o700, 0o400));
        assert_eq!(r.say(Status), said("locked", "set-up", "unknown"));

        assert_eq!(r.say(UnlockWallet), "ok");
        let calls = r.calls();
        assert_eq!(calls.len(), 1);
        let ask: Vec<&str> = calls[0]
            .iter()
            .zip(&calls[0][1..])
            .filter_map(|(a, b)| (a == "-extpass").then_some(&**b))
            .collect();
        let tool = r.root.join("bin/secret-tool");
        let words = ["lookup", "application", "hearthwire", "item", ENTRY];
        assert_eq!(ask[0], tool.to_str().unwrap());
        assert_eq!(ask[1..], words);
        assert!(calls[0].contains(&slot_file(&r).to_str().unwrap().to_owned()));
        assert!(r.mounted());
        for op in [UnlockWallet, AutoUnlock, Unlock] {
            assert_eq!(r.say(op), "ok");
        }
        assert!(r.tools_run().is_empty());
    }
}

// --- a second item with our attributes ---------------------------------------------------------

/// Puts one into a second, unlocked keyring; `first`: a lookup finds that one.
fn plant(r: &Rig, entry: &str, key: &str, first: bool) {
    let item = (entry.to_owned(), key.to_owned());
    r.ring().second.borrow_mut().extend([item]);
    r.ring().second_first.set(first);
}

/// Nobody may choose the key of the slot: a second staged item is never read, and gocryptfs
/// does not run.
#[test]
fn a_second_staged_item_gives_the_slot_no_key() {
    for (first, locked) in [(true, false), (false, false), (true, true)] {
        for had in [true, false] {
            let r = if had {
                slot_rig("planted")
            } else {
                ring_rig("planted")
            };
            let before = item(&r, ENTRY);
            plant(&r, ENTRY_NEW, &"cd".repeat(32), first);
            r.ring().other_locked.set(locked);
            assert_eq!(r.say(AddKey), "wallet-write-failed");
            let ran = steps(&r);
            assert!(
                !ran.iter()
                    .any(|s| s.starts_with("lookup") || s == "-passwd")
            );
            assert_eq!((item(&r, ENTRY), r.key_works()), (before, had));
            assert_eq!(names(&r.keys()).len(), usize::from(had));
            assert_eq!(item(&r, ENTRY_NEW), None);
            // An unlocked one went with ours.
            let again = r.say(AddKey);
            assert_eq!(again == "ok", !locked, "{again}");
        }
    }
}

/// Our item is in another keyring, or in both, from before the user changed the default one:
/// a new key would be a second one. That is seen before the passphrase is asked for, and
/// before anything that works is overwritten.
#[test]
fn an_old_item_in_another_keyring_stops_a_set_up() {
    let key = "ab".repeat(32);
    for (both, locked) in [(false, false), (true, false), (true, true)] {
        let r = slot_rig("old-elsewhere");
        plant(&r, ENTRY, if both { "stale" } else { &key }, false);
        r.ring().other_locked.set(locked);
        if !both {
            r.ring().entries.borrow_mut().clear();
        }
        let before = r.ring().entries.borrow().clone();
        assert_eq!(r.say(AddKey), "wallet-write-failed");
        assert!(!steps(&r).contains(&"-passwd".to_owned()));
        assert_eq!(*r.ring().entries.borrow(), before);
        assert_eq!(r.say(UnlockWallet), "ok", "the old slot");
        assert_eq!(r.say(Lock), "ok");
        assert_eq!(r.ring().prompts.get(), 0);

        // The way out; of a locked keyring only once that is open.
        if locked {
            assert_eq!(r.say(RemoveKey), "wallet-failed");
            r.ring().other_locked.set(false);
        }
        assert_eq!(r.say(RemoveKey), "ok");
        assert!(r.ring().second.borrow().is_empty());
        assert_eq!(r.say(AddKey), "ok");
        assert_eq!(r.say(AutoUnlock), "ok");
    }
}

/// The same, stopped at any step: the old slot works, and no prompt comes up.
#[test]
fn a_stop_beside_an_old_item_changes_nothing() {
    for locked in [false, true] {
        let make = || {
            let r = slot_rig("stop-elsewhere");
            plant(&r, ENTRY, "stale", false);
            r.ring().other_locked.set(locked);
            r
        };
        at_every_look(make, AddKey, |r, reply, at| {
            let known = ["stopped", "wallet-write-failed"].contains(&reply);
            assert!(known, "look {at}: {reply}");
            quiet(r, at);
            assert!(r.key_works() && r.ring().prompts.get() == 0, "look {at}");
            assert_eq!(r.ring().names(), [ENTRY], "look {at}");
            assert_eq!(names(&r.keys()), ["secret-service.conf"], "look {at}");
        });
    }
}

/// The second item comes while the passphrase window is open: the old slot is back, with
/// its key.
#[test]
fn a_second_item_during_a_set_up_leaves_the_old_key() {
    for entry in [ENTRY, ENTRY_NEW] {
        let r = slot_rig("during");
        let before = item(&r, ENTRY);
        let kit = Watch(&r.fake, &|| {
            let calls = r.fake.0.calls.borrow();
            if calls.last().is_some_and(|c| c[1] == "-passwd") {
                plant(&r, entry, &"cd".repeat(32), true);
            }
        });
        let reply = run(AddKey, &r.env, &r.places, &kit);
        assert_eq!(reply, Err(Fail::Code("wallet-write-failed")));
        assert!(item(&r, ENTRY) == before && r.key_works());
        assert_eq!(names(&r.keys()), ["secret-service.conf"]);
        assert_eq!(item(&r, ENTRY_NEW), None);
    }
}

/// It comes while the new key is being written: the old key is overwritten by then, so the
/// new slot stays, and the set-up is not called done.
#[test]
fn a_second_item_beside_the_new_key_is_told() {
    for had in [true, false] {
        let r = if had {
            slot_rig("beside")
        } else {
            ring_rig("beside")
        };
        let kit = Watch(&r.fake, &|| {
            let calls = r.fake.0.calls.borrow();
            let writes = |c: &Vec<String>| c[1] == "store" && c.last().unwrap() == ENTRY;
            if calls.last().is_some_and(writes) {
                plant(&r, ENTRY, &"cd".repeat(32), true);
            }
        });
        let reply = run(AddKey, &r.env, &r.places, &kit);
        assert_eq!(reply, Err(Fail::Code("wallet-write-failed")));
        assert!(r.key_works());
        assert_eq!(names(&r.keys()), ["secret-service.conf"]);
        assert_eq!(item(&r, ENTRY_NEW), None);
        assert_eq!(r.say(RemoveKey), "ok");
        assert_eq!(r.say(AddKey), "ok");
        assert_eq!(r.say(UnlockWallet), "ok");
    }
}

/// The keyring stops saying what it has: before the key is read, nobody knows whose it is; after
/// the last write the new slot works, and the set-up is done.
#[test]
fn a_set_up_beside_a_keyring_that_does_not_tell() {
    let r = slot_rig("untold");
    let before = item(&r, ENTRY);
    r.ring().tells_keys.set(false);
    assert_eq!(r.say(AddKey), "wallet-write-failed");
    assert_eq!(steps(&r), ["openssl", "store encrypted-chat-folder.new"]);
    assert!(item(&r, ENTRY) == before && r.key_works());

    r.ring().tells_keys.set(true);
    let kit = Watch(&r.fake, &|| {
        let calls = r.fake.0.calls.borrow();
        let writes = |c: &Vec<String>| c[1] == "store" && c.last().unwrap() == ENTRY;
        if calls.last().is_some_and(writes) {
            r.ring().tells_keys.set(false);
        }
    });
    assert!(run(AddKey, &r.env, &r.places, &kit).is_ok());
    assert!(item(&r, ENTRY) != before && r.key_works());
    // The staged item may be left then; the next set-up replaces and deletes it.
    r.ring().tells_keys.set(true);
    assert_eq!(r.say(AddKey), "ok");
    assert_eq!(r.ring().names(), [ENTRY]);
}

/// `status` looks at the slot only. An unlock uses what the lookup gives: the right key opens
/// the folder, another one is told and opens nothing.
#[test]
fn a_status_and_an_unlock_with_two_items() {
    for (first, locked) in [(false, false), (true, false), (true, true)] {
        for op in [UnlockWallet, AutoUnlock] {
            let r = slot_rig("two-items");
            plant(&r, ENTRY, &"cd".repeat(32), first);
            r.ring().other_locked.set(locked);
            assert_eq!(r.say(Status), said("locked", "set-up", "unknown"));
            let want = match (op, first, locked) {
                (AutoUnlock, _, true) => "wallet-closed",
                (_, true, false) => "wallet-mismatch",
                _ => "ok",
            };
            assert_eq!(r.say(op), want, "{op:?} {first} {locked}");
            assert_eq!(r.mounted(), want == "ok");
            assert_eq!(r.ring().prompts.get(), 0);
        }
    }
}

/// 1.x test_add_key_works_while_unlocked_and_replaces_the_key; what an interrupted set-up
/// left goes, the widget's slot stays.
#[test]
fn a_new_key_replaces_the_old_one() {
    let r = slot_rig("replace").with_staged();
    assert_eq!(r.say(Unlock), "ok");
    let first = item(&r, ENTRY);
    for (name, text) in [
        ("wallet.conf", "the widget's"),
        ("wallet.conf.old", "the widget's"),
        ("secret-service.conf.new", "junk"),
        ("secret-service.conf.new.tmp", "junk"),
        ("secret-service.conf.old", "left by a cut-off swap"),
    ] {
        write(&r.keys().join(name), text);
    }
    assert_eq!(r.say(AddKey), "ok");
    assert!(item(&r, ENTRY) != first && r.key_works());
    let left = ["secret-service.conf", "wallet.conf", "wallet.conf.old"];
    assert_eq!(names(&r.keys()), left);
    assert_eq!(r.ring().names(), [ENTRY]);
    assert_eq!(r.say(Lock), "ok");
    assert_eq!(r.say(UnlockWallet), "ok");
}

/// 1.x test_a_failed_first_set_up_leaves_no_slot and _re_setup_leaves_the_working_slot_and_item,
/// test_set_up_never_stores_or_uses_an_empty_or_odd_key,
/// test_an_empty_staged_key_never_reaches_gocryptfs: (what fails, the reply, whether the staged
/// item is left, the tools that ran).
#[test]
fn a_failed_set_up_leaves_the_old_key() {
    type Change = fn(&Rig);
    const OPENSSL: &[&str] = &["openssl"];
    const STAGED: &[&str] = &["openssl", "secret-tool"];
    const READ: &[&str] = &["openssl", "secret-tool", "secret-tool"];
    const ALL: &[&str] = &["openssl", "secret-tool", "secret-tool", "gocryptfs"];
    const WRITE: &str = "wallet-write-failed";
    let cases: [(Change, &str, bool, &[&str]); 17] = [
        (|r| r.ring().rekey_code.set(9), "cancelled", false, ALL),
        (
            |r| r.ring().rekey_code.set(12),
            "wrong-passphrase",
            false,
            ALL,
        ),
        (|r| r.ring().rekey_code.set(24), WRITE, false, ALL),
        (|r| r.ring().keygen_code.set(1), WRITE, false, OPENSSL),
        // A whole key, and yet it failed.
        (
            |r| {
                r.ring().keygen_code.set(1);
                r.ring().keygen.set("no line feed");
            },
            WRITE,
            false,
            OPENSSL,
        ),
        (|r| r.ring().keygen.set("empty"), WRITE, false, OPENSSL),
        (|r| r.ring().keygen.set("short"), WRITE, false, OPENSSL),
        (|r| r.ring().keygen.set("long"), WRITE, false, OPENSSL),
        (
            |r| r.ring().store_code.set((ENTRY_NEW, 1)),
            WRITE,
            false,
            STAGED,
        ),
        // Not asked again, it may prompt: the next run clears it.
        (
            |r| r.ring().read_code.set((ENTRY_NEW, 1)),
            "wallet-failed",
            true,
            READ,
        ),
        // A failed read that printed a key all the same.
        (
            |r| {
                r.ring().read_code.set((ENTRY_NEW, 1));
                r.ring().half.set(true);
            },
            "wallet-failed",
            true,
            READ,
        ),
        (
            |r| r.ring().reads_as.set(Some((ENTRY_NEW, ""))),
            "wallet-failed",
            true,
            READ,
        ),
        (
            |r| r.ring().reads_as.set(Some((ENTRY_NEW, "0123456789"))),
            "wallet-failed",
            true,
            READ,
        ),
        // The last step: the old slot comes back.
        (
            |r| r.ring().store_code.set((ENTRY, 1)),
            WRITE,
            false,
            &[
                "openssl",
                "secret-tool",
                "secret-tool",
                "gocryptfs",
                "secret-tool",
                "secret-tool",
            ],
        ),
        (
            |r| r.ring().tells_locked.set(false),
            "wallet-disabled",
            false,
            &[],
        ),
        (|r| r.ring().no_bus.set(true), "wallet-disabled", false, &[]),
        (
            |r| r.ring().raw_locked.set(Some("b maybe\n")),
            "wallet-disabled",
            false,
            &[],
        ),
    ];
    for (i, (change, word, staged, tools)) in cases.into_iter().enumerate() {
        for had_slot in [true, false] {
            let make = if had_slot { slot_rig } else { ring_rig };
            let r = make("add-fails");
            let inode = |r: &Rig| std::fs::metadata(slot_file(r)).map(|m| m.ino()).ok();
            let before = (inode(&r), item(&r, ENTRY));
            change(&r);
            assert_eq!(r.say(AddKey), word, "case {i}");
            assert_eq!((inode(&r), item(&r, ENTRY)), before, "case {i}");
            assert_eq!(item(&r, ENTRY_NEW).is_some(), staged, "case {i}");
            let left: &[&str] = if had_slot {
                &["secret-service.conf"]
            } else {
                &[]
            };
            assert_eq!(names(&r.keys()), left, "case {i}");
            let ran = r.tools_run();
            assert!(ran.starts_with(&tools.iter().map(|t| (*t).to_owned()).collect::<Vec<_>>()));
            let clean_up = ["openssl", "secret-tool", "secret-tool"];
            assert!(
                ran.len() == tools.len() || ran[tools.len()..] == clean_up || i == 3 || i == 4,
                "case {i}: {ran:?}"
            );
            // Whatever failed is over: the old key works, and the next run cleans up.
            let s = r.ring();
            s.rekey_code.set(0);
            s.keygen_code.set(0);
            s.keygen.set("a key");
            s.store_code.set(("", 0));
            s.read_code.set(("", 0));
            s.reads_as.set(None);
            s.half.set(false);
            s.tells_locked.set(true);
            s.no_bus.set(false);
            s.raw_locked.set(None);
            let opens = if had_slot { "ok" } else { "not-set-up" };
            assert_eq!(r.say(UnlockWallet), opens, "case {i}");
            let next = if i.is_multiple_of(2) {
                RemoveKey
            } else {
                AddKey
            };
            assert_eq!(r.say(next), "ok", "case {i}");
            assert_eq!(item(&r, ENTRY_NEW), None, "case {i}");
        }
    }
}

/// 1.x test_add_key_refuses_without_a_folder_or_tools, test_unlock_needs_... and the rest of
/// what each command asks for before it does anything.
#[test]
fn what_the_keyrings_commands_need() {
    let r = Rig::app("absent").with_keyring();
    for op in [AddKey, UnlockWallet, AutoUnlock] {
        assert_eq!(r.say(op), "absent");
    }
    assert!(r.asked().is_empty() && !r.keys().exists());
    let all = [AddKey, UnlockWallet, AutoUnlock, RemoveKey];
    for (tool, needs) in [
        ("secret-tool", &all[..]),
        ("busctl", &all),
        ("openssl", &all[..1]),
        ("gocryptfs", &all[..3]),
        ("fusermount3", &all[1..3]),
    ] {
        for op in all {
            let r = slot_rig("tools");
            remove_tool(&r, tool);
            let word = if needs.contains(&op) {
                "missing-tool"
            } else {
                "ok"
            };
            assert_eq!(r.say(op), word, "{tool} {op:?}");
            if word != "ok" {
                assert!(r.tools_run().is_empty() && r.asked().is_empty());
                assert_eq!(r.key_works(), op != RemoveKey);
            }
        }
    }
    // The app's own dialog, and only for a set-up.
    for op in all {
        let r = slot_rig("dialog");
        r.act().trusted.set(false);
        let word = if op == AddKey { "missing-tool" } else { "ok" };
        assert_eq!(r.say(op), word, "{op:?}");
    }
    for op in &all[..3] {
        let r = slot_rig("legacy");
        std::fs::create_dir(r.root.join("data").join(base::FORMER_NAME)).unwrap();
        assert_eq!(r.say(*op), "legacy-data");
        assert!(r.tools_run().is_empty() && r.asked().is_empty());
    }
}

// --- unlock ----------------------------------------------------------------------------------

/// 1.x test_unlock_failures, test_unlock_without_a_slot_is_not_set_up,
/// test_unlock_needs_the_item_and_its_key.
#[test]
fn an_unlock_with_half_a_key() {
    type Change = fn(&Rig);
    let cases: [(Change, &str, bool); 11] = [
        (
            |r| r.ring().read_code.set((ENTRY, 1)),
            "wallet-failed",
            true,
        ),
        (|r| r.ring().tells_keys.set(false), "wallet-failed", false),
        (
            |r| r.ring().raw_search.set(Some("junk\n")),
            "wallet-failed",
            false,
        ),
        (
            |r| r.ring().raw_search.set(Some("aoao 2 \"/x\" 0\n")),
            "wallet-failed",
            false,
        ),
        (
            |r| r.ring().tells_locked.set(false),
            "wallet-disabled",
            false,
        ),
        (|r| r.ring().no_bus.set(true), "wallet-disabled", false),
        (
            |r| std::fs::remove_file(slot_file(r)).unwrap(),
            "not-set-up",
            false,
        ),
        (
            |r| r.ring().entries.borrow_mut().clear(),
            "not-set-up",
            false,
        ),
        // Only the staged one: nothing to unlock with.
        (
            |r| {
                let mut all = r.ring().entries.borrow_mut();
                let key = all.remove(ENTRY).unwrap();
                all.insert(ENTRY_NEW.into(), key);
            },
            "not-set-up",
            false,
        ),
        (
            |r| {
                let other = (ENTRY.to_owned(), "0".repeat(64));
                r.ring().entries.borrow_mut().extend([other]);
            },
            "wallet-mismatch",
            true,
        ),
        (
            |r| {
                r.ring().locked.set(true);
                r.ring().prompt.set(Prompt::Cancels);
            },
            "wallet-failed",
            true,
        ),
    ];
    for (i, (change, word, started)) in cases.into_iter().enumerate() {
        let r = slot_rig("unlock-fails");
        change(&r);
        assert_eq!(r.say(UnlockWallet), word, "case {i}");
        assert!(!r.mounted());
        assert_eq!(!r.tools_run().is_empty(), started, "case {i}");
        if started {
            assert_eq!(mode(&r.point()), 0o500);
        }
    }
}

/// 1.x test_an_odd_slot_is_not_set_up.
#[test]
fn only_a_file_gocryptfs_wrote_is_the_apps_slot() {
    for problem in ["0600", "link", "folder", "the widget's"] {
        let r = slot_rig("odd-slot");
        let slot = slot_file(&r);
        match problem {
            "link" => {
                std::fs::rename(&slot, r.root.join("real.conf")).unwrap();
                symlink(r.root.join("real.conf"), &slot).unwrap();
            }
            "folder" => {
                std::fs::remove_file(&slot).unwrap();
                std::fs::create_dir(&slot).unwrap();
                chmod(&slot, 0o400);
            }
            "0600" => chmod(&slot, 0o600),
            _ => std::fs::rename(&slot, r.keys().join("wallet.conf")).unwrap(),
        }
        assert_eq!(r.say(Status), said("locked", "off", "unknown"), "{problem}");
        for op in [UnlockWallet, AutoUnlock] {
            assert_eq!(r.say(op), "not-set-up", "{problem}");
        }
        assert!(r.tools_run().is_empty());
    }
}

/// 1.x test_a_manual_unlock_may_prompt and _keeps_the_long_bound.
#[test]
fn an_unlock_by_hand_may_ask() {
    let r = slot_rig("by-hand");
    r.keyring_file(ENCRYPTED);
    r.ring().locked.set(true);
    assert_eq!(r.say(UnlockWallet), "ok");
    assert_eq!(r.ring().prompts.get(), 1);
    let r = slot_rig("by-hand-long");
    r.ring().locked.set(true);
    r.ring().prompt.set(Prompt::Waits);
    assert_eq!(r.say(UnlockWallet), "wallet-failed");
    let took = elapsed(&r);
    assert!(took >= PROMPT && took < PROMPT + Duration::from_secs(5));
    assert_eq!(r.fake.0.cut.take(), ["gocryptfs"]);
    assert!(!r.mounted());
}

/// 1.x test_auto_unlock_never_prompts_at_app_start and test_the_auto_unlock_rule_holds: locked,
/// it goes on only for a plain default keyring that alone holds our item.
#[test]
fn an_automatic_unlock_never_brings_a_prompt() {
    type Change = fn(&Rig);
    const LOCKED: &[&str] = &["get-property", "get-property"];
    const FOUND: &[&str] = &["get-property", "get-property", "call"];
    let cases: [(Change, &str, &[&str]); 17] = [
        (|_| (), "ok", FOUND),
        (|r| r.keyring_file(ENCRYPTED), "ok", FOUND),
        // Unlocked: whichever collection holds it.
        (|r| r.ring().home.set(ELSEWHERE), "ok", FOUND),
        // The default one is unlocked, but the one that holds it is not.
        (elsewhere_locked, "wallet-closed", FOUND),
        (
            |r| {
                r.keyring_file(PLAIN);
                elsewhere_locked(r);
            },
            "wallet-closed",
            FOUND,
        ),
        // An unlocked one has it too.
        (
            |r| {
                r.keyring_file(PLAIN);
                r.ring().raw_search.set(Some(
                    "aoao 1 \"/org/freedesktop/secrets/collection/Default_5fkeyring/4\" 1 \
                     \"/org/freedesktop/secrets/collection/other/3\"\n",
                ));
            },
            "wallet-closed",
            FOUND,
        ),
        // So has another locked one.
        (
            |r| {
                r.keyring_file(PLAIN);
                r.ring().raw_search.set(Some(
                    "aoao 0 2 \"/org/freedesktop/secrets/collection/Default_5fkeyring/4\" \
                     \"/org/freedesktop/secrets/collection/other/3\"\n",
                ));
            },
            "wallet-closed",
            FOUND,
        ),
        // The plain one was locked right after it was asked: it opens by itself.
        (
            |r| {
                r.keyring_file(PLAIN);
                r.ring().raw_locked.set(Some("b false\n"));
                r.ring().locked.set(true);
            },
            "ok",
            FOUND,
        ),
        // It does not say it a second time.
        (|r| r.ring().tells_once.set(true), "wallet-closed", LOCKED),
        (
            |r| {
                r.keyring_file(PLAIN);
                r.ring().locked.set(true);
            },
            "ok",
            FOUND,
        ),
        (
            |r| {
                r.keyring_file(ENCRYPTED);
                r.ring().locked.set(true);
            },
            "wallet-closed",
            LOCKED,
        ),
        // Not known how it is stored.
        (|r| r.ring().locked.set(true), "wallet-closed", LOCKED),
        // Another collection has it: that one may have a password.
        (
            |r| {
                r.keyring_file(PLAIN);
                r.ring().locked.set(true);
                r.ring().home.set(ELSEWHERE);
            },
            "wallet-closed",
            FOUND,
        ),
        // One of a longer name is another one too.
        (
            |r| {
                r.keyring_file(PLAIN);
                r.ring().locked.set(true);
                r.ring()
                    .home
                    .set("/org/freedesktop/secrets/collection/Default_5fkeyring2");
            },
            "wallet-closed",
            FOUND,
        ),
        // Both have one.
        (
            |r| {
                r.keyring_file(PLAIN);
                r.ring().locked.set(true);
                r.ring().raw_search.set(Some(
                    "aoao 1 \"/org/freedesktop/secrets/collection/other/3\" 1 \
                     \"/org/freedesktop/secrets/collection/Default_5fkeyring/4\"\n",
                ));
            },
            "wallet-closed",
            FOUND,
        ),
        (
            |r| {
                r.keyring_file(PLAIN);
                r.ring().tells_locked.set(false);
            },
            "wallet-disabled",
            &["get-property"],
        ),
        (
            |r| {
                r.keyring_file(PLAIN);
                r.ring().locked.set(true);
                r.ring().tells_keys.set(false);
            },
            "wallet-failed",
            FOUND,
        ),
    ];
    for (i, (change, word, asked)) in cases.into_iter().enumerate() {
        let r = slot_rig("auto");
        change(&r);
        assert_eq!(r.say(AutoUnlock), word, "case {i}");
        assert_eq!(r.mounted(), word == "ok", "case {i}");
        assert_eq!(r.ring().prompts.get(), 0, "case {i}");
        assert_eq!(r.asked(), asked, "case {i}");
        let ran = r.tools_run();
        assert_eq!(ran.is_empty(), word != "ok", "case {i}");
    }
}

/// By hand, a second keyring may ask for its password too.
#[test]
fn an_unlock_by_hand_may_ask_for_another_keyring() {
    let r = slot_rig("by-hand-other");
    elsewhere_locked(&r);
    assert_eq!(r.say(UnlockWallet), "ok");
    assert_eq!(r.ring().prompts.get(), 1);
}

/// 1.x test_a_blocked_lookup_at_app_start_is_wallet_closed_within_the_short_bound: a prompt all
/// the same, or a keyring that is stuck.
#[test]
fn an_automatic_unlock_gives_up_soon() {
    let r = slot_rig("auto-stuck");
    let kit = Watch(&r.fake, &|| {
        // Locked between the question and gocryptfs's own read.
        if !r.fake.0.calls.borrow().is_empty() && r.ring().prompt.get() == Prompt::Opens {
            r.ring().locked.set(true);
            r.ring().prompt.set(Prompt::Waits);
        }
    });
    let reply = run(AutoUnlock, &r.env, &r.places, &kit);
    assert_eq!(reply, refuse("wallet-closed"));
    let took = elapsed(&r);
    assert!(took >= Duration::from_secs(10) && took < Duration::from_secs(12));
    assert_eq!(r.fake.0.cut.take(), ["gocryptfs"]);
    assert!(!r.mounted());
    assert_eq!(mode(&r.point()), 0o500);
}

/// 1.x test_auto_unlock_never_waits_for_the_vault_lock.
#[test]
fn only_an_automatic_unlock_of_the_app_gives_a_held_lock_up() {
    for (op, word) in [(AutoUnlock, "busy"), (UnlockWallet, "ok"), (AddKey, "ok")] {
        let r = slot_rig("held");
        r.say(Status);
        let lock = std::fs::File::open(r.root.join("run/hearthwire/vault.lock")).unwrap();
        lock.lock().unwrap();
        let start = r.fake.0.clock.get();
        let kit = Watch(&r.fake, &|| {
            if r.fake.0.clock.get() - start > Duration::from_secs(60) {
                lock.unlock().unwrap();
            }
        });
        let want = if word == "ok" { done() } else { refuse(word) };
        assert_eq!(run(op, &r.env, &r.places, &kit), want, "{op:?}");
    }
}

// --- remove-key ------------------------------------------------------------------------------

/// 1.x test_remove_key_clears_its_slot_and_items_and_keeps_the_widgets_slot, _without_openssl_….
#[test]
fn a_removal_clears_the_slot_then_the_items() {
    let r = slot_rig("remove").with_staged();
    for name in ["wallet.conf", "secret-service.conf.old"] {
        write(&r.keys().join(name), "x");
    }
    assert_eq!(r.say(RemoveKey), "ok");
    assert_eq!(names(&r.keys()), ["wallet.conf"]);
    assert!(r.ring().names().is_empty());
    let one = |item: &str| {
        [
            "openssl".into(),
            format!("store {item}"),
            format!("clear {item}"),
        ]
    };
    assert_eq!(steps(&r), [one(ENTRY), one(ENTRY_NEW)].concat());
    assert_eq!(r.asked(), ["get-property", "call", "call", "call", "call"]);
    assert_eq!(r.say(Status), said("locked", "off", "unknown"));
    assert_eq!(r.say(RemoveKey), "ok");
    assert!(r.tools_run().is_empty());

    let r = slot_rig("remove-openssl");
    remove_tool(&r, "openssl");
    assert_eq!(r.say(RemoveKey), "ok");
    assert_eq!(steps(&r), ["clear encrypted-chat-folder"]);
    assert!(r.ring().names().is_empty());
}

/// 1.x test_remove_key_reports_an_item_it_could_not_clear: the slot goes in every case.
#[test]
fn a_removal_the_keyring_does_not_follow() {
    type Change = fn(&Rig);
    let cases: [(Change, &str); 6] = [
        (|r| r.ring().removes.set(false), "wallet-failed"),
        (|r| r.ring().keeps.set(ENTRY_NEW), "wallet-failed"),
        (|r| r.ring().tells_keys.set(false), "wallet-failed"),
        (|r| r.ring().tells_locked.set(false), "wallet-disabled"),
        (|r| r.ring().no_bus.set(true), "wallet-disabled"),
        (|r| remove_tool(r, "busctl"), "missing-tool"),
    ];
    for (i, (change, word)) in cases.into_iter().enumerate() {
        let r = slot_rig("remove-fails").with_staged();
        change(&r);
        assert_eq!(r.say(RemoveKey), word, "case {i}");
        assert!(names(&r.keys()).is_empty(), "case {i}");
        r.ring().removes.set(true);
        r.ring().keeps.set("");
        r.ring().tells_keys.set(true);
        r.ring().tells_locked.set(true);
        r.ring().no_bus.set(false);
        let r = r.with_keyring();
        assert_eq!(r.say(RemoveKey), "ok", "case {i}");
        assert!(r.ring().names().is_empty(), "case {i}");
    }
}

// --- destroy, create, purge --------------------------------------------------------------------

/// 1.x test_destroy_clears_the_items_when_the_folder_had_a_slot, _counts_a_staged_or_old_slot,
/// _when_the_locked_query_fails, and that the files go first.
#[test]
fn destroy_deletes_the_files_then_the_items() {
    for slot in [
        "secret-service.conf",
        "secret-service.conf.old",
        "secret-service.conf.new",
    ] {
        for openssl in [true, false] {
            let r = slot_rig("destroy").with_staged();
            let _ = std::fs::rename(slot_file(&r), r.keys().join(slot));
            write(&r.keys().join("wallet.conf"), "the widget's");
            if !openssl {
                remove_tool(&r, "openssl");
            }
            // No default collection: the items are found all the same.
            r.ring().tells_locked.set(!openssl);
            let conf = r.cipher().join("gocryptfs.conf");
            r.ring().probe.set(Some(conf));
            assert_eq!(r.say(Destroy), "ok", "{slot}");
            assert_eq!(r.ring().probed.get(), Some(false), "files first");
            assert!(!r.keys().exists() && !r.cipher().exists());
            assert!(r.ring().names().is_empty());
            let stores = steps(&r).iter().filter(|s| s.starts_with("store")).count();
            assert_eq!(stores, if openssl { 2 } else { 0 });
        }
    }
}

/// 1.x test_destroy_deletes_the_files_first_and_reports_a_leftover_item and
/// _without_any_answer_is_wallet_failed; without the tools nobody can be asked, which is ok.
#[test]
fn destroy_says_when_an_item_may_be_left() {
    type Change = fn(&Rig);
    let cases: [(Change, &str); 6] = [
        (|r| r.ring().removes.set(false), "wallet-failed"),
        (|r| r.ring().no_bus.set(true), "wallet-failed"),
        (|r| r.ring().tells_keys.set(false), "wallet-failed"),
        (|r| r.ring().keeps.set(ENTRY_NEW), "wallet-failed"),
        (|r| remove_tool(r, "secret-tool"), "ok"),
        (|r| remove_tool(r, "busctl"), "ok"),
    ];
    for (i, (change, word)) in cases.into_iter().enumerate() {
        let r = slot_rig("destroy-kept").with_staged();
        change(&r);
        assert_eq!(r.say(Destroy), word, "case {i}");
        assert!(!r.keys().exists() && !r.cipher().exists() && !r.point().exists());
        assert!(!r.ring().names().is_empty());
    }
}

/// 1.x test_destroy_without_a_slot_leaves_the_keyring_alone: the item is another folder's.
#[test]
fn destroy_asks_no_keyring_without_a_slot_of_this_folder() {
    for kind in ["none", "the widget's", "folder", "link"] {
        let r = slot_rig("destroy-stray");
        std::fs::remove_file(slot_file(&r)).unwrap();
        match kind {
            "the widget's" => write(&r.keys().join("wallet.conf"), "x"),
            "folder" => std::fs::create_dir(slot_file(&r)).unwrap(),
            "link" => {
                write(&r.root.join("elsewhere"), "x");
                symlink(r.root.join("elsewhere"), slot_file(&r)).unwrap();
            }
            _ => {}
        }
        assert_eq!(r.say(Destroy), "ok", "{kind}");
        assert!(!r.cipher().exists() && !r.keys().exists());
        assert_eq!(r.ring().names(), [ENTRY]);
        assert!(r.asked().is_empty() && r.tools_run().is_empty());
    }
}

/// 1.x test_plasma_destroy_and_purge_leave_the_apps_items, for `create` too.
#[test]
fn create_and_purge_leave_the_items() {
    for op in [Create, Purge] {
        let r = Rig::app("leaves").with_key();
        write(&r.keys().join("wallet.conf"), "x");
        let reply = r.say(op);
        assert!(
            reply == "ok" || reply == r#"{"ok":true,"removed":["vault-keys"]}"#,
            "{reply}"
        );
        assert!(!r.keys().exists());
        assert_eq!(r.ring().names(), [ENTRY]);
        assert!(r.asked().is_empty());
        assert!(!r.tools_run().contains(&"secret-tool".to_owned()));
    }
}

// --- each front end and its own store ------------------------------------------------------------

/// 1.x test_each_mode_runs_only_its_own_tools: both slots, both stores and all tools are there.
#[test]
fn neither_front_end_touches_the_others_store() {
    let flow = [
        Status,
        AddKey,
        UnlockWallet,
        Lock,
        AutoUnlock,
        Status,
        Lock,
        RemoveKey,
        AddKey,
        Destroy,
        Create,
        AddKey,
        Lock,
    ];
    for app in [true, false] {
        let make = if app { Rig::app } else { Rig::new };
        let r = make("own-store").locked().with_slot().with_key();
        let (own, other) = if app {
            (r.ring(), r.wallet())
        } else {
            (r.wallet(), r.ring())
        };
        let theirs = r.keys().join(if app {
            "wallet.conf"
        } else {
            "secret-service.conf"
        });
        let before = std::fs::read(&theirs).unwrap();
        for op in flow {
            if op == Destroy {
                assert_eq!(std::fs::read(&theirs).unwrap(), before);
            }
            let reply = r.say(op);
            assert!(reply == "ok" || op == Status, "{op:?}: {reply}");
        }
        // As a purge: the other front end's entry stays, and here the app's own too.
        let reply = r.say(Purge);
        assert!(reply.starts_with(r#"{"ok":true,"removed":["vault","vault-keys""#));
        assert_eq!(own.names().is_empty(), !app);
        assert_eq!(other.names(), [ENTRY]);
        assert!(other.asked.borrow().is_empty() && !own.asked.borrow().is_empty());
        let tools = r.tools_run();
        let used = |name: &str| tools.contains(&name.to_owned());
        assert_eq!((used("secret-tool"), used("kwallet-query")), (app, !app));
        assert!(!used("kdialog"));
    }
}

// --- a stop at every step ----------------------------------------------------------------------

/// Never a new prompt and never a new key after a stop.
fn quiet(r: &Rig, at: usize) {
    assert_eq!(r.ring().late_prompts.get(), 0, "look {at}");
    assert_eq!(r.ring().late_keys.get(), 0, "look {at}");
}

/// How the keyring is when the run starts.
fn unlocked(_: &Rig) {}
fn plain(r: &Rig) {
    r.keyring_file(PLAIN);
    r.ring().locked.set(true);
}
fn encrypted(r: &Rig) {
    r.keyring_file(ENCRYPTED);
    r.ring().locked.set(true);
}
/// The default one is open, our item is in another one that is not.
fn elsewhere_locked(r: &Rig) {
    r.ring().home.set(ELSEWHERE);
    r.ring().other_locked.set(true);
}

/// The old slot works or the new one does, never neither; and nothing staged is left.
#[test]
fn a_stop_at_any_step_of_a_set_up_with_the_keyring() {
    type Change = fn(&Rig);
    for (had_slot, change, open) in [
        (true, unlocked as Change, false),
        (false, unlocked, true),
        (true, plain, false),
        (false, encrypted, false),
    ] {
        let seen: [Cell<bool>; 2] = Default::default();
        at_every_look(
            || {
                let make = if had_slot { slot_rig } else { ring_rig };
                let r = make("stop-add");
                if open {
                    assert_eq!(r.say(Unlock), "ok");
                    r.fake.0.looks.set(0);
                }
                change(&r);
                r
            },
            AddKey,
            |r, reply, at| {
                assert!(["ok", "stopped"].contains(&reply), "look {at}: {reply}");
                let replaced = item(r, ENTRY).is_some_and(|k| k != "ab".repeat(32));
                assert_eq!(replaced, reply == "ok", "look {at}");
                assert_eq!(r.key_works(), had_slot || reply == "ok", "look {at}");
                let left: &[&str] = if r.key_works() {
                    &["secret-service.conf"]
                } else {
                    &[]
                };
                assert_eq!(names(&r.keys()), left, "look {at}");
                assert_eq!(item(r, ENTRY_NEW), None, "look {at}");
                assert_eq!(r.mounted(), open, "look {at}");
                quiet(r, at);
                let stopped = r.fake.0.looks.get() > at;
                seen[usize::from(reply == "ok" && stopped)].set(true);
            },
        );
        assert!(
            seen.iter().all(Cell::get),
            "a commit that writes was cut off"
        );
    }
}

/// Locked in the meantime: a keyring with a password keeps the staged item for the next run, a
/// plain one gives it up without a prompt.
#[test]
fn a_stop_beside_a_locked_keyring_asks_nothing() {
    type Change = fn(&Rig);
    let other = |r: &Rig| {
        plain(r);
        elsewhere_locked(r);
    };
    // It says that the item is there, then no longer where.
    let untold = |r: &Rig| {
        encrypted(r);
        r.ring().one_search.set(true);
    };
    for (change, left) in [
        (plain as Change, false),
        (encrypted, true),
        (elsewhere_locked, true),
        (other, true),
        (untold, true),
    ] {
        let r = slot_rig("stop-locked");
        let reply = run_with(&r, AddKey, 300, || {
            assert!(item(&r, ENTRY_NEW).is_some(), "nothing staged yet");
            change(&r);
            r.fake.0.stop_at.set(Some(0));
        });
        assert_eq!(reply, Err(Fail::Stopped));
        assert!(r.key_works());
        assert_eq!(item(&r, ENTRY_NEW).is_some(), left);
        quiet(&r, 0);
        r.fake.0.stop_at.set(None);
        r.ring().one_search.set(false);
        r.ring().tells_keys.set(true);
        assert_eq!(r.say(AddKey), "ok");
        assert_eq!(r.ring().names(), [ENTRY]);
    }
}

/// 1.x test_a_stop_while_secret_tool_waits_in_add_key and _while_the_lookup_answers_the_unlock.
#[test]
fn a_stop_while_the_keyring_asks() {
    for openssl in [true, false] {
        for op in [AddKey, UnlockWallet, RemoveKey] {
            if op == AddKey && !openssl {
                continue;
            }
            let r = slot_rig("stop-prompt");
            if !openssl {
                // remove-key then waits in its clear, not in its overwrite.
                remove_tool(&r, "openssl");
            }
            encrypted(&r);
            r.ring().prompt.set(Prompt::Waits);
            let reply = run_with(&r, op, 5000, || r.fake.0.stop_at.set(Some(0)));
            assert_eq!(reply, Err(Fail::Stopped), "{op:?}");
            assert!(elapsed(&r) < Duration::from_secs(10), "{op:?}");
            assert_eq!(r.ring().prompts.get(), 1, "{op:?}");
            quiet(&r, 0);
            assert!(!r.mounted() && item(&r, ENTRY).is_some());
            assert_eq!(slot_file(&r).exists(), op != RemoveKey);
            r.fake.0.stop_at.set(None);
            r.ring().prompt.set(Prompt::Opens);
            assert_eq!(r.say(op), "ok", "{op:?}");
            assert_eq!(r.key_works(), op != RemoveKey);
        }
    }
}

/// Locked as the staged key's lookup begins: that waits for the password.
#[test]
fn a_stop_while_a_lookup_waits() {
    let r = slot_rig("stop-lookup");
    let kit = Watch(&r.fake, &|| {
        let calls = r.fake.0.calls.borrow();
        if calls.last().is_some_and(|c| c[1] == "lookup") {
            r.ring().locked.set(true);
            r.ring().prompt.set(Prompt::Waits);
        }
        if elapsed(&r) > Duration::from_secs(5) {
            r.fake.0.stop_at.set(Some(0));
        }
    });
    let reply = run(AddKey, &r.env, &r.places, &kit);
    assert_eq!(reply, Err(Fail::Stopped));
    assert!(elapsed(&r) < Duration::from_secs(10));
    assert_eq!(r.fake.0.cut.take(), ["secret-tool"]);
    quiet(&r, 0);
    assert!(r.key_works() && item(&r, ENTRY_NEW).is_some());
}

/// 1.x test_a_stop_while_the_commit_writes_the_item_lets_it_finish, but not for ever.
#[test]
fn a_commit_to_the_keyring_that_never_ends_is_cut_off() {
    let r = slot_rig("commit-hangs");
    r.ring().hangs.set(true);
    let reply = run_with(&r, AddKey, 5000, || r.fake.0.stop_at.set(Some(0)));
    assert_eq!(reply, Err(Fail::Stopped));
    let took = elapsed(&r);
    assert!(took >= Duration::from_secs(5) + FINISH && took < Duration::from_secs(20));
    assert!(r.key_works());
    assert_eq!(names(&r.keys()), ["secret-service.conf"]);
    assert_eq!(r.ring().names(), [ENTRY]);
    let r = slot_rig("commit-hangs");
    r.ring().hangs.set(true);
    assert_eq!(r.say(AddKey), "wallet-write-failed");
    assert!(elapsed(&r) >= PROMPT && r.key_works());
}

/// 1.x test_a_stop_while_remove_key_overwrites_still_clears. Finished, or a second run
/// finishes it.
#[test]
fn a_stop_at_any_step_of_a_removal_from_the_keyring() {
    type Change = fn(&Rig);
    for (change, asks) in [
        (unlocked as Change, false),
        (plain, false),
        (encrypted, true),
        (elsewhere_locked, true),
    ] {
        let finished = Cell::new(0);
        at_every_look(
            || {
                let r = slot_rig("stop-remove").with_staged();
                change(&r);
                r
            },
            RemoveKey,
            |r, reply, at| {
                assert!(["ok", "stopped"].contains(&reply), "look {at}: {reply}");
                quiet(r, at);
                let empty = r.ring().names().is_empty();
                assert_eq!(empty, reply == "ok", "look {at}");
                assert!(empty || asks || at < 2, "look {at}");
                finished.set(finished.get() + usize::from(empty));
                let looks = r.fake.0.looks.get();
                r.fake.0.stop_at.set(None);
                assert_eq!(r.say(RemoveKey), "ok", "look {at}");
                assert!(r.ring().names().is_empty() && names(&r.keys()).is_empty());
                r.fake.0.looks.set(looks);
            },
        );
        assert!(finished.get() > 2);
    }
}

#[test]
fn a_stop_at_any_step_of_an_unlock_with_the_keyring() {
    type Change = fn(&Rig);
    for op in [UnlockWallet, AutoUnlock] {
        for change in [unlocked as Change, plain] {
            let undone = Cell::new(false);
            at_every_look(
                || {
                    let r = slot_rig("stop-unlock");
                    change(&r);
                    r
                },
                op,
                |r, reply, at| {
                    assert!(["ok", "stopped"].contains(&reply), "look {at}: {reply}");
                    assert_eq!(r.mounted(), reply == "ok", "look {at}");
                    assert!(r.key_works());
                    quiet(r, at);
                    let unmounts = r.tools_run().contains(&"fusermount3".to_owned());
                    undone.set(undone.get() || unmounts);
                },
            );
            assert!(undone.get(), "no stop after the mount came up");
        }
    }
}

/// Once files go, destroy finishes: the items too, without the overwrite.
#[test]
fn a_stop_at_any_step_of_destroy_in_the_app() {
    type Change = fn(&Rig);
    for change in [unlocked as Change, plain, encrypted, elsewhere_locked] {
        at_every_look(
            || {
                let r = slot_rig("stop-destroy").with_staged();
                change(&r);
                r
            },
            Destroy,
            |r, reply, at| {
                assert!(["ok", "stopped"].contains(&reply), "look {at}: {reply}");
                let whole = r.cipher().join("abcdef").exists() && r.keys().exists();
                assert_eq!(whole, reply == "stopped", "look {at}");
                assert_eq!(r.ring().names().is_empty(), !whole, "look {at}");
                assert_eq!(r.ring().late_keys.get(), 0, "look {at}");
            },
        );
    }
}

/// `destroy` does not wait for ever at a prompt: 120 s, and 10 s once it is stopped.
#[test]
fn a_destroy_nobody_answers_is_given_up() {
    let r = slot_rig("destroy-waits");
    remove_tool(&r, "openssl");
    encrypted(&r);
    r.ring().prompt.set(Prompt::Waits);
    assert_eq!(r.say(Destroy), "wallet-failed");
    let took = elapsed(&r);
    assert!(took >= PROMPT && took < PROMPT + Duration::from_secs(5));
    let r = slot_rig("destroy-waits");
    remove_tool(&r, "openssl");
    encrypted(&r);
    r.ring().prompt.set(Prompt::Waits);
    let reply = run_with(&r, Destroy, 5000, || r.fake.0.stop_at.set(Some(0)));
    assert_eq!(reply, Err(Fail::Code("wallet-failed")));
    assert!(elapsed(&r) < Duration::from_secs(5) + FINISH + Duration::from_secs(2));
    assert!(!r.cipher().exists() && item(&r, ENTRY).is_some());
}
