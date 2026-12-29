//! What a settings backup may hold (1.x core/settingsbackup.py `validate_settings`): only
//! `BACKUP_KEYS`, each checked strictly against what the widget itself would store. The
//! same check runs on what an export read and on what an import file says; anything else is
//! dropped and counted.
//!
//! The address and name rules are ports of ChatSites.js, as 1.x's are:
//! `tests/data/backup_rules_1x.json` holds 1.x's answers for its own test cases.

use hw_contract::catalog::{MetricId, ProviderId};

use crate::config::{MAX_JSON_DEPTH, SESSION_BUS_IDS, SESSION_BUS_KEY};
use crate::json::{self, J, Repeats};
use crate::unitables::{FORMAT_PRIVATE, LETTER_DIGIT, within};

/// Saved and restored, in the file's order.
pub static BACKUP_KEYS: [&str; 31] = [
    "trackedProviders",
    "providerMetrics",
    "providerOrder",
    "usageMode",
    "refreshInterval",
    "tooltipShowsUsage",
    "tooltipMetrics",
    "usageCompact",
    "usageWarnPercent",
    "usageCriticalPercent",
    "usageNormalColor",
    "usageWarnColor",
    "usageCriticalColor",
    "alertLowEnabled",
    "alertResetEnabled",
    "alertLowPercent",
    "chatSites",
    "chatDefaultSite",
    "chatOllamaUrl",
    "chatKeepOpen",
    "showUsageTab",
    "showChatTab",
    "popupDefaultTab",
    "popupSize",
    "shortcutOpens",
    "panelRing",
    "middleClickOpens",
    "chatCustomUrls",
    "chatUserSites",
    "chatSiteOrder",
    SESSION_BUS_KEY, // 038 decision 3; 1.3 drops and counts it.
];

/// Never saved, never restored: sign-ins, the encrypted folder, per-site zoom, schema and
/// first-run state, the history opt-in, the http confirmations, and the backup's own
/// behavior.
pub static EXCLUDED_KEYS: [&str; 14] = [
    "chatSignInStorage",
    "chatProfileGeneration",
    "chatAutoLockMinutes",
    "chatVaultUnlock",
    "chatSiteZoom",
    "configSchemaVersion",
    "initialSetupComplete",
    "usageHistoryEnabled",
    "usageHistoryClearOwed",
    "chatProfileLayout",
    "chatPendingSiteClears",
    "chatHttpWarnedSites",
    "backupAutoExport",
    "backupRestoreAt",
];

/// ChatSites.js `sites` (id, name), and OllamaChat.js `ENTRY`.
pub static WEB_SITES: [(&str, &str); 7] = [
    ("claude", "Claude"),
    ("chatgpt", "ChatGPT"),
    ("grok", "Grok"),
    ("gemini", "Gemini"),
    ("copilot", "GitHub Copilot"),
    ("mscopilot", "Microsoft Copilot"),
    ("local", "Local web UI (Open WebUI)"),
];
const LOCAL_SITE: &str = "local";
const OLLAMA: (&str, &str) = ("ollama", "Ollama");

const MAX_STRING_CHARS: usize = 4096;
/// Seven addresses of 2048 characters.
const MAX_CUSTOM_URLS_CHARS: usize = 32_768;
/// ChatSites.js, in UTF-16 units like JavaScript's `.length`.
const MAX_URL_UNITS: usize = 2048;
const MAX_USER_SITES: usize = 200;
const MAX_USER_SITES_UNITS: usize = 448 * 1024;
const MAX_NAME_UNITS: usize = 40;

/// The settings that may name an added site; checked after `chatUserSites`.
const SITE_KEYS: [&str; 4] = [
    "chatSites",
    "chatDefaultSite",
    "middleClickOpens",
    "chatSiteOrder",
];

// --- text --------------------------------------------------------------------------------

fn units(s: &str) -> usize {
    s.encode_utf16().count()
}

/// JavaScript's `\s`.
fn js_space(c: char) -> bool {
    matches!(c, '\t'..='\r' | ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'..='\u{200a}'
        | '\u{2028}' | '\u{2029}' | '\u{202f}' | '\u{205f}' | '\u{3000}' | '\u{feff}')
}

/// A string of at most `max` characters without C0 or C1 controls.
fn text(v: &J, max: usize) -> Option<&str> {
    v.as_str()
        .filter(|s| s.chars().count() <= max && !s.contains(char::is_control))
}

/// The JSON a String setting holds.
fn embedded(v: &J, max: usize) -> Option<J> {
    json::parse(text(v, max)?.as_bytes(), MAX_JSON_DEPTH, Repeats::Refuse)
}

fn stored(v: &J) -> Option<J> {
    Some(J::Str(v.text()))
}

// --- addresses (ChatSites.js) ------------------------------------------------------------

struct Address {
    scheme: String,
    /// Empty for a scheme other than http and https; a literal IPv6 keeps its brackets.
    host: String,
}

/// The letters before the first `:` when they are a URL scheme, lower case.
fn scheme_of(url: &str) -> Option<String> {
    let (scheme, _) = url.split_once(':')?;
    let rest = |b: u8| b.is_ascii_alphanumeric() || b"+.-".contains(&b);
    (scheme.starts_with(|c: char| c.is_ascii_alphabetic()) && scheme.bytes().all(rest))
        .then(|| scheme.to_ascii_lowercase())
}

/// What stands between `//` and the first `/`, `?` or `#`.
fn authority_of(url: &str) -> Option<&str> {
    let rest = url.split_once(':')?.1.strip_prefix("//")?;
    rest.split(['/', '?', '#']).next()
}

/// ChatSites.js parseUrl, and with `any_ipv6` parseUserUrl (which takes any bracketed
/// literal; whether it is a canonical one is decided later).
fn parse_url(url: &str, any_ipv6: bool) -> Option<Address> {
    let scheme = scheme_of(url).filter(|_| !url.contains(['\n', '\r', '\u{2028}', '\u{2029}']))?;
    if scheme != "https" && scheme != "http" {
        let host = String::new();
        return Some(Address { scheme, host });
    }
    let authority = authority_of(url)?;
    if authority.is_empty() || authority.contains(|c| js_space(c) || "@\\%".contains(c)) {
        return None;
    }
    let (host, port) = if let Some(rest) = authority.strip_prefix('[') {
        let (inner, port) = rest.split_once(']')?;
        let literal = (2..=39).contains(&inner.len())
            && inner.bytes().all(|b| b.is_ascii_hexdigit() || b == b':');
        if !(inner == "::1" || any_ipv6 && literal) {
            return None;
        }
        (format!("[{}]", inner.to_ascii_lowercase()), port)
    } else {
        let end = authority.find(':').unwrap_or(authority.len());
        let (host, port) = authority.split_at(end);
        let name = |b: u8| b.is_ascii_alphanumeric() || b == b'.' || b == b'-';
        if host.is_empty()
            || !host.bytes().all(name)
            || host.starts_with('.')
            || host.contains("..")
        {
            return None;
        }
        (host.to_ascii_lowercase(), port)
    };
    if !port.is_empty() {
        let digits = port.strip_prefix(':')?;
        if !(1..=5).contains(&digits.len()) || !digits.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        if !(1..=65535).contains(&digits.parse::<u32>().ok()?) {
            return None;
        }
    }
    Some(Address { scheme, host })
}

/// Lower case, one trailing dot removed.
fn normalize_host(host: &str) -> String {
    let h = host.to_ascii_lowercase();
    h.strip_suffix('.').map(str::to_owned).unwrap_or(h)
}

fn is_loopback(host: &str) -> bool {
    ["localhost", "127.0.0.1", "[::1]"].contains(&normalize_host(host).as_str())
}

/// The last label of an address written with numbers.
fn is_numeric(label: &str) -> bool {
    match label.strip_prefix("0x") {
        Some(hex) => crate::base::is_hex(hex),
        None => !label.is_empty() && label.bytes().all(|b| b.is_ascii_digit()),
    }
}

/// An IPv4 address in any form a browser reads; `None` when it cannot be one.
fn ipv4_value(host: &str) -> Option<u32> {
    let mut numbers = Vec::new();
    for part in host.split('.') {
        let (digits, radix) = match part.strip_prefix("0x") {
            Some("") => ("0", 16),
            Some(hex) if crate::base::is_hex(hex) => (hex, 16),
            Some(_) => return None,
            None if part.len() > 1 && part.starts_with('0') => (&part[1..], 8),
            None => (part, 10),
        };
        // A number too large to parse is out of range all the same.
        numbers.push(
            u64::from_str_radix(digits, radix)
                .ok()
                .filter(|_| !digits.starts_with('+'))?,
        );
    }
    let (last, head) = numbers.split_last()?;
    if head.len() > 3 || head.iter().any(|n| *n > 255) {
        return None;
    }
    let room = 1u64 << (8 * (4 - head.len()));
    if *last >= room {
        return None;
    }
    let value = head.iter().fold(0u64, |v, n| v * 256 + n) * room + last;
    u32::try_from(value).ok()
}

/// Everything the browser would send to this computer: loopback in any form, a name
/// without a dot, and an address that is not a valid IPv4 one.
fn is_local(host: &str) -> bool {
    let h = normalize_host(host);
    if h.is_empty() {
        return false;
    }
    let names = ["localhost.localdomain", "ip6-localhost", "ip6-loopback"];
    if is_loopback(&h)
        || !h.contains('.')
        || names.contains(&h.as_str())
        || h.ends_with(".localhost")
        || h.ends_with(".localhost.localdomain")
    {
        return true;
    }
    if !h.rsplit('.').next().is_some_and(is_numeric) {
        return false;
    }
    ipv4_value(&h).is_none_or(|v| v == 0 || v >> 24 == 127)
}

/// Whitespace of any kind, or a C0 control or DEL.
fn has_space(url: &str) -> bool {
    url.contains(|c| js_space(c) || c < ' ' || c == '\u{7f}')
}

/// ChatSites.js validateCustomUrl: `""` when valid, else its code.
fn custom_url_error(site: &str, url: &str) -> &'static str {
    if !WEB_SITES.iter().any(|s| s.0 == site) {
        return "unknown-site";
    }
    if url.is_empty() {
        return "";
    }
    if units(url) > MAX_URL_UNITS {
        return "too-long";
    }
    if has_space(url) {
        return "whitespace";
    }
    let scheme = scheme_of(url);
    if scheme.is_some() && authority_of(url).is_some_and(|a| a.contains('@')) {
        return "userinfo";
    }
    let local = site == LOCAL_SITE;
    match scheme.as_deref() {
        None => return "malformed",
        Some("https") => {}
        Some("http") if local => {}
        Some(_) => return "scheme",
    }
    let Some(a) = parse_url(url, false) else {
        return "malformed";
    };
    if a.scheme == "http" && !is_loopback(&a.host) {
        "http-not-loopback"
    } else if !local && is_local(&a.host) {
        "loopback-not-allowed"
    } else {
        ""
    }
}

/// ChatSites.js userSiteUrlError: `""` for an address an added site may have (https to a
/// public name; http or https to this computer or to a canonical home-network literal),
/// else its code, the first that fails.
fn user_site_url_error(url: &str) -> &'static str {
    if url.is_empty() {
        return "url-empty";
    }
    if units(url) > MAX_URL_UNITS {
        return "too-long";
    }
    if has_space(url) {
        return "whitespace";
    }
    // Printable ASCII only, without what a browser would encode or refuse.
    if url.contains(|c: char| !c.is_ascii_graphic() || "\"\\<>`{}|^".contains(c)) {
        return "url-chars";
    }
    let Some(scheme) = scheme_of(url) else {
        return "malformed";
    };
    if authority_of(url).is_some_and(|a| a.contains('@')) {
        return "userinfo";
    }
    if scheme != "http" && scheme != "https" {
        return "scheme";
    }
    let Some(a) = parse_url(url, true) else {
        return "malformed";
    };
    if ["localhost", "127.0.0.1", "[::1]"].contains(&a.host.as_str()) {
        return "";
    }
    if let Some(literal) = a.host.strip_prefix('[').and_then(|h| h.strip_suffix(']')) {
        return ipv6_error(literal);
    }
    if is_local(&a.host) {
        return "loopback-not-allowed";
    }
    if a.host
        .trim_end_matches('.')
        .rsplit('.')
        .next()
        .is_some_and(is_numeric)
    {
        return match a.host.parse::<std::net::Ipv4Addr>() {
            Ok(ip) if ip.is_link_local() => "link-local",
            Ok(ip) if ip.is_private() => "",
            Ok(_) => "ip-literal",
            Err(_) => "ip-form",
        };
    }
    if scheme == "http" {
        "http-not-allowed"
    } else {
        ""
    }
}

/// The address must be spelled as a browser writes it (`ipv6_text`), so one address has
/// one spelling.
fn ipv6_error(literal: &str) -> &'static str {
    let Ok(ip) = literal.parse::<std::net::Ipv6Addr>() else {
        return "ip-form";
    };
    let g = ip.segments();
    if ipv6_text(&g) != literal {
        "ip-form"
    } else if g[0] & 0xffc0 == 0xfe80 || (g[0] == 0xfd00 && g[1] == 0x0ec2) {
        "link-local" // fd00:ec2::/32 is a cloud's metadata service.
    } else if g[0] & 0xfe00 == 0xfc00 {
        ""
    } else {
        "ip-literal"
    }
}

/// The WHATWG serialization: lower case, no leading zeros, the first longest run of two or
/// more zero groups as `::`. Not `Ipv6Addr`'s own, which writes some with a dotted tail.
fn ipv6_text(groups: &[u16; 8]) -> String {
    let (mut start, mut len) = (0, 1);
    let mut i = 0;
    while i < 8 {
        let run = groups[i..].iter().take_while(|g| **g == 0).count();
        if run > len {
            (start, len) = (i, run);
        }
        i += run.max(1);
    }
    let words = |g: &[u16]| {
        g.iter()
            .map(|n| format!("{n:x}"))
            .collect::<Vec<_>>()
            .join(":")
    };
    if len < 2 {
        words(groups)
    } else {
        format!(
            "{}::{}",
            words(&groups[..start]),
            words(&groups[start + len..])
        )
    }
}

// --- added sites -------------------------------------------------------------------------

/// Markup characters, and invisible or bidi formatting that could spoof a name: every
/// Default_Ignorable_Code_Point, the interlinear marks, the blank Braille pattern, and
/// U+2028-2029.
fn name_forbidden(c: char) -> bool {
    matches!(c, '<' | '>' | '&' | '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}' | '\u{1160}'
        | '\u{17b4}' | '\u{17b5}' | '\u{180b}'..='\u{180f}' | '\u{200b}'..='\u{200f}'
        | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{2800}' | '\u{3164}'
        | '\u{fe00}'..='\u{fe0f}' | '\u{feff}' | '\u{ffa0}' | '\u{fff0}'..='\u{fffb}'
        | '\u{1bca0}'..='\u{1bca3}' | '\u{1d173}'..='\u{1d17a}' | '\u{e0000}'..='\u{e0fff}')
}

/// Lower case per character, as Qt's JavaScript does it (no final-sigma rule).
fn js_lower(s: &str) -> String {
    s.chars().flat_map(char::to_lowercase).collect()
}

/// ChatSites.js userSiteNameError: `""` when `name` may be stored, else its code.
fn user_site_name_error(name: &str, others: &[&str]) -> &'static str {
    // Qt's `trim` also strips U+0085.
    let trimmed = name.trim_matches(|c| js_space(c) || c == '\u{85}');
    if trimmed.is_empty() {
        return "name-empty";
    }
    if units(name) > MAX_NAME_UNITS {
        return "name-too-long";
    }
    if trimmed.len() != name.len()
        || name
            .contains(|c: char| c.is_control() || name_forbidden(c) || within(&FORMAT_PRIVATE, c))
        || !name.contains(|c| within(&LETTER_DIGIT, c))
    {
        return "name-chars";
    }
    let lowered = js_lower(name);
    let taken = WEB_SITES.iter().chain([&OLLAMA]).map(|s| s.1);
    if taken
        .chain(others.iter().copied())
        .any(|o| js_lower(o) == lowered)
    {
        return "name-taken";
    }
    ""
}

/// `user-` and 8 lower-case hex digits.
pub fn is_user_site_id(id: &str) -> bool {
    id.strip_prefix("user-")
        .is_some_and(|h| h.len() == 8 && crate::base::is_hex(h))
}

/// `chatUserSites`: every entry valid, else the whole setting is dropped. Written again
/// with the keys in the order id, name, url.
fn user_sites(v: &J) -> Option<J> {
    if units(v.as_str()?) > MAX_USER_SITES_UNITS {
        return None;
    }
    let parsed = embedded(v, MAX_USER_SITES_UNITS)?;
    let entries = parsed.as_arr().filter(|a| a.len() <= MAX_USER_SITES)?;
    let (mut ids, mut names): (Vec<&str>, Vec<&str>) = Default::default();
    let mut out = Vec::new();
    for e in entries {
        let word = |k| e.get(k).and_then(J::as_str);
        let (id, name, url) = (word("id")?, word("name")?, word("url")?);
        if !e.has_exactly(&["id", "name", "url"])
            || !is_user_site_id(id)
            || ids.contains(&id)
            || !user_site_name_error(name, &names).is_empty()
            || !user_site_url_error(url).is_empty()
        {
            return None;
        }
        ids.push(id);
        names.push(name);
        out.push(J::obj([
            ("id", J::str(id)),
            ("name", J::str(name)),
            ("url", J::str(url)),
        ]));
    }
    let text = J::Arr(out).text();
    (units(&text) <= MAX_USER_SITES_UNITS).then_some(J::Str(text))
}

/// The ids of a kept `chatUserSites`.
fn added_ids(kept: Option<&J>) -> Vec<String> {
    let parsed = kept.and_then(|v| embedded(v, MAX_USER_SITES_UNITS));
    let ids = parsed.as_ref().and_then(J::as_arr).unwrap_or_default();
    ids.iter()
        .filter_map(|e| e.get("id")?.as_str().map(str::to_owned))
        .collect()
}

// --- the other settings ------------------------------------------------------------------

/// A list of known ids, none twice.
fn id_list(v: &J, known: impl Fn(&str) -> bool) -> Option<&J> {
    let mut seen: Vec<&str> = Vec::new();
    for item in v.as_arr()? {
        let id = item.as_str().filter(|i| known(i) && !seen.contains(i))?;
        seen.push(id);
    }
    Some(v)
}

fn providers(v: &J) -> Option<J> {
    let parsed = embedded(v, MAX_STRING_CHARS)?;
    stored(id_list(&parsed, |i| ProviderId::parse(i).is_some())?)
}

/// `{provider: [its metrics]}`, written in catalog order.
fn metric_map(v: &J) -> Option<J> {
    let parsed = embedded(v, MAX_STRING_CHARS)?;
    let mut out = Vec::new();
    for p in ProviderId::ALL {
        if let Some(list) = parsed.get(p.as_str()) {
            let known = |i: &str| p.entry().metrics.iter().any(|m| m.as_str() == i);
            out.push((p.as_str(), id_list(list, known)?.clone()));
        }
    }
    (out.len() == parsed.as_obj()?.len()).then(|| J::Str(J::obj(out).text()))
}

fn color(v: &J) -> Option<J> {
    let t = text(v, MAX_STRING_CHARS)?;
    let hex = |h: &str| h.len() == 6 && h.bytes().all(|b| b.is_ascii_hexdigit());
    (t.is_empty() || t.strip_prefix('#').is_some_and(hex)).then(|| J::Str(t.to_ascii_lowercase()))
}

/// The normalized address of the user's own Ollama: this computer only.
fn ollama_address(v: &J) -> Option<J> {
    let t = text(v, MAX_STRING_CHARS)?;
    let (host, port) = t.strip_prefix("http://")?.rsplit_once(':')?;
    let port = crate::base::plain_int(port, 65535).filter(|p| *p > 0);
    (["127.0.0.1", "localhost", "[::1]"].contains(&host) && port.is_some()).then(|| v.clone())
}

fn panel_ring(v: &J) -> Option<J> {
    let t = text(v, MAX_STRING_CHARS)?;
    let pair = || {
        let (p, m) = t.split_once('.')?;
        let metrics = ProviderId::parse(p)?.entry().metrics;
        metrics
            .iter()
            .find(|x| x.as_str() == m && **x != MetricId::ExtraUsage)
    };
    (t == "off" || t == "auto" || pair().is_some()).then(|| v.clone())
}

/// `chatCustomUrls`: `{web site: address}`, every one valid and not empty.
fn custom_urls(v: &J) -> Option<J> {
    let parsed = embedded(v, MAX_CUSTOM_URLS_CHARS)?;
    let mut out = Vec::new();
    for (site, _) in WEB_SITES {
        let Some(url) = parsed.get(site) else {
            continue;
        };
        let u = text(url, MAX_URL_UNITS).filter(|u| !u.is_empty())?;
        if !custom_url_error(site, u).is_empty() {
            return None;
        }
        out.push((site, url.clone()));
    }
    (out.len() == parsed.as_obj()?.len()).then(|| J::Str(J::obj(out).text()))
}

/// 038: a comma list of the providers whose program may use the session bus, each once.
fn session_bus(v: &J) -> Option<J> {
    let t = text(v, MAX_STRING_CHARS)?;
    let mut seen: Vec<&str> = Vec::new();
    if !t.is_empty() {
        for id in t.split(',') {
            if !SESSION_BUS_IDS.contains(&id) || seen.contains(&id) {
                return None;
            }
            seen.push(id);
        }
    }
    Some(v.clone())
}

/// The value of `key` as it is kept, `None` when it is dropped. `added` are the ids of the
/// added sites the same settings keep.
fn check(key: &str, v: &J, added: &[String]) -> Option<J> {
    let t = || text(v, MAX_STRING_CHARS);
    let one_of = |options: &[&str]| t().filter(|t| options.contains(t)).map(|_| v.clone());
    let number = |options: &[i64]| v.as_int().filter(|n| options.contains(n)).map(J::Int);
    let site = |i: &str| {
        i == OLLAMA.0 || WEB_SITES.iter().any(|s| s.0 == i) || added.iter().any(|a| a == i)
    };
    let sites = || {
        let parsed = embedded(v, MAX_STRING_CHARS)?;
        stored(id_list(&parsed, site)?)
    };
    let or_empty = |rule: &dyn Fn() -> Option<J>| {
        if t()?.is_empty() {
            Some(v.clone())
        } else {
            rule()
        }
    };
    match key {
        "trackedProviders" => providers(v),
        "providerOrder" => or_empty(&|| providers(v)),
        "providerMetrics" => metric_map(v),
        "tooltipMetrics" => or_empty(&|| metric_map(v)),
        "usageMode" => one_of(&["remaining", "used"]),
        "refreshInterval" => number(&[60, 300, 900, 1800, 3600]),
        "usageWarnPercent" => number(&[50, 55, 60, 65, 70, 75, 80, 85, 90]),
        "usageCriticalPercent" => number(&[55, 60, 65, 70, 75, 80, 85, 90, 95]),
        "alertLowPercent" => number(&[5, 10, 15, 20, 25, 30, 40, 50]),
        "tooltipShowsUsage" | "usageCompact" | "alertLowEnabled" | "alertResetEnabled"
        | "chatKeepOpen" | "showUsageTab" | "showChatTab" => v.as_bool().map(J::Bool),
        "usageNormalColor" | "usageWarnColor" | "usageCriticalColor" => color(v),
        "chatSites" => sites(),
        "chatSiteOrder" => or_empty(&sites),
        "chatDefaultSite" => t().filter(|i| site(i)).map(|_| v.clone()),
        "middleClickOpens" => t()
            .filter(|i| *i == "refresh" || *i == "usage" || site(i))
            .map(|_| v.clone()),
        "chatOllamaUrl" => ollama_address(v),
        "popupDefaultTab" => one_of(&["chat", "usage"]),
        "popupSize" => one_of(&["compact", "normal", "large"]),
        "shortcutOpens" => one_of(&["popup", "chat", "ollama", "usage"]),
        "panelRing" => panel_ring(v),
        "chatCustomUrls" => custom_urls(v),
        "chatUserSites" => user_sites(v),
        SESSION_BUS_KEY => session_bus(v),
        _ => None,
    }
}

/// (the kept settings in `BACKUP_KEYS` order, how many of `count` were dropped).
///
/// Every key on its own first, then the `SITE_KEYS`, which may name only the added ids of
/// the `chatUserSites` kept before. `value` gives a key's value, `None` when it is missing
/// or unusable.
pub fn validate<'a>(
    value: impl Fn(&str) -> Option<&'a J>,
    count: usize,
) -> (Vec<(String, J)>, usize) {
    let sites = value("chatUserSites").and_then(|v| check("chatUserSites", v, &[]));
    let added = added_ids(sites.as_ref());
    let mut kept = Vec::new();
    for key in BACKUP_KEYS {
        let ids: &[String] = if SITE_KEYS.contains(&key) {
            &added
        } else {
            &[]
        };
        if let Some(v) = value(key).and_then(|v| check(key, v, ids)) {
            kept.push((key.to_owned(), v));
        }
    }
    let dropped = count - kept.len();
    (kept, dropped)
}

#[cfg(test)]
#[path = "backuprules_tests.rs"]
mod tests;
