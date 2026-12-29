//! 1.x tests/test_http_warned.py.
use super::*;
use crate::testkit::{Fake, as_stranger, chmod, home_env, mode, scratch, tree, write};
use std::os::unix::fs::{MetadataExt, symlink};
use std::path::PathBuf;
use std::time::Duration;

struct Fx {
    root: PathBuf,
    env: Env,
}

fn fx(tag: &str) -> Fx {
    let root = scratch(tag);
    let env = home_env(&root, &[]);
    Fx { root, env }
}

fn text(origins: &[&str]) -> String {
    format!(
        r#"{{"format":"hearthwire-http-warned","version":1,"origins":[{}]}}"#,
        origins
            .iter()
            .map(|o| format!("\"{o}\""))
            .collect::<Vec<_>>()
            .join(",")
    )
}

impl Fx {
    fn dir(&self) -> PathBuf {
        self.root.join("data/hearthwire/chat-http-warned")
    }
    #[allow(clippy::needless_pass_by_value)] // Keeps the cases short.
    fn run(&self, op: Operation) -> J {
        run(&op, &self.env, &Fake::at(0)).unwrap()
    }
    fn add(&self, o: &str) -> String {
        self.word(Operation::Add(o.into()))
    }
    fn list(&self) -> String {
        self.word(Operation::List)
    }
    /// The origins joined with a space, or the error code.
    fn word(&self, op: Operation) -> String {
        let r = self.run(op);
        match r.get("origins") {
            Some(o) => {
                assert_eq!(r.get("ok"), Some(&J::Bool(true)));
                let o: Vec<&str> = o.as_arr().unwrap().iter().filter_map(J::as_str).collect();
                o.join(" ")
            }
            None => {
                assert_eq!(r.get("ok"), Some(&J::Bool(false)));
                r.get("error").unwrap().as_str().unwrap().to_owned()
            }
        }
    }
    fn put(&self, data: impl AsRef<[u8]>) {
        write(&self.dir().join(FILE), data.as_ref());
        for d in [self.dir(), self.root.join("data/hearthwire")] {
            chmod(&d, 0o700);
        }
        chmod(&self.dir().join(FILE), 0o600);
    }
    fn stored(&self) -> String {
        std::fs::read_to_string(self.dir().join(FILE)).unwrap()
    }
    fn rc(&self, line: &str, plugin: &str, applet: u64) {
        let g = format!("[Containments][2][Applets][{applet}]");
        let t = format!("{g}\nplugin={plugin}\n{g}[Configuration][General]\n{line}\n");
        write(
            &self.root.join("config").join(config::APPLETSRC),
            t.as_bytes(),
        );
    }
}

/// The bytes are 1.x's, in both directions; everything is private.
#[test]
fn the_list_is_1xs_file() {
    let f = fx("hw-file");
    assert_eq!(f.list(), "");
    assert!(tree(&f.root.join("data")).is_empty(), "list makes nothing");
    assert_eq!(f.add("http://a.lan:80"), "http://a.lan:80");
    assert_eq!(f.stored(), text(&["http://a.lan:80"]));
    assert_eq!(tree(&f.dir()), ["sites.json", "sites.lock"]);
    assert_eq!(mode(&f.dir()), 0o700);
    assert_eq!(mode(&f.root.join("data/hearthwire")), 0o700);
    for n in [FILE, LOCK] {
        assert_eq!(mode(&f.dir().join(n)), 0o600, "{n}");
    }
    f.put(text(&["http://one.lan:80", "http://[::1]:11434"]));
    assert_eq!(f.list(), "http://one.lan:80 http://[::1]:11434");
    // Too open: made private again.
    chmod(&f.dir(), 0o755);
    chmod(&f.dir().join(FILE), 0o644);
    f.list();
    assert_eq!((mode(&f.dir()), mode(&f.dir().join(FILE))), (0o700, 0o600));
}

#[test]
fn order_repeats_and_the_newest_200() {
    let f = fx("hw-order");
    f.add("http://a.lan:80");
    f.add("http://b.lan:8080");
    let before = std::fs::metadata(f.dir().join(FILE)).unwrap().ino();
    assert_eq!(
        f.add("http://a.lan:80"),
        "http://a.lan:80 http://b.lan:8080"
    );
    let after = std::fs::metadata(f.dir().join(FILE)).unwrap().ino();
    assert_eq!(before, after, "nothing to write");
    let many: Vec<String> = (0..200).map(|i| format!("http://host{i}.lan:80")).collect();
    let refs: Vec<&str> = many.iter().map(String::as_str).collect();
    f.put(text(&refs));
    let all = f.add("http://newest.lan:80");
    let all: Vec<&str> = all.split(' ').collect();
    assert_eq!(all.len(), 200);
    assert_eq!((all[0], all[199]), (refs[1], "http://newest.lan:80"));
    f.put(
        r#"{"format":"hearthwire-http-warned","version":1,"origins":["http://a.lan:80",7,null,"https://b.lan:443","http://a.lan:80","http://B.lan:80","http://c.lan:80"]}"#,
    );
    assert_eq!(f.list(), "http://a.lan:80 http://c.lan:80");
}

#[test]
fn a_file_that_is_not_ours_counts_as_empty() {
    let f = fx("hw-corrupt");
    let one = text(&["http://a.lan:80"]);
    for bad in [
        String::new(),
        "not json".into(),
        "[]".into(),
        one.replace(":1,", ":2,"),
        one.replace(":1,", ":true,"),
        one.replace("hearthwire-", "other-"),
        one.replace("[\"http://a.lan:80\"]", "\"http://a.lan:80\""),
        one.replace("[\"http://a.lan:80\"]", "[[[\"http://a.lan:80\"]]]"),
        one.replace('}', ",\"extra\":1}"),
        one.replace("{", "{\"format\":\"hearthwire-http-warned\","),
        one.clone() + &" ".repeat(64 * 1024),
    ] {
        f.put(&bad);
        assert_eq!(f.list(), "", "{bad:.80}");
        assert_eq!(f.add("http://b.lan:80"), "http://b.lan:80");
    }
    f.put(b"\xff\xfe");
    assert_eq!(f.list(), "");
}

#[test]
fn the_origin_grammar() {
    let long = |n: usize| format!("http://{}:65535", "a".repeat(n));
    for ok in [
        "http://a.lan:80",
        "http://192.168.1.20:3000",
        "http://[::1]:11434",
        "http://localhost:1",
        "http://a-b.c-d:80",
        "http://example.com.:80",
        "http://-:80",
        &long(287),
    ] {
        assert!(valid_origin(ok), "{ok}");
    }
    for bad in [
        "",
        "http://",
        "http://a.lan",
        "http://a.lan:",
        "http://a.lan:80/",
        "http://a.lan:80/x",
        "http://a.lan:80?q",
        "http://a.lan:80#f",
        "https://a.lan:443",
        "HTTP://a.lan:80",
        "http://A.lan:80",
        "http://a.lan:080",
        "http://a.lan:0",
        "http://a.lan:65536",
        "http://a.lan:123456",
        "http://a.lan:+80",
        "http://.a.lan:80",
        "http://a..lan:80",
        concat!("http://user", "@a.lan:80"),
        "http://a_b.lan:80",
        "http://a lan:80",
        "http://a.lan:80\n",
        " http://a.lan:80",
        "http://[::2]:80",
        "http://[::1]",
        "http://[::1]:080",
        "http://[fd00::1]:80",
        "http://a%2e.lan:80",
        "http://a\\b:80",
        "http:/a.lan:80",
        "http://a.lan:\u{668}\u{660}",
        "http://\u{ff41}.lan:80",
        "http://a.lan:80:80",
        "a.lan:80",
        "http://http://a.lan:80",
        "javascript:alert(1)",
        &long(288),
    ] {
        assert!(!valid_origin(bad), "{bad}");
    }
    let f = fx("hw-origin");
    assert_eq!(f.add("http://a.lan:80/"), "bad-origin");
    assert!(tree(&f.root.join("data")).is_empty());
}

#[test]
fn an_unsafe_place_is_refused() {
    let f = fx("hw-places");
    let away = f.root.join("elsewhere");
    std::fs::create_dir_all(&away).unwrap();
    std::fs::create_dir_all(f.root.join("data/hearthwire")).unwrap();
    symlink(&away, f.dir()).unwrap();
    for r in [f.add("http://a.lan:80"), f.list(), f.word(Operation::Clear)] {
        assert_eq!(r, "symlink");
    }
    assert!(tree(&away).is_empty() && f.dir().is_symlink());
    std::fs::remove_file(f.dir()).unwrap();
    write(&f.dir(), b"x");
    assert_eq!(f.add("http://a.lan:80"), "not-directory");
    assert_eq!(f.list(), "not-directory");
    std::fs::remove_dir_all(f.root.join("data/hearthwire")).unwrap();
    symlink(&away, f.root.join("data/hearthwire")).unwrap();
    assert_eq!(f.add("http://a.lan:80"), "symlink");
    // A linked file or lock: refused, its target untouched.
    for name in [FILE, LOCK] {
        let g = fx("hw-link");
        g.add("http://a.lan:80");
        let target = g.root.join("precious");
        write(&target, b"keep");
        chmod(&target, 0o644);
        std::fs::remove_file(g.dir().join(name)).unwrap();
        symlink(&target, g.dir().join(name)).unwrap();
        assert_eq!(g.add("http://b.lan:80"), "symlink", "{name}");
        assert_eq!(std::fs::read(&target).unwrap(), b"keep");
        assert_eq!(mode(&target), 0o644);
    }
    let g = fx("hw-stranger");
    g.add("http://a.lan:80");
    let theirs = Fx {
        root: g.root.clone(),
        env: as_stranger(&g.env),
    };
    assert_eq!(theirs.list(), "not-owned");
    assert_eq!(theirs.add("http://b.lan:80"), "not-owned");
    // Only the file, or only the lock, is a stranger's.
    let dir = store(&g.env, false).unwrap().unwrap();
    let other = dir.expecting(as_stranger(&g.env).owner).unwrap();
    assert_eq!(read_file(&other), refuse("not-owned"));
    assert_eq!(
        base::lock(&other, LOCK, SHORT_LOCK, &Fake::at(0)).err(),
        Some(Fail::Code("not-owned"))
    );
    // The former name's data waits: nothing is made.
    let g = fx("hw-former");
    std::fs::create_dir(g.root.join("data").join(base::FORMER_NAME)).unwrap();
    assert_eq!(g.add("http://a.lan:80"), "legacy-data");
    assert_eq!(tree(&g.root.join("data")), [base::FORMER_NAME]);
}

#[test]
fn a_held_lock_is_busy_after_two_seconds() {
    let f = fx("hw-lock");
    f.add("http://a.lan:80");
    let held = std::fs::File::open(f.dir().join(LOCK)).unwrap();
    held.lock().unwrap();
    let sys = Fake::at(0);
    let start = sys.mono.get();
    let r = run(&Operation::Add("http://b.lan:80".into()), &f.env, &sys).unwrap();
    assert_eq!(r.text(), r#"{"ok":false,"error":"busy"}"#);
    let waited = sys.mono.get() - start;
    assert!(waited >= Duration::from_secs(2) && waited < Duration::from_millis(2200));
    assert_eq!(f.stored(), text(&["http://a.lan:80"]));
    drop(held);
    assert_eq!(f.add("http://b.lan:80"), "http://a.lan:80 http://b.lan:80");
}

#[test]
fn a_crashs_leftovers_are_swept() {
    let f = fx("hw-sweep");
    f.add("http://a.lan:80");
    for n in [
        "sites.json.0123456789abcdef.tmp",
        "sites.json.0123.tmp",
        "keep-me",
    ] {
        write(&f.dir().join(n), b"x");
    }
    f.add("http://b.lan:80");
    assert_eq!(
        tree(&f.dir()),
        ["keep-me", "sites.json", "sites.json.0123.tmp", "sites.lock"]
    );
}

/// Twelve writers at once: all land.
#[test]
fn concurrent_adds_all_land() {
    let f = fx("hw-many");
    std::thread::scope(|s| {
        for i in 0..12 {
            let env = f.env.clone();
            s.spawn(move || {
                let op = Operation::Add(format!("http://host{i}.lan:80"));
                let r = run(&op, &env, &crate::base::Linux::default()).unwrap();
                assert_eq!(r.get("ok"), Some(&J::Bool(true)), "{}", r.text());
            });
        }
    });
    assert_eq!(f.list().split(' ').count(), 12);
}

#[test]
fn import_takes_the_widgets_own_list_once() {
    let f = fx("hw-import");
    let import = |f: &Fx, n| f.word(Operation::Import(n));
    f.add("http://new.lan:80");
    f.rc(
        "chatHttpWarnedSites=http://old.lan:80,https://x.lan:443,junk,http://new.lan:80",
        config::PLUGIN,
        21,
    );
    let want = "http://old.lan:80 http://new.lan:80";
    assert_eq!(import(&f, 21), want);
    let ino = std::fs::metadata(f.dir().join(FILE)).unwrap().ino();
    assert_eq!(import(&f, 21), want, "twice changes nothing");
    assert_eq!(std::fs::metadata(f.dir().join(FILE)).unwrap().ino(), ino);
    for gone in ["", "chatHttpWarnedSites="] {
        f.rc(gone, config::PLUGIN, 21);
        assert_eq!(import(&f, 21), want);
    }
    let g = fx("hw-import2");
    let too_many = format!("chatHttpWarnedSites={}", vec!["x"; 1001].join(","));
    g.rc(&too_many, config::PLUGIN, 21);
    assert_eq!(import(&g, 21), "settings-unreadable");
    g.rc("chatHttpWarnedSites=http://a.lan:80", "org.kde.other", 21);
    assert_eq!(import(&g, 21), "applet-not-found");
    assert_eq!(import(&g, 99), "applet-not-found");
    assert_eq!(import(&g, 1 << 31), "applet-not-found", "the app's id");
    // The app never reads Plasma's file, whatever the id.
    g.rc(
        "chatHttpWarnedSites=http://a.lan:80",
        config::PLUGIN,
        1 << 31,
    );
    assert_eq!(
        import(&g, 1 << 31),
        "applet-not-found",
        "even if it is there"
    );
    let app = Fx {
        env: home_env(&g.root, &[("HEARTHWIRE_FRONTEND", "app")]),
        root: g.root.clone(),
    };
    for id in [21, 1 << 31] {
        assert_eq!(import(&app, id), "applet-not-found");
    }
    assert!(tree(&g.root.join("data")).is_empty());
}

#[test]
fn clear_deletes_the_folder() {
    let f = fx("hw-clear");
    assert_eq!(f.word(Operation::Clear), "");
    assert!(tree(&f.root.join("data")).is_empty(), "makes nothing");
    f.add("http://a.lan:80");
    assert_eq!(f.word(Operation::Clear), "");
    assert_eq!(tree(&f.root.join("data")), ["hearthwire"]);
}
