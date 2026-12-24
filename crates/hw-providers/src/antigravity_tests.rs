//! Antigravity tests: a fake `agy` (a `/bin/sh` script using shell builtins only, since
//! its PATH holds nothing else) proves the argv, the environment, the scratch HOME and
//! its link, the stub opener, closed stdin and the cleanup; `outcome` and `map` carry
//! the 1.x mappers (tests/test_additional_providers.py summary/legacy/plan cases).
use super::*;
use crate::testkit::{Script, context, dirs_in, scratch, ts};
use hw_contract::catalog::ProviderId;
use hw_contract::num::Number;
use hw_contract::vocab::Status;
use hw_core::discovery::EnvValues;
use hw_core::secret::Secret;
use hw_core::storage::XdgDirs;
use serde_json::json;
use std::os::unix::fs::PermissionsExt;

const NOW: &str = "2027-01-15T00:00:00Z";

struct NoEnv;
impl EnvValues for NoEnv {
    fn value(&self, _: &str) -> Option<String> {
        None
    }
    fn search_path(&self) -> String {
        String::new()
    }
}

struct Fx {
    s: PathBuf,
    dirs: XdgDirs,
    home: AccountHome,
    bin: PathBuf,
    rec: PathBuf,
}

/// A HOME with agy's own folder (and a marker file in it), a `bin/` and a record folder.
fn fx(tag: &str) -> Fx {
    let s = scratch(tag);
    let h = s.join("home");
    let home = crate::run::accounts(ProviderId::Antigravity, &NoEnv, Some(&h)).remove(0);
    std::fs::create_dir_all(&home.home).unwrap();
    std::fs::write(home.home.join("marker"), "agy-own-file\n").unwrap();
    let (bin, rec) = (s.join("bin"), s.join("rec"));
    std::fs::create_dir(&bin).unwrap();
    std::fs::create_dir(&rec).unwrap();
    Fx {
        dirs: dirs_in(&s),
        home,
        bin,
        rec,
        s,
    }
}

/// The fake `agy`: records what it got, prints `rec/answer`, exits with `rec/code`.
fn fake(f: &Fx, answer: &str, code: u8) {
    let r = f.rec.display();
    let script = format!(
        "#!/bin/sh\n\
         printf '%s\\n' \"$@\" > {r}/argv\n\
         export -p > {r}/env\n\
         pwd > {r}/cwd\n\
         command -v xdg-open > {r}/opener\n\
         IFS= read -r line < \"$HOME/.gemini/antigravity-cli/marker\"; printf '%s\\n' \"$line\" > {r}/marker\n\
         if IFS= read -r x; then printf 'open\\n' > {r}/stdin; else printf 'closed\\n' > {r}/stdin; fi\n\
         while IFS= read -r l; do printf '%s\\n' \"$l\"; done < {r}/answer\n\
         exit {code}\n"
    );
    // `read` drops a last line without its newline.
    std::fs::write(f.rec.join("answer"), format!("{answer}\n")).unwrap();
    let p = f.bin.join("agy");
    std::fs::write(&p, script).unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o700)).unwrap();
}

/// `export -p` (dash: `export N='v'`, bash: `declare -x N="v"`) as name -> value.
fn exported(text: &str) -> std::collections::BTreeMap<String, String> {
    let mut out = std::collections::BTreeMap::new();
    for line in text.lines() {
        let Some(rest) = line
            .strip_prefix("export ")
            .or_else(|| line.strip_prefix("declare -x "))
        else {
            continue;
        };
        let (name, value) = rest.split_once('=').unwrap_or((rest, ""));
        let value = value
            .strip_prefix('\'')
            .and_then(|v| v.strip_suffix('\''))
            .or_else(|| value.strip_prefix('"').and_then(|v| v.strip_suffix('"')))
            .unwrap_or(value);
        out.insert(name.to_owned(), value.to_owned());
    }
    out
}

fn read(f: &Fx, name: &str) -> String {
    std::fs::read_to_string(f.rec.join(name)).unwrap_or_default()
}

fn run_fx(f: &Fx) -> Reading {
    let t = Script::default();
    let mut ctx = context(&t, &f.dirs, ts(NOW), &[]);
    ctx.search_path = format!("relative/bin:{}", f.bin.display());
    let r = fetch_with(&ctx, &f.home, Duration::from_secs(20));
    assert!(t.calls().is_empty(), "Antigravity made a request itself");
    r
}

fn msg_of(r: &Reading) -> &str {
    r.message.as_ref().map_or("", |m| m.as_str())
}

fn summary() -> serde_json::Value {
    json!({
        "response": {"groups": [
            {"buckets": [
                {"bucketId": "gemini-weekly", "remainingFraction": 0.81},
                {"bucketId": "gemini-5h", "remainingFraction": 0.7, "resetTime": "2027-01-15T05:00:00Z"},
            ]},
            {"buckets": [
                {"bucketId": "3p-weekly", "remainingFraction": "0.5"},
                {"bucketId": "3p-5h", "remainingFraction": 0.6},
                {"bucketId": "3p-5h", "remainingFraction": 0.0},
                {"bucketId": "other", "remainingFraction": 0.1},
            ]},
        ]},
        "paidTier": {"name": "Google AI Pro"},
    })
}

fn exited(success: bool, out: &[u8]) -> Ran {
    Ran::Exited {
        success,
        out: Secret::new(out.to_vec()),
        over_cap: false,
    }
}

fn rows(r: &Reading) -> Vec<(MetricId, String, Number)> {
    r.windows
        .iter()
        .map(|w| (w.metric, w.label.as_str().to_owned(), w.used_percent))
        .collect()
}

/// The whole isolated run (module docs): exact argv, the only environment, cwd = the
/// scratch HOME, the link to agy's own folder read through, `xdg-open` = the stub,
/// stdin closed; afterwards the scratch folder is gone and agy's folder is untouched.
#[test]
fn agy_runs_isolated_with_the_fixed_argv_and_environment() {
    let f = fx("agy-run");
    fake(&f, &summary().to_string(), 0);
    let r = run_fx(&f);
    assert_eq!(r.status, Status::Ok, "{:?}", msg_of(&r));
    assert_eq!(
        read(&f, "argv"),
        "-p\n/usage\n--output-format\njson\n--log-file\n/dev/null\n"
    );
    let env = exported(&read(&f, "env"));
    let names: Vec<&str> = env
        .keys()
        .map(String::as_str)
        .filter(|n| !["PWD", "OLDPWD", "SHLVL", "_"].contains(n))
        .collect();
    assert_eq!(
        names,
        [
            "BROWSER",
            "DBUS_SESSION_BUS_ADDRESS",
            "HOME",
            "PATH",
            "TMPDIR",
            "XDG_CACHE_HOME",
            "XDG_CONFIG_HOME",
            "XDG_DATA_HOME",
            "XDG_STATE_HOME",
        ],
        "{env:?}"
    );
    assert_eq!(env["DBUS_SESSION_BUS_ADDRESS"], "disabled:");
    let rt = f.s.join("rt").join(hw_core::storage::APP_DIR);
    let home = PathBuf::from(&env["HOME"]);
    let scratch_root = home.parent().unwrap().to_path_buf();
    assert_eq!(scratch_root.parent().unwrap(), rt);
    assert!(
        scratch_root
            .file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with("agy-")
    );
    assert_eq!(read(&f, "cwd").trim(), env["HOME"]);
    for (k, v) in [
        ("TMPDIR", "tmp"),
        ("XDG_CONFIG_HOME", "home/.config"),
        ("XDG_CACHE_HOME", "home/.cache"),
        ("XDG_DATA_HOME", "home/.local/share"),
        ("XDG_STATE_HOME", "home/.local/state"),
        ("BROWSER", "bin/xdg-open"),
    ] {
        assert_eq!(env[k], scratch_root.join(v).to_str().unwrap(), "{k}");
    }
    // PATH: the stub folder, then only the absolute search-path folders.
    assert_eq!(
        env["PATH"],
        format!("{}:{}", scratch_root.join("bin").display(), f.bin.display())
    );
    assert_eq!(
        read(&f, "opener").trim(),
        scratch_root.join("bin/xdg-open").to_str().unwrap()
    );
    assert_eq!(read(&f, "marker"), "agy-own-file\n");
    assert_eq!(read(&f, "stdin"), "closed\n");
    // The scratch folder is gone; agy's folder and its file are still there.
    assert!(!scratch_root.exists());
    assert_eq!(
        std::fs::read_to_string(f.home.home.join("marker")).unwrap(),
        "agy-own-file\n"
    );
    assert_eq!(
        std::fs::read_dir(&rt).unwrap().count(),
        0,
        "a scratch folder left"
    );
}

/// Plan Q5: without `agy` on the search path (or only a relative folder, a file that is
/// not executable): "Install Antigravity's CLI." and nothing runs.
#[test]
fn without_agy_it_says_install() {
    let f = fx("agy-none");
    fake(&f, "{}", 0);
    std::fs::set_permissions(f.bin.join("agy"), std::fs::Permissions::from_mode(0o600)).unwrap();
    let r = run_fx(&f);
    assert_eq!(
        (r.status, r.failure_kind, msg_of(&r)),
        (Status::Error, None, INSTALL_AGY)
    );
    assert_eq!(read(&f, "argv"), "", "agy ran");
}

/// No agy folder (never signed in), or one that is a file: "Not logged in", nothing runs.
#[test]
fn without_its_folder_it_is_not_logged_in() {
    let f = fx("agy-out");
    fake(&f, "{}", 0);
    std::fs::remove_dir_all(&f.home.home).unwrap();
    let r = run_fx(&f);
    assert_eq!(
        (r.status, msg_of(&r)),
        (Status::Unauthenticated, NOT_LOGGED_IN)
    );
    std::fs::write(&f.home.home, b"x").unwrap();
    assert_eq!(run_fx(&f).status, Status::Unauthenticated);
    assert_eq!(read(&f, "argv"), "", "agy ran");
}

/// agy's folder of another user is no sign-in of ours: "Not logged in", agy never runs.
#[test]
fn a_folder_of_another_user_is_not_logged_in() {
    let f = fx("agy-owner");
    fake(&f, "{}", 0);
    let t = Script::default();
    let mut ctx = context(&t, &f.dirs, ts(NOW), &[]);
    ctx.search_path = f.bin.display().to_string();
    ctx.owner = hw_core::storage::Owner(ctx.owner.0.wrapping_add(1));
    let r = fetch_with(&ctx, &f.home, Duration::from_secs(20));
    assert_eq!(
        (r.status, msg_of(&r)),
        (Status::Unauthenticated, NOT_LOGGED_IN)
    );
    assert_eq!(read(&f, "argv"), "", "agy ran");
}

/// Without a private runtime folder there is no scratch HOME and agy never runs.
#[test]
fn without_a_private_runtime_folder_nothing_runs() {
    let f = fx("agy-rt");
    fake(&f, "{}", 0);
    std::fs::set_permissions(f.s.join("rt"), std::fs::Permissions::from_mode(0o755)).unwrap();
    let r = run_fx(&f);
    assert_eq!(
        (r.failure_kind, msg_of(&r)),
        (Some(FailureKind::Storage), NO_SCRATCH)
    );
    assert_eq!(read(&f, "argv"), "", "agy ran");
}

/// The deadline: a hanging agy is "could not be reached" (transient).
#[test]
fn a_hanging_agy_is_unreachable() {
    let f = fx("agy-hang");
    let p = f.bin.join("agy");
    std::fs::write(&p, "#!/bin/sh\nwhile :; do :; done\n").unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o700)).unwrap();
    let t = Script::default();
    let mut ctx = context(&t, &f.dirs, ts(NOW), &[]);
    ctx.search_path = f.bin.display().to_string();
    let started = std::time::Instant::now();
    let r = fetch_with(&ctx, &f.home, Duration::from_millis(500));
    assert!(started.elapsed() < Duration::from_secs(10));
    assert_eq!(
        (r.failure_kind, msg_of(&r)),
        (
            Some(FailureKind::Transient),
            "Antigravity could not be reached."
        )
    );
}

/// 037c review L6: at most two agy runs at once (`MAX_PARALLEL`). Four accounts read at the
/// same moment: each fake agy notes how many runs are going on as it starts (its own
/// file plus the others'), and no count is above two.
#[test]
fn at_most_two_agy_runs_at_once() {
    let f = fx("agy-par");
    let r = f.rec.display();
    let answer = summary().to_string();
    let script = format!(
        "#!/bin/sh\n\
         : > {r}/run.$$\n\
         set -- {r}/run.*\n\
         printf '%s\\n' \"$#\" >> {r}/counts\n\
         /usr/bin/sleep 1\n\
         /usr/bin/rm -f {r}/run.$$\n\
         printf '%s\\n' '{answer}'\n"
    );
    let p = f.bin.join("agy");
    std::fs::write(&p, script).unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o700)).unwrap();
    let t = Script::default();
    let mut ctx = context(&t, &f.dirs, ts(NOW), &[]);
    ctx.search_path = f.bin.display().to_string();
    let ctx = &ctx;
    let home = &f.home;
    let got: Vec<Status> = std::thread::scope(|sc| {
        let hs: Vec<_> = (0..4)
            .map(|_| sc.spawn(move || fetch_with(ctx, home, Duration::from_secs(20)).status))
            .collect();
        hs.into_iter().map(|h| h.join().unwrap()).collect()
    });
    assert_eq!(got, vec![Status::Ok; 4]);
    let counts: Vec<usize> = read(&f, "counts")
        .lines()
        .map(|l| l.trim().parse().unwrap())
        .collect();
    assert_eq!(counts.len(), 4, "{counts:?}");
    // A literal 2, not `MAX_PARALLEL`: the test pins the number (round 1's CN13 lesson).
    assert!(counts.iter().all(|n| (1..=2).contains(n)), "{counts:?}");
}

/// 037c review L8: an answer that also carries a token and an email (fields the mapper
/// never takes) gives a reading that holds neither; the golden scan proves the same for
/// the whole run (`antigravity_ok`'s fake agy prints such fields).
#[test]
fn extra_fields_of_the_answer_never_reach_the_reading() {
    let mut answer = summary();
    answer["response"]["account"] = json!({
        "email": "me@example",
        "access_token": "fixture-tok-agy-access",
    });
    answer["refresh_token"] = json!("fixture-tok-agy-refresh");
    answer["paidTier"]["email"] = json!("me@example");
    let r = outcome(exited(true, answer.to_string().as_bytes()), ts(NOW));
    assert_eq!(r.status, Status::Ok);
    let shown = format!("{r:?}");
    for bad in ["fixture-tok", "@", "token"] {
        assert!(!shown.contains(bad), "{bad} in {shown}");
    }
}

/// 1.x test_antigravity_summary_four_buckets: the first bucket of each kind, fixed
/// order, ints rounded as Python (half to even), a numeric string, the plan words.
#[test]
fn the_summary_mapper() {
    let r = outcome(exited(true, summary().to_string().as_bytes()), ts(NOW));
    assert_eq!(r.plan.as_deref(), Some("Pro"));
    assert_eq!(
        rows(&r),
        vec![
            (MetricId::Session, "Session".into(), Number::Int(30)),
            (MetricId::Weekly, "Weekly".into(), Number::Int(19)),
            (MetricId::ClaudePool, "Claude".into(), Number::Int(40)),
            (
                MetricId::ClaudePoolWeekly,
                "Claude Weekly".into(),
                Number::Int(50)
            ),
        ]
    );
    assert_eq!(
        r.windows[0].resets_at.unwrap().to_iso_z(),
        "2027-01-15T05:00:00Z"
    );
    // Half to even (Python `round`): 87.5 -> 88, 62.5 -> 62; out of range is clamped.
    let ties = json!({"groups": [{"buckets": [
        {"bucketId": "gemini-5h", "remainingFraction": 0.125},
        {"bucketId": "gemini-weekly", "remainingFraction": 0.375},
        {"bucketId": "3p-5h", "remainingFraction": 1.7},
        {"bucketId": "3p-weekly", "remainingFraction": -2},
    ]}], "currentTier": {"name": "standard_tier"}});
    let r = outcome(exited(true, ties.to_string().as_bytes()), ts(NOW));
    assert_eq!(
        r.windows.iter().map(|w| w.used_percent).collect::<Vec<_>>(),
        [
            Number::Int(88),
            Number::Int(62),
            Number::Int(0),
            Number::Int(100)
        ]
    );
    assert_eq!(r.plan.as_deref(), Some("Standard Tier"));
    // `response` as a JSON text.
    let text = json!({"response": summary()["response"].to_string()});
    let r = outcome(exited(true, text.to_string().as_bytes()), ts(NOW));
    assert_eq!(r.windows.len(), 4);
}

/// 1.x _map_legacy: the worst remaining share per kind, internal models skipped.
#[test]
fn the_models_mapper() {
    let models = json!({"models": {
        "a": {"displayName": "Gemini 3 Pro", "quotaInfo": {"remainingFraction": 0.8}},
        "b": {"label": "gemini flash", "quotaInfo": {"remainingFraction": 0.4, "resetTime": "2027-01-15T05:00:00Z"}},
        "c": {"displayName": "Claude Sonnet", "quotaInfo": {}},
        "d": {"displayName": "Gemini internal", "isInternal": true, "quotaInfo": {"remainingFraction": 0.0}},
        "e": {"displayName": "No quota"},
    }});
    let r = outcome(exited(true, models.to_string().as_bytes()), ts(NOW));
    assert_eq!(
        rows(&r),
        vec![
            (MetricId::Session, "Session".into(), Number::Int(60)),
            (MetricId::ClaudePool, "Claude".into(), Number::Int(100)),
        ]
    );
    assert_eq!(r.plan, None);
}

/// The failure table (module docs).
#[test]
fn failures() {
    let now = ts(NOW);
    let case = |ran: Ran| {
        let r = outcome(ran, now);
        (r.status, r.failure_kind, msg_of(&r).to_owned())
    };
    let unreadable = (
        Status::Error,
        Some(FailureKind::InvalidResponse),
        "Antigravity returned unreadable usage data.".to_owned(),
    );
    let unreachable = (
        Status::Error,
        Some(FailureKind::Transient),
        "Antigravity could not be reached.".to_owned(),
    );
    assert_eq!(case(exited(true, b"not json")), unreadable);
    assert_eq!(
        case(Ran::Exited {
            success: true,
            out: Secret::new(summary().to_string().into_bytes()),
            over_cap: true
        }),
        unreadable
    );
    assert_eq!(case(exited(false, b"Error: something")), unreachable);
    assert_eq!(
        case(exited(false, summary().to_string().as_bytes())),
        unreachable
    );
    assert_eq!(case(Ran::TimedOut), unreachable);
    assert_eq!(case(Ran::NotStarted), unreachable);
    assert_eq!(
        case(exited(true, br#"{"groups": []}"#)),
        (
            Status::Error,
            Some(FailureKind::InvalidResponse),
            "Antigravity quota response changed.".to_owned()
        )
    );
    for e in [
        json!({"error": {"code": 401}}),
        json!({"error": {"code": 403, "status": "PERMISSION_DENIED"}}),
        json!({"error": {"status": "UNAUTHENTICATED"}}),
    ] {
        assert_eq!(
            case(exited(false, e.to_string().as_bytes())),
            (
                Status::Unauthenticated,
                Some(FailureKind::Authentication),
                "Antigravity session expired. Sign in again.".to_owned()
            )
        );
    }
    let limited = json!({"error": {"code": 429, "status": "RESOURCE_EXHAUSTED",
        "details": [{"@type": "x"}, {"retryDelay": "120s"}]}});
    let r = outcome(exited(false, limited.to_string().as_bytes()), now);
    assert_eq!((r.status, msg_of(&r)), (Status::RateLimited, RATE_LIMITED));
    assert_eq!(r.retry_at.unwrap().to_iso_z(), "2027-01-15T00:02:00Z");
    let r = outcome(
        exited(true, br#"{"error": {"status": "RESOURCE_EXHAUSTED"}}"#),
        now,
    );
    assert_eq!(r.retry_at.unwrap().to_iso_z(), "2027-01-15T00:05:00Z");
    assert_eq!(
        case(exited(true, br#"{"error": {"code": 500}}"#)),
        unreachable
    );
}
