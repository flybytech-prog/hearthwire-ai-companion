//! Plan §2.5: every URL constant in the workspace goes to a declared host, and design
//! test 7: no fixed vendor or updater URL is plain http, whatever the user's http list holds.
//!
//! How the constants are found: a source scan (tests/common) of every string literal in
//! the non-test code under `crates/*/src` (comments, byte strings and `#[cfg(test)]` items
//! are skipped) that contains `http://` or `https://`. The text after the scheme up to the
//! first `/`, `:`, `?` or `#` is the host; a literal with an empty host is a scheme prefix
//! (the URL parser's own `"https://"`), not a URL. The literal arguments of a `concat!`
//! are joined and checked as one literal too (review I3: `concat!("https://", "evil.test")`
//! would otherwise split into a host-less scheme and a bare name). A URL built at run time
//! (`format!`) is not seen; `check_target` before any socket is the real rule. The declared
//! hosts are the `HostSet` values each crate exports; a crate that adds a URL constant must
//! add its `HostSet` to `declared()`.

mod common;

use common::{Tok, non_test, non_test_files, strings};
use hw_core::transport::HostSet;

/// Every crate's declared hosts: 037a adds Claude's and Codex's, 037b Grok's, Cursor's
/// and Copilot's (Antigravity and Devin come in 037c, the updater in 042); each adds its
/// `HostSet` here.
fn declared() -> Vec<HostSet> {
    vec![
        hw_providers::claude::HOSTS,
        hw_providers::codex::HOSTS,
        hw_providers::grok::HOSTS,
        hw_providers::cursor::HOSTS,
        hw_providers::copilot::HOSTS,
        hw_providers::devin::HOSTS,
    ]
}

/// 037a/b: the providers' URL constants are found by the scan and each is in its own
/// provider's set (not only in some set).
#[test]
fn provider_urls_are_in_their_own_host_set() {
    let lits = workspace_literals();
    for (set, urls) in [
        (
            hw_providers::claude::HOSTS,
            &[
                hw_providers::claude::USAGE_URL,
                hw_providers::claude::REFRESH_URL,
            ][..],
        ),
        (
            hw_providers::codex::HOSTS,
            &[
                hw_providers::codex::USAGE_URL,
                hw_providers::codex::REFRESH_URL,
            ],
        ),
        (
            hw_providers::grok::HOSTS,
            &[
                hw_providers::grok::USAGE_URL,
                hw_providers::grok::SETTINGS_URL,
                hw_providers::grok::REFRESH_URL,
            ],
        ),
        (
            hw_providers::cursor::HOSTS,
            &[
                hw_providers::cursor::USAGE_URL,
                hw_providers::cursor::PLAN_URL,
            ],
        ),
        (
            hw_providers::copilot::HOSTS,
            &[hw_providers::copilot::USAGE_URL],
        ),
        (
            hw_providers::devin::HOSTS,
            &[
                hw_providers::devin::USAGE_URL,
                hw_providers::devin::DEFAULT_SERVER,
            ][..],
        ),
    ] {
        for &url in urls {
            assert!(lits.iter().any(|l| l == url), "{url} not found by the scan");
            assert!(violations(&[url.to_owned()], &[set]).is_empty(), "{url}");
        }
    }
}

/// (url literal, why it is refused) for every URL constant outside `declared`.
fn violations(literals: &[String], declared: &[HostSet]) -> Vec<(String, &'static str)> {
    let mut out = Vec::new();
    for lit in literals {
        for (scheme, https) in [("https://", true), ("http://", false)] {
            let mut rest = lit.as_str();
            while let Some(k) = rest.find(scheme) {
                let after = &rest[k + scheme.len()..];
                let host_end = after
                    .find(['/', ':', '?', '#', '"', ' '])
                    .unwrap_or(after.len());
                let host = &after[..host_end];
                rest = &after[host_end..];
                if host.is_empty() {
                    continue;
                }
                if !https {
                    out.push((lit.clone(), "plain http URL constant"));
                } else if !declared.iter().any(|d| d.contains(host)) {
                    out.push((lit.clone(), "host not declared"));
                }
            }
        }
    }
    out
}

/// The string literal arguments of every `concat!( ... )` in the tokens, joined in order
/// (a non-literal argument such as `env!(...)` is left out).
fn concat_literals(toks: &[Tok]) -> Vec<String> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < toks.len() {
        let opens = matches!(&toks[i], Tok::Code(c) if c.trim_end().ends_with("concat!("));
        i += 1;
        if !opens {
            continue;
        }
        let mut joined = String::new();
        while i < toks.len() {
            match &toks[i] {
                Tok::Str(s) => joined.push_str(s),
                Tok::Code(c) if c.contains(')') => break,
                _ => {}
            }
            i += 1;
        }
        out.push(joined);
    }
    out
}

fn literals_of(src: &str) -> Vec<String> {
    let toks = non_test(src);
    let mut out = strings(&toks);
    out.extend(concat_literals(&toks));
    out
}

fn workspace_literals() -> Vec<String> {
    let mut out = Vec::new();
    for f in non_test_files() {
        out.extend(literals_of(&std::fs::read_to_string(&f).unwrap()));
    }
    out
}

#[test]
fn every_url_constant_goes_to_a_declared_host() {
    let lits = workspace_literals();
    assert!(
        lits.len() > 100,
        "the scan found only {} literals",
        lits.len()
    );
    // The URL parser's scheme prefixes are found (and skipped as host-less).
    assert!(lits.iter().any(|l| l == "https://"));
    let bad = violations(&lits, &declared());
    assert!(bad.is_empty(), "{bad:#?}");
}

/// The checker's positive control: an undeclared host, a plain-http constant, a host
/// that only starts like a declared one, all caught; declared https passes.
#[test]
fn the_checker_catches_undeclared_and_plain_http_urls() {
    const SET: HostSet = HostSet {
        owner: "test",
        hosts: &["api.vendor.test"],
    };
    let lits: Vec<String> = [
        "https://api.vendor.test/v1/usage",
        "https://api.vendor.test:443/x?y=1",
        "https://",
        "http://",
        "https://evil.test/v1",
        "http://api.vendor.test/v1",
        "https://api.vendor.test.evil.test/",
        "see https://api.vendor.test/ and https://other.test/",
    ]
    .map(String::from)
    .to_vec();
    let bad = violations(&lits, &[SET]);
    let flagged: Vec<&str> = bad.iter().map(|(l, _)| l.as_str()).collect();
    // concat! pieces are joined (review I3); a declared host in pieces passes.
    let src = r#"const A: &str = concat!("https://", "evil.test", "/x");
const B: &str = concat!("http", "s://api.vendor.test/v1");
const C: &str = concat!("http:", "//", "api.vendor.test/");
"#;
    let joined = literals_of(src);
    assert!(
        joined.contains(&"https://evil.test/x".to_owned()),
        "{joined:?}"
    );
    let bad_c = violations(&joined, &[SET]);
    let flagged_c: Vec<&str> = bad_c.iter().map(|(l, _)| l.as_str()).collect();
    assert_eq!(
        flagged_c,
        ["https://evil.test/x", "http://api.vendor.test/"],
        "{bad_c:?}"
    );
    assert_eq!(
        flagged,
        [
            "https://evil.test/v1",
            "http://api.vendor.test/v1",
            "https://api.vendor.test.evil.test/",
            "see https://api.vendor.test/ and https://other.test/",
        ]
    );
}
