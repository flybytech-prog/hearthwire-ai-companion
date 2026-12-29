//! 1.x tests/test_secretkey.py: how gnome-keyring keeps its default keyring.

use std::ffi::OsString;
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

use hw_core::storage::Owner;

use super::*;
use crate::testkeyring::{ENCRYPTED, PLAIN};
use crate::testkit::{scratch, write};

struct Home(PathBuf);

impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn plain(name: &str) -> Storage {
    Storage::Plain(name.to_owned())
}

impl Home {
    /// Omarchy's: `Default_keyring`, plain.
    fn new() -> Self {
        let h = Self(scratch("keyring-file"));
        write(&h.file("default"), "Default_keyring\n");
        h.head("Default_keyring", PLAIN);
        h
    }
    fn file(&self, name: &str) -> PathBuf {
        self.0.join("keyrings").join(name)
    }
    fn head(&self, name: &str, head: &[u8]) {
        std::fs::write(self.file(&format!("{name}.keyring")), head).unwrap();
    }
    fn storage(&self) -> Storage {
        with(&[("XDG_DATA_HOME", &self.0)], Owner::current())
    }
}

fn with(vars: &[(&str, &Path)], owner: Owner) -> Storage {
    let vars = vars.iter();
    let vars = vars.map(|(k, v)| (OsString::from(k), v.as_os_str().to_owned()));
    storage(&Env::new(vars.collect::<Vec<_>>(), owner))
}

/// 1.x test_plain_and_encrypted_keyrings.
#[test]
fn a_plain_and_an_encrypted_keyring() {
    let h = Home::new();
    assert_eq!(h.storage(), plain("Default_keyring"));
    write(&h.file("default"), "login\n");
    h.head("login", ENCRYPTED);
    assert_eq!(h.storage(), Storage::Encrypted);
    // No such file: the one the daemon makes itself.
    std::fs::remove_file(h.file("default")).unwrap();
    assert_eq!(h.storage(), Storage::Encrypted);
    h.head("login", PLAIN);
    assert_eq!(h.storage(), plain("login"));
    std::fs::remove_file(h.file("login.keyring")).unwrap();
    assert_eq!(h.storage(), Storage::Unknown);
    write(&h.file("default"), "Default_keyring");
    assert_eq!(h.storage(), plain("Default_keyring"));
    let words = [plain("x"), Storage::Encrypted, Storage::Unknown].map(|s| s.word());
    assert_eq!(words, ["plain", "encrypted", "unknown"]);
}

/// 1.x test_the_base_is_xdg_data_home_or_local_share and
/// test_a_linked_base_is_allowed_but_a_linked_keyrings_folder_is_not.
#[test]
fn where_the_keyrings_are() {
    let h = Home::new();
    let me = Owner::current();
    let share = h.0.join("home/.local/share");
    std::fs::create_dir_all(&share).unwrap();
    std::fs::rename(h.0.join("keyrings"), share.join("keyrings")).unwrap();
    let home = h.0.join("home");
    assert_eq!(with(&[("HOME", &home)], me), plain("Default_keyring"));
    assert_eq!(h.storage(), Storage::Unknown);
    symlink(&share, h.0.join("link")).unwrap();
    let link = h.0.join("link");
    assert_eq!(
        with(&[("XDG_DATA_HOME", &link)], me),
        plain("Default_keyring")
    );
    symlink(share.join("keyrings"), h.0.join("keyrings")).unwrap();
    assert_eq!(h.storage(), Storage::Unknown);
    // Another user's.
    let other = Owner(me.0 + 1);
    assert_eq!(with(&[("HOME", &home)], other), Storage::Unknown);
}

/// 1.x test_other_headers_are_unknown.
#[test]
fn any_other_head_is_unknown() {
    let h = Home::new();
    for head in [
        &b""[..],
        b"[keyrin",
        b" [keyring]",
        b"GnomeKeyring",
        b"GnomeKeyring\n\r\0",
        b"GnomeKeyring\n\r\n\0",
        b"PK\x03\x04",
        &[0; 32],
    ] {
        h.head("Default_keyring", head);
        assert_eq!(h.storage(), Storage::Unknown, "{head:?}");
    }
}

/// 1.x test_bad_default_names_are_unknown and test_an_oversized_default_file_is_unknown.
#[test]
fn an_odd_name_of_the_default_keyring_is_unknown() {
    let h = Home::new();
    let long = "x".repeat(65);
    let big = format!("Default_keyring\n{}", "#".repeat(300));
    for name in [
        "",
        "\n",
        "\n\n",
        ".hidden",
        "-x",
        "..",
        "a/b",
        "../keyrings/Default_keyring",
        "a b",
        "Default_keyring\n\n",
        "Default_keyring\r\n",
        " Default_keyring",
        "\u{e9}",
        "a\0b",
        &long,
        &big,
    ] {
        if !name.contains(['/', '\0']) && name.len() < 100 {
            h.head(name.trim_end_matches('\n'), PLAIN);
        }
        std::fs::write(h.file("default"), name).unwrap();
        assert_eq!(h.storage(), Storage::Unknown, "{name:?}");
    }
    // A file that is there, in a folder below.
    std::fs::create_dir(h.file("sub")).unwrap();
    h.head("sub/x", PLAIN);
    std::fs::write(h.file("default"), "sub/x\n").unwrap();
    assert_eq!(h.storage(), Storage::Unknown);
    std::fs::write(h.file("default"), OsString::from_vec(vec![0xff]).into_vec()).unwrap();
    assert_eq!(h.storage(), Storage::Unknown);
    let longest = "x".repeat(64);
    h.head(&longest, PLAIN);
    std::fs::write(h.file("default"), format!("{longest}\n")).unwrap();
    assert_eq!(h.storage(), plain(&longest));
}

/// 1.x test_links_and_non_files_are_refused. A pipe in the way does not block.
#[test]
fn only_files_of_ours_are_looked_at() {
    for name in ["default", "Default_keyring.keyring"] {
        for kind in ["link", "pipe", "folder"] {
            let h = Home::new();
            let file = h.file(name);
            std::fs::rename(&file, h.0.join("elsewhere")).unwrap();
            match kind {
                "link" => symlink(h.0.join("elsewhere"), &file).unwrap(),
                "folder" => std::fs::create_dir(&file).unwrap(),
                _ => {
                    use rustix::fs::{CWD, FileType, Mode, mknodat};
                    mknodat(CWD, &file, FileType::Fifo, Mode::RUSR | Mode::WUSR, 0).unwrap();
                }
            }
            assert_eq!(h.storage(), Storage::Unknown, "{name}: {kind}");
        }
    }
    let h = Home::new();
    std::fs::remove_dir_all(h.0.join("keyrings")).unwrap();
    write(&h.0.join("keyrings"), "");
    assert_eq!(h.storage(), Storage::Unknown);
}
