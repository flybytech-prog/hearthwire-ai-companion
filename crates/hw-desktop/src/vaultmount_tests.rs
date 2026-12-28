//! 1.x tests/test_vault.py (the mount check) and tests/test_webdata.py (purge).

use std::os::unix::fs::symlink;

use super::*;
use crate::testkit::{Fake, chmod, home_env, mode, scratch, tree, write};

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

    fn purge(&self) -> String {
        match purge(&self.env, &self.places, &Fake::at(0)) {
            Ok(j) => j.text(),
            Err(Fail::Code(c)) => c.to_owned(),
            Err(Fail::Stopped) => "stopped".to_owned(),
        }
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
    for (from, to) in [
        ("fuse.gocryptfs", "fuse.other"),
        ("data/hearthwire/vault", "data/other/vault"),
        (&format!("user_id={uid},"), &*other_uid),
        (&format!("user_id={uid},"), ""),
        ("rw,user_id", "rw,allow_other,user_id"),
        ("rw,user_id", "rw,allow_root,user_id"),
        ("rw,nosuid", "rw,allow_other"),
        ("run/hearthwire/vault", "run/hearthwire/vault2"),
    ] {
        assert!(line.contains(from), "{from}");
        r.mounts(&line.replacen(from, to, 1));
        assert_eq!(r.check(), NOT_VERIFIED, "{from} -> {to}");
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
    assert_eq!(r.purge(), "busy");
    drop(v);
    assert!(r.check().is_ok());

    std::fs::remove_file(&lock).unwrap();
    symlink(r.root.join("precious"), &lock).unwrap();
    assert_eq!(r.check(), Err(Fail::Code("symlink")));
    assert!(!r.root.join("precious").exists());
    std::fs::remove_dir_all(&r.root).unwrap();
}

/// The ciphertext, as gocryptfs leaves it, and nothing mounted.
fn locked(tag: &str, more: &[(&str, &str)]) -> Rig {
    let r = Rig::new(tag, more);
    r.mounts("");
    write(&r.cipher().join("gocryptfs.conf"), b"{}");
    write(&r.cipher().join("abcdef"), b"x");
    r
}

const VAULT_REMOVED: &str = r#"{"ok":true,"removed":["vault"]}"#;

#[test]
fn purge_deletes_the_encrypted_folder_only() {
    let r = locked("purge", &[]);
    let app = r.root.join("data/hearthwire");
    write(&r.root.join("outside/precious"), b"keep");
    symlink(r.root.join("outside"), r.cipher().join("link")).unwrap();
    write(&app.join("vault-keys/recovery.conf"), b"x");
    write(&app.join("web/old"), b"unknown: left alone");
    let want = r#"{"ok":true,"removed":["vault","vault-keys"]}"#;
    assert_eq!(r.purge(), want);
    assert_eq!(tree(&app), ["web", "web/old"]);
    assert!(r.root.join("outside/precious").exists());

    // An empty app folder goes too; then there is nothing left to name.
    std::fs::remove_dir_all(app.join("web")).unwrap();
    assert_eq!(r.purge(), r#"{"ok":true,"removed":[]}"#);
    assert!(!app.exists());
    assert_eq!(r.purge(), r#"{"ok":true,"removed":[]}"#);
    std::fs::remove_dir_all(&r.root).unwrap();
}

#[test]
fn purge_refuses_while_anything_is_mounted() {
    let mut r = locked("purge-mounted", &[]);
    let elsewhere = r
        .line()
        .replace(r.mount.to_str().unwrap(), "/somewhere/else");
    let foreign = format!(
        "901 30 0:99 / {} rw - fuse.other other rw\n",
        r.mount.display()
    );
    for text in [r.line(), elsewhere.clone(), foreign] {
        r.mounts(&text);
        assert_eq!(r.purge(), "not-locked", "{text}");
        assert!(r.cipher().join("abcdef").exists());
    }
    // Without a runtime folder in the environment: systemd's default, and the source.
    let run = r.root.join("run");
    r.env = home_env(&r.root, &[]);
    r.mounts(&elsewhere);
    assert_eq!(r.purge(), "not-locked");
    r.places.default_runtime = run;
    r.mounts(&format!(
        "1 1 0:9 / {} rw - tmpfs x rw\n",
        r.mount.display()
    ));
    assert_eq!(r.purge(), "not-locked");
    std::fs::remove_file(&r.places.mountinfo).unwrap();
    assert_eq!(r.purge(), "os-error");
    r.mounts("");
    assert_eq!(r.purge(), VAULT_REMOVED);
    std::fs::remove_dir_all(&r.root).unwrap();
}

#[test]
fn purge_deletes_nothing_when_something_odd_is_in_the_way() {
    let r = locked("purge-odd", &[]);
    let app = r.root.join("data/hearthwire");
    std::fs::create_dir(r.root.join("elsewhere")).unwrap();
    symlink(r.root.join("elsewhere"), app.join("vault-keys")).unwrap();
    assert_eq!(r.purge(), "symlink");
    std::fs::remove_file(app.join("vault-keys")).unwrap();
    write(&app.join("vault-keys"), b"a file");
    assert_eq!(r.purge(), "not-directory");
    assert!(r.cipher().join("abcdef").exists());
    std::fs::remove_file(app.join("vault-keys")).unwrap();

    std::fs::create_dir(r.root.join("data").join(base::FORMER_NAME)).unwrap();
    assert_eq!(r.purge(), "legacy-data");
    std::fs::remove_dir(r.root.join("data").join(base::FORMER_NAME)).unwrap();
    std::fs::rename(&app, r.root.join("moved")).unwrap();
    symlink(r.root.join("moved"), &app).unwrap();
    assert_eq!(r.purge(), "symlink");
    assert!(r.root.join("moved/vault/abcdef").exists());
    std::fs::remove_dir_all(&r.root).unwrap();
}

/// 2.0 cannot remove the wallet entry yet (039), so it says that the entry may remain.
#[test]
fn purge_never_claims_the_wallet_entry_is_gone() {
    for slot in WALLET_SLOT {
        let r = locked("purge-wallet", &[]);
        write(&r.root.join("data/hearthwire/vault-keys").join(slot), b"x");
        assert_eq!(r.purge(), "wallet-failed");
        assert!(!r.root.join("data/hearthwire").exists());
        std::fs::remove_dir_all(&r.root).unwrap();
    }
    // App mode: the entry is the widget's, and the reply does not name it.
    let r = locked("purge-app", &[(frontend::VARIABLE, "app")]);
    write(&r.root.join("data/hearthwire/vault-keys/wallet.conf"), b"x");
    assert_eq!(r.purge(), r#"{"ok":true,"removed":["vault","vault-keys"]}"#);
    std::fs::remove_dir_all(&r.root).unwrap();
}
