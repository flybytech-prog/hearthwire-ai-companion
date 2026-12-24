//! Strict JSON for every document Hearthwire did not just write itself (plan §2.1, §2.5).
//!
//! Limits, each checked and tested on its own:
//! 1. size: more than `Limits::max_bytes` bytes is refused before anything is parsed;
//! 2. depth: `check_depth` scans the bytes first, as 1.x `core/jsondepth.py` does
//!    (`[]` and `{}` are depth 1, brackets inside strings do not count), so a deep
//!    document never reaches the parser; the parser's own visitor checks again;
//! 3. NaN, Infinity and numbers out of the f64 range are refused (1.x `json.loads`
//!    accepted `NaN`/`Infinity`; 2.0 refuses them, plan §2.1);
//! 4. duplicate keys are refused (plain `serde_json::Value` keeps the last one silently);
//! 5. the top-level type is checked (`Top::Object` / `Top::Array`);
//! 6. trailing data after the value is refused.

use serde::de::{self, DeserializeSeed, Deserializer, MapAccess, SeqAccess, Visitor};
use serde_json::{Map, Number, Value};
use std::fmt;

/// Size and depth limits of one parse.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    pub max_bytes: usize,
    pub max_depth: usize,
}

impl Limits {
    /// 1 MiB and depth 32: the body cap of hw-net and a depth no provider reply needs.
    pub const DEFAULT: Self = Self {
        max_bytes: 1024 * 1024,
        max_depth: 32,
    };
}

/// The top-level JSON type a caller expects.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Top {
    Object,
    Array,
    Any,
}

/// Why a document was refused. Each has one fixed sentence (`message`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JsonError {
    TooLarge,
    TooDeep,
    Invalid,
    NonFinite,
    DuplicateKey,
    WrongType,
}

pub const MSG_JSON_TOO_LARGE: &str = "the document is too large";
pub const MSG_JSON_TOO_DEEP: &str = "the document is nested too deeply";
pub const MSG_JSON_INVALID: &str = "the document is not valid JSON";
pub const MSG_JSON_NON_FINITE: &str = "the document holds a number out of range";
pub const MSG_JSON_DUPLICATE: &str = "the document repeats a key";
pub const MSG_JSON_WRONG_TYPE: &str = "the document has the wrong shape";

impl JsonError {
    /// The fixed sentence for this error (no document content).
    pub fn message(self) -> &'static str {
        match self {
            Self::TooLarge => MSG_JSON_TOO_LARGE,
            Self::TooDeep => MSG_JSON_TOO_DEEP,
            Self::Invalid => MSG_JSON_INVALID,
            Self::NonFinite => MSG_JSON_NON_FINITE,
            Self::DuplicateKey => MSG_JSON_DUPLICATE,
            Self::WrongType => MSG_JSON_WRONG_TYPE,
        }
    }
}

/// 1.x `check_depth`: `TooDeep` when an array or object opens deeper than `limit`.
/// Linear; looks only at brackets, braces, quotes and backslashes, skips string contents
/// (a backslash escapes the next byte). Malformed text within the limit is left to the
/// parser.
pub fn check_depth(bytes: &[u8], limit: usize) -> Result<(), JsonError> {
    let mut depth: usize = 0;
    let mut in_string = false;
    let mut escaped = false;
    for &b in bytes {
        if in_string {
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == b'"' {
                in_string = false;
            }
            continue;
        }
        match b {
            b'"' => in_string = true,
            b'[' | b'{' => {
                depth += 1;
                if depth > limit {
                    return Err(JsonError::TooDeep);
                }
            }
            b']' | b'}' => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    Ok(())
}

/// The error a visitor raises; mapped back to `JsonError` after the parse.
const E_DEEP: &str = "hw-json: too deep";
const E_DUP: &str = "hw-json: duplicate key";
const E_NONFINITE: &str = "hw-json: non-finite";

struct Seed {
    depth: usize,
    max: usize,
}

impl<'de> DeserializeSeed<'de> for Seed {
    type Value = Value;
    fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<Value, D::Error> {
        d.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Seed {
    type Value = Value;
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a JSON value")
    }
    fn visit_bool<E>(self, v: bool) -> Result<Value, E> {
        Ok(Value::Bool(v))
    }
    fn visit_i64<E>(self, v: i64) -> Result<Value, E> {
        Ok(Value::from(v))
    }
    fn visit_u64<E>(self, v: u64) -> Result<Value, E> {
        Ok(Value::from(v))
    }
    fn visit_f64<E: de::Error>(self, v: f64) -> Result<Value, E> {
        Number::from_f64(v)
            .map(Value::Number)
            .ok_or_else(|| E::custom(E_NONFINITE))
    }
    fn visit_str<E>(self, v: &str) -> Result<Value, E> {
        Ok(Value::String(v.to_owned()))
    }
    fn visit_string<E>(self, v: String) -> Result<Value, E> {
        Ok(Value::String(v))
    }
    fn visit_unit<E>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut a: A) -> Result<Value, A::Error> {
        if self.depth >= self.max {
            return Err(de::Error::custom(E_DEEP));
        }
        let mut v = Vec::new();
        while let Some(x) = a.next_element_seed(Seed {
            depth: self.depth + 1,
            max: self.max,
        })? {
            v.push(x);
        }
        Ok(Value::Array(v))
    }
    fn visit_map<A: MapAccess<'de>>(self, mut a: A) -> Result<Value, A::Error> {
        if self.depth >= self.max {
            return Err(de::Error::custom(E_DEEP));
        }
        let mut m = Map::new();
        while let Some(k) = a.next_key::<String>()? {
            if m.contains_key(&k) {
                return Err(de::Error::custom(E_DUP));
            }
            let v = a.next_value_seed(Seed {
                depth: self.depth + 1,
                max: self.max,
            })?;
            m.insert(k, v);
        }
        Ok(Value::Object(m))
    }
}

fn map_error(e: &serde_json::Error) -> JsonError {
    // Our own markers only; serde's text is never shown to anyone.
    let text = e.to_string();
    if text.starts_with(E_DUP) {
        JsonError::DuplicateKey
    } else if text.starts_with(E_DEEP) || text.contains("recursion limit") {
        JsonError::TooDeep
    } else if text.starts_with(E_NONFINITE) || text.starts_with("number out of range") {
        JsonError::NonFinite
    } else {
        JsonError::Invalid
    }
}

/// Parses `bytes` under `limits` and checks the top-level type.
pub fn parse(bytes: &[u8], limits: Limits, top: Top) -> Result<Value, JsonError> {
    if bytes.len() > limits.max_bytes {
        return Err(JsonError::TooLarge);
    }
    check_depth(bytes, limits.max_depth)?;
    let mut d = serde_json::Deserializer::from_slice(bytes);
    let v = Seed {
        depth: 0,
        max: limits.max_depth,
    }
    .deserialize(&mut d)
    .map_err(|e| map_error(&e))?;
    d.end().map_err(|_| JsonError::Invalid)?;
    let ok = match top {
        Top::Object => v.is_object(),
        Top::Array => v.is_array(),
        Top::Any => true,
    };
    if ok { Ok(v) } else { Err(JsonError::WrongType) }
}

/// `parse` with `Top::Object`, returning the map.
pub fn parse_object(bytes: &[u8], limits: Limits) -> Result<Map<String, Value>, JsonError> {
    match parse(bytes, limits, Top::Object)? {
        Value::Object(m) => Ok(m),
        _ => Err(JsonError::WrongType),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const L: Limits = Limits::DEFAULT;

    fn nest(n: usize) -> String {
        "[".repeat(n) + &"]".repeat(n)
    }

    #[test]
    fn accepts_plain_documents() {
        let v = parse(
            br#"{"a":[1,2.5,{"b":null}],"c":"x","d":true}"#,
            L,
            Top::Object,
        )
        .unwrap();
        assert_eq!(v["c"], "x");
        assert!(parse(b"[1]", L, Top::Array).is_ok());
        assert!(parse(b" 3 ", L, Top::Any).is_ok());
        assert!(parse_object(br#"{"k":1}"#, L).unwrap().contains_key("k"));
    }

    #[test]
    fn size_limit() {
        let small = Limits {
            max_bytes: 8,
            max_depth: 4,
        };
        assert!(parse(b"[1,2,3] ", small, Top::Any).is_ok());
        assert_eq!(
            parse(b"[1,2,3]  ", small, Top::Any),
            Err(JsonError::TooLarge)
        );
        let big = vec![b' '; L.max_bytes + 1];
        assert_eq!(parse(&big, L, Top::Any), Err(JsonError::TooLarge));
    }

    #[test]
    fn depth_is_checked_before_parsing() {
        assert!(parse(nest(L.max_depth).as_bytes(), L, Top::Any).is_ok());
        assert_eq!(
            parse(nest(L.max_depth + 1).as_bytes(), L, Top::Any),
            Err(JsonError::TooDeep)
        );
        // The pre-scan refuses a deep document that is not even valid JSON: proof that it
        // runs before the parser (which would say Invalid).
        let deep_broken = "[".repeat(L.max_depth + 1);
        assert_eq!(
            check_depth(deep_broken.as_bytes(), L.max_depth),
            Err(JsonError::TooDeep)
        );
        assert_eq!(
            parse(deep_broken.as_bytes(), L, Top::Any),
            Err(JsonError::TooDeep)
        );
        // 100000 brackets never reach serde (its stack would be the only other guard).
        assert_eq!(
            parse(nest(100_000).as_bytes(), L, Top::Any),
            Err(JsonError::TooDeep)
        );
    }

    /// The pre-scan runs first: a syntax error before the deep part would make the parser
    /// say Invalid, the scan says TooDeep.
    #[test]
    fn depth_scan_runs_before_the_parser() {
        let doc = format!("[1,,{}]", nest(L.max_depth));
        assert_eq!(parse(doc.as_bytes(), L, Top::Any), Err(JsonError::TooDeep));
        let ok_depth = format!("[1,,{}]", nest(L.max_depth - 1));
        assert_eq!(
            parse(ok_depth.as_bytes(), L, Top::Any),
            Err(JsonError::Invalid)
        );
    }

    /// The parser's own limits, without the pre-scan in front (a second layer).
    #[test]
    fn the_parser_layer_alone() {
        use serde::de::{DeserializeSeed, IntoDeserializer};
        let seed = || Seed { depth: 0, max: 3 };
        let mut d = serde_json::Deserializer::from_slice(b"[[[1]]]");
        assert!(seed().deserialize(&mut d).is_ok());
        for deep in [
            &b"[[[[1]]]]"[..],
            b"{\"a\":{\"b\":{\"c\":{}}}}",
            b"[[[{}]]]",
        ] {
            let mut d = serde_json::Deserializer::from_slice(deep);
            let e = seed().deserialize(&mut d).unwrap_err();
            assert_eq!(map_error(&e), JsonError::TooDeep);
        }
        for x in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let d: serde::de::value::F64Deserializer<serde_json::Error> = x.into_deserializer();
            let e = seed().deserialize(d).unwrap_err();
            assert_eq!(map_error(&e), JsonError::NonFinite);
        }
    }

    /// 1.x jsondepth.py cases: strings and escapes do not count.
    #[test]
    fn depth_scan_skips_strings() {
        assert!(check_depth(br#"["[[[[","\"[[[["]"#, 1).is_ok());
        assert!(check_depth(br#"["\\",[1]]"#, 2).is_ok());
        assert_eq!(check_depth(br#"["\\",[1]]"#, 1), Err(JsonError::TooDeep));
        assert!(check_depth(b"{}", 1).is_ok());
        assert_eq!(check_depth(b"[[]]", 1), Err(JsonError::TooDeep));
        assert!(check_depth(b"[][][]", 1).is_ok());
    }

    #[test]
    fn non_finite_numbers_refused() {
        for s in ["1e400", "-1e400", "[1e999]", r#"{"a":-1e309}"#] {
            assert_eq!(
                parse(s.as_bytes(), L, Top::Any),
                Err(JsonError::NonFinite),
                "{s}"
            );
        }
        // NaN and Infinity are not JSON at all.
        for s in ["NaN", "Infinity", "-Infinity", "[NaN]", r#"{"a":Infinity}"#] {
            assert!(parse(s.as_bytes(), L, Top::Any).is_err(), "{s}");
        }
        // ~400-digit integers (ledger R5 overflow case).
        let huge = "9".repeat(400);
        assert_eq!(
            parse(huge.as_bytes(), L, Top::Any),
            Err(JsonError::NonFinite)
        );
        assert!(parse(b"1e300", L, Top::Any).is_ok());
    }

    #[test]
    fn duplicate_keys_refused() {
        assert_eq!(
            parse(br#"{"a":1,"a":2}"#, L, Top::Any),
            Err(JsonError::DuplicateKey)
        );
        assert_eq!(
            parse(br#"{"x":[{"a":1,"b":0,"a":1}]}"#, L, Top::Any),
            Err(JsonError::DuplicateKey)
        );
        // An escaped spelling of the same key is the same key.
        assert_eq!(
            parse(br#"{"a":1,"\u0061":2}"#, L, Top::Any),
            Err(JsonError::DuplicateKey)
        );
    }

    #[test]
    fn top_level_type_checked() {
        assert_eq!(parse(b"[]", L, Top::Object), Err(JsonError::WrongType));
        assert_eq!(parse(b"{}", L, Top::Array), Err(JsonError::WrongType));
        assert_eq!(parse(b"\"s\"", L, Top::Object), Err(JsonError::WrongType));
        assert_eq!(parse_object(b"null", L), Err(JsonError::WrongType));
    }

    #[test]
    fn trailing_data_and_garbage_refused() {
        for s in ["{} {}", "{", "", "[1,]", "{'a':1}", "\u{feff}{}"] {
            assert_eq!(
                parse(s.as_bytes(), L, Top::Any),
                Err(JsonError::Invalid),
                "{s:?}"
            );
        }
    }

    #[test]
    fn messages_are_fixed() {
        for e in [
            JsonError::TooLarge,
            JsonError::TooDeep,
            JsonError::Invalid,
            JsonError::NonFinite,
            JsonError::DuplicateKey,
            JsonError::WrongType,
        ] {
            assert!(!e.message().is_empty());
        }
    }
}
