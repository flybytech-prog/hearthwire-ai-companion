//! 1.x tests/test_settingsbackup.py: the file, the key, the folders. (The rules for each
//! setting: backuprules_tests.rs. FIFOs: tests/special_files.rs.)

use std::os::unix::fs::{MetadataExt, symlink};
use std::path::PathBuf;

use super::*;
use crate::base::Linux;
use crate::testkit::{Fake, as_stranger, chmod, home_env, mode, scratch, tree, write};

const NOW: i64 = 1_793_923_829;
const STAMP: &str = "2026-11-06T00:10:29Z";
const KEY: &[u8; 32] = b"0123456789abcdef0123456789abcdef";
const FILE: &str = "config/hearthwire/settings-backup.json";
const KEY_AT: &str = "data/hearthwire/backup-key";

struct Home {
    root: PathBuf,
    env: Env,
}

impl Home {
    fn new(tag: &str) -> Self {
        let root = scratch(&format!("backup-{tag}"));
        let env = home_env(&root, &[]);
        Self { root, env }
    }
    fn at(&self, name: &str) -> PathBuf {
        self.root.join(name)
    }
    /// Widget 7's saved settings, as Plasma has them.
    fn rc(&self, lines: &str) {
        let head = "[Containments][1][Applets][7]";
        let text = format!(
            "{head}\nplugin={}\n\n{head}[Configuration][General]\n{lines}\n",
            config::PLUGIN
        );
        write(&self.at("config").join(config::APPLETSRC), text.as_bytes());
    }
    #[allow(clippy::needless_pass_by_value)] // Keeps the cases short.
    fn go(&self, op: Operation) -> String {
        run(&op, &self.env, &Fake::at(NOW)).unwrap().text()
    }
    fn export(&self) -> String {
        self.go(Operation::Export(7))
    }
    fn import(&self) -> J {
        run(&Operation::Import, &self.env, &Fake::at(NOW)).unwrap()
    }
    fn origin(&self) -> String {
        let r = self.import();
        r.get("origin").and_then(J::as_str).unwrap_or("").to_owned()
    }
    fn file(&self) -> String {
        std::fs::read_to_string(self.at(FILE)).unwrap()
    }
    /// A backup file as another writer would leave it.
    fn put(&self, text: &str) {
        write(&self.at(FILE), text.as_bytes());
        chmod(&self.at("config/hearthwire"), 0o700);
        chmod(&self.at(FILE), 0o600);
    }
    fn put_key(&self, key: &[u8]) {
        write(&self.at(KEY_AT), key);
        chmod(&self.at("data/hearthwire"), 0o700);
        chmod(&self.at(KEY_AT), 0o600);
    }
}

fn error(code: &str) -> String {
    format!(r#"{{"ok":false,"error":"{code}"}}"#)
}

const ALL_SAVED: &str = r#"{"ok":true,"saved":31,"dropped":0}"#;

/// `{"usageMode":"used"}` as a file of `version` signed with `key`.
fn signed(key: &[u8; 32]) -> String {
    let settings = vec![("usageMode".to_owned(), J::str("used"))];
    encode(settings, STAMP, &Secret::new(*key))
}

fn version_1(settings: &str) -> String {
    format!(
        r#"{{"format":"hearthwire-settings","version":1,"config_schema":3,"exported_at":"{STAMP}","settings":{settings}}}"#
    )
}

/// 1.x's golden vector (checked there against openssl): the same key and settings give the
/// same bytes, so 1.x reads what 2.0 writes and the other way round.
#[test]
fn the_golden_vector_of_1x() {
    let sites =
        r#"[{"id":"user-00ff00aa","name":"Ünïcode 😀","url":"https://b.example.net/x?y=1"}]"#;
    let settings = vec![
        ("usageMode".to_owned(), J::str("used")),
        ("refreshInterval".to_owned(), J::Int(300)),
        ("chatKeepOpen".to_owned(), J::Bool(true)),
        ("chatUserSites".to_owned(), J::str(sites)),
    ];
    // tests/test_settingsbackup.py: KEY = bytes(range(32)).
    let key: [u8; 32] = std::array::from_fn(|i| u8::try_from(i).unwrap());
    let text = encode(settings.clone(), STAMP, &Secret::new(key));
    let want = format!(
        r#"{{"format":"hearthwire-settings","version":2,"config_schema":3,"exported_at":"{STAMP}","settings":{},"sha256":"a657a668276e3d25cc16834f654e79b49409be1946d40b5cbce8d34de61e39fb","signature":"2bc75862457d36fe1881a938c501bc1e055ff0ee2904c7412377e9705232d86a"}}"#,
        J::Obj(settings).text()
    );
    assert_eq!(text, want + "\n");

    let h = Home::new("golden");
    h.put(&text);
    h.put_key(&key);
    let r = h.import();
    assert_eq!(r.get("origin"), Some(&J::str("this-computer")));
    assert_eq!(r.get("dropped"), Some(&J::Int(0)));
    std::fs::remove_dir_all(&h.root).unwrap();
}

#[test]
fn export_status_import_round_trip() {
    let h = Home::new("round");
    h.rc("usageMode=used\nsessionBus=antigravity\nchatSignInStorage=encrypted\nchatHttpWarnedSites=http://secret-site.lan:80");
    let rc = std::fs::read(h.at("config").join(config::APPLETSRC)).unwrap();
    assert_eq!(h.export(), ALL_SAVED);
    // Private, whatever the umask, and nothing else is left.
    assert_eq!(
        tree(&h.at("config/hearthwire")),
        ["settings-backup.json"].map(String::from)
    );
    assert_eq!(tree(&h.at("data")), ["hearthwire", "hearthwire/backup-key"]);
    for (p, m) in [
        ("config/hearthwire", 0o700),
        (FILE, 0o600),
        ("data/hearthwire", 0o700),
        (KEY_AT, 0o600),
    ] {
        assert_eq!(mode(&h.at(p)), m, "{p}");
    }
    assert_eq!(std::fs::metadata(h.at(KEY_AT)).unwrap().len(), 32);
    let text = h.file();
    assert!(!text.contains("chatSignInStorage") && !text.contains("secret-site"));
    assert!(text.contains(r#""sessionBus":"antigravity""#) && text.ends_with("\"}\n"));

    let status = format!(r#"{{"ok":true,"exists":true,"exported_at":"{STAMP}"}}"#);
    assert_eq!(h.go(Operation::Status), status);
    let r = h.import();
    let keys: Vec<&str> = r.as_obj().unwrap().iter().map(|e| e.0.as_str()).collect();
    assert_eq!(keys, ["ok", "exported_at", "settings", "dropped", "origin"]);
    let settings = r.get("settings").unwrap();
    assert_eq!(settings.get("usageMode"), Some(&J::str("used")));
    assert_eq!(settings.get("sessionBus"), Some(&J::str("antigravity")));
    assert_eq!(r.get("origin"), Some(&J::str("this-computer")));

    // The same settings again: the same bytes, the key kept, the settings file untouched.
    let key = std::fs::read(h.at(KEY_AT)).unwrap();
    assert_eq!(h.export(), ALL_SAVED);
    assert_eq!(h.file(), text);
    assert_eq!(std::fs::read(h.at(KEY_AT)).unwrap(), key);
    let after = std::fs::read(h.at("config").join(config::APPLETSRC)).unwrap();
    assert_eq!(after, rc);
    // No form of the key is in the file or a reply.
    let all = text + &h.import().text();
    assert!(!all.contains(&hash::hex(&key)));
    assert!(!all.as_bytes().windows(32).any(|w| w == key));
    std::fs::remove_dir_all(&h.root).unwrap();
}

#[test]
fn export_drops_what_the_widget_would_not_store() {
    let h = Home::new("drop");
    h.rc("usageMode=nope\nrefreshInterval=301\npanelRing=claude.extra_usage\nusageCompact=maybe\nsessionBus=all\nalertLowPercent=0x10");
    assert_eq!(h.export(), r#"{"ok":true,"saved":25,"dropped":6}"#);
    assert_eq!(h.go(Operation::Export(8)), error("applet-not-found"));
    // The app's id is never a widget's.
    assert_eq!(h.go(Operation::Export(1 << 31)), error("applet-not-found"));
    assert_eq!(h.go(Operation::Export(0)), error("applet-not-found"));

    // Nothing valid: the old backup stays.
    let before = h.file();
    let bad: Vec<String> = BACKUP_KEYS.iter().map(|k| format!("{k}=nope")).collect();
    h.rc(&bad.join("\n"));
    assert_eq!(h.export(), error("bad-data"));
    assert_eq!(h.file(), before);
    std::fs::remove_dir_all(&h.root).unwrap();
}

#[test]
fn the_app_exports_its_own_settings() {
    let h = Home::new("app");
    h.rc("usageMode=used");
    let app = [(frontend::VARIABLE, "app")];
    let env = home_env(&h.root, &app);
    let go = |applet| {
        let op = Operation::Export(applet);
        run(&op, &env, &Fake::at(NOW)).unwrap().text()
    };
    assert_eq!(go(7), error("applet-not-found")); // A widget's id, in app mode.
    let file = h.at("config/hearthwire-hyprland/settings.json");
    let doc = r#"{"format":"hearthwire-app-settings","version":1,"settings":{"usageMode":"used"}}"#;
    write(&file, doc.as_bytes());
    chmod(file.parent().unwrap(), 0o700);
    chmod(&file, 0o600);
    assert_eq!(go(frontend::APP_APPLET_ID), ALL_SAVED);
    let r = h.import();
    let mode = r.get("settings").and_then(|s| s.get("usageMode"));
    assert_eq!(mode, Some(&J::str("used")));
    std::fs::remove_dir_all(&h.root).unwrap();
}

#[test]
fn a_refused_export_makes_nothing() {
    let h = Home::new("nothing");
    assert_eq!(h.go(Operation::Status), r#"{"ok":true,"exists":false}"#);
    assert_eq!(h.go(Operation::Import), error("absent"));
    assert_eq!(h.export(), error("applet-not-found"));
    h.rc("usageMode=used");
    // The size is checked before a folder or a key is made.
    let r = export(7, &h.env, &Fake::at(NOW), 200);
    assert_eq!(r, refuse("too-large"));
    // While the former name's data waits, no new folder may be made.
    std::fs::create_dir(h.at("data").join(base::FORMER_NAME)).unwrap();
    assert_eq!(h.export(), error("legacy-data"));
    assert_eq!(tree(&h.at("data")), [base::FORMER_NAME]);
    assert_eq!(tree(&h.at("config")), [config::APPLETSRC]);
    std::fs::remove_dir_all(&h.root).unwrap();
}

#[test]
fn links_and_unsafe_folders_are_refused() {
    let h = Home::new("links");
    h.rc("usageMode=used");
    std::fs::create_dir(h.at("elsewhere")).unwrap();
    let dir = h.at("config/hearthwire");
    symlink(h.at("elsewhere"), &dir).unwrap();
    assert_eq!(h.export(), error("symlink"));
    assert_eq!(h.go(Operation::Status), error("symlink"));
    assert!(tree(&h.at("elsewhere")).is_empty());
    std::fs::remove_file(&dir).unwrap();

    std::fs::create_dir(&dir).unwrap();
    write(&h.at("precious"), b"keep");
    symlink(h.at("precious"), h.at(FILE)).unwrap();
    for op in [Operation::Export(7), Operation::Import, Operation::Status] {
        assert_eq!(h.go(op), error("symlink"));
    }
    assert_eq!(std::fs::read(h.at("precious")).unwrap(), b"keep");
    std::fs::remove_file(h.at(FILE)).unwrap();

    std::fs::create_dir(h.at(FILE)).unwrap();
    assert_eq!(h.go(Operation::Import), error("invalid"));
    assert_eq!(h.export(), error("os-error"));
    std::fs::remove_dir(h.at(FILE)).unwrap();

    h.put(&signed(KEY));
    for m in [0o770, 0o702, 0o777] {
        chmod(&dir, m);
        for op in [Operation::Export(7), Operation::Import, Operation::Status] {
            assert_eq!(h.go(op), error("unsafe-mode"));
        }
        assert_eq!(mode(&dir), m, "never repaired");
    }
    chmod(&dir, 0o755); // Safe: read as it is, tightened by an export.
    assert!(h.go(Operation::Status).starts_with(r#"{"ok":true"#));
    assert_eq!(mode(&dir), 0o755);
    assert_eq!(h.export(), ALL_SAVED);
    assert_eq!(mode(&dir), 0o700);

    for m in [0o620, 0o602] {
        chmod(&h.at(FILE), m);
        assert_eq!(h.go(Operation::Import), error("unsafe-mode"));
    }
    chmod(&h.at(FILE), 0o644);
    assert!(h.go(Operation::Import).starts_with(r#"{"ok":true"#));
    std::fs::remove_dir_all(&h.root).unwrap();
}

#[test]
fn a_strangers_folder_or_file_is_refused() {
    let h = Home::new("stranger");
    h.rc("usageMode=used");
    assert_eq!(h.export(), ALL_SAVED);
    let r = run(&Operation::Status, &as_stranger(&h.env), &Fake::at(NOW));
    assert_eq!(r.unwrap().text(), error("not-owned"));

    let dir = app_folder(&h.env, &h.env.config().unwrap(), false, "os-error");
    let dir = dir.unwrap().unwrap();
    let theirs = dir.expecting(as_stranger(&h.env).owner).unwrap();
    assert_eq!(read_file(&theirs), refuse("not-owned"));
    assert!(read_file(&dir).is_ok());
    std::fs::remove_dir_all(&h.root).unwrap();
}

#[test]
fn bad_files_are_refused_by_status_and_import_alike() {
    let h = Home::new("bad");
    h.put_key(KEY);
    let v1 = version_1(r#"{"usageMode":"used"}"#);
    let good = signed(KEY);
    let edit = |a: &str, b: &str| {
        assert!(good.contains(a), "{a}");
        good.replacen(a, b, 1)
    };
    let sum = good.split("\"sha256\":\"").nth(1).unwrap()[..64].to_owned();
    for (text, code) in [
        (String::new(), "invalid"),
        ("not json".into(), "invalid"),
        ("[]".into(), "invalid"),
        (v1.replace("hearthwire-settings", "other"), "invalid"),
        (v1.replace("\"version\":1", "\"version\":3"), "unsupported"),
        (v1.replace("\"version\":1", "\"version\":0"), "unsupported"),
        (v1.replace("\"version\":1", "\"version\":1.0"), "invalid"),
        (v1.replace("\"version\":1", "\"version\":true"), "invalid"),
        (v1.replace("schema\":3", "schema\":2"), "unsupported"),
        (v1.replace("schema\":3", "schema\":4"), "unsupported"),
        (v1.replace("06T00", "06 00"), "invalid"),
        (v1.replace("-11-", "-13-"), "invalid"),
        (v1.replace("29Z", "29.000001Z"), "invalid"),
        (v1.replace(r#"{"usageMode":"used"}"#, "[]"), "invalid"),
        (
            v1.replace(r#"{"usageMode":"used"}"#, r#"{"a":NaN}"#),
            "invalid",
        ),
        (
            v1.replace("\"settings\"", "\"extra\":1,\"settings\""),
            "invalid",
        ),
        (
            v1.replace("\"settings\"", "\"settings\":{},\"settings\""),
            "invalid",
        ),
        // A version 1 file has no digests, a version 2 file has both, lower-case hex.
        (edit("\"version\":2", "\"version\":1"), "invalid"),
        (v1.replace("\"version\":1", "\"version\":2"), "invalid"),
        (edit(&sum, &sum.to_uppercase()), "invalid"),
        (edit(&sum, &sum[..63]), "invalid"),
        (edit(&format!("\"{sum}\""), "null"), "invalid"),
        // One changed character of the content.
        (edit("\"used\"", "\"usee\""), "damaged"),
        (edit(":29Z", ":28Z"), "damaged"),
    ] {
        h.put(&text);
        assert_eq!(h.go(Operation::Import), error(code), "{text}");
        assert_eq!(h.go(Operation::Status), error(code), "{text}");
    }
    h.put(&v1);
    assert_eq!(h.origin(), "unsigned");
    // What an import gives back is checked: a value, a key we never keep, an unknown one.
    h.put(&version_1(
        r#"{"usageMode":"used","usageWarnPercent":61,"chatProfileGeneration":7,"x":1}"#,
    ));
    let r = h.import();
    assert_eq!(r.get("settings").unwrap().text(), r#"{"usageMode":"used"}"#);
    assert_eq!(r.get("dropped"), Some(&J::Int(3)));

    // The size: exactly the limit still reads, and white space is no part of the checksum.
    let limit = usize::try_from(MAX_FILE_BYTES).unwrap();
    h.put(&format!("{}{}", good, " ".repeat(limit - good.len())));
    assert_eq!(h.origin(), "this-computer");
    h.put(&format!("{}{}", good, " ".repeat(limit + 1 - good.len())));
    assert_eq!(h.go(Operation::Import), error("too-large"));
    std::fs::remove_dir_all(&h.root).unwrap();
}

#[test]
fn the_origin_says_whose_key_signed_it() {
    let h = Home::new("origin");
    h.put(&signed(KEY));
    assert_eq!(h.origin(), "other"); // No key: none is made, no folder either.
    assert!(tree(&h.at("data")).is_empty());
    h.put_key(KEY);
    assert_eq!(h.origin(), "this-computer");
    h.put_key(b"another key of thirty-two bytes!");
    assert_eq!(h.origin(), "other");
    // Other settings with a new checksum but no new signature.
    let other = signed(b"another key of thirty-two bytes!");
    let signature = |t: &str| t[t.len() - 67..].to_owned();
    h.put_key(KEY);
    h.put(&other.replace(&signature(&other), &signature(&signed(KEY))));
    assert_eq!(h.origin(), "this-computer"); // Control: the same content.
    let content = J::obj([("usageMode", J::str("remaining"))]);
    let forged = encode(
        content.as_obj().unwrap().to_vec(),
        STAMP,
        &Secret::new([0; 32]),
    );
    h.put(&forged.replace(&signature(&forged), &signature(&signed(KEY))));
    assert_eq!(h.origin(), "other");
    std::fs::remove_dir_all(&h.root).unwrap();
}

#[test]
fn a_damaged_file_is_refused_before_the_key_is_read() {
    let text = signed(KEY).replace("\"used\"", "\"usee\"");
    let r = parse(text.as_bytes(), || panic!("the key was read"));
    assert_eq!(r.err(), Some(Fail::Code("damaged")));
}

#[test]
fn an_unusable_key_verifies_nothing_and_is_never_replaced() {
    type Make = fn(&Home);
    let cases: [(&str, Make); 14] = [
        ("symlink", |h| {
            write(&h.at("real"), KEY);
            chmod(&h.at("real"), 0o600);
            std::fs::remove_file(h.at(KEY_AT)).unwrap();
            symlink(h.at("real"), h.at(KEY_AT)).unwrap();
        }),
        ("directory", |h| {
            std::fs::remove_file(h.at(KEY_AT)).unwrap();
            std::fs::create_dir(h.at(KEY_AT)).unwrap();
        }),
        ("short", |h| h.put_key(&KEY[..31])),
        ("long", |h| h.put_key(&[&KEY[..], b"!"].concat())),
        ("644", |h| chmod(&h.at(KEY_AT), 0o644)),
        ("640", |h| chmod(&h.at(KEY_AT), 0o640)),
        ("604", |h| chmod(&h.at(KEY_AT), 0o604)),
        ("620", |h| chmod(&h.at(KEY_AT), 0o620)),
        ("000", |h| chmod(&h.at(KEY_AT), 0)),
        ("hard link", |h| {
            std::fs::hard_link(h.at(KEY_AT), h.at("copied-key")).unwrap();
        }),
        ("folder 770", |h| chmod(&h.at("data/hearthwire"), 0o770)),
        ("folder 702", |h| chmod(&h.at("data/hearthwire"), 0o702)),
        ("folder 777", |h| chmod(&h.at("data/hearthwire"), 0o777)),
        ("folder link", |h| {
            std::fs::rename(h.at("data/hearthwire"), h.at("real-data")).unwrap();
            symlink(h.at("real-data"), h.at("data/hearthwire")).unwrap();
        }),
    ];
    for (name, make) in cases {
        let h = Home::new("unusable");
        h.rc("usageMode=used");
        h.put(&signed(KEY));
        h.put_key(KEY);
        make(&h);
        let look = |p: &str| {
            let m = std::fs::symlink_metadata(h.at(p)).unwrap();
            (m.mode(), m.ino(), m.nlink(), std::fs::read(h.at(p)).ok())
        };
        let before = (look(KEY_AT), look("data/hearthwire"), look(FILE));
        assert_eq!(h.origin(), "other", "{name}");
        assert_eq!(h.export(), error("key-unusable"), "{name}");
        let after = (look(KEY_AT), look("data/hearthwire"), look(FILE));
        assert_eq!(after, before, "{name}");
        chmod(&h.at("data/hearthwire"), 0o700);
        std::fs::remove_dir_all(&h.root).unwrap();
    }
}

#[test]
fn the_key_folder_is_tightened_by_export_only() {
    let h = Home::new("tighten");
    h.rc("usageMode=used");
    chmod(&h.at("data"), 0o755);
    assert_eq!(h.export(), ALL_SAVED);
    assert_eq!(mode(&h.at("data")), 0o755); // Only our own folder is changed.
    for m in [0o755, 0o750, 0o711, 0o500] {
        chmod(&h.at("data/hearthwire"), m);
        assert_eq!(h.origin(), "this-computer");
        assert_eq!(mode(&h.at("data/hearthwire")), m);
        assert_eq!(h.export(), ALL_SAVED);
        assert_eq!(mode(&h.at("data/hearthwire")), 0o700);
    }
    std::fs::remove_dir_all(&h.root).unwrap();
}

#[test]
fn a_key_made_meanwhile_is_used_not_replaced() {
    let h = Home::new("race");
    h.put_key(KEY);
    let dir = app_folder(&h.env, &h.env.data().unwrap(), true, "key-unusable");
    let dir = dir.unwrap().unwrap();
    assert_eq!(create_key(&dir).unwrap().expose(), KEY);
    assert_eq!(tree(&h.at("data/hearthwire")), ["backup-key"]);
    // A crash between link and unlink leaves a second name: the next export heals it.
    let left = "backup-key.0123456789abcdef.tmp";
    std::fs::hard_link(h.at(KEY_AT), h.at("data/hearthwire").join(left)).unwrap();
    h.put(&signed(KEY));
    assert_eq!(h.origin(), "other");
    h.rc("usageMode=used");
    assert_eq!(h.export(), ALL_SAVED);
    assert_eq!(h.origin(), "this-computer");
    assert_eq!(std::fs::read(h.at(KEY_AT)).unwrap(), KEY);
    std::fs::remove_dir_all(&h.root).unwrap();
}

#[test]
fn only_a_dead_exports_temporaries_are_removed() {
    let h = Home::new("sweep");
    h.rc("usageMode=used");
    assert_eq!(h.export(), ALL_SAVED);
    write(&h.at("precious"), b"keep");
    let before = h.file();
    for (folder, name) in [
        ("config/hearthwire", BACKUP_FILE),
        ("data/hearthwire", KEY_FILE),
    ] {
        let folder = h.at(folder);
        let stale = folder.join(format!("{name}.0123456789abcdef.tmp"));
        let link = folder.join(format!("{name}.fedcba9876543210.tmp"));
        let keep = [
            format!("{name}.short.tmp"),
            "other.0123456789abcdef.tmp".into(),
        ];
        write(&stale, b"half");
        symlink(h.at("precious"), &link).unwrap();
        for k in &keep {
            write(&folder.join(k), b"not ours");
        }
        assert!(h.import().get("origin").is_some() && stale.exists());

        // While another export holds the folder nothing of it is touched.
        let held = File::open(&folder).unwrap();
        held.lock().unwrap();
        assert_eq!(h.export(), error("os-error"));
        assert!(stale.exists());
        assert_eq!(h.file(), before);
        if name == KEY_FILE {
            assert_eq!(h.origin(), "other"); // A key being made cannot verify anything.
            assert!(h.go(Operation::Status).starts_with(r#"{"ok":true"#));
        }
        drop(held);

        assert_eq!(h.export(), ALL_SAVED);
        assert!(!stale.exists() && !link.is_symlink());
        assert!(keep.iter().all(|k| folder.join(k).exists()));
    }
    assert_eq!(std::fs::read(h.at("precious")).unwrap(), b"keep");
    std::fs::remove_dir_all(&h.root).unwrap();
}

#[test]
fn imports_share_the_key_lock() {
    let h = Home::new("shared");
    h.rc("usageMode=used");
    assert_eq!(h.export(), ALL_SAVED);
    let reader = File::open(h.at("data/hearthwire")).unwrap();
    reader.lock_shared().unwrap();
    assert_eq!(h.origin(), "this-computer");
    assert_eq!(h.export(), error("os-error"));
    std::fs::remove_dir_all(&h.root).unwrap();
}

/// 1.x's race (4 exporters from a fresh folder), with two folders and with one for both
/// files, where a second lock would wait for our own.
#[test]
fn exports_at_once_never_fail() {
    for one_folder in [false, true] {
        let mut h = Home::new("at-once");
        if one_folder {
            let base = h.at("config").display().to_string();
            h.env = home_env(&h.root, &[("XDG_DATA_HOME", &base)]);
        }
        h.rc("usageMode=used");
        std::thread::scope(|s| {
            for _ in 0..4 {
                s.spawn(|| {
                    for _ in 0..25 {
                        let r = run(&Operation::Export(7), &h.env, &Linux::default());
                        assert_eq!(r.unwrap().text(), ALL_SAVED);
                    }
                });
            }
        });
        assert_eq!(h.origin(), "this-computer");
        let names = tree(&h.at("config/hearthwire"));
        let both = ["backup-key", "settings-backup.json"];
        assert_eq!(names, if one_folder { &both[..] } else { &both[1..] });
        std::fs::remove_dir_all(&h.root).unwrap();
    }
}
