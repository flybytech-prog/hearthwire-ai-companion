//! The process-level golden runner (task 035, plan §2.2).
//!
//! It spawns the built helper under a cleared environment (no HOME/XDG/bus/display from
//! the host: only HOME and TMPDIR, both a new scratch folder), feeds it a scenario's
//! fixture directory with `--test-fixtures`, and compares stdout with the v2 golden
//! (bytes) or the v3 golden (parsed values, plan Q8a).
//!
//! It refuses to run against a helper built without `test-transport`: the probe must
//! answer with the marker, or the run fails with a message that says so. Provider
//! scenarios are listed and ignored until 037 brings the providers.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

#[cfg(feature = "test-transport")]
use hw_contract::{JsonValue, parse_json_value};

const MARKER: &str = "hearthwire-test-transport-marker-v1";
const REFUSAL: &str = "golden runner: this hearthwire binary was built without the \
    test-transport feature; run the tests with --features hearthwire/test-transport";

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

#[cfg(feature = "test-transport")]
fn scenarios_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/scenarios")
}

/// A new, empty scratch folder for one run (HOME and TMPDIR of the child).
fn scratch(tag: &str) -> PathBuf {
    let base = std::env::temp_dir().join(format!(
        "hw-golden-{tag}-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = fs::remove_dir_all(&base);
    fs::create_dir_all(&base).expect("scratch");
    base
}

fn spawn(bin: &Path, args: &[&str], tag: &str) -> Output {
    let home = scratch(tag);
    let out = Command::new(bin)
        .args(args)
        .env_clear()
        .env("HOME", &home)
        .env("TMPDIR", &home)
        .current_dir(&home)
        .output()
        .expect("run hearthwire");
    let _ = fs::remove_dir_all(&home);
    out
}

/// The probe: a test-transport build prints exactly the marker line and exits 0.
fn check_test_transport(bin: &Path) -> Result<(), String> {
    let out = spawn(bin, &["--test-transport-probe"], "probe");
    if out.status.code() == Some(0) && out.stdout == format!("{MARKER}\n").as_bytes() {
        Ok(())
    } else {
        Err(REFUSAL.to_owned())
    }
}

/// The helper under test, after the probe. Panics with the refusal when the probe fails:
/// a runner that cannot feed fixtures must never pass.
fn helper() -> PathBuf {
    let bin = PathBuf::from(env!("CARGO_BIN_EXE_hearthwire"));
    if let Err(e) = check_test_transport(&bin) {
        panic!("{e}");
    }
    bin
}

#[cfg(feature = "test-transport")]
fn run_scenario(name: &str, extra: &[&str]) -> Output {
    let dir = scenarios_dir().join(name);
    assert!(
        dir.join("scenario.json").is_file(),
        "scenario {name}: no fixture directory (provider scenarios come with task 037)"
    );
    let dir = dir.to_str().expect("utf-8 path").to_owned();
    let mut args = vec!["--test-fixtures", dir.as_str()];
    args.extend_from_slice(extra);
    spawn(&helper(), &args, name)
}

#[cfg(feature = "test-transport")]
fn same_value(a: &JsonValue, b: &JsonValue) -> bool {
    match (a, b) {
        (JsonValue::Number(x), JsonValue::Number(y)) => x.as_f64() == y.as_f64(),
        (JsonValue::Array(x), JsonValue::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(p, q)| same_value(p, q))
        }
        (JsonValue::Object(x), JsonValue::Object(y)) => {
            x.len() == y.len()
                && x.iter()
                    .all(|(k, v)| y.get(k).is_some_and(|w| same_value(v, w)))
        }
        _ => a == b,
    }
}

#[cfg(feature = "test-transport")]
/// Runs `scenario` and checks it against the goldens of `golden` (v2 bytes, v3 values).
fn check(scenario: &str, golden: &str) {
    let out = run_scenario(scenario, &["--json"]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "{scenario}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(out.stderr.is_empty(), "{scenario}: stderr");
    let want = fs::read(repo().join(format!("tests/fixtures/golden/{golden}.json"))).unwrap();
    assert!(
        out.stdout == want,
        "{scenario}: v2 bytes differ from golden/{golden}.json\n got: {}",
        String::from_utf8_lossy(&out.stdout)
    );

    let out = run_scenario(scenario, &["--json", "--schema=3"]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "{scenario} v3: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let mut got = parse_json_value(&out.stdout).expect("v3 output is JSON");
    assert_eq!(
        got["helper_version"],
        JsonValue::String(env!("CARGO_PKG_VERSION").to_owned()),
        "{scenario}: helper_version is the binary's version"
    );
    let want = parse_json_value(
        &fs::read(repo().join(format!("tests/fixtures/golden-v3/{golden}.json"))).unwrap(),
    )
    .unwrap();
    // The v3 goldens hold the plan's "2.0.0"; the version was checked above.
    got["helper_version"] = want["helper_version"].clone();
    assert!(
        same_value(&got, &want),
        "{scenario}: v3 values differ from golden-v3/{golden}.json\n got: {}",
        String::from_utf8_lossy(&out.stdout)
    );
}

/// Without the feature the runner refuses (clear failure, never a silent pass): the
/// probe check rejects this build's binary with the refusal message.
#[cfg(not(feature = "test-transport"))]
#[test]
fn runner_refuses_a_helper_without_test_transport() {
    let bin = PathBuf::from(env!("CARGO_BIN_EXE_hearthwire"));
    assert_eq!(check_test_transport(&bin), Err(REFUSAL.to_owned()));
    let caught = std::panic::catch_unwind(helper);
    assert!(
        caught.is_err(),
        "helper() must panic on a build without test-transport"
    );
}

#[cfg(feature = "test-transport")]
mod with_test_transport {
    use super::*;

    #[test]
    fn probe_accepts_this_build() {
        assert_eq!(
            check_test_transport(Path::new(env!("CARGO_BIN_EXE_hearthwire"))),
            Ok(())
        );
    }

    /// The probe is not fooled by any binary that exits 0: `true` prints nothing.
    #[test]
    fn probe_rejects_a_binary_that_is_not_the_helper() {
        for other in ["/usr/bin/true", "/bin/true"] {
            if Path::new(other).exists() {
                assert_eq!(
                    check_test_transport(Path::new(other)),
                    Err(REFUSAL.to_owned())
                );
                return;
            }
        }
    }

    /// `--catalog` with the fixture clock: byte-equal with the captured 1.x output.
    #[test]
    fn catalog_matches_the_1x_capture() {
        let out = run_scenario("clock_only", &["--catalog"]);
        assert_eq!(out.status.code(), Some(0));
        assert!(out.stderr.is_empty());
        let want =
            fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/catalog_1x.json"))
                .unwrap();
        assert!(
            out.stdout == want,
            "{}",
            String::from_utf8_lossy(&out.stdout)
        );
    }

    /// The synthetic scenarios: hw-contract builds the snapshot from fixture data.
    #[test]
    fn synthetic_claude_ok() {
        check("synthetic_claude_ok", "claude_ok");
    }

    #[test]
    fn synthetic_codex_ok() {
        check("synthetic_codex_ok", "codex_ok");
    }

    #[test]
    fn synthetic_claude_rate_limited() {
        check("synthetic_claude_rate_limited", "claude_rate_limited");
    }

    #[test]
    fn synthetic_devin_unreachable() {
        check("synthetic_devin_unreachable", "devin_unreachable");
    }

    /// `--providers` filters the reports and keeps `installed_provider_ids` (1.x).
    #[test]
    fn providers_filter_keeps_installed() {
        let out = run_scenario("synthetic_claude_ok", &["--json", "--providers=codex"]);
        assert_eq!(out.status.code(), Some(0));
        let v = parse_json_value(&out.stdout).unwrap();
        assert_eq!(v["installed_provider_ids"], serde_json_array(&["claude"]));
        assert_eq!(v["providers"], JsonValue::Array(vec![]));
    }

    fn serde_json_array(items: &[&str]) -> JsonValue {
        JsonValue::Array(
            items
                .iter()
                .map(|s| JsonValue::String((*s).to_owned()))
                .collect(),
        )
    }

    /// A scenario without synthetic data is a provider scenario: not before 037.
    #[test]
    fn provider_scenarios_are_not_run_yet() {
        let out = run_scenario("clock_only", &["--json"]);
        assert_eq!(out.status.code(), Some(2));
        assert!(out.stdout.is_empty());
        assert_eq!(
            out.stderr,
            b"hearthwire: usage runs are not implemented in 2.0 yet\n"
        );
    }
}

/// Every v2 golden has a provider scenario here (pending until 037).
#[test]
fn every_golden_is_listed() {
    let mut names: Vec<String> = fs::read_dir(repo().join("tests/fixtures/golden"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .map(|p| p.file_stem().unwrap().to_str().unwrap().to_owned())
        .collect();
    names.sort();
    let mut listed: Vec<String> = PENDING.iter().map(|s| (*s).to_owned()).collect();
    listed.sort();
    assert_eq!(names, listed, "add the new golden's scenario to PENDING");
}

macro_rules! pending {
    ($($name:ident),* $(,)?) => {
        const PENDING: &[&str] = &[$(stringify!($name)),*];
        /// The provider scenarios: their fixture directories (recorded responses, a fake
        /// home) and the provider code come in 037, which removes the `ignore`.
        #[cfg(feature = "test-transport")]
        mod pending_until_037 {
            $(
                #[test]
                #[ignore = "pending: provider scenarios run from task 037 on"]
                fn $name() {
                    super::check(stringify!($name), stringify!($name));
                }
            )*
        }
    };
}

pending!(
    antigravity_ok,
    antigravity_rate_limited,
    antigravity_refresh_ok,
    antigravity_schema_changed,
    antigravity_server_error,
    claude_ok,
    claude_rate_limited,
    claude_refresh_ok,
    claude_schema_changed,
    claude_server_error,
    codex_ok,
    codex_rate_limited,
    codex_refresh_ok,
    codex_schema_changed,
    codex_server_error,
    cursor_ok,
    cursor_rate_limited,
    cursor_refresh_ok,
    cursor_schema_changed,
    cursor_server_error,
    devin_ok,
    devin_rate_limited,
    devin_schema_changed,
    devin_server_error,
    devin_unauthenticated,
    devin_unreachable,
    grok_missing_percent,
    grok_ok,
    grok_rate_limited,
    grok_refresh_ok,
    grok_schema_changed,
    grok_server_error,
);
