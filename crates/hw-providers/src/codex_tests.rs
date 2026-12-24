//! Codex tests: the 1.x cases (tests/test_codex_provider.py, test_auth.py) and the 2.0
//! rules (read-only default, fail closed without a lock, keyring read only).
use super::*;
use crate::testkit::{Answer, RULES, Script, context, dirs_in, json_reply, jwt, scratch, ts};
use hw_contract::vocab::PAUSED;
use hw_core::discovery::EnvValues;
use hw_core::keyring::KeyringLookup;
use hw_core::storage::XdgDirs;
use hw_core::transport::{Method, NetError};
use serde_json::json;
use std::os::unix::fs::PermissionsExt;
use std::sync::Mutex;

const NOW: &str = "2027-01-15T00:00:00Z";
const NOW_S: i64 = 1_799_971_200;

struct NoEnv;
impl EnvValues for NoEnv {
    fn value(&self, _: &str) -> Option<String> {
        None
    }
    fn search_path(&self) -> String {
        String::new()
    }
}

/// tests/fixtures/codex_auth.json with other tokens and `last_refresh`.
fn doc(access: &str, refresh: &str, last_refresh: Option<&str>) -> String {
    json!({"OPENAI_API_KEY": null, "auth_mode": "chatgpt", "last_refresh": last_refresh,
        "tokens": {"access_token": access, "refresh_token": refresh, "id_token": "cx-id-1",
        "account_id": "acct-uuid-1"}})
    .to_string()
}

fn usage_body() -> serde_json::Value {
    json!({"rate_limit":{"primary_window":{"used_percent":67,"limit_window_seconds":18000,"reset_at":1_800_100_000},"secondary_window":{"used_percent":31,"limit_window_seconds":604_800,"reset_after_seconds":600}},"additional_rate_limits":[{"limit_name":"GPT-5.3-Codex-Spark","rate_limit":{"primary_window":{"used_percent":101.4,"limit_window_seconds":18000,"reset_after_seconds":300},"secondary_window":{"used_percent":22,"limit_window_seconds":604_800}}}],"plan_type":"pro","credits":{"balance":820.9,"has_credits":true}})
}

fn ok_usage() -> Answer {
    json_reply(200, &usage_body())
}

struct Fx {
    dirs: XdgDirs,
    home: AccountHome,
    path: PathBuf,
}

/// `~/.codex/auth.json` (the second default candidate); `omarchy`: a home Omarchy lists
/// (its `<home>.lock` makes a refresh possible).
fn fx(tag: &str, text: &str, omarchy: bool) -> Fx {
    let s = scratch(tag);
    let h = s.join("home");
    std::fs::create_dir_all(h.join(".codex")).unwrap();
    let mut home = crate::run::accounts(ProviderId::Codex, &NoEnv, Some(&h)).remove(0);
    home.omarchy = omarchy;
    let path = h.join(".codex/auth.json");
    write(&path, text);
    Fx {
        dirs: dirs_in(&s),
        home,
        path,
    }
}

fn write(path: &Path, text: &str) {
    std::fs::write(path, text).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).unwrap();
}

fn saved(path: &Path) -> (String, String) {
    let v: serde_json::Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    (
        v["tokens"]["access_token"].as_str().unwrap().to_owned(),
        v["tokens"]["refresh_token"].as_str().unwrap().to_owned(),
    )
}

/// The reading of a refresh that was not skipped.
fn shown(s: Stop) -> Reading {
    match s {
        Stop::Shown(r) => *r,
        Stop::Skipped => panic!("the refresh was skipped"),
    }
}

fn msg_of(r: &Reading) -> &str {
    r.message.as_ref().map_or("", |m| m.as_str())
}

fn form_value(body: &[u8], name: &str) -> Option<String> {
    let text = std::str::from_utf8(body).ok()?;
    text.split('&').find_map(|kv| {
        let (k, v) = kv.split_once('=')?;
        (k == name).then(|| v.to_owned())
    })
}

/// 1.x test_codex_fetch_maps_windows_plan_and_flex_balance (+ the golden numbers).
#[test]
fn maps_windows_plan_and_flex_balance() {
    let f = fx("cx-map", &doc("cx-acc-1", "cx-ref-1", None), false);
    let t = Script::default().on(Method::Get, USAGE_URL, vec![ok_usage()]);
    let r = fetch(&context(&t, &f.dirs, ts(NOW), &[]), &f.home);
    assert_eq!(r.status, Status::Ok);
    assert_eq!(r.plan.as_deref(), Some("Pro 20x"));
    let got: Vec<_> = r
        .windows
        .iter()
        .map(|w| {
            (
                w.metric,
                w.label.as_str().to_owned(),
                w.used_percent,
                w.resets_at.map(Timestamp::to_iso_z),
            )
        })
        .collect();
    assert_eq!(
        got,
        vec![
            (
                MetricId::Session,
                "Session · 5h".into(),
                Number::Float(67.0),
                Some("2027-01-16T11:46:40Z".into())
            ),
            (
                MetricId::Weekly,
                "Weekly · 7d".into(),
                Number::Float(31.0),
                Some("2027-01-15T00:10:00Z".into())
            ),
            (
                MetricId::Spark,
                "Spark".into(),
                Number::Int(100),
                Some("2027-01-15T00:05:00Z".into())
            ),
            (
                MetricId::SparkWeekly,
                "Spark Weekly".into(),
                Number::Float(22.0),
                None
            ),
        ]
    );
    let b = r.billing.unwrap();
    assert_eq!(b.kind, BillingKind::FlexCreditBalance);
    assert_eq!(b.remaining_credits, Some(Number::Int(820)));
    assert_eq!(b.usd_value, Some(Number::Float(32.8)));
    // 035 open point: Codex `credits` is billing only, never a window.
    assert!(r.windows.iter().all(|w| w.metric != MetricId::Credits));
}

/// 1.x test_codex_sets_account_header and test_codex_identifies_as_hearthwire.
#[test]
fn sets_account_header_and_user_agent() {
    let f = fx("cx-hdr", &doc("cx-acc-1", "cx-ref-1", None), false);
    let t = Script::default().on(Method::Get, USAGE_URL, vec![ok_usage()]);
    fetch(&context(&t, &f.dirs, ts(NOW), &[]), &f.home);
    let c = &t.calls()[0];
    assert_eq!(c.url, USAGE_URL);
    assert_eq!(c.header("Authorization"), Some("Bearer cx-acc-1"));
    assert_eq!(c.header("ChatGPT-Account-Id"), Some("acct-uuid-1"));
    assert_eq!(c.header("User-Agent"), Some("Hearthwire/0.0.0"));
}

/// 1.x test_codex_falls_back_to_percent_headers and
/// test_codex_clamps_header_percent_below_zero.
#[test]
fn header_percents() {
    let f = fx("cx-hdrpct", &doc("cx-acc-1", "cx-ref-1", None), false);
    let body = serde_json::to_vec(&json!({"rate_limit": {"primary_window": {"limit_window_seconds": 18000}, "secondary_window": {"limit_window_seconds": 604_800}}})).unwrap();
    let t = Script::default().on(
        Method::Get,
        USAGE_URL,
        vec![Answer::Reply(
            200,
            vec![
                ("X-Codex-Primary-Used-Percent", "17.25"),
                ("x-codex-secondary-used-percent", "68"),
            ],
            body,
        )],
    );
    let r = fetch(&context(&t, &f.dirs, ts(NOW), &[]), &f.home);
    assert_eq!(
        r.windows.iter().map(|w| w.used_percent).collect::<Vec<_>>(),
        [Number::Float(17.25), Number::Float(68.0)]
    );
    let f = fx("cx-hdrclamp", &doc("cx-acc-1", "cx-ref-1", None), false);
    let t = Script::default().on(
        Method::Get,
        USAGE_URL,
        vec![Answer::Reply(
            200,
            vec![
                ("x-codex-primary-used-percent", "-3"),
                ("x-codex-secondary-used-percent", "250"),
                ("x-codex-credits-balance", "12.9"),
            ],
            br#"{"plan_type":"plus"}"#.to_vec(),
        )],
    );
    let r = fetch(&context(&t, &f.dirs, ts(NOW), &[]), &f.home);
    assert_eq!(
        r.windows
            .iter()
            .map(|w| (w.metric, w.used_percent))
            .collect::<Vec<_>>(),
        [
            (MetricId::Session, Number::Int(0)),
            (MetricId::Weekly, Number::Int(100))
        ]
    );
    assert_eq!(r.plan.as_deref(), Some("Plus"));
    assert_eq!(r.billing.unwrap().remaining_credits, Some(Number::Int(12)));
}

/// 1.x test_codex_api_key_only_never_calls_usage and
/// test_codex_api_key_only_document_is_detected.
#[test]
fn an_api_key_only_sign_in_sends_nothing() {
    let f = fx("cx-key", r#"{"OPENAI_API_KEY":"sk-test"}"#, false);
    let t = Script::default();
    let r = fetch(&context(&t, &f.dirs, ts(NOW), &[]), &f.home);
    assert_eq!(r.status, Status::Unauthenticated);
    assert_eq!(msg_of(&r), API_KEY);
    assert!(t.calls().is_empty());
}

/// 1.x test_codex_429_reports_retry_without_persisting_backend_cooldown (no pacing for
/// Codex: both runs read).
#[test]
fn a_429_reports_its_retry_and_keeps_no_cooldown() {
    let f = fx("cx-429", &doc("cx-acc-1", "cx-ref-1", None), false);
    let t = Script::default().on(
        Method::Get,
        USAGE_URL,
        vec![Answer::Reply(
            429,
            vec![("Retry-After", "60")],
            b"{}".to_vec(),
        )],
    );
    let ctx = context(&t, &f.dirs, ts(NOW), &[]);
    for _ in 0..2 {
        let r = fetch(&ctx, &f.home);
        assert_eq!(r.status, Status::RateLimited);
        assert_eq!(r.retry_at, Some(ts("2027-01-15T00:01:00Z")));
    }
    assert_eq!(t.calls().len(), 2);
}

/// 1.x test_codex_unconfigured_is_unauthenticated, test_missing_credentials_return_none,
/// test_codex_non_utf8_first_path_still_loads_second.
#[test]
fn candidates_in_order() {
    let f = fx("cx-cand", &doc("cx-acc-1", "cx-ref-1", None), false);
    let first = f.home.files[0].clone();
    std::fs::create_dir_all(first.parent().unwrap()).unwrap();
    std::fs::write(&first, b"\xff\xfe{\"tokens\":{\"access_token\":\"x\"}}").unwrap();
    let t = Script::default().on(Method::Get, USAGE_URL, vec![ok_usage()]);
    let r = fetch(&context(&t, &f.dirs, ts(NOW), &[]), &f.home);
    assert_eq!(r.status, Status::Ok);
    assert_eq!(
        t.calls()[0].header("Authorization"),
        Some("Bearer cx-acc-1")
    );
    // Neither file: not logged in, nothing sent.
    std::fs::remove_file(&first).unwrap();
    std::fs::remove_file(&f.path).unwrap();
    let t = Script::default();
    let r = fetch(&context(&t, &f.dirs, ts(NOW), &[]), &f.home);
    assert_eq!(msg_of(&r), NOT_LOGGED_IN);
    assert!(t.calls().is_empty());
}

/// 1.x test_load_codex_credentials_reads_nested_tokens, test_codex_jwt_expiration_wins
/// _over_old_last_refresh, and the last_refresh age rule.
#[test]
fn loads_tokens_and_needs_refresh() {
    let c = Creds::parse(
        Secret::new(doc("cx-acc-1", "cx-ref-1", Some("2026-05-30T10:00:00Z")).into_bytes()),
        Source::File("/x".into()),
    )
    .unwrap();
    assert_eq!(c.access.expose(), "cx-acc-1");
    assert_eq!(c.account_id.expose(), "acct-uuid-1");
    assert_eq!(c.last_refresh.as_deref(), Some("2026-05-30T10:00:00Z"));
    assert!(!format!("{c:?}").contains("cx-acc-1"));
    let now = ts(NOW);
    assert!(c.needs_refresh(now), "an old last_refresh without a JWT");
    let mk = |access: String, last: Option<&str>| {
        Creds::parse(
            Secret::new(doc(&access, "r", last).into_bytes()),
            Source::File("/x".into()),
        )
        .unwrap()
    };
    assert!(!mk(jwt(NOW_S + 3600), Some("2020-01-01T00:00:00Z")).needs_refresh(now));
    assert!(mk(jwt(NOW_S + 60), None).needs_refresh(now));
    assert!(!mk("opaque".into(), Some("2027-01-14T00:00:00Z")).needs_refresh(now));
    assert!(!mk("opaque".into(), None).needs_refresh(now));
}

/// 037 decision 3 + plan Q4: without a lock of Codex's own and outside Omarchy's
/// registry, no refresh even with `--refresh=codex`: paused, nothing sent, the file
/// untouched. A token past its expiry is paused with no request at all.
#[test]
fn without_a_lock_codex_never_refreshes() {
    for refresh in [&[][..], &[ProviderId::Codex]] {
        let f = fx(
            "cx-closed",
            &doc(&jwt(NOW_S - 60), "old-refresh", None),
            false,
        );
        let before = std::fs::read(&f.path).unwrap();
        let t = Script::default();
        let r = fetch(&context(&t, &f.dirs, ts(NOW), refresh), &f.home);
        assert_eq!((r.status, msg_of(&r)), (Status::Paused, PAUSED));
        assert_eq!(r.failure_kind, Some(FailureKind::Authentication));
        assert!(t.calls().is_empty());
        assert_eq!(std::fs::read(&f.path).unwrap(), before);
        // A refused token: paused, the refresh token never sent.
        let f = fx(
            "cx-closed401",
            &doc(&jwt(NOW_S + 3600), "old-refresh", None),
            false,
        );
        let t = Script::default().on(Method::Get, USAGE_URL, vec![json_reply(401, &json!({}))]);
        let r = fetch(&context(&t, &f.dirs, ts(NOW), refresh), &f.home);
        assert_eq!(r.status, Status::Paused);
        assert_eq!(t.count(Method::Post, REFRESH_URL), 0);
    }
}

/// How a skipped refresh comes about (037 decision 5): each is one skip branch.
#[derive(Debug, Clone, Copy)]
enum Skip {
    /// A home outside Omarchy's registry: Codex has no lock of its own.
    NotInRegistry,
    /// A home Omarchy lists, but a link is planted at its `<home>.lock`.
    UnsafeLock,
    /// A keyring sign-in (never refreshed: 2.0 does not write the keyring).
    Keyring,
}

/// One `fetch` with `--refresh=codex`, an access token expiring at `exp` and the usage
/// answer `usage`, where the refresh is skipped as `skip` says. Nothing is ever posted,
/// written or locked.
fn skipped_refresh(skip: Skip, exp: i64, usage: Answer) -> (Reading, Script) {
    let text = doc(&jwt(exp), "old-refresh", None);
    let f = match skip {
        Skip::Keyring => fx("cx-skip-kr", "", true),
        Skip::NotInRegistry => fx("cx-skip-reg", &text, false),
        Skip::UnsafeLock => fx("cx-skip-lock", &text, true),
    };
    let lock = hw_core::lock::omarchy_home_lock(&f.home.home).unwrap();
    let elsewhere = f.home.home.with_file_name("elsewhere");
    if matches!(skip, Skip::UnsafeLock) {
        std::os::unix::fs::symlink(&elsewhere, &lock).unwrap();
    }
    let keys = Keys(Mutex::new(vec![]), Mutex::new(vec![]));
    if matches!(skip, Skip::Keyring) {
        std::fs::remove_file(&f.path).unwrap();
        keys.0.lock().unwrap().push(Some(text.into_bytes()));
    }
    let before = std::fs::read(&f.path).ok();
    let t = Script::default().on(Method::Get, USAGE_URL, vec![usage]);
    let mut ctx = context(&t, &f.dirs, ts(NOW), &[ProviderId::Codex]);
    ctx.keyring = &keys;
    let r = fetch(&ctx, &f.home);
    assert_eq!(
        t.count(Method::Post, REFRESH_URL),
        0,
        "{skip:?}: no refresh POST"
    );
    assert_eq!(
        std::fs::read(&f.path).ok(),
        before,
        "{skip:?}: file untouched"
    );
    let at_lock = std::fs::symlink_metadata(&lock);
    match skip {
        Skip::UnsafeLock => assert!(at_lock.unwrap().file_type().is_symlink()),
        _ => assert!(at_lock.is_err(), "{skip:?}: no lock folder"),
    }
    assert!(
        !elsewhere.exists(),
        "{skip:?}: nothing made through the link"
    );
    if matches!(skip, Skip::Keyring) {
        assert_eq!(keys.1.lock().unwrap().len(), 1, "no second keyring lookup");
    }
    (r, t)
}

const SKIPS: [Skip; 3] = [Skip::NotInRegistry, Skip::UnsafeLock, Skip::Keyring];

/// 037 decision 5 (review M1): a skipped refresh falls back to the read-only rule. With
/// `--refresh=codex` and a JWT still valid for 60 s (inside the refresh window), each
/// skip branch sends one usage GET with that token and reads `ok`. Refresh on is never
/// worse than refresh off.
#[test]
fn a_skipped_refresh_still_uses_a_valid_token() {
    for skip in SKIPS {
        let (r, t) = skipped_refresh(skip, NOW_S + 60, ok_usage());
        assert_eq!(r.status, Status::Ok, "{skip:?}");
        assert_eq!(t.count(Method::Get, USAGE_URL), 1, "{skip:?}");
        let sent = t.calls()[0].header("Authorization").unwrap().to_owned();
        assert_eq!(sent, format!("Bearer {}", jwt(NOW_S + 60)), "{skip:?}");
    }
}

/// The other half: an expired JWT is paused with no request at all; a valid token the
/// server refuses is paused, its refresh token never sent.
#[test]
fn a_skipped_refresh_pauses_only_a_lapsed_token() {
    for skip in SKIPS {
        let (r, t) = skipped_refresh(skip, NOW_S - 1, ok_usage());
        assert_eq!((r.status, msg_of(&r)), (Status::Paused, PAUSED), "{skip:?}");
        assert_eq!(r.failure_kind, Some(FailureKind::Authentication));
        assert!(t.calls().is_empty(), "{skip:?}");
        let (r, t) = skipped_refresh(skip, NOW_S + 3600, json_reply(401, &json!({})));
        assert_eq!((r.status, msg_of(&r)), (Status::Paused, PAUSED), "{skip:?}");
        assert_eq!(t.count(Method::Get, USAGE_URL), 1, "{skip:?}");
    }
}

/// Read-only default (plan Q4) where a lock exists: a home in Omarchy's registry with
/// refresh off is never refreshed: an expired token pauses, a refused one too, and the
/// refresh token is never sent.
#[test]
fn with_a_lock_but_refresh_off_codex_never_refreshes() {
    let f = fx(
        "cx-ro-exp",
        &doc(&jwt(NOW_S - 60), "old-refresh", None),
        true,
    );
    let before = std::fs::read(&f.path).unwrap();
    let t = Script::default();
    let r = fetch(&context(&t, &f.dirs, ts(NOW), &[]), &f.home);
    assert_eq!((r.status, msg_of(&r)), (Status::Paused, PAUSED));
    assert!(t.calls().is_empty());
    assert_eq!(std::fs::read(&f.path).unwrap(), before);
    let f = fx(
        "cx-ro-401",
        &doc(&jwt(NOW_S + 3600), "old-refresh", None),
        true,
    );
    let t = Script::default().on(Method::Get, USAGE_URL, vec![json_reply(401, &json!({}))]);
    let r = fetch(&context(&t, &f.dirs, ts(NOW), &[]), &f.home);
    assert_eq!(r.status, Status::Paused);
    assert_eq!(t.count(Method::Post, REFRESH_URL), 0);
}

/// 2.0 (036 audit N2, 037 rule 5): Omarchy's lock taken over during the POST (another
/// folder at `<home>.lock`) means nothing is written, even though the file did not change.
#[test]
fn a_lost_lock_writes_nothing() {
    let f = fx("cx-lost", &doc(&jwt(NOW_S - 60), "old-refresh", None), true);
    let before = std::fs::read(&f.path).unwrap();
    let lock = f.home.home.with_file_name(".codex.lock");
    let t = Script::default().on(
        Method::Post,
        REFRESH_URL,
        vec![json_reply(
            200,
            &json!({"access_token": "new-access", "refresh_token": "new-refresh"}),
        )],
    );
    *t.before.lock().unwrap() = Some(Box::new(move |s: &crate::testkit::Seen| {
        if s.method == Method::Post {
            std::fs::remove_dir(&lock).unwrap();
            std::thread::sleep(std::time::Duration::from_millis(30));
            std::fs::create_dir(&lock).unwrap();
        }
    }));
    let r = fetch(
        &context(&t, &f.dirs, ts(NOW), &[ProviderId::Codex]),
        &f.home,
    );
    assert_eq!(r.failure_kind, Some(FailureKind::Storage));
    assert_eq!(std::fs::read(&f.path).unwrap(), before);
    assert_eq!(t.count(Method::Get, USAGE_URL), 0);
    // The successor's folder is not ours: left alone.
    assert!(f.home.home.with_file_name(".codex.lock").is_dir());
}

/// 1.x test_codex_proactive_refresh_uses_exact_source_and_persists, under Omarchy's lock:
/// the form body (quote_plus), the account header, the saved file (sorted keys, indent 2).
#[test]
fn a_proactive_refresh_under_the_omarchy_lock() {
    let f = fx("cx-pro", &doc(&jwt(NOW_S + 60), "refresh +&", None), true);
    let t = Script::default()
        .on(Method::Post, REFRESH_URL, vec![json_reply(200, &json!({"access_token": "new-access", "refresh_token": "new-refresh", "id_token": "new-id"}))])
        .on(Method::Get, USAGE_URL, vec![ok_usage()]);
    let r = fetch(
        &context(&t, &f.dirs, ts(NOW), &[ProviderId::Codex]),
        &f.home,
    );
    assert_eq!(r.status, Status::Ok);
    let c = t.calls();
    assert_eq!(c[0].url, REFRESH_URL);
    assert_eq!(
        form_value(&c[0].body, "client_id").as_deref(),
        Some(CLIENT_ID)
    );
    assert_eq!(
        form_value(&c[0].body, "refresh_token").as_deref(),
        Some("refresh+%2B%26")
    );
    assert_eq!(
        form_value(&c[0].body, "grant_type").as_deref(),
        Some("refresh_token")
    );
    assert_eq!(
        c[0].header("Content-Type"),
        Some("application/x-www-form-urlencoded")
    );
    assert_eq!(c[1].header("ChatGPT-Account-Id"), Some("acct-uuid-1"));
    assert_eq!(c[1].header("Authorization"), Some("Bearer new-access"));
    let text = std::fs::read_to_string(&f.path).unwrap();
    assert_eq!(
        text,
        "{\n  \"OPENAI_API_KEY\": null,\n  \"auth_mode\": \"chatgpt\",\n  \"last_refresh\": \"2027-01-15T00:00:00Z\",\n  \"tokens\": {\n    \"access_token\": \"new-access\",\n    \"account_id\": \"acct-uuid-1\",\n    \"id_token\": \"new-id\",\n    \"refresh_token\": \"new-refresh\"\n  }\n}"
    );
    assert_eq!(
        std::fs::metadata(&f.path).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert!(!f.home.home.with_file_name(".codex.lock").exists());
}

/// 1.x test_codex_known_refresh_failure_is_authentication_error (three codes).
#[test]
fn known_refresh_failures() {
    for (body, sentence) in [
        (
            json!({"error": {"code": "refresh_token_reused"}}),
            TOKEN_CONFLICT,
        ),
        (json!({"error": "refresh_token_expired"}), SESSION_EXPIRED),
        (json!({"code": "refresh_token_invalidated"}), TOKEN_REVOKED),
    ] {
        let f = fx("cx-known", &doc(&jwt(NOW_S + 60), "r", None), true);
        let t = Script::default().on(Method::Post, REFRESH_URL, vec![json_reply(400, &body)]);
        let r = fetch(
            &context(&t, &f.dirs, ts(NOW), &[ProviderId::Codex]),
            &f.home,
        );
        assert_eq!(r.status, Status::Unauthenticated);
        assert_eq!(msg_of(&r), sentence);
    }
    let f = fx("cx-known2", &doc(&jwt(NOW_S + 60), "r", None), true);
    let t = Script::default().on(
        Method::Post,
        REFRESH_URL,
        vec![json_reply(401, &json!({"error": "other"}))],
    );
    let r = fetch(
        &context(&t, &f.dirs, ts(NOW), &[ProviderId::Codex]),
        &f.home,
    );
    assert_eq!(msg_of(&r), "Codex token refresh failed (401).");
}

/// 1.x test_codex_concurrent_instances_send_one_refresh.
#[test]
fn concurrent_runs_send_one_refresh() {
    let rotated = jwt(NOW_S + 7200);
    let f = fx("cx-conc", &doc(&jwt(NOW_S + 60), "old-refresh", None), true);
    let (tx, rx) = std::sync::mpsc::channel::<()>();
    let tx = Mutex::new(tx);
    let t = Script::default()
        .on(Method::Get, USAGE_URL, vec![ok_usage()])
        .on(
            Method::Post,
            REFRESH_URL,
            vec![json_reply(
                200,
                &json!({"access_token": rotated, "refresh_token": "new-refresh"}),
            )],
        );
    *t.before.lock().unwrap() = Some(Box::new(move |s: &crate::testkit::Seen| {
        if s.method == Method::Post {
            let _ = tx.lock().unwrap().send(());
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
    }));
    let (a, b) = std::thread::scope(|sc| {
        let a = sc.spawn(|| {
            fetch(
                &context(&t, &f.dirs, ts(NOW), &[ProviderId::Codex]),
                &f.home,
            )
        });
        rx.recv().unwrap();
        let b = sc.spawn(|| {
            fetch(
                &context(&t, &f.dirs, ts(NOW), &[ProviderId::Codex]),
                &f.home,
            )
        });
        (a.join().unwrap(), b.join().unwrap())
    });
    assert_eq!((a.status, b.status), (Status::Ok, Status::Ok));
    let calls = t.calls();
    assert_eq!(calls.iter().filter(|c| c.method == Method::Post).count(), 1);
    let bearers: Vec<_> = calls
        .iter()
        .filter(|c| c.method == Method::Get)
        .map(|c| c.header("Authorization").unwrap().to_owned())
        .collect();
    assert_eq!(
        bearers,
        [format!("Bearer {rotated}"), format!("Bearer {rotated}")]
    );
    assert_eq!(saved(&f.path), (rotated, "new-refresh".into()));
}

/// 1.x test_codex_uses_tokens_rotated_before_lock_without_posting.
#[test]
fn tokens_rotated_before_the_lock_are_used() {
    let f = fx("cx-rot", &doc(&jwt(NOW_S + 60), "old-refresh", None), true);
    let t = Script::default();
    let ctx = context(&t, &f.dirs, ts(NOW), &[ProviderId::Codex]);
    let old = load_file(&f.path, &ctx).unwrap();
    let fresh = jwt(NOW_S + 3600);
    write(&f.path, &doc(&fresh, "cli-refresh", None));
    let live = refresh(&ctx, &f.home, &old, false).unwrap();
    assert_eq!(live.access.expose(), &fresh);
    assert!(t.calls().is_empty());
}

/// 1.x test_codex_failed_save_is_storage_error_after_one_post.
#[test]
fn compare_before_write_keeps_the_other_writer() {
    let expiring = jwt(NOW_S + 60);
    let f = fx("cx-cbw", &doc(&expiring, "old-refresh", None), true);
    let path = f.path.clone();
    let e2 = expiring.clone();
    let t = Script::default().on(
        Method::Post,
        REFRESH_URL,
        vec![json_reply(
            200,
            &json!({"access_token": jwt(NOW_S + 7200), "refresh_token": "new-refresh"}),
        )],
    );
    *t.before.lock().unwrap() = Some(Box::new(move |s: &crate::testkit::Seen| {
        if s.method == Method::Post {
            write(&path, &doc(&e2, "cli-refresh", None));
        }
    }));
    let r = fetch(
        &context(&t, &f.dirs, ts(NOW), &[ProviderId::Codex]),
        &f.home,
    );
    assert_eq!(
        (r.status, r.failure_kind),
        (Status::Error, Some(FailureKind::Storage))
    );
    assert_eq!(msg_of(&r), NOT_UPDATED);
    assert_eq!(t.count(Method::Post, REFRESH_URL), 1);
    assert_eq!(t.count(Method::Get, USAGE_URL), 0);
    assert_eq!(saved(&f.path), (expiring, "cli-refresh".into()));
}

/// 1.x test_codex_lock_timeout_is_transient_without_posting (Omarchy holds its lock).
/// 037a review L1 (1.x kept): a refresh POST answered with a 3xx is 1.x's "Codex token
/// refresh failed (302).", the file untouched, the refresh token not sent again.
#[test]
fn a_redirected_refresh_is_a_failed_refresh() {
    let f = fx("cx-302", &doc(&jwt(NOW_S - 60), "old-refresh", None), true);
    let before = std::fs::read(&f.path).unwrap();
    let t = Script::default().on(
        Method::Post,
        REFRESH_URL,
        vec![Answer::Reply(302, vec![], vec![])],
    );
    let ctx = context(&t, &f.dirs, ts(NOW), &[ProviderId::Codex]);
    let r = fetch(&ctx, &f.home);
    assert_eq!(
        (r.status, r.failure_kind, msg_of(&r)),
        (
            Status::Error,
            Some(FailureKind::Transient),
            "Codex token refresh failed (302)."
        )
    );
    assert_eq!(std::fs::read(&f.path).unwrap(), before);
    assert_eq!(fetch(&ctx, &f.home).status, Status::Unauthenticated);
    assert_eq!(t.count(Method::Post, REFRESH_URL), 1);
    assert_eq!(t.count(Method::Get, USAGE_URL), 0);
}

#[test]
fn a_held_lock_is_transient_without_posting() {
    let f = fx("cx-busy", &doc(&jwt(NOW_S + 60), "old-refresh", None), true);
    std::fs::create_dir(f.home.home.with_file_name(".codex.lock")).unwrap();
    let t = Script::default();
    let mut ctx = context(&t, &f.dirs, ts(NOW), &[ProviderId::Codex]);
    ctx.lock_rules = hw_core::lock::MkdirRules {
        stale: std::time::Duration::from_secs(60),
        ..RULES
    };
    let r = fetch(&ctx, &f.home);
    assert_eq!(
        (r.status, r.failure_kind),
        (Status::Error, Some(FailureKind::Transient))
    );
    assert_eq!(msg_of(&r), BEING_REFRESHED);
    assert!(t.calls().is_empty());
}

/// 1.x test_codex_never_sends_the_same_refresh_token_twice (the same login reachable
/// through both candidate files).
#[test]
fn never_sends_the_same_refresh_token_twice() {
    let f = fx(
        "cx-twice",
        &doc(&jwt(NOW_S + 3600), "old-refresh", None),
        true,
    );
    let first = f.home.files[0].clone();
    std::fs::create_dir_all(first.parent().unwrap()).unwrap();
    std::fs::copy(&f.path, &first).unwrap();
    let t = Script::default()
        .on(Method::Get, USAGE_URL, vec![json_reply(401, &json!({}))])
        .on(Method::Post, REFRESH_URL, vec![json_reply(503, &json!({}))]);
    let ctx = context(&t, &f.dirs, ts(NOW), &[ProviderId::Codex]);
    let a = fetch(&ctx, &f.home);
    let b = fetch(&ctx, &f.home);
    assert_eq!(a.failure_kind, Some(FailureKind::Transient));
    assert_eq!(b.status, Status::Unauthenticated);
    assert_eq!(t.count(Method::Post, REFRESH_URL), 1);
}

/// 1.x logout / unreadable / switch to an API key at the re-read.
#[test]
fn the_reread_under_the_lock() {
    type Case<'a> = (
        &'a str,
        Option<&'a [u8]>,
        Status,
        Option<FailureKind>,
        &'a str,
    );
    let cases: [Case<'_>; 3] = [
        (
            "gone",
            None,
            Status::Unauthenticated,
            Some(FailureKind::Authentication),
            NOT_LOGGED_IN,
        ),
        (
            "bad",
            Some(b"\xff\xfe not utf-8"),
            Status::Error,
            Some(FailureKind::Storage),
            NOT_UPDATED,
        ),
        (
            "key",
            Some(br#"{"OPENAI_API_KEY":"sk-test"}"#),
            Status::Unauthenticated,
            Some(FailureKind::Authentication),
            API_KEY,
        ),
    ];
    for (tag, after, status, kind, sentence) in cases {
        let f = fx(
            &format!("cx-reread-{tag}"),
            &doc(&jwt(NOW_S + 60), "old-refresh", None),
            true,
        );
        let t = Script::default();
        let ctx = context(&t, &f.dirs, ts(NOW), &[ProviderId::Codex]);
        let old = load_file(&f.path, &ctx).unwrap();
        match after {
            None => std::fs::remove_file(&f.path).unwrap(),
            Some(b) => std::fs::write(&f.path, b).unwrap(),
        }
        let r = shown(refresh(&ctx, &f.home, &old, false).unwrap_err());
        assert_eq!(
            (r.status, r.failure_kind, msg_of(&r)),
            (status, kind, sentence),
            "{tag}"
        );
        assert!(t.calls().is_empty());
    }
}

/// A keyring that answers from a list (None after the end).
struct Keys(
    Mutex<Vec<Option<Vec<u8>>>>,
    Mutex<Vec<Vec<(String, String)>>>,
);
impl KeyringLookup for Keys {
    fn lookup(&self, attributes: &[(&str, &str)]) -> Option<Secret<Vec<u8>>> {
        self.1.lock().unwrap().push(
            attributes
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                .collect(),
        );
        let mut v = self.0.lock().unwrap();
        if v.is_empty() {
            return None;
        }
        v.remove(0).map(Secret::new)
    }
}

/// 1.x test_secret_tool_uses_codex_service_account_and_stdin (the lookup half: 2.0 never
/// stores) and test_codex_keyring_lookup_failure_at_reread_is_storage_error (2.0: a
/// keyring sign-in is never refreshed, so the second lookup never happens).
#[test]
fn the_keyring_is_read_only() {
    let s = scratch("cx-keyring");
    let dirs = dirs_in(&s);
    let home = crate::run::accounts(ProviderId::Codex, &NoEnv, Some(&s.join("home"))).remove(0);
    let keys = Keys(
        Mutex::new(vec![Some(doc("cx-acc-1", "cx-ref-1", None).into_bytes())]),
        Mutex::new(vec![]),
    );
    let t = Script::default().on(Method::Get, USAGE_URL, vec![ok_usage()]);
    let mut ctx = context(&t, &dirs, ts(NOW), &[]);
    ctx.keyring = &keys;
    let r = fetch(&ctx, &home);
    assert_eq!(r.status, Status::Ok);
    let looked = keys.1.lock().unwrap().clone();
    assert_eq!(looked.len(), 1);
    assert_eq!(looked[0][0], ("service".into(), KEYRING_SERVICE.into()));
    assert_eq!(looked[0][1].0, "username");
    assert!(looked[0][1].1.starts_with("cli|") && looked[0][1].1.len() == 4 + 16);
    assert_eq!(looked[0][1].1, keyring_username(&home.home));
    // An expired keyring sign-in with refresh on (and a lock): never refreshed, paused
    // (an expiring one is still read: `a_skipped_refresh_still_uses_a_valid_token`).
    let keys = Keys(
        Mutex::new(vec![Some(
            doc(&jwt(NOW_S - 60), "cx-ref-1", None).into_bytes(),
        )]),
        Mutex::new(vec![]),
    );
    let mut h2 = home;
    h2.omarchy = true;
    let t = Script::default();
    let mut ctx = context(&t, &dirs, ts(NOW), &[ProviderId::Codex]);
    ctx.keyring = &keys;
    let r = fetch(&ctx, &h2);
    assert_eq!(r.status, Status::Paused);
    assert!(t.calls().is_empty());
    assert_eq!(keys.1.lock().unwrap().len(), 1);
}

/// 036 decision (maybe used) for Codex: no answer, nothing new in the file: transient,
/// the token never sent again.
#[test]
fn a_refresh_without_an_answer_is_maybe_used() {
    let f = fx(
        "cx-maybe",
        &doc(&jwt(NOW_S + 60), "old-refresh", None),
        true,
    );
    let before = std::fs::read(&f.path).unwrap();
    let t = Script::default().on(
        Method::Post,
        REFRESH_URL,
        vec![Answer::Fail(NetError::CutShort)],
    );
    let ctx = context(&t, &f.dirs, ts(NOW), &[ProviderId::Codex]);
    let r = fetch(&ctx, &f.home);
    assert_eq!(
        (r.status, r.failure_kind),
        (Status::Error, Some(FailureKind::Transient))
    );
    assert_eq!(msg_of(&r), WORDS.unreachable);
    assert_eq!(std::fs::read(&f.path).unwrap(), before);
    assert_eq!(fetch(&ctx, &f.home).status, Status::Unauthenticated);
    assert_eq!(t.count(Method::Post, REFRESH_URL), 1);
}

#[test]
fn plan_labels_and_spark() {
    assert_eq!(
        plan_label(Some(&json!("prolite"))).as_deref(),
        Some("Pro 5x")
    );
    assert_eq!(plan_label(Some(&json!("PRO"))).as_deref(), Some("Pro 20x"));
    assert_eq!(
        plan_label(Some(&json!("team_plus"))).as_deref(),
        Some("Team Plus")
    );
    assert_eq!(plan_label(Some(&json!(" "))), None);
    let m = |v: serde_json::Value| v.as_object().unwrap().clone();
    assert!(is_spark(&m(json!({"metered_feature": "codex_SPARK"}))));
    assert!(!is_spark(&m(json!({"limit_name": "other"}))));
    // has_credits false without a balance: 0.
    let r = Reply {
        status: 200,
        headers: vec![],
        body: Secret::new(vec![]),
    };
    let b = billing(&r, &m(json!({"credits": {"has_credits": false}}))).unwrap();
    assert_eq!(b.remaining_credits, Some(Number::Int(0)));
    assert_eq!(b.usd_value, Some(Number::Float(0.0)));
    assert!(billing(&r, &m(json!({}))).is_none());
    let neg = billing(&r, &m(json!({"credits": {"balance": -5}}))).unwrap();
    assert_eq!(neg.remaining_credits, Some(Number::Int(0)));
}
