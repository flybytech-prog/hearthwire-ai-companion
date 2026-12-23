//! Task 035: the v2 goldens (byte-exact), the v3 goldens (schema + values) and the
//! Python float corpus.

use std::fs;
use std::path::{Path, PathBuf};

use hw_contract::fixture::Scenario;
use hw_contract::num::{Number, python_float_repr};
use hw_contract::pyjson::to_python_line;
use hw_contract::v2::SnapshotV2;
use hw_contract::v3::SnapshotV3;
use hw_contract::{JsonValue, parse_json_value};

/// The real number of v2 goldens (the plan says 35; 32 exist, task 035 brief).
const V2_GOLDENS: usize = 32;

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn goldens(dir: &str) -> Vec<(String, Vec<u8>)> {
    let mut out: Vec<(String, Vec<u8>)> = fs::read_dir(repo().join(dir))
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .map(|p| {
            let name = p.file_stem().unwrap().to_str().unwrap().to_owned();
            (name, fs::read(&p).unwrap())
        })
        .collect();
    out.sort();
    out
}

/// Numbers compare by value (`30` == `30.0`): a JSON reader cannot tell them apart, and
/// plan Q8a compares parsed values. Everything else compares exactly.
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

#[test]
fn every_v2_golden_reserializes_byte_equal() {
    let all = goldens("tests/fixtures/golden");
    assert_eq!(all.len(), V2_GOLDENS);
    for (name, bytes) in all {
        let parsed = SnapshotV2::parse(&bytes).unwrap_or_else(|e| panic!("{name}: {e}"));
        let out = parsed.to_bytes().unwrap();
        assert!(
            out == bytes,
            "{name}: re-serialized bytes differ\n got: {}\nwant: {}",
            String::from_utf8_lossy(&out),
            String::from_utf8_lossy(&bytes)
        );
    }
}

/// CPython 3.14 `repr()` of 9666 doubles (random bit patterns, rounded decimals, powers
/// of ten, k/10, k/2, k/3, every power of two, odd multiples of powers of two):
/// tests/fixtures/python_float_repr.txt, generated once.
#[test]
fn float_repr_matches_python_corpus() {
    let text = fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/python_float_repr.txt"),
    )
    .unwrap();
    let mut n = 0;
    for line in text.lines().filter(|l| !l.starts_with('#')) {
        let (bits, want) = line.split_once(' ').unwrap();
        let v = f64::from_bits(u64::from_str_radix(bits, 16).unwrap());
        assert_eq!(python_float_repr(v), want, "bits {bits}");
        // The same through the v2 printer (the formatter, not only the function).
        let line = to_python_line(&Number::Float(v)).unwrap();
        assert_eq!(line, format!("{want}\n").as_bytes(), "bits {bits}: printer");
        n += 1;
    }
    assert_eq!(n, 9666);
}

#[test]
fn every_v3_golden_passes_the_schema_and_round_trips_by_value() {
    let all = goldens("tests/fixtures/golden-v3");
    assert_eq!(all.len(), V2_GOLDENS, "one v3 golden per v2 scenario");
    for (name, bytes) in all {
        let parsed = SnapshotV3::parse(&bytes).unwrap_or_else(|e| panic!("{name}: {e}"));
        let out = parsed.to_bytes().unwrap();
        let (a, b) = (
            parse_json_value(&out).unwrap(),
            parse_json_value(&bytes).unwrap(),
        );
        assert!(
            same_value(&a, &b),
            "{name}: v3 value differs after a round trip"
        );
    }
}

fn get<'a>(v: &'a JsonValue, path: &[&str]) -> &'a JsonValue {
    path.iter().fold(v, |v, k| &v[*k])
}

fn z(v: &JsonValue) -> JsonValue {
    match v.as_str() {
        Some(s) => JsonValue::String(
            s.strip_suffix("+00:00")
                .map_or_else(|| panic!("not a +00:00 time"), |t| format!("{t}Z")),
        ),
        None => v.clone(),
    }
}

/// Every v3 field that has a v2 source agrees with the v2 golden of the same scenario
/// (the mapping table in .claude/work/tasks/035-contract-v3/build.md).
#[test]
fn v3_goldens_agree_with_v2_goldens() {
    let v2: Vec<_> = goldens("tests/fixtures/golden");
    let v3: Vec<_> = goldens("tests/fixtures/golden-v3");
    assert_eq!(
        v2.iter().map(|g| &g.0).collect::<Vec<_>>(),
        v3.iter().map(|g| &g.0).collect::<Vec<_>>()
    );
    for ((name, a), (_, b)) in v2.iter().zip(&v3) {
        let old = parse_json_value(a).unwrap();
        let new = parse_json_value(b).unwrap();
        assert_eq!(new["generated_at"], z(&old["generated_at"]), "{name}");
        let (ops, nps) = (
            old["providers"].as_array().unwrap(),
            new["providers"].as_array().unwrap(),
        );
        assert_eq!(ops.len(), nps.len(), "{name}");
        for (o, n) in ops.iter().zip(nps) {
            for (v3k, v2k) in [
                ("id", "provider_id"),
                ("status", "status"),
                ("failure_kind", "failure_kind"),
                ("message", "error_message"),
                ("plan", "plan"),
                ("available_metrics", "available_metrics"),
            ] {
                assert_eq!(n[v3k], o[v2k], "{name}: {v3k}");
            }
            assert_eq!(n["retry_at"], z(&o["retry_at"]), "{name}");
            assert_eq!(n["fetched_at"], z(&o["last_updated"]), "{name}");
            assert_eq!(
                n["stale"],
                JsonValue::Bool(false),
                "{name}: v2 has no stale"
            );
            for gone in ["icon", "display_name", "color", "catalog"] {
                assert!(n.get(gone).is_none(), "{name}: {gone} is not v3");
            }
            let (ow, nw) = (
                o["windows"].as_array().unwrap(),
                n["windows"].as_array().unwrap(),
            );
            assert_eq!(ow.len(), nw.len(), "{name}");
            for (w2, w3) in ow.iter().zip(nw) {
                assert_eq!(w3["id"], w2["kind"], "{name}");
                assert_eq!(w3["label"], w2["caption"], "{name}");
                assert_eq!(w3["resets_at"], z(&w2["resets_at"]), "{name}");
                let p = w2["used_percent"].as_f64().unwrap().clamp(0.0, 100.0);
                assert_eq!(w3["used_percent"].as_f64(), Some(p), "{name}");
                assert!(w3.get("color").is_none(), "{name}");
            }
            let ob = &o["billing_usage"];
            let nb = &n["billing"];
            match ob["kind"].as_str() {
                None => assert!(nb.is_null(), "{name}"),
                Some("bounded_spend") => {
                    assert_eq!(nb["kind"], "spend");
                    assert_eq!(get(nb, &["used"]).as_f64(), ob["used_amount"].as_f64());
                    assert_eq!(get(nb, &["limit"]).as_f64(), ob["limit_amount"].as_f64());
                    assert_eq!(nb["currency"], ob["currency_code"]);
                    // Spend kinds carry no separate worth (035 decision 3).
                    assert_eq!(nb["value"], JsonValue::Null, "{name}");
                }
                Some("flex_credit_balance") => {
                    // 035 decision 3: a balance in credits; `used` = the remaining credits,
                    // the dollar worth (1.x usd_value) in `value`.
                    assert_eq!(nb["kind"], "balance", "{name}");
                    assert_eq!(nb["used"].as_f64(), ob["remaining_credits"].as_f64());
                    assert_eq!(nb["limit"], JsonValue::Null, "{name}");
                    assert_eq!(nb["currency"], "credits");
                    assert_eq!(nb["decimal_places"], 0, "{name}");
                    let usd = ob["usd_value"]
                        .as_f64()
                        .expect("the Codex goldens have usd_value");
                    assert_eq!(nb["value"]["amount"].as_f64(), Some(usd), "{name}");
                    assert_eq!(nb["value"]["currency"], "USD", "{name}");
                    assert_eq!(nb["value"]["decimal_places"], 2, "{name}");
                    assert_eq!(nb["value"].as_object().map(|o| o.len()), Some(3), "{name}");
                }
                Some(other) => panic!("{name}: no golden has billing kind {other}"),
            }
        }
    }
}

/// hw-contract builds both forms from a synthetic scenario: v2 byte-equal with the
/// golden, v3 value-equal with the v3 golden.
#[test]
fn synthetic_scenarios_build_the_goldens() {
    for name in [
        "claude_ok",
        "codex_ok",
        "claude_rate_limited",
        "devin_unreachable",
    ] {
        let path = repo().join(format!(
            "crates/hearthwire/tests/fixtures/scenarios/synthetic_{name}/scenario.json"
        ));
        let scenario = Scenario::parse(&fs::read(path).unwrap()).unwrap();
        let model = scenario.synthetic.unwrap();
        let v2 = SnapshotV2::from_model(&model).to_bytes().unwrap();
        let want = fs::read(repo().join(format!("tests/fixtures/golden/{name}.json"))).unwrap();
        assert!(
            v2 == want,
            "{name}: v2 bytes differ:\n{}",
            String::from_utf8_lossy(&v2)
        );
        let v3 = SnapshotV3::from_model(&model, "2.0.0")
            .unwrap()
            .to_bytes()
            .unwrap();
        let want = fs::read(repo().join(format!("tests/fixtures/golden-v3/{name}.json"))).unwrap();
        assert!(
            same_value(
                &parse_json_value(&v3).unwrap(),
                &parse_json_value(&want).unwrap()
            ),
            "{name}: v3 value differs:\n{}",
            String::from_utf8_lossy(&v3)
        );
    }
}

#[test]
fn value_comparison_is_not_blind() {
    let a = parse_json_value(br#"{"a":[1,2.0,"x"],"b":null}"#).unwrap();
    let b = parse_json_value(br#"{"b":null,"a":[1.0,2,"x"]}"#).unwrap();
    assert!(same_value(&a, &b));
    for c in [
        br#"{"a":[1,2.5,"x"],"b":null}"#.as_slice(),
        br#"{"a":[1,2,"y"],"b":null}"#,
        br#"{"a":[1,2,"x"],"b":false}"#,
        br#"{"a":[1,2,"x"]}"#,
        br#"{"a":[1,2,"x"],"b":null,"c":1}"#,
    ] {
        assert!(!same_value(&a, &parse_json_value(c).unwrap()));
    }
}

fn synthetic(name: &str) -> hw_contract::model::Snapshot {
    let path = repo().join(format!(
        "crates/hearthwire/tests/fixtures/scenarios/synthetic_{name}/scenario.json"
    ));
    Scenario::parse(&fs::read(path).unwrap())
        .unwrap()
        .synthetic
        .unwrap()
}

/// v3 prints its keys in the plan §2.4 order (hand-written literals).
#[test]
fn v3_prints_keys_in_plan_order() {
    let out = SnapshotV3::from_model(&synthetic("devin_unreachable"), "2.0.0")
        .unwrap()
        .to_bytes()
        .unwrap();
    assert_eq!(
        String::from_utf8(out).unwrap(),
        concat!(
            r#"{"schema_version":3,"helper_version":"2.0.0","generated_at":"2027-01-15T00:00:00Z","#,
            r#""providers":[{"id":"devin","account":{"key":"79f31d50a22d","label":"Default","#,
            r#""source":"default","primary":true},"status":"error","failure_kind":"transient","#,
            r#""message":"Devin could not be reached.","retry_at":null,"fetched_at":null,"#,
            r#""stale":false,"plan":null,"windows":[],"billing":null,"available_metrics":[]}]}"#,
            "\n"
        )
    );
    let out = SnapshotV3::from_model(&synthetic("claude_ok"), "2.0.0")
        .unwrap()
        .to_bytes()
        .unwrap();
    let text = String::from_utf8(out).unwrap();
    for part in [
        r#"{"id":"session","kind":"session","label":"Session · 5h","used_percent":42.0,"resets_at":"2027-01-15T12:00:00.123456Z","scope":null}"#,
        r#"{"id":"sonnet","kind":"scoped","label":"Sonnet","used_percent":55.0,"resets_at":"2027-01-17T15:33:20Z","scope":"Sonnet"}"#,
        r#""billing":{"kind":"spend","used":5.0,"limit":10.0,"currency":"USD","decimal_places":2,"value":null},"available_metrics":["session","weekly","sonnet","fable","extra_usage"]}]}"#,
    ] {
        assert!(text.contains(part), "{part}\nnot in\n{text}");
    }
    let out = SnapshotV3::from_model(&synthetic("codex_ok"), "2.0.0")
        .unwrap()
        .to_bytes()
        .unwrap();
    let text = String::from_utf8(out).unwrap();
    let part = concat!(
        r#""billing":{"kind":"balance","used":820,"limit":null,"currency":"credits","#,
        r#""decimal_places":0,"value":{"amount":32.8,"currency":"USD","decimal_places":2}},"#,
        r#""available_metrics":["session","weekly","spark","spark_weekly","credits"]}]}"#,
    );
    assert!(text.contains(part), "{part}\nnot in\n{text}");
}

/// A Codex balance without 1.x `usd_value` prints `value: null` (no made-up 0.00 worth;
/// review round 3 F1).
#[test]
fn v3_balance_without_usd_value_has_value_null() {
    let mut model = synthetic("codex_ok");
    let b = model.reports[0].billing.as_mut().unwrap();
    assert_eq!(b.kind, hw_contract::model::BillingKind::FlexCreditBalance);
    assert!(b.usd_value.is_some(), "the base must carry a usd_value");
    b.usd_value = None;
    let v3 = SnapshotV3::from_model(&model, "2.0.0").unwrap();
    assert_eq!(v3.providers[0].billing.as_ref().unwrap().value, None);
    let text = String::from_utf8(v3.to_bytes().unwrap()).unwrap();
    let part = r#""billing":{"kind":"balance","used":820,"limit":null,"currency":"credits","decimal_places":0,"value":null}"#;
    assert!(text.contains(part), "{part}\nnot in\n{text}");
    assert!(SnapshotV3::parse(text.as_bytes()).is_ok());
}

/// v3 clamps `used_percent` to 0..=100; v2 prints it as measured (1.x bytes).
#[test]
fn v3_clamps_used_percent_and_v2_does_not() {
    let mut model = synthetic("claude_ok");
    model.reports[0].windows[0].used_percent = hw_contract::num::Number::Float(130.5);
    model.reports[0].windows[1].used_percent = hw_contract::num::Number::Int(-4);
    let v3 = SnapshotV3::from_model(&model, "2.0.0").unwrap();
    let w = &v3.providers[0].windows;
    assert_eq!(w[0].used_percent, hw_contract::num::Number::Float(100.0));
    assert_eq!(w[1].used_percent, hw_contract::num::Number::Int(0));
    let v2 = String::from_utf8(SnapshotV2::from_model(&model).to_bytes().unwrap()).unwrap();
    assert!(v2.contains(r##""used_percent":130.5,"color":"#da4453""##));
    assert!(v2.contains(r##""used_percent":-4,"color":"#3daee9""##));
}

/// The v3 schema check refuses what the rules forbid (each case one change to a golden).
#[test]
fn v3_schema_refuses_rule_breaks() {
    let good = fs::read_to_string(repo().join("tests/fixtures/golden-v3/claude_ok.json")).unwrap();
    assert!(SnapshotV3::parse(good.as_bytes()).is_ok());
    let cases = [
        (
            "\"label\": \"Default\"",
            concat!("\"label\": \"me", "@", "example.com\""),
        ),
        ("\"key\": \"8c7c04805c34\"", "\"key\": \"8c7c04805c3\""),
        ("\"used_percent\": 42.0", "\"used_percent\": 100.5"),
        ("\"scope\": \"Sonnet\"", "\"scope\": \"Opus\""),
        ("\"kind\": \"scoped\"", "\"kind\": \"weekly\""),
        ("\"decimal_places\": 2", "\"decimal_places\": 3"),
        (
            "\"stale\": false",
            "\"stale\": false, \"color\": \"#3daee9\"",
        ),
        ("\"schema_version\": 3", "\"schema_version\": 2"),
        (
            "\"helper_version\": \"2.0.0\"",
            "\"helper_version\": \"dev\"",
        ),
        (
            "\"generated_at\": \"2027-01-15T00:00:00Z\"",
            "\"generated_at\": \"2027-01-15T00:00:00+00:00\"",
        ),
        ("\"source\": \"default\"", "\"source\": \"home\""),
        (
            "\"message\": null",
            "\"message\": \"Claude says: token abc\"",
        ),
        ("\"failure_kind\": null", "\"failure_kind\": \"transient\""),
        ("\"retry_at\": null,", ""),
    ];
    for (from, to) in cases {
        let bad = good.replacen(from, to, 1);
        assert_ne!(bad, good, "{from} not found");
        assert!(SnapshotV3::parse(bad.as_bytes()).is_err(), "accepted: {to}");
    }
    // Stale without fetched_at: two replacements, no duplicate key (review round 1 F1),
    // refused by that rule and no other (tests/rules.rs has one case per rule).
    let bad = good
        .replacen(
            "\"fetched_at\": \"2027-01-15T00:00:00Z\"",
            "\"fetched_at\": null",
            1,
        )
        .replacen("\"stale\": false", "\"stale\": true", 1);
    assert_eq!(bad.matches("\"stale\"").count(), 1);
    assert_eq!(
        SnapshotV3::parse(bad.as_bytes()).map(|_| ()),
        Err(hw_contract::ContractError::Invalid(
            "stale without fetched_at"
        ))
    );
}

/// 035 decision 1: serde_json's `float_roundtrip` feature is on (root Cargo.toml), so
/// every float parses to the nearest double, as Python's `float()` does. Without it some
/// 17-digit floats parse 1 ULP off (035 build.md, float findings).
#[test]
fn serde_json_float_parsing_is_exact() {
    // The case the round-1 canary found, then every repr in the CPython corpus.
    let v = parse_json_value(b"0.00015000000000000001").unwrap();
    let exact: f64 = "0.00015000000000000001".parse().unwrap();
    assert_eq!(v.as_f64().map(f64::to_bits), Some(exact.to_bits()));
    let text = fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/python_float_repr.txt"),
    )
    .unwrap();
    let mut n = 0;
    for line in text.lines().filter(|l| !l.starts_with('#')) {
        let (bits, repr) = line.split_once(' ').unwrap();
        let v = parse_json_value(repr.as_bytes()).unwrap();
        assert_eq!(
            v.as_f64().map(f64::to_bits),
            Some(u64::from_str_radix(bits, 16).unwrap()),
            "bits {bits}"
        );
        n += 1;
    }
    assert_eq!(n, 9666);
}
