//! The 1.x print path, byte for byte: `print(json.dumps(payload, ensure_ascii=False,
//! separators=(",", ":")))` (src/hearthwire/cli.py).
//!
//! serde_json's compact formatter already matches Python on everything but floats:
//! - separators `,` and `:` with no spaces;
//! - string escapes: `"` `\\` `\b` `\f` `\n` `\r` `\t`, every other byte below 0x20 as
//!   `\u00xx` in lowercase hex, and nothing else (`ensure_ascii=False`: DEL, U+2028/2029
//!   and all non-ASCII text stay raw UTF-8);
//! - integers in plain decimal.
//!
//! Floats differ (serde_json prints `1e16`, Python `1e+16`), so `write_f64` prints
//! Python's `repr` (num::python_float_repr). Non-finite floats never reach it
//! (num::Number refuses them).

use std::io;

use serde::Serialize;
use serde_json::ser::Formatter;

use crate::num::python_float_repr;

/// serde_json's compact formatter with Python's float `repr`.
#[derive(Clone, Copy, Debug, Default)]
pub struct PythonFormatter;

impl Formatter for PythonFormatter {
    fn write_f64<W: ?Sized + io::Write>(&mut self, writer: &mut W, value: f64) -> io::Result<()> {
        writer.write_all(python_float_repr(value).as_bytes())
    }

    fn write_f32<W: ?Sized + io::Write>(&mut self, writer: &mut W, value: f32) -> io::Result<()> {
        self.write_f64(writer, f64::from(value))
    }
}

/// `json.dumps(value, ensure_ascii=False, separators=(",", ":"))` plus the newline that
/// `print` adds.
pub fn to_python_line<T: Serialize + ?Sized>(value: &T) -> serde_json::Result<Vec<u8>> {
    let mut out = Vec::with_capacity(4096);
    let mut ser = serde_json::Serializer::with_formatter(&mut out, PythonFormatter);
    value.serialize(&mut ser)?;
    out.push(b'\n');
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::to_python_line;
    use crate::num::Number;

    fn line(v: &impl serde::Serialize) -> String {
        String::from_utf8(to_python_line(v).unwrap()).unwrap()
    }

    /// Literal from CPython 3.14: `json.dumps("a\x00\x01\x08\x09\x0a\x0b\x0c\x0d\x1f\x7f
    /// \u2028\u00e9\U0001F600\"\\/", ensure_ascii=False)`.
    #[test]
    fn escapes_match_python() {
        let s = "a\u{0}\u{1}\u{8}\t\n\u{b}\u{c}\r\u{1f}\u{7f}\u{2028}\u{e9}\u{1F600}\"\\/";
        assert_eq!(
            line(&s),
            "\"a\\u0000\\u0001\\b\\t\\n\\u000b\\f\\r\\u001f\u{7f}\u{2028}\u{e9}\u{1F600}\\\"\\\\/\"\n"
        );
        assert_eq!(line(&"Session · 5h"), "\"Session · 5h\"\n");
    }

    #[test]
    fn numbers_and_separators_match_python() {
        let v = (
            Number::Int(30),
            Number::Float(30.0),
            Number::Float(1e16),
            Number::Float(1e-5),
            Number::Int(-7),
            None::<u8>,
            true,
        );
        assert_eq!(line(&v), "[30,30.0,1e+16,1e-05,-7,null,true]\n");
    }
}
