//! The 035 command line: fixed sentences on stderr, nothing on stdout, for everything but
//! `--catalog` (and, in a test-transport build, the fixture runs: golden_runner.rs).

use std::process::{Command, Output};

fn run(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_hearthwire"))
        .args(args)
        .env_clear()
        .output()
        .expect("run hearthwire")
}

fn fails_with(args: &[&str], code: i32, line: &[u8]) {
    let out = run(args);
    assert_eq!(out.status.code(), Some(code), "{args:?}");
    assert!(out.stdout.is_empty(), "{args:?}: stdout must stay empty");
    assert_eq!(out.stderr, line, "{args:?}");
}

/// Real provider runs come in 037: a usage run (the 1.x default) says so and exits 2.
#[test]
fn usage_runs_are_not_implemented_yet() {
    for args in [
        &[][..],
        &["--json"][..],
        &["--json", "--schema=3"][..],
        &["--providers=claude,codex"][..],
    ] {
        fails_with(
            args,
            2,
            b"hearthwire: usage runs are not implemented in 2.0 yet\n",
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
