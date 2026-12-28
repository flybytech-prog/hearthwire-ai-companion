//! 1.x tests/test_vault.py and test_vault_app_mode.py: the argv shapes, the guard before
//! every start, the exit codes and the version line.

use super::*;
use hw_desktop::base::Fail;

const G: &str = "/usr/bin/gocryptfs";
const K: &str = "/usr/bin/kdialog";
const OWN: &str = "/usr/bin/hearthwire";
const C: &str = "/data/hearthwire/vault";
const M: &str = "/run/hearthwire/vault";
const MARKER: &str = "/run/hearthwire/passwd.status";

fn p(s: &str) -> &Path {
    Path::new(s)
}

fn words(line: &[&str]) -> Vec<OsString> {
    line.iter().map(OsString::from).collect()
}

fn ok(argv: &[OsString], mode: Mode) -> bool {
    match check(argv, mode, Some(p(OWN))) {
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
        &["/usr/bin/secret-tool", "lookup"],
        &["/usr/bin/openssl", "rand", "-hex", "32"],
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
    assert_eq!(check(&relay, Mode::Plasma, None), Err(OS_ERROR));
    assert_eq!(check(&relay, Mode::Plasma, Some(p("/x"))), Err(OS_ERROR));
    let other = passwd(p(G), p(OWN), p("/run/hearthwire/vault.lock"), p(K), p(C));
    assert!(!ok(&other, Mode::Plasma));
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
    use Phase::{Init, Mount, Passwd};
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
