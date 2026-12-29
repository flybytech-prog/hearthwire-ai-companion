//! Task 035 fix round 2: one single-change refusal case per v3 schema rule (each asserts
//! the rule's own word, so a case can never pass on another rule or on a serde error),
//! and the v3 -> v2 mapping of the states 1.x did not have, with literal v2 output.

use std::fs;
use std::path::Path;

use hw_contract::catalog::{MetricId, ProviderId};
use hw_contract::model::{Account, AccountKey, AccountSource, Label, Report, Snapshot, Window};
use hw_contract::num::Number;
use hw_contract::time::Timestamp;
use hw_contract::v2::SnapshotV2;
use hw_contract::v3::SnapshotV3;
use hw_contract::vocab::{FailureKind, Message, Status};
use hw_contract::{ContractError, JsonValue, parse_json_value};

fn golden_v3(name: &str) -> JsonValue {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/golden-v3")
        .join(format!("{name}.json"));
    parse_json_value(&fs::read(path).unwrap()).unwrap()
}

fn json(text: &str) -> JsonValue {
    parse_json_value(text.as_bytes()).unwrap()
}

fn p0(v: &mut JsonValue) -> &mut JsonValue {
    &mut v["providers"][0]
}

/// The base must pass the schema; the base with the one change must fail on `rule`.
fn refused(base: &JsonValue, rule: &'static str, change: impl FnOnce(&mut JsonValue)) {
    assert_eq!(
        SnapshotV3::parse(base.to_string().as_bytes()).map(|_| ()),
        Ok(()),
        "{rule}: the base is not valid"
    );
    let mut bad = base.clone();
    change(&mut bad);
    assert_ne!(&bad, base, "{rule}: the change changed nothing");
    assert_eq!(
        SnapshotV3::parse(bad.to_string().as_bytes()).map(|_| ()),
        Err(ContractError::Invalid(rule)),
        "{rule}"
    );
}

/// A `not_installed` report with nothing else: devin_unreachable with that status.
fn not_installed_base() -> JsonValue {
    let mut v = golden_v3("devin_unreachable");
    p0(&mut v)["status"] = json("\"not_installed\"");
    v
}

#[test]
fn v3_rule_helper_version() {
    refused(&golden_v3("claude_ok"), "helper_version", |v| {
        v["helper_version"] = json("\"2.0\"");
    });
}

#[test]
fn v3_rule_account_listed_twice() {
    refused(&golden_v3("claude_ok"), "account listed twice", |v| {
        let copy = v["providers"][0].clone();
        v["providers"].as_array_mut().unwrap().push(copy);
    });
}

#[test]
fn v3_rule_two_primary_accounts() {
    refused(&golden_v3("claude_ok"), "two primary accounts", |v| {
        let mut copy = v["providers"][0].clone();
        copy["account"]["key"] = json("\"0123456789ab\"");
        v["providers"].as_array_mut().unwrap().push(copy);
    });
}

#[test]
fn v3_rule_ok_has_no_failure_kind() {
    refused(&golden_v3("claude_ok"), "ok with a failure", |v| {
        p0(v)["failure_kind"] = json("\"transient\"");
    });
}

#[test]
fn v3_rule_ok_has_no_message() {
    refused(&golden_v3("claude_ok"), "ok with a failure", |v| {
        p0(v)["message"] = json("\"Claude could not be reached.\"");
    });
}

#[test]
fn v3_rule_rate_limited_needs_kind_rate_limited() {
    refused(
        &golden_v3("claude_rate_limited"),
        "rate_limited failure_kind",
        |v| p0(v)["failure_kind"] = json("\"transient\""),
    );
}

#[test]
fn v3_rule_not_installed_has_no_windows() {
    refused(&not_installed_base(), "not_installed with numbers", |v| {
        p0(v)["windows"] = json(
            r#"[{"id":"daily","kind":"daily","label":"Daily","used_percent":1,"resets_at":null,"scope":null}]"#,
        );
    });
}

#[test]
fn v3_rule_not_installed_has_no_billing() {
    refused(&not_installed_base(), "not_installed with numbers", |v| {
        p0(v)["billing"] = json(
            r#"{"kind":"spend","used":1,"limit":null,"currency":"USD","decimal_places":2,"value":null}"#,
        );
    });
}

#[test]
fn v3_rule_not_installed_has_no_fetched_at() {
    refused(&not_installed_base(), "not_installed with numbers", |v| {
        p0(v)["fetched_at"] = json("\"2027-01-15T00:00:00Z\"");
    });
}

#[test]
fn v3_rule_not_installed_is_never_stale() {
    // Also has no fetched_at; the not_installed rule is checked first.
    refused(&not_installed_base(), "not_installed with numbers", |v| {
        p0(v)["stale"] = json("true");
    });
}

#[test]
fn v3_rule_stale_needs_fetched_at() {
    refused(
        &golden_v3("devin_unreachable"),
        "stale without fetched_at",
        |v| p0(v)["stale"] = json("true"),
    );
}

#[test]
fn v3_rule_window_id_is_a_window_metric() {
    // extra_usage is billing-only. With kind monthly the window would pass every later
    // rule (claude has extra_usage, available_metrics already lists it).
    refused(&golden_v3("claude_ok"), "window metric", |v| {
        p0(v)["windows"].as_array_mut().unwrap().push(json(
            r#"{"id":"extra_usage","kind":"monthly","label":"Extra","used_percent":1,"resets_at":null,"scope":null}"#,
        ));
    });
}

#[test]
fn v3_rule_window_metric_belongs_to_the_provider() {
    // Codex's spark window on claude, with spark's own kind and scope.
    refused(&golden_v3("claude_ok"), "window id/kind/scope", |v| {
        let w = &mut p0(v)["windows"][2];
        w["id"] = json("\"spark\"");
        w["scope"] = json("\"Spark\"");
    });
}

#[test]
fn v3_rule_window_kind_is_the_metric_kind() {
    refused(&golden_v3("claude_ok"), "window id/kind/scope", |v| {
        p0(v)["windows"][2]["kind"] = json("\"weekly\"");
    });
}

#[test]
fn v3_rule_window_scope_is_the_metric_scope() {
    refused(&golden_v3("claude_ok"), "window id/kind/scope", |v| {
        p0(v)["windows"][2]["scope"] = json("\"Opus\"");
    });
}

/// 037 decision 6: a Codex `credits` window is refused. The window has the metric's own
/// kind (monthly) and scope, and `available_metrics` stays right (credits is already the
/// billing metric, listed last), so only this rule can refuse it. The same window on
/// Copilot (its premium requests) is fine.
#[test]
fn v3_rule_codex_has_no_credits_window() {
    let window = r#"{"id":"credits","kind":"monthly","label":"Credits","used_percent":5,"resets_at":null,"scope":null}"#;
    refused(&golden_v3("codex_ok"), "codex credits window", |v| {
        p0(v)["windows"].as_array_mut().unwrap().push(json(window));
    });
    let mut copilot = golden_v3("codex_ok");
    let c = p0(&mut copilot);
    c["id"] = json("\"copilot\"");
    c["plan"] = json("null");
    c["windows"] = json(&format!("[{window}]"));
    c["billing"] = json("null");
    c["available_metrics"] = json(r#"["credits"]"#);
    assert_eq!(
        SnapshotV3::parse(copilot.to_string().as_bytes()).map(|_| ()),
        Ok(())
    );
}

#[test]
fn v3_rule_used_percent_at_most_100() {
    refused(&golden_v3("claude_ok"), "used_percent", |v| {
        p0(v)["windows"][0]["used_percent"] = json("100.5");
    });
}

#[test]
fn v3_rule_used_percent_at_least_0() {
    refused(&golden_v3("claude_ok"), "used_percent", |v| {
        p0(v)["windows"][0]["used_percent"] = json("-0.5");
    });
}

#[test]
fn v3_rule_billing_metric_belongs_to_the_provider() {
    // A consistent credits balance (credits metric) on claude, which has no credits metric.
    refused(&golden_v3("claude_ok"), "billing metric", |v| {
        p0(v)["billing"] = json(
            r#"{"kind":"balance","used":5,"limit":null,"currency":"credits","decimal_places":0,"value":null}"#,
        );
    });
}

#[test]
fn v3_rule_billing_decimal_places_are_the_currency_minor_units() {
    refused(&golden_v3("claude_ok"), "billing decimal_places", |v| {
        p0(v)["billing"]["decimal_places"] = json("3");
    });
}

/// 035 decision 3: currency "credits" only with kind balance (there is no credits kind).
#[test]
fn v3_rule_currency_credits_only_as_balance() {
    refused(&golden_v3("codex_ok"), "credits only as balance", |v| {
        p0(v)["billing"]["kind"] = json("\"spend\"");
    });
}

/// The other direction is allowed: a balance may be money (here USD on claude).
#[test]
fn v3_a_balance_may_be_money() {
    let mut v = golden_v3("claude_ok");
    p0(&mut v)["billing"]["kind"] = json("\"balance\"");
    assert_eq!(
        SnapshotV3::parse(v.to_string().as_bytes()).map(|_| ()),
        Ok(())
    );
}

/// Plan §2.4 (rev 2026-12-23): `value` is the money worth of a balance, so a spend
/// billing always has `value: null` (review round 3 R1).
#[test]
fn v3_rule_value_only_with_balance() {
    refused(&golden_v3("claude_ok"), "value only with balance", |v| {
        p0(v)["billing"]["value"] = json(r#"{"amount":5.0,"currency":"USD","decimal_places":2}"#);
    });
}

#[test]
fn v3_rule_value_currency_is_iso_4217() {
    refused(&golden_v3("codex_ok"), "value currency", |v| {
        p0(v)["billing"]["value"]["currency"] = json("\"usd\"");
    });
}

#[test]
fn v3_rule_value_currency_is_never_credits() {
    // decimal_places 0 is right for credits, so only the currency rule can refuse it.
    refused(&golden_v3("codex_ok"), "value currency", |v| {
        let w = &mut p0(v)["billing"]["value"];
        w["currency"] = json("\"credits\"");
        w["decimal_places"] = json("0");
    });
}

#[test]
fn v3_rule_value_decimal_places_are_the_currency_minor_units() {
    refused(&golden_v3("codex_ok"), "value decimal_places", |v| {
        p0(v)["billing"]["value"]["decimal_places"] = json("0");
    });
}

/// The removed `credits` kind, a missing `value` key and an unknown `value` key are
/// refused by the types (strict parse).
#[test]
fn v3_billing_shape_is_strict() {
    let base = golden_v3("codex_ok");
    assert!(SnapshotV3::parse(base.to_string().as_bytes()).is_ok());
    let changes: [fn(&mut JsonValue); 3] = [
        |v| p0(v)["billing"]["kind"] = json("\"credits\""),
        |v| {
            p0(v)["billing"].as_object_mut().unwrap().remove("value");
        },
        |v| p0(v)["billing"]["value"]["note"] = json("\"x\""),
    ];
    for (i, change) in changes.into_iter().enumerate() {
        let mut bad = base.clone();
        change(&mut bad);
        assert_ne!(bad, base, "case {i}");
        assert_eq!(
            SnapshotV3::parse(bad.to_string().as_bytes()).map(|_| ()),
            Err(ContractError::BadJson),
            "case {i}"
        );
    }
}

#[test]
fn v3_rule_available_metrics_lists_every_metric() {
    refused(&golden_v3("claude_ok"), "available_metrics", |v| {
        p0(v)["available_metrics"].as_array_mut().unwrap().pop();
    });
}

#[test]
fn v3_rule_available_metrics_in_window_then_billing_order() {
    refused(&golden_v3("claude_ok"), "available_metrics", |v| {
        p0(v)["available_metrics"]
            .as_array_mut()
            .unwrap()
            .swap(0, 1);
    });
}

// ---- v3 -> v2: the states 1.x did not have (user decision 4 pending: pins the current
// mapping; update with the user's answer).

fn ts(hour: u32) -> Timestamp {
    Timestamp::from_civil(2027, 1, 15, hour, 0, 0, 0).unwrap()
}

fn account(home: &str) -> Account {
    Account {
        key: AccountKey::from_canonical_home(home.as_bytes()).unwrap(),
        label: Label::new("Default").unwrap(),
        source: AccountSource::Default,
        primary: true,
    }
}

fn report(provider: ProviderId, home: &str, status: Status) -> Report {
    Report {
        provider,
        account: account(home),
        plan: None,
        status,
        failure_kind: None,
        message: None,
        retry_at: None,
        fetched_at: None,
        stale: false,
        windows: Vec::new(),
        billing: None,
    }
}

fn new_states_model() -> Snapshot {
    // claude paused: read-only default, a lapsed sign-in, the last good numbers kept.
    let mut claude = report(ProviderId::Claude, "/hw-golden/.claude", Status::Paused);
    claude.failure_kind = Some(FailureKind::Authentication);
    claude.message =
        Some(Message::fixed("Re-login for live usage. Run `claude` and sign in again.").unwrap());
    claude.fetched_at = Some(ts(1));
    claude.stale = true;
    claude.windows.push(Window {
        metric: MetricId::Session,
        label: Label::new("Session · 5h").unwrap(),
        used_percent: Number::Float(42.0),
        resets_at: None,
    });
    let codex = report(ProviderId::Codex, "/hw-golden/.codex", Status::NotInstalled);
    let mut devin = report(
        ProviderId::Devin,
        "/hw-golden/.devin",
        Status::Unauthenticated,
    );
    devin.failure_kind = Some(FailureKind::NotShared);
    devin.message = Some(Message::fixed("Devin session expired. Run `devin auth login`.").unwrap());
    Snapshot {
        generated_at: ts(2),
        // Given out of catalog order on purpose: v2 prints catalog order.
        installed: vec![ProviderId::Devin, ProviderId::Claude],
        reports: vec![claude, codex, devin],
    }
}

/// paused -> unauthenticated (message kept), not_installed -> not listed, not_shared ->
/// authentication; installed ids in catalog order. The tail after `catalog` is literal.
#[test]
fn v2_maps_paused_not_installed_and_not_shared() {
    let out = String::from_utf8(
        SnapshotV2::from_model(&new_states_model())
            .to_bytes()
            .unwrap(),
    )
    .unwrap();
    let tail = concat!(
        r#"],"installed_provider_ids":["claude","devin"],"providers":["#,
        r#"{"provider_id":"claude","display_name":"Claude Code","icon":"provider-claude.svg","#,
        r#""plan":null,"status":"unauthenticated","failure_kind":"authentication","#,
        r#""error_message":"Re-login for live usage. Run `claude` and sign in again.","#,
        r#""retry_at":null,"last_updated":"2027-01-15T01:00:00+00:00","#,
        r#""available_metrics":["session"],"billing_usage":null,"windows":["#,
        r##"{"caption":"Session · 5h","kind":"session","used_percent":42.0,"color":"#3daee9","resets_at":null}]},"##,
        r#"{"provider_id":"devin","display_name":"Devin","icon":"provider-devin.svg","#,
        r#""plan":null,"status":"unauthenticated","failure_kind":"authentication","#,
        r#""error_message":"Devin session expired. Run `devin auth login`.","#,
        r#""retry_at":null,"last_updated":null,"available_metrics":[],"billing_usage":null,"#,
        r#""windows":[]}]}"#,
        "\n"
    );
    assert!(
        out.starts_with(
            r#"{"schema_version":2,"generated_at":"2027-01-15T02:00:00+00:00","catalog":["#
        ),
        "{out}"
    );
    assert!(out.ends_with(tail), "v2 tail differs:\n{out}");
    // The catalog in between is the 1.x catalog (byte-checked elsewhere): the whole
    // output is that catalog snapshot with these providers.
    let catalog =
        String::from_utf8(hw_contract::catalog_snapshot(ts(2)).to_bytes().unwrap()).unwrap();
    let head = catalog
        .strip_suffix("],\"installed_provider_ids\":[],\"providers\":[]}\n")
        .unwrap();
    assert_eq!(format!("{head}{tail}"), out);
    // And the v2 output passes the strict v2 check.
    assert!(SnapshotV2::parse(out.as_bytes()).is_ok());
}

/// v2 `validate`: installed ids must be in catalog order, each once.
#[test]
fn v2_refuses_installed_ids_out_of_catalog_order() {
    let good = String::from_utf8(
        SnapshotV2::from_model(&new_states_model())
            .to_bytes()
            .unwrap(),
    )
    .unwrap();
    assert!(SnapshotV2::parse(good.as_bytes()).is_ok());
    for to in [
        r#""installed_provider_ids":["devin","claude"]"#,
        r#""installed_provider_ids":["claude","claude","devin"]"#,
    ] {
        let bad = good.replacen(r#""installed_provider_ids":["claude","devin"]"#, to, 1);
        assert_ne!(bad, good);
        assert_eq!(
            SnapshotV2::parse(bad.as_bytes()).map(|_| ()),
            Err(ContractError::Invalid("installed_provider_ids")),
            "{to}"
        );
    }
}

/// The v3 form of the same model keeps all three reports and the new words.
#[test]
fn v3_keeps_the_new_states() {
    let v3 = SnapshotV3::from_model(&new_states_model(), "2.0.0").unwrap();
    let v = parse_json_value(&v3.to_bytes().unwrap()).unwrap();
    let ps = v["providers"].as_array().unwrap();
    assert_eq!(ps.len(), 3);
    assert_eq!(ps[0]["status"], "paused");
    assert_eq!(ps[0]["stale"], true);
    assert_eq!(ps[1]["status"], "not_installed");
    assert_eq!(ps[2]["failure_kind"], "not_shared");
}
