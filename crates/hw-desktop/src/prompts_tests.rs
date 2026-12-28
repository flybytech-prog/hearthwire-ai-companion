//! 1.x tests/test_promptstore.py and the text box part of tests/test_prompt_askpass.py.

use std::io::Write;
use std::os::unix::fs::symlink;

use super::*;
use crate::testkit::{Fake, chmod, mode, tree, write};
use crate::vaultmount::tests::Rig;

struct Lib {
    rig: Rig,
    dir: PathBuf,
}

/// One call of the text box: its program, arguments and what the library held meanwhile.
type Seen = std::cell::RefCell<Vec<(PathBuf, Vec<String>, Vec<String>)>>;

impl Lib {
    fn new(tag: &str, more: &[(&str, &str)]) -> Self {
        let rig = Rig::new(&format!("prompts-{tag}"), more);
        let bin = rig.root.join("bin");
        write(&bin.join("kdialog"), b"#!/bin/false\n");
        chmod(&bin.join("kdialog"), 0o755);
        let path = ("PATH".into(), bin.into_os_string());
        let vars = rig.env.vars.iter().cloned().chain([path]);
        let env = Env::new(vars, rig.env.owner);
        let dir = rig.mount.join(LIBRARY_DIR);
        Self {
            rig: Rig { env, ..rig },
            dir,
        }
    }

    fn with(&self, op: &Operation, sys: &Fake<'_>, lstat: Lstat<'_>) -> Res<J> {
        let desk = Desk {
            env: &self.rig.env,
            places: &self.rig.places,
            sys,
            lstat,
        };
        run(op, desk)
    }

    /// Runs `op`; the text box answers `text` and exits with `code`.
    fn typed(&self, op: &Operation, text: &[u8], code: i32) -> String {
        let sys = Fake::with_tools(0, |_, call| {
            call.out.as_ref().unwrap().write_all(text).unwrap();
            exited(code)
        });
        self.with(op, &sys, &|_| None).unwrap().text()
    }

    fn go(&self, op: &Operation) -> String {
        let sys = Fake::with_tools(0, |_, _| panic!("a text box opened"));
        self.with(op, &sys, &|_| None).unwrap().text()
    }

    fn add(&self, text: &str) -> String {
        self.typed(&Operation::Add(Kind::Prompt), text.as_bytes(), 0)
    }

    fn put(&self, name: &str, data: &[u8]) {
        write(&self.dir.join(name), data);
        chmod(&self.dir, 0o700);
    }

    fn done(&self) {
        std::fs::remove_dir_all(&self.rig.root).unwrap();
    }
}

fn exited(code: i32) -> Done {
    Done::Exited {
        code: Some(code),
        out: Vec::new(),
    }
}

fn error(code: &str) -> String {
    format!(r#"{{"ok":false,"error":"{code}"}}"#)
}

fn id(n: u64) -> String {
    format!(r#"{{"ok":true,"id":{n}}}"#)
}

const OK: &str = r#"{"ok":true}"#;
const EMPTY: &str = r#"{"ok":true,"items":[],"personas":{}}"#;

fn model(name: &str) -> Model {
    Model::parse(name).unwrap()
}

fn every_operation() -> [Operation; 5] {
    [
        Operation::List,
        Operation::Add(Kind::Prompt),
        Operation::Replace(1),
        Operation::Remove(1),
        Operation::SetPersona(model("llama3"), None),
    ]
}

#[test]
fn every_command_needs_the_unlocked_folder() {
    let l = Lib::new("locked", &[]);
    let line = l.rig.line();
    for (mounts, code) in [
        (String::new(), "locked"),
        (line.replace("fuse.gocryptfs", "fuse.other"), "not-verified"),
    ] {
        l.rig.mounts(&mounts);
        for op in every_operation() {
            assert_eq!(l.go(&op), error(code), "{op:?}");
        }
    }
    assert!(!l.dir.exists() && tree(&l.rig.root.join("data")).is_empty());
    l.done();
}

#[test]
fn the_text_box_writes_straight_into_the_library() {
    let l = Lib::new("add", &[]);
    let seen = Seen::default();
    let sys = Fake::with_tools(0, |_, call| {
        call.out
            .as_ref()
            .unwrap()
            .write_all(b"Summarise this:\nplease\n")
            .unwrap();
        // The vault lock is free while the box is open.
        let places = &l.rig.places;
        assert!(vaultmount::verified(&l.rig.env, places, &Fake::at(0)).is_ok());
        assert!(call.timeout.is_none() && call.stop.is_some());
        let args = call.args.iter().map(|a| (*a).to_owned()).collect();
        seen.borrow_mut()
            .push((call.exe.to_owned(), args, tree(&l.dir)));
        exited(0)
    });
    let r = l.with(&Operation::Add(Kind::Prompt), &sys, &|_| None);
    assert_eq!(r.unwrap().text(), id(1));
    let seen = seen.borrow();
    let (exe, args, files) = &seen[0];
    assert_eq!(*exe, l.rig.root.join("bin/kdialog"));
    let label = "Type or paste the prompt to save in the Hearthwire library.";
    assert_eq!(*args, ["--title", "Hearthwire", "--textinputbox", label]);
    let start = format!("pending-{}-", std::process::id());
    assert!(files.len() == 1 && files[0].starts_with(&start) && files[0].ends_with(".tmp"));

    assert_eq!(tree(&l.dir), ["prompt-1.txt"]);
    assert_eq!(
        (mode(&l.dir), mode(&l.dir.join("prompt-1.txt"))),
        (0o700, 0o600)
    );
    assert_eq!(
        l.go(&Operation::List),
        r#"{"ok":true,"items":[{"id":1,"kind":"prompt","text":"Summarise this:\nplease"}],"personas":{}}"#
    );
    assert!(
        tree(&l.rig.root.join("data")).is_empty(),
        "nothing outside the mount"
    );
    l.done();
}

#[test]
fn personas_ids_and_defaults() {
    let l = Lib::new("personas", &[]);
    assert_eq!(l.go(&Operation::List), EMPTY);
    assert_eq!(l.go(&Operation::SetPersona(model("m"), None)), OK);
    assert!(!l.dir.exists());
    let set = |m: &str, id| l.go(&Operation::SetPersona(model(m), id));
    assert_eq!(l.add("p1\n"), id(1));
    let persona = Operation::Add(Kind::Persona);
    assert_eq!(l.typed(&persona, b"You are terse.\n", 0), id(2));
    assert_eq!(set("llama3:latest", Some(2)), OK);
    assert_eq!(set("hf.co/x/y+z", Some(2)), OK);
    assert_eq!(set("llama3:latest", Some(1)), error("absent")); // A prompt.
    assert_eq!(set("llama3:latest", Some(9)), error("absent"));
    let file = l.dir.join(PERSONAS_FILE);
    // The bytes 1.x writes and reads.
    let written = std::fs::read_to_string(&file).unwrap();
    assert_eq!(written, r#"{"hf.co/x/y+z":2,"llama3:latest":2}"#);
    assert_eq!(mode(&file), 0o600);
    assert_eq!(
        l.go(&Operation::List),
        r#"{"ok":true,"items":[{"id":1,"kind":"prompt","text":"p1"},{"id":2,"kind":"persona","text":"You are terse."}],"personas":{"hf.co/x/y+z":2,"llama3:latest":2}}"#
    );
    assert_eq!(set("llama3:latest", None), OK);
    assert_eq!(set("llama3:latest", None), OK);
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        r#"{"hf.co/x/y+z":2}"#
    );
    // A removed persona takes its defaults along.
    assert_eq!(l.go(&Operation::Remove(2)), OK);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "{}");
    assert_eq!(l.go(&Operation::Remove(2)), error("absent"));
    // An id is not used again below the highest one.
    assert_eq!(l.add("p3"), id(2));
    assert_eq!(l.go(&Operation::Remove(1)), OK);
    assert_eq!(l.add("p4"), id(3));

    for bad in ["", "-m", "a b", "a\"b", "é", &"x".repeat(201)] {
        assert_eq!(Model::parse(bad), None, "{bad}");
    }
    assert!(Model::parse(&"x".repeat(200)).is_some());
    l.done();
}

#[test]
fn at_most_200_models_have_a_default() {
    let l = Lib::new("models", &[]);
    l.put("persona-1.txt", b"you");
    let many: Vec<String> = (0..200).map(|i| format!("\"m{i}\":1")).collect();
    l.put(PERSONAS_FILE, format!("{{{}}}", many.join(",")).as_bytes());
    let set = |m: &str| l.go(&Operation::SetPersona(model(m), Some(1)));
    assert_eq!(set("one-more"), error("full"));
    assert_eq!(set("m7"), OK);
    l.done();
}

#[test]
fn replace_keeps_the_id_and_the_kind() {
    let l = Lib::new("replace", &[]);
    l.put("prompt-1.txt", b"old");
    l.put("persona-2.txt", b"short");
    assert_eq!(l.typed(&Operation::Replace(1), b"new text\n", 0), id(1));
    assert_eq!(
        std::fs::read(l.dir.join("prompt-1.txt")).unwrap(),
        b"new text\n"
    );
    let long = "x".repeat(8001);
    let got = l.typed(&Operation::Replace(2), long.as_bytes(), 0);
    assert_eq!(got, error("too-long"));
    assert_eq!(
        std::fs::read(l.dir.join("persona-2.txt")).unwrap(),
        b"short"
    );
    assert_eq!(l.go(&Operation::Replace(5)), error("absent"));
    l.done();
}

#[test]
fn a_refused_answer_leaves_nothing() {
    let l = Lib::new("refused", &[]);
    let (p, s) = (Kind::Prompt, Kind::Persona);
    let bytes = vec![b'x'; 32_000 * 4 + 2];
    for (text, code, kind, want) in [
        (&b"anything"[..], 1, p, "cancelled"),
        (b"", 0, p, "cancelled"),
        (b"\n", 0, p, "cancelled"),
        (b" \n\t\x1f\n", 0, p, "cancelled"),
        (b"x", 2, p, "os-error"),
        ("x".repeat(32_001).as_bytes(), 0, p, "too-long"),
        (
            ("\u{e9}".repeat(32_001) + "\n").as_bytes(),
            0,
            p,
            "too-long",
        ),
        ("x".repeat(8001).as_bytes(), 0, s, "too-long"),
        (b"\xff\xfe bad", 0, p, "not-text"),
        (b"a\0b", 0, p, "not-text"),
        (&bytes, 0, p, "too-long"),
    ] {
        assert_eq!(l.typed(&Operation::Add(kind), text, code), error(want));
        assert!(tree(&l.dir).is_empty(), "{want}");
    }
    // The caps themselves.
    let most = "\u{20ac}".repeat(32_000);
    assert_eq!(l.add(&(most.clone() + "\n")), id(1));
    assert!(l.go(&Operation::List).contains(&most));
    // A box that a signal ended, and one that did not start.
    for (done, want) in [
        (|| Done::NotStarted, "missing-tool"),
        (
            || Done::Exited {
                code: None,
                out: Vec::new(),
            },
            "os-error",
        ),
    ] as [(fn() -> Done, &str); 2]
    {
        let sys = Fake::with_tools(0, |_, _| done());
        let r = l.with(&Operation::Add(p), &sys, &|_| None);
        assert_eq!(r.unwrap().text(), error(want));
    }
    assert_eq!(tree(&l.dir), ["prompt-1.txt"]);
    l.done();
}

#[test]
fn a_stop_signal_closes_the_box_and_removes_its_file() {
    let l = Lib::new("stopped", &[]);
    let sys = Fake::with_tools(0, |_, call| {
        call.out.as_ref().unwrap().write_all(b"half a pro").unwrap();
        Done::Stopped
    });
    let op = Operation::Add(Kind::Prompt);
    assert_eq!(l.with(&op, &sys, &|_| None), Err(Fail::Stopped));
    assert!(tree(&l.dir).is_empty());
    // Before the box opened: it does not open at all.
    let sys = Fake::with_tools(0, |_, _| panic!("a text box opened"));
    sys.stop_at.set(Some(sys.mono.get()));
    assert_eq!(l.with(&op, &sys, &|_| None), Err(Fail::Stopped));
    assert!(tree(&l.dir).is_empty());
    l.done();
}

#[test]
fn the_folder_must_still_be_the_same_after_the_box() {
    let l = Lib::new("changed", &[]);
    let answer = |call: &Call<'_>| call.out.as_ref().unwrap().write_all(b"text").unwrap();
    let op = Operation::Add(Kind::Prompt);
    // Locked meanwhile.
    let sys = Fake::with_tools(0, |_, call| {
        answer(call);
        l.rig.mounts("");
        exited(0)
    });
    let r = l.with(&op, &sys, &|_| None).unwrap().text();
    assert_eq!(r, error("locked"));
    assert!(tree(&l.dir).is_empty());
    // Another folder in its place.
    l.rig.mounts(&l.rig.line());
    let away = l.rig.root.join("away");
    let sys = Fake::with_tools(0, |_, call| {
        answer(call);
        std::fs::rename(&l.dir, &away).unwrap();
        std::fs::create_dir(&l.dir).unwrap();
        exited(0)
    });
    let r = l.with(&op, &sys, &|_| None).unwrap().text();
    assert_eq!(r, error("not-verified"));
    assert!(tree(&l.dir).is_empty() && tree(&away).is_empty());
    // The item was removed meanwhile.
    l.put("prompt-1.txt", b"old");
    let sys = Fake::with_tools(0, |_, call| {
        answer(call);
        std::fs::remove_file(l.dir.join("prompt-1.txt")).unwrap();
        exited(0)
    });
    let r = l.with(&Operation::Replace(1), &sys, &|_| None);
    assert_eq!(r.unwrap().text(), error("absent"));
    assert!(tree(&l.dir).is_empty());
    l.done();
}

#[test]
fn the_library_holds_at_most_100_items() {
    let l = Lib::new("full", &[]);
    for i in 1..=100 {
        l.put(&format!("prompt-{i}.txt"), b"p");
    }
    assert_eq!(l.go(&Operation::Add(Kind::Prompt)), error("full"));
    assert_eq!(l.go(&Operation::List).matches("\"id\"").count(), 100);
    std::fs::rename(
        l.dir.join("prompt-100.txt"),
        l.dir.join("prompt-2147483648.txt"),
    )
    .unwrap();
    std::fs::remove_file(l.dir.join("prompt-1.txt")).unwrap();
    assert_eq!(l.go(&Operation::Add(Kind::Prompt)), error("full")); // No id is left.
    l.done();
}

#[test]
fn only_dead_helpers_files_are_swept() {
    let l = Lib::new("pending", &[]);
    let live = format!("pending-{}-0123456789abcdef.tmp", std::process::id());
    let keep = [
        live.as_str(),
        "pending-999999999-short.tmp",
        "pending-99999999999-0123456789abcdef.tmp",
    ];
    for n in keep {
        l.put(n, b"x");
    }
    l.put("pending-999999999-0123456789abcdef.tmp", b"old");
    assert_eq!(l.add("x"), id(1));
    let mut want = vec!["prompt-1.txt"];
    want.extend(keep);
    want.sort_unstable();
    assert_eq!(tree(&l.dir), want);
    l.done();
}

#[test]
fn list_skips_odd_entries() {
    let l = Lib::new("odd", &[]);
    write(&l.rig.root.join("secret.txt"), b"outside");
    l.put("prompt-7.txt", b"fine");
    symlink(l.rig.root.join("secret.txt"), l.dir.join("prompt-1.txt")).unwrap();
    l.put("prompt-3.txt", b"\xff");
    l.put("prompt-4.txt", "x".repeat(32_001).as_bytes());
    l.put("prompt-05.txt", b"leading zero");
    l.put("prompt-0.txt", b"zero");
    l.put("prompt-2147483649.txt", b"too high");
    l.put("note.txt", b"other");
    std::fs::create_dir(l.dir.join("persona-6.txt")).unwrap();
    l.put("persona-8.txt", b"you");
    let odd = r#"{"llama3":7,"-bad":8,"ok":"8","x":1,"y":true,"z":-8,"good":8}"#;
    l.put(PERSONAS_FILE, odd.as_bytes());
    assert_eq!(
        l.go(&Operation::List),
        r#"{"ok":true,"items":[{"id":7,"kind":"prompt","text":"fine"},{"id":8,"kind":"persona","text":"you"}],"personas":{"good":8}}"#
    );
    // A link is no item, whatever it points to.
    symlink(l.dir.join("persona-8.txt"), l.dir.join("persona-9.txt")).unwrap();
    for op in [
        Operation::SetPersona(model("m"), Some(9)),
        Operation::Remove(9),
    ] {
        assert_eq!(l.go(&op), error("absent"));
    }
    // A broken file is empty, and the next change writes a good one.
    for broken in [&b"not json"[..], b"[1]", b"\xff"] {
        l.put(PERSONAS_FILE, broken);
        assert!(l.go(&Operation::List).ends_with(r#""personas":{}}"#));
    }
    assert_eq!(l.go(&Operation::SetPersona(model("m"), Some(8))), OK);
    assert!(l.go(&Operation::List).ends_with(r#""personas":{"m":8}}"#));
    l.done();
}

#[test]
fn a_symlinked_library_is_refused() {
    let l = Lib::new("symlink", &[]);
    let target = l.rig.root.join("target");
    std::fs::create_dir(&target).unwrap();
    symlink(&target, &l.dir).unwrap();
    assert_eq!(l.go(&Operation::List), error("os-error"));
    assert_eq!(l.go(&Operation::Add(Kind::Prompt)), error("os-error"));
    assert!(tree(&target).is_empty());
    l.done();
}

#[test]
fn a_strangers_file_is_never_read() {
    let l = Lib::new("stranger", &[]);
    l.put("prompt-1.txt", b"theirs");
    let dir = PrivateDir::open(&l.dir, &[], Access::Read, l.rig.env.owner);
    let dir = dir.unwrap().unwrap();
    let other = hw_core::storage::Owner(l.rig.env.owner.0 + 1);
    let theirs = dir.expecting(other).unwrap();
    assert_eq!(items(&dir).unwrap().len(), 1);
    assert!(items(&theirs).unwrap().is_empty());
    let read = |d| base::read_strict(d, "prompt-1.txt", 9);
    assert!(read(&dir).unwrap().is_some());
    assert_eq!(read(&theirs), Err(Fail::Code("unsafe-file")));
    l.done();
}

#[test]
fn a_missing_kdialog_is_said() {
    let l = Lib::new("no-kdialog", &[]);
    std::fs::remove_file(l.rig.root.join("bin/kdialog")).unwrap();
    assert_eq!(l.go(&Operation::Add(Kind::Prompt)), error("missing-tool"));
    l.done();
}

/// App mode: only the trusted askpass at its fixed path; `kdialog` on PATH never runs.
#[test]
fn the_app_has_its_own_text_box() {
    let l = Lib::new("app", &[(frontend::VARIABLE, "app")]);
    l.put("prompt-1.txt", b"kept");
    // Not installed, or not root's alone: no text box (the item is looked up first).
    let as_ours = |p: &Path| {
        let m = dirops::lstat(&l.rig.root.join("bin/kdialog")).unwrap();
        m.filter(|_| p == Path::new(ASKPASS_PATH))
    };
    let sys = Fake::with_tools(0, |_, _| panic!("a text box opened"));
    for lstat in [&|_: &Path| None, &as_ours] as [Lstat<'_>; 2] {
        for (op, want) in [
            (Operation::Add(Kind::Prompt), "missing-tool"),
            (Operation::Add(Kind::Persona), "missing-tool"),
            (Operation::Replace(1), "missing-tool"),
            (Operation::Replace(2), "absent"),
        ] {
            let r = l.with(&op, &sys, lstat).unwrap().text();
            assert_eq!(r, error(want), "{op:?}");
        }
    }
    assert_eq!(tree(&l.dir), ["prompt-1.txt"]);

    let roots = |p: &Path| {
        let kind = if p == Path::new(ASKPASS_PATH) {
            0o100_755
        } else {
            0o040_755
        };
        let m = dirops::lstat(&l.dir).unwrap()?;
        Some(Meta {
            mode: kind,
            uid: 0,
            ..m
        })
    };
    let sys = Fake::with_tools(0, |_, call| {
        assert_eq!(call.exe, Path::new(ASKPASS_PATH));
        assert_eq!(call.args[2], "--textinputbox");
        call.out.as_ref().unwrap().write_all(b"typed\n").unwrap();
        exited(0)
    });
    let r = l.with(&Operation::Add(Kind::Prompt), &sys, &roots);
    assert_eq!(r.unwrap().text(), id(2));
    // Locked: replace says so before it looks for the text box, add does not get there.
    l.rig.mounts("");
    assert_eq!(l.go(&Operation::Replace(1)), error("locked"));
    assert_eq!(l.go(&Operation::Add(Kind::Prompt)), error("missing-tool"));
    l.done();
}
