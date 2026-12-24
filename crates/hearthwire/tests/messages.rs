//! Plan §2.5 / design-http-allowlist.md test 15: every message constant is a fixed
//! sentence with no URL, host, path, server text, format placeholder or token-like content.
//!
//! How the constants are found: a source scan (tests/common) of every non-test file under
//! `crates/*/src`, taking each `const NAME: &str = "...";` whose NAME starts with `MSG_`
//! or whose value starts with `hearthwire: ` (the CLI's stderr lines). hw-core and hw-net
//! print nothing themselves (checked below); the CLI writes only these constants.

mod common;

use common::{Tok, code, non_test, non_test_files, str_consts};

/// Why `msg` is not a fixed, safe sentence (None = fine).
fn problem(msg: &str) -> Option<&'static str> {
    if msg.trim().is_empty() {
        return Some("empty");
    }
    if !msg.bytes().all(|b| (0x20..0x7f).contains(&b)) {
        return Some("not printable ASCII");
    }
    if msg.contains("://") || msg.contains("www.") {
        return Some("a URL");
    }
    if msg.contains(['{', '}']) {
        return Some("a format placeholder");
    }
    if msg.contains(['/', '\\', '~']) {
        return Some("a path");
    }
    if msg.contains('@') {
        return Some("an address");
    }
    let b = msg.as_bytes();
    // A name: `x.y` with a letter on one side ("2.0", a version, is fine).
    if b.windows(3).any(|w| {
        w[1] == b'.'
            && w[0].is_ascii_alphanumeric()
            && w[2].is_ascii_alphanumeric()
            && (w[0].is_ascii_alphabetic() || w[2].is_ascii_alphabetic())
    }) {
        return Some("a host name");
    }
    // An address: `d.d.d`.
    if b.windows(5).any(|w| {
        w[0].is_ascii_digit()
            && w[1] == b'.'
            && w[2].is_ascii_digit()
            && w[3] == b'.'
            && w[4].is_ascii_digit()
    }) {
        return Some("an address");
    }
    for word in msg.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-')) {
        let digits = word.bytes().filter(u8::is_ascii_digit).count();
        if word.len() >= 20 || (word.len() >= 8 && digits >= 3) || digits >= 4 {
            return Some("token-like");
        }
    }
    for p in [
        "sk-", "ghp_", "gho_", "eyJ", "Bearer", "token=", "key=", "AKIA",
    ] {
        if msg.contains(p) {
            return Some("a token prefix");
        }
    }
    None
}

fn messages() -> Vec<(String, String, String)> {
    let mut out = Vec::new();
    for f in non_test_files() {
        let src = std::fs::read_to_string(&f).unwrap();
        for (name, value) in str_consts(&non_test(&src)) {
            if name.starts_with("MSG_") || value.starts_with("hearthwire: ") {
                out.push((f.display().to_string(), name, value));
            }
        }
    }
    out
}

#[test]
fn every_message_constant_is_a_safe_fixed_sentence() {
    let msgs = messages();
    // The scan really finds them (a broken scan must not pass with nothing to check).
    assert!(
        msgs.len() >= 35,
        "only {} message constants found",
        msgs.len()
    );
    for need in [
        "MSG_NET_REDIRECT",
        "MSG_NET_PLAIN_HTTP",
        "MSG_ALLOW_INVALID",
        "MSG_STORAGE_SYMLINK",
        "MSG_LOCK_TIMEOUT",
        "MSG_JSON_TOO_DEEP",
    ] {
        assert!(msgs.iter().any(|(_, n, _)| n == need), "{need} not found");
    }
    let bad: Vec<_> = msgs
        .iter()
        .filter_map(|(f, n, v)| problem(v).map(|why| format!("{f}: {n} = {v:?}: {why}")))
        .collect();
    assert!(bad.is_empty(), "{bad:#?}");
}

/// The checker's own positive control: each kind of leak is caught.
#[test]
fn the_checker_catches_leaks() {
    for leak in [
        "",
        "fetch https://api.example failed",
        "bad host api.vendor.example",
        "could not open {path}",
        "file ~/.claude missing",
        "file /etc/passwd missing",
        "user me@example",
        "token ghp_abcdefghij",
        "got sk-proj-abc",
        "header Bearer x",
        "id 0123456789abcdef0123",
        "code a1b2c3d4e5",
        "port 11434 closed",
        "listener 10.0.0.1 refused",
        "non-ascii \u{e9}",
    ] {
        assert!(problem(leak).is_some(), "{leak:?} passed");
    }
    assert_eq!(problem("redirect refused"), None);
    assert_eq!(
        problem("hearthwire: --schema applies to usage runs only"),
        None
    );
}

/// hw-core, hw-net and hw-providers never print: their errors are values with fixed
/// sentences (037: the providers' readings).
#[test]
fn the_libraries_print_nothing() {
    let mut seen = 0;
    for f in non_test_files() {
        let s = f.display().to_string();
        if !(s.contains("/crates/hw-core/")
            || s.contains("/crates/hw-net/")
            || s.contains("/crates/hw-providers/"))
        {
            continue;
        }
        seen += usize::from(s.contains("/crates/hw-providers/"));
        let c = code(&non_test(&std::fs::read_to_string(&f).unwrap()));
        for p in [
            "println!",
            "eprintln!",
            "print!",
            "eprint!",
            "dbg!",
            "stderr()",
            "stdout()",
        ] {
            assert!(!c.contains(p), "{s}: {p}");
        }
    }
    assert!(seen >= 8, "only {seen} hw-providers files scanned");
}

/// A sentence-like literal: starts with a capital letter, has a space, ends with `.`.
fn sentence_like(lit: &str) -> bool {
    lit.starts_with(|c: char| c.is_ascii_uppercase()) && lit.contains(' ') && lit.ends_with('.')
}

/// 037: every sentence the providers can show is a vocabulary sentence (hw-contract
/// `SENTENCES`): a source scan of every string literal in hw-providers' non-test code.
/// `Message::fixed` refuses any other text, so a typo would silently drop the message;
/// this test makes it loud. No literal is built with `format!` into a message: the two
/// templates go through `Message::usage_request_failed` / `token_refresh_failed` only.
#[test]
fn provider_sentences_are_vocabulary_sentences() {
    let mut found = 0;
    for f in non_test_files() {
        let s = f.display().to_string();
        if !s.contains("/crates/hw-providers/") {
            continue;
        }
        let toks = non_test(&std::fs::read_to_string(&f).unwrap());
        for lit in common::strings(&toks) {
            if sentence_like(&lit) {
                found += 1;
                assert!(
                    hw_contract::vocab::SENTENCES.contains(&lit.as_str()),
                    "{s}: {lit:?} is not a vocabulary sentence"
                );
            }
        }
        let c = code(&toks);
        assert!(
            !c.contains("Message::parse"),
            "{s}: a message parsed from text"
        );
    }
    assert!(found >= 25, "only {found} provider sentences found");
}

/// Every `message()` in hw-core and hw-net returns a constant: no string literal and no
/// `format!` inside a `fn message` body.
#[test]
fn message_functions_return_constants() {
    let mut found = 0;
    for f in non_test_files() {
        let s = f.display().to_string();
        if !(s.contains("/crates/hw-core/") || s.contains("/crates/hw-net/")) {
            continue;
        }
        let toks = non_test(&std::fs::read_to_string(&f).unwrap());
        let mut inside = false;
        let mut depth = 0i32;
        for t in &toks {
            match t {
                Tok::Code(c) => {
                    let mut rest = c.as_str();
                    if !inside && let Some(k) = rest.find("fn message(") {
                        inside = true;
                        depth = 0;
                        found += 1;
                        rest = &rest[k..];
                    }
                    if inside {
                        assert!(!rest.contains("format!"), "{s}: format! in message()");
                        for ch in rest.chars() {
                            match ch {
                                '{' => depth += 1,
                                '}' => {
                                    depth -= 1;
                                    if depth == 0 {
                                        inside = false;
                                        break;
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                }
                Tok::Str(lit) if inside => panic!("{s}: a literal {lit:?} in message()"),
                _ => {}
            }
        }
    }
    assert!(found >= 6, "only {found} message() functions found");
}
