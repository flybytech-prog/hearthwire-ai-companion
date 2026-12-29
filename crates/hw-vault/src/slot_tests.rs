//! The files of a slot: 1.x tests/test_walletkey.py and the commit's rollback.

use std::cell::Cell;

use hw_desktop::vaultmount::WALLET_SLOT;

use super::*;
use crate::testkit::{Rig, chmod, mode, names, write};

thread_local! {
    /// Deletes this file between the two renames of a swap.
    static CUT: Cell<Option<&'static str>> = const { Cell::new(None) };
}

pub fn between(keys: &PrivateDir) {
    if let Some(name) = CUT.take() {
        keys.unlink_at(name).unwrap();
    }
}

fn open(r: &Rig) -> Slot {
    let slot = Slot::open(&r.env, &r.root.join("data"), WALLET_SLOT, true);
    slot.unwrap().unwrap()
}

fn text(r: &Rig, name: &str) -> String {
    std::fs::read_to_string(r.keys().join(name)).unwrap_or_default()
}

fn keyed_copy(r: &Rig, had: bool) -> Slot {
    let slot = open(r);
    if had {
        write(&r.keys().join("wallet.conf"), "before");
    }
    write(&r.keys().join("wallet.conf.new"), "after");
    slot
}

#[test]
fn a_swap_keeps_the_old_slot_until_the_end() {
    for had in [true, false] {
        let r = Rig::new("swap");
        let slot = keyed_copy(&r, had);
        chmod(&r.keys().join("wallet.conf.new"), 0o600);
        let looked = Cell::new(false);
        let done = slot.swap_in(|| {
            assert_eq!(text(&r, "wallet.conf"), "after");
            assert_eq!(text(&r, "wallet.conf.old"), if had { "before" } else { "" });
            looked.set(true);
            Ok(())
        });
        assert_eq!(done, Ok(()));
        assert!(looked.get());
        assert_eq!(names(&r.keys()), ["wallet.conf"]);
        assert_eq!(mode(&r.keys().join("wallet.conf")), 0o400);
        assert_eq!(slot.is_ready(), Ok(true));
    }
}

/// Whatever fails, the old slot is back in its place, or there is none.
#[test]
fn a_failed_swap_is_taken_back() {
    for had in [true, false] {
        for fail in [Fail::Code("wallet-failed"), Fail::Stopped] {
            let r = Rig::new("swap-fails");
            let slot = keyed_copy(&r, had);
            assert_eq!(slot.swap_in(|| Err(fail)), Err(fail));
            let want: &[&str] = if had { &["wallet.conf"] } else { &[] };
            assert_eq!(names(&r.keys()), want);
            assert_eq!(text(&r, "wallet.conf"), if had { "before" } else { "" });
        }
    }
    // The first rename works, the second one does not.
    for had in [true, false] {
        let r = Rig::new("swap-second");
        let slot = keyed_copy(&r, had);
        CUT.set(Some("wallet.conf.new"));
        let done = slot.swap_in(|| panic!("the entry was written for a slot that is not there"));
        assert_eq!(done, Err(Fail::Code("wallet-write-failed")));
        assert_eq!(CUT.get(), None);
        let want: &[&str] = if had { &["wallet.conf"] } else { &[] };
        assert_eq!(names(&r.keys()), want);
        assert_eq!(text(&r, "wallet.conf"), if had { "before" } else { "" });
    }
    // The first one does not: folders with something in them are in both places.
    let r = Rig::new("swap-first");
    let slot = keyed_copy(&r, false);
    std::fs::create_dir_all(r.keys().join("wallet.conf/x")).unwrap();
    std::fs::create_dir_all(r.keys().join("wallet.conf.old/x")).unwrap();
    let asked = Cell::new(false);
    let done = slot.swap_in(|| {
        asked.set(true);
        Ok(())
    });
    assert_eq!(done, Err(Fail::Code("wallet-write-failed")));
    assert!(
        !asked.get(),
        "the entry was written for a slot that is not there"
    );
    assert!(r.keys().join("wallet.conf/x").exists());
}

/// Only a file of ours is a slot that `destroy` and `purge` go by.
#[test]
fn a_strangers_slot_file_is_no_slot_of_ours() {
    let r = Rig::new("strangers-slot");
    let keys = keyed_copy(&r, true).keys;
    assert!(holds(&keys, WALLET_SLOT));
    let other = hw_core::storage::Owner(keys.owner().0 + 1);
    assert!(!holds(&keys.expecting(other).unwrap(), WALLET_SLOT));
}

/// What is swapped in is a file of ours with something in it.
#[test]
fn an_odd_copy_is_not_swapped_in() {
    for kind in ["empty", "none", "link", "folder"] {
        let r = Rig::new("odd-copy");
        let slot = keyed_copy(&r, true);
        let new = r.keys().join("wallet.conf.new");
        std::fs::remove_file(&new).unwrap();
        match kind {
            "empty" => write(&new, ""),
            "folder" => std::fs::create_dir(&new).unwrap(),
            "link" => {
                write(&r.root.join("outside"), "x");
                std::os::unix::fs::symlink(r.root.join("outside"), &new).unwrap();
            }
            _ => {}
        }
        let done = slot.swap_in(|| panic!("swapped in"));
        assert_eq!(done, Err(Fail::Code("wallet-write-failed")), "{kind}");
        assert_eq!(text(&r, "wallet.conf"), "before");
    }
}

/// The copy: 0600, never over or through something that is there.
#[test]
fn staging_makes_a_new_private_file() {
    let r = Rig::new("stage").locked();
    let slot = open(&r);
    let data = r.root.join("data");
    assert_eq!(slot.stage(&r.env, &data), Ok(()));
    let new = r.keys().join("wallet.conf.new");
    assert_eq!(mode(&new), 0o600);
    assert_eq!(text(&r, "wallet.conf.new"), crate::testkit::OLD);
    let failed = Err(Fail::Code("wallet-write-failed"));
    assert_eq!(slot.stage(&r.env, &data), failed);
    std::fs::remove_file(&new).unwrap();
    std::os::unix::fs::symlink(r.root.join("nowhere"), &new).unwrap();
    assert_eq!(slot.stage(&r.env, &data), failed);
    assert!(!r.root.join("nowhere").exists());
    // The source: not through a link either.
    std::fs::remove_file(&new).unwrap();
    let conf = r.cipher().join("gocryptfs.conf");
    std::fs::rename(&conf, r.root.join("elsewhere")).unwrap();
    std::os::unix::fs::symlink(r.root.join("elsewhere"), &conf).unwrap();
    assert_eq!(slot.stage(&r.env, &data), Err(Fail::Code("symlink")));
    assert!(names(&r.keys()).is_empty());
}

/// Files and links of these names go; a folder is refused.
#[test]
fn only_files_are_removed() {
    let r = Rig::new("remove-names");
    let slot = open(&r);
    for name in [
        "wallet.conf",
        "wallet.conf.old",
        "wallet.conf.new.tmp",
        "note",
    ] {
        write(&r.keys().join(name), "x");
    }
    write(&r.root.join("outside"), "x");
    std::os::unix::fs::symlink(r.root.join("outside"), r.keys().join("wallet.conf.new")).unwrap();
    assert_eq!(slot.remove(), Ok(()));
    assert_eq!(names(&r.keys()), ["note"]);
    assert!(r.root.join("outside").exists());
    std::fs::create_dir(r.keys().join("wallet.conf")).unwrap();
    assert_eq!(slot.remove(), Err(Fail::Code("not-directory")));
}
