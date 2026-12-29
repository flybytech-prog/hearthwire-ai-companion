//! Claude tests: the 1.x cases (tests/test_claude_provider.py, test_claude_pacing.py,
//! test_auth.py, test_provider_fixes_030.py) and the 2.0 rules (read-only default, fail
//! closed, the maybe-used POST, the lock held until the write).
use super::*;
use crate::testkit::{Answer, RULES, Script, context, dirs_in, json_reply, scratch, ts};
use hw_contract::num::Number;
use hw_contract::vocab::{PAUSED, Status};
use hw_core::discovery::EnvValues;
use hw_core::storage::XdgDirs;
use hw_core::transport::{Method, NetError};
use serde_json::json;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

const NOW: &str = "2027-01-15T00:00:00Z";
const NOW_MS: i64 = 1_799_971_200_000;
const FUTURE: i64 = NOW_MS + 3_600_000;

struct NoEnv;
impl EnvValues for NoEnv {
    fn value(&self, _: &str) -> Option<String> {
        None
    }
    fn search_path(&self) -> String {
        String::new()
    }
}

/// tests/fixtures/claude_credentials.json with other tokens and expiry.
fn doc(access: &str, refresh: &str, expires: &str) -> String {
    format!(
        r#"{{"claudeAiOauth":{{"accessToken":"{access}","refreshToken":"{refresh}","expiresAt":{expires},"scopes":["user:profile","user:inference"],"subscriptionType":"max","rateLimitTier":"default_claude_max_20x"}}}}"#
    )
}

const FIXTURE_EXPIRY: &str = "4102444800000";

fn usage_body() -> serde_json::Value {
    json!({"five_hour":{"utilization":42,"resets_at":"2027-01-15T12:00:00.123456"},"seven_day":{"utilization":18,"resets_at":1_800_100_000},"seven_day_sonnet":{"utilization":55,"resets_at":1_800_200_000_000_u64},"limits":[{"kind":"weekly_scoped","scope":{"model":{"display_name":"Fable"}},"percent":73,"resets_at":"2027-01-20T00:00:00Z"}],"extra_usage":{"is_enabled":true,"used_credits":500,"monthly_limit":1000}})
}

fn ok_usage() -> Answer {
    json_reply(200, &usage_body())
}

struct Fx {
    s: PathBuf,
    dirs: XdgDirs,
    home: AccountHome,
    path: PathBuf,
}

fn fx(tag: &str, text: &str) -> Fx {
    let s = scratch(tag);
    let h = s.join("home");
    std::fs::create_dir_all(h.join(".claude")).unwrap();
    let home = crate::testkit::accounts(ProviderId::Claude, &NoEnv, Some(&h)).remove(0);
    let path = home.files[0].clone();
    write(&path, text);
    Fx {
        dirs: dirs_in(&s),
        s,
        home,
        path,
    }
}

fn write(path: &std::path::Path, text: &str) {
    std::fs::write(path, text).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).unwrap();
}

fn saved(path: &std::path::Path) -> (String, String) {
    let v: serde_json::Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    let o = &v["claudeAiOauth"];
    (
        o["accessToken"].as_str().unwrap().to_owned(),
        o["refreshToken"].as_str().unwrap().to_owned(),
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

fn refreshed(access: &str, refresh: &str) -> Answer {
    json_reply(
        200,
        &json!({"access_token": access, "refresh_token": refresh, "expires_in": 3600}),
    )
}

/// 1.x test_claude_fetch_maps_current_windows_plan_and_billing (+ the golden numbers).
#[test]
fn maps_current_windows_plan_and_billing() {
    let f = fx("cl-map", &doc("acc-123", "ref-456", FIXTURE_EXPIRY));
    let t = Script::default().on(Method::Get, USAGE_URL, vec![ok_usage()]);
    let r = fetch(&context(&t, &f.dirs, ts(NOW), &[]), &f.home);
    assert_eq!(r.status, Status::Ok);
    assert_eq!(r.plan.as_deref(), Some("Max 20x"));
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
                Number::Float(42.0),
                Some("2027-01-15T12:00:00.123456Z".into())
            ),
            (
                MetricId::Weekly,
                "Weekly · 7d".into(),
                Number::Float(18.0),
                Some("2027-01-16T11:46:40Z".into())
            ),
            (
                MetricId::Sonnet,
                "Sonnet".into(),
                Number::Float(55.0),
                Some("2027-01-17T15:33:20Z".into())
            ),
            (
                MetricId::Fable,
                "Fable".into(),
                Number::Float(73.0),
                Some("2027-01-20T00:00:00Z".into())
            ),
        ]
    );
    let b = r.billing.unwrap();
    assert_eq!(b.kind, hw_contract::model::BillingKind::BoundedSpend);
    assert_eq!(b.used_amount, Some(Number::Float(5.0)));
    assert_eq!(b.limit_amount, Some(Number::Float(10.0)));
    assert_eq!(r.fetched_at, Some(ts(NOW)));
}

/// 1.x test_claude_fetch_sets_required_headers.
#[test]
fn sets_required_headers() {
    let f = fx("cl-hdr", &doc("acc-123", "ref-456", FIXTURE_EXPIRY));
    let t = Script::default().on(Method::Get, USAGE_URL, vec![ok_usage()]);
    fetch(&context(&t, &f.dirs, ts(NOW), &[]), &f.home);
    let c = t.calls();
    assert_eq!(c.len(), 1);
    assert_eq!(c[0].url, USAGE_URL);
    assert_eq!(c[0].header("Authorization"), Some("Bearer acc-123"));
    assert_eq!(c[0].header("anthropic-beta"), Some("oauth-2025-04-20"));
    assert_eq!(c[0].header("User-Agent"), Some("claude-code/2.1.69"));
    assert_eq!(c[0].header("Accept"), Some("application/json"));
}

/// 1.x test_claude_rejects_known_missing_profile_scope_without_network and
/// test_claude_scope_rules_allow_unknown_and_reject_known_missing_profile.
#[test]
fn a_known_missing_profile_scope_sends_nothing() {
    let f = fx(
        "cl-scope",
        &doc("acc-123", "ref-456", FIXTURE_EXPIRY).replace(r#""user:profile","#, ""),
    );
    let t = Script::default();
    let r = fetch(&context(&t, &f.dirs, ts(NOW), &[]), &f.home);
    assert_eq!(r.status, Status::Unauthenticated);
    assert!(msg_of(&r).contains("Re-login"));
    assert!(t.calls().is_empty());
    let c = |scopes: &str| {
        Creds::parse(Secret::new(
            format!(r#"{{"claudeAiOauth":{{"accessToken":"a"{scopes}}}}}"#).into_bytes(),
        ))
        .unwrap()
        .has_usage_scope()
    };
    assert!(c(""));
    assert!(c(r#","scopes":[]"#));
    assert!(c(r#","scopes":null"#));
    assert!(!c(r#","scopes":["user:inference"]"#));
    assert!(c(r#","scopes":["user:profile"]"#));
}

/// 1.x test_claude_retries_401_and_persists_rotated_credentials, with refresh on, plus
/// 2.0: the file keeps its key order and the other tool's fields, 0600, the lock folder
/// is gone afterwards and the body names the scopes.
#[test]
fn a_401_refreshes_under_the_lock_and_saves_in_place() {
    let f = fx("cl-401", &doc("acc-123", "ref-456", FIXTURE_EXPIRY));
    let t = Script::default()
        .on(
            Method::Get,
            USAGE_URL,
            vec![json_reply(401, &json!({})), ok_usage()],
        )
        .on(
            Method::Post,
            REFRESH_URL,
            vec![refreshed("new-access", "new-refresh")],
        );
    let r = fetch(
        &context(&t, &f.dirs, ts(NOW), &[ProviderId::Claude]),
        &f.home,
    );
    assert_eq!(r.status, Status::Ok);
    let c = t.calls();
    assert_eq!(
        c.iter()
            .map(|s| (s.method, s.url.as_str()))
            .collect::<Vec<_>>(),
        vec![
            (Method::Get, USAGE_URL),
            (Method::Post, REFRESH_URL),
            (Method::Get, USAGE_URL)
        ]
    );
    let body: serde_json::Value = serde_json::from_slice(&c[1].body).unwrap();
    assert_eq!(body["scope"], REFRESH_SCOPES);
    assert_eq!(body["refresh_token"], "ref-456");
    assert_eq!(body["client_id"], CLIENT_ID);
    assert_eq!(body["grant_type"], "refresh_token");
    assert_eq!(c[1].header("Content-Type"), Some("application/json"));
    assert_eq!(c[2].header("Authorization"), Some("Bearer new-access"));
    assert_eq!(
        std::fs::read_to_string(&f.path).unwrap(),
        format!(
            r#"{{"claudeAiOauth":{{"accessToken":"new-access","refreshToken":"new-refresh","expiresAt":{},"scopes":["user:profile","user:inference"],"subscriptionType":"max","rateLimitTier":"default_claude_max_20x"}}}}"#,
            NOW_MS + 3_600_000
        )
    );
    assert_eq!(
        std::fs::metadata(&f.path).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert!(!f.home.home.join(".oauth_refresh.lock").exists());
}

/// 1.x test_claude_429_waits_out_its_backoff_before_the_next_read.
#[test]
fn a_429_waits_out_its_backoff() {
    let f = fx("cl-429", &doc("acc-123", "ref-456", FIXTURE_EXPIRY));
    let t = Script::default().on(
        Method::Get,
        USAGE_URL,
        vec![Answer::Reply(
            429,
            vec![("Retry-After", "120")],
            b"{}".to_vec(),
        )],
    );
    let ctx = context(&t, &f.dirs, ts(NOW), &[]);
    let first = fetch(&ctx, &f.home);
    let second = fetch(&ctx, &f.home);
    for r in [&first, &second] {
        assert_eq!(r.status, Status::RateLimited);
        assert_eq!(r.retry_at, Some(ts("2027-01-15T00:05:00Z")));
    }
    assert_eq!(t.calls().len(), 1);
}

/// 1.x test_claude_invalid_grant_is_authentication_failure (refresh on).
#[test]
fn invalid_grant_is_session_expired() {
    let f = fx("cl-grant", &doc("acc-123", "ref-456", "0"));
    let t = Script::default().on(
        Method::Post,
        REFRESH_URL,
        vec![json_reply(400, &json!({"error": "invalid_grant"}))],
    );
    let r = fetch(
        &context(&t, &f.dirs, ts(NOW), &[ProviderId::Claude]),
        &f.home,
    );
    assert_eq!(r.status, Status::Unauthenticated);
    assert_eq!(msg_of(&r), SESSION_EXPIRED);
}

/// 1.x test_claude_unconfigured_is_unauthenticated, test_missing_credentials_return_none,
/// test_claude_non_utf8_credentials_return_none.
#[test]
fn no_or_unreadable_sign_in_is_not_logged_in() {
    let f = fx("cl-none", "{}");
    let t = Script::default();
    let ctx = context(&t, &f.dirs, ts(NOW), &[]);
    for text in [
        None,
        Some(&b"{}"[..]),
        Some(b"\xff\xfe"),
        Some(b"{\"claudeAiOauth\":{\"accessToken\":\"  \"}}"),
    ] {
        match text {
            None => {
                let _ = std::fs::remove_file(&f.path);
            }
            Some(b) => std::fs::write(&f.path, b).unwrap(),
        }
        let r = fetch(&ctx, &f.home);
        assert_eq!(r.status, Status::Unauthenticated);
        assert_eq!(msg_of(&r), NOT_LOGGED_IN);
    }
    assert!(t.calls().is_empty());
}

/// 1.x test_load_claude_credentials_reads_fields_and_scope and the hex fallback.
#[test]
fn loads_fields_scope_and_hex() {
    let text = doc("acc-123", "ref-456", FIXTURE_EXPIRY);
    let c = Creds::parse(Secret::new(text.clone().into_bytes())).unwrap();
    assert_eq!(c.access.expose(), "acc-123");
    assert_eq!(c.refresh.expose(), "ref-456");
    assert_eq!(c.subscription_type, "max");
    assert_eq!(
        c.scopes,
        Some(vec!["user:profile".to_owned(), "user:inference".to_owned()])
    );
    assert!(!c.is_expired(ts("1970-01-01T00:00:00Z")));
    let hex: String = text.bytes().map(|b| format!("{b:02x}")).collect();
    let h = Creds::parse(Secret::new(hex.into_bytes())).unwrap();
    assert_eq!(h.access.expose(), "acc-123");
    // Debug shows no secret.
    let dbg = format!("{c:?}");
    assert!(
        !dbg.contains("acc-123") && !dbg.contains("ref-456"),
        "{dbg}"
    );
}

/// 1.x test_claude_credentials_expiry_detection.
#[test]
fn expiry_detection() {
    let c = |e: &str| {
        Creds::parse(Secret::new(
            format!(r#"{{"claudeAiOauth":{{"accessToken":"a","expiresAt":{e}}}}}"#).into_bytes(),
        ))
        .unwrap()
    };
    let at = |ms: i64| crate::parse::from_micros(ms * 1000).unwrap();
    assert!(c("1000").is_expired(at(1000)));
    assert!(c("1000").is_expired(at(0)));
    assert!(!c("1000").is_expired(at(-10_000_000)));
    assert!(!c("null").is_expired(at(0)));
    assert!(c("\"1000\"").is_expired(at(0)));
}

/// 1.x test_claude_concurrent_instances_send_one_refresh: two runs at once send one
/// refresh; the second waits for the first's read and shows that reading.
#[test]
fn concurrent_runs_send_one_refresh() {
    let f = fx("cl-conc", &doc("old-access", "old-refresh", "0"));
    let (tx, rx) = std::sync::mpsc::channel::<()>();
    let tx = std::sync::Mutex::new(tx);
    let t = Script::default()
        .on(Method::Get, USAGE_URL, vec![ok_usage()])
        .on(
            Method::Post,
            REFRESH_URL,
            vec![refreshed("new-access", "new-refresh")],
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
                &context(&t, &f.dirs, ts(NOW), &[ProviderId::Claude]),
                &f.home,
            )
        });
        rx.recv().unwrap();
        let b = sc.spawn(|| {
            fetch(
                &context(&t, &f.dirs, ts(NOW), &[ProviderId::Claude]),
                &f.home,
            )
        });
        (a.join().unwrap(), b.join().unwrap())
    });
    assert_eq!(a.status, Status::Ok);
    assert_eq!(b.status, Status::Ok);
    assert_eq!(a.windows, b.windows);
    let calls = t.calls();
    assert_eq!(calls.iter().filter(|c| c.method == Method::Post).count(), 1);
    let bearers: Vec<_> = calls
        .iter()
        .filter(|c| c.method == Method::Get)
        .map(|c| c.header("Authorization").unwrap().to_owned())
        .collect();
    assert_eq!(bearers, ["Bearer new-access"]);
    assert_eq!(saved(&f.path), ("new-access".into(), "new-refresh".into()));
}

/// 1.x test_claude_uses_tokens_rotated_before_lock_without_posting.
#[test]
fn tokens_rotated_before_the_lock_are_used_without_posting() {
    let f = fx("cl-rot", &doc("old-access", "old-refresh", "0"));
    let old = load(&f.path, &context(&Script::default(), &f.dirs, ts(NOW), &[])).unwrap();
    write(
        &f.path,
        &doc("cli-access", "cli-refresh", &FUTURE.to_string()),
    );
    let t = Script::default();
    let ctx = context(&t, &f.dirs, ts(NOW), &[ProviderId::Claude]);
    let live = refresh(&ctx, &f.home, &f.path, &old, false).unwrap();
    assert_eq!(live.access.expose(), "cli-access");
    assert!(t.calls().is_empty());
}

/// 1.x test_claude_401_adopts_access_token_rotated_elsewhere.
#[test]
fn a_401_adopts_an_access_token_rotated_elsewhere() {
    let f = fx(
        "cl-adopt",
        &doc("old-access", "old-refresh", &FUTURE.to_string()),
    );
    let path = f.path.clone();
    let t = Script::default().on(
        Method::Get,
        USAGE_URL,
        vec![json_reply(401, &json!({})), ok_usage()],
    );
    *t.before.lock().unwrap() = Some(Box::new(move |s: &crate::testkit::Seen| {
        if s.header("Authorization") == Some("Bearer old-access") {
            write(
                &path,
                &doc("cli-access", "cli-refresh", &FUTURE.to_string()),
            );
        }
    }));
    let r = fetch(
        &context(&t, &f.dirs, ts(NOW), &[ProviderId::Claude]),
        &f.home,
    );
    assert_eq!(r.status, Status::Ok);
    let b: Vec<_> = t
        .calls()
        .iter()
        .map(|c| c.header("Authorization").unwrap().to_owned())
        .collect();
    assert_eq!(b, ["Bearer old-access", "Bearer cli-access"]);
}

/// 1.x test_claude_failed_save_is_storage_error_after_one_post and
/// test_claude_save_is_private_and_compare_before_write: another writer changed the
/// file during the POST; nothing is overwritten.
#[test]
fn compare_before_write_keeps_the_other_writer() {
    let f = fx("cl-cbw", &doc("old-access", "old-refresh", "0"));
    let path = f.path.clone();
    let t = Script::default().on(
        Method::Post,
        REFRESH_URL,
        vec![refreshed("new-access", "new-refresh")],
    );
    *t.before.lock().unwrap() = Some(Box::new(move |s: &crate::testkit::Seen| {
        if s.method == Method::Post {
            write(&path, &doc("cli-access", "cli-refresh", "0"));
        }
    }));
    let r = fetch(
        &context(&t, &f.dirs, ts(NOW), &[ProviderId::Claude]),
        &f.home,
    );
    assert_eq!(r.status, Status::Error);
    assert_eq!(r.failure_kind, Some(FailureKind::Storage));
    assert_eq!(msg_of(&r), NOT_UPDATED);
    assert_eq!(t.count(Method::Post, REFRESH_URL), 1);
    assert_eq!(t.count(Method::Get, USAGE_URL), 0);
    assert_eq!(saved(&f.path), ("cli-access".into(), "cli-refresh".into()));
}

/// 2.0 (036 audit N2, 037 rule 5): a lock taken over during the POST (another folder at
/// the lock path) means nothing is written, even though the file did not change.
#[test]
fn a_lost_lock_writes_nothing() {
    let f = fx("cl-lost", &doc("old-access", "old-refresh", "0"));
    let before = std::fs::read(&f.path).unwrap();
    let lock = f.home.home.join(".oauth_refresh.lock");
    let t = Script::default().on(
        Method::Post,
        REFRESH_URL,
        vec![refreshed("new-access", "new-refresh")],
    );
    *t.before.lock().unwrap() = Some(Box::new(move |s: &crate::testkit::Seen| {
        if s.method == Method::Post {
            std::fs::remove_dir(&lock).unwrap();
            std::thread::sleep(std::time::Duration::from_millis(30));
            std::fs::create_dir(&lock).unwrap();
        }
    }));
    let r = fetch(
        &context(&t, &f.dirs, ts(NOW), &[ProviderId::Claude]),
        &f.home,
    );
    assert_eq!(r.failure_kind, Some(FailureKind::Storage));
    assert_eq!(std::fs::read(&f.path).unwrap(), before);
    // The successor's folder is not ours: left alone.
    assert!(f.home.home.join(".oauth_refresh.lock").is_dir());
}

/// 037a review L1 (1.x kept): a refresh POST answered with a 3xx (never followed) is
/// 1.x's "Claude token refresh failed (302)." (the server did answer), the file
/// untouched, and the refresh token is not sent again in this run.
#[test]
fn a_redirected_refresh_is_a_failed_refresh() {
    let f = fx("cl-302", &doc("old-access", "old-refresh", "0"));
    let before = std::fs::read(&f.path).unwrap();
    let t = Script::default().on(
        Method::Post,
        REFRESH_URL,
        vec![Answer::Reply(302, vec![], vec![])],
    );
    let ctx = context(&t, &f.dirs, ts(NOW), &[ProviderId::Claude]);
    let r = fetch(&ctx, &f.home);
    assert_eq!(
        (r.status, r.failure_kind, msg_of(&r)),
        (
            Status::Error,
            Some(FailureKind::Transient),
            "Claude token refresh failed (302)."
        )
    );
    assert_eq!(std::fs::read(&f.path).unwrap(), before);
    assert_eq!(fetch(&ctx, &f.home).status, Status::Unauthenticated);
    assert_eq!(t.count(Method::Post, REFRESH_URL), 1);
    assert_eq!(t.count(Method::Get, USAGE_URL), 0);
}

/// 037a review Q10 and I1, intentionally changed from 1.x: a credential file with a
/// duplicate key is refused (1.x took the last one): "Not logged in", nothing sent. An
/// `expiresAt` text with `_` is no expiry (Python `float` would read it).
#[test]
fn a_credential_file_with_a_duplicate_key_is_not_logged_in() {
    let dup = r#"{"claudeAiOauth":{"accessToken":"a1","accessToken":"a2","refreshToken":"r"}}"#;
    let f = fx("cl-dup", dup);
    let t = Script::default().on(Method::Get, USAGE_URL, vec![ok_usage()]);
    let r = fetch(&context(&t, &f.dirs, ts(NOW), &[]), &f.home);
    assert_eq!(
        (r.status, msg_of(&r)),
        (Status::Unauthenticated, NOT_LOGGED_IN)
    );
    assert!(t.calls().is_empty());
    let c = Creds::parse(Secret::new(doc("a", "r", "\"1_000\"").into_bytes())).unwrap();
    assert_eq!(c.expires_at_ms, None);
}

/// 1.x test_claude_lock_timeout_is_transient_without_posting: Claude Code holds its lock.
#[test]
fn a_held_tool_lock_is_transient_without_posting() {
    let f = fx("cl-busy", &doc("old-access", "old-refresh", "0"));
    std::fs::create_dir(f.home.home.join(".oauth_refresh.lock")).unwrap();
    let t = Script::default();
    let mut ctx = context(&t, &f.dirs, ts(NOW), &[ProviderId::Claude]);
    ctx.lock_rules = hw_core::lock::MkdirRules {
        stale: std::time::Duration::from_secs(60),
        ..RULES
    };
    let r = fetch(&ctx, &f.home);
    assert_eq!(r.status, Status::Error);
    assert_eq!(r.failure_kind, Some(FailureKind::Transient));
    assert_eq!(msg_of(&r), BEING_REFRESHED);
    assert!(t.calls().is_empty());
}

/// 037 decision 3 (fail closed): a lock that cannot be taken safely (a link planted at
/// the lock path) means no refresh: paused, nothing sent, the link untouched.
#[test]
fn an_unsafe_tool_lock_fails_closed() {
    let f = fx("cl-unsafe", &doc("old-access", "old-refresh", "0"));
    let lock = f.home.home.join(".oauth_refresh.lock");
    std::os::unix::fs::symlink(f.s.join("elsewhere"), &lock).unwrap();
    let t = Script::default();
    let r = fetch(
        &context(&t, &f.dirs, ts(NOW), &[ProviderId::Claude]),
        &f.home,
    );
    assert_eq!(r.status, Status::Paused);
    assert_eq!(r.failure_kind, Some(FailureKind::Authentication));
    assert_eq!(msg_of(&r), PAUSED);
    assert!(t.calls().is_empty());
    assert!(
        std::fs::symlink_metadata(&lock)
            .unwrap()
            .file_type()
            .is_symlink()
    );
}

/// One `fetch` with refresh on and a link planted at Claude Code's lock path (the lock
/// cannot be taken safely); `no_runtime`: no private runtime folder instead of the link.
fn skipped_refresh(
    tag: &str,
    expires_ms: i64,
    usage: Answer,
    no_runtime: bool,
) -> (Reading, Script) {
    let mut f = fx(
        tag,
        &doc("old-access", "old-refresh", &expires_ms.to_string()),
    );
    let lock = f.home.home.join(".oauth_refresh.lock");
    if no_runtime {
        f.dirs = XdgDirs::from_vars(
            [
                ("HOME", f.s.join("home")),
                ("XDG_CACHE_HOME", f.s.join("cache")),
            ]
            .map(|(k, v)| (std::ffi::OsString::from(k), v.into_os_string())),
            hw_core::storage::Owner::current(),
        );
    } else {
        std::os::unix::fs::symlink(f.s.join("elsewhere"), &lock).unwrap();
    }
    let before = std::fs::read(&f.path).unwrap();
    let t = Script::default().on(Method::Get, USAGE_URL, vec![usage]);
    let r = fetch(
        &context(&t, &f.dirs, ts(NOW), &[ProviderId::Claude]),
        &f.home,
    );
    assert_eq!(
        t.count(Method::Post, REFRESH_URL),
        0,
        "{tag}: no refresh POST"
    );
    assert_eq!(
        std::fs::read(&f.path).unwrap(),
        before,
        "{tag}: file untouched"
    );
    let link = std::fs::symlink_metadata(&lock);
    if no_runtime {
        assert!(link.is_err(), "{tag}: no lock folder");
    } else {
        assert!(
            link.unwrap().file_type().is_symlink(),
            "{tag}: link untouched"
        );
    }
    assert!(
        !f.s.join("elsewhere").exists(),
        "{tag}: nothing made through the link"
    );
    (r, t)
}

/// 037 decision 5 (review M1): a skipped refresh (no safe lock) falls back to the
/// read-only rule. Refresh on, an unsafe lock (a planted link, or no private runtime
/// folder) and a token still valid for 60 s: one usage GET with that token, `ok`, no POST.
/// Refresh on is never worse than refresh off.
#[test]
fn a_skipped_refresh_still_uses_a_valid_token() {
    for no_runtime in [false, true] {
        let (r, t) = skipped_refresh("cl-skip-ok", NOW_MS + 60_000, ok_usage(), no_runtime);
        assert_eq!(r.status, Status::Ok, "no_runtime={no_runtime}");
        assert_eq!(t.count(Method::Get, USAGE_URL), 1);
        assert_eq!(
            t.calls()[0].header("Authorization"),
            Some("Bearer old-access")
        );
    }
}

/// The other half of the read-only rule after a skipped refresh: an expired token is
/// paused with no request at all; a valid token the server refuses is paused, its
/// refresh token never sent.
#[test]
fn a_skipped_refresh_pauses_only_a_lapsed_token() {
    for no_runtime in [false, true] {
        let (r, t) = skipped_refresh("cl-skip-exp", NOW_MS - 1, ok_usage(), no_runtime);
        assert_eq!((r.status, msg_of(&r)), (Status::Paused, PAUSED));
        assert_eq!(r.failure_kind, Some(FailureKind::Authentication));
        assert!(t.calls().is_empty());
        let (r, t) = skipped_refresh(
            "cl-skip-401",
            FUTURE,
            json_reply(401, &json!({})),
            no_runtime,
        );
        assert_eq!((r.status, msg_of(&r)), (Status::Paused, PAUSED));
        assert_eq!(t.count(Method::Get, USAGE_URL), 1);
    }
}

/// Plan Q4 (read-only default): an expired sign-in is paused with no request at all; a
/// refused token is paused and its refresh token is never sent; a token inside the
/// last five minutes is still used.
#[test]
fn read_only_default_pauses_and_never_refreshes() {
    let f = fx("cl-ro", &doc("old-access", "old-refresh", "0"));
    let t = Script::default().on(Method::Get, USAGE_URL, vec![json_reply(401, &json!({}))]);
    let ctx = context(&t, &f.dirs, ts(NOW), &[]);
    let r = fetch(&ctx, &f.home);
    assert_eq!((r.status, msg_of(&r)), (Status::Paused, PAUSED));
    assert!(t.calls().is_empty());
    write(
        &f.path,
        &doc("old-access", "old-refresh", &(NOW_MS + 60_000).to_string()),
    );
    let r = fetch(&ctx, &f.home);
    assert_eq!(r.status, Status::Paused);
    assert_eq!(t.count(Method::Get, USAGE_URL), 1);
    assert_eq!(t.count(Method::Post, REFRESH_URL), 0);
    assert!(!f.home.home.join(".oauth_refresh.lock").exists());
    assert_eq!(saved(&f.path), ("old-access".into(), "old-refresh".into()));
}

/// 1.x test_claude_never_sends_the_same_refresh_token_twice.
#[test]
fn never_sends_the_same_refresh_token_twice() {
    let f = fx(
        "cl-twice",
        &doc("old-access", "old-refresh", &FUTURE.to_string()),
    );
    let t = Script::default()
        .on(Method::Get, USAGE_URL, vec![json_reply(401, &json!({}))])
        .on(Method::Post, REFRESH_URL, vec![json_reply(503, &json!({}))]);
    let ctx = context(&t, &f.dirs, ts(NOW), &[ProviderId::Claude]);
    let first = fetch(&ctx, &f.home);
    let second = fetch(&ctx, &f.home);
    assert_eq!(first.failure_kind, Some(FailureKind::Transient));
    assert_eq!(msg_of(&first), "Claude token refresh failed (503).");
    assert_eq!(second.status, Status::Unauthenticated);
    assert_eq!(t.count(Method::Post, REFRESH_URL), 1);
}

/// 036 decision (maybe used): a POST with no answer may have spent the token. The file
/// is re-read under the lock: nothing new there means "could not be reached", the file
/// untouched, and the token is not sent again in this run.
#[test]
fn a_refresh_without_an_answer_is_maybe_used() {
    let f = fx("cl-maybe", &doc("old-access", "old-refresh", "0"));
    let before = std::fs::read(&f.path).unwrap();
    for fail in [NetError::Transport, NetError::CutShort, NetError::TooLarge] {
        let t = Script::default().on(Method::Post, REFRESH_URL, vec![Answer::Fail(fail)]);
        let ctx = context(&t, &f.dirs, ts(NOW), &[ProviderId::Claude]);
        let r = fetch(&ctx, &f.home);
        assert_eq!(
            (r.status, r.failure_kind),
            (Status::Error, Some(FailureKind::Transient))
        );
        assert_eq!(msg_of(&r), WORDS.unreachable);
        assert_eq!(std::fs::read(&f.path).unwrap(), before);
        let again = fetch(&ctx, &f.home);
        assert_eq!(again.status, Status::Unauthenticated);
        assert_eq!(t.count(Method::Post, REFRESH_URL), 1, "{fail:?}");
    }
    // Tokens that showed up in the file meanwhile are used.
    let path = f.path.clone();
    let t = Script::default()
        .on(
            Method::Post,
            REFRESH_URL,
            vec![Answer::Fail(NetError::Transport)],
        )
        .on(Method::Get, USAGE_URL, vec![ok_usage()]);
    *t.before.lock().unwrap() = Some(Box::new(move |s: &crate::testkit::Seen| {
        if s.method == Method::Post {
            write(
                &path,
                &doc("cli-access", "cli-refresh", &FUTURE.to_string()),
            );
        }
    }));
    let r = fetch(
        &context(&t, &f.dirs, ts(NOW), &[ProviderId::Claude]),
        &f.home,
    );
    assert_eq!(r.status, Status::Ok);
    assert_eq!(
        t.calls()[1].header("Authorization"),
        Some("Bearer cli-access")
    );
}

/// 1.x logout / empty / unreadable at the re-read (three tests).
#[test]
fn the_reread_under_the_lock() {
    type Case<'a> = (&'a str, Option<&'a [u8]>, Status, Option<FailureKind>);
    let cases: [Case<'_>; 3] = [
        (
            "gone",
            None,
            Status::Unauthenticated,
            Some(FailureKind::Authentication),
        ),
        (
            "empty",
            Some(b"{}"),
            Status::Unauthenticated,
            Some(FailureKind::Authentication),
        ),
        (
            "bad",
            Some(b"\xff\xfe not utf-8"),
            Status::Error,
            Some(FailureKind::Storage),
        ),
    ];
    for (tag, after, status, kind) in cases {
        let f = fx(
            &format!("cl-reread-{tag}"),
            &doc("old-access", "old-refresh", "0"),
        );
        let t = Script::default();
        let ctx = context(&t, &f.dirs, ts(NOW), &[ProviderId::Claude]);
        let old = load(&f.path, &ctx).unwrap();
        match after {
            None => std::fs::remove_file(&f.path).unwrap(),
            Some(b) => std::fs::write(&f.path, b).unwrap(),
        }
        let r = shown(refresh(&ctx, &f.home, &f.path, &old, false).unwrap_err());
        assert_eq!((r.status, r.failure_kind), (status, kind), "{tag}");
        if status == Status::Unauthenticated {
            assert_eq!(msg_of(&r), NOT_LOGGED_IN);
        }
        assert!(t.calls().is_empty());
    }
}

/// 1.x test_claude_refresh_writes_integer_expires_at and
/// test_claude_refresh_without_expires_in_keeps_integer_expires_at (task 028 B6).
#[test]
fn the_saved_expiry_is_whole_milliseconds() {
    for (body, want) in [
        (
            json!({"access_token": "fresh-access", "refresh_token": "fresh-refresh", "expires_in": 3600}),
            "\"expiresAt\":1799974800250,",
        ),
        (
            json!({"access_token": "fresh-access", "refresh_token": "fresh-refresh"}),
            "\"expiresAt\":4102444800000,",
        ),
    ] {
        let f = fx("cl-exp", &doc("acc-123", "ref-456", FIXTURE_EXPIRY));
        let t = Script::default()
            .on(
                Method::Get,
                USAGE_URL,
                vec![json_reply(401, &json!({})), ok_usage()],
            )
            .on(Method::Post, REFRESH_URL, vec![json_reply(200, &body)]);
        let now = ts("2027-01-15T00:00:00.250500Z");
        let r = fetch(&context(&t, &f.dirs, now, &[ProviderId::Claude]), &f.home);
        assert_eq!(r.status, Status::Ok);
        let raw = std::fs::read_to_string(&f.path).unwrap();
        assert!(raw.contains(want), "{raw}");
    }
}

/// 1.x test_claude_save_refuses_non_finite_expiry, test_claude_huge_expires_in_is_rejected
/// _and_file_untouched, test_claude_save_writes_finite_expiry_as_int.
#[test]
fn a_non_finite_or_huge_expiry_is_never_written() {
    let f = fx("cl-huge", &doc("old-access", "old-refresh", "0"));
    std::fs::set_permissions(&f.path, std::fs::Permissions::from_mode(0o640)).unwrap();
    let before = std::fs::read(&f.path).unwrap();
    let t = Script::default().on(
        Method::Post,
        REFRESH_URL,
        vec![json_reply(200, &json!({"access_token": "new-access", "refresh_token": "new-refresh", "expires_in": 1e308}))],
    );
    let r = fetch(
        &context(&t, &f.dirs, ts(NOW), &[ProviderId::Claude]),
        &f.home,
    );
    assert_eq!(r.status, Status::Error);
    assert_eq!(msg_of(&r), INVALID_TOKEN);
    assert_eq!(std::fs::read(&f.path).unwrap(), before);
    assert_eq!(
        std::fs::metadata(&f.path).unwrap().permissions().mode() & 0o777,
        0o640
    );
    assert!(saved_bytes(&before, "a", "r", Some(f64::INFINITY)).is_none());
    assert!(saved_bytes(&before, "a", "r", Some(f64::NAN)).is_none());
    assert!(saved_bytes(&before, "a", "r", Some(1e300)).is_none());
    let ok = saved_bytes(&before, "a", "r", Some(1_800_000_000_000.0)).unwrap();
    assert!(String::from_utf8_lossy(ok.expose()).contains("\"expiresAt\":1800000000000,"));
    // No expiry: the old value stays as written.
    let keep = saved_bytes(&before, "a", "r", None).unwrap();
    assert!(String::from_utf8_lossy(keep.expose()).contains("\"expiresAt\":0,"));
}

/// 055 (037 M4): the exact bytes written back, for a plain file and for each hex form: key
/// order, unknown keys and non-ASCII text kept, compact. What is no document gives none.
#[test]
fn the_written_back_bytes_are_exact() {
    let plain = "{ \"zeta\": [1, 2.50, null],\n \"claudeAiOauth\": {\"scopes\": [\"a\"], \
                 \"refreshToken\": \"old-r\", \"accessToken\": \"old-a\", \"expiresAt\": 5, \
                 \"note\": \"\u{e9}\\n\"}, \"alpha\": true}\n";
    let want = "{\"zeta\":[1,2.50,null],\"claudeAiOauth\":{\"scopes\":[\"a\"],\
                \"refreshToken\":\"new-r\",\"accessToken\":\"new-a\",\"expiresAt\":1800000000000,\
                \"note\":\"\u{e9}\\n\"},\"alpha\":true}";
    let hex: String = plain.bytes().map(|b| format!("{b:02x}")).collect();
    let saved = |raw: &str| {
        saved_bytes(raw.as_bytes(), "new-a", "new-r", Some(1_800_000_000_000.0))
            .map(|b| String::from_utf8(b.expose().clone()).unwrap())
    };
    for raw in [
        plain.to_owned(),
        hex.clone(),
        hex.to_uppercase(),
        format!("0x{hex}"),
        format!("0X{hex}"),
        format!(" \n0x{hex}\n"),
    ] {
        assert_eq!(saved(&raw).as_deref(), Some(want), "{raw}");
    }
    for bad in [
        String::new(),
        "0x".to_owned(),
        "abc".to_owned(),
        hex[1..].to_owned(),
        format!("{hex}zz"),
        format!("{hex}7d"),
        "7b7d".to_owned(),
        "5b315d".to_owned(),
        "ff".to_owned(),
        format!("{plain}{plain}"),
        "{\"claudeAiOauth\":{},\"claudeAiOauth\":{}}".to_owned(),
    ] {
        assert_eq!(saved(&bad), None, "{bad}");
    }
}

/// 1.x test_claude_clamps_used_percent_to_0_100_like_every_provider (B7).
#[test]
fn clamps_used_percent() {
    let f = fx("cl-clamp", &doc("acc-123", "ref-456", FIXTURE_EXPIRY));
    let body = json!({
        "five_hour": {"utilization": 130.5, "resets_at": null},
        "seven_day": {"utilization": -4, "resets_at": null},
        "seven_day_sonnet": {"utilization": 99.5, "resets_at": null},
        "limits": [{"kind": "weekly_scoped", "scope": {"model": {"display_name": "Fable"}}, "percent": 120}],
    });
    let t = Script::default().on(Method::Get, USAGE_URL, vec![json_reply(200, &body)]);
    let r = fetch(&context(&t, &f.dirs, ts(NOW), &[]), &f.home);
    assert_eq!(
        r.windows.iter().map(|w| w.used_percent).collect::<Vec<_>>(),
        [
            Number::Int(100),
            Number::Int(0),
            Number::Float(99.5),
            Number::Int(100)
        ]
    );
}

const ORG_BODY: &str = r#"{"type":"error","error":{"type":"permission_error","message":"OAuth authentication is currently not allowed for this organization.","details":{"error_code":"oauth_not_allowed_for_organization"}}}"#;

/// 1.x test_claude_org_block_spends_no_refresh_token_and_says_why (+ the server's
/// message never reaches the reading).
#[test]
fn the_org_block_spends_no_refresh_token() {
    let f = fx("cl-org", &doc("acc-123", "ref-456", &FUTURE.to_string()));
    let before = std::fs::read(&f.path).unwrap();
    let t = Script::default().on(
        Method::Get,
        USAGE_URL,
        vec![Answer::Reply(403, vec![], ORG_BODY.as_bytes().to_vec())],
    );
    let r = fetch(
        &context(&t, &f.dirs, ts(NOW), &[ProviderId::Claude]),
        &f.home,
    );
    assert_eq!(r.status, Status::Unauthenticated);
    assert_eq!(msg_of(&r), ORG_BLOCK);
    assert_eq!(t.count(Method::Post, REFRESH_URL), 0);
    assert_eq!(std::fs::read(&f.path).unwrap(), before);
}

/// 1.x test_claude_org_block_after_a_needed_refresh_is_still_the_org_message.
#[test]
fn the_org_block_after_a_refresh_is_still_the_org_message() {
    let f = fx("cl-org2", &doc("acc-123", "ref-456", &FUTURE.to_string()));
    let t = Script::default()
        .on(
            Method::Get,
            USAGE_URL,
            vec![
                json_reply(401, &json!({})),
                Answer::Reply(403, vec![], ORG_BODY.as_bytes().to_vec()),
            ],
        )
        .on(
            Method::Post,
            REFRESH_URL,
            vec![refreshed("sanitized-new", "sanitized-r2")],
        );
    let r = fetch(
        &context(&t, &f.dirs, ts(NOW), &[ProviderId::Claude]),
        &f.home,
    );
    assert_eq!(t.count(Method::Post, REFRESH_URL), 1);
    assert_eq!(msg_of(&r), ORG_BLOCK);
}

/// 1.x test_claude_other_403_still_tries_one_refresh.
#[test]
fn another_403_still_tries_one_refresh() {
    let f = fx("cl-403", &doc("acc-123", "ref-456", &FUTURE.to_string()));
    let t = Script::default()
        .on(
            Method::Get,
            USAGE_URL,
            vec![json_reply(
                403,
                &json!({"type": "error", "error": {"type": "permission_error"}}),
            )],
        )
        .on(
            Method::Post,
            REFRESH_URL,
            vec![json_reply(400, &json!({"error": "invalid_grant"}))],
        );
    let r = fetch(
        &context(&t, &f.dirs, ts(NOW), &[ProviderId::Claude]),
        &f.home,
    );
    assert_eq!(t.count(Method::Post, REFRESH_URL), 1);
    assert_eq!(r.status, Status::Unauthenticated);
    assert!(msg_of(&r).contains("Session expired"));
}

/// 1.x test_claude_pacing: a second run within 15 minutes shows the last reading without
/// a read; after 15 minutes it reads again; a new sign-in ends the wait; a failure that
/// is not a limit starts no wait.
#[test]
fn pacing_through_the_provider() {
    let f = fx("cl-pace", &doc("acc-123", "ref-456", FIXTURE_EXPIRY));
    let t = Script::default().on(Method::Get, USAGE_URL, vec![ok_usage()]);
    let first = fetch(&context(&t, &f.dirs, ts(NOW), &[]), &f.home);
    let paced = fetch(
        &context(&t, &f.dirs, ts("2027-01-15T00:14:00Z"), &[]),
        &f.home,
    );
    assert_eq!(paced, first);
    assert_eq!(t.calls().len(), 1);
    fetch(
        &context(&t, &f.dirs, ts("2027-01-15T00:15:00Z"), &[]),
        &f.home,
    );
    assert_eq!(t.calls().len(), 2);
    // A new sign-in (the file is rewritten with another size) reads at once.
    write(&f.path, &doc("acc-1234", "ref-456", FIXTURE_EXPIRY));
    fetch(
        &context(&t, &f.dirs, ts("2027-01-15T00:16:00Z"), &[]),
        &f.home,
    );
    assert_eq!(t.calls().len(), 3);
    // A server error starts no wait.
    let f = fx("cl-pace2", &doc("acc-123", "ref-456", FIXTURE_EXPIRY));
    let t = Script::default().on(Method::Get, USAGE_URL, vec![json_reply(503, &json!({}))]);
    for _ in 0..2 {
        let r = fetch(&context(&t, &f.dirs, ts(NOW), &[]), &f.home);
        assert_eq!(msg_of(&r), "Claude usage request failed (503).");
        assert_eq!(r.failure_kind, Some(FailureKind::Transient));
    }
    assert_eq!(t.calls().len(), 2);
}

/// 1.x test_a_run_that_cannot_get_its_turn_sends_nothing.
#[test]
fn a_run_without_its_turn_sends_nothing() {
    let f = fx("cl-turn", &doc("acc-123", "ref-456", FIXTURE_EXPIRY));
    let key = f.home.account.key.clone();
    let _held = pacing::turn(
        &f.dirs,
        hw_core::storage::Owner::current(),
        (ProviderId::Claude, &key),
        PACING,
        std::time::Duration::from_secs(1),
        || None,
        ts(NOW),
    )
    .unwrap()
    .unwrap();
    let t = Script::default();
    let mut ctx = context(&t, &f.dirs, ts(NOW), &[]);
    ctx.read_lock_timeout = std::time::Duration::from_millis(150);
    let r = fetch(&ctx, &f.home);
    assert_eq!(msg_of(&r), BEING_READ);
    assert_eq!(r.failure_kind, Some(FailureKind::Transient));
    assert!(t.calls().is_empty());
}

/// 036 review I1: a credential file that is a link (dotfiles) is read through it, and a
/// refresh replaces the link's target, so the link survives; the folder keeps its mode.
#[test]
fn a_linked_credential_file_survives_a_refresh() {
    let f = fx("cl-link", &doc("acc-123", "ref-456", FIXTURE_EXPIRY));
    let dot = f.s.join("dotfiles");
    std::fs::create_dir(&dot).unwrap();
    std::fs::set_permissions(&dot, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::set_permissions(&f.home.home, std::fs::Permissions::from_mode(0o755)).unwrap();
    let target = dot.join("claude.json");
    std::fs::rename(&f.path, &target).unwrap();
    std::os::unix::fs::symlink(&target, &f.path).unwrap();
    let t = Script::default()
        .on(
            Method::Get,
            USAGE_URL,
            vec![json_reply(401, &json!({})), ok_usage()],
        )
        .on(
            Method::Post,
            REFRESH_URL,
            vec![refreshed("new-access", "new-refresh")],
        );
    let r = fetch(
        &context(&t, &f.dirs, ts(NOW), &[ProviderId::Claude]),
        &f.home,
    );
    assert_eq!(r.status, Status::Ok);
    assert!(
        std::fs::symlink_metadata(&f.path)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert_eq!(saved(&target), ("new-access".into(), "new-refresh".into()));
    for d in [&dot, &f.home.home] {
        assert_eq!(
            std::fs::metadata(d).unwrap().permissions().mode() & 0o777,
            0o755
        );
    }
}

#[test]
fn plan_labels() {
    let c = |sub: &str, tier: &str| {
        Creds::parse(Secret::new(
            format!(r#"{{"claudeAiOauth":{{"accessToken":"a","subscriptionType":"{sub}","rateLimitTier":"{tier}"}}}}"#)
                .into_bytes(),
        ))
        .unwrap()
        .plan()
    };
    assert_eq!(c("max", "default_claude_max_20x"), Some("Max 20x".into()));
    assert_eq!(c("pro", "tier"), Some("Pro".into()));
    assert_eq!(c("team_plus", "a1b5x9x"), Some("Team Plus 5x".into()));
    assert_eq!(c(" ", "5x"), None);
}
