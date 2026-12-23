//! JSON numbers as the 1.x helper produced them: a Python `int` or a finite Python `float`.
//!
//! v2 byte compatibility needs the difference: Python prints `30` for an int and `30.0`
//! for a float, and the providers yield both (`min(max(used, 0), 100)` keeps the type).

use std::fmt;

use serde::de::{self, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// A JSON number: an integer or a finite float. NaN and the infinities never exist here
/// (Python would print `NaN`/`Infinity`, which is not JSON; serde_json would print `null`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Number {
    /// A Python `int` (printed without a fraction).
    Int(i64),
    /// A finite Python `float` (v2: printed as Python's `repr`).
    Float(f64),
}

impl Number {
    /// A float, or `None` when it is NaN or infinite.
    pub fn float(value: f64) -> Option<Self> {
        value.is_finite().then_some(Self::Float(value))
    }

    /// The value as an `f64` (for comparisons and colour bands).
    pub fn as_f64(self) -> f64 {
        match self {
            // Precision loss above 2^53 is irrelevant for percentages and amounts.
            #[allow(clippy::cast_precision_loss)]
            Self::Int(v) => v as f64,
            Self::Float(v) => v,
        }
    }

    /// Clamped to 0..=100 (v3 `used_percent`, plan §2.4). The kind (int/float) is kept.
    pub fn clamp_percent(self) -> Self {
        match self {
            Self::Int(v) => Self::Int(v.clamp(0, 100)),
            // `-0.0` becomes `0.0`: `max` would keep the sign.
            Self::Float(v) if v <= 0.0 => Self::Float(0.0),
            Self::Float(v) => Self::Float(v.min(100.0)),
        }
    }
}

impl Serialize for Number {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match *self {
            Self::Int(v) => serializer.serialize_i64(v),
            Self::Float(v) => serializer.serialize_f64(v),
        }
    }
}

struct NumberVisitor;

impl Visitor<'_> for NumberVisitor {
    type Value = Number;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a JSON number")
    }

    fn visit_i64<E: de::Error>(self, v: i64) -> Result<Number, E> {
        Ok(Number::Int(v))
    }

    fn visit_u64<E: de::Error>(self, v: u64) -> Result<Number, E> {
        i64::try_from(v)
            .map(Number::Int)
            .map_err(|_| E::custom("integer out of range"))
    }

    fn visit_f64<E: de::Error>(self, v: f64) -> Result<Number, E> {
        Number::float(v).ok_or_else(|| E::custom("number is not finite"))
    }
}

impl<'de> Deserialize<'de> for Number {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(NumberVisitor)
    }
}

/// Python's `repr(float)` (CPython `float_repr_style = 'short'`), which `json.dumps` uses.
///
/// The digits are the shortest that round-trip (Rust's `{:e}` and CPython's `repr` both
/// pick the shortest, closest digit string). The layout follows CPython's rule: fixed
/// notation when the decimal point position `decpt` is in `-4 < decpt <= 16`, otherwise
/// `d[.ddd]e±XX` with at least two exponent digits. A whole number keeps `.0`.
/// `value` must be finite.
pub fn python_float_repr(value: f64) -> String {
    debug_assert!(value.is_finite());
    let sign = if value.is_sign_negative() { "-" } else { "" };
    if value == 0.0 {
        return format!("{sign}0.0");
    }
    // `{:e}` gives the shortest round-trip digits, but on an exact tie between two
    // round-trip strings it rounds the last digit up (2^-25 -> ...313e-8) where CPython
    // rounds half to even (...312e-08). So take the correctly rounded string of that
    // length (`{:.N$e}`: exact, half to even) when it round-trips too. At a power of two
    // it may not (the gap below is half as wide: 2^-24 -> only ...063e-08 round-trips),
    // and then the shortest string is the only candidate, as in CPython.
    let shortest = format!("{:e}", value.abs());
    let count = shortest
        .split_once('e')
        .map_or(0, |(m, _)| m.bytes().filter(u8::is_ascii_digit).count());
    let rounded = format!("{:.*e}", count.saturating_sub(1), value.abs());
    let sci = if rounded.parse::<f64>() == Ok(value.abs()) {
        rounded
    } else {
        shortest
    };
    let (mantissa, exponent) = sci.split_once('e').unwrap_or((&sci, "0"));
    let exponent: i32 = exponent.parse().unwrap_or(0);
    let digits: String = mantissa.chars().filter(char::is_ascii_digit).collect();
    let decpt = exponent + 1;
    let n = i32::try_from(digits.len()).unwrap_or(i32::MAX);
    if -4 < decpt && decpt <= 16 {
        if decpt <= 0 {
            let zeros = "0".repeat(usize::try_from(-decpt).unwrap_or(0));
            format!("{sign}0.{zeros}{digits}")
        } else if decpt >= n {
            let zeros = "0".repeat(usize::try_from(decpt - n).unwrap_or(0));
            format!("{sign}{digits}{zeros}.0")
        } else {
            let (int, frac) = digits.split_at(usize::try_from(decpt).unwrap_or(0));
            format!("{sign}{int}.{frac}")
        }
    } else {
        let (first, rest) = digits.split_at(1);
        let dot = if rest.is_empty() { "" } else { "." };
        let esign = if exponent < 0 { '-' } else { '+' };
        format!(
            "{sign}{first}{dot}{rest}e{esign}{:02}",
            exponent.unsigned_abs()
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{Number, python_float_repr};

    /// Literals printed by CPython 3.14 `repr()` (independent of this code).
    #[test]
    fn python_repr_edges() {
        let cases: &[(f64, &str)] = &[
            (0.0, "0.0"),
            (-0.0, "-0.0"),
            (0.1, "0.1"),
            (42.0, "42.0"),
            (100.0, "100.0"),
            (30.5, "30.5"),
            (32.8, "32.8"),
            (0.1 + 0.2, "0.30000000000000004"),
            (100.0 / 3.0, "33.333333333333336"),
            (1.0 / 3.0 * 100.0, "33.33333333333333"),
            (1e15, "1000000000000000.0"),
            (9_999_999_999_999_998.0, "9999999999999998.0"),
            (9_007_199_254_740_992.0, "9007199254740992.0"),
            (1e16, "1e+16"),
            (12_345_678_901_234_567.0, "1.2345678901234568e+16"),
            (123_456_789_012_345_680.0, "1.2345678901234568e+17"),
            (1e22, "1e+22"),
            (1e100, "1e+100"),
            (1.797_693_134_862_315_7e308, "1.7976931348623157e+308"),
            (0.0001, "0.0001"),
            (0.000_123_45, "0.00012345"),
            (1e-5, "1e-05"),
            (2.5e-5, "2.5e-05"),
            (1.5e-7, "1.5e-07"),
            (5e-324, "5e-324"),
            (-1.5, "-1.5"),
            (-1e16, "-1e+16"),
            (-2.5e-5, "-2.5e-05"),
            // An exact tie at the shortest length: CPython rounds half to even.
            // 2^-25 = 2.98023223876953125e-08 exactly.
            (-(2f64.powi(-25)), "-2.9802322387695312e-08"),
            (2f64.powi(-25), "2.9802322387695312e-08"),
            // 2^-24 = 5.9604644775390625e-08: the half-even string would not round-trip.
            (2f64.powi(-24), "5.960464477539063e-08"),
        ];
        for &(value, expected) in cases {
            assert_eq!(python_float_repr(value), expected, "{value:e}");
        }
    }

    #[test]
    fn clamp_percent_keeps_the_kind() {
        assert_eq!(Number::Int(130).clamp_percent(), Number::Int(100));
        assert_eq!(Number::Int(-3).clamp_percent(), Number::Int(0));
        assert_eq!(Number::Int(42).clamp_percent(), Number::Int(42));
        assert_eq!(Number::Float(100.5).clamp_percent(), Number::Float(100.0));
        assert_eq!(Number::Float(42.5).clamp_percent(), Number::Float(42.5));
        let zero = Number::Float(-0.0).clamp_percent();
        assert!(matches!(zero, Number::Float(v) if v == 0.0 && v.is_sign_positive()));
        assert_eq!(Number::Float(-7.0).clamp_percent(), Number::Float(0.0));
    }

    #[test]
    fn non_finite_floats_do_not_exist() {
        assert_eq!(Number::float(f64::NAN), None);
        assert_eq!(Number::float(f64::INFINITY), None);
        assert_eq!(Number::float(f64::NEG_INFINITY), None);
        assert_eq!(Number::float(1.5), Some(Number::Float(1.5)));
    }
}
