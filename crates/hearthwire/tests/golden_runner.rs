//! The process-level golden runner (task 035, plan §2.2).
//!
//! It spawns the built helper under a cleared environment (no HOME/XDG/bus/display from
//! the host: only HOME, TMPDIR, XDG_RUNTIME_DIR and PATH, all in a new scratch folder;
//! PATH is the fixture home's `~/.local/bin`, where an Antigravity scenario keeps its fake
//! `agy`), feeds it
//! a scenario's fixture directory with `--test-fixtures`, and compares stdout with the v2
//! golden (bytes) or the v3 golden (parsed values, plan Q8a).
//!
//! A provider scenario (037) has `transport.json` (the recorded answers) and `home/`, the
//! fake home copied into the scratch HOME before each run. Names starting with `dot-` are
//! copied as `.`-names (`.claude/` is git-ignored everywhere, so the fixtures cannot hold
//! one); files in a `bin/` folder are copied 0700 (a fake program), all others 0600. The v3 `account.key` is checked against the scratch home's own key (sha256 of the
//! canonical config folder), then compared as the golden's. Every run's stdout, stderr and
//! every file the helper wrote (cache, runtime) is scanned for token-like text and emails
//! (`scan`, inside `run_scenario_in` and after each run of the stale test, so no run can
//! skip it); the fixture tokens all start with `fixture-tok-`.
//!
//! It refuses to run against a helper built without `test-transport`: the probe must
//! answer with the marker, or the run fails with a message that says so. Every v2 golden
//! is run (037c: none is pending or ignored any more).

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

/// A new, empty scratch folder for one run: `home/` (HOME), `tmp/` (TMPDIR), `rt/`
/// (XDG_RUNTIME_DIR, 0700). Removed when dropped.
struct Scratch(PathBuf);

impl Scratch {
    fn new(tag: &str) -> Self {
        use std::os::unix::fs::PermissionsExt;
        let base = std::env::temp_dir().join(format!(
            "hw-golden-{tag}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = fs::remove_dir_all(&base);
        for d in ["home", "tmp", "rt"] {
            fs::create_dir_all(base.join(d)).expect("scratch");
        }
        fs::set_permissions(base.join("rt"), fs::Permissions::from_mode(0o700)).unwrap();
        Self(base)
    }

    fn home(&self) -> PathBuf {
        self.0.join("home")
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[cfg(feature = "test-transport")]
/// Copies the fixture tree `from` into `to` (`dot-x` as `.x`; files 0600, or 0700 in a
/// `bin/` folder; folders 0700).
fn copy_home(from: &Path, to: &Path) {
    use std::os::unix::fs::PermissionsExt;
    for e in fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        let name = e.file_name().into_string().unwrap();
        let name = name
            .strip_prefix("dot-")
            .map_or(name.clone(), |n| format!(".{n}"));
        let dest = to.join(name);
        let t = e.file_type().unwrap();
        if t.is_dir() {
            fs::create_dir_all(&dest).unwrap();
            fs::set_permissions(&dest, fs::Permissions::from_mode(0o700)).unwrap();
            copy_home(&e.path(), &dest);
        } else {
            assert!(t.is_file(), "fixture homes hold files and folders only");
            fs::copy(e.path(), &dest).unwrap();
            let program = to.file_name().is_some_and(|n| n == "bin");
            let mode = if program { 0o700 } else { 0o600 };
            fs::set_permissions(&dest, fs::Permissions::from_mode(mode)).unwrap();
        }
    }
}

fn spawn_in(bin: &Path, args: &[&str], s: &Scratch) -> Output {
    Command::new(bin)
        .args(args)
        .env_clear()
        .env("HOME", s.home())
        .env("TMPDIR", s.0.join("tmp"))
        .env("XDG_RUNTIME_DIR", s.0.join("rt"))
        .env("PATH", s.home().join(".local/bin"))
        .current_dir(s.home())
        .output()
        .expect("run hearthwire")
}

fn spawn(bin: &Path, args: &[&str], tag: &str) -> Output {
    spawn_in(bin, args, &Scratch::new(tag))
}

#[cfg(feature = "test-transport")]
/// Why `text` holds something no output may hold (None = clean): a fixture token, an
/// email-like `@`, a JWT or bearer header, common token prefixes.
fn leak(text: &[u8]) -> Option<&'static str> {
    let t = String::from_utf8_lossy(text);
    for (p, why) in [
        ("fixture-tok-", "a fixture token"),
        ("eyJ", "a JWT"),
        ("Bearer", "a bearer header"),
        ("sk-", "an API key prefix"),
        ("ghp_", "a GitHub token prefix"),
        ("@", "an email-like address"),
        ("refresh_token", "a token field"),
        ("access_token", "a token field"),
    ] {
        if t.contains(p) {
            return Some(why);
        }
    }
    None
}

#[cfg(feature = "test-transport")]
/// Every file below `dir` that the run wrote, except the fixture home's own credential
/// files (`keep`: they hold the fixture tokens by design).
fn written_files(dir: &Path, keep: &[PathBuf], out: &mut Vec<PathBuf>) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    for e in rd {
        let p = e.unwrap().path();
        let m = fs::symlink_metadata(&p).unwrap();
        if m.is_dir() {
            written_files(&p, keep, out);
        } else if !keep.contains(&p) {
            out.push(p);
        }
    }
}

#[cfg(feature = "test-transport")]
/// The output scan (037 slice 8): stdout, stderr and every file the helper wrote.
fn scan(name: &str, out: &Output, s: &Scratch, credential_files: &[PathBuf]) {
    for (what, bytes) in [("stdout", &out.stdout), ("stderr", &out.stderr)] {
        if let Some(why) = leak(bytes) {
            panic!("{name}: {what} holds {why}");
        }
    }
    let mut files = Vec::new();
    written_files(&s.0, credential_files, &mut files);
    for f in files {
        if let Some(why) = leak(&fs::read(&f).unwrap()) {
            panic!("{name}: {} holds {why}", f.display());
        }
    }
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

/// One scenario run: its output and the scratch folder it ran in (kept for the checks).
#[cfg(feature = "test-transport")]
struct Ran {
    out: Output,
    scratch: Scratch,
    /// The fixture home's credential files (as copied in).
    credentials: Vec<PathBuf>,
}

#[cfg(feature = "test-transport")]
fn run_scenario_in(name: &str, extra: &[&str]) -> Ran {
    run_scenario_staged(name, extra, |_| {})
}

/// `run_scenario_in`; `staged` runs once the fixture home is copied in, right before the
/// helper starts (037b review L2: the times of a copied file are taken there).
#[cfg(feature = "test-transport")]
fn run_scenario_staged(name: &str, extra: &[&str], staged: impl FnOnce(&Scratch)) -> Ran {
    let dir = scenarios_dir().join(name);
    assert!(
        dir.join("scenario.json").is_file(),
        "scenario {name}: no fixture directory (the provider is not in 2.0 yet)"
    );
    let s = Scratch::new(name);
    let mut credentials = Vec::new();
    if dir.join("home").is_dir() {
        copy_home(&dir.join("home"), &s.home());
        written_files(&s.home(), &[], &mut credentials);
    }
    let d = dir.to_str().expect("utf-8 path").to_owned();
    let mut args = vec!["--test-fixtures", d.as_str()];
    args.extend_from_slice(extra);
    let bin = helper();
    staged(&s);
    let out = spawn_in(&bin, &args, &s);
    // Every scenario run is scanned (037a review L3).
    scan(&format!("{name} {extra:?}"), &out, &s, &credentials);
    Ran {
        out,
        scratch: s,
        credentials,
    }
}

#[cfg(feature = "test-transport")]
fn run_scenario(name: &str, extra: &[&str]) -> Output {
    run_scenario_in(name, extra).out
}

/// The config folder of a provider's default account below `home`.
#[cfg(feature = "test-transport")]
fn default_home(home: &Path, provider: &str) -> PathBuf {
    match provider {
        "claude" => home.join(".claude"),
        "codex" => home.join(".codex"),
        "grok" => home.join(".grok"),
        "cursor" => home.join(".cursor"),
        "copilot" => home.join(".config/github-copilot"),
        "devin" => home.join(".local/share/devin"),
        "antigravity" => home.join(".gemini/antigravity-cli"),
        other => panic!("no default home for {other}"),
    }
}

/// v3: each report's `account.key` must be the scratch home's own key; it is then
/// replaced by the golden's (the goldens use `/hw-golden/<folder>`).
#[cfg(feature = "test-transport")]
fn check_account_keys(name: &str, got: &mut JsonValue, want: &JsonValue, home: &Path) {
    let n = got["providers"].as_array().map_or(0, Vec::len);
    assert_eq!(
        n,
        want["providers"].as_array().map_or(0, Vec::len),
        "{name}: providers"
    );
    for i in 0..n {
        let id = got["providers"][i]["id"].as_str().unwrap().to_owned();
        // As the helper: the canonical folder, or the path as given when it does not
        // exist (Cursor's `~/.cursor` with only the editor's database).
        let given = default_home(home, &id);
        let dir = fs::canonicalize(&given).unwrap_or(given);
        let key =
            hw_contract::model::AccountKey::from_canonical_home(dir.as_os_str().as_encoded_bytes())
                .unwrap();
        assert_eq!(
            got["providers"][i]["account"]["key"].as_str(),
            Some(key.as_str()),
            "{name}: account.key is not the key of the scratch home"
        );
        got["providers"][i]["account"]["key"] = want["providers"][i]["account"]["key"].clone();
    }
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
    check_with(scenario, golden, &[]);
}

#[cfg(feature = "test-transport")]
fn check_with(scenario: &str, golden: &str, extra: &[&str]) {
    check_changed(scenario, golden, extra, &[]);
}

/// A documented, intentional change from a 1.x golden in one field of its one report:
/// `key` holds `v2[0]` (`v3[0]`), which becomes `v2[1]` (`v3[1]`); JSON texts. The
/// goldens stay the 1.x record (hw-contract's own test keeps v2 and v3 in step).
#[cfg(feature = "test-transport")]
#[derive(Clone, Copy)]
struct Change {
    key: &'static str,
    v2: [&'static str; 2],
    v3: [&'static str; 2],
}

/// 037d: a real `agy` names no plan (vm-agy "Signed-in run"); 1.x read it from
/// `loadCodeAssist`.
#[cfg(feature = "test-transport")]
const NO_PLAN: Change = Change {
    key: "plan",
    v2: ["\"Pro\"", "null"],
    v3: ["\"Pro\"", "null"],
};

/// 037 decision 18: agy runs at most every 5 minutes, so a rate limit's retry is never
/// before the floor (`pacing::settle`): agy's `retryDelay` of 120 s shows as 5 minutes.
#[cfg(feature = "test-transport")]
const PACED_RETRY: Change = Change {
    key: "retry_at",
    v2: [
        "\"2027-01-15T00:02:00+00:00\"",
        "\"2027-01-15T00:05:00+00:00\"",
    ],
    v3: ["\"2027-01-15T00:02:00Z\"", "\"2027-01-15T00:05:00Z\""],
};

#[cfg(feature = "test-transport")]
fn check_changed(scenario: &str, golden: &str, extra: &[&str], changes: &[Change]) {
    let mut v2 = vec!["--json"];
    v2.extend_from_slice(extra);
    let ran = run_scenario_in(scenario, &v2);
    let out = ran.out;
    assert_eq!(
        out.status.code(),
        Some(0),
        "{scenario}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(out.stderr.is_empty(), "{scenario}: stderr");
    let mut want = fs::read(repo().join(format!("tests/fixtures/golden/{golden}.json"))).unwrap();
    for c in changes {
        let text = String::from_utf8(want).unwrap();
        let from = format!("\"{}\":{}", c.key, c.v2[0]);
        assert_eq!(text.matches(&from).count(), 1, "{golden}: one {from}");
        want = text
            .replace(&from, &format!("\"{}\":{}", c.key, c.v2[1]))
            .into_bytes();
    }
    assert!(
        out.stdout == want,
        "{scenario}: v2 bytes differ from golden/{golden}.json\n got: {}",
        String::from_utf8_lossy(&out.stdout)
    );

    let mut v3 = vec!["--json", "--schema=3"];
    v3.extend_from_slice(extra);
    let ran = run_scenario_in(scenario, &v3);
    let out = &ran.out;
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
    let mut want = parse_json_value(
        &fs::read(repo().join(format!("tests/fixtures/golden-v3/{golden}.json"))).unwrap(),
    )
    .unwrap();
    for c in changes {
        let n = want["providers"].as_array().map_or(0, Vec::len);
        assert_eq!(n, 1, "{golden}: one report");
        let [from, to] = c.v3.map(|v| parse_json_value(v.as_bytes()).unwrap());
        assert_eq!(want["providers"][0][c.key], from, "{golden}: {}", c.key);
        want["providers"][0][c.key] = to;
    }
    // The v3 goldens hold the plan's "2.0.0"; the version was checked above.
    got["helper_version"] = want["helper_version"].clone();
    if !scenario.starts_with("synthetic_") {
        check_account_keys(scenario, &mut got, &want, &ran.scratch.home());
    }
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

    /// A scenario without synthetic data is a provider run: an empty home has nothing
    /// installed (037a; before 037 this exited 2).
    #[test]
    fn an_empty_home_reports_no_providers() {
        let out = run_scenario("clock_only", &["--json"]);
        assert_eq!(out.status.code(), Some(0));
        assert!(out.stderr.is_empty());
        let v = parse_json_value(&out.stdout).unwrap();
        assert_eq!(v["installed_provider_ids"], JsonValue::Array(vec![]));
        assert_eq!(v["providers"], JsonValue::Array(vec![]));
    }

    /// The provider scenarios of 037a: v2 bytes and v3 values equal the goldens.
    #[test]
    fn claude_ok() {
        check("claude_ok", "claude_ok");
    }

    #[test]
    fn claude_rate_limited() {
        check("claude_rate_limited", "claude_rate_limited");
    }

    #[test]
    fn claude_schema_changed() {
        check("claude_schema_changed", "claude_schema_changed");
    }

    #[test]
    fn claude_server_error() {
        check("claude_server_error", "claude_server_error");
    }

    /// 037 audit L2 (decisions 8 and 26): `--refresh=claude` is refused in every build
    /// before anything is read: exit 2, one fixed line, nothing on stdout; the credential
    /// file is untouched and no lock folder is made. golden/claude_refresh_ok.json stays
    /// the 1.x record; the refresh code stays, proven by `claude::tests` in hw-providers,
    /// for the slice that enables it.
    #[test]
    fn claude_refresh_is_refused_and_writes_nothing() {
        for extra in [
            &["--json", "--refresh=claude"][..],
            &["--json", "--schema=3", "--refresh=codex,claude"],
        ] {
            let ran = run_scenario_in("claude_refresh_ok", extra);
            assert_eq!(ran.out.status.code(), Some(2), "{extra:?}");
            assert!(ran.out.stdout.is_empty(), "{extra:?}");
            assert_eq!(
                ran.out.stderr,
                b"hearthwire: --refresh=claude is held back until it can take all of Claude Code's locks\n",
                "{extra:?}"
            );
            let home = ran.scratch.home().join(".claude");
            assert_eq!(
                fs::read(home.join(".credentials.json")).unwrap(),
                fs::read(
                    scenarios_dir()
                        .join("claude_refresh_ok")
                        .join("home")
                        .join("dot-claude")
                        .join("dot-credentials.json")
                )
                .unwrap(),
                "untouched"
            );
            assert!(!home.join(".oauth_refresh.lock").exists());
        }
    }

    /// Read-only default (plan Q4): the same scenario without `--refresh` never sends the
    /// refresh token; v2 shows a sign-in error, v3 `paused`; the file is untouched.
    #[test]
    fn claude_refused_token_is_paused_without_refresh() {
        paused_check("claude_refresh_ok", "claude", &[]);
    }

    #[test]
    fn codex_ok() {
        check("codex_ok", "codex_ok");
    }

    #[test]
    fn codex_rate_limited() {
        check("codex_rate_limited", "codex_rate_limited");
    }

    #[test]
    fn codex_schema_changed() {
        check("codex_schema_changed", "codex_schema_changed");
    }

    #[test]
    fn codex_server_error() {
        check("codex_server_error", "codex_server_error");
    }

    /// Intentionally changed from 1.x (build-a.md, 037 decision 14): Codex has no lock of
    /// its own and Omarchy takes none for it, so it is never refreshed, also with
    /// `--refresh=codex`; the refused token is paused (decision 5).
    /// golden/codex_refresh_ok.json stays the 1.x record.
    #[test]
    fn codex_refresh_ok_fails_closed() {
        paused_check("codex_refresh_ok", "codex", &[]);
        paused_check("codex_refresh_ok", "codex", &["--refresh=codex"]);
    }

    /// The provider scenarios of 037b: Grok.
    #[test]
    fn grok_ok() {
        check("grok_ok", "grok_ok");
    }

    #[test]
    fn grok_rate_limited() {
        check("grok_rate_limited", "grok_rate_limited");
    }

    #[test]
    fn grok_server_error() {
        check("grok_server_error", "grok_server_error");
    }

    #[test]
    fn grok_schema_changed() {
        check("grok_schema_changed", "grok_schema_changed");
    }

    /// 028 B2: a weekly period without a percent is a changed response, not 0 %.
    #[test]
    fn grok_missing_percent() {
        check("grok_missing_percent", "grok_missing_percent");
    }

    /// Intentionally changed from 1.x (build-b.md, 037 decision 14): Grok has no lock of
    /// its own and Omarchy takes none for it, so it is never refreshed, also with
    /// `--refresh=grok`; the refused token is paused (decision 5).
    /// golden/grok_refresh_ok.json stays the 1.x record.
    #[test]
    fn grok_refresh_ok_fails_closed() {
        paused_check("grok_refresh_ok", "grok", &[]);
        paused_check("grok_refresh_ok", "grok", &["--refresh=grok"]);
    }

    /// The provider scenarios of 037b: Cursor (read only in every mode).
    #[test]
    fn cursor_ok() {
        check("cursor_ok", "cursor_ok");
    }

    #[test]
    fn cursor_rate_limited() {
        check("cursor_rate_limited", "cursor_rate_limited");
    }

    #[test]
    fn cursor_server_error() {
        check("cursor_server_error", "cursor_server_error");
    }

    #[test]
    fn cursor_schema_changed() {
        check("cursor_schema_changed", "cursor_schema_changed");
    }

    /// Intentionally changed from 1.x (plan §2.5, build-b.md): Cursor is never refreshed
    /// (a refresh would write the editor's database), so an expired token is paused, with
    /// and without `--refresh=cursor`. golden/cursor_refresh_ok.json stays the 1.x record.
    #[test]
    fn cursor_refresh_ok_is_paused_in_every_mode() {
        paused_check("cursor_refresh_ok", "cursor", &[]);
        paused_check("cursor_refresh_ok", "cursor", &["--refresh=cursor"]);
    }

    /// Plan §2.5 through the CLI: after a run (and one with `--refresh=cursor`) the
    /// editor's folder holds only `state.vscdb`, byte-equal to the fixture (no `-wal`,
    /// `-shm` or journal), with the mtime and ctime (to the ns) it had before the run.
    #[test]
    fn cursor_never_writes_the_state_database() {
        use std::os::unix::fs::MetadataExt;
        const DB: &str = ".config/Cursor/User/globalStorage/state.vscdb";
        let times = |p: &Path| {
            let m = fs::metadata(p).unwrap();
            (m.mtime(), m.mtime_nsec(), m.ctime(), m.ctime_nsec())
        };
        for extra in [&["--json"][..], &["--json", "--refresh=cursor"]] {
            let mut before = None;
            let ran = run_scenario_staged("cursor_ok", extra, |s| {
                before = Some(times(&s.home().join(DB)));
                // A write in the same clock tick would keep the times: wait one out.
                std::thread::sleep(std::time::Duration::from_millis(20));
            });
            assert_eq!(ran.out.status.code(), Some(0));
            assert_eq!(
                Some(times(&ran.scratch.home().join(DB))),
                before,
                "{extra:?}: the state database's times changed"
            );
            let folder = ran.scratch.home().join(".config/Cursor/User/globalStorage");
            let names: Vec<String> = fs::read_dir(&folder)
                .unwrap()
                .map(|e| e.unwrap().file_name().into_string().unwrap())
                .collect();
            assert_eq!(names, ["state.vscdb"], "{extra:?}");
            let orig = scenarios_dir()
                .join("cursor_ok")
                .join("home")
                .join("dot-config/Cursor/User/globalStorage/state.vscdb");
            assert_eq!(
                fs::read(folder.join("state.vscdb")).unwrap(),
                fs::read(orig).unwrap()
            );
        }
    }

    /// Plan §1 C (030): the Cursor CLI's `~/.cursor/auth.json` alone reads like the
    /// editor's sign-in (the same numbers as `cursor_ok`).
    #[test]
    fn cursor_cli_auth_json_alone() {
        let v2 = run_scenario("cursor_cli_auth", &["--json"]);
        let want = fs::read(repo().join("tests/fixtures/golden/cursor_ok.json")).unwrap();
        assert!(v2.stdout == want, "{}", String::from_utf8_lossy(&v2.stdout));
    }

    /// Copilot has no 1.x goldens: its scenarios check the values here. The Credits
    /// window is valid in v3 (037a rule: only Codex credits are billing only).
    #[test]
    fn copilot_ok() {
        let out = run_scenario("copilot_ok", &["--json"]);
        assert_eq!(out.status.code(), Some(0));
        assert!(out.stderr.is_empty());
        let v = parse_json_value(&out.stdout).unwrap();
        assert_eq!(v["installed_provider_ids"], serde_json_array(&["copilot"]));
        let p = &v["providers"][0];
        assert_eq!(p["status"], "ok");
        assert_eq!(p["plan"], "Individual Pro");
        let w: Vec<(String, f64, String)> = p["windows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|w| {
                (
                    w["kind"].as_str().unwrap().to_owned(),
                    w["used_percent"].as_f64().unwrap(),
                    w["resets_at"].as_str().unwrap().to_owned(),
                )
            })
            .collect();
        let reset = "2027-02-01T00:00:00+00:00".to_owned();
        assert_eq!(
            w,
            [
                ("credits".to_owned(), 25.0, reset.clone()),
                ("completions".to_owned(), 25.0, reset)
            ]
        );
        let ran = run_scenario_in("copilot_ok", &["--json", "--schema=3"]);
        let v = parse_json_value(&ran.out.stdout).unwrap();
        let p = &v["providers"][0];
        assert_eq!(p["status"], "ok");
        assert_eq!(p["windows"][0]["id"], "credits");
        assert_eq!(p["windows"][0]["kind"], "monthly");
        assert_eq!(p["windows"][0]["resets_at"], "2027-02-01T00:00:00Z");
        let dir = fs::canonicalize(default_home(&ran.scratch.home(), "copilot")).unwrap();
        let key =
            hw_contract::model::AccountKey::from_canonical_home(dir.as_os_str().as_encoded_bytes())
                .unwrap();
        assert_eq!(p["account"]["key"].as_str(), Some(key.as_str()));
    }

    /// 030 item 4 through the CLI: a 403 with `X-RateLimit-Remaining: 0` is rate limited
    /// until the reset; the server's text never reaches the output.
    #[test]
    fn copilot_rate_limited() {
        let out = run_scenario("copilot_rate_limited", &["--json"]);
        let v = parse_json_value(&out.stdout).unwrap();
        let p = &v["providers"][0];
        assert_eq!(p["status"], "rate_limited");
        assert_eq!(p["failure_kind"], "rate_limited");
        assert_eq!(
            p["error_message"],
            "GitHub Copilot is rate limited. Try again later."
        );
        assert_eq!(p["retry_at"], "2027-01-15T00:10:00+00:00");
    }

    /// A refused GitHub token is the 1.x sign-in error (not `paused`: GitHub tokens have
    /// no refresh), and the sign-in file is untouched.
    #[test]
    fn copilot_unauthenticated() {
        let ran = run_scenario_in("copilot_unauthenticated", &["--json"]);
        let v = parse_json_value(&ran.out.stdout).unwrap();
        let p = &v["providers"][0];
        assert_eq!(p["status"], "unauthenticated");
        assert_eq!(p["failure_kind"], "authentication");
        assert_eq!(
            p["error_message"],
            "GitHub token expired. Run `gh auth login` again."
        );
        let orig = scenarios_dir()
            .join("copilot_unauthenticated")
            .join("home")
            .join("dot-config/github-copilot/apps.json");
        assert_eq!(
            fs::read(&ran.credentials[0]).unwrap(),
            fs::read(orig).unwrap()
        );
    }

    /// A refused token, read only: v2 unauthenticated and v3 paused, both with the one
    /// `PAUSED` sentence (037 decision 6; v3 has no numbers: nothing was cached), no
    /// refresh POST.
    fn paused_check(scenario: &str, provider: &str, extra: &[&str]) {
        let sentence = hw_contract::vocab::PAUSED;
        let mut args = vec!["--json"];
        args.extend_from_slice(extra);
        let ran = run_scenario_in(scenario, &args);
        assert_eq!(ran.out.status.code(), Some(0), "{provider}");
        assert!(ran.out.stderr.is_empty());
        assert!(ran.out.stderr.is_empty());
        let v = parse_json_value(&ran.out.stdout).unwrap();
        let p = &v["providers"][0];
        assert_eq!(p["status"], "unauthenticated");
        assert_eq!(p["failure_kind"], "authentication");
        assert_eq!(p["error_message"], sentence);
        for f in &ran.credentials {
            let name = f.strip_prefix(ran.scratch.home()).unwrap();
            let orig = scenarios_dir().join(scenario).join("home").join(
                name.iter()
                    .map(|c| {
                        let c = c.to_str().unwrap();
                        c.strip_prefix('.')
                            .map_or(c.to_owned(), |n| format!("dot-{n}"))
                    })
                    .collect::<PathBuf>(),
            );
            assert_eq!(fs::read(f).unwrap(), fs::read(orig).unwrap(), "untouched");
        }
        args.push("--schema=3");
        let out = run_scenario(scenario, &args);
        let v = parse_json_value(&out.stdout).unwrap();
        let p = &v["providers"][0];
        assert_eq!(p["status"], "paused");
        assert_eq!(p["failure_kind"], "authentication");
        assert_eq!(p["message"], sentence);
        assert_eq!(p["stale"], false);
        assert_eq!(p["windows"], JsonValue::Array(vec![]));
    }

    /// 037c Devin and Antigravity goldens, plus Antigravity without its CLI.
    #[test]
    fn devin_goldens() {
        for name in [
            "devin_ok",
            "devin_rate_limited",
            "devin_schema_changed",
            "devin_server_error",
            "devin_unauthenticated",
            "devin_unreachable",
        ] {
            check(name, name);
        }
    }

    /// Antigravity through a fake `agy` (a `/bin/sh` script in the fixture home's
    /// `~/.local/bin`) that prints the recorded answer shape of a real `agy` 1.6.0 (037d,
    /// values replaced). 1.x scraped and refreshed tokens itself; `agy` does its own
    /// sign-in, so `antigravity_refresh_ok` is the same answer as `antigravity_ok` and the
    /// scraping tests are gone on purpose (plan Q5). The v3 goldens' `account.key` is now
    /// over agy's own folder `~/.gemini/antigravity-cli` (1.x had no account folder).
    /// Intentionally changed from 1.x (037d): `agy` names no plan, so the two good
    /// readings have `plan: null` where 1.x showed "Pro" (`NO_PLAN`); the rate limit's
    /// retry is the 5-minute floor, not agy's 2 minutes (`PACED_RETRY`).
    #[test]
    fn antigravity_goldens() {
        for name in ["antigravity_ok", "antigravity_refresh_ok"] {
            check_changed(name, name, &[], &[NO_PLAN]);
        }
        check_changed(
            "antigravity_rate_limited",
            "antigravity_rate_limited",
            &[],
            &[PACED_RETRY],
        );
        for name in ["antigravity_schema_changed", "antigravity_server_error"] {
            check(name, name);
        }
    }

    /// Plan Q5: Antigravity installed (its editor's folder) but no `agy` on the search
    /// path: "Install Antigravity's CLI." (error, no failure kind), nothing on stderr,
    /// no request.
    #[test]
    fn antigravity_without_its_cli() {
        let out = run_scenario("antigravity_no_cli", &["--json", "--schema=3"]);
        assert_eq!(out.status.code(), Some(0));
        assert!(out.stderr.is_empty());
        let v = parse_json_value(&out.stdout).unwrap();
        let p = &v["providers"][0];
        assert_eq!(p["id"], "antigravity");
        assert_eq!(p["status"], "error");
        assert_eq!(p["failure_kind"], JsonValue::Null);
        assert_eq!(p["message"], hw_contract::vocab::INSTALL_AGY);
        let out = run_scenario("antigravity_no_cli", &["--json"]);
        let v = parse_json_value(&out.stdout).unwrap();
        assert_eq!(
            v["providers"][0]["error_message"],
            hw_contract::vocab::INSTALL_AGY
        );
    }

    /// 037d (vm-agy A13): a real not-signed-in `agy` asks for a sign-in on stderr and
    /// waits 60 s. Through the CLI, with the real 30 s limit, the run ends at once:
    /// "Not logged in" with the keyring hint (no bus), v2 and v3, nothing on stderr, the
    /// waiting agy gone. `--session-bus=antigravity` is accepted; a fixture run never
    /// passes a bus address, so agy still runs without one, and the sentence is the plain
    /// "Not logged in" (review-d L2: the hint would name a setting that is already on).
    #[test]
    fn a_not_signed_in_agy_is_not_logged_in_at_once() {
        for extra in [
            &["--json", "--schema=3"][..],
            &["--json", "--schema=3", "--session-bus=antigravity"],
            &["--json"],
        ] {
            let t0 = std::time::Instant::now();
            let ran = run_scenario_in("antigravity_not_signed_in", extra);
            let took = t0.elapsed();
            let pid: i32 =
                fs::read_to_string(ran.scratch.home().join(".gemini/antigravity-cli/agy.pid"))
                    .unwrap()
                    .trim()
                    .parse()
                    .unwrap();
            let _cleanup = KillLeft(vec![pid]);
            assert!(
                took < std::time::Duration::from_secs(10),
                "{extra:?}: {took:?}"
            );
            assert_eq!(ran.out.status.code(), Some(0), "{extra:?}");
            assert!(ran.out.stderr.is_empty(), "{extra:?}: stderr");
            assert!(!still_runs(pid), "{extra:?}: the waiting agy still runs");
            let v = parse_json_value(&ran.out.stdout).unwrap();
            let p = &v["providers"][0];
            // A fixture run passes no bus address on, so an opted-in one is refused.
            let sentence = if extra.contains(&"--session-bus=antigravity") {
                hw_contract::vocab::AGY_BUS_REFUSED
            } else {
                hw_contract::vocab::AGY_KEYRING_HINT
            };
            if extra.contains(&"--schema=3") {
                assert_eq!(p["id"], "antigravity");
                assert_eq!(p["status"], "unauthenticated");
                assert_eq!(p["failure_kind"], "authentication");
                assert_eq!(p["message"], sentence, "{extra:?}");
            } else {
                assert_eq!(p["provider_id"], "antigravity");
                assert_eq!(p["status"], "unauthenticated");
                assert_eq!(p["error_message"], sentence, "{extra:?}");
            }
        }
    }

    /// The pids an `antigravity_escapee` run noted, for the checks and the cleanup.
    fn escapee_pids(home: &Path) -> Vec<i32> {
        ["kept-env.pid", "no-env.pid"]
            .iter()
            .filter_map(|f| {
                fs::read_to_string(home.join(".gemini/antigravity-cli").join(f))
                    .ok()?
                    .trim()
                    .parse()
                    .ok()
            })
            .collect()
    }

    /// Whether `pid` still runs (a zombie counts as gone): looked at for up to 3 s.
    fn still_runs(pid: i32) -> bool {
        let t = std::time::Instant::now();
        while t.elapsed() < std::time::Duration::from_secs(3) {
            match fs::read_to_string(format!("/proc/{pid}/stat")) {
                Err(_) => return false,
                Ok(st)
                    if st
                        .rsplit_once(") ")
                        .is_some_and(|(_, r)| r.starts_with('Z')) =>
                {
                    return false;
                }
                Ok(_) => std::thread::sleep(std::time::Duration::from_millis(20)),
            }
        }
        true
    }

    /// Test cleanup: whatever the outcome, a `sleep` left by the fake agy is killed.
    struct KillLeft(Vec<i32>);
    impl Drop for KillLeft {
        fn drop(&mut self) {
            for pid in &self.0 {
                let cmd = fs::read(format!("/proc/{pid}/cmdline")).unwrap_or_default();
                if cmd.starts_with(b"/usr/bin/sleep") {
                    let _ = Command::new("/usr/bin/kill")
                        .args(["-KILL", &pid.to_string()])
                        .status();
                }
            }
        }
    }

    /// 037c review M1, end to end: an `agy` that leaves two processes behind in their own
    /// sessions, both holding its stdout (one keeps its environment, one clears it). The
    /// answer is read at once (not a 30 s "could not be reached"), and when the helper
    /// ends, neither process is left: the helper adopted them (subreaper), killed the
    /// one it could tell to be the run's after the run, and the other at the end of the
    /// usage run.
    #[test]
    fn an_agy_that_leaves_processes_behind() {
        let t0 = std::time::Instant::now();
        let ran = run_scenario_in("antigravity_escapee", &["--json", "--schema=3"]);
        let took = t0.elapsed();
        let pids = escapee_pids(&ran.scratch.home());
        let _cleanup = KillLeft(pids.clone());
        assert_eq!(pids.len(), 2, "the fake agy did not run");
        assert_eq!(ran.out.status.code(), Some(0));
        let v = parse_json_value(&ran.out.stdout).unwrap();
        assert_eq!(v["providers"][0]["id"], "antigravity");
        assert_eq!(v["providers"][0]["status"], "ok", "{v:?}");
        assert!(took < std::time::Duration::from_secs(15), "{took:?}");
        for pid in pids {
            assert!(!still_runs(pid), "a process agy left is still running");
        }
    }

    /// 037c multi-account (plan M): the default Codex home (Omarchy's registry primary
    /// "Main", with the empty `home` Omarchy writes for it, 037d) and a registry account
    /// "Work" (its email is never shown).
    /// v3 lists both, one primary; v2 keeps one entry per provider, the first (1.x).
    /// Both runs are scanned (no email, no token in any output or file).
    #[test]
    fn several_accounts_of_one_provider() {
        let ran = run_scenario_in("multi_account", &["--json", "--schema=3"]);
        assert_eq!(ran.out.status.code(), Some(0));
        assert!(ran.out.stderr.is_empty());
        let v = parse_json_value(&ran.out.stdout).unwrap();
        let ps = v["providers"].as_array().unwrap();
        let seen: Vec<_> = ps
            .iter()
            .map(|p| {
                (
                    p["id"].as_str().unwrap().to_owned(),
                    p["status"].as_str().unwrap().to_owned(),
                    p["account"]["label"].as_str().unwrap().to_owned(),
                    p["account"]["source"].as_str().unwrap().to_owned(),
                    p["account"]["primary"].as_bool().unwrap(),
                )
            })
            .collect();
        let row = |l: &str, primary| {
            (
                "codex".to_owned(),
                "ok".to_owned(),
                l.to_owned(),
                "omarchy".to_owned(),
                primary,
            )
        };
        assert_eq!(seen, vec![row("Main", true), row("Work", false)]);
        let home = ran.scratch.home();
        for (p, dir) in ps
            .iter()
            .zip([home.join(".codex"), home.join("accounts/codex-work")])
        {
            let dir = fs::canonicalize(dir).unwrap();
            let key = hw_contract::model::AccountKey::from_canonical_home(
                dir.as_os_str().as_encoded_bytes(),
            )
            .unwrap();
            assert_eq!(p["account"]["key"].as_str(), Some(key.as_str()));
        }
        // Each account has its own last-good file.
        let cache = home.join(".cache/hearthwire/limits");
        assert_eq!(fs::read_dir(&cache).unwrap().count(), 2);
        // v2 prints one account per provider and reads only that one (review M2): one
        // usage request, so one last-good file.
        let ran = run_scenario_in("multi_account", &["--json"]);
        let v = parse_json_value(&ran.out.stdout).unwrap();
        assert_eq!(v["providers"].as_array().unwrap().len(), 1);
        assert_eq!(v["providers"][0]["provider_id"], "codex");
        let cache = ran.scratch.home().join(".cache/hearthwire/limits");
        assert_eq!(fs::read_dir(&cache).unwrap().count(), 1);
    }

    /// The scan's own positive control: each kind of leak is caught.
    #[test]
    fn the_output_scan_catches_leaks() {
        for bad in [
            &b"fixture-tok-claude-access"[..],
            b"me@example",
            b"eyJhbGciOi",
            b"Authorization: Bearer x",
            b"sk-proj-1",
            b"ghp_abc",
            b"{\"refresh_token\":1}",
        ] {
            assert!(leak(bad).is_some(), "{}", String::from_utf8_lossy(bad));
        }
        assert_eq!(leak(b"{\"status\":\"ok\"}"), None);
    }

    /// The last-good cache through the CLI (v3 only): a good run stores the numbers; a
    /// later failing run in the same home shows them as stale, v2 does not.
    #[test]
    fn v3_keeps_the_last_good_numbers_as_stale() {
        let s = Scratch::new("stale");
        copy_home(&scenarios_dir().join("codex_ok/home"), &s.home());
        let mut credentials = Vec::new();
        written_files(&s.home(), &[], &mut credentials);
        // Every run here is scanned too (037a review L3).
        let run = |args: &[&str]| {
            let out = spawn_in(&helper(), args, &s);
            scan(&format!("stale {args:?}"), &out, &s, &credentials);
            out
        };
        let fixtures = |n: &str| scenarios_dir().join(n).to_str().unwrap().to_owned();
        let ok = fixtures("codex_ok");
        let out = run(&["--test-fixtures", &ok, "--json", "--schema=3"]);
        assert_eq!(out.status.code(), Some(0));
        let cache = s.home().join(".cache/hearthwire/limits");
        let files: Vec<_> = fs::read_dir(&cache).unwrap().collect();
        assert_eq!(files.len(), 1);
        // Within 15 s the probe is reused; the clock is fixed, so the server error
        // scenario gets the stored reading back: ok, fetched_at kept.
        let err = fixtures("codex_server_error");
        let out = run(&["--test-fixtures", &err, "--json", "--schema=3"]);
        let v = parse_json_value(&out.stdout).unwrap();
        assert_eq!(v["providers"][0]["status"], "ok");
        // Age the stored reading past the reuse window: now the failure shows the
        // numbers as stale in v3, and v2 shows the 1.x error with no numbers.
        let f = files[0].as_ref().unwrap().path();
        let text = fs::read_to_string(&f).unwrap();
        fs::write(
            &f,
            text.replace("2027-01-15T00:00:00Z", "2027-01-14T23:50:00Z"),
        )
        .unwrap();
        let out = run(&["--test-fixtures", &err, "--json", "--schema=3"]);
        let v = parse_json_value(&out.stdout).unwrap();
        let p = &v["providers"][0];
        assert_eq!(p["status"], "error");
        assert_eq!(p["stale"], true);
        assert_eq!(p["fetched_at"], "2027-01-14T23:50:00Z");
        assert_eq!(p["windows"].as_array().unwrap().len(), 4);
        let out = run(&["--test-fixtures", &err, "--json"]);
        let v = parse_json_value(&out.stdout).unwrap();
        assert_eq!(v["providers"][0]["windows"], JsonValue::Array(vec![]));
        assert_eq!(v["providers"][0]["last_updated"], JsonValue::Null);
        assert!(leak(&fs::read(&f).unwrap()).is_none(), "the cache file");
    }
}

/// Every golden (`with_test_transport`), with the ones 2.0 changed on purpose
/// (`claude_refresh_ok`: `--refresh=claude` is refused, 037 audit L2;
/// `codex_refresh_ok`, `grok_refresh_ok`: never refreshed, 037 decision 14;
/// `cursor_refresh_ok`: no write-back in any mode; see their `*_fails_closed` /
/// `*_in_every_mode` tests; `antigravity_refresh_ok`: `agy` signs in itself; Antigravity:
/// no plan, a paced retry, `NO_PLAN` and `PACED_RETRY`).
const RUN: &[&str] = &[
    "antigravity_ok",
    "antigravity_rate_limited",
    "antigravity_refresh_ok",
    "antigravity_schema_changed",
    "antigravity_server_error",
    "claude_ok",
    "claude_rate_limited",
    "claude_refresh_ok",
    "claude_schema_changed",
    "claude_server_error",
    "codex_ok",
    "codex_rate_limited",
    "codex_refresh_ok",
    "codex_schema_changed",
    "codex_server_error",
    "cursor_ok",
    "cursor_rate_limited",
    "cursor_refresh_ok",
    "cursor_schema_changed",
    "cursor_server_error",
    "devin_ok",
    "devin_rate_limited",
    "devin_schema_changed",
    "devin_server_error",
    "devin_unauthenticated",
    "devin_unreachable",
    "grok_missing_percent",
    "grok_ok",
    "grok_rate_limited",
    "grok_refresh_ok",
    "grok_schema_changed",
    "grok_server_error",
];

/// Every v2 golden is run (037c: none pending).
#[test]
fn every_golden_is_listed() {
    let mut names: Vec<String> = fs::read_dir(repo().join("tests/fixtures/golden"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .map(|p| p.file_stem().unwrap().to_str().unwrap().to_owned())
        .collect();
    names.sort();
    let mut listed: Vec<String> = RUN.iter().map(|s| (*s).to_owned()).collect();
    listed.sort();
    assert_eq!(names, listed, "add the new golden's scenario to RUN");
}
