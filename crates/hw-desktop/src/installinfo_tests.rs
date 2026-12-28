//! 1.x tests/test_installinfo.py on the 2.0 places.
use super::*;
use crate::testkit::{env_of, scratch, write};
use std::os::unix::fs::{PermissionsExt, symlink};

struct Fx {
    root: PathBuf,
    places: Places,
}

fn fx(tag: &str) -> Fx {
    let root = scratch(tag);
    let p = |rel: &str| {
        let d = root.join(rel);
        std::fs::create_dir_all(&d).unwrap();
        d
    };
    let places = Places {
        program: Some(p("checkout/target/release").join(PROGRAM)),
        user_bin: vec![p("home/.local/bin")],
        system_bin: vec![p("usr/bin"), p("usr/local/bin")],
        user_lib: vec![p("home/.local/lib")],
        system_lib: vec![p("usr/lib"), p("usr/local/lib")],
        default_data: vec![p("usr/local/share"), p("usr/share")],
        os_release: vec![p("etc").join("os-release"), root.join("usr/lib/os-release")],
        os_release_roots: vec![root.join("etc"), root.join("usr/lib")],
        current_dir: Some(root.clone()),
    };
    Fx { root, places }
}

impl Fx {
    fn reply(&self, vars: &[(&str, &str)]) -> J {
        let home = self.root.join("home").display().to_string();
        let mut all = vec![("HOME", home.as_str())];
        all.extend_from_slice(vars);
        run(&env_of(&all), &self.places)
    }
    fn get(&self, key: &str) -> J {
        self.reply(&[]).get(key).unwrap().clone()
    }
    fn distro(&self) -> String {
        self.get("distro").as_str().unwrap().to_owned()
    }
    fn program(&self, bin: &str, mode: u32) {
        let f = self.root.join(bin).join(PROGRAM);
        write(&f, b"x");
        std::fs::set_permissions(&f, std::fs::Permissions::from_mode(mode)).unwrap();
    }
    fn plasmoid(&self, data: &str) {
        write(
            &self
                .root
                .join(data)
                .join("plasma/plasmoids")
                .join(PLUGIN_ID)
                .join("metadata.json"),
            b"{}",
        );
    }
    fn os(&self, rel: &str, text: &[u8]) {
        write(&self.root.join(rel), text);
    }
}

#[test]
fn the_reply_has_the_contract_keys_in_order_and_no_path() {
    let f = fx("ii-shape");
    let t = f.reply(&[]).text();
    assert_eq!(
        t,
        r#"{"ok":true,"install_info_version":1,"helper":"other","system_helper":false,"user_helper":false,"user_plasmoid":false,"system_plasmoid":false,"distro":"other"}"#
    );
}

#[test]
fn the_running_program_says_where_it_lives() {
    let mut f = fx("ii-place");
    for (dir, want) in [
        ("home/.local/bin", "user"),
        ("usr/bin", "system"),
        ("usr/local/bin", "system"),
        ("checkout/target/release", "other"),
    ] {
        f.places.program = Some(f.root.join(dir).join(PROGRAM));
        assert_eq!(f.get("helper"), J::str(want), "{dir}");
    }
    // Another name (a test build) in a system folder is not the installed helper.
    f.places.program = Some(f.root.join("usr/bin/hearthwire-x"));
    assert_eq!(f.get("helper"), J::str("other"));
    f.places.program = None;
    assert_eq!(f.get("helper"), J::str("other"));
}

/// Each copy is found in its own folder: the 2.0 program, and a 1.x package.
#[test]
fn each_copy_is_found_in_its_own_folder() {
    let find = |f: &Fx| (f.get("user_helper"), f.get("system_helper"));
    let (yes, no) = (J::Bool(true), J::Bool(false));
    let f = fx("ii-copy");
    f.program("home/.local/bin", 0o755);
    assert_eq!(find(&f), (yes.clone(), no.clone()));
    let f = fx("ii-copy2");
    f.program("usr/local/bin", 0o755);
    assert_eq!(find(&f), (no.clone(), yes.clone()));
    f.program("home/.local/bin", 0o644);
    assert_eq!(find(&f), (no.clone(), yes.clone()), "not executable");
    let f = fx("ii-copy3");
    f.os(
        "home/.local/lib/python3.14/site-packages/hearthwire/__init__.py",
        b"",
    );
    assert_eq!(find(&f), (yes.clone(), no.clone()));
    let f = fx("ii-copy4");
    f.os("usr/lib/python3/dist-packages/hearthwire/__init__.py", b"");
    assert_eq!(find(&f), (no.clone(), yes));
    // A leftover folder without __init__.py is no copy.
    let f = fx("ii-copy5");
    f.os("usr/lib/python3/dist-packages/hearthwire/x.pyc", b"");
    assert_eq!(find(&f), (no.clone(), no));
}

/// Relative entries and the working folder are never searched; a user folder that is also
/// listed as a system one counts as the user's only.
#[test]
fn odd_folders_are_left_out() {
    let mut f = fx("ii-odd");
    f.program("usr/bin", 0o755);
    f.places.current_dir = Some(f.root.join("usr/bin"));
    assert_eq!(f.get("system_helper"), J::Bool(false));
    let mut f = fx("ii-odd2");
    f.program("home/.local/bin", 0o755);
    f.places.system_bin.push(f.root.join("home/.local/bin"));
    f.places.system_bin.push(PathBuf::from("usr/bin"));
    assert_eq!(f.get("system_helper"), J::Bool(false));
    assert_eq!(f.get("user_helper"), J::Bool(true));
}

#[test]
fn the_plasmoid_locations() {
    let both = |j: &J| {
        (
            j.get("user_plasmoid").unwrap().as_bool().unwrap(),
            j.get("system_plasmoid").unwrap().as_bool().unwrap(),
        )
    };
    let f = fx("ii-pl");
    f.plasmoid("home/.local/share");
    assert_eq!(both(&f.reply(&[])), (true, false));
    // XDG_DATA_HOME replaces the default; a relative one is ignored.
    let other = f.root.join("other").display().to_string();
    assert_eq!(both(&f.reply(&[("XDG_DATA_HOME", &other)])), (false, false));
    assert_eq!(both(&f.reply(&[("XDG_DATA_HOME", "rel")])), (true, false));
    f.plasmoid("other");
    assert_eq!(both(&f.reply(&[("XDG_DATA_HOME", &other)])), (true, false));
    // XDG_DATA_DIRS replaces the defaults; relative entries are skipped; empty: defaults.
    f.plasmoid("usr/share");
    assert_eq!(both(&f.reply(&[])), (true, true));
    let dirs = format!("rel:{other}");
    assert_eq!(both(&f.reply(&[("XDG_DATA_DIRS", &dirs)])), (true, true));
    let empty = f.root.join("empty").display().to_string();
    assert_eq!(both(&f.reply(&[("XDG_DATA_DIRS", &empty)])), (true, false));
    assert_eq!(both(&f.reply(&[("XDG_DATA_DIRS", "")])), (true, true));
    assert_eq!(both(&f.reply(&[("XDG_DATA_DIRS", "rel")])), (true, true));
    // The data home listed in XDG_DATA_DIRS is not a system one.
    let same = f.root.join("home/.local/share").display().to_string();
    assert_eq!(both(&f.reply(&[("XDG_DATA_DIRS", &same)])), (true, false));
    // Without a usable home there is no user widget.
    assert_eq!(both(&run(&env_of(&[]), &f.places)), (false, true));
}

/// metadata.json must be a regular file; a linked widget folder counts.
#[test]
fn metadata_must_be_a_file() {
    let f = fx("ii-meta");
    let at = f
        .root
        .join("home/.local/share/plasma/plasmoids")
        .join(PLUGIN_ID);
    std::fs::create_dir_all(at.join("metadata.json")).unwrap();
    assert_eq!(f.get("user_plasmoid"), J::Bool(false));
    std::fs::remove_dir_all(&at).unwrap();
    f.plasmoid("work");
    symlink(f.root.join("work/plasma/plasmoids").join(PLUGIN_ID), &at).unwrap();
    assert_eq!(f.get("user_plasmoid"), J::Bool(true));
}

#[test]
fn the_distribution_map() {
    let f = fx("ii-distro");
    assert_eq!(f.distro(), "other", "missing");
    for (text, want) in [
        ("ID=arch\n", "arch"),
        ("ID=cachyos\nID_LIKE=arch\n", "arch"),
        ("ID=\"manjaro\"\nID_LIKE=\"arch\"\n", "arch"),
        ("ID=endeavouros\n", "arch"),
        ("ID=garuda\nID_LIKE=arch\n", "arch"),
        ("ID=biglinux\nID_LIKE='manjaro arch'\n", "arch"),
        ("ID=fedora\n", "fedora"),
        ("ID=nobara\nID_LIKE=\"rhel centos fedora\"\n", "fedora"),
        ("ID=debian\n", "debian"),
        ("ID=ubuntu\nID_LIKE=debian\n", "debian"),
        ("ID=kubuntu\n", "debian"),
        ("ID=neon\nID_LIKE=\"ubuntu debian\"\n", "debian"),
        ("ID=pop\nID_LIKE=\"ubuntu debian\"\n", "debian"),
        ("ID=linuxmint\nID_LIKE=ubuntu\n", "debian"),
        (
            "ID=\"opensuse-tumbleweed\"\nID_LIKE=\"opensuse suse\"\n",
            "other",
        ),
        ("ID=gentoo\n", "other"),
        ("ID_LIKE=debian\n", "debian"),
        ("NAME=Something\n", "other"),
        ("", "other"),
        ("ID=fedora\nID_LIKE=debian\n", "fedora"),
        ("ID=hybrid\nID_LIKE=\"suse fedora debian\"\n", "fedora"),
        ("ID=Arch\n", "other"),
        ("ID=\"arch linux\"\n", "other"),
        (
            "# a comment\n\nNAME=\"Arch Linux\"\nPRETTY_NAME=\"say \\\"hi\\\"\"\nID=debian\nID=arch\n",
            "arch",
        ),
        ("ID=ubuntu\r\nID_LIKE=debian\r\n", "debian"),
    ] {
        f.os("etc/os-release", text.as_bytes());
        assert_eq!(f.distro(), want, "{text:?}");
    }
    for bad in [
        &b"\x89PNG\r\n\x1a\n\x00\x00garbage"[..],
        b"ID=arch\n\xff\xfe\n",
        b"ID=arch\x00\n",
        b"ID=arch\nthis is not an assignment\n",
        b"ID=arch\nexport FOO=1\n",
        b"ID=arch\nNAME=\"unterminated\n",
        b"ID=arch\nNAME='mixed\"\n",
        b"ID=arch\nNAME=\"a\"b\"\n",
        b"ID=arch\nNAME=\"ends with \\\"\n",
        b"ID=arch\nNAME=two words\n",
        b"ID=arch\nNAME=$(reboot)\n",
        b"<html>ID=arch</html>\n",
    ] {
        f.os("etc/os-release", bad);
        assert_eq!(f.distro(), "other", "{bad:?}");
    }
}

#[test]
fn which_os_release_is_read() {
    let f = fx("ii-osr");
    let etc = f.root.join("etc/os-release");
    f.os("usr/lib/os-release", b"ID=fedora\n");
    assert_eq!(f.distro(), "fedora", "the fallback");
    // A dangling link falls back too; a link out of /etc and /usr/lib is refused.
    symlink(f.root.join("usr/lib/missing"), &etc).unwrap();
    assert_eq!(f.distro(), "fedora");
    std::fs::remove_file(&etc).unwrap();
    f.os("home/os-release", b"ID=arch\n");
    symlink(f.root.join("home/os-release"), &etc).unwrap();
    assert_eq!(f.distro(), "other");
    std::fs::remove_file(&etc).unwrap();
    f.os("usr/lib/real", b"ID=arch\n");
    symlink("../usr/lib/real", &etc).unwrap();
    assert_eq!(f.distro(), "arch", "the usual link");
    std::fs::remove_file(&etc).unwrap();
    // /etc wins, also when it is bad.
    f.os("etc/os-release", b"ID=debian\n");
    assert_eq!(f.distro(), "debian");
    f.os("etc/os-release", b"garbage line\n");
    assert_eq!(f.distro(), "other");
    // The size cap, exactly.
    let cap = usize::try_from(MAX_OS_RELEASE_BYTES).unwrap();
    let text = |n: usize| format!("ID=arch\n{}\n", "#".repeat(n - 9)).into_bytes();
    f.os("etc/os-release", &text(cap));
    assert_eq!(f.distro(), "arch");
    f.os("etc/os-release", &text(cap + 1));
    assert_eq!(f.distro(), "other");
    // A folder is never read (a FIFO: tests/special_files.rs).
    std::fs::remove_file(&etc).unwrap();
    std::fs::create_dir(&etc).unwrap();
    assert_eq!(f.distro(), "other");
}
