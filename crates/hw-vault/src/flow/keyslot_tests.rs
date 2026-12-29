//! 1.x tests/test_walletkey.py and the slot's stops of test_vault_signals.py and
//! test_vault_worker.py, on stand-ins with their own clock (testwallet.rs).

use std::cell::Cell;
use std::os::unix::fs::{MetadataExt, symlink};
use std::path::PathBuf;
use std::time::Duration;

use hw_desktop::vaultmount::WALLET_SLOT;

use super::*;
use crate::flow::{Operation, run};
use crate::programs::FINISH;
use crate::testkit::{NEW, Rig, Watch, at_every_look, chmod, mode, names, run_with, write};
use crate::testwallet::Prompt;
use crate::walletcontract::ENTRY;
use Operation::{
    AddKey, AutoUnlock, ChangePassphrase, Create, Destroy, Lock, RemoveKey, Status, Unlock,
    UnlockWallet,
};

const SET_UP: &str = r#"{"ok":true,"state":"locked","wallet":"set-up"}"#;
const OFF: &str = r#"{"ok":true,"state":"locked","wallet":"off"}"#;
const UNAVAILABLE: &str = r#"{"ok":true,"state":"locked","wallet":"unavailable"}"#;

fn wallet_rig(tag: &str) -> Rig {
    Rig::new(tag).locked().with_wallet()
}

fn slot_rig(tag: &str) -> Rig {
    Rig::new(tag).locked().with_slot()
}

fn slot_file(r: &Rig) -> PathBuf {
    r.keys().join("wallet.conf")
}

fn key(r: &Rig, entry: &str) -> Option<String> {
    r.wallet().entries.borrow().get(entry).cloned()
}

fn writes(r: &Rig, entry: &str) -> usize {
    let calls = r.fake.0.calls.borrow();
    let stores = |c: &&Vec<String>| c.iter().any(|w| w == "--write-password");
    calls
        .iter()
        .filter(stores)
        .filter(|c| c[4] == entry)
        .count()
}

fn elapsed(r: &Rig) -> Duration {
    r.fake.0.clock.get() - Duration::from_secs(1000)
}

// --- add-key -------------------------------------------------------------------------------

/// 1.x test_add_key_moves_the_key_fd_to_fd_and_unlock_uses_it.
#[test]
fn a_set_up_and_an_unlock_with_it() {
    let r = wallet_rig("add");
    assert_eq!(r.say(Status), OFF);
    assert_eq!(r.say(AddKey), "ok");
    let line = |c: &Vec<String>| match &*c[0] {
        "kwallet-query" => format!("{} {}", c[3], c[4]),
        "gocryptfs" => c[1].clone(),
        name => name.to_owned(),
    };
    let calls: Vec<String> = r.calls().iter().map(line).collect();
    let (staged, real) = ("encrypted-chat-folder.new", "encrypted-chat-folder");
    assert_eq!(
        calls,
        [
            "openssl".to_owned(),
            format!("--write-password {staged}"),
            format!("--read-password {staged}"),
            "-passwd".into(),
            format!("--read-password {staged}"),
            format!("--write-password {real}"),
            // The staged one is overwritten before it goes.
            "openssl".into(),
            format!("--write-password {staged}"),
        ]
    );
    assert!(r.slot_works());
    assert_eq!(r.wallet().names(), [ENTRY]);
    assert_eq!(names(&r.keys()), ["wallet.conf"]);
    assert_eq!((mode(&r.keys()), mode(&slot_file(&r))), (0o700, 0o400));
    assert_eq!(r.say(Status), SET_UP);

    assert_eq!(r.say(UnlockWallet), "ok");
    let calls = r.calls();
    assert_eq!(calls.len(), 1);
    assert!(calls[0].contains(&"-config".to_owned()));
    assert!(calls[0].contains(&slot_file(&r).to_str().unwrap().to_owned()));
    assert!(r.mounted());
    // Open already: nothing runs. The passphrase stays.
    for op in [UnlockWallet, AutoUnlock, Unlock] {
        assert_eq!(r.say(op), "ok");
    }
    assert!(r.tools_run().is_empty());
    assert_eq!(r.say(Lock), "ok");
    assert_eq!(r.say(Unlock), "ok");
}

/// 1.x test_add_key_works_while_unlocked.
#[test]
fn a_set_up_works_while_the_folder_is_open() {
    let r = wallet_rig("add-open");
    assert_eq!(r.say(Unlock), "ok");
    assert_eq!(r.say(AddKey), "ok");
    let state = r#"{"ok":true,"state":"unlocked","wallet":"set-up"}"#;
    assert_eq!(r.say(Status), state);
    assert_eq!(r.say(Lock), "ok");
    assert_eq!(r.say(UnlockWallet), "ok");
}

/// A new passphrase wraps the same master key: the slot stays good, and a new one too.
#[test]
fn a_changed_passphrase_keeps_the_slot() {
    let r = slot_rig("add-changed");
    assert_eq!(r.say(ChangePassphrase), "ok");
    assert_eq!(r.say(UnlockWallet), "ok");
    assert_eq!(r.say(Lock), "ok");
    assert_eq!(r.say(AddKey), "ok");
    assert!(r.slot_works());
    let own = std::fs::read_to_string(r.cipher().join("gocryptfs.conf"));
    assert_eq!(own.unwrap(), NEW);
}

/// 1.x test_add_key_needs_a_folder, and what is asked for before it.
#[test]
fn what_a_set_up_needs() {
    let r = Rig::new("add-absent").with_wallet();
    assert_eq!(r.say(AddKey), "absent");
    write(&r.cipher().join("stray"), "");
    assert_eq!(r.say(AddKey), "damaged");
    assert!(r.tools_run().is_empty() && r.asked().is_empty() && !r.keys().exists());
    for tool in ["gocryptfs", "kdialog", "kwallet-query", "qdbus6", "openssl"] {
        let r = slot_rig("add-tools");
        std::fs::remove_file(r.root.join("bin").join(tool)).unwrap();
        assert_eq!(r.say(AddKey), "missing-tool", "{tool}");
        assert!(r.tools_run().is_empty() && r.asked().is_empty());
        assert!(r.slot_works());
    }
    // It mounts nothing.
    let r = wallet_rig("add-fuse");
    std::fs::remove_file(r.root.join("bin/fusermount3")).unwrap();
    assert_eq!(r.say(AddKey), "ok");
}

/// 1.x test_wallet_operations_refuse_while_old_data_waits.
#[test]
fn old_data_that_waits_stops_the_wallet_too() {
    for op in [AddKey, UnlockWallet, AutoUnlock] {
        let r = slot_rig("legacy");
        std::fs::create_dir(r.root.join("data").join(base::FORMER_NAME)).unwrap();
        assert_eq!(r.say(op), "legacy-data");
        assert!(r.tools_run().is_empty() && r.asked().is_empty());
    }
}

/// 1.x test_add_key_preflight, test_qdbus_timeouts_are_wallet_failed and
/// test_add_key_says_so_when_the_wallet_was_never_created.
#[test]
fn the_wallet_must_answer_first() {
    type Change = fn(&Rig);
    let cases: [(Change, &str); 8] = [
        (
            |r| r.wallet().enabled.set(Some("false\n")),
            "wallet-disabled",
        ),
        (|r| r.wallet().enabled.set(Some("maybe\n")), "wallet-failed"),
        (|r| r.wallet().enabled.set(None), "wallet-failed"),
        (|r| r.wallet().name.set(None), "wallet-failed"),
        (|r| r.wallet().name.set(Some("-x\n")), "wallet-failed"),
        (|r| r.wallet().name.set(Some("a/b\n")), "wallet-failed"),
        (
            |r| {
                let long = "xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx";
                r.wallet().name.set(Some(long));
            },
            "wallet-failed",
        ),
        (|r| r.wallet().sleeps.set(true), "wallet-failed"),
    ];
    for (i, (change, word)) in cases.into_iter().enumerate() {
        for op in [AddKey, UnlockWallet, AutoUnlock] {
            let r = slot_rig("preflight");
            change(&r);
            assert_eq!(r.say(op), word, "case {i} {op:?}");
            assert!(r.tools_run().is_empty(), "case {i}");
            assert!(r.slot_works());
            // A question is given up after 2 s.
            assert!(elapsed(&r) < Duration::from_secs(5), "case {i}");
        }
    }
    // Enabled, but without a wallet yet. A link to one counts (1.x
    // test_a_symlinked_wallet_file_counts_a_dangling_one_does_not).
    let r = wallet_rig("no-file");
    let file = r.root.join("data/kwalletd/kdewallet.kwl");
    std::fs::remove_file(&file).unwrap();
    assert_eq!(r.say(AddKey), "wallet-missing");
    symlink(r.root.join("real.kwl"), &file).unwrap();
    assert_eq!(r.say(AddKey), "wallet-missing");
    assert!(r.tools_run().is_empty() && !r.keys().exists());
    write(&r.root.join("real.kwl"), "");
    assert_eq!(r.say(AddKey), "ok");
    // kwalletd writes a space as %20.
    for file in ["my%20wallet.kwl", "my wallet.kwl"] {
        let r = wallet_rig("space");
        r.wallet().name.set(Some("my wallet\n"));
        assert_eq!(r.say(AddKey), "wallet-missing");
        write(&r.root.join("data/kwalletd").join(file), "");
        assert_eq!(r.say(AddKey), "ok");
        assert!(r.slot_works());
    }
}

/// 1.x test_a_failed_re_setup_leaves_the_working_slot and
/// test_a_failed_first_set_up_leaves_no_slot: (what fails, the reply, whether the staged
/// entry is left, openssl's starts).
#[test]
fn a_failed_set_up_leaves_what_was_there() {
    type Change = fn(&Rig);
    let cases: [(Change, &str, bool); 9] = [
        (|r| r.wallet().rekey_code.set(9), "cancelled", false),
        (|r| r.wallet().rekey_code.set(12), "wrong-passphrase", false),
        (|r| r.wallet().rekey_code.set(6), "absent", false),
        (
            |r| r.wallet().rekey_code.set(24),
            "wallet-write-failed",
            false,
        ),
        (
            |r| r.wallet().rekey_code.set(-9),
            "wallet-write-failed",
            false,
        ),
        (
            |r| r.wallet().keygen_code.set(1),
            "wallet-write-failed",
            false,
        ),
        (
            |r| r.wallet().store_code.set((ENTRY_NEW, 1)),
            "wallet-failed",
            false,
        ),
        (
            |r| r.wallet().read_code.set((ENTRY_NEW, 4)),
            "wallet-failed",
            true,
        ),
        // The last step: the old slot comes back.
        (
            |r| r.wallet().store_code.set((ENTRY, 1)),
            "wallet-failed",
            true,
        ),
    ];
    for (i, (change, word, staged)) in cases.into_iter().enumerate() {
        for had_slot in [true, false] {
            let r = if had_slot {
                slot_rig("add-fails")
            } else {
                wallet_rig("add-fails")
            };
            let inode = |r: &Rig| std::fs::metadata(slot_file(r)).map(|m| m.ino()).ok();
            let before = (inode(&r), key(&r, ENTRY));
            change(&r);
            assert_eq!(r.say(AddKey), word, "case {i}");
            assert_eq!((inode(&r), key(&r, ENTRY)), before, "case {i}");
            assert_eq!(key(&r, ENTRY_NEW).is_some(), staged, "case {i}");
            let left: &[&str] = if had_slot { &["wallet.conf"] } else { &[] };
            assert_eq!(names(&r.keys()), left, "case {i}");
            // A failed read or key never gets as far as gocryptfs.
            let tools = r.tools_run();
            assert_eq!(tools.contains(&"gocryptfs".into()), i < 5 || i == 8);
            r.wallet().store_code.set(("", 0));
            r.wallet().read_code.set(("", 0));
            r.wallet().keygen_code.set(0);
            r.wallet().rekey_code.set(0);
            assert_eq!(r.say(Status), if had_slot { SET_UP } else { OFF });
            let opens = if had_slot { "ok" } else { "not-set-up" };
            assert_eq!(r.say(UnlockWallet), opens, "case {i}");
            // The next removal, or set-up, also clears what is staged.
            if had_slot {
                assert_eq!(r.say(Lock), "ok");
            }
            let next = if i.is_multiple_of(2) {
                RemoveKey
            } else {
                AddKey
            };
            assert_eq!(r.say(next), "ok");
            assert_eq!(key(&r, ENTRY_NEW), None);
        }
    }
}

/// 1.x test_add_key_clears_leftovers_and_replaces_an_old_slot and
/// test_a_successful_re_setup_replaces_slot_and_entry.
#[test]
fn a_new_set_up_replaces_the_old_one_and_its_leftovers() {
    let r = slot_rig("replace").with_staged();
    let old = (
        std::fs::metadata(slot_file(&r)).unwrap().ino(),
        key(&r, ENTRY),
    );
    write(&r.keys().join("wallet.conf.new"), "junk");
    write(&r.keys().join("wallet.conf.old"), "left by a cut-off swap");
    symlink(r.root.join("nowhere"), r.keys().join("wallet.conf.new.tmp")).unwrap();
    assert_eq!(r.say(AddKey), "ok");
    let new = (
        std::fs::metadata(slot_file(&r)).unwrap().ino(),
        key(&r, ENTRY),
    );
    assert!(old.0 != new.0 && old.1 != new.1 && r.slot_works());
    assert_eq!(names(&r.keys()), ["wallet.conf"]);
    assert_eq!(r.wallet().names(), [ENTRY]);
    assert!(!r.root.join("nowhere").exists());
    assert_eq!(r.say(UnlockWallet), "ok");
}

/// Only `.old` is there: the swap was cut between its renames. It is not lost before the new
/// one works.
#[test]
fn an_old_slot_without_a_current_one_is_kept_until_the_swap() {
    let r = slot_rig("only-old");
    std::fs::rename(slot_file(&r), r.keys().join("wallet.conf.old")).unwrap();
    assert_eq!(r.say(Status), OFF);
    r.wallet().rekey_code.set(9);
    assert_eq!(r.say(AddKey), "cancelled");
    assert_eq!(names(&r.keys()), ["wallet.conf.old"]);
    r.wallet().rekey_code.set(0);
    assert_eq!(r.say(AddKey), "ok");
    assert_eq!(names(&r.keys()), ["wallet.conf"]);
}

/// 1.x test_symlinked_vault_keys_is_refused.
#[test]
fn a_linked_key_folder_is_refused() {
    let r = wallet_rig("linked-keys");
    std::fs::create_dir(r.root.join("outside")).unwrap();
    symlink(r.root.join("outside"), r.keys()).unwrap();
    for op in [AddKey, UnlockWallet, AutoUnlock, RemoveKey] {
        assert_eq!(r.say(op), "symlink", "{op:?}");
    }
    assert_eq!(r.say(Status), OFF);
    assert!(names(&r.root.join("outside")).is_empty() && r.tools_run().is_empty());
}

/// The copy is made from a regular file of ours, and never through a link.
#[test]
fn an_odd_config_is_not_copied() {
    let r = wallet_rig("odd-config");
    write(&r.cipher().join("gocryptfs.conf"), "");
    assert_eq!(r.say(AddKey), "os-error");
    let big = std::fs::File::create(r.cipher().join("gocryptfs.conf")).unwrap();
    big.set_len(64 * 1024 + 1).unwrap();
    assert_eq!(r.say(AddKey), "os-error");
    assert!(r.tools_run().is_empty() && names(&r.keys()).is_empty());
}

/// 1.x test_add_key_times_out_on_an_unanswered_wallet_prompt.
#[test]
fn a_prompt_nobody_answers_is_given_up() {
    let r = slot_rig("prompt-waits");
    r.wallet().locked.set(true);
    r.wallet().prompt.set(Prompt::Waits);
    assert_eq!(r.say(AddKey), "wallet-failed");
    let took = elapsed(&r);
    assert!(took >= PROMPT && took < PROMPT + Duration::from_secs(5));
    assert_eq!(r.wallet().prompts.get(), 1, "asked again");
    assert_eq!(r.tools_run(), ["openssl", "kwallet-query"]);
    assert!(r.slot_works());
    assert_eq!(names(&r.keys()), ["wallet.conf"]);
    // The user says no: the same.
    r.wallet().prompt.set(Prompt::Cancels);
    assert_eq!(r.say(AddKey), "wallet-failed");
    assert_eq!(r.say(UnlockWallet), "wallet-failed");
    assert!(r.slot_works() && !r.mounted());
}

const PROMPT: Duration = Duration::from_secs(120);

// --- unlock --method wallet ----------------------------------------------------------------

/// 1.x test_unlock_wallet_without_a_slot_is_not_set_up, _without_the_entry_, _with_a_changed_
/// entry_is_a_mismatch, _read_failure_is_wallet_failed and _times_out.
#[test]
fn an_unlock_with_half_a_slot() {
    let r = Rig::new("unlock-absent").with_wallet();
    assert_eq!(r.say(UnlockWallet), "absent");
    let r = wallet_rig("unlock-half");
    assert_eq!(r.say(UnlockWallet), "not-set-up");
    let r = slot_rig("unlock-no-entry");
    r.wallet().entries.borrow_mut().clear();
    assert_eq!(r.say(UnlockWallet), "not-set-up");
    r.wallet().tells_keys.set(false);
    assert_eq!(r.say(UnlockWallet), "wallet-failed");
    assert!(r.tools_run().is_empty());
    let r = slot_rig("unlock-changed");
    let other = (ENTRY.to_owned(), "ef".repeat(32));
    r.wallet().entries.borrow_mut().extend([other]);
    assert_eq!(r.say(UnlockWallet), "wallet-mismatch");
    let r = slot_rig("unlock-read");
    r.wallet().read_code.set((ENTRY, 4));
    assert_eq!(r.say(UnlockWallet), "wallet-failed");
    let r = slot_rig("unlock-time");
    r.wallet().locked.set(true);
    r.wallet().prompt.set(Prompt::Waits);
    assert_eq!(r.say(UnlockWallet), "wallet-failed");
    let took = elapsed(&r);
    assert!(took >= PROMPT && took < PROMPT + Duration::from_secs(5));
    assert!(!r.mounted());
    assert_eq!(mode(&r.point()), 0o500);
    assert_eq!(r.fake.0.cut.take(), ["gocryptfs"]);
}

/// 1.x test_wallet_mount_exit_codes.
#[test]
fn the_exit_codes_of_a_mount_with_the_slot() {
    for (code, word) in [
        (6, "absent"),
        (9, "wallet-failed"),
        (10, "mount-failed"),
        (11, "not-set-up"),
        (12, "wallet-mismatch"),
        (19, "mount-failed"),
        (55, "mount-failed"),
        (-9, "mount-failed"),
    ] {
        let r = slot_rig("mount-codes");
        r.act().mount_code.set(code);
        assert_eq!(r.say(UnlockWallet), word, "{code}");
        assert!(!r.mounted() && r.slot_works());
        assert_eq!(mode(&r.point()), 0o500);
    }
}

/// 1.x test_unlock_wallet_does_not_need_kdialog, _needs_the_wallet_tools; openssl neither.
#[test]
fn what_an_unlock_with_the_wallet_needs() {
    for op in [UnlockWallet, AutoUnlock] {
        for tool in ["kdialog", "openssl"] {
            let r = slot_rig("unlock-tools");
            std::fs::remove_file(r.root.join("bin").join(tool)).unwrap();
            assert_eq!(r.say(op), "ok", "{tool}");
        }
        for tool in ["kwallet-query", "qdbus6", "gocryptfs", "fusermount3"] {
            let r = slot_rig("unlock-tools");
            std::fs::remove_file(r.root.join("bin").join(tool)).unwrap();
            assert_eq!(r.say(op), "missing-tool", "{tool}");
            assert!(r.tools_run().is_empty() && r.asked().is_empty());
        }
    }
}

/// 1.x test_only_a_0400_regular_slot_counts.
#[test]
fn only_a_file_gocryptfs_wrote_is_a_slot() {
    for problem in ["0644", "0600", "link", "folder"] {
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
            bits => chmod(&slot, u32::from_str_radix(bits, 8).unwrap()),
        }
        assert_eq!(r.say(Status), OFF, "{problem}");
        for op in [UnlockWallet, AutoUnlock] {
            assert_eq!(r.say(op), "not-set-up", "{problem}");
        }
        assert!(r.tools_run().is_empty());
    }
}

// --- auto-unlock -----------------------------------------------------------------------------

/// 1.x test_auto_unlock_with_the_wallet_closed_runs_nothing_but_queries: never a prompt.
#[test]
fn an_automatic_unlock_never_asks_for_a_password() {
    type Change = fn(&Rig);
    let cases: [Change; 4] = [
        |r| r.wallet().locked.set(true),
        |r| r.wallet().tells_locked.set(false),
        // Neither the default collection nor a name that can be part of a path: not known.
        |r| {
            r.wallet().label.set(Some("other\n"));
            r.wallet().name.set(Some("my wallet\n"));
        },
        |r| {
            r.wallet().label.set(None);
            r.wallet().locked.set(true);
        },
    ];
    for (i, change) in cases.into_iter().enumerate() {
        let r = slot_rig("auto-closed");
        change(&r);
        assert_eq!(r.say(AutoUnlock), "wallet-closed", "case {i}");
        assert!(r.tools_run().is_empty() && !r.mounted());
        assert_eq!(r.wallet().prompts.get(), 0);
        let asked = r.asked();
        assert!(!asked.iter().any(|m| m == "open" || m == "isOpen"));
        // By hand the wallet's own prompt may come.
        assert_eq!(r.say(UnlockWallet), "ok", "case {i}");
    }
}

/// 1.x test_auto_unlock_with_the_wallet_open_mounts_silently and
/// _falls_back_to_the_collection_path.
#[test]
fn an_automatic_unlock_of_an_open_wallet() {
    for (label, path) in [
        ("kdewallet\n", "/org/freedesktop/secrets/aliases/default"),
        ("other\n", "/org/freedesktop/secrets/collection/kdewallet"),
    ] {
        let r = slot_rig("auto");
        r.wallet().label.set(Some(label));
        assert_eq!(r.say(AutoUnlock), "ok");
        assert!(r.mounted());
        let asked = r.wallet().asked.take();
        let locked: Vec<_> = asked.iter().filter(|w| w[2] == "Locked").collect();
        assert_eq!(locked.len(), 1);
        assert_eq!(locked[0][1], path);
        assert_eq!(r.say(AutoUnlock), "ok");
        assert_eq!(r.tools_run(), ["gocryptfs"]);
    }
    // 1.x test_auto_unlock_without_a_slot.
    let r = Rig::new("auto-absent").with_wallet();
    assert_eq!(r.say(AutoUnlock), "absent");
    let r = wallet_rig("auto-no-slot");
    assert_eq!(r.say(AutoUnlock), "not-set-up");
    assert!(r.tools_run().is_empty());
}

/// 1.x test_auto_unlock_never_waits_for_the_vault_lock: not for another one's dialog.
#[test]
fn only_an_automatic_unlock_gives_a_held_lock_up() {
    for (op, word) in [
        (AutoUnlock, "busy"),
        (UnlockWallet, "ok"),
        (AddKey, "ok"),
        (RemoveKey, "ok"),
    ] {
        let r = slot_rig("held");
        assert_eq!(r.say(Status), SET_UP);
        let lock = std::fs::File::open(r.root.join("run/hearthwire/vault.lock")).unwrap();
        lock.lock().unwrap();
        let start = r.fake.0.clock.get();
        let kit = Watch(&r.fake, &|| {
            if r.fake.0.clock.get() - start > Duration::from_secs(60) {
                lock.unlock().unwrap();
            }
        });
        let reply = run(op, &r.env, &r.places, &kit);
        let want = if word == "ok" { done() } else { refuse(word) };
        assert_eq!(reply, want, "{op:?}");
        assert_eq!(
            r.fake.0.clock.get() - start < Duration::from_secs(10),
            word == "busy"
        );
    }
}

// --- status ----------------------------------------------------------------------------------

/// 1.x test_status_wallet_field and test_status_never_needs_openssl.
#[test]
fn the_wallet_in_a_status() {
    let r = Rig::new("status").with_wallet();
    assert_eq!(r.say(Status), r#"{"ok":true,"state":"absent"}"#);
    assert!(r.asked().is_empty());
    let r = r.locked();
    assert_eq!(r.say(Status), OFF);
    for no in [Some("false\n"), Some("maybe\n"), None] {
        r.wallet().enabled.set(no);
        assert_eq!(r.say(Status), UNAVAILABLE);
    }
    r.wallet().enabled.set(Some("true\n"));
    r.wallet().sleeps.set(true);
    assert_eq!(r.say(Status), UNAVAILABLE);
    assert!(elapsed(&r) < Duration::from_secs(4));

    let missing = |state: &str, wallet: &str, list: &str| {
        format!(r#"{{"ok":true,"state":"{state}","wallet":"{wallet}","missing":[{list}]}}"#)
    };
    let r = slot_rig("status-tools");
    let gone = |tool| std::fs::remove_file(r.root.join("bin").join(tool)).unwrap();
    // Without openssl the slot still opens the folder.
    gone("openssl");
    assert_eq!(r.say(Status), missing("locked", "set-up", r#""openssl""#));
    gone("kwallet-query");
    let want = missing("locked", "unavailable", r#""kwallet-query","openssl""#);
    assert_eq!(r.say(Status), want);
    gone("qdbus6");
    let want = missing(
        "locked",
        "unavailable",
        r#""kwallet-query","qdbus6","openssl""#,
    );
    assert_eq!(r.say(Status), want);
    // Only the first tools, when one of those is missing.
    gone("gocryptfs");
    let want = r#"{"ok":true,"state":"unavailable","missing":["gocryptfs"]}"#;
    assert_eq!(r.say(Status), want);
}

/// The question to the wallet does not hold the vault lock.
#[test]
fn a_status_asks_outside_the_lock() {
    let r = slot_rig("status-lock");
    r.wallet()
        .probe
        .set(Some(r.root.join("run/hearthwire/vault.lock")));
    assert_eq!(r.say(Status), SET_UP);
    assert_eq!(r.wallet().probed.get(), Some(true));
}

/// 1.x test_qdbus_is_found_under_fedoras_name_and_answers, _is_preferred_over_qdbus_qt6,
/// test_status_and_wallet_unlock_work_with_only_qdbus_qt6 and
/// _found_through_a_relative_path_entry_is_missing.
#[test]
fn both_names_of_qdbus() {
    let r = slot_rig("fedora");
    let bin = r.root.join("bin");
    write(&bin.join("qdbus-qt6"), "");
    chmod(&bin.join("qdbus-qt6"), 0o755);
    assert_eq!(r.say(Status), SET_UP);
    assert_eq!(r.wallet().program.take(), "qdbus6");
    std::fs::remove_file(bin.join("qdbus6")).unwrap();
    assert_eq!(r.say(Status), SET_UP);
    assert_eq!(r.wallet().program.take(), "qdbus-qt6");
    assert_eq!(r.say(UnlockWallet), "ok");
    assert_eq!(r.say(Lock), "ok");
    std::fs::remove_file(bin.join("qdbus-qt6")).unwrap();
    assert!(r.say(Status).ends_with(r#""missing":["qdbus6"]}"#));
}

// --- remove-key ------------------------------------------------------------------------------

/// 1.x test_remove_key_deletes_slot_then_overwrites_and_deletes_the_entry.
#[test]
fn a_removal_deletes_the_slot_then_the_entry() {
    let r = slot_rig("remove").with_staged();
    write(&r.keys().join("wallet.conf.old"), "x");
    write(&r.keys().join("wallet.conf.new"), "x");
    write(&r.keys().join("note"), "kept");
    assert_eq!(r.say(RemoveKey), "ok");
    assert_eq!(names(&r.keys()), ["note"]);
    assert!(r.wallet().names().is_empty());
    // Each: overwritten, then deleted, then looked at once more.
    assert_eq!((writes(&r, ENTRY), writes(&r, ENTRY_NEW)), (1, 1));
    let one = [
        "keyDoesNotExist",
        "open",
        "removeEntry",
        "close",
        "keyDoesNotExist",
    ];
    let want = [&["isEnabled", "localWallet"][..], &one, &one].concat();
    assert_eq!(r.asked(), want);
    assert_eq!(r.say(Status), OFF);
    // Again: nothing left, nothing written.
    r.calls();
    assert_eq!(r.say(RemoveKey), "ok");
    assert!(r.tools_run().is_empty());
}

/// 1.x test_remove_key_reports_an_entry_it_could_not_delete and
/// _with_the_wallet_disabled_still_removes_the_slot: whatever the wallet says, the slot goes.
#[test]
fn a_removal_the_wallet_does_not_follow() {
    type Change = fn(&Rig);
    let cases: [(Change, &str); 6] = [
        (|r| r.wallet().removes.set(false), "wallet-failed"),
        (|r| r.wallet().handle.set("-1\n"), "wallet-failed"),
        (|r| r.wallet().tells_keys.set(false), "wallet-failed"),
        (
            |r| r.wallet().enabled.set(Some("false\n")),
            "wallet-disabled",
        ),
        (|r| r.wallet().enabled.set(None), "wallet-failed"),
        (
            |r| std::fs::remove_file(r.root.join("bin/qdbus6")).unwrap(),
            "missing-tool",
        ),
    ];
    for (i, (change, word)) in cases.into_iter().enumerate() {
        let r = slot_rig("remove-fails");
        change(&r);
        assert_eq!(r.say(RemoveKey), word, "case {i}");
        assert!(names(&r.keys()).is_empty(), "case {i}");
        assert_ne!(r.say(UnlockWallet), "ok");
        // The wallet is back: a second run finishes.
        r.wallet().removes.set(true);
        r.wallet().handle.set("7\n");
        r.wallet().tells_keys.set(true);
        r.wallet().enabled.set(Some("true\n"));
        write(&r.root.join("bin/qdbus6"), "");
        chmod(&r.root.join("bin/qdbus6"), 0o755);
        assert_eq!(r.say(RemoveKey), "ok", "case {i}");
        assert!(r.wallet().names().is_empty(), "case {i}");
    }
    // Without openssl it is only deleted.
    let r = slot_rig("remove-openssl");
    std::fs::remove_file(r.root.join("bin/openssl")).unwrap();
    assert_eq!(r.say(RemoveKey), "ok");
    assert!(r.wallet().names().is_empty() && r.tools_run().is_empty());
}

/// It needs no folder, and leaves an open one open.
#[test]
fn a_removal_leaves_the_folder_alone() {
    let r = slot_rig("remove-open");
    assert_eq!(r.say(UnlockWallet), "ok");
    assert_eq!(r.say(RemoveKey), "ok");
    assert!(r.mounted() && r.cipher().join("abcdef").exists());
    let r = Rig::new("remove-none").with_slot();
    assert_eq!(r.say(RemoveKey), "ok");
    assert!(r.wallet().names().is_empty() && !r.cipher().exists());
}

// --- destroy and create ------------------------------------------------------------------------

/// 1.x test_destroy_removes_vault_keys_and_the_entry, _reports_a_remaining_entry_…,
/// test_a_slot_of_this_folder_makes_destroy_and_purge_forget, _need_no_openssl and
/// test_every_removal_clears_a_leftover_staging_entry.
#[test]
fn destroy_deletes_the_files_then_the_entries() {
    let slots = ["wallet.conf", "wallet.conf.old", "wallet.conf.new"];
    assert_eq!(WALLET_SLOT, slots);
    for slot in slots {
        for openssl in [true, false] {
            let r = slot_rig("destroy").with_staged();
            let _ = std::fs::rename(slot_file(&r), r.keys().join(slot));
            // Both front ends' files go; the other one's key is not ours to touch.
            write(&r.keys().join("secret-service.conf"), "x");
            if !openssl {
                std::fs::remove_file(r.root.join("bin/openssl")).unwrap();
            }
            r.wallet()
                .probe
                .set(Some(r.cipher().join("gocryptfs.conf")));
            assert_eq!(r.say(Destroy), "ok", "{slot}");
            assert_eq!(r.wallet().probed.get(), Some(false), "files first");
            assert!(!r.keys().exists() && !r.cipher().exists());
            assert!(r.wallet().names().is_empty());
            assert_eq!(writes(&r, ENTRY), usize::from(openssl));
        }
    }
    for (keeps, handle) in [(true, "7\n"), (false, "-1\n")] {
        let r = slot_rig("destroy-kept");
        r.wallet().removes.set(!keeps);
        r.wallet().handle.set(handle);
        assert_eq!(r.say(Destroy), "wallet-failed");
        assert!(!r.keys().exists() && !r.cipher().exists() && !r.point().exists());
    }
}

/// A wallet that is off or cannot be asked is no error of `destroy`: the files are gone, and
/// with them what the key opens.
#[test]
fn destroy_goes_on_without_the_wallet() {
    type Change = fn(&Rig);
    let cases: [Change; 5] = [
        |r| r.wallet().enabled.set(Some("false\n")),
        |r| r.wallet().enabled.set(None),
        |r| r.wallet().name.set(None),
        |r| std::fs::remove_file(r.root.join("bin/qdbus6")).unwrap(),
        |r| std::fs::remove_file(r.root.join("bin/kwallet-query")).unwrap(),
    ];
    for (i, change) in cases.into_iter().enumerate() {
        let r = slot_rig("destroy-off");
        change(&r);
        assert_eq!(r.say(Destroy), "ok", "case {i}");
        assert!(!r.keys().exists() && !r.cipher().exists());
        assert_eq!(r.wallet().names(), [ENTRY]);
        assert_eq!(r.wallet().prompts.get(), 0);
    }
}

/// Stricter than 1.x: the wallet is on, but does not say whether the entry is there. The delete
/// is tried, and nothing claims that it worked.
#[test]
fn destroy_says_when_the_wallet_does_not_tell() {
    for removes in [true, false] {
        let r = slot_rig("destroy-untold").with_staged();
        r.wallet().tells_keys.set(false);
        r.wallet().removes.set(removes);
        assert_eq!(r.say(Destroy), "wallet-failed");
        assert!(!r.keys().exists() && !r.cipher().exists());
        assert_eq!(r.wallet().names().is_empty(), removes);
        assert_eq!(
            writes(&r, ENTRY),
            0,
            "a new value for an entry that may not be there"
        );
    }
}

/// What cannot be deleted in `vault-keys/`, or at the bare mountpoint, does not keep the key: no
/// later run would come back to it. The cipher folder comes first: without that nothing goes.
#[test]
fn a_half_failed_destroy_still_deletes_the_key() {
    for app in [false, true] {
        for place in ["keys", "point", "vault"] {
            let r = if app {
                Rig::app("destroy-half").locked().with_key()
            } else {
                slot_rig("destroy-half")
            };
            let folder = match place {
                "keys" => r.keys(),
                "point" => r.point(),
                _ => r.cipher(),
            };
            if place == "point" {
                // Made and sealed by a run before.
                assert_eq!(r.say(Unlock), "ok");
                assert_eq!(r.say(Lock), "ok");
                chmod(&folder, 0o700);
            }
            write(&folder.join("odd/x"), "x");
            chmod(&folder.join("odd"), 0);
            let store = r.fake.0.store();
            assert_eq!(r.say(Destroy), "os-error", "{place}");
            let kept = place == "vault";
            assert_eq!(!store.names().is_empty(), kept, "{place}");
            assert_eq!(r.keys().exists(), place != "point", "{place}");
            assert_eq!(r.cipher().exists(), kept, "{place}");
            chmod(&folder.join("odd"), 0o700);
            assert_eq!(r.say(Destroy), "ok", "{place}");
            assert!(store.names().is_empty() && !r.keys().exists());
            assert!(!r.cipher().exists() && !r.point().exists());
        }
    }
}

/// No key was made yet: the store is not asked, so no prompt can come up.
#[test]
fn a_set_up_without_a_copy_of_the_config_asks_no_store() {
    for app in [false, true] {
        let r = if app {
            Rig::app("no-copy").locked().with_key()
        } else {
            slot_rig("no-copy")
        };
        let r = r.with_staged();
        write(&r.cipher().join("gocryptfs.conf"), "");
        let store = r.fake.0.store();
        store.locked.set(true);
        assert_eq!(r.say(AddKey), "os-error");
        assert!(r.tools_run().is_empty());
        assert_eq!((store.prompts.get(), store.names().len()), (0, 2));
        assert_eq!(names(&r.keys()).len(), 1);
    }
}

/// 1.x test_stray_vault_keys_leave_the_wallet_untouched and
/// test_destroy_without_any_vault_keys_leaves_the_wallet_untouched: the entry may belong to
/// another data folder.
#[test]
fn destroy_asks_no_wallet_without_a_slot_of_this_folder() {
    for kind in ["none", "empty", "note", "link", "folder", "linked-keys"] {
        let r = slot_rig("destroy-stray");
        std::fs::remove_dir_all(r.keys()).unwrap();
        match kind {
            "none" => {}
            "empty" => std::fs::create_dir(r.keys()).unwrap(),
            "note" => write(&r.keys().join("notes.txt"), "x"),
            "folder" => std::fs::create_dir_all(slot_file(&r)).unwrap(),
            "link" => {
                std::fs::create_dir(r.keys()).unwrap();
                write(&r.root.join("elsewhere"), "{}");
                symlink(r.root.join("elsewhere"), slot_file(&r)).unwrap();
            }
            _ => {
                write(&r.root.join("outside/wallet.conf"), "x");
                symlink(r.root.join("outside"), r.keys()).unwrap();
            }
        }
        assert_eq!(r.say(Destroy), "ok", "{kind}");
        assert!(!r.cipher().exists());
        assert!(std::fs::symlink_metadata(r.keys()).is_err(), "{kind}");
        assert_eq!(r.wallet().names(), [ENTRY]);
        assert!(r.asked().is_empty() && r.tools_run().is_empty());
        assert_eq!(
            r.root.join("outside/wallet.conf").exists(),
            kind == "linked-keys"
        );
    }
    // An open folder stays, and its slot.
    let r = slot_rig("destroy-open");
    assert_eq!(r.say(UnlockWallet), "ok");
    r.asked();
    assert_eq!(r.say(Destroy), "not-locked");
    assert!(r.slot_works() && r.asked().is_empty());
}

/// 1.x test_create_drops_a_stale_slot: the entry stays, whatever the wallet is like.
#[test]
fn create_drops_an_old_slot_and_leaves_its_entry() {
    for tools in [true, false] {
        let r = Rig::new("create-slot").with_slot();
        if !tools {
            std::fs::remove_file(r.root.join("bin/qdbus6")).unwrap();
            r.wallet().enabled.set(None);
        }
        write(&r.keys().join("secret-service.conf"), "x");
        assert_eq!(r.say(Create), "ok");
        assert!(!r.keys().exists() && r.mounted());
        assert_eq!(r.wallet().names(), [ENTRY]);
        assert!(r.asked().is_empty());
        assert_eq!(r.tools_run(), ["gocryptfs", "gocryptfs"]);
        // A new set-up replaces the entry.
        if tools {
            assert_eq!(r.say(AddKey), "ok");
            assert!(r.slot_works());
        }
    }
}

// --- a stop at every step ----------------------------------------------------------------------

/// Never a new prompt and never a new key after a stop.
fn quiet(r: &Rig, at: usize) {
    assert_eq!(r.wallet().late_prompts.get(), 0, "look {at}");
    assert_eq!(r.wallet().late_keys.get(), 0, "look {at}");
}

/// The old slot works or the new one does, never neither; and nothing staged is left.
#[test]
fn a_stop_at_any_step_of_a_set_up() {
    // (a slot is there, the wallet is locked, the folder is open)
    for (had_slot, locked, open) in [
        (true, false, false),
        (false, false, false),
        (true, true, false),
        (false, false, true),
    ] {
        let seen: [Cell<bool>; 2] = Default::default();
        at_every_look(
            || {
                let r = if had_slot {
                    slot_rig("stop-add")
                } else {
                    wallet_rig("stop-add")
                };
                r.wallet().locked.set(locked);
                if open {
                    assert_eq!(r.say(Unlock), "ok");
                    r.fake.0.looks.set(0);
                }
                r
            },
            AddKey,
            |r, reply, at| {
                assert!(["ok", "stopped"].contains(&reply), "look {at}: {reply}");
                let replaced = key(r, ENTRY).is_some_and(|k| k != "ab".repeat(32));
                assert_eq!(replaced, reply == "ok", "look {at}");
                assert_eq!(r.slot_works(), had_slot || reply == "ok", "look {at}");
                let left: &[&str] = if r.slot_works() {
                    &["wallet.conf"]
                } else {
                    &[]
                };
                assert_eq!(names(&r.keys()), left, "look {at}");
                assert_eq!(key(r, ENTRY_NEW), None, "look {at}");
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

/// The wallet was closed in the meantime, or its prompt is open when the stop comes: no other
/// prompt, so the staged entry waits for the next run.
#[test]
fn a_stop_beside_a_closed_wallet_asks_nothing() {
    let r = slot_rig("stop-closed");
    let reply = run_with(&r, AddKey, 250, || {
        assert!(key(&r, ENTRY_NEW).is_some(), "nothing staged yet");
        r.wallet().locked.set(true);
        r.fake.0.stop_at.set(Some(0));
    });
    assert_eq!(reply, Err(Fail::Stopped));
    assert!(r.slot_works() && key(&r, ENTRY_NEW).is_some());
    quiet(&r, 0);
    r.fake.0.stop_at.set(None);
    assert_eq!(r.say(AddKey), "ok");
    assert_eq!(r.wallet().names(), [ENTRY]);
}

/// 1.x test_a_stop_while_kwallet_query_waits_in_add_key.
#[test]
fn a_stop_while_the_wallet_asks() {
    for op in [AddKey, UnlockWallet, RemoveKey] {
        let r = slot_rig("stop-prompt");
        r.wallet().locked.set(true);
        r.wallet().prompt.set(Prompt::Waits);
        let reply = run_with(&r, op, 5000, || r.fake.0.stop_at.set(Some(0)));
        assert_eq!(reply, Err(Fail::Stopped), "{op:?}");
        assert!(elapsed(&r) < Duration::from_secs(10), "{op:?}");
        assert_eq!(r.wallet().prompts.get(), 1, "{op:?}");
        quiet(&r, 0);
        assert!(!r.mounted() && key(&r, ENTRY).is_some());
        assert_eq!(slot_file(&r).exists(), op != RemoveKey);
        // The wallet is open again: the next run finishes.
        r.fake.0.stop_at.set(None);
        r.wallet().prompt.set(Prompt::Opens);
        assert_eq!(r.say(op), "ok", "{op:?}");
        assert_eq!(r.slot_works(), op != RemoveKey);
    }
}

/// 1.x test_a_stop_while_the_commit_writes_the_entry_lets_it_finish, but not for ever.
#[test]
fn a_commit_that_never_ends_is_cut_off() {
    let r = slot_rig("commit-hangs");
    r.wallet().hangs.set(true);
    let reply = run_with(&r, AddKey, 5000, || r.fake.0.stop_at.set(Some(0)));
    assert_eq!(reply, Err(Fail::Stopped));
    let took = elapsed(&r);
    assert!(took >= Duration::from_secs(5) + FINISH && took < Duration::from_secs(20));
    assert!(r.slot_works());
    assert_eq!(names(&r.keys()), ["wallet.conf"]);
    // Without a stop it has the prompt's time.
    let r = slot_rig("commit-hangs");
    r.wallet().hangs.set(true);
    assert_eq!(r.say(AddKey), "wallet-failed");
    assert!(elapsed(&r) >= PROMPT && r.slot_works());
}

/// 1.x test_a_stop_during_the_overwrite_still_deletes_the_entry. Finished, or a second run
/// finishes it.
#[test]
fn a_stop_at_any_step_of_a_removal() {
    for locked in [false, true] {
        let finished = Cell::new(0);
        at_every_look(
            || {
                let r = slot_rig("stop-remove").with_staged();
                r.wallet().locked.set(locked);
                r
            },
            RemoveKey,
            |r, reply, at| {
                assert!(["ok", "stopped"].contains(&reply), "look {at}: {reply}");
                quiet(r, at);
                let empty = r.wallet().names().is_empty();
                assert_eq!(empty, reply == "ok", "look {at}");
                assert!(empty || locked || at < 2, "look {at}");
                finished.set(finished.get() + usize::from(empty));
                let looks = r.fake.0.looks.get();
                r.fake.0.stop_at.set(None);
                assert_eq!(r.say(RemoveKey), "ok", "look {at}");
                assert!(r.wallet().names().is_empty() && names(&r.keys()).is_empty());
                r.fake.0.looks.set(looks);
            },
        );
        assert!(finished.get() > 2);
    }
}

#[test]
fn a_stop_at_any_step_of_an_unlock_with_the_wallet() {
    for op in [UnlockWallet, AutoUnlock] {
        let undone = Cell::new(false);
        at_every_look(
            || slot_rig("stop-wallet"),
            op,
            |r, reply, at| {
                assert!(["ok", "stopped"].contains(&reply), "look {at}: {reply}");
                assert_eq!(r.mounted(), reply == "ok", "look {at}");
                assert!(r.slot_works());
                quiet(r, at);
                let unmounts = r.tools_run().contains(&"fusermount3".to_owned());
                undone.set(undone.get() || unmounts);
            },
        );
        assert!(undone.get(), "no stop after the mount came up");
    }
}

/// Once files go, destroy finishes: the entries too, without the overwrite.
#[test]
fn a_stop_at_any_step_of_destroy() {
    for locked in [false, true] {
        at_every_look(
            || {
                let r = slot_rig("stop-destroy").with_staged();
                r.wallet().locked.set(locked);
                r
            },
            Destroy,
            |r, reply, at| {
                assert!(["ok", "stopped"].contains(&reply), "look {at}: {reply}");
                let whole = r.cipher().join("abcdef").exists() && r.keys().exists();
                assert_eq!(whole, reply == "stopped", "look {at}");
                assert_eq!(r.wallet().names().is_empty(), !whole, "look {at}");
                assert_eq!(r.wallet().late_keys.get(), 0, "look {at}");
            },
        );
    }
}
