//! hearthwire: the 2.0 helper CLI (plan §2.1, §2.2).
//!
//! Task 035: `--catalog` (v2 bytes, as 1.x), and the usage-run surface `--json` (v2) /
//! `--json --schema=3` wired to hw-contract's serializers. Task 037a: a usage run reads
//! the installed providers through hw-providers (Claude and Codex; the others get a fixed
//! "not implemented" reading and one stderr line). `--refresh=IDS` opts providers in to
//! credential refresh (read only by default; `claude` is refused for now, 037 audit L2). 037c: a usage run adopts orphans and ends
//! what a provider's program left behind (`hw_core::program`). In a `test-transport` build,
//! `--test-fixtures DIR` gives the clock, the recorded answers (`transport.json`) and,
//! for synthetic scenarios, the provider results (plan §2.2); no login shell is run then.
//! Task 038: the desktop commands (desktop.rs), and `HEARTHWIRE_FRONTEND` for every command.
//! Task 039: `--vault` runs in a second process of this program (hw-vault), and two hidden
//! first arguments: `--vault-worker` works only for that second process, `--vault-relay` runs
//! its one exact command line, gocryptfs's, for any caller with a pipe.
#![forbid(unsafe_code)]

mod cli;
mod desktop;
mod discovery;

use std::io::Write;
use std::process::ExitCode;

// Declared now so Cargo.lock and vendor/ hold the approved graph (task 034); used from
// each crate's own phase on.
use hw_update as _;

use hw_contract::catalog::ProviderId;
use hw_contract::model::Snapshot;
use hw_contract::time::Timestamp;
use hw_desktop::base::{Env, error_reply};

/// stderr carries fixed sentences only (plan §2.5).
const BAD_ARGS: &str = "hearthwire: unknown, repeated or invalid option";
const SCHEMA_WITH_CATALOG: &str = "hearthwire: --schema applies to usage runs only";
/// 037 audit L2 (`cli::ArgError::ClaudeRefreshHeldBack`).
const CLAUDE_REFRESH_HELD_BACK: &str =
    "hearthwire: --refresh=claude is held back until it can take all of Claude Code's locks";
const DATA_REFUSED: &str =
    "hearthwire: --data is not accepted; --settings-backup export reads the settings itself";
const MIGRATE_DROPPED: &str = "hearthwire: --migrate is gone; 1.3 moves the data of release 1.0";
const NO_CLOCK: &str = "hearthwire: the system clock is out of range";
const NOT_PRINTED: &str = "hearthwire: the snapshot could not be printed";
const PANIC: &str = "hearthwire: internal error";
/// design-http-allowlist.md §7: the run goes on with an empty list.
const HTTP_ALLOW_INVALID: &str = "hearthwire: http allowlist is invalid; plain http stays off";
#[cfg(feature = "test-transport")]
const BAD_FIXTURES: &str = "hearthwire: the test fixtures could not be read";

/// A run's result: bytes for stdout, or a fixed sentence and an exit status.
enum Outcome {
    Print(Printed),
    Fail(&'static str, u8),
}

struct Printed {
    bytes: Vec<u8>,
    code: u8,
    /// What the files of a usage run are written from, once the reply is out.
    publish: Option<Box<Publish>>,
}

struct Publish {
    snapshot: Snapshot,
    requested: Vec<ProviderId>,
    /// A recorded run's own time; `None`: the clock, once the reply is out.
    now: Option<Timestamp>,
}

/// A reply that no file is written after.
fn reply((bytes, code): (Vec<u8>, u8)) -> Outcome {
    Outcome::Print(Printed {
        bytes,
        code,
        publish: None,
    })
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

fn usage_run(mut snapshot: Snapshot, schema3: bool, providers: Option<&[ProviderId]>) -> Outcome {
    if let Some(ids) = providers {
        snapshot.reports.retain(|r| ids.contains(&r.provider));
    }
    let bytes = if schema3 {
        hw_contract::v3::SnapshotV3::from_model(&snapshot, env!("CARGO_PKG_VERSION"))
            .and_then(|s| s.to_bytes())
    } else {
        hw_contract::v2::SnapshotV2::from_model(&snapshot).to_bytes()
    };
    let Ok(bytes) = bytes else {
        return Outcome::Fail(NOT_PRINTED, 1);
    };
    // 1.x task 015: only a run that names its providers may ask for the files.
    let publish = providers.map(|ids| {
        Box::new(Publish {
            snapshot,
            requested: ids.to_vec(),
            now: None,
        })
    });
    Outcome::Print(Printed {
        bytes,
        code: 0,
        publish,
    })
}

/// `--catalog` and `--detect`: no provider is read, only which ones are installed.
fn catalog(now: Timestamp, installed: Vec<ProviderId>) -> Outcome {
    let snapshot = Snapshot {
        generated_at: now,
        installed,
        reports: Vec::new(),
    };
    usage_run(snapshot, false, None)
}

fn detect(now: Timestamp, env: &hw_core::env::LoginShellEnv<'_>) -> Outcome {
    catalog(now, discovery::installed(env, env.home().as_deref()))
}

/// A login shell that is never run (fixture runs: the scenario's HOME only).
#[cfg(feature = "test-transport")]
struct NoShell;

#[cfg(feature = "test-transport")]
impl hw_core::env::ShellRunner for NoShell {
    fn run(
        &self,
        _shell: &std::path::Path,
        _args: &[&str],
        _env: &[(std::ffi::OsString, std::ffi::OsString)],
        _timeout: std::time::Duration,
    ) -> Option<Vec<u8>> {
        None
    }
}

/// What a provider run reads with.
struct RunInputs<'a> {
    transport: &'a (dyn hw_core::transport::Transport + Sync),
    env: &'a hw_core::env::LoginShellEnv<'a>,
    keyring: &'a (dyn hw_core::keyring::KeyringLookup + Sync),
    now: Timestamp,
    /// The helper's own `DBUS_SESSION_BUS_ADDRESS` (a live run with a `--session-bus`
    /// opt-in only; never in a fixture run).
    bus_address: Option<String>,
}

/// The user's opt-ins (`--refresh=IDS`, `--session-bus=IDS`).
struct OptIns<'a> {
    refresh: &'a [ProviderId],
    session_bus: &'a [ProviderId],
}

/// A usage run on the providers (037a).
fn provider_run(
    inputs: &RunInputs<'_>,
    http_allow: &hw_net::HttpAllow,
    opt: &OptIns<'_>,
    schema3: bool,
    providers: Option<&[ProviderId]>,
) -> Outcome {
    let home = inputs.env.home();
    let installed = discovery::installed(inputs.env, home.as_deref());
    let wanted: Vec<ProviderId> = ProviderId::ALL
        .into_iter()
        .filter(|p| installed.contains(p) && providers.is_none_or(|ids| ids.contains(p)))
        .collect();
    let dirs = hw_core::storage::XdgDirs::from_env();
    let ctx = hw_providers::ctx::Context {
        transport: inputs.transport,
        dirs: &dirs,
        keyring: inputs.keyring,
        now: inputs.now,
        refresh: opt.refresh.to_vec(),
        session_bus: opt.session_bus.to_vec(),
        bus_address: inputs.bus_address.clone(),
        http_allow,
        owner: hw_core::storage::Owner::current(),
        version: env!("CARGO_PKG_VERSION"),
        search_path: inputs.env.search_path(),
        lock_rules: hw_core::lock::MkdirRules::DEFAULT,
        read_lock_timeout: hw_core::lock::DEFAULT_TIMEOUT,
        memo: hw_providers::ctx::Memo::default(),
    };
    // v2 (1.x): one entry per provider, the account 1.x read (`run`'s first); a v2 run
    // reads only that one (037c review M2).
    let first_only = !schema3;
    // 037c review M1: what a provider's program leaves behind (agy's detached helpers)
    // becomes this process's child, so `program::run` can kill and reap it. Turned on
    // after the login-shell capture above (its own daemons are not ours to end).
    let _ = hw_core::program::adopt_orphans();
    let reports = hw_providers::run::reports(
        &ctx,
        inputs.env,
        home.as_deref(),
        &wanted,
        schema3,
        first_only,
    );
    // Every reading is in, so no child of ours is still at work: whatever is left was
    // left behind by a run.
    hw_core::program::reap_adopted();
    let snapshot = Snapshot {
        generated_at: inputs.now,
        installed,
        reports,
    };
    usage_run(snapshot, schema3, providers)
}

/// A real usage run: the system clock, the login shell, `secret-tool`, https.
fn live_run(
    http_allow: &hw_net::HttpAllow,
    opt: &OptIns<'_>,
    schema3: bool,
    providers: Option<&[ProviderId]>,
) -> Outcome {
    let Some(now) = system_now() else {
        return Outcome::Fail(NO_CLOCK, 1);
    };
    let runner = hw_core::env::StdShellRunner;
    let env = hw_core::env::LoginShellEnv::from_process(&runner);
    let secret_tool =
        hw_core::keyring::SecretTool::find(&env.search_path(), std::env::vars_os().collect());
    let keyring: &(dyn hw_core::keyring::KeyringLookup + Sync) = match &secret_tool {
        Some(s) => s,
        None => &hw_core::keyring::NoKeyring,
    };
    let transport = hw_net::HttpsTransport::new();
    // 037 decision 19: the bus address only for an opted-in provider; checked there.
    let bus_address = if opt.session_bus.is_empty() {
        None
    } else {
        std::env::var("DBUS_SESSION_BUS_ADDRESS").ok()
    };
    let inputs = RunInputs {
        transport: &transport,
        env: &env,
        keyring,
        now,
        bus_address,
    };
    provider_run(&inputs, http_allow, opt, schema3, providers)
}

/// A recorded usage run (`--test-fixtures DIR` without synthetic data).
#[cfg(feature = "test-transport")]
fn fixture_run(
    dir: &std::path::Path,
    now: Timestamp,
    http_allow: &hw_net::HttpAllow,
    opt: &OptIns<'_>,
    schema3: bool,
    providers: Option<&[ProviderId]>,
) -> Outcome {
    let Ok(transport) = hw_core::test_transport::FixtureTransport::load(dir) else {
        return Outcome::Fail(BAD_FIXTURES, 2);
    };
    let shell = NoShell;
    let env = hw_core::env::LoginShellEnv::new(hw_core::storage::XdgDirs::from_env(), &shell, None);
    let inputs = RunInputs {
        transport: &transport,
        env: &env,
        keyring: &hw_core::keyring::NoKeyring,
        now,
        bus_address: None,
    };
    provider_run(&inputs, http_allow, opt, schema3, providers)
}

/// A hidden first argument that is not for whoever gave it: like any unknown option.
const HIDDEN: Outcome = Outcome::Fail(BAD_ARGS, 2);

fn run(given: &[std::ffi::OsString]) -> Outcome {
    let (worker, given) = match given {
        [word, rest @ ..] if word == hw_vault::RELAY_ARGUMENT => {
            // Prints nothing: its stdout is the dialog's.
            return hw_vault::relay(rest).map_or(HIDDEN, |code| reply((Vec::new(), code)));
        }
        [word, front, rest @ ..] if word == hw_vault::WORKER_ARGUMENT => {
            match hw_vault::worker_of(front) {
                Some(w) => (Some(w), rest),
                None => return HIDDEN,
            }
        }
        _ => (None, given),
    };
    let args = match cli::parse(given) {
        Ok(a) => a,
        Err(cli::ArgError::Invalid) => return Outcome::Fail(BAD_ARGS, 2),
        Err(cli::ArgError::SchemaWithCatalog) => return Outcome::Fail(SCHEMA_WITH_CATALOG, 2),
        Err(cli::ArgError::ClaudeRefreshHeldBack) => {
            return Outcome::Fail(CLAUDE_REFRESH_HELD_BACK, 2);
        }
        Err(cli::ArgError::DataRefused) => return Outcome::Fail(DATA_REFUSED, 2),
        Err(cli::ArgError::MigrateDropped) => return Outcome::Fail(MIGRATE_DROPPED, 2),
    };
    match args.command {
        cli::Command::Version => {
            let line = concat!(env!("CARGO_PKG_VERSION"), "\n");
            return reply((line.into(), 0));
        }
        cli::Command::Help => return reply((cli::HELP.into(), 0)),
        _ => {}
    }
    // 1.x task 011: a front end we don't know runs nothing at all.
    let env = Env::from_process();
    let Ok(mode) = hw_desktop::frontend::mode(&env) else {
        return reply(desktop::line(&error_reply("bad-frontend"), 2));
    };
    match (&args.command, worker) {
        (cli::Command::Vault(op), Some(w)) => return reply(desktop::vault(*op, &env, &w)),
        (cli::Command::Vault(_), None) => return reply(hw_vault::front(given)),
        (_, Some(_)) => return HIDDEN,
        (cli::Command::Desktop(d), None) => return reply(desktop::run(d, &env, mode)),
        _ => {}
    }
    // Parsed once at start (design §3); the providers get `&http_allow` in their context.
    let http_allow = match args.http_allow.as_deref().map(hw_net::HttpAllow::parse) {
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
    let opt = OptIns {
        refresh: &args.refresh,
        session_bus: &args.session_bus,
    };
    match args.command {
        // Answered above.
        cli::Command::Version
        | cli::Command::Help
        | cli::Command::Vault(_)
        | cli::Command::Desktop(_) => HIDDEN,
        #[cfg(feature = "test-transport")]
        cli::Command::Probe => reply((
            format!("{}\n", hw_core::test_transport::MARKER).into_bytes(),
            0,
        )),
        cli::Command::Catalog | cli::Command::Detect => {
            let Some(now) = scenario.as_ref().map(|s| s.now).or_else(system_now) else {
                return Outcome::Fail(NO_CLOCK, 1);
            };
            if args.command == cli::Command::Catalog {
                return catalog(now, Vec::new());
            }
            #[cfg(feature = "test-transport")]
            if scenario.is_some() {
                let dirs = hw_core::storage::XdgDirs::from_env();
                return detect(now, &hw_core::env::LoginShellEnv::new(dirs, &NoShell, None));
            }
            let shell = hw_core::env::StdShellRunner;
            detect(now, &hw_core::env::LoginShellEnv::from_process(&shell))
        }
        cli::Command::Usage { schema3, providers } => {
            let providers = providers.as_deref();
            let mut outcome = match scenario.as_ref() {
                Some(s) => match s.synthetic.as_ref() {
                    Some(snapshot) => usage_run(snapshot.clone(), schema3, providers),
                    #[cfg(feature = "test-transport")]
                    None => match args.fixtures.as_deref() {
                        Some(dir) => fixture_run(dir, s.now, &http_allow, &opt, schema3, providers),
                        None => Outcome::Fail(BAD_FIXTURES, 2),
                    },
                    #[cfg(not(feature = "test-transport"))]
                    None => Outcome::Fail(BAD_ARGS, 2),
                },
                None => live_run(&http_allow, &opt, schema3, providers),
            };
            if let Outcome::Print(p) = &mut outcome
                && let Some(publish) = &mut p.publish
            {
                publish.now = scenario.as_ref().map(|s| s.now);
            }
            outcome
        }
    }
}

fn main() -> ExitCode {
    // First of all, for every command: no other program of the user may look into a process
    // that will hold tokens or prompts. A handle on its memory opened earlier would stay
    // good (038 audit N1). As in 1.x a failure does not stop the run.
    let _ = hw_core::tool::not_dumpable();
    // A panic prints one fixed line, never its payload (plan §2.5).
    std::panic::set_hook(Box::new(|_| {
        let _ = writeln!(std::io::stderr(), "{PANIC}");
    }));
    // 1.x tasks 017 and 011d, for every command: no core file with what is in memory, and
    // the exit codes of our own children. Neither can fail in a way that should stop a run.
    let _ = hw_core::tool::no_core_dumps();
    let _ = hw_core::tool::default_sigchld();
    let args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    match run(&args) {
        Outcome::Print(p) => {
            let mut out = std::io::stdout().lock();
            if out.write_all(&p.bytes).and_then(|()| out.flush()).is_err() {
                return ExitCode::from(1);
            }
            if let Some(p) = p.publish
                && let Some(now) = p.now.or_else(system_now)
            {
                let env = Env::from_process();
                hw_desktop::agentspanel::publish(&env, &p.snapshot, &p.requested, now);
            }
            ExitCode::from(p.code)
        }
        Outcome::Fail(sentence, code) => {
            let _ = writeln!(std::io::stderr(), "{sentence}");
            ExitCode::from(code)
        }
    }
}
