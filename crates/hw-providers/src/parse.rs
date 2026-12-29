//! 1.x `core/parsing.py`: the lenient readers of provider values, and time arithmetic.
//!
//! Every reader returns `None` for anything it does not understand (untrusted values skip
//! the field, never the record; plan §7). Times are `hw_contract::time::Timestamp`
//! (UTC, microseconds, years 1..=9999, as Python's `datetime`).

use std::borrow::Cow;

use hw_contract::time::Timestamp;
use serde_json::{Map, Value};

/// 1.x `MAX_RETRY_DELAY`: a provider's wait is honoured for at most an hour.
pub const MAX_RETRY_DELAY_US: i64 = 3600 * 1_000_000;
/// 1.x `DEFAULT_RETRY_DELAY`.
pub const DEFAULT_RETRY_DELAY_US: i64 = 5 * 60 * 1_000_000;

/// Microseconds since the Unix epoch.
pub fn micros(t: Timestamp) -> i64 {
    t.unix_seconds() * 1_000_000 + i64::from(t.micros())
}

/// The instant `us` microseconds after the epoch, inside year 1..=9999.
pub fn from_micros(us: i64) -> Option<Timestamp> {
    let secs = us.div_euclid(1_000_000);
    let rest = u32::try_from(us.rem_euclid(1_000_000)).ok()?;
    Timestamp::from_unix(secs, rest)
}

/// `t` plus `us` microseconds (saturating at the representable range: `None` outside).
pub fn add_micros(t: Timestamp, us: i64) -> Option<Timestamp> {
    from_micros(micros(t).checked_add(us)?)
}

/// Python `timedelta(seconds=f)` in microseconds (round half to even), `None` when not
/// finite or out of range.
pub fn seconds_to_micros(f: f64) -> Option<i64> {
    let us = (f * 1e6).round_ties_even();
    // i64 range in f64 (2^63): anything at or past it is out of range.
    (us.is_finite() && us.abs() < 9.2e18).then(|| {
        #[allow(clippy::cast_possible_truncation)]
        let v = us as i64;
        v
    })
}

/// 1.x `number`: a JSON number or a numeric string (stripped), finite; never a bool.
pub fn number(v: &Value) -> Option<f64> {
    let f = match v {
        Value::Number(n) => n.as_f64()?,
        Value::String(s) => number_text(s)?,
        _ => return None,
    };
    f.is_finite().then_some(f)
}

/// Python `float(text.strip())` for a header or string value.
pub fn number_text(s: &str) -> Option<f64> {
    let t = s.trim();
    if t.is_empty() || t.contains('_') {
        return None;
    }
    let f: f64 = t.parse().ok()?;
    f.is_finite().then_some(f)
}

/// 1.x `non_empty`: a string with something other than white space, stripped.
pub fn non_empty(v: Option<&Value>) -> Option<&str> {
    let s = v?.as_str()?.trim();
    (!s.is_empty()).then_some(s)
}

/// 1.x `title_case_identifier`: `_` as a space, words split on white space, each with an
/// upper-case first letter and the rest lower case.
pub fn title_case(text: &str) -> String {
    text.replace('_', " ")
        .split_whitespace()
        .map(|w| {
            let mut c = w.chars();
            c.next().map_or_else(String::new, |f| {
                f.to_uppercase()
                    .chain(c.flat_map(char::to_lowercase))
                    .collect()
            })
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// 1.x `cents_to_dollars`: `floor(cents + 0.5) / 100`.
pub fn cents_to_dollars(cents: f64) -> f64 {
    (cents + 0.5).floor() / 100.0
}

/// Python `datetime.fromtimestamp(seconds, timezone.utc)` (microseconds rounded half to
/// even, as CPython).
pub fn from_unix_f64(seconds: f64) -> Option<Timestamp> {
    if !seconds.is_finite() || seconds.abs() > 1e12 {
        return None;
    }
    let whole = seconds.trunc();
    let mut us = ((seconds - whole) * 1e6).round_ties_even();
    #[allow(clippy::cast_possible_truncation)]
    let mut secs = whole as i64;
    if us >= 1e6 {
        secs += 1;
        us -= 1e6;
    } else if us < 0.0 {
        secs -= 1;
        us += 1e6;
    }
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    Timestamp::from_unix(secs, us as u32)
}

fn digits(s: &str, n: usize) -> Option<u32> {
    (s.len() == n && s.bytes().all(|b| b.is_ascii_digit()))
        .then(|| s.parse().ok())
        .flatten()
}

/// Python 3.11+ `datetime.fromisoformat` for the forms providers send: `YYYY-MM-DD`
/// then `T` and `HH[:MM[:SS[.fraction]]]`, then the offset `±HH:MM` (always present after
/// 1.x's normalisation). A fraction of any length is truncated to microseconds.
fn from_iso_with_offset(s: &str) -> Option<Timestamp> {
    if s.len() < 6 {
        return None;
    }
    let (main, off) = s.split_at(s.len() - 6);
    let sign = match off.as_bytes()[0] {
        b'+' => 1,
        b'-' => -1,
        _ => return None,
    };
    if off.as_bytes()[3] != b':' {
        return None;
    }
    let oh = i64::from(digits(&off[1..3], 2)?);
    let om = i64::from(digits(&off[4..6], 2)?);
    if oh > 23 || om > 59 {
        return None;
    }
    let (date, time) = main.split_once('T')?;
    let mut d = date.split('-');
    let (y, mo, da) = (d.next()?, d.next()?, d.next()?);
    if d.next().is_some() {
        return None;
    }
    let (y, mo, da) = (digits(y, 4)?, digits(mo, 2)?, digits(da, 2)?);
    let (hms, frac) = match time.split_once(['.', ',']) {
        Some((a, f)) => (a, Some(f)),
        None => (time, None),
    };
    let mut t = hms.split(':');
    let h = digits(t.next()?, 2)?;
    let mi = t.next().map_or(Some(0), |x| digits(x, 2))?;
    let se = t.next().map_or(Some(0), |x| digits(x, 2))?;
    if t.next().is_some() || (frac.is_some() && hms.matches(':').count() != 2) {
        return None;
    }
    let us = match frac {
        None => 0,
        Some(f) if !f.is_empty() && f.bytes().all(|b| b.is_ascii_digit()) => {
            let mut six: String = f.chars().take(6).collect();
            while six.len() < 6 {
                six.push('0');
            }
            six.parse().ok()?
        }
        Some(_) => return None,
    };
    let base = Timestamp::from_civil(i64::from(y), mo, da, h, mi, se, us)?;
    add_micros(base, -sign * (oh * 3600 + om * 60) * 1_000_000)
}

fn ends_with_offset(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() >= 6 && {
        let t = &b[b.len() - 6..];
        matches!(t[0], b'+' | b'-')
            && t[1].is_ascii_digit()
            && t[2].is_ascii_digit()
            && t[3] == b':'
            && t[4].is_ascii_digit()
            && t[5].is_ascii_digit()
    }
}

/// 1.x `provider_datetime`: epoch seconds or milliseconds (a number or numeric string;
/// above 10^10 it is milliseconds), or an ISO text (` UTC` and `Z` mean UTC, a space may
/// stand for `T`, no offset means UTC). A bare date (`2027-02-01`, Copilot's
/// `quota_reset_date`) is midnight UTC, as 1.x read it (Python's `fromisoformat` takes
/// the `+00:00` it appends as the time).
pub fn provider_datetime(v: &Value) -> Option<Timestamp> {
    if let Some(n) = number(v) {
        let secs = if n > 10_000_000_000.0 { n / 1000.0 } else { n };
        return from_unix_f64(secs);
    }
    let s = v.as_str()?.trim();
    if s.is_empty() {
        return None;
    }
    let mut t = s.to_owned();
    if let Some(head) = t.strip_suffix(" UTC") {
        t = format!("{head}Z");
    }
    let b = t.as_bytes();
    if b.len() > 10
        && b[..4].iter().all(u8::is_ascii_digit)
        && b[4] == b'-'
        && b[5..7].iter().all(u8::is_ascii_digit)
        && b[7] == b'-'
        && b[8..10].iter().all(u8::is_ascii_digit)
        && b[10] == b' '
    {
        t.replace_range(10..11, "T");
    }
    if let Some(head) = t.strip_suffix('Z') {
        t = format!("{head}+00:00");
    }
    if t.len() == 10 && !t.contains(['T', ' ']) {
        t.push_str("T00:00:00");
    }
    if !ends_with_offset(&t) {
        t.push_str("+00:00");
    }
    from_iso_with_offset(&t)
}

fn month(name: &str) -> Option<u32> {
    const M: [&str; 12] = [
        "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
    ];
    let lower = name.to_ascii_lowercase();
    let key = lower.get(..3)?;
    M.iter()
        .position(|m| *m == key)
        .and_then(|i| u32::try_from(i + 1).ok())
}

/// Python `email.utils.parsedate_to_datetime` for the RFC 2822 / HTTP-date forms
/// (`Wed, 21 Oct 2015 07:28:00 GMT`, a numeric zone, no zone = UTC). `None` otherwise.
pub fn http_date(text: &str) -> Option<Timestamp> {
    let mut parts: Vec<&str> = text.split_whitespace().collect();
    if parts.first().is_some_and(|p| p.ends_with(',')) {
        parts.remove(0);
    }
    if parts.len() < 4 || parts.len() > 5 {
        return None;
    }
    let day: u32 = parts[0].parse().ok()?;
    let mon = month(parts[1])?;
    let mut year: i64 = parts[2].parse().ok()?;
    if parts[2].len() <= 2 {
        year += if year > 68 { 1900 } else { 2000 };
    }
    let mut hms = parts[3].split(':');
    let h: u32 = hms.next()?.parse().ok()?;
    let mi: u32 = hms.next()?.parse().ok()?;
    let se: u32 = hms.next().map_or(Some(0), |x| x.parse().ok())?;
    if hms.next().is_some() {
        return None;
    }
    let offset_min: i64 = match parts.get(4).copied() {
        None | Some("GMT" | "UT" | "UTC" | "Z" | "-0000" | "+0000") => 0,
        Some("EDT") => -4 * 60,
        Some("EST" | "CDT") => -5 * 60,
        Some("CST" | "MDT") => -6 * 60,
        Some("MST" | "PDT") => -7 * 60,
        Some("PST") => -8 * 60,
        Some(z) if z.len() == 5 && (z.starts_with('+') || z.starts_with('-')) => {
            let hh = i64::from(digits(&z[1..3], 2)?);
            let mm = i64::from(digits(&z[3..5], 2)?);
            let v = hh * 60 + mm;
            if z.starts_with('-') { -v } else { v }
        }
        Some(_) => return None,
    };
    let base = Timestamp::from_civil(year, mon, day, h, mi, se.min(59), 0)?;
    add_micros(base, -offset_min * 60 * 1_000_000)
}

/// 1.x `retry_datetime`: a `Retry-After` (seconds or an HTTP date) as a cooldown end
/// within [now, now + 1 h]; five minutes when missing or unusable.
pub fn retry_datetime(header: Option<&str>, now: Timestamp) -> Timestamp {
    let fallback = add_micros(now, DEFAULT_RETRY_DELAY_US).unwrap_or(now);
    let cleaned = header.map_or("", str::trim);
    if cleaned.is_empty() {
        return fallback;
    }
    if let Ok(f) = cleaned.parse::<f64>()
        && !cleaned.contains('_')
    {
        if f.is_nan() {
            return fallback;
        }
        let capped = f.clamp(0.0, 3600.0);
        return seconds_to_micros(capped)
            .and_then(|us| add_micros(now, us))
            .unwrap_or(fallback);
    }
    let Some(at) = http_date(cleaned) else {
        return fallback;
    };
    let latest = add_micros(now, MAX_RETRY_DELAY_US).unwrap_or(now);
    at.clamp(now, latest)
}

/// 1.x `reset_epoch_datetime`: a rate-limit reset in epoch seconds (GitHub's
/// `x-ratelimit-reset`) as a cooldown end within [now, now + 1 h]; five minutes when
/// unusable.
pub fn reset_epoch_datetime(header: Option<&str>, now: Timestamp) -> Timestamp {
    let fallback = add_micros(now, DEFAULT_RETRY_DELAY_US).unwrap_or(now);
    let Some(secs) = header.and_then(number_text) else {
        return fallback;
    };
    #[allow(clippy::cast_precision_loss)]
    let now_s = micros(now) as f64 / 1e6;
    let delay = (secs - now_s).clamp(0.0, 3600.0);
    seconds_to_micros(delay)
        .and_then(|us| add_micros(now, us))
        .unwrap_or(fallback)
}

/// 1.x `unwrap_go_keyring`: a keyring value, stripped; a `go-keyring-base64:` value
/// (the GitHub CLI's keyring format) decoded as UTF-8 and stripped. `None` when empty or
/// undecodable.
pub fn unwrap_go_keyring(raw: &[u8]) -> Option<hw_core::secret::Secret<String>> {
    let text = std::str::from_utf8(raw).ok()?.trim();
    let value = match text.strip_prefix("go-keyring-base64:") {
        Some(b64) => {
            let bytes = hw_core::secret::Secret::new(std_b64(b64)?);
            std::str::from_utf8(bytes.expose()).ok()?.trim().to_owned()
        }
        None => text.to_owned(),
    };
    (!value.is_empty()).then(|| hw_core::secret::Secret::new(value))
}

/// Standard base64 (`+/`, `=` padding to a multiple of 4), as Python `b64decode` takes a
/// well-formed value. 2.0 is strict: any other character refuses the value (Python drops
/// non-alphabet characters first).
fn std_b64(text: &str) -> Option<Vec<u8>> {
    let body = text.trim_end_matches('=');
    if !text.len().is_multiple_of(4)
        || text.contains(['-', '_'])
        || body.contains('=')
        || text.len() - body.len() > 2
    {
        return None;
    }
    b64url(text)
}

/// The top-level keys of a JSON object in file order (1.x iterated `json.loads` dicts in
/// file order; serde_json's map is sorted). `None` when the text is not an object.
pub fn object_keys_in_order(bytes: &[u8]) -> Option<Vec<String>> {
    match hw_core::secret::Secret::new(crate::ojson::parse(bytes)?).expose() {
        crate::ojson::Node::Obj(entries) => Some(entries.iter().map(|(k, _)| k.clone()).collect()),
        _ => None,
    }
}

/// Base64url (padding optional) to bytes; `None` on anything else.
pub fn b64url(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() * 3 / 4 + 3);
    let mut acc = 0u32;
    let mut bits = 0;
    for c in text.trim_end_matches('=').bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'-' | b'+' => 62,
            b'_' | b'/' => 63,
            _ => return None,
        };
        acc = (acc << 6) | u32::from(v);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(u8::try_from((acc >> bits) & 0xff).ok()?);
        }
    }
    Some(out)
}

/// 1.x `jwt_payload`: the second segment of a JWT as a JSON object.
pub fn jwt_payload(token: &str) -> Option<Map<String, Value>> {
    let mut segs = token.split('.');
    let _ = segs.next()?;
    let payload = segs.next()?;
    let bytes = b64url(payload)?;
    hw_core::json::parse_object(&bytes, hw_core::json::Limits::DEFAULT).ok()
}

/// 1.x `jwt_expiration`: the payload's `exp` as a time.
pub fn jwt_expiration(token: &str) -> Option<Timestamp> {
    provider_datetime(jwt_payload(token)?.get("exp")?)
}

/// The JSON bytes of a document: hex text (optionally `0x`) decoded, anything else as it
/// is. Not parsed yet: `json_or_hex` does that. (A JSON object is never hex text.)
fn json_bytes(bytes: &[u8]) -> Option<Cow<'_, [u8]>> {
    let text = std::str::from_utf8(bytes).ok()?.trim();
    let hex = text
        .strip_prefix("0x")
        .or_else(|| text.strip_prefix("0X"))
        .unwrap_or(text);
    if hex.is_empty() || hex.len() % 2 != 0 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Some(Cow::Borrowed(bytes));
    }
    (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).ok())
        .collect::<Option<Vec<u8>>>()
        .map(Cow::Owned)
}

/// 1.x `decode_json_with_hex_fallback`: a JSON object, or hex text (optionally `0x`)
/// of one. The strict JSON rules apply (no duplicate key, depth and size caps).
pub fn json_or_hex(bytes: &[u8]) -> Option<Map<String, Value>> {
    hw_core::json::parse_object(&json_bytes(bytes)?, hw_core::json::Limits::DEFAULT).ok()
}

/// The JSON text of what `json_or_hex` accepts, key order as written.
pub fn json_text(bytes: &[u8]) -> Option<Vec<u8>> {
    json_or_hex(bytes)?;
    json_bytes(bytes).map(Cow::into_owned)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn ts(text: &str) -> Timestamp {
        Timestamp::parse_iso_z(text).unwrap()
    }

    /// 1.x test_json_hex_fallback_and_number_rules.
    #[test]
    fn json_hex_fallback_and_number_rules() {
        let hex: String = br#"{"a":1}"#.iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(json_or_hex(hex.as_bytes()).unwrap()["a"], json!(1));
        assert_eq!(
            json_or_hex(format!("0x{hex}").as_bytes()).unwrap()["a"],
            json!(1)
        );
        assert!(json_or_hex(b"[1]").is_none());
        assert!(json_or_hex(b"abc").is_none());
        // Not UTF-8, plain and in hex.
        assert!(json_or_hex(b"{\"a\":\"\xff\"}").is_none());
        assert!(json_or_hex(b"7b2261223a22ff227d").is_none());
        assert!(json_or_hex(b"7b2261223a2266227d").is_some());
        assert_eq!(number(&json!(" 42.5 ")), Some(42.5));
        assert_eq!(number(&json!(true)), None);
        assert_eq!(number(&json!("nan")), None);
        assert_eq!(number(&json!("inf")), None);
        assert_eq!(number(&json!(null)), None);
        assert_eq!(number(&json!(7)), Some(7.0));
    }

    /// 1.x test_provider_datetime_accepts_iso_epoch_seconds_and_milliseconds.
    #[test]
    fn provider_datetime_forms() {
        let want = ts("2027-01-15T12:00:00Z");
        for v in [
            json!(1_800_014_400),
            json!(1_800_014_400_000_u64),
            json!("1800014400"),
            json!("2027-01-15T12:00:00Z"),
            json!("2027-01-15T12:00:00"),
            json!("2027-01-15 12:00:00 UTC"),
            json!("2027-01-15T13:00:00+01:00"),
            json!("2027-01-15T07:00:00-05:00"),
        ] {
            assert_eq!(provider_datetime(&v), Some(want), "{v}");
        }
        assert_eq!(
            provider_datetime(&json!("2027-01-15T12:00:00.123456")),
            Some(ts("2027-01-15T12:00:00.123456Z"))
        );
        assert_eq!(
            provider_datetime(&json!("2027-01-15T12:00:00.1234567Z")),
            Some(ts("2027-01-15T12:00:00.123456Z"))
        );
        for bad in [
            json!(""),
            json!("soon"),
            json!("2027-13-01T00:00:00Z"),
            json!("2027-01-1"),
            json!("2027-02-30"),
            json!(true),
            json!(null),
            json!(1e300),
        ] {
            assert_eq!(provider_datetime(&bad), None, "{bad}");
        }
        // 037b: a bare date is midnight UTC (1.x appends `+00:00`, which `fromisoformat`
        // reads as the time; Copilot's `quota_reset_date`). 037a listed it as refused.
        for v in [json!("2027-01-15"), json!(" 2027-01-15 ")] {
            assert_eq!(
                provider_datetime(&v),
                Some(ts("2027-01-15T00:00:00Z")),
                "{v}"
            );
        }
        // CPython rounds fractional epoch seconds to microseconds, half to even.
        assert_eq!(
            provider_datetime(&json!(1_800_014_400.000_000_5)),
            Some(ts("2027-01-15T12:00:00Z"))
        );
    }

    /// 1.x test_retry_after_and_jwt_expiration and
    /// test_retry_after_is_clamped_to_an_hour_and_never_raises.
    /// 037a review I1, intentionally changed from 1.x: Python `float()` takes single
    /// underscores (`" 1_000.5 "` is 1000.5); 2.0 refuses them (no provider sends such
    /// text). A header with one counts as missing.
    #[test]
    fn python_float_text_without_underscores() {
        assert_eq!(number_text(" 1000.5 "), Some(1000.5));
        assert_eq!(number_text(" 1_000.5 "), None);
        let now = ts("2027-01-15T00:00:00Z");
        assert_eq!(
            retry_datetime(Some("1_20"), now).to_iso_z(),
            "2027-01-15T00:05:00Z",
            "the default delay, as with no header"
        );
    }

    #[test]
    fn retry_after_rules() {
        let now = ts("2027-01-15T00:00:00Z");
        let at = |s: &str| retry_datetime(Some(s), now).to_iso_z();
        assert_eq!(at("120"), "2027-01-15T00:02:00Z");
        assert_eq!(at(" 1.5 "), "2027-01-15T00:00:01.500000Z");
        assert_eq!(at("7200"), "2027-01-15T01:00:00Z");
        assert_eq!(at("-5"), "2027-01-15T00:00:00Z");
        assert_eq!(at("inf"), "2027-01-15T01:00:00Z");
        assert_eq!(at("nan"), "2027-01-15T00:05:00Z");
        assert_eq!(at("soon"), "2027-01-15T00:05:00Z");
        assert_eq!(at(""), "2027-01-15T00:05:00Z");
        assert_eq!(retry_datetime(None, now).to_iso_z(), "2027-01-15T00:05:00Z");
        assert_eq!(at("Fri, 15 Jan 2027 00:10:00 GMT"), "2027-01-15T00:10:00Z");
        assert_eq!(at("15 Jan 2027 00:10:00 +0100"), "2027-01-15T00:00:00Z");
        assert_eq!(at("Sat, 16 Jan 2027 00:10:00 GMT"), "2027-01-15T01:00:00Z");
        assert_eq!(at("Thu, 01 Jan 1970 00:00:00 GMT"), "2027-01-15T00:00:00Z");
        assert_eq!(at("Fri, 15 Foo 2027 00:10:00 GMT"), "2027-01-15T00:05:00Z");
        // A JWT's exp.
        let token = crate::testkit::jwt(1_800_000_000);
        assert_eq!(
            jwt_expiration(&token).unwrap().to_iso_z(),
            "2027-01-15T08:00:00Z"
        );
        assert_eq!(jwt_expiration("not-a-jwt"), None);
        assert_eq!(jwt_expiration("a.!!!.c"), None);
    }

    /// 1.x test_number_rejects_an_int_too_big_for_a_float (serde_json reads it as an f64;
    /// a value past f64 is refused by the strict JSON reader before it gets here).
    #[test]
    fn huge_numbers() {
        assert_eq!(number(&json!(1e308)), Some(1e308));
        assert!(
            hw_core::json::parse_object(b"{\"a\":1e400}", hw_core::json::Limits::DEFAULT).is_err()
        );
    }

    /// 1.x reset_epoch_datetime (Copilot's `x-ratelimit-reset`): clamped to
    /// [now, now + 1 h], five minutes when unusable.
    #[test]
    fn reset_epoch_rules() {
        let now = ts("2027-01-15T00:00:00Z");
        let at = |s: Option<&str>| reset_epoch_datetime(s, now).to_iso_z();
        assert_eq!(at(Some("1799971320")), "2027-01-15T00:02:00Z");
        assert_eq!(at(Some(" 1799971200.5 ")), "2027-01-15T00:00:00.500000Z");
        assert_eq!(at(Some("1800000000")), "2027-01-15T01:00:00Z");
        assert_eq!(at(Some("1")), "2027-01-15T00:00:00Z");
        for bad in [None, Some(""), Some("soon"), Some("nan"), Some("inf")] {
            assert_eq!(at(bad), "2027-01-15T00:05:00Z", "{bad:?}");
        }
    }

    /// 1.x unwrap_go_keyring (Copilot's keyring item).
    #[test]
    fn go_keyring_values() {
        let u = |b: &[u8]| unwrap_go_keyring(b).map(|s| s.expose().clone());
        assert_eq!(u(b"  gho_plain \n").as_deref(), Some("gho_plain"));
        // base64 of "gho_abc\n" and of "gho_abc".
        assert_eq!(
            u(b"go-keyring-base64:Z2hvX2FiYwo=").as_deref(),
            Some("gho_abc")
        );
        assert_eq!(
            u(b"go-keyring-base64:Z2hvX2FiYw==").as_deref(),
            Some("gho_abc")
        );
        for bad in [
            &b""[..],
            b"   ",
            b"go-keyring-base64:",
            b"go-keyring-base64:!!!!",
            b"go-keyring-base64:Z2hvX2FiYw",
            b"go-keyring-base64:Z2h-X2FiYw==",
            b"go-keyring-base64:/w==",
            b"\xff",
        ] {
            assert_eq!(u(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn object_key_order_is_the_file_order() {
        assert_eq!(
            object_keys_in_order(br#"{"z":1,"a":{"k":2},"m":null}"#),
            Some(vec!["z".into(), "a".into(), "m".into()])
        );
        assert_eq!(object_keys_in_order(b"[1]"), None);
        assert_eq!(object_keys_in_order(b"{"), None);
    }

    #[test]
    fn helpers() {
        assert_eq!(title_case("max"), "Max");
        assert_eq!(title_case("team_PLUS  pro"), "Team Plus Pro");
        assert_eq!(cents_to_dollars(500.0), 5.0);
        assert_eq!(cents_to_dollars(1234.5), 12.35);
        assert_eq!(b64url("YWJj").unwrap(), b"abc");
        assert_eq!(b64url("YQ==").unwrap(), b"a");
        assert!(b64url("a b").is_none());
    }
}
