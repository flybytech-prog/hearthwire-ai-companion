//! UTC timestamps with microsecond precision, in the two printed forms of the contract.
//!
//! - v2 (1.x): Python `datetime.isoformat()` of an aware UTC datetime:
//!   `YYYY-MM-DDTHH:MM:SS[.ffffff]+00:00` (the fraction only when the microseconds are not 0).
//! - v3 (plan §2.4, "ISO-8601 UTC, Z"): `YYYY-MM-DDTHH:MM:SS[.ffffff]Z`, the same rule.
//!
//! Pure arithmetic (no clock, no OS call): the caller passes the time in.

use std::fmt;

use serde::de::{self, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// Seconds from 0001-01-01T00:00:00Z to the Unix epoch (Python's `datetime.min` is year 1).
const MIN_UNIX: i64 = -62_135_596_800;
/// 9999-12-31T23:59:59Z, Python's `datetime.max` (whole seconds).
const MAX_UNIX: i64 = 253_402_300_799;

/// A UTC instant: Unix seconds plus microseconds, within Python's year 1..=9999.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Timestamp {
    secs: i64,
    micros: u32,
}

/// The suffix that marks UTC in a printed time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Zone {
    /// `+00:00` (Python `isoformat`, v2).
    Offset,
    /// `Z` (v3).
    Zulu,
}

// Howard Hinnant's days_from_civil / civil_from_days (public domain algorithms).
fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = i64::from((m + 9) % 12);
    let doy = (153 * mp + 2) / 5 + i64::from(d) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = u32::try_from(doy - (153 * mp + 2) / 5 + 1).unwrap_or(1);
    let m = u32::try_from(if mp < 10 { mp + 3 } else { mp - 9 }).unwrap_or(1);
    (if m <= 2 { y + 1 } else { y }, m, d)
}

fn days_in_month(y: i64, m: u32) -> u32 {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        _ if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 => 29,
        _ => 28,
    }
}

impl Timestamp {
    /// From Unix seconds and microseconds; `None` outside year 1..=9999 or micros >= 10^6.
    pub fn from_unix(secs: i64, micros: u32) -> Option<Self> {
        ((MIN_UNIX..=MAX_UNIX).contains(&secs) && micros < 1_000_000)
            .then_some(Self { secs, micros })
    }

    /// From calendar fields (UTC); `None` for an impossible date or time.
    pub fn from_civil(
        year: i64,
        month: u32,
        day: u32,
        hour: u32,
        minute: u32,
        second: u32,
        micros: u32,
    ) -> Option<Self> {
        if !(1..=9999).contains(&year)
            || !(1..=12).contains(&month)
            || day == 0
            || day > days_in_month(year, month)
            || hour > 23
            || minute > 59
            || second > 59
        {
            return None;
        }
        let secs = days_from_civil(year, month, day) * 86_400
            + i64::from(hour) * 3600
            + i64::from(minute) * 60
            + i64::from(second);
        Self::from_unix(secs, micros)
    }

    /// Unix seconds.
    pub fn unix_seconds(self) -> i64 {
        self.secs
    }

    /// Microseconds within the second.
    pub fn micros(self) -> u32 {
        self.micros
    }

    fn write(self, zone: Zone, f: &mut impl fmt::Write) -> fmt::Result {
        let days = self.secs.div_euclid(86_400);
        let rem = self.secs.rem_euclid(86_400);
        let (y, m, d) = civil_from_days(days);
        write!(
            f,
            "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}",
            rem / 3600,
            rem % 3600 / 60,
            rem % 60
        )?;
        if self.micros != 0 {
            write!(f, ".{:06}", self.micros)?;
        }
        f.write_str(match zone {
            Zone::Offset => "+00:00",
            Zone::Zulu => "Z",
        })
    }

    fn render(self, zone: Zone) -> String {
        let mut s = String::with_capacity(32);
        // Writing into a String cannot fail.
        let _ = self.write(zone, &mut s);
        s
    }

    /// The v2 form, Python `isoformat()`: `2027-01-15T12:00:00.123456+00:00`.
    pub fn to_python_iso(self) -> String {
        self.render(Zone::Offset)
    }

    /// The v3 form: `2027-01-15T12:00:00.123456Z`.
    pub fn to_iso_z(self) -> String {
        self.render(Zone::Zulu)
    }

    /// Parses exactly the form `to_python_iso` prints (strict: a fraction of `000000` is
    /// refused, because Python never prints it).
    pub fn parse_python_iso(text: &str) -> Option<Self> {
        Self::parse(text, Zone::Offset)
    }

    /// Parses exactly the form `to_iso_z` prints.
    pub fn parse_iso_z(text: &str) -> Option<Self> {
        Self::parse(text, Zone::Zulu)
    }

    fn parse(text: &str, zone: Zone) -> Option<Self> {
        let suffix = match zone {
            Zone::Offset => "+00:00",
            Zone::Zulu => "Z",
        };
        let body = text.strip_suffix(suffix)?;
        let b = body.as_bytes();
        let (main, frac) = match b.len() {
            19 => (b, None),
            26 if b[19] == b'.' => (&b[..19], Some(&b[20..])),
            _ => return None,
        };
        let num = |s: &[u8]| -> Option<u32> {
            if s.is_empty() || !s.iter().all(u8::is_ascii_digit) {
                return None;
            }
            s.iter()
                .try_fold(0u32, |acc, &c| Some(acc * 10 + u32::from(c - b'0')))
        };
        if main[4] != b'-'
            || main[7] != b'-'
            || main[10] != b'T'
            || main[13] != b':'
            || main[16] != b':'
        {
            return None;
        }
        let micros = match frac {
            None => 0,
            Some(f) => match num(f)? {
                0 => return None,
                v => v,
            },
        };
        Self::from_civil(
            i64::from(num(&main[0..4])?),
            num(&main[5..7])?,
            num(&main[8..10])?,
            num(&main[11..13])?,
            num(&main[14..16])?,
            num(&main[17..19])?,
            micros,
        )
    }
}

/// A timestamp printed and parsed in the v2 (Python `isoformat`) form.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PyIso(pub Timestamp);

/// A timestamp printed and parsed in the v3 (`Z`) form.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IsoZ(pub Timestamp);

impl Serialize for PyIso {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.0.to_python_iso())
    }
}

impl Serialize for IsoZ {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.0.to_iso_z())
    }
}

struct TimeVisitor(Zone);

impl Visitor<'_> for TimeVisitor {
    type Value = Timestamp;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self.0 {
            Zone::Offset => "a UTC time as YYYY-MM-DDTHH:MM:SS[.ffffff]+00:00",
            Zone::Zulu => "a UTC time as YYYY-MM-DDTHH:MM:SS[.ffffff]Z",
        })
    }

    fn visit_str<E: de::Error>(self, v: &str) -> Result<Timestamp, E> {
        Timestamp::parse(v, self.0)
            .ok_or_else(|| E::invalid_value(de::Unexpected::Other("time"), &self))
    }
}

impl<'de> Deserialize<'de> for PyIso {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        d.deserialize_str(TimeVisitor(Zone::Offset)).map(Self)
    }
}

impl<'de> Deserialize<'de> for IsoZ {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        d.deserialize_str(TimeVisitor(Zone::Zulu)).map(Self)
    }
}

#[cfg(test)]
mod tests {
    use super::Timestamp;

    /// Literals: Python `datetime.fromtimestamp(s, timezone.utc).isoformat()` (independent).
    #[test]
    fn python_iso_literals() {
        let cases: &[(i64, u32, &str)] = &[
            (0, 0, "1970-01-01T00:00:00+00:00"),
            (1_799_971_200, 0, "2027-01-15T00:00:00+00:00"),
            (1_800_014_400, 123_456, "2027-01-15T12:00:00.123456+00:00"),
            (1_800_013_200, 1, "2027-01-15T11:40:00.000001+00:00"),
            (951_782_400, 0, "2000-02-29T00:00:00+00:00"),
            (-62_135_596_800, 0, "0001-01-01T00:00:00+00:00"),
            (253_402_300_799, 999_999, "9999-12-31T23:59:59.999999+00:00"),
            (-1, 0, "1969-12-31T23:59:59+00:00"),
        ];
        for &(secs, micros, text) in cases {
            let t = Timestamp::from_unix(secs, micros).unwrap();
            assert_eq!(t.to_python_iso(), text);
            assert_eq!(Timestamp::parse_python_iso(text), Some(t), "{text}");
            let z = text.replace("+00:00", "Z");
            assert_eq!(t.to_iso_z(), z);
            assert_eq!(Timestamp::parse_iso_z(&z), Some(t));
        }
    }

    #[test]
    fn strict_parsing() {
        for bad in [
            "2027-01-15T00:00:00",
            "2027-01-15T00:00:00Z",
            "2027-01-15T00:00:00.000000+00:00",
            "2027-01-15T00:00:00.123+00:00",
            "2027-01-15 00:00:00+00:00",
            "2027-02-29T00:00:00+00:00",
            "2027-13-01T00:00:00+00:00",
            "2027-01-15T24:00:00+00:00",
            "2027-01-15T00:00:60+00:00",
            "0000-01-01T00:00:00+00:00",
            "2027-01-15T00:00:00+01:00",
            "+027-01-15T00:00:00+00:00",
            "2027-01-15T00:00:00+00:00 ",
        ] {
            assert_eq!(Timestamp::parse_python_iso(bad), None, "{bad}");
        }
        assert_eq!(Timestamp::parse_iso_z("2027-01-15T00:00:00+00:00"), None);
        assert_eq!(Timestamp::from_unix(253_402_300_800, 0), None);
        assert_eq!(Timestamp::from_unix(0, 1_000_000), None);
    }
}
