//! Workspace rules that cargo itself does not enforce (task 032 plan §2.1, §3; task 034).
//! Each rule has a mutation proof in .claude/work/tasks/034-toolchain/build.md.
//!
//! Plain text checks on purpose: no TOML crate is approved, and every file read here is
//! small and written by us (Cargo.lock by cargo).

use std::fs;
use std::path::{Path, PathBuf};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn read(rel: &str) -> String {
    fs::read_to_string(root().join(rel)).unwrap_or_else(|e| panic!("read {rel}: {e}"))
}

/// The body of `[name]` up to the next table header (empty when absent).
fn table<'a>(text: &'a str, name: &str) -> &'a str {
    let head = format!("\n[{name}]\n");
    let Some(i) = format!("\n{text}").find(&head) else {
        return "";
    };
    let body = &text[i + head.len() - 1..];
    let end = body.find("\n[").map_or(body.len(), |j| j + 1);
    &body[..end]
}

/// `key = value` lines of a table body, comments and blank lines dropped.
fn entries(body: &str) -> Vec<(String, String)> {
    body.lines()
        .map(|l| l.split('#').next().unwrap_or("").trim())
        .filter(|l| !l.is_empty())
        .filter_map(|l| l.split_once('='))
        .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
        .collect()
}

fn crates() -> Vec<(String, PathBuf)> {
    let mut v: Vec<_> = fs::read_dir(root().join("crates"))
        .expect("crates/")
        .map(|e| e.expect("entry").path())
        .filter(|p| p.join("Cargo.toml").is_file())
        .map(|p| (p.file_name().unwrap().to_string_lossy().into_owned(), p))
        .collect();
    v.sort();
    v
}

/// The crate root source files (lib.rs and every [[bin]] main.rs).
fn crate_roots(dir: &Path) -> Vec<PathBuf> {
    ["src/lib.rs", "src/main.rs"]
        .iter()
        .map(|r| dir.join(r))
        .filter(|p| p.is_file())
        .collect()
}

const UNSAFE_CRATE: &str = "hw-sys";

/// Plan §2.1: exactly these crates, no more and no fewer.
#[test]
fn workspace_has_the_planned_crates() {
    let names: Vec<String> = crates().into_iter().map(|(n, _)| n).collect();
    assert_eq!(
        names,
        [
            "hearthwire",
            "hearthwire-update-root",
            "hw-contract",
            "hw-core",
            "hw-desktop",
            "hw-net",
            "hw-providers",
            "hw-sys",
            "hw-update",
            "hw-vault"
        ]
    );
}

/// 033 decision 2: hw-sys is the only crate where unsafe code is allowed. Every other crate
/// forbids it twice: the workspace lint table and `#![forbid(unsafe_code)]` in each root.
#[test]
fn unsafe_code_is_forbidden_everywhere_but_hw_sys() {
    let ws = read("Cargo.toml");
    let lints = entries(table(&ws, "workspace.lints.rust"));
    assert!(
        lints.contains(&("unsafe_code".into(), "\"forbid\"".into())),
        "[workspace.lints.rust] must forbid unsafe_code"
    );
    for (name, dir) in crates() {
        let manifest = fs::read_to_string(dir.join("Cargo.toml")).unwrap();
        let roots = crate_roots(&dir);
        assert!(!roots.is_empty(), "{name}: no src/lib.rs or src/main.rs");
        if name == UNSAFE_CRATE {
            continue;
        }
        assert_eq!(
            entries(table(&manifest, "lints")),
            [("workspace".to_string(), "true".to_string())],
            "{name}: [lints] must be exactly `workspace = true`"
        );
        assert!(
            !manifest.contains("[lints.rust]") && !manifest.contains("[lints.clippy]"),
            "{name}: own lint tables are for hw-sys only"
        );
        for r in roots {
            let src = fs::read_to_string(&r).unwrap();
            let attrs: Vec<&str> = src
                .lines()
                .map(str::trim)
                .filter(|l| l.starts_with("#!["))
                .collect();
            assert!(
                attrs.contains(&"#![forbid(unsafe_code)]"),
                "{}: missing #![forbid(unsafe_code)]",
                r.display()
            );
        }
    }
}

/// hw-sys keeps the unsafe-specific denials, and holds no FFI to a library (round 3: the
/// libfido2 fallback is gone; nothing links libfido2 at build or link time).
#[test]
fn hw_sys_lints_and_no_library_ffi() {
    let dir = root().join("crates").join(UNSAFE_CRATE);
    let manifest = fs::read_to_string(dir.join("Cargo.toml")).unwrap();
    assert!(
        table(&manifest, "lints").is_empty(),
        "hw-sys must not take the workspace table (it forbids unsafe)"
    );
    let rust = entries(table(&manifest, "lints.rust"));
    let clippy = entries(table(&manifest, "lints.clippy"));
    for (k, v) in [
        ("unsafe_op_in_unsafe_fn", "deny"),
        ("unused_must_use", "deny"),
    ] {
        assert!(
            rust.contains(&(k.into(), format!("\"{v}\""))),
            "hw-sys lints.rust: {k}"
        );
    }
    for k in [
        "undocumented_unsafe_blocks",
        "missing_safety_doc",
        "multiple_unsafe_ops_per_block",
        "mem_forget",
    ] {
        assert!(
            clippy.contains(&(k.into(), "\"deny\"".into())),
            "hw-sys lints.clippy: {k}"
        );
    }
    assert!(
        !manifest.contains("links"),
        "hw-sys must not declare `links`"
    );
    assert!(
        !dir.join("build.rs").exists(),
        "hw-sys must have no build script"
    );
    let src = fs::read_to_string(dir.join("src/lib.rs")).unwrap();
    for bad in ["#[link", "link(name", "fido2_", "libfido2.so"] {
        assert!(!src.contains(bad), "hw-sys: {bad}");
    }
}

/// Plan §3: crates.io is replaced by vendor/, nothing else is a source, and the build is offline.
#[test]
fn cargo_config_is_vendored_and_offline() {
    let cfg = read(".cargo/config.toml");
    assert_eq!(
        entries(table(&cfg, "source.crates-io")),
        [(
            "replace-with".to_string(),
            "\"vendored-sources\"".to_string()
        )]
    );
    assert_eq!(
        entries(table(&cfg, "source.vendored-sources")),
        [("directory".to_string(), "\"vendor\"".to_string())]
    );
    assert_eq!(
        entries(table(&cfg, "net")),
        [("offline".to_string(), "true".to_string())]
    );
    let headers: Vec<&str> = cfg.lines().filter(|l| l.starts_with('[')).collect();
    assert_eq!(
        headers,
        ["[source.crates-io]", "[source.vendored-sources]", "[net]"],
        "no other source, registry, alias or build override"
    );
    // 034 re-audit L6: the exact content, comments aside. A top-level key before the first
    // header (`include = [...]` pulls in another config file), an `[env]` table, a key in
    // a table, an inline table or a dotted key would all pass the checks above.
    let code: Vec<&str> = cfg
        .lines()
        .map(str::trim_end)
        .filter(|l| !l.trim_start().starts_with('#') && !l.trim().is_empty())
        .collect();
    assert_eq!(
        code,
        [
            "[source.crates-io]",
            "replace-with = \"vendored-sources\"",
            "[source.vendored-sources]",
            "directory = \"vendor\"",
            "[net]",
            "offline = true",
        ],
        ".cargo/config.toml must be exactly the vendored, offline config"
    );
}

/// 034 audit H1: cargo reads `.cargo/config` (no extension) before `.cargo/config.toml`, and
/// cargo-audit reads `.cargo/audit.toml` (L1). So `.cargo/` holds exactly `config.toml`, and
/// no other `.cargo` folder sits anywhere in the tree (cargo looks in every parent of its
/// working directory). vendor/ is checked file by file by tools/verify-vendor.py.
#[test]
fn cargo_dir_holds_only_config_toml() {
    let mut names: Vec<String> = fs::read_dir(root().join(".cargo"))
        .expect(".cargo/")
        .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    assert_eq!(names, ["config.toml"], ".cargo/ must hold only config.toml");
    let meta = fs::symlink_metadata(root().join(".cargo/config.toml")).unwrap();
    assert!(
        meta.file_type().is_file(),
        ".cargo/config.toml must be a regular file"
    );
    let mut stack = vec![root()];
    let mut found = Vec::new();
    while let Some(dir) = stack.pop() {
        for e in fs::read_dir(&dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display())) {
            let e = e.expect("entry");
            let name = e.file_name().to_string_lossy().into_owned();
            let kind = e.file_type().expect("file type");
            if dir == root() && [".git", ".claude", "target", "vendor"].contains(&name.as_str()) {
                continue;
            }
            if name == ".cargo" && dir != root() {
                found.push(e.path());
            } else if kind.is_dir() {
                stack.push(e.path());
            }
        }
    }
    assert!(found.is_empty(), "other .cargo folders: {found:?}");
}

/// Q3 = B (user 2026-12-21): TLS is native-tls on the system OpenSSL. None of the A-path or
/// bundling crates may enter the lock, and every package comes from crates.io with a checksum.
/// (deny.toml repeats the bans for cargo-deny; this test runs offline in every gate.)
#[test]
fn lock_has_only_crates_io_and_no_banned_crate() {
    const BANNED: [&str; 9] = [
        "ring",
        "rustls",
        "rustls-webpki",
        "rustls-native-certs",
        "aws-lc-rs",
        "aws-lc-sys",
        "webpki-roots",
        "webpki-root-certs",
        "openssl-src",
    ];
    let deny = read("deny.toml");
    for b in BANNED {
        assert!(
            deny.contains(&format!("{{ crate = \"{b}\", reason = ")),
            "deny.toml [bans] deny must list {b}"
        );
    }
    for k in [
        "multiple-versions = \"deny\"",
        "unknown-registry = \"deny\"",
        "unknown-git = \"deny\"",
        "allow-git = []",
    ] {
        assert!(deny.contains(&format!("\n{k}\n")), "deny.toml: {k}");
    }
    // 034 audit L4: no decompression (bombs), no cookie store, no charset decoding, no
    // second JSON entry point, no test hooks in ureq.
    let ureq = deny
        .split("\ncrate = \"ureq\"\ndeny = [")
        .nth(1)
        .and_then(|s| s.split(']').next())
        .expect("deny.toml: [[bans.features]] for ureq");
    for f in [
        "rustls",
        "native-tls",
        "vendored",
        "gzip",
        "brotli",
        "cookies",
        "charset",
        "json",
        "_test",
    ] {
        assert!(
            ureq.contains(&format!("\"{f}\"")),
            "deny.toml must ban the ureq feature {f}"
        );
    }
    let lock = read("Cargo.lock");
    let mut names = Vec::new();
    for pkg in lock.split("\n[[package]]\n").skip(1) {
        let e = entries(pkg.split("\n\n").next().unwrap());
        let get = |k: &str| e.iter().find(|(a, _)| a == k).map(|(_, v)| v.clone());
        let name = get("name").expect("name").trim_matches('"').to_string();
        assert!(
            !BANNED.contains(&name.as_str()),
            "banned crate in Cargo.lock: {name}"
        );
        match get("source") {
            None => assert!(
                root().join("crates").join(&name).is_dir(),
                "{name}: no source, but not a workspace crate"
            ),
            Some(s) => {
                assert_eq!(
                    s, "\"registry+https://github.com/rust-lang/crates.io-index\"",
                    "{name}: crates.io only"
                );
                let sum = get("checksum").unwrap_or_default();
                assert_eq!(sum.trim_matches('"').len(), 64, "{name}: checksum");
            }
        }
        names.push(name);
    }
    assert!(
        names.iter().any(|n| n == "native-tls"),
        "Q3 = B: native-tls"
    );
    assert!(
        names.iter().any(|n| n == "openssl-sys"),
        "Q3 = B: openssl-sys"
    );
}

/// 033 M3: caret floors at fixed versions; default features off where the crate has a
/// risky default (ureq: rustls + aws-lc + webpki-roots; rusqlite: none, but never `bundled`).
#[test]
fn dependency_specs_are_caret_floors_without_bundling() {
    let ws = read("Cargo.toml");
    for (name, spec) in entries(table(&ws, "workspace.dependencies")) {
        if spec.contains("path =") {
            continue;
        }
        let v = spec
            .split("version = \"")
            .nth(1)
            .and_then(|s| s.split('"').next())
            .unwrap_or_else(|| panic!("{name}: no version"));
        let parts: Vec<&str> = v.split('.').collect();
        assert!(
            parts.len() == 3 && parts.iter().all(|p| p.parse::<u32>().is_ok()),
            "{name}: `{v}` is not a plain caret floor x.y.z"
        );
        assert!(
            spec.contains("default-features = false"),
            "{name}: default-features = false"
        );
    }
    let mut manifests = vec![ws];
    manifests.extend(
        crates()
            .iter()
            .map(|(_, d)| fs::read_to_string(d.join("Cargo.toml")).unwrap()),
    );
    for m in manifests {
        for bad in [
            "bundled",
            "vendored",
            "rustls",
            "webpki",
            "git =",
            "registry =",
        ] {
            let hit = m
                .lines()
                .map(|l| l.split('#').next().unwrap_or(""))
                .any(|l| l.contains(bad));
            assert!(!hit, "a manifest names `{bad}`");
        }
    }
}

/// Plan §2.2: `test-transport` is off by default, in every crate.
#[test]
fn test_transport_is_never_a_default_feature() {
    for (name, dir) in crates() {
        let m = fs::read_to_string(dir.join("Cargo.toml")).unwrap();
        for (k, v) in entries(table(&m, "features")) {
            if k == "default" {
                assert!(
                    !v.contains("test-transport"),
                    "{name}: default has test-transport"
                );
            }
        }
        assert!(
            !m.contains("default-features = true"),
            "{name}: default-features = true"
        );
    }
}

/// 034 audit M2: a dependency entry that turns test-transport on in another crate would put
/// the fixture transport into the release graph while the helper's own cfg (and so the
/// marker) stays off. Only a `[features]` table may name the feature.
#[test]
fn test_transport_is_named_only_in_features_tables() {
    let mut manifests = vec![("Cargo.toml".to_string(), read("Cargo.toml"))];
    manifests.extend(
        crates()
            .into_iter()
            .map(|(n, d)| (n, fs::read_to_string(d.join("Cargo.toml")).unwrap())),
    );
    for (name, m) in manifests {
        let mut section = String::new();
        for line in m.lines() {
            let code = line.split('#').next().unwrap_or("").trim();
            if code.starts_with('[') {
                section = code.to_string();
            } else if code.contains("test-transport") {
                assert_eq!(
                    section, "[features]",
                    "{name}: test-transport named outside [features]: {code}"
                );
            }
        }
    }
}

/// The release profile from the spike (size). `panic = "unwind"` (037 decision 7): a
/// provider that panics is reported as an error and the others still report (1.x
/// `_safe_fetch`; `hw_providers::run::tests::a_panicking_provider_is_an_error_alone`).
/// With `abort` one panic would end the whole run with no snapshot.
#[test]
fn release_profile() {
    let ws = read("Cargo.toml");
    let p = entries(table(&ws, "profile.release"));
    for kv in [
        ("strip", "true"),
        ("lto", "true"),
        ("codegen-units", "1"),
        ("panic", "\"unwind\""),
    ] {
        assert!(
            p.contains(&(kv.0.to_string(), kv.1.to_string())),
            "[profile.release] {} = {}",
            kv.0,
            kv.1
        );
    }
    let pkg = entries(table(&ws, "workspace.package"));
    assert!(pkg.contains(&("rust-version".into(), "\"1.89\"".into())));
    assert!(pkg.contains(&("edition".into(), "\"2024\"".into())));
}
