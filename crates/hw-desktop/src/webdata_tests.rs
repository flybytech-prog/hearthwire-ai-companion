//! 1.x tests/test_webdata.py. (A `LOCK` held with `fcntl`: hw-core tests/posix_lock.rs;
//! the argument rules: crate `hearthwire`.)

use std::fs::File;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

use super::*;
use crate::base::Fail;
use crate::testkit::{Fake, chmod, mode, tree, write};
use crate::vaultmount::tests::Rig;

const C: Container = Container {
    applet: 1,
    generation: 0,
};
const OK: &str = r#"{"ok":true}"#;

fn sites(list: &str) -> Vec<Site> {
    Site::parse_list(list).unwrap()
}

fn error(code: &str) -> String {
    format!(r#"{{"ok":false,"error":"{code}"}}"#)
}

impl Rig {
    fn go(&self, op: &Operation) -> String {
        run(op, &self.env, &self.places, &Fake::at(0))
            .unwrap()
            .text()
    }
    fn prepare(&self, list: &str) -> String {
        self.go(&Operation::Prepare(C, sites(list)))
    }
    fn prune(&self, list: &str) -> String {
        self.go(&Operation::Prune(C, sites(list)))
    }
    fn clear(&self, site: &str) -> String {
        self.go(&Operation::RemoveSite(C, Site::parse(site).unwrap()))
    }
    fn at(&self, name: &str) -> PathBuf {
        self.mount.join("web").join(name)
    }
    /// A container as it is after use: a cookie file in each site's folder.
    fn fill(&self, container: &str, sites: &[&str]) {
        for s in sites {
            write(
                &self.at(container).join(format!("site-{s}/Cookies")),
                s.as_bytes(),
            );
        }
    }
    fn names(&self, container: &str) -> Vec<String> {
        let mut out: Vec<String> = std::fs::read_dir(self.at(container))
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        out.sort();
        out
    }
    fn done(&self) {
        std::fs::remove_dir_all(&self.root).unwrap();
    }
}

#[test]
fn site_ids() {
    let builtins = "claude,chatgpt,grok,gemini,copilot,mscopilot,local";
    let added: Vec<String> = (0..200).map(|i| format!("user-{i:08x}")).collect();
    let all = format!("{builtins},{}", added.join(","));
    assert_eq!(sites(&all).len(), MAX_SITE_IDS);
    let too_many = format!("{all},user-ffffffff");
    for bad in [
        "ollama",
        "claude,ollama",
        "Claude",
        "claude,claude",
        "",
        ",",
        "claude,",
        ",claude",
        " claude",
        "claude ,chatgpt",
        "claude;chatgpt",
        "user-deadbee",
        "user-deadbeef0",
        "user-DEADBEEF",
        "user-deadbeeg",
        "site-claude",
        "../claude",
        "claude/x",
        "user-0000000a,user-0000000a",
        &too_many,
    ] {
        assert_eq!(Site::parse_list(bad), None, "{bad}");
    }
}

#[test]
fn prepare_makes_private_folders_inside_the_mount_only() {
    let r = Rig::new("prepare", &[]);
    assert_eq!(r.prepare("claude,user-0000000a"), OK);
    assert_eq!(
        r.names("applet-1-g0"),
        ["site-claude", "site-user-0000000a"]
    );
    for d in ["", "applet-1-g0", "applet-1-g0/site-claude"] {
        assert_eq!(mode(&r.at(d)), 0o700, "{d}");
        chmod(&r.at(d), 0o755);
    }
    // Again: modes reset, data kept.
    write(&r.at("applet-1-g0/site-claude/Cookies"), b"x");
    assert_eq!(r.prepare("claude"), OK);
    assert_eq!(mode(&r.at("applet-1-g0/site-claude")), 0o700);
    assert!(r.at("applet-1-g0/site-claude/Cookies").exists());
    assert_eq!(r.go(&Operation::Prepare(C, Vec::new())), OK);
    assert!(
        tree(&r.root.join("data")).is_empty(),
        "never outside the mount"
    );
    r.done();
}

#[test]
fn nothing_works_without_the_verified_mount() {
    let r = Rig::new("unmounted", &[]);
    r.fill("applet-1-g0", &["claude"]);
    r.mounts("");
    let claude = || Site::parse("claude").unwrap();
    for op in [
        Operation::Prepare(C, sites("claude")),
        Operation::Prune(C, sites("gemini")),
        Operation::RemoveSite(C, claude()),
        Operation::Remove {
            applet: 1,
            keep: None,
        },
    ] {
        assert_eq!(r.go(&op), error("not-verified"));
    }
    assert!(r.at("applet-1-g0/site-claude/Cookies").exists());
    r.done();
}

#[test]
fn the_applet_must_be_this_front_ends() {
    let gone = error("applet-not-found");
    let keep_none = |applet| Operation::Remove { applet, keep: None };
    let app_id = frontend::APP_APPLET_ID;
    let r = Rig::new("applet", &[]);
    r.fill("applet-1-g0", &["claude"]);
    assert_eq!(r.go(&keep_none(app_id)), gone);
    assert_eq!(r.go(&keep_none(1)), OK);
    r.done();
    let r = Rig::new("applet-app", &[(frontend::VARIABLE, "app")]);
    r.fill("applet-1-g0", &["claude"]);
    assert_eq!(r.go(&keep_none(1)), gone);
    assert_eq!(r.clear("claude"), gone);
    assert!(r.at("applet-1-g0").exists());
    assert_eq!(r.go(&keep_none(app_id)), OK);
    r.done();
}

#[test]
fn links_files_and_strangers_folders_are_refused() {
    let r = Rig::new("odd", &[]);
    std::fs::create_dir(r.root.join("outside")).unwrap();
    write(&r.root.join("outside/precious"), b"keep");
    let everything = |r: &Rig| {
        [
            r.prepare("claude"),
            r.prune("claude"),
            r.clear("claude"),
            r.go(&Operation::Remove {
                applet: 1,
                keep: None,
            }),
        ]
    };
    symlink(r.root.join("outside"), r.mount.join("web")).unwrap();
    assert_eq!(everything(&r), [const { "symlink" }; 4].map(error));
    std::fs::remove_file(r.mount.join("web")).unwrap();

    std::fs::create_dir(r.mount.join("web")).unwrap();
    symlink(r.root.join("outside"), r.at("applet-1-g0")).unwrap();
    let got = everything(&r); // The last one deletes the link itself.
    assert_eq!(got[..3], [const { "symlink" }; 3].map(error));
    assert_eq!(got[3], OK);
    assert!(!r.at("applet-1-g0").is_symlink());

    std::fs::create_dir(r.at("applet-1-g0")).unwrap();
    symlink(r.root.join("outside"), r.at("applet-1-g0/site-claude")).unwrap();
    assert_eq!(r.prepare("claude"), error("symlink"));
    std::fs::remove_file(r.at("applet-1-g0/site-claude")).unwrap();
    write(&r.at("applet-1-g0/site-claude"), b"");
    assert_eq!(r.prepare("claude"), error("not-directory"));
    assert_eq!(tree(&r.root.join("outside")), ["precious"]);

    // A stranger's folder is not deleted either.
    let mount = PrivateDir::open(&r.mount, &[], Access::Read, r.env.owner);
    let theirs = mount.unwrap().unwrap().expecting(Owner(r.env.owner.0 + 1));
    let refused = Err(Fail::Code("not-owned"));
    assert_eq!(remove(&theirs.unwrap(), 1, None), refused);
    r.done();
}

#[test]
fn remove_takes_only_this_widgets_other_generations() {
    let r = Rig::new("remove", &[]);
    let others = [
        "applet-1-g",
        "applet-1-g01",
        "applet-1-g1x",
        "applet-10-g1",
        "applet-2-g1",
        "xapplet-1-g1",
    ];
    for c in ["applet-1-g0", "applet-1-g1", "applet-1-g12"] {
        r.fill(c, &["claude"]);
    }
    for c in others {
        r.fill(c, &["claude"]);
    }
    let op = |keep| Operation::Remove { applet: 1, keep };
    assert_eq!(r.go(&op(Some(1))), OK);
    let mut want: Vec<&str> = others.to_vec();
    want.push("applet-1-g1");
    want.sort_unstable();
    assert_eq!(r.names(""), want);
    assert_eq!(r.go(&op(None)), OK);
    assert!(!r.at("applet-1-g1").exists());
    assert_eq!(r.names("").len(), others.len());
    r.done();
}

#[test]
fn missing_folders_are_success_and_nothing_is_made() {
    let r = Rig::new("missing", &[]);
    assert_eq!(r.prune("claude"), OK);
    assert_eq!(r.clear("claude"), OK);
    assert!(tree(&r.mount).is_empty());
    r.done();
}

#[test]
fn prune_keeps_exactly_the_known_real_folders() {
    let r = Rig::new("prune", &[]);
    r.fill("applet-1-g0", &["claude", "gemini", "user-0000000a"]);
    r.fill("applet-1-g1", &["gemini"]);
    r.fill("applet-2-g0", &["gemini"]);
    std::fs::create_dir(r.root.join("outside")).unwrap();
    write(&r.root.join("outside/precious"), b"keep");
    symlink(r.root.join("outside"), r.at("applet-1-g0/site-grok")).unwrap();
    write(&r.at("applet-1-g0/site-local"), b"a file");
    assert_eq!(r.prune("claude,grok,local,user-0000000a"), OK);
    assert_eq!(
        r.names("applet-1-g0"),
        ["site-claude", "site-user-0000000a"]
    );
    assert!(r.at("applet-1-g0/site-claude/Cookies").exists());
    assert!(r.at("applet-1-g1/site-gemini").exists() && r.at("applet-2-g0/site-gemini").exists());
    assert!(r.root.join("outside/precious").exists());
    r.done();
}

/// 1.x REV-M1: whatever an older version left at the container's root means that every
/// site starts signed out.
#[test]
fn a_downgrades_leftovers_empty_the_container() {
    for leftover in [
        "Cookies",
        "Local Storage",
        "site-",
        "site-ollama",
        "site-Claude",
        "site-claude.bak",
        "site-user-DEADBEEF",
        "x",
    ] {
        let r = Rig::new("downgrade", &[]);
        for prepare in [false, true] {
            r.fill("applet-1-g0", &["claude", "gemini"]);
            write(&r.at("applet-1-g0").join(leftover).join("data"), b"1.0.1");
            if prepare {
                assert_eq!(r.prepare("claude"), OK);
                assert_eq!(tree(&r.at("applet-1-g0")), ["site-claude"], "{leftover}");
            } else {
                assert_eq!(r.prune("claude,gemini"), OK);
                assert!(r.names("applet-1-g0").is_empty(), "{leftover}");
            }
        }
        r.done();
    }
}

#[test]
fn a_failed_downgrade_clear_keeps_the_evidence() {
    // Site folders go first: with one that cannot go, the leftovers stay.
    let r = Rig::new("evidence", &[]);
    r.fill("applet-1-g0", &["claude", "gemini"]);
    write(&r.at("applet-1-g0/Cookies"), b"1.0.1");
    chmod(&r.at("applet-1-g0/site-gemini"), 0o500);
    assert_eq!(r.prune("claude"), error("os-error"));
    assert_eq!(r.names("applet-1-g0"), ["Cookies", "site-gemini"]);
    chmod(&r.at("applet-1-g0/site-gemini"), 0o700);
    assert_eq!(r.prune("claude"), OK);
    assert!(r.names("applet-1-g0").is_empty());
    r.done();
}

#[test]
fn remove_site_deletes_only_its_folder() {
    let r = Rig::new("site", &[]);
    r.fill("applet-1-g0", &["claude", "gemini"]);
    r.fill("applet-1-g1", &["claude"]);
    write(&r.root.join("outside/precious"), b"keep");
    symlink(r.root.join("outside"), r.at("applet-1-g0/site-grok")).unwrap();
    // Free locks, and files that only look like one, are no obstacle.
    let db = r.at("applet-1-g0/site-claude/IndexedDB/x.leveldb");
    for n in ["LOCK", "LOG", "LOCK.old"] {
        write(&db.join(n), b"");
    }
    assert_eq!(r.clear("claude"), OK);
    assert_eq!(r.clear("grok"), OK);
    assert_eq!(r.names("applet-1-g0"), ["site-gemini"]);
    assert!(r.at("applet-1-g1/site-claude/Cookies").exists());
    assert!(r.root.join("outside/precious").exists());
    r.done();
}

/// A fake `/proc/<pid>` with the four `uids`, fd links and mapped files.
fn process(r: &Rig, pid: &str, uids: &str, fds: &[&str], maps: &[&str]) -> PathBuf {
    let p = r.places.proc.join(pid);
    std::fs::create_dir_all(p.join("fd")).unwrap();
    let status = format!("Name:\tplasmashell\nUid:\t{uids}\nGid:\t0\t0\t0\t0\n");
    write(&p.join("status"), status.as_bytes());
    for (n, to) in fds.iter().enumerate() {
        symlink(to, p.join("fd").join(n.to_string())).unwrap();
    }
    let mut text = "00400000-00452000 r-xp 00000000 08:02 173521 /usr/bin/plasmashell\n\
        7f0000000000-7f0000021000 rw-p 00000000 00:00 0 \n\
        7ffd00000000-7ffd00021000 rw-p 00000000 00:00 0 [stack]\n"
        .to_owned();
    for m in maps {
        text += &format!("7f1000000000-7f1000001000 r--s 00000000 00:2a 4242          {m}\n");
    }
    write(&p.join("maps"), text.as_bytes());
    p
}

#[test]
fn an_open_or_mapped_file_makes_it_busy() {
    let r = Rig::new("busy", &[]);
    r.fill("applet-1-g0", &["claude"]);
    let uid = r.env.owner.0;
    let ours = format!("{uid}\t{uid}\t{uid}\t{uid}");
    let folder = r.at("applet-1-g0/site-claude").display().to_string();
    let inside = format!("{folder}/Index edDB/000003.log");
    let root_for_us = format!("{uid}\t0\t0\t0");
    let other = format!("{0}\t{0}\t{0}\t{0}", uid + 1);
    let three = format!("{uid}\t{uid}\t{uid}");
    let busy: [(&str, &[&str], &[&str]); 6] = [
        ("open file", &["/dev/null", "socket:[1]", &inside], &[]),
        ("open folder", &[&folder], &[]),
        ("open deleted file", &[&format!("{inside} (deleted)")], &[]),
        (
            "open deleted folder",
            &[&format!("{folder} (deleted)")],
            &[],
        ),
        ("mapped file", &[], &[&inside]),
        (
            "mapped deleted file",
            &[],
            &[&format!("{inside} (deleted)")],
        ),
    ];
    for (name, fds, maps) in busy {
        let p = process(&r, "4242", &ours, fds, maps);
        assert_eq!(r.clear("claude"), error("busy"), "{name}");
        assert!(r.at("applet-1-g0/site-claude/Cookies").exists());
        std::fs::remove_dir_all(&p).unwrap();
        // Another user's, root's for us, and an odd process do not count.
        for (whose, uids) in [
            ("another user's process", &*other),
            ("root's process for us", &root_for_us),
            ("three numbers only", &three),
            ("no number", "x"),
        ] {
            let p = process(&r, "4242", uids, fds, maps);
            let used = in_use(folder.as_ref(), &r.places.proc, r.env.owner);
            assert_eq!(used, Ok(false), "{name}: {whose}");
            std::fs::remove_dir_all(&p).unwrap();
        }
        let p = process(&r, "self", &ours, fds, maps);
        assert_eq!(
            in_use(folder.as_ref(), &r.places.proc, r.env.owner),
            Ok(false)
        );
        std::fs::remove_dir_all(&p).unwrap();
    }

    // Files elsewhere, siblings with the same start, a process that hides or vanished.
    process(
        &r,
        "1",
        &ours,
        &[&format!("{folder}2/x"), &format!("{folder}.bak"), "/tmp/x"],
        &[&format!("{folder}2/x")],
    );
    let hidden = process(&r, "2", &ours, &[&inside], &[&inside]);
    chmod(&hidden.join("fd"), 0);
    chmod(&hidden.join("maps"), 0);
    std::fs::create_dir(r.places.proc.join("3")).unwrap();
    assert_eq!(r.clear("claude"), OK);
    assert!(!r.at("applet-1-g0/site-claude").exists());
    // Gone: success without a look at /proc.
    chmod(&hidden.join("fd"), 0o700);
    std::fs::remove_dir_all(&r.places.proc).unwrap();
    assert_eq!(r.clear("claude"), OK);
    r.fill("applet-1-g0", &["claude"]);
    assert_eq!(r.clear("claude"), error("os-error"));
    assert!(r.at("applet-1-g0/site-claude/Cookies").exists());
    r.done();
}

/// `/proc` cannot say the path of a file that lies this deep. The process here is this one.
#[test]
fn an_open_file_with_a_very_long_path_makes_it_busy() {
    let r = Rig::new("long-path", &[]);
    r.fill("applet-1-g0", &["claude"]);
    let site = r.at("applet-1-g0/site-claude");
    symlink("/proc/self", r.places.proc.join("7")).unwrap();
    let used = |folder: &Path| in_use(folder, &r.places.proc, r.env.owner);
    let mut dir = PrivateDir::open(&site, &[], Access::Read, r.env.owner);
    for _ in 0..17 {
        let above = dir.unwrap().unwrap();
        dir = above.child(&"d".repeat(250), Access::Write);
    }
    let deep = dir.unwrap().unwrap();
    assert_eq!(used(&site), Ok(true), "the folder itself is open");
    drop(deep.create_at("Cookies", b"", 0o600));
    let file = deep.open_at("Cookies", dirops::How::Read).unwrap();
    drop(deep);
    assert_eq!(used(&site), Ok(true));
    assert_eq!(r.clear("claude"), error("busy"));
    // A folder on another device cannot hold it; one that cannot be looked at may.
    assert_eq!(used("/proc/sys".as_ref()), Ok(false));
    assert_eq!(used(&site.join("gone")), Ok(true));
    drop(file);
    assert_eq!(used(&site), Ok(false));
    assert_eq!(used(&site.join("gone")), Ok(false));
    assert_eq!(r.clear("claude"), OK);
    r.done();
}

/// A file whose device cannot be read may be in the folder; every other error is a file that
/// is gone or hidden.
#[test]
fn where_a_file_without_a_path_may_be() {
    let here = std::env::temp_dir();
    let device = dirops::stat(&here).unwrap().dev;
    assert!(may_be_on(&here, Some(device)) && may_be_on(&here, None));
    assert!(!may_be_on(&here, Some(device + 1)));
    assert!(may_be_on(&here.join("not-there"), Some(device)));
}

#[test]
fn a_held_or_odd_database_lock_makes_it_busy() {
    let r = Rig::new("leveldb", &[]);
    let site = r.at("applet-1-g0/site-claude");
    let lock = site.join("a/b/c/LOCK");
    let busy = error("busy");
    write(&lock, b"");
    let held = File::open(&lock).unwrap();
    held.lock().unwrap();
    assert_eq!(r.clear("claude"), busy);
    assert!(lock.exists());
    held.unlock().unwrap();

    chmod(&lock, 0o400); // It cannot be probed.
    assert_eq!(r.clear("claude"), busy);
    std::fs::remove_file(&lock).unwrap();
    let outside = r.root.join("outside");
    write(&outside, b"");
    symlink(&outside, &lock).unwrap(); // The lock would be on its target.
    assert_eq!(r.clear("claude"), busy);
    std::fs::remove_file(&lock).unwrap();
    std::fs::create_dir(&lock).unwrap();
    assert_eq!(r.clear("claude"), busy);
    std::fs::remove_dir(&lock).unwrap();
    chmod(lock.parent().unwrap(), 0); // It cannot be read.
    assert_eq!(r.clear("claude"), busy);
    chmod(lock.parent().unwrap(), 0o700);

    // A link to a folder is never walked into.
    write(&r.root.join("elsewhere/LOCK"), b"");
    let other = File::open(r.root.join("elsewhere/LOCK")).unwrap();
    other.lock().unwrap();
    symlink(r.root.join("elsewhere"), site.join("link")).unwrap();
    assert_eq!(r.clear("claude"), OK);
    assert!(r.root.join("elsewhere/LOCK").exists());
    r.done();
}

/// At a limit the answer is a refusal, never "free"; a held lock within them is found
/// wherever it is.
#[test]
fn the_lock_walk_is_bounded() {
    let r = Rig::new("walk", &[]);
    let site = r.at("applet-1-g0/site-claude");
    for i in 0..20 {
        write(&site.join(format!("d{i}/x/LOCK")), b"");
    }
    const ALL: usize = 20 * 3;
    let walk = |depth, entries, sys: &Fake<'_>| {
        let d = PrivateDir::open(&site, &[], Access::Read, r.env.owner);
        let time = Duration::from_secs(5);
        let limits = Limits {
            depth,
            entries,
            time,
        };
        locks_held(d.unwrap().unwrap(), &limits, sys)
    };
    let still = Fake::at(0);
    assert_eq!(walk(2, ALL, &still), Ok(false));
    assert_eq!(walk(2, ALL - 1, &still), Err(OS_ERROR));
    assert_eq!(walk(1, ALL, &still), Err(OS_ERROR));
    // A slow folder: one look at the clock when it starts, one for each entry.
    let slow = |step: u64| Fake::at(0).watched(move |f| f.pass(Duration::from_millis(step)));
    assert_eq!(walk(2, ALL, &slow(5000 / ALL as u64)), Ok(false));
    assert_eq!(walk(2, ALL, &slow(5000 / ALL as u64 + 1)), Err(OS_ERROR));
    // The lock the walk comes to last.
    let last = std::fs::read_dir(&site).unwrap().last().unwrap().unwrap();
    let held = File::open(last.path().join("x/LOCK")).unwrap();
    held.lock().unwrap();
    assert_eq!(walk(2, ALL, &still), Ok(true));
    r.done();
}

/// As deep as `remove_tree` can delete; one deeper is refused before anything is deleted.
#[test]
fn a_deep_site_can_be_deleted() {
    let r = Rig::new("deep", &[]);
    r.fill("applet-1-g0", &["claude"]);
    let site = r.at("applet-1-g0/site-claude");
    let deep: PathBuf = std::iter::repeat_n("d", dirops::MAX_TREE_DEPTH - 1).collect();
    std::fs::create_dir_all(site.join(&deep).join("d")).unwrap();
    assert_eq!(r.clear("claude"), error("os-error"));
    assert!(site.join("Cookies").exists());
    std::fs::remove_dir(site.join(&deep).join("d")).unwrap();
    // A lock at the very bottom still counts.
    let lock = site.join(&deep).join("LOCK");
    write(&lock, b"");
    let held = File::open(&lock).unwrap();
    held.lock().unwrap();
    assert_eq!(r.clear("claude"), error("busy"));
    drop(held);
    assert_eq!(r.clear("claude"), OK);
    assert!(!site.exists());
    r.done();
}

#[test]
fn a_container_that_is_not_the_mounts_own_is_left_alone() {
    let r = Rig::new("swapped", &[]);
    r.fill("applet-1-g0", &["claude"]);
    r.fill("applet-1-g1", &["claude"]);
    let vault = vaultmount::verified(&r.env, &r.places, &Fake::at(0)).unwrap();
    let dir = container(&vault.root, C).unwrap().unwrap();
    let swapped = Container { generation: 1, ..C };
    let site = Site::parse("claude").unwrap();
    let got = remove_site(&vault, swapped, &dir, &site, &r.places, &Fake::at(0));
    assert_eq!(got, Err(OS_ERROR));
    assert!(r.at("applet-1-g0/site-claude/Cookies").exists());
    drop((vault, dir));
    r.done();
}
