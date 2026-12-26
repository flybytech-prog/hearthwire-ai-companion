//! The 035 command line: fixed sentences on stderr, nothing on stdout, for everything but
//! `--catalog` and usage runs (and, in a test-transport build, the fixture runs:
//! golden_runner.rs).
//!
//! 037a: usage runs are real, so every run here gets an empty scratch HOME (never the
//! passwd home), no PATH, no XDG folders and `SHELL=/bin/true` (no login shell runs). An
//! empty home has nothing installed, so no request is ever made.

use std::path::PathBuf;
use std::process::{Command, Output};

fn scratch() -> PathBuf {
    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let d = std::env::temp_dir().join(format!("hw-cli-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn run(args: &[&str]) -> Output {
    let home = scratch();
    let out = Command::new(env!("CARGO_BIN_EXE_hearthwire"))
        .args(args)
        .env_clear()
        .env("HOME", &home)
        .env("SHELL", "/bin/true")
        .current_dir(&home)
        .output()
        .expect("run hearthwire");
    let _ = std::fs::remove_dir_all(&home);
    out
}

fn fails_with(args: &[&str], code: i32, line: &[u8]) {
    let out = run(args);
    assert_eq!(out.status.code(), Some(code), "{args:?}");
    assert!(out.stdout.is_empty(), "{args:?}: stdout must stay empty");
    assert_eq!(out.stderr, line, "{args:?}");
}

/// 037a: a usage run (the 1.x default) is real; in an empty home nothing is installed,
/// so the snapshot has no providers and nothing goes to stderr.
#[test]
fn a_usage_run_in_an_empty_home_reports_nothing() {
    for args in [
        &[][..],
        &["--json"][..],
        &["--json", "--schema=3"][..],
        &["--providers=claude,codex"][..],
        &["--refresh=codex"][..],
    ] {
        let out = run(args);
        assert_eq!(out.status.code(), Some(0), "{args:?}");
        assert!(out.stderr.is_empty(), "{args:?}");
        let v = hw_contract::parse_json_value(&out.stdout).unwrap();
        assert_eq!(
            v["providers"],
            hw_contract::JsonValue::Array(vec![]),
            "{args:?}"
        );
    }
}

#[test]
fn other_1x_commands_are_not_implemented_yet() {
    for args in [
        &["--version"][..],
        &["--detect"][..],
        &["--vault", "status"][..],
        &["--web-data=list"][..],
    ] {
        fails_with(args, 2, b"hearthwire: not yet implemented\n");
    }
}

/// A bad option is refused with one fixed sentence; the value is never echoed.
#[test]
fn bad_options_get_one_fixed_sentence() {
    for args in [
        &["--json", "--json"][..],
        &["--schema=2"][..],
        &["--providers=claude,secret-token-value"][..],
        &["--jso"][..],
        &["plain"][..],
    ] {
        fails_with(
            args,
            2,
            b"hearthwire: unknown, repeated or invalid option\n",
        );
    }
    fails_with(
        &["--catalog", "--schema=3"],
        2,
        b"hearthwire: --schema applies to usage runs only\n",
    );
}

/// 037 audit L2 (decisions 8 and 26): `--refresh=claude` is refused in every build with
/// one fixed sentence (exit 2, nothing on stdout), however it is given.
#[test]
fn claude_refresh_is_refused() {
    for args in [
        &["--refresh=claude"][..],
        &["--json", "--refresh", "codex,claude"],
        &["--json", "--schema=3", "--refresh=claude"],
        &["--catalog", "--refresh=claude"],
    ] {
        fails_with(
            args,
            2,
            b"hearthwire: --refresh=claude is held back until it can take all of Claude Code's locks\n",
        );
    }
}

/// `--catalog` without fixtures uses the system clock; everything else is the 1.x bytes
/// (catalog_sync.rs and golden_runner.rs pin the bytes with a fixed clock).
#[test]
fn catalog_runs_on_the_system_clock() {
    let out = run(&["--catalog"]);
    assert_eq!(out.status.code(), Some(0));
    assert!(out.stderr.is_empty());
    let text = String::from_utf8(out.stdout).unwrap();
    let rest = text
        .strip_prefix("{\"schema_version\":2,\"generated_at\":\"")
        .unwrap();
    let (time, rest) = rest.split_once('"').unwrap();
    assert!(
        hw_contract::time::Timestamp::parse_python_iso(time).is_some(),
        "{time}"
    );
    assert!(rest.starts_with(",\"catalog\":[{\"provider_id\":\"claude\""));
    assert!(rest.ends_with(",\"installed_provider_ids\":[],\"providers\":[]}\n"));
}

/// 1.x prints the catalog whatever `--providers` says (it checks the ids only on usage
/// runs, cli.py:627); the value is never echoed.
#[test]
fn catalog_ignores_the_providers_value() {
    for args in [
        &["--catalog", "--providers=nope"][..],
        &[
            "--json",
            "--catalog",
            "--providers",
            "claude,secret-token-value",
        ][..],
    ] {
        let out = run(args);
        assert_eq!(out.status.code(), Some(0), "{args:?}");
        assert!(out.stderr.is_empty(), "{args:?}");
        let text = String::from_utf8(out.stdout).unwrap();
        assert!(text.ends_with(",\"installed_provider_ids\":[],\"providers\":[]}\n"));
        assert!(!text.contains("secret-token-value") && !text.contains("nope"));
    }
}

/// Without the feature the test-only flags are unknown options.
#[cfg(not(feature = "test-transport"))]
#[test]
fn test_flags_are_unknown_without_test_transport() {
    for args in [
        &["--test-fixtures", "/nonexistent", "--catalog"][..],
        &["--test-transport-probe"][..],
    ] {
        fails_with(
            args,
            2,
            b"hearthwire: unknown, repeated or invalid option\n",
        );
    }
}

/// With the feature the probe prints the marker, and the marker the release check greps
/// for is in the binary (the positive control of that check).
#[cfg(feature = "test-transport")]
#[test]
fn probe_prints_the_marker() {
    let out = run(&["--test-transport-probe"]);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(out.stdout, b"hearthwire-test-transport-marker-v1\n");
    assert!(out.stderr.is_empty());
    let bin = std::fs::read(env!("CARGO_BIN_EXE_hearthwire")).expect("read binary");
    let marker = b"hearthwire-test-transport-marker-v1";
    assert!(bin.windows(marker.len()).any(|w| w == marker));
}

/// A fixture directory that is missing or holds a bad scenario gets one fixed sentence.
#[cfg(feature = "test-transport")]
#[test]
fn bad_fixtures_get_one_fixed_sentence() {
    fails_with(
        &["--test-fixtures", "/nonexistent-hw-fixture", "--catalog"],
        2,
        b"hearthwire: the test fixtures could not be read\n",
    );
}

const HTTP_ALLOW_INVALID: &[u8] = b"hearthwire: http allowlist is invalid; plain http stays off\n";

/// design-http-allowlist.md test 9: `--http-allow` twice or empty is a usage error.
#[test]
fn http_allow_twice_or_empty_is_a_usage_error() {
    for args in [
        &["--catalog", "--http-allow="][..],
        &["--catalog", "--http-allow=a.lan", "--http-allow=b.lan"][..],
        &["--catalog", "--http-allow=a.lan", "--http-allow=a.lan"][..],
        &["--catalog", "--http-allow"][..],
    ] {
        fails_with(
            args,
            2,
            b"hearthwire: unknown, repeated or invalid option\n",
        );
    }
}

/// Design §7: an invalid list prints one fixed sentence (never the entry) and the run goes
/// on with an empty list; a valid one says nothing.
#[test]
fn an_invalid_http_allow_list_is_one_fixed_sentence() {
    for bad in [
        "NAS.lan",
        "169.254.169.254",
        "secret-token-value.lan:99999",
        "a,,b",
    ] {
        let out = run(&["--catalog", &format!("--http-allow={bad}")]);
        assert_eq!(out.status.code(), Some(0), "{bad}");
        assert_eq!(out.stderr, HTTP_ALLOW_INVALID, "{bad}");
        let all = [out.stdout.as_slice(), out.stderr.as_slice()].concat();
        assert!(!String::from_utf8_lossy(&all).contains(bad), "{bad} echoed");
    }
    let out = run(&["--catalog", "--http-allow=nas.lan:8080,10.0.0.2"]);
    assert_eq!(out.status.code(), Some(0));
    assert!(out.stderr.is_empty());
}

/// Design test 8: the list is read from argv only; no environment variable is read.
#[test]
fn http_allow_is_never_read_from_the_environment() {
    for var in [
        "HEARTHWIRE_HTTP_ALLOW",
        "HEARTHWIRE_HTTP_ALLOWLIST",
        "HTTP_ALLOW",
        "HTTP_ALLOWLIST",
        "httpAllowlist",
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_hearthwire"))
            .arg("--catalog")
            .env_clear()
            .env(var, "NOT,,VALID")
            .output()
            .expect("run hearthwire");
        assert_eq!(out.status.code(), Some(0), "{var}");
        assert!(out.stderr.is_empty(), "{var} was read");
    }
}
