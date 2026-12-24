//! Plan §2.5: every URL constant in the workspace goes to a declared host, and design
//! test 7: no fixed vendor or updater URL is plain http, whatever the user's http list holds.
//!
//! How the constants are found: a source scan (tests/common) of every string literal in
//! the non-test code under `crates/*/src` (comments, byte strings and `#[cfg(test)]` items
//! are skipped) that contains `http://` or `https://`. The text after the scheme up to the
//! first `/`, `:`, `?` or `#` is the host; a literal with an empty host is a scheme prefix
//! (the URL parser's own `"https://"`), not a URL. The declared hosts are the `HostSet`
//! values each crate exports; a crate that adds a URL constant must add its `HostSet` to
//! `declared()`.

mod common;

use common::{non_test, non_test_files, strings};
use hw_core::transport::HostSet;

/// Every crate's declared hosts. 036: no crate has a URL constant yet (the providers come
/// in 037, the updater in 042); each adds its `HostSet` here.
fn declared() -> Vec<HostSet> {
    Vec::new()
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

fn workspace_literals() -> Vec<String> {
    let mut out = Vec::new();
    for f in non_test_files() {
        out.extend(strings(&non_test(&std::fs::read_to_string(&f).unwrap())));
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
