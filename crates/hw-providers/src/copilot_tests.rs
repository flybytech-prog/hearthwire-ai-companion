//! Copilot tests: the 1.x cases (tests/test_additional_providers.py,
//! test_provider_fixes_030.py) and the 2.0 rules (read-only sign-in sources, no program
//! run, no write, the Credits window valid in v3).
use super::*;
use crate::testkit::{Answer, Script, b64, context, dirs_in, json_reply, scratch, ts};
use hw_contract::catalog::ProviderId;
use hw_contract::num::Number;
use hw_contract::vocab::Status;
use hw_core::discovery::EnvValues;
use hw_core::keyring::KeyringLookup;
use hw_core::storage::XdgDirs;
use hw_core::transport::{Method, NetError};
use serde_json::json;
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

/// The keyring item `service="gh:github.com"` (or none); every lookup is recorded.
#[derive(Default)]
struct Keys(Option<Vec<u8>>, Mutex<Vec<Vec<(String, String)>>>);
impl KeyringLookup for Keys {
    fn lookup(&self, attributes: &[(&str, &str)]) -> Option<Secret<Vec<u8>>> {
        self.1.lock().unwrap().push(
            attributes
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                .collect(),
        );
        self.0.clone().map(Secret::new)
    }
}

struct Fx {
    dirs: XdgDirs,
    home: AccountHome,
    apps: PathBuf,
    hosts: PathBuf,
    yml: PathBuf,
}

fn fx(tag: &str) -> Fx {
    let s = scratch(tag);
    let h = s.join("home");
    let home = crate::testkit::accounts(ProviderId::Copilot, &NoEnv, Some(&h)).remove(0);
    let [apps, hosts, yml] = <[PathBuf; 3]>::try_from(home.files.clone()).unwrap();
    std::fs::create_dir_all(apps.parent().unwrap()).unwrap();
    std::fs::create_dir_all(yml.parent().unwrap()).unwrap();
    Fx {
        dirs: dirs_in(&s),
        home,
        apps,
        hosts,
        yml,
    }
}

fn token_of(f: &Fx, keys: &Keys) -> Option<String> {
    let t = Script::default();
    let mut ctx = context(&t, &f.dirs, ts(NOW), &[]);
    ctx.keyring = keys;
    load_token(&ctx, &f.home).map(|s| s.expose().clone())
}

fn usage_body() -> serde_json::Value {
    json!({
        "copilot_plan": "individual_pro",
        "quota_reset_date": "2027-02-01",
        "quota_snapshots": {
            "premium_interactions": {"entitlement": 1000, "remaining": 750, "percent_remaining": 75},
            "chat": {"unlimited": true, "entitlement": -1},
        },
    })
}

fn msg_of(r: &Reading) -> &str {
    r.message.as_ref().map_or("", |m| m.as_str())
}

// Every call passes a `json!` literal.
#[allow(clippy::needless_pass_by_value)]
fn reply(status: u16, body: serde_json::Value) -> Reply {
    Reply {
        status,
        headers: vec![],
        body: Secret::new(serde_json::to_vec(&body).unwrap()),
    }
}

/// 1.x test_copilot_auth_source_order_and_mapper (the source half) and the request:
/// the editor's token, its six headers, one GET.
#[test]
fn apps_json_first_and_the_request() {
    let f = fx("cp-ok");
    std::fs::write(
        &f.apps,
        json!({"github.com": {"oauth_token": "editor-token"}}).to_string(),
    )
    .unwrap();
    std::fs::write(
        &f.hosts,
        json!({"github.com": {"oauth_token": "hosts-token"}}).to_string(),
    )
    .unwrap();
    let t = Script::default().on(Method::Get, USAGE_URL, vec![json_reply(200, &usage_body())]);
    let r = fetch(&context(&t, &f.dirs, ts(NOW), &[]), &f.home);
    assert_eq!(r.status, Status::Ok);
    let c = t.calls();
    assert_eq!(c.len(), 1);
    let h = |n: &str| c[0].header(n).map(str::to_owned);
    assert_eq!(h("Authorization").as_deref(), Some("token editor-token"));
    assert_eq!(h("Accept").as_deref(), Some("application/json"));
    assert_eq!(h("Editor-Version").as_deref(), Some("vscode/1.96.2"));
    assert_eq!(
        h("Editor-Plugin-Version").as_deref(),
        Some("copilot-chat/0.26.7")
    );
    assert_eq!(h("User-Agent").as_deref(), Some("GitHubCopilotChat/0.26.7"));
    assert_eq!(h("X-Github-Api-Version").as_deref(), Some("2025-04-01"));
}

/// 1.x test_copilot_non_utf8_apps_json_falls_back_to_hosts_json, the rest of the order
/// (hosts.yml, then the keyring with a `go-keyring-base64:` value), and the host rule
/// (`github.com` or `github.com:<port>`, first in file order).
#[test]
fn sign_in_sources_in_order() {
    let f = fx("cp-utf8");
    std::fs::write(&f.apps, b"\xff\xfe not utf-8").unwrap();
    std::fs::write(
        &f.hosts,
        json!({"github.com": {"oauth_token": "hosts-token"}}).to_string(),
    )
    .unwrap();
    assert_eq!(
        token_of(&f, &Keys::default()).as_deref(),
        Some("hosts-token")
    );

    let f = fx("cp-order");
    std::fs::write(
        &f.apps,
        r#"{"ghe.example": {"oauth_token": "enterprise"}, "github.com:443": {"oauth_token": "port-token"}, "github.com": {"oauth_token": "plain-token"}}"#,
    )
    .unwrap();
    assert_eq!(
        token_of(&f, &Keys::default()).as_deref(),
        Some("port-token")
    );
    std::fs::write(&f.apps, r#"{"github.com": {"oauth_token": "  "}, "x": 1}"#).unwrap();
    std::fs::write(&f.hosts, "not json").unwrap();
    std::fs::write(
        &f.yml,
        "ghe.example:\n    oauth_token: enterprise\ngithub.com:\n    user: someone\n    oauth_token: \"yml-token\"\n",
    )
    .unwrap();
    let keys = Keys(Some(b"keyring-token".to_vec()), Mutex::default());
    assert_eq!(token_of(&f, &keys).as_deref(), Some("yml-token"));
    assert!(
        keys.1.lock().unwrap().is_empty(),
        "no keyring lookup needed"
    );

    std::fs::remove_file(&f.yml).unwrap();
    let wrapped = format!("go-keyring-base64:{}", "a2V5cmluZy10b2tlbg==");
    let keys = Keys(Some(wrapped.into_bytes()), Mutex::default());
    assert_eq!(token_of(&f, &keys).as_deref(), Some("keyring-token"));
    assert_eq!(
        *keys.1.lock().unwrap(),
        [vec![("service".to_owned(), KEYRING_SERVICE.to_owned())]]
    );
    let keys = Keys(Some(b"  plain-keyring  \n".to_vec()), Mutex::default());
    assert_eq!(token_of(&f, &keys).as_deref(), Some("plain-keyring"));
    // A broken wrapped value is no token.
    let keys = Keys(Some(b"go-keyring-base64:@@@".to_vec()), Mutex::default());
    assert_eq!(token_of(&f, &keys), None);
}

/// Read-only: the sign-in files are never written, the folder gains nothing, nothing
/// but the one GET is sent (a rejected token is reported, not renewed).
#[test]
fn sign_in_files_are_never_written() {
    let f = fx("cp-ro");
    let text = json!({"github.com": {"oauth_token": "editor-token"}}).to_string();
    std::fs::write(&f.apps, &text).unwrap();
    let before = std::fs::read_dir(f.apps.parent().unwrap()).unwrap().count();
    for status in [200, 401, 403, 500] {
        let t = Script::default().on(
            Method::Get,
            USAGE_URL,
            vec![json_reply(status, &usage_body())],
        );
        let _ = fetch(
            &context(&t, &f.dirs, ts(NOW), &[ProviderId::Copilot]),
            &f.home,
        );
        assert_eq!(t.calls().len(), 1, "{status}");
    }
    assert_eq!(std::fs::read_to_string(&f.apps).unwrap(), text);
    assert_eq!(
        std::fs::read_dir(f.apps.parent().unwrap()).unwrap().count(),
        before
    );
}

/// Not signed in anywhere: the 1.x sentence, no request.
#[test]
fn no_sign_in_is_unauthenticated() {
    let f = fx("cp-none");
    let t = Script::default();
    let r = fetch(&context(&t, &f.dirs, ts(NOW), &[]), &f.home);
    assert_eq!(
        (r.status, r.failure_kind, msg_of(&r)),
        (
            Status::Unauthenticated,
            Some(FailureKind::Authentication),
            NOT_LOGGED_IN
        )
    );
    assert!(t.calls().is_empty());
}

fn rate_case(headers: Vec<(&'static str, &'static str)>, status: u16) -> Reading {
    let f = fx("cp-rate");
    std::fs::write(
        &f.apps,
        json!({"github.com": {"oauth_token": "sanitized-copilot-token"}}).to_string(),
    )
    .unwrap();
    let body = br#"{"message": "fixture-tok-leak API rate limit exceeded", "documentation_url": "https://docs.github.com/rest"}"#;
    let t = Script::default().on(
        Method::Get,
        USAGE_URL,
        vec![Answer::Reply(status, headers, body.to_vec())],
    );
    fetch(&context(&t, &f.dirs, ts(NOW), &[]), &f.home)
}

/// 030 item 4: test_copilot_403_with_exhausted_rate_limit_is_rate_limited,
/// ..._with_retry_after_..., ..._without_reset_waits_five_minutes,
/// ..._reset_is_waited_for_at_most_an_hour, test_copilot_plain_403_is_still_a_rejected_token,
/// and a 429.
#[test]
fn rate_limits() {
    let reset = (NOW_S + 600).to_string().leak();
    let r = rate_case(
        vec![("X-RateLimit-Remaining", "0"), ("X-RateLimit-Reset", reset)],
        403,
    );
    assert_eq!(
        (r.status, r.failure_kind, msg_of(&r)),
        (
            Status::RateLimited,
            Some(FailureKind::RateLimited),
            RATE_LIMITED
        )
    );
    assert_eq!(r.retry_at.unwrap().to_iso_z(), "2027-01-15T00:10:00Z");
    let r = rate_case(vec![("Retry-After", "90")], 403);
    assert_eq!(r.retry_at.unwrap().to_iso_z(), "2027-01-15T00:01:30Z");
    let r = rate_case(vec![("X-RateLimit-Remaining", "0")], 403);
    assert_eq!(r.retry_at.unwrap().to_iso_z(), "2027-01-15T00:05:00Z");
    let late = (NOW_S + 3 * 3600).to_string().leak();
    let r = rate_case(
        vec![("X-RateLimit-Remaining", "0"), ("X-RateLimit-Reset", late)],
        403,
    );
    assert_eq!(r.retry_at.unwrap().to_iso_z(), "2027-01-15T01:00:00Z");
    let r = rate_case(vec![], 429);
    assert_eq!(r.status, Status::RateLimited);
    for (headers, status) in [
        (vec![("X-RateLimit-Remaining", "4999")], 403),
        (vec![], 401),
    ] {
        let r = rate_case(headers, status);
        assert_eq!(
            (r.status, r.failure_kind, msg_of(&r)),
            (
                Status::Unauthenticated,
                Some(FailureKind::Authentication),
                TOKEN_EXPIRED
            ),
            "{status}"
        );
    }
    let f = fx("cp-net");
    std::fs::write(
        &f.apps,
        json!({"github.com": {"oauth_token": "t"}}).to_string(),
    )
    .unwrap();
    let t = Script::default().on(
        Method::Get,
        USAGE_URL,
        vec![Answer::Fail(NetError::Transport)],
    );
    let r = fetch(&context(&t, &f.dirs, ts(NOW), &[]), &f.home);
    assert_eq!(
        (r.failure_kind, msg_of(&r)),
        (
            Some(FailureKind::Transient),
            "GitHub Copilot could not be reached."
        )
    );
}

/// 1.x test_provider_classifies_redirect_as_invalid_response (Copilot): a 3xx is never
/// followed and shows the status template. 2.0 gives it no failure kind (037a's class
/// table, build-a's list; 1.x said invalid_response).
#[test]
fn a_redirect_is_never_followed() {
    for status in [301, 302, 307] {
        let r = rate_case(vec![], status);
        assert_eq!(r.status, Status::Error);
        assert_eq!(r.failure_kind, None);
        assert_eq!(
            msg_of(&r),
            format!("Copilot usage request failed ({status}).")
        );
    }
}

/// 1.x test_copilot_auth_source_order_and_mapper (the mapper half) and the other
/// branches: the fallback quotas, token-based billing, unavailable data, failures.
#[test]
fn the_mapper() {
    let now = ts(NOW);
    let r = map(&reply(200, usage_body()), now);
    assert_eq!(r.status, Status::Ok);
    assert_eq!(r.plan.as_deref(), Some("Individual Pro"));
    let got: Vec<_> = r
        .windows
        .iter()
        .map(|w| (w.metric, w.label.as_str().to_owned(), w.used_percent))
        .collect();
    assert_eq!(
        got,
        [(MetricId::Credits, "Credits".to_owned(), Number::Float(25.0))]
    );
    assert_eq!(
        r.windows[0].resets_at.map(Timestamp::to_iso_z).as_deref(),
        Some("2027-02-01T00:00:00Z")
    );
    // remaining / entitlement when there is no percent; zero entitlement is hidden.
    let r = map(
        &reply(
            200,
            json!({"quota_snapshots": {
                "chat": {"entitlement": 200, "remaining": 50},
                "completions": {"entitlement": 0, "remaining": 0},
            }}),
        ),
        now,
    );
    let got: Vec<_> = r
        .windows
        .iter()
        .map(|w| (w.metric, w.used_percent))
        .collect();
    assert_eq!(got, [(MetricId::Chat, Number::Float(75.0))]);
    // The free-plan fallback.
    let r = map(
        &reply(
            200,
            json!({"limited_user_reset_date": "2027-02-01T00:00:00Z",
                   "limited_user_quotas": {"chat": 40, "completions": 1500},
                   "monthly_quotas": {"chat": 50, "completions": 2000}}),
        ),
        now,
    );
    let got: Vec<_> = r
        .windows
        .iter()
        .map(|w| (w.metric, w.used_percent))
        .collect();
    assert_eq!(
        got,
        [
            (MetricId::Chat, Number::Float(20.0)),
            (MetricId::Completions, Number::Float(25.0))
        ]
    );
    // Token-based billing with no quota: ok with no windows; otherwise unavailable.
    let r = map(
        &reply(
            200,
            json!({"token_based_billing": true, "copilot_plan": "business"}),
        ),
        now,
    );
    assert_eq!(
        (r.status, r.plan.as_deref(), r.windows.len()),
        (Status::Ok, Some("Business"), 0)
    );
    let r = map(
        &reply(
            200,
            json!({"quota_snapshots": {"chat": {"unlimited": true}}}),
        ),
        now,
    );
    assert_eq!(
        (r.status, r.failure_kind, msg_of(&r)),
        (
            Status::Error,
            Some(FailureKind::InvalidResponse),
            UNAVAILABLE
        )
    );
    assert_eq!(msg_of(&map(&reply(200, json!([])), now)), CHANGED);
    let r = map(&reply(502, json!({})), now);
    assert_eq!(
        (r.failure_kind, msg_of(&r)),
        (
            Some(FailureKind::Transient),
            "Copilot usage request failed (502)."
        )
    );
}

/// The 037a rule test (hw-contract refuses a Codex `credits` window): Copilot's Credits
/// window is a valid v3 window, and the report built from it validates.
#[test]
fn the_credits_window_is_valid_in_v3() {
    let r = map(&reply(200, usage_body()), ts(NOW));
    let f = fx("cp-v3");
    let report = r.into_report(ProviderId::Copilot, f.home.account);
    let snap = hw_contract::model::Snapshot {
        generated_at: ts(NOW),
        installed: vec![ProviderId::Copilot],
        reports: vec![report],
    };
    let v3 = hw_contract::v3::SnapshotV3::from_model(&snap, "2.0.0").expect("valid in v3");
    let text = String::from_utf8(v3.to_bytes().unwrap()).unwrap();
    assert!(
        text.contains(r#"{"id":"credits","kind":"monthly""#),
        "{text}"
    );
}

/// The small readers: the yaml block scan and the JSON host rule.
#[test]
fn the_readers() {
    assert_eq!(
        yaml_oauth_token("github.com:\r\n  oauth_token: 'quoted'\r\n").map(|s| s.expose().clone()),
        Some("quoted".to_owned())
    );
    assert!(yaml_oauth_token("ghe.example:\n  oauth_token: x\n").is_none());
    assert!(yaml_oauth_token("  oauth_token: indented-without-host\n").is_none());
    assert!(yaml_oauth_token("github.com:\n  oauth_token: \"\"\n").is_none());
    assert!(oauth_token(br#"{"github.com": {"oauth_token": 7}}"#).is_none());
    assert!(oauth_token(b"[]").is_none());
    // Only `github.com` itself or with a port: never another host that starts alike.
    assert_eq!(
        oauth_token(br#"{"github.company": {"oauth_token": "other-host"}, "github.com": {"oauth_token": "ours"}}"#)
            .map(|s| s.expose().clone()),
        Some("ours".to_owned())
    );
    assert!(yaml_oauth_token("github.company:\n  oauth_token: other-host\n").is_none());
    // A repeated key is refused (strict JSON, build-a's list): no token from that file.
    assert!(
        oauth_token(br#"{"github.com": {"oauth_token": "a"}, "github.com": {"oauth_token": "b"}}"#)
            .is_none()
    );
    // The wrapped keyring form, as in the keyring fixture.
    assert_eq!(b64(b"keyring-token"), "a2V5cmluZy10b2tlbg");
}

/// 037c (decision 11): a usage answer the transport refused (over the 1 MiB cap, or not a
/// readable reply) is "Copilot returned unreadable usage data." + `invalid_response`.
#[test]
fn an_unreadable_answer_has_its_own_sentence() {
    for e in [NetError::TooLarge, NetError::Invalid] {
        let f = fx("cp-big");
        std::fs::write(
            &f.apps,
            json!({"github.com": {"oauth_token": "sanitized-copilot-token"}}).to_string(),
        )
        .unwrap();
        let t = Script::default().on(Method::Get, USAGE_URL, vec![Answer::Fail(e)]);
        let r = fetch(&context(&t, &f.dirs, ts(NOW), &[]), &f.home);
        assert_eq!(
            (r.status, r.failure_kind, msg_of(&r)),
            (
                Status::Error,
                Some(FailureKind::InvalidResponse),
                "Copilot returned unreadable usage data."
            )
        );
    }
}
