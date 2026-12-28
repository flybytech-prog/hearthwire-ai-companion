//! 1.x tests/test_walletkey.py: the argv shapes of the KDE Wallet tools and their guard.

use super::*;

const D: &str = "/usr/bin/qdbus6";
const Q: &str = "/usr/bin/kwallet-query";
const O: &str = "/usr/bin/openssl";
const W: &str = "my wallet";

fn p(s: &str) -> &Path {
    Path::new(s)
}

fn words(line: &[&str]) -> Vec<OsString> {
    line.iter().map(OsString::from).collect()
}

/// 1.x test_argv_guard_accepts_the_contract_shapes.
#[test]
fn the_exact_command_lines() {
    let kwalletd = ["org.kde.kwalletd6", "/modules/kwalletd6"];
    let secrets = "org.freedesktop.secrets";
    let new = "encrypted-chat-folder.new";
    let real = "encrypted-chat-folder";
    let call = |method: &'static str, rest: &[&'static str]| {
        [&[D], &kwalletd[..], &[method], rest].concat()
    };
    let shapes = [
        (keygen(p(O)), vec![O, "rand", "-hex", "32"]),
        (
            write(p(Q), W, new),
            vec![Q, "--folder", "Hearthwire", "--write-password", new, W],
        ),
        (
            read(p(Q), W, real),
            vec![Q, "--folder", "Hearthwire", "--read-password", real, W],
        ),
        (is_enabled(p(D)), call("org.kde.KWallet.isEnabled", &[])),
        (local_wallet(p(D)), call("org.kde.KWallet.localWallet", &[])),
        (
            key_does_not_exist(p(D), W, real),
            call("org.kde.KWallet.keyDoesNotExist", &[W, "Hearthwire", real]),
        ),
        (
            open(p(D), W),
            call("org.kde.KWallet.open", &[W, "0", "Hearthwire"]),
        ),
        (
            remove_entry(p(D), "7", new),
            call(
                "org.kde.KWallet.removeEntry",
                &["7", "Hearthwire", new, "Hearthwire"],
            ),
        ),
        (
            close(p(D), "7"),
            call("org.kde.KWallet.close", &["7", "false", "Hearthwire"]),
        ),
        (
            collection_label(p(D), DEFAULT_COLLECTION),
            vec![
                D,
                secrets,
                "/org/freedesktop/secrets/aliases/default",
                "Label",
            ],
        ),
        (
            collection_locked(p(D), &collection("kdewallet").unwrap()),
            vec![
                D,
                secrets,
                "/org/freedesktop/secrets/collection/kdewallet",
                "Locked",
            ],
        ),
    ];
    for (got, want) in shapes {
        assert_eq!(got, words(&want));
        assert!(fits(&got), "{want:?}");
        // One word more, one less, another one: refused, but for a name of the user's.
        for i in 1..got.len() {
            let mut bad = got.clone();
            bad[i] = "-x".into();
            assert!(!fits(&bad), "{want:?}: word {i}");
        }
        assert!(!fits(&[&got[..], &words(&["x"])].concat()));
        assert!(!fits(&got[..got.len() - 1]));
    }
}

/// 1.x test_argv_guard_refuses_other_shapes.
#[test]
fn the_guard_refuses_everything_else() {
    let k = "org.kde.kwalletd6";
    let m = "/modules/kwalletd6";
    let e = "encrypted-chat-folder";
    let f = "Hearthwire";
    for bad in [
        &[][..],
        &["/bin/sh", "-c", "true"],
        &["/usr/bin/qdbus", k, m, "org.kde.KWallet.isEnabled"],
        &[D, k, m, "isEnabled"],
        &[D, k, m, "org.kde.KWallet.readPassword", "7", f, e, f],
        &[D, k, m, "org.kde.KWallet.wallets"],
        &[D, k, m, "org.kde.KWallet.close", "7", "true", f],
        &[D, k, m, "org.kde.KWallet.open", W, "1", f],
        &[D, k, m, "org.kde.KWallet.removeEntry", "-1", f, e, f],
        &[
            D,
            k,
            m,
            "org.kde.KWallet.removeEntry",
            "7",
            "Passwords",
            e,
            f,
        ],
        &[D, k, m, "org.kde.KWallet.removeEntry", "7", f, "other", f],
        &[D, k, m, "org.kde.KWallet.keyDoesNotExist", "a/b", f, e],
        &[D, k, "/other", "org.kde.KWallet.isEnabled"],
        &[D, "org.freedesktop.secrets", DEFAULT_COLLECTION, "Unlock"],
        &[
            D,
            "org.freedesktop.secrets",
            "/org/freedesktop/secrets/collection/a/b",
            "Locked",
        ],
        &[
            D,
            "org.freedesktop.secrets",
            "/org/freedesktop/secrets",
            "Label",
        ],
        // Another folder of the wallet, also the one 1.x moved the data of 1.0 from.
        &[Q, "--folder", "Passwords", "--read-password", e, W],
        &[Q, "--folder", f, "--read-password", "other", W],
        &[Q, "--folder", f, "--list-entries", e, W],
        &[Q, "-f", f, "-r", e, W],
        &[O, "rand", "-hex", "16"],
        &[O, "rand", "-out", "/tmp/x", "32"],
    ] {
        assert!(!fits(&words(bad)), "{bad:?}");
    }
}

/// 1.x test_argv_guard_accepts_exactly_the_two_qdbus_names.
#[test]
fn both_names_of_qdbus_and_no_other() {
    for (name, good) in [
        ("/usr/bin/qdbus6", true),
        ("/usr/lib64/qt6/bin/qdbus-qt6", true),
        ("/usr/bin/qdbus", false),
        ("/usr/bin/qdbus-qt5", false),
        ("/usr/bin/qdbus6.sh", false),
    ] {
        assert_eq!(fits(&is_enabled(p(name))), good, "{name}");
        assert_eq!(is_qdbus(OsStr::new(name)), good, "{name}");
    }
}

#[test]
fn names_and_handles() {
    let long = "x".repeat(64);
    for (name, good) in [
        ("kdewallet", true),
        ("My wallet.2_a-b", true),
        (&*long, true),
        ("", false),
        (&*format!("{long}x"), false),
        ("-x", false),
        ("a/b", false),
        ("a\nb", false),
        ("ä", false),
    ] {
        assert_eq!(is_wallet(name), good, "{name:?}");
    }
    for (handle, good) in [
        ("0", true),
        ("1804289383", true),
        ("", false),
        ("-1", false),
        ("+1", false),
        ("18042893831", false),
        ("7 ", false),
    ] {
        assert_eq!(is_handle(handle), good, "{handle:?}");
    }
    for (name, there) in [
        ("kdewallet", true),
        ("a_1", true),
        ("", false),
        ("my wallet", false),
        ("a-b", false),
        ("a/b", false),
        ("..", false),
    ] {
        assert_eq!(collection(name).is_some(), there, "{name:?}");
    }
}

/// gocryptfs makes `--X` of a `-X` in an `-extpass` word.
#[test]
fn the_unlock_read_has_no_single_dash_word() {
    for word in read(p(Q), W, ENTRY) {
        let word = word.to_str().unwrap();
        assert!(!word.starts_with('-') || word.starts_with("--"), "{word}");
    }
}
