//! The 034 skeleton binary: one fixed line on stderr, nothing on stdout, exit status 2.
//! The `test-transport` flag exists only in a build with that feature (plan §2.2).

use std::process::{Command, Output};

fn run(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_hearthwire"))
        .args(args)
        .env_clear()
        .output()
        .expect("run hearthwire")
}

#[test]
fn skeleton_prints_one_fixed_line_and_exits_2() {
    for args in [&[][..], &["--json"][..], &["--version"][..]] {
        let out = run(args);
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        assert!(out.stdout.is_empty(), "{args:?}: stdout must stay empty");
        assert_eq!(out.stderr, b"hearthwire: not yet implemented\n", "{args:?}");
    }
}

/// Without the feature the fixture flag is just another unknown argument.
#[cfg(not(feature = "test-transport"))]
#[test]
fn fixture_flag_is_unknown_without_test_transport() {
    let out = run(&["--test-fixtures"]);
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(out.stderr, b"hearthwire: not yet implemented\n");
}

/// With the feature the flag reaches the fixture transport, and the marker that the
/// release check greps for is in the binary (the positive control of that check).
#[cfg(feature = "test-transport")]
#[test]
fn fixture_flag_reaches_test_transport() {
    let out = run(&["--test-fixtures"]);
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(
        out.stderr,
        b"hearthwire-test-transport-marker-v1: hearthwire: not yet implemented\n"
    );
    let bin = std::fs::read(env!("CARGO_BIN_EXE_hearthwire")).expect("read binary");
    let marker = b"hearthwire-test-transport-marker-v1";
    assert!(bin.windows(marker.len()).any(|w| w == marker));
}
