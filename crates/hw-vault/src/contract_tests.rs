//! 1.x tests/test_vault.py and test_vault_app_mode.py: the argv shapes, the guard before
//! every start, the exit codes and the version line.

use super::*;
use hw_desktop::base::Fail;

const G: &str = "/usr/bin/gocryptfs";
const K: &str = "/usr/bin/kdialog";
const OWN: &str = "/usr/bin/hearthwire";
const C: &str = "/data/hearthwire/vault";
const M: &str = "/run/hearthwire/vault";
const SLOT: &str = "/data/hearthwire/vault-keys/wallet.conf";
const Q: &str = "/usr/bin/kwallet-query";
const S: &str = "/usr/bin/secret-tool";
const MARKER: &str = "/run/hearthwire/passwd.status";

fn p(s: &str) -> &Path {
    Path::new(s)
}

fn words(line: &[&str]) -> Vec<OsString> {
    line.iter().map(OsString::from).collect()
}

fn known() -> Known<'static> {
    Known {
        own: Some(p(OWN)),
        config: Some(p(SLOT)),
    }
}

fn ok(argv: &[OsString], mode: Mode) -> bool {
    match check(argv, mode, known()) {
        Ok(()) => true,
        Err(e) => {
            assert_eq!(e, Fail::Code("os-error"));
            false
        }
    }
}

/// Every shape, with this dialog.
fn shapes(dialog: &str) -> [Vec<OsString>; 4] {
    [
        init(p(G), p(dialog), p(C)),
        mount(p(G), p(dialog), p(C), p(M)),
        passwd(p(G), p(OWN), p(MARKER), p(dialog), p(C)),
        new_dialog(p(dialog)),
    ]
}

#[test]
fn the_exact_command_lines() {
    let x = |a: &[&'static str]| -> Vec<&'static str> {
        a.iter().flat_map(|w| ["-extpass", *w]).collect()
    };
    let title = ["--title", "Hearthwire"];
    let ask = |kind, prompt| x(&[&[K][..], &title, &[kind, prompt]].concat());
    let want = [
        [
            &[G, "-init", "-q"][..],
            &ask("--newpassword", PROMPT_CREATE),
            &[C],
        ]
        .concat(),
        [
            &[G, "-q", "-nosyslog"][..],
            &ask("--password", PROMPT_UNLOCK),
            &[C, M],
        ]
        .concat(),
        [
            &[G, "-passwd", "-q"][..],
            &x(&[OWN, "--vault-relay", MARKER]),
            &ask("--password", PROMPT_CURRENT),
            &[C],
        ]
        .concat(),
        vec![K, "--title", "Hearthwire", "--newpassword", PROMPT_NEW],
    ];
    for (got, want) in shapes(K).iter().zip(&want) {
        assert_eq!(got, &words(want));
        assert!(ok(got, Mode::Plasma));
    }
    let f = "/usr/bin/fusermount3";
    assert_eq!(unmount(p(f), p(M)), words(&[f, "-u", M]));
    assert!(ok(&unmount(p(f), p(M)), Mode::App));
    assert!(ok(&words(&[G, "-version"]), Mode::Plasma));
    // gocryptfs would make "--X" of "-X".
    for text in [
        TITLE,
        PROMPT_CREATE,
        PROMPT_UNLOCK,
        PROMPT_CURRENT,
        PROMPT_NEW,
    ] {
        assert!(!text.starts_with('-') && !text.contains("  "));
    }
}

/// 1.x `_check_argv`: other flags, tools and shapes, wherever they sit.
#[test]
fn the_guard_refuses_everything_else() {
    for shape in &shapes(K)[..3] {
        for flag in [
            "-allow_other",
            "-masterkey=x",
            "-masterkey",
            "-passfile",
            "-ko",
            "-o",
            "-fsname",
            "-debug",
            "-fg",
            "-nodev",
            "-config",
            "-config=/x",
            "-zerokey",
            "-extpass",
            "--extpass",
            "-version",
            "-idle",
            "relative",
            "",
            "-",
        ] {
            for at in [1, 2, shape.len()] {
                let mut bad = shape.clone();
                bad.insert(at, flag.into());
                assert!(!ok(&bad, Mode::Plasma), "{flag} at {at}");
            }
        }
        // One folder more, one less.
        let mut more = shape.clone();
        more.push("/x".into());
        assert!(!ok(&more, Mode::Plasma));
        assert!(!ok(&shape[..shape.len() - 1], Mode::Plasma));
        let mut relative = shape.clone();
        *relative.last_mut().unwrap() = "vault".into();
        assert!(!ok(&relative, Mode::Plasma));
        // Another flag of the contract, in the wrong phase.
        for flag in ["-init", "-passwd", "-nosyslog"] {
            let mut bad = shape.clone();
            if !bad.contains(&flag.into()) {
                bad.insert(1, flag.into());
                assert!(!ok(&bad, Mode::Plasma), "{flag}");
            }
        }
    }
    for bad in [
        &[][..],
        &["gocryptfs", "-version"],
        &[G, "-version", "-debug"],
        &[G],
        &["/usr/bin/fusermount3", "-uz", M],
        &["/usr/bin/fusermount3", "-u", "-z", M],
        &["/usr/bin/fusermount3", "-u"],
        &["/usr/bin/fusermount3", "-u", "relative"],
        &["/bin/sh", "-c", "true"],
        &["/usr/bin/fusermount", "-u", M],
        &["/usr/bin/kwallet-query", "-r", "x"],
        &["/usr/bin/kwallet-query"],
        &["/usr/bin/secret-tool", "lookup"],
        &["/usr/bin/openssl", "rand", "-hex", "33"],
        &[K],
        &[K, "--title", "Hearthwire", "--password", PROMPT_UNLOCK],
    ] {
        assert!(!ok(&words(bad), Mode::Plasma), "{bad:?}");
    }
}

/// The second layer below the word-for-word compare.
#[test]
fn a_dialog_word_with_one_dash() {
    for (word, one) in [
        ("-X", true),
        ("-", true),
        ("--title", false),
        ("x-y", false),
    ] {
        assert_eq!(single_dash(OsStr::new(word)), one, "{word}");
    }
}

/// `allow_` only ever inside a dialog's words, not even in a path.
#[test]
fn no_allow_option_in_any_word() {
    let with = |c: &str| mount(p(G), p(K), p(c), p(M));
    assert!(ok(&with("/srv/u/x"), Mode::Plasma));
    assert!(!ok(&with("/srv/allow_other/x"), Mode::Plasma));
    let f = p("/usr/bin/fusermount3");
    assert!(!ok(&unmount(f, p("/run/allow_root")), Mode::Plasma));
}

/// The dialog's words are the contract's own: no other prompt, order or program.
#[test]
fn every_dialog_word_counts() {
    for shape in &shapes(K)[..3] {
        for i in 0..shape.len() {
            if shape[i] != "-extpass" {
                continue;
            }
            for other in ["-X", "x", "--password", "/bin/sh"] {
                let mut bad = shape.clone();
                bad[i + 1] = other.into();
                if bad != *shape {
                    assert!(!ok(&bad, Mode::Plasma), "word {i}: {other}");
                }
            }
        }
    }
    // The relay is this program and no other, only for -passwd, only with the marker.
    let relay = passwd(p(G), p(OWN), p(MARKER), p(K), p(C));
    for own in [None, Some(p("/x"))] {
        let known = Known { own, ..known() };
        assert_eq!(check(&relay, Mode::Plasma, known), Err(OS_ERROR));
    }
    let other = passwd(p(G), p(OWN), p("/run/hearthwire/vault.lock"), p(K), p(C));
    assert!(!ok(&other, Mode::Plasma));
}

/// The two shapes with a key slot, word for word.
fn slot_shapes() -> [Vec<OsString>; 2] {
    let read = walletcontract::read(p(Q), "kdewallet", walletcontract::ENTRY);
    [
        slot_mount(p(G), p(SLOT), &read, p(C), p(M)),
        rekey(p(G), p(SLOT), p(K), p(C)),
    ]
}

#[test]
fn the_exact_command_lines_with_a_slot() {
    let x = |words: &[&'static str]| -> Vec<&'static str> {
        words.iter().flat_map(|w| ["-extpass", *w]).collect()
    };
    let read = [
        Q,
        "--folder",
        "Hearthwire",
        "--read-password",
        "encrypted-chat-folder",
        "kdewallet",
    ];
    let ask = [K, "--title", "Hearthwire", "--password", PROMPT_CURRENT];
    let want = [
        [&[G, "-q", "-nosyslog"][..], &x(&read), &[C, M]].concat(),
        [&[G, "-passwd", "-q"][..], &x(&ask), &[C]].concat(),
    ];
    for (got, want) in slot_shapes().iter().zip(&want) {
        let at = got.iter().position(|w| w == "-config").unwrap();
        assert_eq!((at, &*got[at + 1]), (3, OsStr::new(SLOT)));
        let mut rest = got.clone();
        rest.drain(at..at + 2);
        assert_eq!(rest, words(want));
        assert!(ok(got, Mode::Plasma));
        // The app never uses KDE Wallet, and has another dialog.
        assert!(!ok(got, Mode::App));
    }
}

/// 1.x test_app_unlock_argv: the app's, whose dialog is no words of kdialog's.
#[test]
fn the_app_reads_its_own_item_only() {
    let mount = |ask: &[OsString]| slot_mount(p(G), p(SLOT), ask, p(C), p(M));
    let read = keyringcontract::lookup(p(S), walletcontract::ENTRY);
    let got = mount(&read);
    let ask = [S, "lookup", "application", "hearthwire", "item"];
    let ask = ask.iter().chain(&["encrypted-chat-folder"]);
    let ask: Vec<&str> = ask.flat_map(|w| ["-extpass", *w]).collect();
    let want = [&[G, "-q", "-nosyslog", "-config", SLOT][..], &ask, &[C, M]].concat();
    assert_eq!(got, words(&want));
    assert!(ok(&got, Mode::App) && !ok(&got, Mode::Plasma));
    let b = p("/usr/bin/busctl");
    for ask in [
        keyringcontract::lookup(p(S), walletcontract::ENTRY_NEW),
        keyringcontract::lookup(p("secret-tool"), walletcontract::ENTRY),
        keyringcontract::store(p(S), walletcontract::ENTRY),
        keyringcontract::clear(p(S), walletcontract::ENTRY),
        keyringcontract::search(b, walletcontract::ENTRY),
        walletcontract::keygen(p("/usr/bin/openssl")),
        walletcontract::read(p(Q), "kdewallet", walletcontract::ENTRY),
        Vec::new(),
    ] {
        assert!(!ok(&mount(&ask), Mode::App), "{ask:?}");
    }
    let own = rekey(p(G), p(SLOT), p(ASKPASS_PATH), p(C));
    assert!(ok(&own, Mode::App) && !ok(&own, Mode::Plasma));
}

/// 1.x test_check_argv_by_mode: neither front end starts a tool of the other's store.
#[test]
fn each_front_end_uses_its_own_store_only() {
    let entry = walletcontract::ENTRY;
    let b = p("/usr/bin/busctl");
    for (argv, mode) in [
        (keyringcontract::store(p(S), entry), Mode::App),
        (keyringcontract::lookup(p(S), entry), Mode::App),
        (keyringcontract::clear(p(S), entry), Mode::App),
        (keyringcontract::default_locked(b), Mode::App),
        (keyringcontract::search(b, entry), Mode::App),
        (walletcontract::read(p(Q), "kdewallet", entry), Mode::Plasma),
        (
            walletcontract::write(p(Q), "kdewallet", entry),
            Mode::Plasma,
        ),
        (
            walletcontract::is_enabled(p("/usr/bin/qdbus6")),
            Mode::Plasma,
        ),
    ] {
        for m in [Mode::App, Mode::Plasma] {
            assert_eq!(ok(&argv, m), m == mode, "{argv:?}");
        }
        // Not by a name on PATH either.
        let mut relative = argv;
        relative[0] = Path::new(&relative[0]).file_name().unwrap().to_owned();
        assert!(!ok(&relative, mode), "{relative:?}");
    }
}

/// `-config` only in the two shapes that need it, once, and only with the path this run
/// computed.
#[test]
fn only_the_computed_config_may_be_named() {
    for shape in slot_shapes() {
        let at = shape.iter().position(|w| w == "-config").unwrap();
        for config in [None, Some(p("/data/hearthwire/vault/gocryptfs.conf"))] {
            let known = Known { config, ..known() };
            assert_eq!(check(&shape, Mode::Plasma, known), Err(OS_ERROR));
        }
        for (i, other) in [
            (at + 1, "/data/hearthwire/vault-keys/wallet.conf.new"),
            (
                at + 1,
                "/data/hearthwire/vault-keys/../vault-keys/wallet.conf",
            ),
            (at, "-config="),
        ] {
            let mut bad = shape.clone();
            bad[i] = other.into();
            assert!(!ok(&bad, Mode::Plasma), "{other}");
        }
        // After the folders, twice, or without its path.
        let mut last = shape.clone();
        let two: Vec<OsString> = last.drain(at..at + 2).collect();
        last.extend(two);
        assert!(!ok(&last, Mode::Plasma));
        let mut twice = shape.clone();
        twice.splice(at..at, words(&["-config", SLOT]));
        assert!(!ok(&twice, Mode::Plasma));
        let mut cut = shape.clone();
        cut.remove(at + 1);
        assert!(!ok(&cut, Mode::Plasma));
        // The key never opens the folder's own config, nor changes it.
        let mut none = shape;
        none.drain(at..at + 2);
        assert!(!ok(&none, Mode::Plasma));
    }
    for (n, shape) in shapes(K)[..3].iter().enumerate() {
        for (place, at) in [("first", 1), ("last", shape.len())] {
            let mut bad = shape.clone();
            bad.splice(at..at, words(&["-config", SLOT]));
            assert!(!ok(&bad, Mode::Plasma), "shape {n}, {place}");
        }
    }
}

/// 1.x test_extpass_may_only_be_the_exact_wallet_read, and never the staged entry.
#[test]
fn a_slot_is_opened_by_the_one_wallet_read_only() {
    let mount = |ask: &[OsString]| slot_mount(p(G), p(SLOT), ask, p(C), p(M));
    let read = walletcontract::read(p(Q), "kdewallet", walletcontract::ENTRY);
    assert!(ok(&mount(&read), Mode::Plasma));
    let staged = walletcontract::read(p(Q), "kdewallet", walletcontract::ENTRY_NEW);
    let write = walletcontract::write(p(Q), "kdewallet", walletcontract::ENTRY);
    let relative = walletcontract::read(p("kwallet-query"), "kdewallet", walletcontract::ENTRY);
    let option = walletcontract::read(p(Q), "--help", walletcontract::ENTRY);
    let keygen = walletcontract::keygen(p("/usr/bin/openssl"));
    let question = walletcontract::is_enabled(p("/usr/bin/qdbus6"));
    let dialog = dialog(p(K), "--password", PROMPT_UNLOCK);
    for ask in [
        staged,
        write,
        relative,
        option,
        keygen,
        question,
        dialog,
        Vec::new(),
    ] {
        assert!(!ok(&mount(&ask), Mode::Plasma), "{ask:?}");
    }
    for i in 0..read.len() {
        let mut bad = read.clone();
        bad[i] = "x".into();
        assert_eq!(ok(&mount(&bad), Mode::Plasma), i == 5, "word {i}");
        bad.remove(i);
        assert!(!ok(&mount(&bad), Mode::Plasma), "word {i}");
    }
}

/// What a tool prints is taken only from these: never from one that may print a key.
#[test]
fn only_a_question_may_be_answered() {
    let asks = |argv: &[OsString], mode| check_question(argv, mode).is_ok();
    let d = p("/usr/bin/qdbus6");
    assert!(asks(&words(&[G, "-version"]), Mode::App));
    assert!(asks(&walletcontract::open(d, "kdewallet"), Mode::Plasma));
    assert!(!asks(&walletcontract::open(d, "kdewallet"), Mode::App));
    let b = p("/usr/bin/busctl");
    for argv in [
        keyringcontract::default_locked(b),
        keyringcontract::search(b, walletcontract::ENTRY),
    ] {
        assert!(asks(&argv, Mode::App) && !asks(&argv, Mode::Plasma));
    }
    let entry = walletcontract::ENTRY;
    for (name, argv) in [
        ("lookup", keyringcontract::lookup(p(S), entry)),
        ("store", keyringcontract::store(p(S), entry)),
        ("clear", keyringcontract::clear(p(S), entry)),
        ("keygen", walletcontract::keygen(p("/usr/bin/openssl"))),
        ("the app's dialog", shapes(ASKPASS_PATH)[3].clone()),
    ] {
        assert!(!asks(&argv, Mode::App), "{name}");
    }
    for (name, argv) in [
        ("read", walletcontract::read(p(Q), "kdewallet", entry)),
        ("write", walletcontract::write(p(Q), "kdewallet", entry)),
        ("keygen", walletcontract::keygen(p("/usr/bin/openssl"))),
        ("mount", shapes(K)[1].clone()),
        ("kdialog", shapes(K)[3].clone()),
        ("mount with a slot", slot_shapes()[0].clone()),
        ("unmount", unmount(p("/usr/bin/fusermount3"), p(M))),
    ] {
        assert!(!asks(&argv, Mode::Plasma), "{name}");
    }
}

/// Each front end has its own dialog: an absolute kdialog, or the one fixed program.
#[test]
fn each_front_end_uses_its_own_dialog_only() {
    for (dialog, plasma, app) in [
        (K, true, false),
        ("/opt/bin/kdialog", true, false),
        ("kdialog", false, false),
        (ASKPASS_PATH, false, true),
        ("/tmp/hearthwire-askpass", false, false),
        ("hearthwire-askpass", false, false),
        ("/bin/sh", false, false),
    ] {
        for (i, shape) in shapes(dialog).iter().enumerate() {
            assert_eq!(ok(shape, Mode::Plasma), plasma, "{dialog} {i}");
            assert_eq!(ok(shape, Mode::App), app, "{dialog} {i}");
        }
    }
}

/// 1.x test_exit_code_table_matches_the_measured_contract.
#[test]
fn the_measured_exit_codes() {
    use Phase::{Init, Mount, Passwd, Rekey, SlotMount};
    for (phase, table, other) in [
        (Init, &[(6, "exists"), (9, "cancelled")][..], "init-failed"),
        (
            Mount,
            &[
                (6, "absent"),
                (9, "cancelled"),
                (10, "mount-failed"),
                (11, "absent"),
                (12, "wrong-passphrase"),
                (19, "mount-failed"),
            ],
            "mount-failed",
        ),
        (
            Passwd,
            &[
                (6, "absent"),
                (9, "cancelled"),
                (11, "absent"),
                (12, "wrong-passphrase"),
            ],
            "os-error",
        ),
        (
            SlotMount,
            &[
                (6, "absent"),
                (9, "wallet-failed"),
                (11, "not-set-up"),
                (12, "wallet-mismatch"),
            ],
            "mount-failed",
        ),
        (
            Rekey,
            &[
                (6, "absent"),
                (9, "cancelled"),
                (11, "absent"),
                (12, "wrong-passphrase"),
            ],
            "wallet-write-failed",
        ),
    ] {
        for code in -1..=30 {
            let known = table.iter().find(|(c, _)| *c == code);
            let want = known.map_or(other, |(_, word)| word);
            assert_eq!(exit_error(phase, code), want, "{phase:?} {code}");
        }
    }
}

#[test]
fn the_version_line() {
    for good in [
        "gocryptfs v2.6.1; go-fuse",
        "gocryptfs v2.0",
        "gocryptfs v10.1",
    ] {
        assert!(new_enough(good.as_bytes()), "{good}");
    }
    for bad in [
        "",
        "gocryptfs v1.8.0; x",
        "gocryptfs 2.6.1",
        "gocryptfs v",
        "gocryptfs vX.1",
        "gocryptfs v+2.1",
        "gocryptfs v-2.1",
        "x gocryptfs v2.6",
        "gocryptfs v99999999999999999999999.1",
    ] {
        assert!(!new_enough(bad.as_bytes()), "{bad}");
    }
}
