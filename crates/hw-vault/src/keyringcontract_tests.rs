//! 1.x tests/test_secretkey.py: the argv shapes of the Secret Service's tools, their guard,
//! and busctl's answers.

use super::*;

const S: &str = "/usr/bin/secret-tool";
const B: &str = "/usr/bin/busctl";
const O: &str = "/usr/bin/openssl";
const HOME: &str = "/org/freedesktop/secrets/collection/Default_5fkeyring";

fn p(s: &str) -> &Path {
    Path::new(s)
}

fn words(line: &[&str]) -> Vec<OsString> {
    line.iter().map(OsString::from).collect()
}

/// Every shape, for both items.
fn shapes() -> Vec<Vec<OsString>> {
    let mut all = vec![walletcontract::keygen(p(O)), default_locked(p(B))];
    for item in ENTRIES {
        all.extend([
            store(p(S), item),
            lookup(p(S), item),
            clear(p(S), item),
            search(p(B), item),
        ]);
    }
    all
}

/// 1.x test_the_argv_shapes_are_the_contract.
#[test]
fn the_exact_command_lines() {
    for item in ["encrypted-chat-folder", "encrypted-chat-folder.new"] {
        let ours = ["application", "hearthwire", "item", item];
        let label = "--label=Hearthwire encrypted chat folder";
        assert_eq!(
            store(p(S), item),
            words(&[&[S, "store", label], &ours[..]].concat())
        );
        assert_eq!(
            lookup(p(S), item),
            words(&[&[S, "lookup"], &ours[..]].concat())
        );
        assert_eq!(
            clear(p(S), item),
            words(&[&[S, "clear"], &ours[..]].concat())
        );
        let call = [
            B,
            "--user",
            "--timeout=2",
            "call",
            "org.freedesktop.secrets",
            "/org/freedesktop/secrets",
            "org.freedesktop.Secret.Service",
            "SearchItems",
            "a{ss}",
            "2",
        ];
        assert_eq!(search(p(B), item), words(&[&call[..], &ours[..]].concat()));
    }
    assert_eq!(
        default_locked(p(B)),
        words(&[
            B,
            "--user",
            "--timeout=2",
            "get-property",
            "org.freedesktop.secrets",
            "/org/freedesktop/secrets/aliases/default",
            "org.freedesktop.Secret.Collection",
            "Locked",
        ])
    );
    for shape in shapes() {
        assert!(fits(&shape), "{shape:?}");
    }
}

/// 1.x test_check_argv_takes_only_the_contract.
#[test]
fn the_guard_refuses_everything_else() {
    for shape in shapes() {
        let last = shape.len() - 1;
        for i in 0..=last {
            let mut other = shape.clone();
            other[i] = "x".into();
            assert!(!fits(&other), "word {i} of {shape:?}");
            let mut less = shape.clone();
            less.remove(i);
            assert!(!fits(&less), "word {i} of {shape:?}");
            let mut more = shape.clone();
            more.insert(i + 1, "--all".into());
            assert!(!fits(&more), "after {i} of {shape:?}");
        }
    }
    for bad in [
        &[][..],
        &[S],
        &[S, "search", "application", "hearthwire"],
        &[S, "search", "application", "hearthwire", "item", ENTRY],
        &[S, "lookup", "application", "other", "item", ENTRY],
        &[S, "lookup", "application", "hearthwire", "item", "other"],
        &[S, "lock"],
        &[B, "--user", "monitor"],
        &[
            "/usr/bin/kwallet-query",
            "lookup",
            "application",
            "hearthwire",
            "item",
            ENTRY,
        ],
        &["/bin/sh", "-c", "true"],
    ] {
        assert!(!fits(&words(bad)), "{bad:?}");
    }
}

/// gocryptfs may run the lookup of the real item only; no word of it starts with a dash.
#[test]
fn the_one_lookup_that_unlocks() {
    let real = lookup(p(S), ENTRY);
    assert!(is_unlock_lookup(&real));
    assert!(!real.iter().any(|w| w.as_encoded_bytes().starts_with(b"-")));
    assert!(!is_unlock_lookup(&lookup(p("secret-tool"), ENTRY)));
    assert!(!is_unlock_lookup(&[]));
    for shape in shapes().into_iter().filter(|s| *s != real) {
        assert!(!is_unlock_lookup(&shape), "{shape:?}");
    }
}

/// 1.x test_locked_takes_only_a_boolean.
#[test]
fn a_boolean_is_exactly_that() {
    assert_eq!(boolean("b true\n"), Some(true));
    assert_eq!(boolean("b false\n"), Some(false));
    for bad in [
        "",
        "b",
        "true",
        "b maybe",
        "b  true",
        "b true extra",
        "s false",
        "b TRUE",
        "b true b false",
    ] {
        assert_eq!(boolean(bad), None, "{bad}");
    }
}

/// 1.x test_search_items_counts_both_groups and test_item_paths_lists_both_groups.
#[test]
fn the_items_of_both_groups() {
    let (a, b) = (format!("{HOME}/4"), format!("{HOME}/5"));
    let both = [a.clone(), b.clone()];
    for (answer, unlocked, locked) in [
        ("aoao 0 0\n".to_owned(), &[][..], &[][..]),
        (format!("aoao 1 \"{a}\" 0"), &both[..1], &[]),
        (format!("aoao 0 1 \"{b}\"\n"), &[], &both[1..]),
        (format!("aoao 1 \"{a}\" 1 \"{b}\""), &both[..1], &both[1..]),
        (format!("aoao 2 \"{a}\" \"{b}\" 0"), &both, &[]),
    ] {
        let (unlocked, locked) = (unlocked.to_vec(), locked.to_vec());
        let want = Items { unlocked, locked };
        assert_eq!(items(&answer), Some(want), "{answer}");
    }
    let long = format!("aoao 1 \"{HOME}/{}\" 0", "x".repeat(256));
    for bad in [
        "",
        "aoao",
        "aoao 1",
        "aoao 0",
        "aoao 1 0",
        "aoao 0 0 extra",
        "ao 0",
        "aoao -1 0",
        "aoao +0 0",
        "aoao 1 \"/elsewhere/4\" 0",
        "aoao 1 \"/org/freedesktop/secrets/collection/a/b/c\" 0",
        "aoao 1 \"/org/freedesktop/secrets/collection/a\" 0",
        "aoao 1 \"/org/freedesktop/secrets/collection//4\" 0",
        "aoao 1 \"/org/freedesktop/secrets/collection/../4\" 0",
        "aoao 1 /org/freedesktop/secrets/collection/a/4 0",
        "aoao 99999999999999999999 0",
        "aoao 18446744073709551615 0",
        &format!("aoao 2 \"{a}\" 0"),
        &format!("aoao 1 \"{a} 0"),
        &long,
    ] {
        assert_eq!(items(bad), None, "{bad}");
    }
}

/// 1.x test_collection_path_escapes_as_libsecret_does.
#[test]
fn the_name_of_a_keyring_in_a_path() {
    for (name, path) in [
        ("Default_keyring", "Default_5fkeyring"),
        ("login", "login"),
        ("a-b.c", "a_2db_2ec"),
        ("_", "_5f"),
    ] {
        let want = format!("/org/freedesktop/secrets/collection/{path}/");
        assert_eq!(collection(name), want);
    }
}

#[test]
fn only_one_item_in_one_keyring_is_ours() {
    let item = |i: &&str| format!("/org/freedesktop/secrets/collection/{i}");
    for (staged, real, want) in [
        (&["a/2"][..], &[][..], true),
        (&["a/2"], &["a/1"], true),
        (&["a/2"], &["ab/1"], false),
        (&["a/2"], &["a/1", "a/3"], false),
        (&["a/2"], &["a/1", "b/1"], false),
        (&["a/2", "b/2"], &[], false),
        (&["a/2", "a/3"], &["a/1"], false),
        (&[], &[], false),
        (&[], &["a/1"], false),
    ] {
        let paths = |all: &[&str]| all.iter().map(item).collect::<Vec<_>>();
        let said = is_unambiguous(&paths(staged), &paths(real));
        assert_eq!(said, want, "{staged:?} {real:?}");
    }
}
