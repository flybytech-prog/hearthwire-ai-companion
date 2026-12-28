//! Grok tests: the 1.x cases (tests/test_additional_providers.py, test_grok_failures.py,
//! golden scenarios) and the 2.0 rules (read-only always, 037 decision 14).
use super::*;
use crate::testkit::{Answer, Script, context, dirs_in, json_reply, jwt, scratch, ts};
use hw_contract::catalog::ProviderId;
use hw_contract::num::Number;
use hw_contract::vocab::{PAUSED, Status};
use hw_core::discovery::EnvValues;
use hw_core::storage::XdgDirs;
use hw_core::transport::{Method, NetError};
use serde_json::json;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

const NOW: &str = "2027-01-15T00:00:00Z";
const NOW_S: i64 = 1_799_971_200;
const EXPIRED: &str = "2027-01-14T00:00:00+00:00";
const FRESH: &str = "2027-01-16T00:00:00+00:00";
/// Within the 5-minute refresh window, not expired.
const SOON: &str = "2027-01-15T00:02:00+00:00";

struct NoEnv;
impl EnvValues for NoEnv {
    fn value(&self, _: &str) -> Option<String> {
        None
    }
    fn search_path(&self) -> String {
        String::new()
    }
}

/// 1.x `_write_grok_file`.
fn doc(access: &str, refresh: &str, expires_at: &str) -> String {
    json!({"user::client-id": {"key": access, "refresh_token": refresh, "expires_at": expires_at}})
        .to_string()
}

fn usage_body() -> serde_json::Value {
    json!({"config": {"currentPeriod": {"type": "USAGE_PERIOD_TYPE_WEEKLY", "end": "2027-02-01T00:00:00Z"}, "creditUsagePercent": 36}})
}

fn ok_usage() -> Answer {
    json_reply(200, &usage_body())
}

fn plan_reply() -> Answer {
    json_reply(200, &json!({"subscription_tier_display": "SuperGrok"}))
}

struct Fx {
    dirs: XdgDirs,
    home: AccountHome,
    path: PathBuf,
}

/// `~/.grok/auth.json`.
fn fx(tag: &str, text: &str) -> Fx {
    let s = scratch(tag);
    let h = s.join("home");
    std::fs::create_dir_all(h.join(".grok")).unwrap();
    let home = crate::testkit::accounts(ProviderId::Grok, &NoEnv, Some(&h)).remove(0);
    let path = home.files[0].clone();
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

fn msg_of(r: &Reading) -> &str {
    r.message.as_ref().map_or("", |m| m.as_str())
}

fn bearers(t: &Script) -> Vec<String> {
    t.calls()
        .iter()
        .filter(|c| c.url == USAGE_URL)
        .map(|c| c.header("Authorization").unwrap().to_owned())
        .collect()
}

fn usage_script() -> Script {
    Script::default()
        .on(Method::Get, USAGE_URL, vec![ok_usage()])
        .on(Method::Get, SETTINGS_URL, vec![plan_reply()])
}

/// The golden `grok_ok` numbers, the plan, the headers (1.x
/// test_grok_identifies_as_hearthwire and the usage headers).
#[test]
fn maps_weekly_and_plan_and_identifies_as_hearthwire() {
    let f = fx("gk-ok", &doc("old-access", "old-refresh", FRESH));
    let t = usage_script();
    let r = fetch(&context(&t, &f.dirs, ts(NOW), &[]), &f.home);
    assert_eq!(r.status, Status::Ok);
    assert_eq!(r.plan.as_deref(), Some("SuperGrok"));
    assert_eq!(r.windows.len(), 1);
    let w = &r.windows[0];
    assert_eq!(
        (w.metric, w.label.as_str(), w.used_percent),
        (MetricId::Weekly, "Weekly", Number::Float(36.0))
    );
    assert_eq!(
        w.resets_at.map(Timestamp::to_iso_z).as_deref(),
        Some("2027-02-01T00:00:00Z")
    );
    let c = t.calls();
    assert_eq!(
        c.iter().map(|s| s.url.as_str()).collect::<Vec<_>>(),
        [USAGE_URL, SETTINGS_URL]
    );
    for s in &c {
        assert_eq!(s.header("Authorization"), Some("Bearer old-access"));
        assert_eq!(s.header("X-XAI-Token-Auth"), Some("xai-grok-cli"));
        assert_eq!(s.header("User-Agent"), Some("Hearthwire/0.0.0"));
        assert_eq!(s.header("Accept"), Some("application/json"));
    }
}

/// 1.x test_grok_weekly_period_without_percent_is_invalid_response (028 B2) and the
/// other mapper branches (schema changed, no weekly period, plan refused).
#[test]
fn the_mapper_never_reads_a_missing_percent_as_zero() {
    let now = ts(NOW);
    let reply = |status: u16, body: serde_json::Value| Reply {
        status,
        headers: vec![],
        body: Secret::new(serde_json::to_vec(&body).unwrap()),
    };
    let missing = reply(
        200,
        json!({"config": {"currentPeriod": {"type": "USAGE_PERIOD_TYPE_WEEKLY", "end": "2027-02-01T00:00:00Z"}}}),
    );
    let plan = reply(200, json!({"subscription_tier_display": "SuperGrok"}));
    let r = map(&missing, Some(&plan), now);
    assert_eq!(
        (r.status, r.failure_kind, msg_of(&r)),
        (
            Status::Error,
            Some(FailureKind::InvalidResponse),
            QUOTA_CHANGED
        )
    );
    assert!(r.windows.is_empty());
    for body in [
        json!({"config": {}}),
        json!({"config": {"currentPeriod": {"type": "USAGE_PERIOD_TYPE_WEEKLY"}}}),
        json!({"config": {"currentPeriod": {"end": "2027-02-01T00:00:00Z"}}}),
        json!([]),
    ] {
        assert_eq!(msg_of(&map(&reply(200, body), None, now)), QUOTA_CHANGED);
    }
    let monthly = reply(
        200,
        json!({"config": {"currentPeriod": {"type": "USAGE_PERIOD_TYPE_MONTHLY", "end": "2027-02-01T00:00:00Z"}, "creditUsagePercent": 5}}),
    );
    assert_eq!(msg_of(&map(&monthly, None, now)), NO_WEEKLY);
    // A refused plan request leaves the plan out; the clamp is the shared one (B7).
    let over = reply(
        200,
        json!({"config": {"currentPeriod": {"type": "USAGE_PERIOD_TYPE_WEEKLY", "end": "2027-02-01T00:00:00Z"}, "creditUsagePercent": "130"}}),
    );
    let r = map(&over, Some(&reply(500, json!({}))), now);
    assert_eq!(r.plan, None);
    assert_eq!(r.windows[0].used_percent, Number::Int(100));
    assert_eq!(
        status_failure(WORDS, 503).message.unwrap().as_str(),
        "Grok usage request failed (503)."
    );
}

/// 1.x test_usage_429_is_rate_limited_with_retry_after and
/// test_usage_429_without_retry_after_defaults_to_five_minutes: no plan request.
#[test]
fn a_429_is_rate_limited_and_skips_the_plan() {
    let f = fx("gk-429", &doc("old-access", "old-refresh", FRESH));
    let t = Script::default().on(
        Method::Get,
        USAGE_URL,
        vec![Answer::Reply(
            429,
            vec![("Retry-After", "120")],
            b"{}".to_vec(),
        )],
    );
    let r = fetch(&context(&t, &f.dirs, ts(NOW), &[]), &f.home);
    assert_eq!(
        (r.status, r.failure_kind, msg_of(&r)),
        (
            Status::RateLimited,
            Some(FailureKind::RateLimited),
            RATE_LIMITED
        )
    );
    assert_eq!(r.retry_at.unwrap().to_iso_z(), "2027-01-15T00:02:00Z");
    assert_eq!(t.count(Method::Get, SETTINGS_URL), 0);
    let bare = Reply {
        status: 429,
        headers: vec![],
        body: Secret::new(vec![]),
    };
    assert_eq!(
        map(&bare, None, ts(NOW)).retry_at.unwrap().to_iso_z(),
        "2027-01-15T00:05:00Z"
    );
}

/// 1.x test_missing_or_empty_auth_file_is_signed_out (no file, empty, blank, not an
/// object, no entry with a key).
#[test]
fn a_missing_or_empty_auth_file_is_signed_out() {
    for contents in [
        None,
        Some(""),
        Some("  \n"),
        Some("[]"),
        Some(r#"{"other": {"no": "key"}}"#),
    ] {
        let f = fx("gk-empty", "");
        match contents {
            None => std::fs::remove_file(&f.path).unwrap(),
            Some(c) => write(&f.path, c),
        }
        let t = Script::default();
        let r = fetch(&context(&t, &f.dirs, ts(NOW), &[]), &f.home);
        assert_eq!(
            (r.status, r.failure_kind, msg_of(&r)),
            (
                Status::Unauthenticated,
                Some(FailureKind::Authentication),
                NOT_LOGGED_IN
            ),
            "{contents:?}"
        );
        assert!(t.calls().is_empty());
    }
}

/// 1.x test_unreadable_auth_file_is_storage (not UTF-8, not JSON, a folder), plus the
/// 2.0 strict reader: a repeated key is unreadable too (fail closed, build-a's list).
#[test]
fn an_unreadable_auth_file_is_storage() {
    for case in ["utf8", "json", "dir", "dup"] {
        let f = fx("gk-bad", "");
        match case {
            "utf8" => std::fs::write(&f.path, b"{\"user::id\": {\"key\": \"\xff\xfe-not-utf8\"}}")
                .unwrap(),
            "json" => write(&f.path, r#"{"user::id": {"key": "secret-access""#),
            "dir" => {
                std::fs::remove_file(&f.path).unwrap();
                std::fs::create_dir(&f.path).unwrap();
            }
            _ => write(&f.path, r#"{"a::b": {"key": "x"}, "a::b": {"key": "y"}}"#),
        }
        let t = Script::default();
        let r = fetch(&context(&t, &f.dirs, ts(NOW), &[]), &f.home);
        assert_eq!(
            (r.status, r.failure_kind, msg_of(&r)),
            (
                Status::Error,
                Some(FailureKind::Storage),
                UNREADABLE_SIGN_IN
            ),
            "{case}"
        );
        assert!(t.calls().is_empty());
    }
}

/// Entries in file order (1.x dict order): a lapsed first entry gives way to the next;
/// the expiry rules (the JWT's exp wins over `expires_at`; `expires` is the last
/// fallback).
#[test]
fn entries_in_file_order_and_expiry() {
    let text = format!(
        r#"{{"z::first": {{"key": "first-access", "expires_at": "{EXPIRED}"}}, "a::second": {{"key": "second-access", "expires_at": "{FRESH}"}}}}"#
    );
    let f = fx("gk-order", &text);
    let t = usage_script();
    let r = fetch(&context(&t, &f.dirs, ts(NOW), &[]), &f.home);
    assert_eq!(r.status, Status::Ok);
    assert_eq!(bearers(&t), ["Bearer second-access"]);
    let ctx = context(&t, &f.dirs, ts(NOW), &[]);
    let tokens: Vec<_> = load(&f.path, &ctx)
        .unwrap()
        .into_iter()
        .map(|c| c.token.expose().clone())
        .collect();
    assert_eq!(tokens, ["first-access", "second-access"]);
    let e = |v: serde_json::Value| v.as_object().unwrap().clone();
    let token = jwt(NOW_S + 60);
    assert_eq!(
        expiration(&token, &e(json!({"expires_at": FRESH}))).map(Timestamp::to_iso_z),
        Some("2027-01-15T00:01:00Z".to_owned())
    );
    assert_eq!(
        expiration("opaque", &e(json!({"expires": NOW_S + 120}))).map(Timestamp::to_iso_z),
        Some("2027-01-15T00:02:00Z".to_owned())
    );
}

/// The `Debug` of a sign-in shows no token and no entry name (1.x
/// test_credentials_render_without_secrets).
#[test]
fn creds_debug_shows_no_token() {
    let f = fx("gk-dbg", &doc("secret-access", "secret-refresh", FRESH));
    let t = Script::default();
    let c = load(&f.path, &context(&t, &f.dirs, ts(NOW), &[])).unwrap();
    let d = format!("{c:?}");
    for bad in ["secret", "client-id", "user::"] {
        assert!(!d.contains(bad), "{d}");
    }
}

/// 037 decision 14 (vm-agy Part B 5: no lock for Grok anywhere): Grok is never
/// refreshed, with or without `--refresh=grok`. The read-only rule (decision 5): a token
/// whose expiry has not passed (also inside 1.x's 5-minute refresh window) is used; an
/// expired one is paused with no request; a refused one is paused after its one GET.
/// Only GETs, to the usage and settings URLs; the file and Omarchy's `<home>.lock` path
/// untouched; the refresh host is not in `HOSTS`.
#[test]
fn grok_is_never_refreshed() {
    assert_eq!(HOSTS.hosts, ["cli-chat-proxy.grok.com"]);
    for refresh in [&[][..], &[ProviderId::Grok]] {
        for (expiry, usage, want, gets) in [
            (EXPIRED, None, Status::Paused, 0),
            (SOON, Some(ok_usage()), Status::Ok, 2),
            (FRESH, Some(ok_usage()), Status::Ok, 2),
            (FRESH, Some(json_reply(401, &json!({}))), Status::Paused, 1),
        ] {
            let f = fx("gk-ro", &doc("old-access", "old-refresh", expiry));
            let before = std::fs::read(&f.path).unwrap();
            let mut t = Script::default().on(Method::Get, SETTINGS_URL, vec![plan_reply()]);
            if let Some(u) = usage {
                t = t.on(Method::Get, USAGE_URL, vec![u]);
            }
            let r = fetch(&context(&t, &f.dirs, ts(NOW), refresh), &f.home);
            let why = format!("{expiry} {refresh:?}");
            assert_eq!(r.status, want, "{why}");
            if want == Status::Paused {
                assert_eq!(msg_of(&r), PAUSED, "{why}");
            }
            let calls = t.calls();
            assert_eq!(calls.len(), gets, "{why}: {calls:?}");
            assert!(
                calls
                    .iter()
                    .all(|c| c.method == Method::Get
                        && (c.url == USAGE_URL || c.url == SETTINGS_URL)),
                "{why}: {calls:?}"
            );
            assert!(bearers(&t).iter().all(|b| b == "Bearer old-access"));
            assert_eq!(std::fs::read(&f.path).unwrap(), before, "{why}");
            let lock = hw_core::lock::login_folder_lock(&f.home.home).unwrap();
            assert!(std::fs::symlink_metadata(&lock).is_err(), "{why}: a lock");
        }
    }
}

/// 037c (decision 11): a usage answer the transport refused (over the 1 MiB cap, or not a
/// readable reply) is "Grok returned unreadable usage data." + `invalid_response`, with
/// no plan request (037b showed the changed-response sentence meanwhile).
#[test]
fn an_unreadable_answer_has_its_own_sentence() {
    for e in [NetError::TooLarge, NetError::Invalid] {
        let f = fx("gk-big", &doc("old-access", "old-refresh", FRESH));
        let t = Script::default().on(Method::Get, USAGE_URL, vec![Answer::Fail(e)]);
        let r = fetch(&context(&t, &f.dirs, ts(NOW), &[]), &f.home);
        assert_eq!(
            (r.status, r.failure_kind, msg_of(&r)),
            (
                Status::Error,
                Some(FailureKind::InvalidResponse),
                "Grok returned unreadable usage data."
            )
        );
        assert_eq!(t.count(Method::Get, SETTINGS_URL), 0);
    }
}
