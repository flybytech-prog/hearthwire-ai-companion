//! JSON values that keep their key order, and Python's exact spelling of them.
//!
//! 1.x writes and compares its files as `json.dumps(...)` text (compact, a fixed key order,
//! `ensure_ascii` or not), so 2.0 must write the same bytes. `serde_json::Value` sorts its
//! keys here, so this module has its own value (`J`), its reader on serde_json's
//! tokenizer, and a writer.

use std::fmt;

use hw_core::json::check_depth;
use serde::de::{self, DeserializeSeed, Deserializer, MapAccess, SeqAccess, Visitor};

/// A JSON value; objects keep their order.
#[derive(Debug, Clone, PartialEq)]
pub enum J {
    Null,
    Bool(bool),
    Int(i64),
    /// A number written with a fraction or exponent, or an integer outside `i64`.
    Float(f64),
    Str(String),
    Arr(Vec<J>),
    Obj(Vec<(String, J)>),
}

impl J {
    pub fn str(s: impl Into<String>) -> Self {
        Self::Str(s.into())
    }

    pub fn obj<K: Into<String>>(items: impl IntoIterator<Item = (K, J)>) -> Self {
        Self::Obj(items.into_iter().map(|(k, v)| (k.into(), v)).collect())
    }

    /// `None` is `null`.
    pub fn opt(v: Option<J>) -> Self {
        v.unwrap_or(Self::Null)
    }

    pub fn strs<S: Into<String>>(items: impl IntoIterator<Item = S>) -> Self {
        Self::Arr(items.into_iter().map(|s| Self::Str(s.into())).collect())
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::Str(s) => Some(s),
            _ => None,
        }
    }

    /// A JSON integer (1.x `type(value) is int`: never a bool or a float).
    pub fn as_int(&self) -> Option<i64> {
        match self {
            Self::Int(n) => Some(*n),
            _ => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(b) => Some(*b),
            _ => None,
        }
    }

    pub fn as_arr(&self) -> Option<&[J]> {
        match self {
            Self::Arr(a) => Some(a),
            _ => None,
        }
    }

    pub fn as_obj(&self) -> Option<&[(String, J)]> {
        match self {
            Self::Obj(o) => Some(o),
            _ => None,
        }
    }

    /// The member `key` of an object.
    pub fn get(&self, key: &str) -> Option<&J> {
        self.as_obj()?.iter().find(|(k, _)| k == key).map(|x| &x.1)
    }

    /// An object with exactly these keys, in any order.
    pub fn has_exactly(&self, keys: &[&str]) -> bool {
        self.as_obj()
            .is_some_and(|o| o.len() == keys.len() && keys.iter().all(|k| self.get(k).is_some()))
    }

    /// `json.dumps(v, ensure_ascii=False, separators=(",", ":"))`.
    pub fn text(&self) -> String {
        self.write(false, false)
    }

    /// `json.dumps(v, ensure_ascii=True, separators=(",", ":"))`.
    pub fn ascii(&self) -> String {
        self.write(true, false)
    }

    /// `text` with sorted keys (1.x `canonical`).
    pub fn sorted_text(&self) -> String {
        self.write(false, true)
    }

    /// `ascii` with sorted keys.
    pub fn sorted_ascii(&self) -> String {
        self.write(true, true)
    }

    fn write(&self, ascii: bool, sort: bool) -> String {
        let mut out = String::new();
        self.write_to(&mut out, ascii, sort);
        out
    }

    fn write_to(&self, out: &mut String, ascii: bool, sort: bool) {
        match self {
            Self::Null => out.push_str("null"),
            Self::Bool(true) => out.push_str("true"),
            Self::Bool(false) => out.push_str("false"),
            Self::Int(n) => out.push_str(&n.to_string()),
            Self::Float(f) => out.push_str(&hw_contract::num::python_float_repr(*f)),
            Self::Str(s) => write_str(out, s, ascii),
            Self::Arr(a) => {
                out.push('[');
                for (i, v) in a.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    v.write_to(out, ascii, sort);
                }
                out.push(']');
            }
            Self::Obj(o) => {
                let mut items: Vec<&(String, J)> = o.iter().collect();
                if sort {
                    // Python sorts by code point; so does UTF-8's byte order.
                    items.sort_by(|a, b| a.0.cmp(&b.0));
                }
                out.push('{');
                for (i, (k, v)) in items.into_iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    write_str(out, k, ascii);
                    out.push(':');
                    v.write_to(out, ascii, sort);
                }
                out.push('}');
            }
        }
    }
}

fn write_str(out: &mut String, s: &str, ascii: bool) {
    use fmt::Write as _;
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            c if c < ' ' || (ascii && !(' '..='~').contains(&c)) => {
                let mut units = [0u16; 2];
                for u in c.encode_utf16(&mut units) {
                    let _ = write!(out, "\\u{u:04x}");
                }
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

/// What a repeated key does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Repeats {
    /// The document is refused (1.x `strict_loads`, `_no_duplicates`).
    Refuse,
    /// The last value wins, at the first one's place (plain `json.loads`).
    LastWins,
}

struct Seed(Repeats);

impl<'de> DeserializeSeed<'de> for Seed {
    type Value = J;
    fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<J, D::Error> {
        d.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Seed {
    type Value = J;
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a JSON value")
    }
    fn visit_unit<E>(self) -> Result<J, E> {
        Ok(J::Null)
    }
    fn visit_bool<E>(self, v: bool) -> Result<J, E> {
        Ok(J::Bool(v))
    }
    fn visit_i64<E>(self, v: i64) -> Result<J, E> {
        Ok(J::Int(v))
    }
    fn visit_u64<E>(self, v: u64) -> Result<J, E> {
        #[allow(clippy::cast_precision_loss)]
        Ok(i64::try_from(v).map_or(J::Float(v as f64), J::Int))
    }
    fn visit_f64<E: de::Error>(self, v: f64) -> Result<J, E> {
        if v.is_finite() {
            Ok(J::Float(v))
        } else {
            Err(E::custom("non-finite"))
        }
    }
    fn visit_str<E>(self, v: &str) -> Result<J, E> {
        Ok(J::Str(v.to_owned()))
    }
    fn visit_string<E>(self, v: String) -> Result<J, E> {
        Ok(J::Str(v))
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut a: A) -> Result<J, A::Error> {
        let mut out = Vec::new();
        while let Some(v) = a.next_element_seed(Seed(self.0))? {
            out.push(v);
        }
        Ok(J::Arr(out))
    }
    fn visit_map<A: MapAccess<'de>>(self, mut a: A) -> Result<J, A::Error> {
        let mut out: Vec<(String, J)> = Vec::new();
        let mut at: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
        while let Some(k) = a.next_key::<String>()? {
            let v = a.next_value_seed(Seed(self.0))?;
            match at.get(&k) {
                Some(_) if self.0 == Repeats::Refuse => {
                    return Err(de::Error::custom("duplicate key"));
                }
                Some(i) => out[*i].1 = v,
                None => {
                    at.insert(k.clone(), out.len());
                    out.push((k, v));
                }
            }
        }
        Ok(J::Obj(out))
    }
}

/// Parses `bytes` (UTF-8, at most `depth` levels, no NaN or infinity); `None` when it is
/// not such a document.
pub fn parse(bytes: &[u8], depth: usize, repeats: Repeats) -> Option<J> {
    check_depth(bytes, depth).ok()?;
    let mut d = serde_json::Deserializer::from_slice(bytes);
    let v = Seed(repeats).deserialize(&mut d).ok()?;
    d.end().ok()?;
    Some(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_order_is_kept_and_the_spelling_is_pythons() {
        let text =
            r#"{"b":[1,-2,true,null,2.5],"a":{"z":"\u00e9\ud83d\ude00\u007f\u0001\n\"\\/"}}"#;
        let v = parse(text.as_bytes(), 3, Repeats::Refuse).unwrap();
        assert_eq!(
            v.text(),
            "{\"b\":[1,-2,true,null,2.5],\"a\":{\"z\":\"\u{e9}\u{1f600}\u{7f}\\u0001\\n\\\"\\\\/\"}}"
        );
        assert_eq!(
            v.sorted_ascii(),
            r#"{"a":{"z":"\u00e9\ud83d\ude00\u007f\u0001\n\"\\/"},"b":[1,-2,true,null,2.5]}"#
        );
    }

    #[test]
    fn what_is_refused() {
        let p = |t: &str, r| parse(t.as_bytes(), 3, r);
        assert_eq!(p(r#"{"a":1,"a":2}"#, Repeats::Refuse), None);
        assert_eq!(
            p(r#"{"a":1,"b":0,"a":2}"#, Repeats::LastWins)
                .unwrap()
                .text(),
            r#"{"a":2,"b":0}"#
        );
        for bad in [
            "",
            "{",
            "[NaN]",
            "[1e999]",
            "[Infinity]",
            "[1] x",
            "[[[[1]]]]",
            r#"["\ud800"]"#,
            "\u{feff}[]",
            "['a']",
            "[01]",
        ] {
            assert_eq!(p(bad, Repeats::LastWins), None, "{bad}");
        }
        assert_eq!(parse(b"\"\xff\"", 3, Repeats::Refuse), None);
        assert!(p("[[[1]]]", Repeats::Refuse).is_some());
        assert_eq!(
            p("[1.0]", Repeats::Refuse).unwrap().as_arr().unwrap()[0].as_int(),
            None
        );
    }
}
