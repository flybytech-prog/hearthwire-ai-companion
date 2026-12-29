//! Devin tests: the 1.x cases (tests/test_additional_providers.py,
//! test_provider_fixes_030.py, test_credential_repr.py, golden scenarios) and the 2.0
//! rules (read-only, the key only to the vendor's hosts, never in a plain copy).
use super::*;
use crate::testkit::{Answer, Script, context, dirs_in, json_reply, scratch, ts};
use hw_contract::catalog::ProviderId;
use hw_contract::num::Number;
use hw_contract::vocab::Status;
use hw_core::discovery::EnvValues;
use hw_core::storage::XdgDirs;
use hw_core::transport::{Method, NetError};
use serde_json::json;
use std::path::PathBuf;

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
    dirs: XdgDirs,
    home: AccountHome,
    toml: PathBuf,
    db: PathBuf,
    legacy_db: PathBuf,
}

fn fx(tag: &str) -> Fx {
    let s = scratch(tag);
    let h = s.join("home");
    let home = crate::testkit::accounts(ProviderId::Devin, &NoEnv, Some(&h)).remove(0);
    let [toml, db, legacy_db] = <[PathBuf; 3]>::try_from(home.files.clone()).unwrap();
    std::fs::create_dir_all(toml.parent().unwrap()).unwrap();
    Fx {
        dirs: dirs_in(&s),
        home,
        toml,
        db,
        legacy_db,
    }
}

fn make_db(path: &Path, key: &str, value: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let c = rusqlite::Connection::open(path).unwrap();
    c.execute_batch("CREATE TABLE ItemTable (key TEXT PRIMARY KEY, value TEXT)")
        .unwrap();
    c.execute(
        "INSERT INTO ItemTable (key, value) VALUES (?1, ?2)",
        [key, value],
    )
    .unwrap();
}

fn msg_of(r: &Reading) -> &str {
    r.message.as_ref().map_or("", |m| m.as_str())
}

fn reply(status: u16, body: &serde_json::Value) -> Reply {
    Reply {
        status,
        headers: vec![],
        body: Secret::new(serde_json::to_vec(body).unwrap()),
    }
}

fn status_body(plan_status: &serde_json::Value) -> serde_json::Value {
    json!({"userStatus": {"planStatus": plan_status}})
}

fn ok_body() -> serde_json::Value {
    status_body(&json!({
        "dailyQuotaRemainingPercent": 90,
        "weeklyQuotaRemainingPercent": 55.5,
        "dailyQuotaResetAtUnix": 1_800_000_000,
        "weeklyQuotaResetAtUnix": 1_800_100_000,
        "planInfo": {"planName": "Teams", "hideDailyQuota": false},
    }))
}

fn rows(r: &Reading) -> Vec<(MetricId, Number)> {
    r.windows
        .iter()
        .map(|w| (w.metric, w.used_percent))
        .collect()
}

/// 1.x test_devin_toml_and_quota_mapper (the file half) and `read_toml_string`'s rules.
#[test]
fn the_toml_reader() {
    let t =
        "# c\nwindsurf_api_key = \"devin-key\"\napi_server_url = 'https://server.codeium.com/' \n";
    assert_eq!(
        read_toml_string(t, "windsurf_api_key").as_deref(),
        Some("devin-key")
    );
    assert_eq!(
        read_toml_string(t, "api_server_url").as_deref(),
        Some("https://server.codeium.com/")
    );
    assert_eq!(
        read_toml_string("k = plain # note", "k").as_deref(),
        Some("plain")
    );
    assert_eq!(read_toml_string("k = \"open", "k"), None);
    assert_eq!(read_toml_string("k =   ", "k"), None);
    assert_eq!(read_toml_string("k = \"  \"", "k"), None);
    assert_eq!(read_toml_string("kk = v", "k"), None);
    // The first line with the key wins, even when it is empty.
    assert_eq!(read_toml_string("k =\nk = later", "k"), None);
}

/// Plan §2.5: a server the file names is used only on the vendor's hosts (https, port
/// 443); another host is refused (the key is never sent there); a value that is no https
/// URL is no server (1.x: the default one).
#[test]
fn the_server_rule() {
    assert_eq!(server_of(None), Server::Default);
    assert_eq!(
        server_of(Some("http://server.codeium.com")),
        Server::Default
    );
    assert_eq!(server_of(Some("not a url")), Server::Default);
    assert_eq!(
        server_of(Some(" https://server.codeium.com/ ")),
        Server::Vendor("https://server.codeium.com".to_owned())
    );
    assert_eq!(
        server_of(Some("https://server.codeium.com/api/")),
        Server::Vendor("https://server.codeium.com/api".to_owned())
    );
    for bad in [
        "https://example.test/",
        "https://server.codeium.com.evil.test",
        "https://server.codeium.com:8443",
        "https://server.codeium.com/?x=1",
        "https://127.0.0.1",
    ] {
        assert_eq!(server_of(Some(bad)), Server::Refused, "{bad}");
    }
}

/// 1.x test_devin_toml_and_quota_mapper (the mapper half): floats as 1.x printed them.
#[test]
fn the_mapper() {
    let r = map(&reply(200, &ok_body()), ts(NOW));
    assert_eq!(r.status, Status::Ok);
    assert_eq!(r.plan.as_deref(), Some("Teams"));
    assert_eq!(
        rows(&r),
        vec![
            (MetricId::Daily, Number::Float(10.0)),
            (MetricId::Weekly, Number::Float(44.5)),
        ]
    );
    assert_eq!(
        r.windows[1].resets_at.unwrap().to_iso_z(),
        "2027-01-16T11:46:40Z"
    );
    // No userStatus: changed; no window: unavailable; 5xx/4xx: the status template.
    let changed = map(&reply(200, &json!({"x": 1})), ts(NOW));
    assert_eq!(
        (changed.failure_kind, msg_of(&changed)),
        (
            Some(FailureKind::InvalidResponse),
            "Devin quota response changed."
        )
    );
    let none = map(&reply(200, &status_body(&json!({}))), ts(NOW));
    assert_eq!(msg_of(&none), "Devin quota data is unavailable.");
    let e = map(&reply(503, &json!({})), ts(NOW));
    assert_eq!(
        (e.failure_kind, msg_of(&e)),
        (
            Some(FailureKind::Transient),
            "Devin usage request failed (503)."
        )
    );
    let e = map(&reply(404, &json!({})), ts(NOW));
    assert_eq!(e.failure_kind, Some(FailureKind::InvalidResponse));
}

/// 030 item: test_devin_weekly_reset_without_share_is_fully_used,
/// test_devin_both_quotas_used_up_is_not_a_changed_response,
/// test_devin_share_and_reset_both_missing_still_drops_the_window,
/// test_devin_hidden_daily_used_up_shows_a_full_weekly_row.
#[test]
fn proto3_zero_shares() {
    let weekly_exhausted = status_body(&json!({
        "dailyQuotaRemainingPercent": 40,
        "dailyQuotaResetAtUnix": 1_800_000_000,
        "weeklyQuotaResetAtUnix": 1_800_100_000,
        "planInfo": {"planName": "Teams", "hideDailyQuota": false},
    }));
    let r = map(&reply(200, &weekly_exhausted), ts(NOW));
    assert_eq!(
        rows(&r),
        vec![
            (MetricId::Daily, Number::Float(60.0)),
            (MetricId::Weekly, Number::Float(100.0)),
        ]
    );
    let both = status_body(&json!({
        "dailyQuotaResetAtUnix": 1_800_000_000,
        "weeklyQuotaResetAtUnix": 1_800_100_000,
    }));
    let r = map(&reply(200, &both), ts(NOW));
    assert_eq!((r.status, r.failure_kind), (Status::Ok, None));
    assert_eq!(
        rows(&r),
        vec![
            (MetricId::Daily, Number::Float(100.0)),
            (MetricId::Weekly, Number::Float(100.0)),
        ]
    );
    let only_daily = status_body(&json!({
        "dailyQuotaRemainingPercent": 25,
        "dailyQuotaResetAtUnix": 1_800_000_000,
    }));
    assert_eq!(
        rows(&map(&reply(200, &only_daily), ts(NOW))),
        vec![(MetricId::Daily, Number::Float(75.0))]
    );
    let hidden = status_body(&json!({
        "dailyQuotaResetAtUnix": 1_800_000_000,
        "planInfo": {"hideDailyQuota": true},
    }));
    assert_eq!(
        rows(&map(&reply(200, &hidden), ts(NOW))),
        vec![(MetricId::Weekly, Number::Float(100.0))]
    );
}

/// 1.x request: one POST with the 1.x body and headers; the editor's sign-in comes second
/// and only when it differs from the file's.
#[test]
fn the_request_and_the_sign_in_order() {
    let f = fx("dv-req");
    std::fs::write(&f.toml, "windsurf_api_key = \"fixture-tok-file\"\n").unwrap();
    make_db(&f.db, STATE_KEY, r#"{"apiKey": "fixture-tok-file"}"#);
    make_db(&f.legacy_db, STATE_KEY, r#"{"apiKey": "fixture-tok-app"}"#);
    let t = Script::default().on(Method::Post, USAGE_URL, vec![json_reply(401, &json!({}))]);
    let ctx = context(&t, &f.dirs, ts(NOW), &[]);
    // The file and the first database hold the same key: one candidate.
    assert_eq!(candidates(&ctx, &f.home).len(), 1);
    let r = fetch(&ctx, &f.home);
    assert_eq!(
        (r.status, msg_of(&r)),
        (Status::Unauthenticated, SESSION_EXPIRED)
    );
    let calls = t.calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].header("Connect-Protocol-Version"), Some("1"));
    assert_eq!(calls[0].header("Content-Type"), Some("application/json"));
    assert_eq!(
        calls[0].body,
        br#"{"metadata":{"apiKey":"fixture-tok-file","ideName":"devin","ideVersion":"1.108.2","extensionName":"devin","extensionVersion":"1.108.2","locale":"en"}}"#
    );
    // Another key in the editor: it is tried after the file's.
    std::fs::remove_file(&f.db).unwrap();
    let t = Script::default().on(
        Method::Post,
        USAGE_URL,
        vec![json_reply(403, &json!({})), json_reply(200, &ok_body())],
    );
    let r = fetch(&context(&t, &f.dirs, ts(NOW), &[]), &f.home);
    assert_eq!(r.status, Status::Ok);
    let keys: Vec<_> = t
        .calls()
        .iter()
        .map(|c| String::from_utf8(c.body.clone()).unwrap())
        .collect();
    assert!(keys[0].contains("fixture-tok-file") && keys[1].contains("fixture-tok-app"));
}

/// 1.x test_devin_429_is_rate_limited_with_retry_after, and the failure rules: a failed
/// request goes on to the next sign-in; with nothing to read it is "Not logged in".
#[test]
fn failures() {
    let f = fx("dv-fail");
    let none = Script::default();
    let r = fetch(&context(&none, &f.dirs, ts(NOW), &[]), &f.home);
    assert_eq!(
        (r.status, msg_of(&r)),
        (Status::Unauthenticated, NOT_LOGGED_IN)
    );
    std::fs::write(&f.toml, "windsurf_api_key = \"fixture-tok-file\"\n").unwrap();
    let t = Script::default().on(
        Method::Post,
        USAGE_URL,
        vec![Answer::Reply(
            429,
            vec![("Retry-After", "120")],
            b"{}".to_vec(),
        )],
    );
    let r = fetch(&context(&t, &f.dirs, ts(NOW), &[]), &f.home);
    assert_eq!((r.status, msg_of(&r)), (Status::RateLimited, RATE_LIMITED));
    assert_eq!(r.retry_at.unwrap().to_iso_z(), "2027-01-15T00:02:00Z");
    let t = Script::default().on(
        Method::Post,
        USAGE_URL,
        vec![Answer::Fail(NetError::Transport)],
    );
    let r = fetch(&context(&t, &f.dirs, ts(NOW), &[]), &f.home);
    assert_eq!(
        (r.failure_kind, msg_of(&r)),
        (Some(FailureKind::Transient), "Devin could not be reached.")
    );
    // A transport failure, then the editor's key is refused: session expired (1.x).
    make_db(&f.db, STATE_KEY, r#"{"apiKey": "fixture-tok-app"}"#);
    let t = Script::default().on(
        Method::Post,
        USAGE_URL,
        vec![
            Answer::Fail(NetError::Transport),
            json_reply(401, &json!({})),
        ],
    );
    let r = fetch(&context(&t, &f.dirs, ts(NOW), &[]), &f.home);
    assert_eq!(msg_of(&r), SESSION_EXPIRED);
}

/// 037c (decision 11): an answer the transport refused (over the cap, not readable) is
/// "Devin returned unreadable usage data." + `invalid_response`.
#[test]
fn an_unreadable_answer_has_its_own_sentence() {
    for e in [NetError::TooLarge, NetError::Invalid] {
        let f = fx("dv-big");
        std::fs::write(&f.toml, "windsurf_api_key = \"fixture-tok-file\"\n").unwrap();
        let t = Script::default().on(Method::Post, USAGE_URL, vec![Answer::Fail(e)]);
        let r = fetch(&context(&t, &f.dirs, ts(NOW), &[]), &f.home);
        assert_eq!(
            (r.status, r.failure_kind, msg_of(&r)),
            (
                Status::Error,
                Some(FailureKind::InvalidResponse),
                "Devin returned unreadable usage data."
            )
        );
    }
}

/// Plan §2.5: a server outside the vendor's hosts is never sent the key; the next
/// sign-in is still tried. A vendor server is used with its path.
#[test]
fn the_key_goes_only_to_the_vendor() {
    let f = fx("dv-host");
    std::fs::write(
        &f.toml,
        "windsurf_api_key = \"fixture-tok-file\"\napi_server_url = \"https://example.test/\"\n",
    )
    .unwrap();
    let t = Script::default().on(Method::Post, USAGE_URL, vec![json_reply(200, &ok_body())]);
    let r = fetch(&context(&t, &f.dirs, ts(NOW), &[]), &f.home);
    assert_eq!(
        (r.status, r.failure_kind, msg_of(&r)),
        (Status::Error, None, "Devin could not be reached.")
    );
    assert!(t.calls().is_empty(), "the key left for another host");
    make_db(&f.db, STATE_KEY, r#"{"apiKey": "fixture-tok-app"}"#);
    let r = fetch(&context(&t, &f.dirs, ts(NOW), &[]), &f.home);
    assert_eq!(r.status, Status::Ok);
    let calls = t.calls();
    assert_eq!(calls.len(), 1);
    assert!(!String::from_utf8_lossy(&calls[0].body).contains("fixture-tok-file"));
    std::fs::write(
        &f.toml,
        "windsurf_api_key = \"fixture-tok-file\"\napi_server_url = \"https://server.codeium.com/api\"\n",
    )
    .unwrap();
    let url = format!("https://server.codeium.com/api{SERVICE_PATH}");
    let t = Script::default().on(Method::Post, &url, vec![json_reply(200, &ok_body())]);
    assert_eq!(
        fetch(&context(&t, &f.dirs, ts(NOW), &[]), &f.home).status,
        Status::Ok
    );
}

/// 1.x test_devin_non_utf8_credentials_toml_is_skipped, and 036's foreign-file rules:
/// another user's file and a folder are no sign-in. Nothing is ever written.
#[test]
fn unreadable_sign_ins_are_none_and_nothing_is_written() {
    use std::os::unix::fs::MetadataExt;
    let f = fx("dv-bad");
    std::fs::write(&f.toml, b"windsurf_api_key = \"\xff\xfe\"\n").unwrap();
    let t = Script::default();
    let ctx = context(&t, &f.dirs, ts(NOW), &[]);
    assert!(candidates(&ctx, &f.home).is_empty());
    std::fs::write(&f.toml, "windsurf_api_key = \"fixture-tok-file\"\n").unwrap();
    let mut other = context(&t, &f.dirs, ts(NOW), &[]);
    other.owner = hw_core::storage::Owner(other.owner.0.wrapping_add(1));
    assert!(candidates(&other, &f.home).is_empty());
    make_db(&f.db, STATE_KEY, "not json");
    assert_eq!(candidates(&ctx, &f.home).len(), 1);
    let before = std::fs::metadata(&f.toml).unwrap();
    let db_before = std::fs::read(&f.db).unwrap();
    let _ = fetch(&ctx, &f.home);
    let after = std::fs::metadata(&f.toml).unwrap();
    assert_eq!(
        (before.mtime_nsec(), before.ctime_nsec()),
        (after.mtime_nsec(), after.ctime_nsec())
    );
    assert_eq!(std::fs::read(&f.db).unwrap(), db_before);
}

/// 1.x test_credential_repr: the key is never in `Debug`; equality is by value.
#[test]
fn credentials_hide_the_key() {
    let a = Creds {
        api_key: Secret::new("fixture-tok-repr".to_owned()),
        server: Server::Default,
    };
    let b = Creds {
        api_key: Secret::new("fixture-tok-repr".to_owned()),
        server: Server::Default,
    };
    assert!(!format!("{a:?}").contains("fixture-tok-repr"));
    assert!(a == b);
}

/// 037 audit M1: Devin's database is read with Cursor's rules too: an `ItemTable` view
/// is no sign-in (and no request).
#[test]
fn an_item_table_view_is_no_sign_in() {
    let f = fx("dv-view");
    std::fs::create_dir_all(f.db.parent().unwrap()).unwrap();
    let c = rusqlite::Connection::open(&f.db).unwrap();
    c.execute_batch(&format!(
        "CREATE TABLE t (key TEXT, value TEXT); \
         INSERT INTO t VALUES ('{STATE_KEY}', '{{\"apiKey\": \"fixture-tok-view\"}}'); \
         CREATE VIEW ItemTable AS SELECT key, value FROM t;"
    ))
    .unwrap();
    drop(c);
    let t = Script::default();
    let ctx = context(&t, &f.dirs, ts(NOW), &[]);
    assert!(candidates(&ctx, &f.home).is_empty());
    // The same value in a plain table is a sign-in (the test has teeth).
    std::fs::remove_file(&f.db).unwrap();
    make_db(&f.db, STATE_KEY, "{\"apiKey\": \"fixture-tok-view\"}");
    assert_eq!(candidates(&ctx, &f.home).len(), 1);
}
