//! 1.x tests/test_vault.py (the mount check).

use std::os::unix::fs::symlink;

use super::*;
use crate::testkit::{Fake, chmod, home_env, mode, scratch};

/// A home whose mountinfo says the encrypted folder is unlocked. The mount root is a plain
/// folder, so the device check is replaced (`checks_the_device` has the real one).
pub(crate) struct Rig {
    pub root: PathBuf,
    pub env: Env,
    pub places: Places,
    /// The unlocked folder.
    pub mount: PathBuf,
}

impl Rig {
    pub fn new(tag: &str, more: &[(&str, &str)]) -> Self {
        let root = scratch(&format!("vault-{tag}"));
        for d in ["run", "proc"] {
            std::fs::create_dir(root.join(d)).unwrap();
            chmod(&root.join(d), 0o700);
        }
        let run = root.join("run").display().to_string();
        let mut vars = vec![("XDG_RUNTIME_DIR", run.as_str())];
        vars.extend_from_slice(more);
        let env = home_env(&root, &vars);
        let mut places = Places::real(env.owner);
        places.mountinfo = root.join("mountinfo");
        places.default_runtime = root.join("no-default-runtime");
        places.proc = root.join("proc");
        places.other_device = |_, _| true;
        let mount = root.join("run/hearthwire/vault");
        std::fs::create_dir_all(&mount).unwrap();
        for d in [&mount, mount.parent().unwrap()] {
            chmod(d, 0o700);
        }
        let rig = Self {
            root,
            env,
            places,
            mount,
        };
        rig.mounts(&rig.line());
        rig
    }

    pub fn cipher(&self) -> PathBuf {
        self.root.join("data/hearthwire/vault")
    }

    /// The mountinfo line of our own mount.
    pub fn line(&self) -> String {
        let (at, from) = (self.mount.display(), self.cipher());
        let uid = self.env.owner.0;
        format!(
            "901 30 0:99 / {at} rw,nosuid,nodev shared:1 - fuse.gocryptfs {} rw,user_id={uid},group_id={uid}\n",
            from.display()
        )
    }

    pub fn mounts(&self, text: &str) {
        std::fs::write(&self.places.mountinfo, text).unwrap();
    }

    fn check(&self) -> Result<PathBuf, Fail> {
        verified(&self.env, &self.places, &Fake::at(0)).map(|v| v.path)
    }
}

const NOT_VERIFIED: Result<PathBuf, Fail> = Err(Fail::Code("not-verified"));

#[test]
fn only_our_own_mount_is_verified() {
    let r = Rig::new("verified", &[]);
    assert_eq!(r.check(), Ok(r.mount.clone()));
    let line = r.line();
    let uid = r.env.owner.0;
    let other_uid = format!("user_id={},", uid + 1);
    for (name, from, to) in [
        ("another file system", "fuse.gocryptfs", "fuse.other"),
        (
            "another source",
            "data/hearthwire/vault",
            "data/other/vault",
        ),
        (
            "another user's mount",
            &format!("user_id={uid},"),
            &*other_uid,
        ),
        ("no user", &format!("user_id={uid},"), ""),
        ("allow_other", "rw,user_id", "rw,allow_other,user_id"),
        ("allow_root", "rw,user_id", "rw,allow_root,user_id"),
        (
            "allow_other as a mount option",
            "rw,nosuid",
            "rw,allow_other",
        ),
        (
            "another mountpoint",
            "run/hearthwire/vault",
            "run/hearthwire/vault2",
        ),
    ] {
        assert!(line.contains(from), "{name}");
        r.mounts(&line.replacen(from, to, 1));
        assert_eq!(r.check(), NOT_VERIFIED, "{name}");
    }
    // The top-most mount counts, and it alone.
    let foreign = line.replace("fuse.gocryptfs", "tmpfs");
    r.mounts(&format!("{line}{foreign}"));
    assert_eq!(r.check(), NOT_VERIFIED);
    r.mounts(&format!("{foreign}{line}"));
    assert!(r.check().is_ok());
    r.mounts("");
    assert_eq!(r.check(), NOT_VERIFIED);
    std::fs::remove_file(&r.places.mountinfo).unwrap();
    assert_eq!(r.check(), Err(OS_ERROR));
    std::fs::remove_dir_all(&r.root).unwrap();
}

#[test]
fn checks_the_device_and_the_root_itself() {
    let mut r = Rig::new("device", &[]);
    r.places.other_device = Places::real(r.env.owner).other_device;
    assert_eq!(r.check(), NOT_VERIFIED); // A plain folder is on its parent's file system.
    r.places.other_device = |_, _| true;
    std::fs::rename(&r.mount, r.root.join("elsewhere")).unwrap();
    assert_eq!(r.check(), NOT_VERIFIED);
    symlink(r.root.join("elsewhere"), &r.mount).unwrap();
    assert_eq!(r.check(), NOT_VERIFIED);
    std::fs::remove_dir_all(&r.root).unwrap();
}

/// The first `create` runs before the data folder exists: its name must be the later one.
#[test]
fn links_are_resolved_before_the_folder_exists() {
    let r = Rig::new("real", &[]);
    symlink(r.root.join("data"), r.root.join("link")).unwrap();
    let link = r.root.join("link/new/deep").display().to_string();
    let env = home_env(
        &r.root,
        &[
            ("XDG_RUNTIME_DIR", r.root.join("run").to_str().unwrap()),
            ("XDG_DATA_HOME", &link),
        ],
    );
    let before = paths(&env).unwrap().cipher;
    assert_eq!(before, r.root.join("data/new/deep/hearthwire/vault"));
    std::fs::create_dir_all(&before).unwrap();
    assert_eq!(paths(&env).unwrap().cipher, before);
    std::fs::remove_dir_all(&r.root).unwrap();
}

/// A mount whose program is gone is told apart from anything else that is odd.
#[test]
fn a_dead_mount_is_dead() {
    let mut r = Rig::new("dead", &[]);
    let app = r.env.open(&r.root.join("run"), &["hearthwire"], false);
    let app = app.unwrap().unwrap();
    assert!(matches!(mount_root(&app, &r.places), Root::Ours(_)));
    r.places.open_root = |_| Err(io::Error::from_raw_os_error(107));
    assert!(matches!(mount_root(&app, &r.places), Root::Dead));
    assert_eq!(r.check(), NOT_VERIFIED);
    r.places.open_root = |_| Err(io::Error::from_raw_os_error(13));
    assert!(matches!(mount_root(&app, &r.places), Root::Odd));
    r.places = Places::real(r.env.owner);
    let other = app.expecting(Owner(r.env.owner.0 + 1)).unwrap();
    r.places.other_device = |_, _| true;
    assert!(matches!(mount_root(&other, &r.places), Root::Odd));
    std::fs::remove_dir_all(&r.root).unwrap();
}

#[test]
fn a_mountpoint_with_a_space_is_found() {
    let mut r = Rig::new("space", &[]);
    let spaced = r.root.join("run time");
    std::fs::rename(r.root.join("run"), &spaced).unwrap();
    let run = spaced.display().to_string();
    r.env = home_env(&r.root, &[("XDG_RUNTIME_DIR", &run)]);
    r.mount = spaced.join("hearthwire/vault");
    r.mounts(&r.line().replace("run time", "run\\040time"));
    assert_eq!(r.check(), Ok(r.mount.clone()));
    std::fs::remove_dir_all(&r.root).unwrap();
}

#[test]
fn the_runtime_folder_must_be_private() {
    let r = Rig::new("runtime", &[]);
    let missing = Err(Fail::Code("no-runtime-dir"));
    chmod(&r.root.join("run"), 0o755);
    assert_eq!(r.check(), missing);
    chmod(&r.root.join("run"), 0o700);
    symlink(r.root.join("run"), r.root.join("link")).unwrap();
    let link = r.root.join("link").display().to_string();
    for value in ["", "relative", "/nowhere/at/all", link.as_str()] {
        let env = home_env(&r.root, &[("XDG_RUNTIME_DIR", value)]);
        let got = verified(&env, &r.places, &Fake::at(0)).map(|v| v.path);
        assert_eq!(got, missing, "{value}");
    }
    std::fs::remove_dir_all(&r.root).unwrap();
}

#[test]
fn the_vault_lock_is_held_and_waited_for() {
    let r = Rig::new("lock", &[]);
    let v = verified(&r.env, &r.places, &Fake::at(0)).unwrap();
    let lock = r.root.join("run/hearthwire/vault.lock");
    assert_eq!(mode(&lock), 0o600);
    let sys = Fake::at(0);
    let r2 = verified(&r.env, &r.places, &sys).map(|v| v.path);
    assert_eq!(r2, Err(Fail::Code("busy")));
    assert_eq!(sys.slept.borrow().iter().sum::<Duration>(), LOCK.wait);
    // A stop signal ends the wait.
    let sys = Fake::at(0);
    sys.stop_at
        .set(Some(sys.mono.get() + Duration::from_secs(1)));
    let r3 = verified(&r.env, &r.places, &sys).map(|v| v.path);
    assert_eq!(r3, Err(Fail::Stopped));
    drop(v);
    assert!(r.check().is_ok());

    std::fs::remove_file(&lock).unwrap();
    symlink(r.root.join("precious"), &lock).unwrap();
    assert_eq!(r.check(), Err(Fail::Code("symlink")));
    assert!(!r.root.join("precious").exists());
    std::fs::remove_dir_all(&r.root).unwrap();
}

/// gocryptfs 2.6.1 writes its folder into the table with a `_` for every comma (N-e).
#[test]
fn a_mount_of_a_folder_with_a_comma_is_known() {
    let m = |source: &str| Mount {
        source: source.into(),
        ..mountinfo::parse(b"9 1 0:9 / /at rw - fuse.gocryptfs x rw\n").remove(0)
    };
    for (cipher, source, same) in [
        ("/a,b/c,d", "/a_b/c_d", true),
        ("/a,b/c,d", "/a,b/c,d", true),
        ("/a,b/c,d", "/a_b/c,d", false),
        ("/a_b", "/a,b", false),
        ("/a,b", "/a.b", false),
        ("/a,b", "/a_bc", false),
        ("/ab", "/ab", true),
        ("/a.b-c", "/a_b_c", false),
    ] {
        assert_eq!(is_of(&m(source), Path::new(cipher)), same, "{source}");
    }
    let other = Mount {
        kind: b"fuse.other".into(),
        ..m("/a_b")
    };
    assert!(is_from(&other, Path::new("/a,b")) && !is_of(&other, Path::new("/a,b")));
}
