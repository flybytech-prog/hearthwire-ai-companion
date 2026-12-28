//! Codex tests: the 1.x cases (tests/test_codex_provider.py, test_auth.py) and the 2.0
//! rules (read-only always, 037 decision 14; keyring read only).
use super::*;
use crate::testkit::{Answer, Script, context, dirs_in, json_reply, jwt, scratch, ts};
use hw_contract::catalog::ProviderId;
use hw_contract::vocab::PAUSED;
use hw_core::discovery::EnvValues;
use hw_core::keyring::KeyringLookup;
use hw_core::storage::XdgDirs;
use hw_core::transport::Method;
use serde_json::json;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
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

/// `~/.codex/auth.json` (the second default candidate).
fn fx(tag: &str, text: &str) -> Fx {
    let s = scratch(tag);
    let h = s.join("home");
    std::fs::create_dir_all(h.join(".codex")).unwrap();
    let home = crate::testkit::accounts(ProviderId::Codex, &NoEnv, Some(&h)).remove(0);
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

fn msg_of(r: &Reading) -> &str {
    r.message.as_ref().map_or("", |m| m.as_str())
}

/// 1.x test_codex_fetch_maps_windows_plan_and_flex_balance (+ the golden numbers).
#[test]
fn maps_windows_plan_and_flex_balance() {
    let f = fx("cx-map", &doc("cx-acc-1", "cx-ref-1", None));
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
    let f = fx("cx-hdr", &doc("cx-acc-1", "cx-ref-1", None));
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
    let f = fx("cx-hdrpct", &doc("cx-acc-1", "cx-ref-1", None));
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
    let f = fx("cx-hdrclamp", &doc("cx-acc-1", "cx-ref-1", None));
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
    let f = fx("cx-key", r#"{"OPENAI_API_KEY":"sk-test"}"#);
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
    let f = fx("cx-429", &doc("cx-acc-1", "cx-ref-1", None));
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
    let f = fx("cx-cand", &doc("cx-acc-1", "cx-ref-1", None));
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

/// 1.x test_load_codex_credentials_reads_nested_tokens: the nested tokens; `Debug` shows
/// none of them.
#[test]
fn loads_tokens() {
    let c = Creds::parse(&Secret::new(
        doc("cx-acc-1", "cx-ref-1", Some("2026-05-30T10:00:00Z")).into_bytes(),
    ))
    .unwrap();
    assert_eq!(c.access.expose(), "cx-acc-1");
    assert_eq!(c.refresh.expose(), "cx-ref-1");
    assert_eq!(c.account_id.expose(), "acct-uuid-1");
    for shown in [format!("{c:?}"), format!("{c:#?}")] {
        for secret in ["cx-acc-1", "cx-ref-1", "acct-uuid-1"] {
            assert!(!shown.contains(secret), "{shown}");
        }
    }
    assert!(Creds::parse(&Secret::new(b"{}".to_vec())).is_none());
}

/// 037 decision 14 (vm-agy Part B 5: no lock for Codex anywhere): Codex is never
/// refreshed, with or without `--refresh=codex`, in or out of Omarchy's registry, from a
/// file or the keyring. The read-only rule (decision 5) in every case: a token whose
/// expiry has not passed (also one inside 1.x's 5-minute refresh window, or one with a
/// month-old `last_refresh`) is sent for the one usage GET and reads `ok`; an expired one
/// is paused with no request at all; a refused one is paused after its one GET (with no
/// refresh token: "Token expired"). Only GETs to the usage URL, ever; the file and
/// Omarchy's `<home>.lock` path untouched; the refresh host is not in `HOSTS`.
#[test]
fn codex_is_never_refreshed() {
    assert_eq!(HOSTS.hosts, ["chatgpt.com"]);
    let only_usage_gets = |t: &Script, n: usize| {
        let calls = t.calls();
        assert_eq!(calls.len(), n, "{calls:?}");
        assert!(
            calls
                .iter()
                .all(|c| c.method == Method::Get && c.url == USAGE_URL),
            "{calls:?}"
        );
    };
    for refresh in [&[][..], &[ProviderId::Codex]] {
        for keyring in [false, true] {
            let case = |tag: &str, text: String, usage: Option<Answer>| {
                let f = fx(tag, &text);
                let keys = Keys(Mutex::new(vec![]), Mutex::new(vec![]));
                if keyring {
                    std::fs::remove_file(&f.path).unwrap();
                    keys.0.lock().unwrap().push(Some(text.into_bytes()));
                }
                let before = std::fs::read(&f.path).ok();
                let t = match usage {
                    Some(a) => Script::default().on(Method::Get, USAGE_URL, vec![a]),
                    None => Script::default(),
                };
                let r = {
                    let mut ctx = context(&t, &f.dirs, ts(NOW), refresh);
                    ctx.keyring = &keys;
                    fetch(&ctx, &f.home)
                };
                assert_eq!(std::fs::read(&f.path).ok(), before, "{tag}: written");
                let lock = hw_core::lock::login_folder_lock(&f.home.home).unwrap();
                assert!(std::fs::symlink_metadata(&lock).is_err(), "{tag}: a lock");
                assert!(!f.home.home.join(".oauth_refresh.lock").exists());
                (r, t)
            };
            let why = format!("refresh {refresh:?}, keyring {keyring}");
            for (tag, access, last) in [
                ("cx-ro-valid", jwt(NOW_S + 3600), None),
                ("cx-ro-window", jwt(NOW_S + 60), None),
                (
                    "cx-ro-old",
                    "opaque".to_owned(),
                    Some("2026-01-01T00:00:00Z"),
                ),
            ] {
                let (r, t) = case(tag, doc(&access, "old-refresh", last), Some(ok_usage()));
                assert_eq!(r.status, Status::Ok, "{tag} {why}");
                only_usage_gets(&t, 1);
                assert_eq!(
                    t.calls()[0].header("Authorization"),
                    Some(format!("Bearer {access}").as_str()),
                    "{tag} {why}"
                );
            }
            let (r, t) = case("cx-ro-exp", doc(&jwt(NOW_S - 1), "old-refresh", None), None);
            assert_eq!((r.status, msg_of(&r)), (Status::Paused, PAUSED), "{why}");
            assert_eq!(r.failure_kind, Some(FailureKind::Authentication));
            only_usage_gets(&t, 0);
            let (r, t) = case(
                "cx-ro-401",
                doc(&jwt(NOW_S + 3600), "old-refresh", None),
                Some(json_reply(401, &json!({}))),
            );
            assert_eq!((r.status, msg_of(&r)), (Status::Paused, PAUSED), "{why}");
            only_usage_gets(&t, 1);
            let (r, t) = case(
                "cx-ro-401-none",
                doc(&jwt(NOW_S + 3600), "", None),
                Some(json_reply(403, &json!({}))),
            );
            assert_eq!(
                (r.status, msg_of(&r)),
                (Status::Unauthenticated, TOKEN_EXPIRED),
                "{why}"
            );
            only_usage_gets(&t, 1);
        }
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
/// stores; a keyring sign-in is never refreshed, so one lookup per run).
#[test]
fn the_keyring_is_read_only() {
    let s = scratch("cx-keyring");
    let dirs = dirs_in(&s);
    let home = crate::testkit::accounts(ProviderId::Codex, &NoEnv, Some(&s.join("home"))).remove(0);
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
    // An expired keyring sign-in with refresh on: never refreshed, paused, one lookup.
    let keys = Keys(
        Mutex::new(vec![Some(
            doc(&jwt(NOW_S - 60), "cx-ref-1", None).into_bytes(),
        )]),
        Mutex::new(vec![]),
    );
    let t = Script::default();
    let mut ctx = context(&t, &dirs, ts(NOW), &[ProviderId::Codex]);
    ctx.keyring = &keys;
    let r = fetch(&ctx, &home);
    assert_eq!(r.status, Status::Paused);
    assert!(t.calls().is_empty());
    assert_eq!(keys.1.lock().unwrap().len(), 1);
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
