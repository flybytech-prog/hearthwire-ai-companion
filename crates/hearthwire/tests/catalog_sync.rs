//! `hearthwire --catalog` and plasmoid/contents/ui/ProviderCatalog.js describe the same
//! providers (plan §2.4; replaces tests/test_catalog_sync.py, which stays until 046).
//!
//! The JS file's `providers` array literal is read without Node: its bare keys are
//! quoted and the result parsed as JSON (a literal that stops being plain data fails).

use std::path::Path;
use std::process::Command;

use hw_contract::{JsonValue, parse_json_value};

/// The keys the JS entries carry (the catalog's other two are helper-only).
const JS_KEYS: [&str; 6] = [
    "provider_id",
    "display_name",
    "icon",
    "color",
    "default_metric",
    "metrics",
];
const HELPER_ONLY_KEYS: [&str; 2] = ["executable_names", "installation_indicators"];

/// The `var providers = [...]` literal (strings may hold brackets).
fn providers_literal(source: &str) -> &str {
    let marker = "var providers = ";
    let start = source
        .find(marker)
        .expect("var providers in ProviderCatalog.js")
        + marker.len();
    assert_eq!(
        source.as_bytes()[start],
        b'[',
        "providers must be an array literal"
    );
    let (mut depth, mut quote, mut escaped) = (0usize, None::<u8>, false);
    for (i, &c) in source.as_bytes().iter().enumerate().skip(start) {
        if let Some(q) = quote {
            if escaped {
                escaped = false;
            } else if c == b'\\' {
                escaped = true;
            } else if c == q {
                quote = None;
            }
            continue;
        }
        match c {
            b'"' | b'\'' => quote = Some(c),
            b'[' | b'{' => depth += 1,
            b']' | b'}' => {
                depth -= 1;
                if depth == 0 {
                    return &source[start..=i];
                }
            }
            _ => {}
        }
    }
    panic!("unterminated providers array in ProviderCatalog.js");
}

/// Quotes every bare object key (`{ id: ...` -> `{ "id": ...`), outside strings.
fn quote_keys(literal: &str) -> String {
    let b = literal.as_bytes();
    let mut out = String::with_capacity(literal.len() + 256);
    let (mut i, mut quote, mut last) = (0, None::<u8>, b' ');
    while i < b.len() {
        let c = b[i];
        if let Some(q) = quote {
            out.push(char::from(c));
            if c == b'\\' && i + 1 < b.len() {
                out.push(char::from(b[i + 1]));
                i += 2;
                continue;
            }
            if c == q {
                quote = None;
            }
            i += 1;
            continue;
        }
        if (c.is_ascii_alphabetic() || c == b'_') && (last == b'{' || last == b',') {
            let start = i;
            while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
                i += 1;
            }
            let mut j = i;
            while j < b.len() && b[j].is_ascii_whitespace() {
                j += 1;
            }
            assert!(j < b.len() && b[j] == b':', "a bare word that is not a key");
            out.push('"');
            out.push_str(&literal[start..i]);
            out.push('"');
            last = b'"';
            continue;
        }
        if c == b'"' {
            quote = Some(c);
        }
        assert_ne!(c, b'\'', "single-quoted strings are not plain JSON data");
        if !c.is_ascii_whitespace() {
            last = c;
        }
        out.push(char::from(c));
        i += 1;
    }
    out
}

fn js_providers() -> Vec<JsonValue> {
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plasmoid/contents/ui/ProviderCatalog.js");
    let source = std::fs::read_to_string(path).expect("read ProviderCatalog.js");
    let json = quote_keys(providers_literal(&source));
    match parse_json_value(json.as_bytes()).expect("ProviderCatalog.js providers is plain data") {
        JsonValue::Array(a) => a,
        _ => panic!("providers is not an array"),
    }
}

fn helper_catalog() -> Vec<JsonValue> {
    let out = Command::new(env!("CARGO_BIN_EXE_hearthwire"))
        .arg("--catalog")
        .env_clear()
        .output()
        .expect("run hearthwire --catalog");
    assert_eq!(out.status.code(), Some(0));
    let v = parse_json_value(&out.stdout).expect("--catalog prints JSON");
    match &v["catalog"] {
        JsonValue::Array(a) => a.clone(),
        _ => panic!("--catalog has no catalog array"),
    }
}

/// Compares two catalogs field by field; the list of differences (empty when in sync).
fn differences(helper: &[JsonValue], js: &[JsonValue]) -> Vec<String> {
    let mut out = Vec::new();
    if helper.len() != js.len() {
        out.push(format!(
            "{} providers in the helper, {} in the JS",
            helper.len(),
            js.len()
        ));
    }
    for (h, j) in helper.iter().zip(js) {
        let id = h["provider_id"].as_str().unwrap_or("?").to_owned();
        let (Some(hm), Some(jm)) = (h.as_object(), j.as_object()) else {
            out.push(format!("{id}: not an object"));
            continue;
        };
        let mut jkeys: Vec<&str> = jm.keys().map(String::as_str).collect();
        jkeys.sort_unstable();
        let mut want = JS_KEYS.to_vec();
        want.sort_unstable();
        if jkeys != want {
            out.push(format!("{id}: JS keys {jkeys:?}"));
        }
        for key in hm
            .keys()
            .filter(|k| !HELPER_ONLY_KEYS.contains(&k.as_str()))
        {
            if hm.get(key) != jm.get(key) {
                out.push(format!("{id}.{key} differs"));
            }
        }
    }
    out
}

#[test]
fn provider_catalog_js_matches_the_helper() {
    let (helper, js) = (helper_catalog(), js_providers());
    assert_eq!(differences(&helper, &js), Vec::<String>::new());
    assert_eq!(helper.len(), 7);
}

/// The comparison is not blind: a changed colour, a dropped metric, an extra key and a
/// missing provider are each reported.
#[test]
fn the_comparison_catches_each_kind_of_drift() {
    let helper = helper_catalog();
    let js = js_providers();
    let mut a = js.clone();
    a[0]["color"] = JsonValue::String("#000000".into());
    let mut b = js.clone();
    b[1]["metrics"].as_array_mut().unwrap().pop();
    let mut c = js.clone();
    c[2]["extra"] = JsonValue::Bool(true);
    let mut d = js.clone();
    d.pop();
    let mut e = js;
    e[3]["metrics"][0]["short_label"] = JsonValue::String("X".into());
    for (i, bad) in [a, b, c, d, e].iter().enumerate() {
        assert!(
            !differences(&helper, bad).is_empty(),
            "drift {i} not caught"
        );
    }
}

#[test]
fn key_quoting_leaves_strings_alone() {
    let q = quote_keys(r#"[{ a: "x, b: y", b_2: 'no' }]"#.replace("'no'", "\"no\"").as_str());
    assert_eq!(q, r#"[{ "a": "x, b: y", "b_2": "no" }]"#);
}
