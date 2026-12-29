//! A site's saved folder that is far bigger than usual must not keep `remove-site` from
//! deleting it: a page decides how much it stores (038 audit L1). In its own binary, run
//! again with few file descriptors, the usual soft limit being 1024.

use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use hw_core::storage::Owner;
use hw_desktop::base::{Env, Linux};
use hw_desktop::vaultmount::Places;
use hw_desktop::webdata::{self, Container, Operation, Site};

const ROLE: &str = "HW_TEST_BIG_SITE";
const FEW: usize = 64;

fn chmod(p: &Path, mode: u32) {
    fs::set_permissions(p, fs::Permissions::from_mode(mode)).unwrap();
}

/// (home, env, places, the site's folder) with an unlocked folder, as `Rig` of the crate's
/// own tests has it.
fn unlocked() -> (PathBuf, Env, Places, PathBuf) {
    let root = std::env::temp_dir().join(format!("hw-big-site-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let mount = root.join("run/hearthwire/vault");
    let site = mount.join("web/applet-1-g0/site-claude");
    fs::create_dir_all(&site).unwrap();
    fs::create_dir(root.join("proc")).unwrap();
    for d in site.ancestors().take_while(|d| *d != root) {
        chmod(d, 0o700);
    }
    let vars = [
        ("HOME", root.clone()),
        ("XDG_DATA_HOME", root.join("data")),
        ("XDG_RUNTIME_DIR", root.join("run")),
    ]
    .map(|(k, v)| (OsString::from(k), v.into_os_string()));
    let env = Env::new(vars, Owner::current());
    let mut places = Places::real(env.owner);
    places.mountinfo = root.join("mountinfo");
    places.proc = root.join("proc");
    places.other_device = |_, _| true;
    let (at, uid) = (mount.display(), env.owner.0);
    let from = root.join("data/hearthwire/vault");
    let line = format!(
        "901 30 0:99 / {at} rw,nosuid,nodev shared:1 - fuse.gocryptfs {} rw,user_id={uid},group_id={uid}\n",
        from.display()
    );
    fs::write(&places.mountinfo, line).unwrap();
    (root, env, places, site)
}

/// More folders side by side than file descriptors: all are looked into and deleted.
#[test]
fn many_folders_need_few_descriptors() {
    if std::env::var_os(ROLE).is_none() {
        let limited =
            format!("ulimit -n {FEW}; exec \"$0\" --exact many_folders_need_few_descriptors");
        let role = Command::new("sh")
            .args(["-c", &limited])
            .arg(std::env::current_exe().unwrap())
            .env(ROLE, "1")
            .output()
            .unwrap();
        assert!(
            role.status.success(),
            "{}",
            String::from_utf8_lossy(&role.stdout)
        );
        return;
    }
    let (root, env, places, site) = unlocked();
    for i in 0..4 * FEW {
        fs::create_dir(site.join(format!("d{i}"))).unwrap();
        fs::write(site.join(format!("d{i}/LOCK")), b"").unwrap();
    }
    let container = Container {
        applet: 1,
        generation: 0,
    };
    let clear = || {
        let op = Operation::RemoveSite(container, Site::parse("claude").unwrap());
        webdata::run(&op, &env, &places, &Linux::default())
            .unwrap()
            .text()
    };
    // The last folder of the listing has a lock that is held: nothing is deleted.
    let last = fs::read_dir(&site).unwrap().last().unwrap().unwrap().path();
    let lock = fs::File::open(last.join("LOCK")).unwrap();
    lock.lock().unwrap();
    assert_eq!(clear(), r#"{"ok":false,"error":"busy"}"#);
    assert_eq!(fs::read_dir(&site).unwrap().count(), 4 * FEW);
    drop(lock);
    assert_eq!(clear(), r#"{"ok":true}"#);
    assert!(!site.exists());
    fs::remove_dir_all(&root).unwrap();
}
