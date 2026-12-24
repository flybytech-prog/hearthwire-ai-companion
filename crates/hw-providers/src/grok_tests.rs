//! Grok tests: the 1.x cases (tests/test_additional_providers.py, test_grok_failures.py,
//! test_refresh_failures.py, golden scenarios) and the 2.0 rules (read-only default,
//! refresh only under Omarchy's lock, a skipped refresh falls back to the read-only rule).
use super::*;
use crate::testkit::{Answer, RULES, Script, context, dirs_in, json_reply, jwt, scratch, ts};
use hw_contract::num::Number;
use hw_contract::vocab::{PAUSED, Status};
use hw_core::discovery::EnvValues;
use hw_core::storage::XdgDirs;
use hw_core::transport::{Method, NetError};
use serde_json::json;
use std::os::unix::fs::PermissionsExt;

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

fn new_tokens() -> Answer {
    json_reply(
        200,
        &json!({"access_token": "new-access", "refresh_token": "new-refresh", "expires_in": 3600}),
    )
}

struct Fx {
    dirs: XdgDirs,
    home: AccountHome,
    path: PathBuf,
}

/// `~/.grok/auth.json`; `omarchy`: a home Omarchy lists (its `<home>.lock` makes a
/// refresh possible).
fn fx(tag: &str, text: &str, omarchy: bool) -> Fx {
    let s = scratch(tag);
    let h = s.join("home");
    std::fs::create_dir_all(h.join(".grok")).unwrap();
    let mut home = crate::run::accounts(ProviderId::Grok, &NoEnv, Some(&h)).remove(0);
    home.omarchy = omarchy;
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

/// 1.x `_grok_saved`.
fn saved(path: &Path) -> (String, String) {
    let v: serde_json::Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    let e = &v["user::client-id"];
    (
        e["key"].as_str().unwrap().to_owned(),
        e["refresh_token"].as_str().unwrap().to_owned(),
    )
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
    let f = fx("gk-ok", &doc("old-access", "old-refresh", FRESH), false);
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
    let f = fx("gk-429", &doc("old-access", "old-refresh", FRESH), false);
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
        let f = fx("gk-empty", "", false);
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
        let f = fx("gk-bad", "", false);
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
/// the client id rules (`oidc_client_id`, the name after `::`, the default).
#[test]
fn entries_in_file_order_and_client_ids() {
    let text = format!(
        r#"{{"z::first": {{"key": "first-access", "expires_at": "{EXPIRED}"}}, "a::second": {{"key": "second-access", "expires_at": "{FRESH}"}}}}"#
    );
    let f = fx("gk-order", &text, false);
    let t = usage_script();
    let r = fetch(&context(&t, &f.dirs, ts(NOW), &[]), &f.home);
    assert_eq!(r.status, Status::Ok);
    assert_eq!(bearers(&t), ["Bearer second-access"]);
    let ctx = context(&t, &f.dirs, ts(NOW), &[]);
    let keys: Vec<_> = load(&f.path, &ctx)
        .unwrap()
        .into_iter()
        .map(|c| (c.entry_key, c.client_id))
        .collect();
    assert_eq!(
        keys,
        [
            ("z::first".to_owned(), "first".to_owned()),
            ("a::second".to_owned(), "second".to_owned())
        ]
    );
    let e = |v: serde_json::Value| v.as_object().unwrap().clone();
    assert_eq!(
        client_id("u::x", &e(json!({"oidc_client_id": " own "}))),
        "own"
    );
    assert_eq!(client_id("u::  ", &e(json!({}))), DEFAULT_CLIENT_ID);
    assert_eq!(client_id("plain", &e(json!({}))), "plain");
    // The JWT's exp wins over `expires_at`; `expires` is the last fallback.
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
    let f = fx(
        "gk-dbg",
        &doc("secret-access", "secret-refresh", FRESH),
        false,
    );
    let t = Script::default();
    let c = load(&f.path, &context(&t, &f.dirs, ts(NOW), &[])).unwrap();
    let d = format!("{c:?}");
    for bad in ["secret", "client-id", "user::"] {
        assert!(!d.contains(bad), "{d}");
    }
}

/// Read-only default (plan Q4, 037 decision 5): an expired token is paused with no
/// request; a token within the refresh window that has not expired is used; a refused
/// token is paused; nothing is ever posted or written.
#[test]
fn read_only_default_pauses_and_never_refreshes() {
    for (expiry, usage, want) in [
        (EXPIRED, None, Status::Paused),
        (SOON, Some(ok_usage()), Status::Ok),
        (FRESH, Some(json_reply(401, &json!({}))), Status::Paused),
    ] {
        let f = fx("gk-ro", &doc("old-access", "old-refresh", expiry), true);
        let before = std::fs::read(&f.path).unwrap();
        let mut t = Script::default().on(Method::Get, SETTINGS_URL, vec![plan_reply()]);
        if let Some(u) = usage {
            t = t.on(Method::Get, USAGE_URL, vec![u]);
        }
        let r = fetch(&context(&t, &f.dirs, ts(NOW), &[]), &f.home);
        assert_eq!(r.status, want, "{expiry}");
        if want == Status::Paused {
            assert_eq!(msg_of(&r), PAUSED);
        }
        assert_eq!(t.count(Method::Post, REFRESH_URL), 0);
        assert_eq!(std::fs::read(&f.path).unwrap(), before);
        assert!(!f.home.home.with_file_name(".grok.lock").exists());
    }
}

/// Why a refresh is skipped in 037b: the home is not in Omarchy's registry (Grok has no
/// lock of its own), or Omarchy's lock path is not safe (a planted link).
#[derive(Debug, Clone, Copy)]
enum Skip {
    NotInRegistry,
    UnsafeLock,
}

fn skipped_refresh(skip: Skip, expires: &str, usage: Answer) -> (Reading, Script) {
    let f = fx(
        "gk-skip",
        &doc("old-access", "old-refresh", expires),
        matches!(skip, Skip::UnsafeLock),
    );
    let lock = hw_core::lock::omarchy_home_lock(&f.home.home).unwrap();
    let elsewhere = f.home.home.with_file_name("elsewhere");
    if matches!(skip, Skip::UnsafeLock) {
        std::os::unix::fs::symlink(&elsewhere, &lock).unwrap();
    }
    let before = std::fs::read(&f.path).unwrap();
    let t = Script::default()
        .on(Method::Get, USAGE_URL, vec![usage])
        .on(Method::Get, SETTINGS_URL, vec![plan_reply()]);
    let r = fetch(&context(&t, &f.dirs, ts(NOW), &[ProviderId::Grok]), &f.home);
    assert_eq!(t.count(Method::Post, REFRESH_URL), 0, "{skip:?}: no POST");
    assert_eq!(std::fs::read(&f.path).unwrap(), before, "{skip:?}");
    let at_lock = std::fs::symlink_metadata(&lock);
    match skip {
        Skip::UnsafeLock => assert!(at_lock.unwrap().file_type().is_symlink()),
        Skip::NotInRegistry => assert!(at_lock.is_err(), "no lock folder"),
    }
    assert!(
        !elsewhere.exists(),
        "{skip:?}: nothing made through the link"
    );
    (r, t)
}

/// 037 decision 5: with `--refresh=grok` but no safe lock, a token within the refresh
/// window that has not expired is still used (one GET with it, `ok`).
#[test]
fn a_skipped_refresh_still_uses_a_valid_token() {
    for skip in [Skip::NotInRegistry, Skip::UnsafeLock] {
        let (r, t) = skipped_refresh(skip, SOON, ok_usage());
        assert_eq!(r.status, Status::Ok, "{skip:?}");
        assert_eq!(bearers(&t), ["Bearer old-access"], "{skip:?}");
    }
}

/// ... and an expired token is paused with no request, a refused one paused after one.
#[test]
fn a_skipped_refresh_pauses_only_a_lapsed_token() {
    for skip in [Skip::NotInRegistry, Skip::UnsafeLock] {
        let (r, t) = skipped_refresh(skip, EXPIRED, ok_usage());
        assert_eq!((r.status, msg_of(&r)), (Status::Paused, PAUSED), "{skip:?}");
        assert!(t.calls().is_empty(), "{skip:?}");
        let (r, t) = skipped_refresh(skip, FRESH, json_reply(401, &json!({})));
        assert_eq!((r.status, msg_of(&r)), (Status::Paused, PAUSED), "{skip:?}");
        assert_eq!(t.count(Method::Get, USAGE_URL), 1, "{skip:?}");
    }
}

/// The golden `grok_refresh_ok` flow, under Omarchy's lock with `--refresh=grok`: the
/// refused token is refreshed (one form POST with the client id from the entry name),
/// the new one is used, and the file is saved as 1.x did (sorted keys, indent 2, 0600)
/// (1.x test_grok_source_aware_save_and_weekly_mapper).
#[test]
fn a_refused_token_is_refreshed_under_the_omarchy_lock() {
    let f = fx(
        "gk-refresh",
        &doc("old-access", "old refresh+&", FRESH),
        true,
    );
    std::fs::set_permissions(&f.path, std::fs::Permissions::from_mode(0o644)).unwrap();
    let t = Script::default()
        .on(
            Method::Get,
            USAGE_URL,
            vec![json_reply(401, &json!({})), ok_usage()],
        )
        .on(Method::Get, SETTINGS_URL, vec![plan_reply()])
        .on(Method::Post, REFRESH_URL, vec![new_tokens()]);
    let r = fetch(&context(&t, &f.dirs, ts(NOW), &[ProviderId::Grok]), &f.home);
    assert_eq!(r.status, Status::Ok);
    assert_eq!(bearers(&t), ["Bearer old-access", "Bearer new-access"]);
    let post = t
        .calls()
        .into_iter()
        .find(|c| c.method == Method::Post)
        .unwrap();
    assert_eq!(
        form_value(&post.body, "grant_type").as_deref(),
        Some("refresh_token")
    );
    assert_eq!(
        form_value(&post.body, "client_id").as_deref(),
        Some("client-id")
    );
    assert_eq!(
        form_value(&post.body, "refresh_token").as_deref(),
        Some("old+refresh%2B%26")
    );
    assert_eq!(
        post.header("Content-Type"),
        Some("application/x-www-form-urlencoded")
    );
    assert_eq!(
        std::fs::read_to_string(&f.path).unwrap(),
        "{\n  \"user::client-id\": {\n    \"expires_at\": \"2027-01-15T01:00:00+00:00\",\n    \"key\": \"new-access\",\n    \"refresh_token\": \"new-refresh\"\n  }\n}"
    );
    assert_eq!(
        std::fs::metadata(&f.path).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert!(!f.home.home.with_file_name(".grok.lock").exists());
}

/// 1.x test_grok_reload_returns_same_entry_from_exact_source.
#[test]
fn reload_finds_the_same_entry() {
    let f = fx("gk-reload", &doc("old-access", "old-refresh", FRESH), false);
    let t = Script::default();
    let ctx = context(&t, &f.dirs, ts(NOW), &[]);
    let c = load(&f.path, &ctx).unwrap().remove(0);
    write(&f.path, &doc("cli-access", "cli-refresh", FRESH));
    let live = reload(&c, &ctx).unwrap().unwrap();
    assert_eq!(live.entry_key, c.entry_key);
    assert_eq!(live.token.expose(), "cli-access");
    write(&f.path, r#"{"other::id":{"key":"x"}}"#);
    assert!(reload(&c, &ctx).unwrap().is_none());
}

/// 1.x test_grok_concurrent_instances_send_one_refresh.
#[test]
fn concurrent_runs_send_one_refresh() {
    let f = fx("gk-conc", &doc("old-access", "old-refresh", EXPIRED), true);
    let (tx, rx) = std::sync::mpsc::channel::<()>();
    let tx = std::sync::Mutex::new(tx);
    let t = usage_script().on(Method::Post, REFRESH_URL, vec![new_tokens()]);
    *t.before.lock().unwrap() = Some(Box::new(move |s: &crate::testkit::Seen| {
        if s.method == Method::Post {
            let _ = tx.lock().unwrap().send(());
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
    }));
    let (a, b) = std::thread::scope(|sc| {
        let run = || fetch(&context(&t, &f.dirs, ts(NOW), &[ProviderId::Grok]), &f.home);
        let a = sc.spawn(run);
        rx.recv().unwrap();
        let b = sc.spawn(run);
        (a.join().unwrap(), b.join().unwrap())
    });
    assert_eq!((a.status, b.status), (Status::Ok, Status::Ok));
    assert_eq!(t.count(Method::Post, REFRESH_URL), 1);
    assert_eq!(bearers(&t), ["Bearer new-access", "Bearer new-access"]);
    assert_eq!(saved(&f.path), ("new-access".into(), "new-refresh".into()));
}

/// 1.x test_grok_uses_tokens_rotated_before_lock_without_posting.
#[test]
fn tokens_rotated_before_the_lock_are_used() {
    let f = fx("gk-rot", &doc("old-access", "old-refresh", EXPIRED), true);
    let t = usage_script();
    let ctx = context(&t, &f.dirs, ts(NOW), &[ProviderId::Grok]);
    let mut c = load(&f.path, &ctx).unwrap().remove(0);
    write(&f.path, &doc("cli-access", "cli-refresh", FRESH));
    assert!(matches!(
        refresh(&ctx, &f.home, &mut c, false),
        Outcome::Refreshed
    ));
    assert_eq!(c.token.expose(), "cli-access");
    assert!(t.calls().is_empty());
}

/// 1.x test_grok_failed_save_is_storage_error_after_one_post: the CLI rewrote the file
/// during the POST; compare-before-write keeps its tokens; no usage request.
#[test]
fn compare_before_write_keeps_the_other_writer() {
    let f = fx("gk-cbw", &doc("old-access", "old-refresh", EXPIRED), true);
    let path = f.path.clone();
    let t = usage_script().on(Method::Post, REFRESH_URL, vec![new_tokens()]);
    *t.before.lock().unwrap() = Some(Box::new(move |s: &crate::testkit::Seen| {
        if s.method == Method::Post {
            write(&path, &doc("cli-access", "cli-refresh", EXPIRED));
        }
    }));
    let r = fetch(&context(&t, &f.dirs, ts(NOW), &[ProviderId::Grok]), &f.home);
    assert_eq!(
        (r.status, r.failure_kind, msg_of(&r)),
        (Status::Error, Some(FailureKind::Storage), NOT_UPDATED)
    );
    assert_eq!(t.count(Method::Post, REFRESH_URL), 1);
    assert_eq!(t.count(Method::Get, USAGE_URL), 0);
    assert_eq!(saved(&f.path), ("cli-access".into(), "cli-refresh".into()));
}

/// A lock lost before the write (a successor's folder at `<home>.lock`): nothing written.
/// 1.x test_grok_failed_save_repeats_storage_without_resending: the spent refresh token
/// is not sent again in the run (2.0: the second check reports the session expired, as
/// the token was already sent; build-b's list).
#[test]
fn a_lost_lock_writes_nothing_and_never_resends() {
    let f = fx("gk-lost", &doc("old-access", "old-refresh", EXPIRED), true);
    let before = std::fs::read(&f.path).unwrap();
    let lock = f.home.home.with_file_name(".grok.lock");
    let t = usage_script().on(Method::Post, REFRESH_URL, vec![new_tokens()]);
    let l2 = lock.clone();
    *t.before.lock().unwrap() = Some(Box::new(move |s: &crate::testkit::Seen| {
        if s.method == Method::Post {
            std::fs::remove_dir(&l2).unwrap();
            std::thread::sleep(std::time::Duration::from_millis(30));
            std::fs::create_dir(&l2).unwrap();
        }
    }));
    let ctx = context(&t, &f.dirs, ts(NOW), &[ProviderId::Grok]);
    let r = fetch(&ctx, &f.home);
    assert_eq!(
        (r.failure_kind, msg_of(&r)),
        (Some(FailureKind::Storage), NOT_UPDATED)
    );
    assert_eq!(std::fs::read(&f.path).unwrap(), before);
    assert!(lock.is_dir(), "the successor's folder is left alone");
    std::fs::remove_dir(&lock).unwrap();
    let r = fetch(&ctx, &f.home);
    assert_eq!(msg_of(&r), SESSION_EXPIRED);
    assert_eq!(t.count(Method::Post, REFRESH_URL), 1);
    assert_eq!(t.count(Method::Get, USAGE_URL), 0);
}

/// 1.x test_grok_lock_timeout_is_transient_without_posting and
/// test_grok_soon_with_lock_held_uses_current_token.
#[test]
fn a_held_lock_is_transient_unless_the_token_still_works() {
    for (expiry, want) in [(EXPIRED, Status::Error), (SOON, Status::Ok)] {
        let f = fx("gk-busy", &doc("old-access", "old-refresh", expiry), true);
        std::fs::create_dir(f.home.home.with_file_name(".grok.lock")).unwrap();
        let t = usage_script();
        let mut ctx = context(&t, &f.dirs, ts(NOW), &[ProviderId::Grok]);
        ctx.lock_rules = hw_core::lock::MkdirRules {
            stale: std::time::Duration::from_secs(60),
            ..RULES
        };
        let r = fetch(&ctx, &f.home);
        assert_eq!(r.status, want, "{expiry}");
        assert_eq!(t.count(Method::Post, REFRESH_URL), 0);
        if want == Status::Error {
            assert_eq!(
                (r.failure_kind, msg_of(&r)),
                (Some(FailureKind::Transient), BEING_REFRESHED)
            );
            assert!(t.calls().is_empty());
        } else {
            assert_eq!(bearers(&t), ["Bearer old-access"]);
        }
    }
}

/// 1.x test_grok_never_sends_the_same_refresh_token_twice: a refresh outage is not a
/// sign-out, and the token is sent once per run.
#[test]
fn never_sends_the_same_refresh_token_twice() {
    let f = fx("gk-twice", &doc("old-access", "old-refresh", FRESH), true);
    let t = Script::default()
        .on(Method::Get, USAGE_URL, vec![json_reply(401, &json!({}))])
        .on(Method::Post, REFRESH_URL, vec![json_reply(503, &json!({}))]);
    let ctx = context(&t, &f.dirs, ts(NOW), &[ProviderId::Grok]);
    let a = fetch(&ctx, &f.home);
    assert_eq!(
        (a.status, a.failure_kind, msg_of(&a)),
        (
            Status::Error,
            Some(FailureKind::Transient),
            COULD_NOT_REFRESH
        )
    );
    let b = fetch(&ctx, &f.home);
    assert_eq!(b.status, Status::Unauthenticated);
    assert_eq!(t.count(Method::Post, REFRESH_URL), 1);
}

/// The 1.x refresh failure cases under the lock (test_refresh_failures.py, Grok).
#[test]
fn refresh_failures() {
    type Case = (
        &'static str,
        &'static str,
        Option<Answer>,
        Status,
        &'static str,
    );
    let cases: Vec<Case> = vec![
        // test_grok_expired_refresh_outage_is_transient
        (
            "outage",
            EXPIRED,
            Some(json_reply(503, &json!({}))),
            Status::Error,
            COULD_NOT_REFRESH,
        ),
        // test_grok_expired_refresh_network_error_is_transient (maybe used, file unchanged)
        (
            "network",
            EXPIRED,
            Some(Answer::Fail(NetError::Transport)),
            Status::Error,
            COULD_NOT_REFRESH,
        ),
        // test_grok_expired_refresh_429_is_rate_limited
        (
            "429",
            EXPIRED,
            Some(Answer::Reply(
                429,
                vec![("Retry-After", "90")],
                b"{}".to_vec(),
            )),
            Status::RateLimited,
            RATE_LIMITED,
        ),
        // a refused grant, an empty answer, a redirect (never followed)
        (
            "refused",
            EXPIRED,
            Some(json_reply(400, &json!({"error": "invalid_grant"}))),
            Status::Unauthenticated,
            SESSION_EXPIRED,
        ),
        (
            "no-token",
            EXPIRED,
            Some(json_reply(200, &json!({}))),
            Status::Unauthenticated,
            SESSION_EXPIRED,
        ),
        (
            "302",
            EXPIRED,
            Some(Answer::Reply(302, vec![], vec![])),
            Status::Unauthenticated,
            SESSION_EXPIRED,
        ),
        // test_grok_soon_refresh_failure_uses_current_token (503, 400)
        (
            "soon-503",
            SOON,
            Some(json_reply(503, &json!({}))),
            Status::Ok,
            "",
        ),
        (
            "soon-400",
            SOON,
            Some(json_reply(400, &json!({}))),
            Status::Ok,
            "",
        ),
    ];
    for (name, expiry, answer, want, sentence) in cases {
        let f = fx("gk-fail", &doc("old-access", "old-refresh", expiry), true);
        let before = std::fs::read(&f.path).unwrap();
        let mut t = usage_script();
        if let Some(a) = answer {
            t = t.on(Method::Post, REFRESH_URL, vec![a]);
        }
        let r = fetch(&context(&t, &f.dirs, ts(NOW), &[ProviderId::Grok]), &f.home);
        assert_eq!((r.status, msg_of(&r)), (want, sentence), "{name}");
        assert_eq!(t.count(Method::Post, REFRESH_URL), 1, "{name}");
        assert_eq!(std::fs::read(&f.path).unwrap(), before, "{name}");
        if want == Status::Ok {
            assert_eq!(bearers(&t), ["Bearer old-access"], "{name}");
        } else {
            assert_eq!(t.count(Method::Get, USAGE_URL), 0, "{name}");
        }
        if name == "429" {
            assert_eq!(r.retry_at.unwrap().to_iso_z(), "2027-01-15T00:01:30Z");
        }
    }
}

/// 1.x test_grok_soon_without_refresh_token_uses_current_token and
/// test_grok_expired_without_refresh_token_is_signed_out (refresh on, under the lock).
#[test]
fn without_a_refresh_token() {
    for (expiry, want) in [(SOON, Status::Ok), (EXPIRED, Status::Unauthenticated)] {
        let text =
            json!({"user::client-id": {"key": "old-access", "expires_at": expiry}}).to_string();
        let f = fx("gk-norefresh", &text, true);
        let t = usage_script();
        let r = fetch(&context(&t, &f.dirs, ts(NOW), &[ProviderId::Grok]), &f.home);
        assert_eq!(r.status, want, "{expiry}");
        assert_eq!(t.count(Method::Post, REFRESH_URL), 0);
        if want == Status::Unauthenticated {
            assert_eq!(msg_of(&r), SESSION_EXPIRED);
            assert!(t.calls().is_empty());
        }
    }
}

/// 1.x test_grok_rejected_token_with_refused_refresh_is_signed_out_once.
#[test]
fn a_refused_refresh_after_a_rejection_is_signed_out_once() {
    let f = fx("gk-refused", &doc("old-access", "old-refresh", FRESH), true);
    let t = Script::default()
        .on(Method::Get, USAGE_URL, vec![json_reply(401, &json!({}))])
        .on(
            Method::Post,
            REFRESH_URL,
            vec![json_reply(400, &json!({"error": "invalid_grant"}))],
        );
    let ctx = context(&t, &f.dirs, ts(NOW), &[ProviderId::Grok]);
    for _ in 0..2 {
        assert_eq!(msg_of(&fetch(&ctx, &f.home)), SESSION_EXPIRED);
    }
    assert_eq!(t.count(Method::Post, REFRESH_URL), 1);
}

/// 1.x test_auth_file_corrupted_before_refresh_is_storage_without_posting and
/// test_auth_file_deleted_before_refresh_is_signed_out (the re-read under the lock).
#[test]
fn the_reread_under_the_lock() {
    for (case, want) in [
        ("corrupt", "storage"),
        ("deleted", "gone"),
        ("emptied", "gone"),
    ] {
        let f = fx(
            "gk-reread",
            &doc("old-access", "old-refresh", EXPIRED),
            true,
        );
        let t = Script::default();
        let ctx = context(&t, &f.dirs, ts(NOW), &[ProviderId::Grok]);
        let mut c = load(&f.path, &ctx).unwrap().remove(0);
        match case {
            "corrupt" => std::fs::write(&f.path, b"\xff\xfe").unwrap(),
            "deleted" => std::fs::remove_file(&f.path).unwrap(),
            _ => write(&f.path, ""),
        }
        let got = match refresh(&ctx, &f.home, &mut c, false) {
            Outcome::Failed(Some(r)) if r.failure_kind == Some(FailureKind::Storage) => "storage",
            Outcome::Gone => "gone",
            other => panic!("{case}: {other:?}"),
        };
        assert_eq!(got, want, "{case}");
        assert!(t.calls().is_empty(), "{case}: nothing posted");
    }
}

/// 1.x test_auth_file_corrupted_before_retry_after_rejection_is_storage: the file breaks
/// while the usage request is answered 401; the refresh re-read is a storage failure and
/// no server text reaches the message.
#[test]
fn a_file_broken_during_the_rejected_request_is_storage() {
    let f = fx("gk-broken", &doc("old-access", "old-refresh", FRESH), true);
    let path = f.path.clone();
    let t = Script::default().on(
        Method::Get,
        USAGE_URL,
        vec![json_reply(
            401,
            &json!({"error": "fixture-tok-leak not json"}),
        )],
    );
    *t.before.lock().unwrap() = Some(Box::new(move |s: &crate::testkit::Seen| {
        if s.method == Method::Get {
            write(&path, "{not json");
        }
    }));
    let r = fetch(&context(&t, &f.dirs, ts(NOW), &[ProviderId::Grok]), &f.home);
    assert_eq!(
        (r.failure_kind, msg_of(&r)),
        (Some(FailureKind::Storage), UNREADABLE_SIGN_IN)
    );
    assert_eq!(t.count(Method::Post, REFRESH_URL), 0);
}

/// 036 rule 4 (maybe used): a POST with no answer whose tokens another process saved
/// meanwhile: those tokens are used, nothing is written by us, the token is not resent.
#[test]
fn a_refresh_without_an_answer_is_maybe_used() {
    let f = fx("gk-maybe", &doc("old-access", "old-refresh", EXPIRED), true);
    let path = f.path.clone();
    let t = usage_script().on(
        Method::Post,
        REFRESH_URL,
        vec![Answer::Fail(NetError::CutShort)],
    );
    *t.before.lock().unwrap() = Some(Box::new(move |s: &crate::testkit::Seen| {
        if s.method == Method::Post {
            write(&path, &doc("cli-access", "cli-refresh", FRESH));
        }
    }));
    let r = fetch(&context(&t, &f.dirs, ts(NOW), &[ProviderId::Grok]), &f.home);
    assert_eq!(r.status, Status::Ok);
    assert_eq!(bearers(&t), ["Bearer cli-access"]);
    assert_eq!(saved(&f.path), ("cli-access".into(), "cli-refresh".into()));
}

/// R5 overflow cases: a huge or non-finite `expires_in` never breaks the save; the JWT's
/// exp (or nothing) is written instead.
#[test]
fn a_huge_expires_in_falls_back_to_the_jwt() {
    for (expires_in, access, want) in [
        (
            json!(1e300),
            jwt(NOW_S + 600),
            Some("2027-01-15T00:10:00+00:00"),
        ),
        (json!("1e999"), "opaque-new".to_owned(), None),
    ] {
        let f = fx("gk-r5", &doc("old-access", "old-refresh", EXPIRED), true);
        let t = usage_script().on(
            Method::Post,
            REFRESH_URL,
            vec![json_reply(
                200,
                &json!({"access_token": access, "expires_in": expires_in}),
            )],
        );
        let r = fetch(&context(&t, &f.dirs, ts(NOW), &[ProviderId::Grok]), &f.home);
        assert_eq!(r.status, Status::Ok);
        let v: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&f.path).unwrap()).unwrap();
        let at = &v["user::client-id"]["expires_at"];
        match want {
            Some(w) => assert_eq!(at, w),
            // No new expiry: the old one stays (1.x), the refresh token is kept.
            None => assert_eq!(at, EXPIRED),
        }
        assert_eq!(v["user::client-id"]["refresh_token"], "old-refresh");
    }
}

/// 037c (decision 11): a usage answer the transport refused (over the 1 MiB cap, or not a
/// readable reply) is "Grok returned unreadable usage data." + `invalid_response`, with
/// no plan request (037b showed the changed-response sentence meanwhile).
#[test]
fn an_unreadable_answer_has_its_own_sentence() {
    for e in [NetError::TooLarge, NetError::Invalid] {
        let f = fx("gk-big", &doc("old-access", "old-refresh", FRESH), false);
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
