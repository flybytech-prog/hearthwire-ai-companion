//! What `--prompts` does still works in a process that is not dumpable (its /proc/self is
//! then root's): the mount table is read, and the text box starts and its answer is filed.
//! In its own binary: the state is the whole process's, and the text box is a real program.

use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use hw_core::storage::Owner;
use hw_core::tool;
use hw_desktop::base::{Env, Linux};
use hw_desktop::mountinfo::{self, MOUNTINFO};
use hw_desktop::prompts::{self, Desk, Kind, Operation};
use hw_desktop::vaultmount::Places;

fn chmod(p: &Path, mode: u32) {
    fs::set_permissions(p, fs::Permissions::from_mode(mode)).unwrap();
}

/// (home, env, places) with an unlocked folder, as `Rig` of the crate's own tests has it.
fn unlocked() -> (PathBuf, Env, Places) {
    let root = std::env::temp_dir().join(format!("hw-not-dumpable-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let mount = root.join("run/hearthwire/vault");
    fs::create_dir_all(&mount).unwrap();
    fs::create_dir_all(root.join("bin")).unwrap();
    for d in ["run", "run/hearthwire", "run/hearthwire/vault"] {
        chmod(&root.join(d), 0o700);
    }
    let vars = [
        ("HOME", root.clone()),
        ("XDG_DATA_HOME", root.join("data")),
        ("XDG_RUNTIME_DIR", root.join("run")),
        ("PATH", root.join("bin")),
    ]
    .map(|(k, v)| (OsString::from(k), v.into_os_string()));
    let env = Env::new(vars, Owner::current());
    let mut places = Places::real(env.owner);
    places.mountinfo = root.join("mountinfo");
    places.other_device = |_, _| true;
    let (at, uid) = (mount.display(), env.owner.0);
    let from = root.join("data/hearthwire/vault");
    let line = format!(
        "901 30 0:99 / {at} rw,nosuid,nodev shared:1 - fuse.gocryptfs {} rw,user_id={uid},group_id={uid}\n",
        from.display()
    );
    fs::write(&places.mountinfo, line).unwrap();
    (root, env, places)
}

#[test]
fn a_prompt_is_typed_and_filed() {
    // The order of the helper.
    tool::not_dumpable().unwrap();
    tool::hold_stop_signals().unwrap();
    let real = mountinfo::read(Path::new(MOUNTINFO)).expect("the mount table is readable");
    assert!(real.iter().any(|m| m.point == b"/"));

    let (root, env, places) = unlocked();
    let kdialog = root.join("bin/kdialog");
    fs::write(&kdialog, "#!/bin/sh\necho 'Be brief.'\n").unwrap();
    chmod(&kdialog, 0o755);
    let sys = Linux::default();
    let go = |op: &Operation| {
        let desk = Desk {
            env: &env,
            places: &places,
            sys: &sys,
            lstat: &hw_desktop::frontend::real_lstat,
        };
        prompts::run(op, desk).unwrap().text()
    };
    assert_eq!(go(&Operation::Add(Kind::Prompt)), r#"{"ok":true,"id":1}"#);
    let list = go(&Operation::List);
    assert!(list.contains(r#""text":"Be brief.""#), "{list}");
    fs::remove_dir_all(&root).unwrap();
}
