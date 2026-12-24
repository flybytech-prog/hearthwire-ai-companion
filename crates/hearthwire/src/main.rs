//! hearthwire: the 2.0 helper CLI (plan §2.1, §2.2).
//!
//! Task 035: `--catalog` (v2 bytes, as 1.x), and the usage-run surface `--json` (v2) /
//! `--json --schema=3` wired to hw-contract's serializers. Real provider runs come in 037:
//! until then a usage run prints one fixed sentence and exits 2. In a `test-transport`
//! build, `--test-fixtures DIR` gives the clock and, for synthetic scenarios, the
//! provider results (plan §2.2).
#![forbid(unsafe_code)]

mod cli;
mod discovery;

use std::io::Write;
use std::process::ExitCode;

// Declared now so Cargo.lock and vendor/ hold the approved graph (task 034); used from
// each crate's own phase on.
use hw_desktop as _;
use hw_providers as _;
use hw_update as _;
use hw_vault as _;

use hw_contract::time::Timestamp;

/// stderr carries fixed sentences only (plan §2.5).
const NOT_YET: &str = "hearthwire: not yet implemented";
const USAGE_NOT_YET: &str = "hearthwire: usage runs are not implemented in 2.0 yet";
const BAD_ARGS: &str = "hearthwire: unknown, repeated or invalid option";
const SCHEMA_WITH_CATALOG: &str = "hearthwire: --schema applies to usage runs only";
const NO_CLOCK: &str = "hearthwire: the system clock is out of range";
const NOT_PRINTED: &str = "hearthwire: the snapshot could not be printed";
const PANIC: &str = "hearthwire: internal error";
/// design-http-allowlist.md §7: the run goes on with an empty list.
const HTTP_ALLOW_INVALID: &str = "hearthwire: http allowlist is invalid; plain http stays off";
#[cfg(feature = "test-transport")]
const BAD_FIXTURES: &str = "hearthwire: the test fixtures could not be read";

/// A run's result: bytes for stdout, or a fixed sentence and an exit status.
enum Outcome {
    Print(Vec<u8>),
    Fail(&'static str, u8),
}

fn system_now() -> Option<Timestamp> {
    let d = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?;
    Timestamp::from_unix(i64::try_from(d.as_secs()).ok()?, d.subsec_micros())
}

/// The test-transport scenario of `--test-fixtures DIR`.
#[cfg(feature = "test-transport")]
fn scenario(dir: &std::path::Path) -> Result<hw_contract::fixture::Scenario, Outcome> {
    let bytes = hw_core::test_transport::read_fixture(dir, hw_core::test_transport::SCENARIO_FILE)
        .map_err(|_| Outcome::Fail(BAD_FIXTURES, 2))?;
    hw_contract::fixture::Scenario::parse(&bytes).map_err(|_| Outcome::Fail(BAD_FIXTURES, 2))
}

fn usage_run(
    snapshot: &hw_contract::model::Snapshot,
    schema3: bool,
    providers: Option<&[hw_contract::catalog::ProviderId]>,
) -> Outcome {
    let mut snapshot = snapshot.clone();
    if let Some(ids) = providers {
        snapshot.reports.retain(|r| ids.contains(&r.provider));
    }
    let bytes = if schema3 {
        hw_contract::v3::SnapshotV3::from_model(&snapshot, env!("CARGO_PKG_VERSION"))
            .and_then(|s| s.to_bytes())
    } else {
        hw_contract::v2::SnapshotV2::from_model(&snapshot).to_bytes()
    };
    bytes.map_or(Outcome::Fail(NOT_PRINTED, 1), Outcome::Print)
}

fn run(args: &[std::ffi::OsString]) -> Outcome {
    let args = match cli::parse(args) {
        Ok(a) => a,
        Err(cli::ArgError::Invalid) => return Outcome::Fail(BAD_ARGS, 2),
        Err(cli::ArgError::SchemaWithCatalog) => return Outcome::Fail(SCHEMA_WITH_CATALOG, 2),
    };
    // Parsed once at start (design §3); every plain-http call of 037 gets `&http_allow`.
    let _http_allow = match args.http_allow.as_deref().map(hw_net::HttpAllow::parse) {
        None => hw_net::HttpAllow::empty(),
        Some(Ok(list)) => list,
        Some(Err(_)) => {
            let _ = writeln!(std::io::stderr(), "{HTTP_ALLOW_INVALID}");
            hw_net::HttpAllow::empty()
        }
    };
    #[cfg(feature = "test-transport")]
    let scenario = match args.fixtures.as_deref().map(scenario).transpose() {
        Ok(s) => s,
        Err(o) => return o,
    };
    #[cfg(not(feature = "test-transport"))]
    let scenario: Option<hw_contract::fixture::Scenario> = {
        // Only a test-transport build accepts the flag (cli.rs).
        debug_assert!(args.fixtures.is_none());
        None
    };
    match args.command {
        cli::Command::NotYet => Outcome::Fail(NOT_YET, 2),
        #[cfg(feature = "test-transport")]
        cli::Command::Probe => {
            Outcome::Print(format!("{}\n", hw_core::test_transport::MARKER).into_bytes())
        }
        cli::Command::Catalog => {
            let Some(now) = scenario.as_ref().map(|s| s.now).or_else(system_now) else {
                return Outcome::Fail(NO_CLOCK, 1);
            };
            hw_contract::catalog_snapshot(now)
                .to_bytes()
                .map_or(Outcome::Fail(NOT_PRINTED, 1), Outcome::Print)
        }
        cli::Command::Usage { schema3, providers } => {
            match scenario.as_ref().and_then(|s| s.synthetic.as_ref()) {
                Some(snapshot) => usage_run(snapshot, schema3, providers.as_deref()),
                // Provider runs (real or recorded) come with the providers in 037.
                None => Outcome::Fail(USAGE_NOT_YET, 2),
            }
        }
    }
}

fn main() -> ExitCode {
    // A panic prints one fixed line, never its payload (plan §2.5).
    std::panic::set_hook(Box::new(|_| {
        let _ = writeln!(std::io::stderr(), "{PANIC}");
    }));
    let args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    match run(&args) {
        Outcome::Print(bytes) => {
            let mut out = std::io::stdout().lock();
            if out.write_all(&bytes).and_then(|()| out.flush()).is_err() {
                return ExitCode::from(1);
            }
            ExitCode::SUCCESS
        }
        Outcome::Fail(sentence, code) => {
            let _ = writeln!(std::io::stderr(), "{sentence}");
            ExitCode::from(code)
        }
    }
}
