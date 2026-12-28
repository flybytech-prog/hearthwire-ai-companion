//! 1.x tests/test_agents_panel.py and test_omarchy_bar_file.py, with 2.0's changes.
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

use hw_contract::catalog::MetricId as M;
use hw_contract::model::{Account, AccountKey, AccountSource, Label};
use hw_contract::num::Number;
use hw_contract::vocab::Message;

use super::*;
use crate::testkit::{as_stranger, chmod, env_of, mode, scratch, tree, write};

const NOW: i64 = 1_796_042_096; // 2026-11-30T12:34:56Z
const ID: ProviderId = ProviderId::Claude;
const FIVE: [ProviderId; 5] = [
    ProviderId::Claude,
    ProviderId::Codex,
    ProviderId::Cursor,
    ProviderId::Copilot,
    ProviderId::Devin,
];
const OMARCHY_RECORD: &[u8] = br#"{"schemaVersion":1,"id":"claude","name":"Claude","limits":[]}"#;

fn at(secs: i64) -> Timestamp {
    Timestamp::from_unix(secs, 0).unwrap()
}

fn window(metric: M, label: &str, used: f64, resets: Option<i64>) -> Window {
    Window {
        metric,
        label: Label::new(label).unwrap(),
        used_percent: Number::Float(used),
        resets_at: resets.map(at),
    }
}

fn report(provider: ProviderId, status: Status, windows: Vec<Window>) -> Report {
    Report {
        provider,
        account: Account {
            key: AccountKey::parse("0123456789ab").unwrap(),
            label: Label::new("SENTINEL-label").unwrap(),
            source: AccountSource::Default,
            primary: true,
        },
        plan: None,
        status,
        failure_kind: None,
        message: None,
        retry_at: None,
        fetched_at: None,
        stale: false,
        windows,
        billing: None,
    }
}

fn snapshot(reports: Vec<Report>) -> Snapshot {
    Snapshot {
        generated_at: at(NOW),
        installed: vec![],
        reports,
    }
}

/// 1.x's fixture `omarchy_usage_snapshot.json`, as far as a typed snapshot can hold it.
fn fixture() -> Snapshot {
    let claude = Report {
        plan: Some("Max".into()),
        fetched_at: Timestamp::from_unix(1_796_040_000, 123_456),
        ..report(
            ProviderId::Claude,
            Status::Ok,
            vec![
                window(M::Session, "Session · 5h", 42.0, Some(1_796_094_000)),
                window(M::Weekly, "Weekly · 7d", 88.5, Some(1_796_459_400)),
            ],
        )
    };
    let codex = Report {
        plan: Some("pro\"<x>".into()),
        failure_kind: Some(FailureKind::Transient),
        message: Some(Message::paused()),
        fetched_at: Some(at(1_796_030_100)),
        ..report(
            ProviderId::Codex,
            Status::Error,
            vec![window(M::Weekly, "Weekly <i>x</i>", 130.0, None)],
        )
    };
    let copilot = Report {
        plan: Some("Pro & Co".into()),
        failure_kind: Some(FailureKind::Authentication),
        ..report(ProviderId::Copilot, Status::Error, vec![])
    };
    let devin = Report {
        plan: Some("Team".into()),
        failure_kind: Some(FailureKind::RateLimited),
        ..report(
            ProviderId::Devin,
            Status::RateLimited,
            vec![
                window(M::Daily, "Daily", -5.0, None),
                window(M::Weekly, "Weekly: \"Forged\"", 59.5, Some(1_796_169_600)),
            ],
        )
    };
    let cursor = report(ProviderId::Cursor, Status::Unauthenticated, vec![]);
    snapshot(vec![claude, codex, cursor, copilot, devin])
}

struct Panel {
    root: PathBuf,
    usage: PathBuf,
    env: Env,
}

impl Panel {
    fn new(tag: &str) -> Self {
        let root = scratch(&format!("panel-{tag}"));
        let home = root.join("home");
        let usage = home.join(".local/state/omarchy/agents/usage");
        write(&usage.join("claude.json"), OMARCHY_RECORD);
        for p in [
            ".local",
            ".local/state",
            ".local/state/omarchy",
            ".local/state/omarchy/agents",
        ] {
            chmod(&home.join(p), 0o755);
        }
        chmod(&usage, 0o755);
        let env = env_of(&[("HOME", &home.display().to_string())]);
        Self { root, usage, env }
    }

    /// The app's environment with these two variables.
    fn app(&self, list: Option<&str>, bar: Option<&str>) -> Env {
        self.with(Some("app"), list, bar)
    }

    fn with(&self, frontend: Option<&str>, list: Option<&str>, bar: Option<&str>) -> Env {
        let mut vars = self.env.vars.clone();
        for (k, v) in [
            (frontend::VARIABLE, frontend),
            (AGENTS_VARIABLE, list),
            (BAR_VARIABLE, bar),
        ] {
            vars.extend(v.map(|v| (k.into(), v.into())));
        }
        Env::new(vars, self.env.owner)
    }

    fn bar_path(&self) -> PathBuf {
        self.root
            .join("home/.local/state/hearthwire/bar/usage.json")
    }

    fn ours(&self) -> Vec<String> {
        let mut names = tree(&self.usage);
        names.retain(|n| n.starts_with("hearthwire-"));
        names
    }

    fn record(&self, id: &str) -> String {
        std::fs::read_to_string(self.usage.join(format!("hearthwire-{id}.json"))).unwrap()
    }

    fn bar(&self) -> J {
        parse(&std::fs::read(self.bar_path()).unwrap(), 4, Repeats::Refuse).unwrap()
    }
}

fn text<'a>(j: &'a J, key: &str) -> &'a str {
    j.get(key).and_then(J::as_str).unwrap()
}

fn expected(id: &str) -> String {
    let (name, middle) = match id {
        "claude" => (
            "Claude Code",
            concat!(
                r#""ready":true,"tierLabel":"Max","limits":["#,
                r#"{"label":"Session (5-hour)","percent":0.42,"resetsAt":"2026-12-01T03:00:00Z","title":"Session"},"#,
                r#"{"label":"Weekly (7-day)","percent":0.885,"resetsAt":"2026-12-05T08:30:00Z","title":"Weekly"}],"#,
                r#""limitsStale":true,"limitsFetchedAt":1796040000123,"retryAdvised":false,"usageStatusText":"","#,
                r#""authHelpText":"These numbers may be out of date: Hearthwire hasn't refreshed them recently.""#
            ),
        ),
        "codex" => (
            "Codex",
            concat!(
                r#""ready":false,"tierLabel":"Other","#,
                r#""limits":[{"label":"Limit","percent":1.0,"resetsAt":"","title":"Weekly"}],"#,
                r#""limitsStale":false,"limitsFetchedAt":1796030100000,"retryAdvised":false,"#,
                r#""usageStatusText":"Codex limits unavailable","authHelpText":"""#
            ),
        ),
        "cursor" => (
            "Cursor",
            concat!(
                r#""ready":false,"tierLabel":"","limits":[],"limitsStale":false,"limitsFetchedAt":0,"#,
                r#""retryAdvised":false,"usageStatusText":"Sign-in expired","#,
                r#""authHelpText":"Sign in with the provider CLI, then Hearthwire shows its limits here.""#
            ),
        ),
        "copilot" => (
            "GitHub Copilot",
            concat!(
                r#""ready":false,"tierLabel":"Other","limits":[],"limitsStale":false,"limitsFetchedAt":0,"#,
                r#""retryAdvised":false,"usageStatusText":"Sign-in expired","#,
                r#""authHelpText":"Sign in with the provider CLI, then Hearthwire shows its limits here.""#
            ),
        ),
        _ => (
            "Devin",
            concat!(
                r#""ready":false,"tierLabel":"Team","#,
                r#""limits":[{"label":"Daily","percent":0.0,"resetsAt":""},"#,
                r#"{"label":"Limit","percent":0.595,"resetsAt":"2026-12-02T00:00:00Z","title":"Weekly"}],"#,
                r#""limitsStale":false,"limitsFetchedAt":0,"retryAdvised":false,"#,
                r#""usageStatusText":"Devin limits unavailable","authHelpText":"""#
            ),
        ),
    };
    format!(
        r#"{{"schemaVersion":1,"id":"hearthwire-{id}","name":"{name} (Hearthwire)","updatedAt":"2026-11-30T12:34:56Z",{middle},"hasLocalStats":false,"hasPromptStats":false}}"#
    )
}

/// Byte for byte: only the listed fields, every string plain, nothing of the message, the
/// account or a raw label; private files in a folder that keeps its mode.
#[test]
fn records_hold_exactly_the_allow_list() {
    let p = Panel::new("allow");
    let env = p.app(Some("claude,codex,cursor,copilot,devin"), None);
    publish(&env, &fixture(), &FIVE, at(NOW));
    assert_eq!(p.ours().len(), 5);
    for id in FIVE {
        assert_eq!(p.record(id.as_str()), expected(id.as_str()));
        let file = p.usage.join(record_name(id));
        assert_eq!(mode(&file), 0o600);
    }
    assert_eq!(
        std::fs::read(p.usage.join("claude.json")).unwrap(),
        OMARCHY_RECORD
    );
    assert_eq!(mode(&p.usage), 0o755, "Omarchy's folder is never changed");
    assert!(!p.bar_path().exists(), "the bar has its own variable");
}

#[test]
fn only_listed_providers_of_the_snapshot_get_a_record() {
    let p = Panel::new("listing");
    let foreign = [
        "hearthwire-notes.json",
        "hearthwire-qwen.json",
        "codex.json",
        "hearthwire-claude.json.bak",
    ];
    for f in foreign {
        write(&p.usage.join(f), b"x");
    }
    write(&p.usage.join("hearthwire-codex.json"), b"{}");
    let all = ProviderId::ALL;
    // Grok is not in the snapshot.
    publish(&p.app(Some("claude,grok"), None), &fixture(), &all, at(NOW));
    let kept = |mut more: Vec<&str>| {
        more.extend([
            "hearthwire-claude.json.bak",
            "hearthwire-notes.json",
            "hearthwire-qwen.json",
        ]);
        more.sort_unstable();
        more.into_iter().map(str::to_owned).collect::<Vec<_>>()
    };
    assert_eq!(p.ours(), kept(vec!["hearthwire-claude.json"]));
    publish(&p.app(Some("none"), None), &fixture(), &all, at(NOW));
    assert_eq!(p.ours(), kept(vec![]));
    for f in foreign {
        assert_eq!(std::fs::read(p.usage.join(f)).unwrap(), b"x");
    }
}

/// App mode, an exact list, an exact `1`; anything else writes nothing.
#[test]
fn the_files_need_app_mode_and_exact_values() {
    let p = Panel::new("gates");
    let before = tree(&p.root);
    let ok = Some("claude");
    for env in [
        p.with(None, ok, Some("1")),
        p.with(Some("plasma"), ok, Some("1")),
        p.with(Some("App"), ok, Some("1")),
        p.with(Some(""), ok, Some("1")),
        p.app(None, None),
        p.app(Some(""), Some("")),
        p.app(Some("claude,claude"), Some("0")),
        p.app(Some("claude,"), Some("true")),
        p.app(Some("Claude"), Some("1 ")),
        p.app(Some(" claude"), Some("01")),
        p.app(Some("claude,none"), Some("yes")),
        p.app(Some("claude\n"), Some("1\n")),
        p.app(Some("qwen"), None),
    ] {
        publish(&env, &fixture(), &FIVE, at(NOW));
        assert_eq!(tree(&p.root), before);
    }
    assert_eq!(parse_list("none"), Some(vec![]));
    assert_eq!(
        parse_list("grok,claude"),
        Some(vec![ProviderId::Grok, ProviderId::Claude])
    );
}

/// Every folder from the home down: real, ours, nobody else writes it; else nothing at all.
#[test]
fn an_unsafe_records_folder_is_refused() {
    let below = ".local/state/omarchy/agents/usage";
    let steps: Vec<&str> = below
        .match_indices('/')
        .map(|(i, _)| &below[..i])
        .chain([below])
        .collect();
    for (n, step) in steps.iter().enumerate() {
        for kind in ["group", "others", "link", "file"] {
            let p = Panel::new(&format!("unsafe-{n}-{kind}"));
            let at_step = p.root.join("home").join(step);
            match kind {
                "group" => chmod(&at_step, 0o775),
                "others" => chmod(&at_step, 0o757),
                _ => {
                    let moved = p.root.join("moved");
                    std::fs::rename(&at_step, &moved).unwrap();
                    if kind == "link" {
                        symlink(&moved, &at_step).unwrap();
                    } else {
                        write(&at_step, b"");
                    }
                }
            }
            let before = tree(&p.root);
            publish(&p.app(Some("claude"), None), &fixture(), &FIVE, at(NOW));
            assert_eq!(tree(&p.root), before, "{step} {kind}");
            for r in [clear(&[], &p.env), stale(&p.env)] {
                assert_eq!(
                    r.unwrap().text(),
                    r#"{"ok":false,"error":"unsafe-file"}"#,
                    "{step} {kind}"
                );
            }
        }
    }
    // Another user's folders.
    let p = Panel::new("stranger");
    let env = as_stranger(&p.app(Some("claude"), Some("1")));
    let before = tree(&p.root);
    publish(&env, &fixture(), &FIVE, at(NOW));
    assert_eq!(tree(&p.root), before);
    assert_eq!(
        clear(&[], &env).unwrap().text(),
        r#"{"ok":false,"error":"unsafe-file"}"#
    );
}

#[test]
fn a_missing_records_folder_is_never_made() {
    let p = Panel::new("missing");
    std::fs::remove_dir_all(&p.usage).unwrap();
    let before = tree(&p.root);
    publish(&p.app(Some("claude"), None), &fixture(), &FIVE, at(NOW));
    assert_eq!(tree(&p.root), before);
    let zero = |r: Res<J>| r.unwrap().text();
    assert_eq!(zero(clear(&[], &p.env)), r#"{"ok":true,"removed":0}"#);
    assert_eq!(zero(stale(&p.env)), r#"{"ok":true,"marked":0}"#);
}

#[test]
fn a_linked_record_is_replaced_not_followed() {
    let p = Panel::new("linked");
    let target = p.root.join("target");
    write(&target, b"theirs");
    let name = p.usage.join("hearthwire-claude.json");
    symlink(&target, &name).unwrap();
    // `stale` leaves a link alone.
    assert_eq!(stale(&p.env).unwrap().text(), r#"{"ok":true,"marked":0}"#);
    assert_eq!(std::fs::read(&target).unwrap(), b"theirs");
    publish(&p.app(Some("claude"), None), &fixture(), &FIVE, at(NOW));
    assert_eq!(std::fs::read(&target).unwrap(), b"theirs");
    assert!(std::fs::symlink_metadata(&name).unwrap().is_file());
    assert_eq!(p.record("claude"), expected("claude"));
}

#[test]
fn xdg_state_home_is_used_only_when_absolute() {
    let p = Panel::new("xdg");
    let state = p.root.join("other");
    let theirs = state.join("omarchy/agents/usage");
    std::fs::create_dir_all(&theirs).unwrap();
    for d in ["", "omarchy", "omarchy/agents", "omarchy/agents/usage"] {
        chmod(&state.join(d), 0o755);
    }
    let with = |v: &str| {
        let mut e = p.app(Some("claude"), Some("1"));
        e.vars.push(("XDG_STATE_HOME".into(), v.into()));
        Env::new(e.vars, e.owner)
    };
    publish(
        &with(&state.display().to_string()),
        &fixture(),
        &FIVE,
        at(NOW),
    );
    assert!(theirs.join("hearthwire-claude.json").exists());
    assert!(state.join("hearthwire/bar/usage.json").exists());
    assert!(p.ours().is_empty() && !p.bar_path().exists());
    publish(&with("relative/state"), &fixture(), &FIVE, at(NOW));
    assert_eq!(p.ours(), ["hearthwire-claude.json"]);
    assert!(p.bar_path().exists());
}

/// P = claude,codex,grok; R = claude,codex,cursor; S = claude only.
#[test]
fn records_of_providers_outside_this_run_are_kept() {
    let p = Panel::new("retention");
    for id in ["claude", "codex", "grok", "devin"] {
        write(&p.usage.join(format!("hearthwire-{id}.json")), b"old");
    }
    let mut s = fixture();
    s.reports.truncate(1);
    let run = [ProviderId::Claude, ProviderId::Codex, ProviderId::Cursor];
    publish(&p.app(Some("claude,codex,grok"), None), &s, &run, at(NOW));
    assert_eq!(p.ours(), ["hearthwire-claude.json", "hearthwire-grok.json"]);
    assert_eq!(p.record("claude"), expected("claude"));
    assert_eq!(p.record("grok"), "old");
    // A provider outside this run is never written, even when the snapshot holds it.
    let p = Panel::new("retention-2");
    publish(
        &p.app(Some("cursor"), None),
        &fixture(),
        &[ProviderId::Claude],
        at(NOW),
    );
    assert!(p.ours().is_empty());
}

/// One provider that can't be written loses its old record and never stops the others.
#[test]
fn a_record_that_cannot_be_written_never_stops_the_others() {
    let p = Panel::new("one-odd");
    std::fs::create_dir(p.usage.join("hearthwire-claude.json")).unwrap();
    write(&p.usage.join("hearthwire-cursor.json"), b"old");
    let mut s = fixture();
    // Cursor: so many accounts that the record passes 16 KiB.
    let long = "W".repeat(64);
    let many = report(
        ProviderId::Cursor,
        Status::Ok,
        vec![window(M::TotalUsage, &long, 1.0, Some(NOW)); 16],
    );
    s.reports.retain(|r| r.provider != ProviderId::Cursor);
    s.reports.extend(vec![many; 12]);
    publish(
        &p.app(Some("claude,cursor,devin"), None),
        &s,
        &FIVE,
        at(NOW),
    );
    assert_eq!(p.record("devin"), expected("devin"));
    assert!(!p.usage.join("hearthwire-cursor.json").exists());
    assert_eq!(
        tree(&p.usage),
        [
            "claude.json",
            "hearthwire-claude.json",
            "hearthwire-devin.json"
        ],
        "no temporary stays"
    );
}

#[test]
fn a_record_has_at_most_sixteen_limits() {
    let r = report(
        ID,
        Status::Ok,
        vec![window(M::Session, "Session", 1.0, None); 40],
    );
    let j = record(ID, &[&r], at(NOW)).unwrap();
    assert_eq!(j.get("limits").and_then(J::as_arr).unwrap().len(), 16);
}

#[test]
fn a_tier_is_a_fixed_one_or_other() {
    for (plan, want) in [
        ("Max 20x", "Max"),
        ("Max", "Max"),
        ("Pro 5x", "Pro"),
        ("  pro   ", "Pro"),
        ("Individual Pro", "Pro"),
        ("individual_pro", "Pro"),
        ("prolite", "Pro"),
        ("Pro+", "Pro"),
        ("Free", "Free"),
        ("hobby", "Free"),
        ("Plus", "Plus"),
        ("Go", "Go"),
        ("Individual", "Individual"),
        ("Team", "Team"),
        ("Teams", "Team"),
        ("Business", "Business"),
        ("Enterprise", "Enterprise"),
        ("Edu", "Edu"),
        ("Ultra", "Ultra"),
        ("SuperGrok", "SuperGrok"),
        ("supergrok heavy", "SuperGrok"),
        ("Acme Corp", "Other"),
        ("Team Acme Corp", "Other"),
        ("Pro & Co", "Other"),
        ("20x", "Other"),
        ("Max 2000x", "Other"),
        ("", ""),
        ("   ", ""),
    ] {
        assert_eq!(tier(Some(plan)), want, "{plan:?}");
    }
    assert_eq!(tier(Some(&"x".repeat(200))), "Other");
    assert_eq!(tier(None), "");
}

#[test]
fn captions_are_spelled_as_omarchy_does() {
    for (given, want) in [
        ("Session · 5h", "Session (5-hour)"),
        ("Weekly · 7d", "Weekly (7-day)"),
        ("Spark Weekly · 7d", "Spark Weekly (7-day)"),
        ("Session · 1234h", "Session · 1234h"),
        ("Session · 5m", "Session · 5m"),
        ("Session · h", "Session · h"),
        ("Session · ", "Session · "),
        ("5 · 5h", "5 · 5h"),
        ("Session · 5é", "Session · 5é"),
        ("Weekly", "Weekly"),
    ] {
        assert_eq!(caption(given), want);
    }
}

/// No `<`, `>`, `&`, quote, backslash or control character reaches either file.
#[test]
fn strings_outside_the_charset_are_replaced() {
    for bad in [
        "<i>x</i>",
        "a&b",
        "say \"hi\"",
        "it's",
        "back\\slash",
        "café",
        "a·b",
    ] {
        let r = report(ID, Status::Ok, vec![window(M::Sonnet, bad, 50.0, None)]);
        let j = record(ID, &[&r], at(NOW)).unwrap();
        let limits = j.get("limits").and_then(J::as_arr).unwrap();
        assert_eq!(text(&limits[0], "label"), "Limit", "{bad}");
        let j = bar_content(&snapshot(vec![r]), at(NOW)).unwrap();
        assert_eq!(text(&j, "tooltip"), "Claude Code: limit 50%", "{bad}");
    }
    assert_eq!(plain("a\nb", "x"), "x");
    assert_eq!(plain(&"y".repeat(65), "x"), "x");
    // The fixed names and texts are plain too (the stale line has an apostrophe).
    for id in ProviderId::ALL {
        assert!(is_plain(id.entry().display_name));
    }
    assert!(is_plain(AUTH_HELP) && is_plain(BAR_EMPTY));
}

/// Plan §7: the title comes from the window's kind, never from its text.
#[test]
fn a_title_names_only_session_weekly_and_monthly() {
    for (metric, want) in [
        (M::Session, Some("Session")),
        (M::Weekly, Some("Weekly")),
        (M::TotalUsage, Some("Monthly")),
        (M::Credits, Some("Monthly")),
        (M::Daily, None),
        (M::Sonnet, None),
        (M::ClaudePoolWeekly, None),
        (M::ExtraUsage, None),
    ] {
        assert_eq!(title(&window(metric, "Session", 1.0, None)), want);
    }
}

/// Plan §7: status and help text per state; a retry is never advised.
#[test]
fn states_have_fixed_texts() {
    use FailureKind as F;
    let stale_line = STALE_HELP;
    for (status, kind, kept, want, help) in [
        (Status::Ok, None, false, "", ""),
        (Status::Paused, None, false, "Limits paused", AUTH_HELP),
        (
            Status::Paused,
            Some(F::Authentication),
            true,
            "Limits paused",
            AUTH_HELP,
        ),
        (
            Status::Unauthenticated,
            None,
            false,
            "Sign-in expired",
            AUTH_HELP,
        ),
        (
            Status::Error,
            Some(F::Authentication),
            false,
            "Sign-in expired",
            AUTH_HELP,
        ),
        (
            Status::Error,
            Some(F::Transient),
            true,
            "Claude Code limits unavailable",
            stale_line,
        ),
        (
            Status::RateLimited,
            Some(F::RateLimited),
            false,
            "Claude Code limits unavailable",
            "",
        ),
        (
            Status::Error,
            Some(F::NotShared),
            false,
            "Claude Code limits unavailable",
            "",
        ),
        (
            Status::NotInstalled,
            None,
            false,
            "Claude Code limits unavailable",
            "",
        ),
    ] {
        let r = Report {
            failure_kind: kind,
            stale: kept,
            fetched_at: Some(at(NOW)),
            ..report(ID, status, vec![window(M::Weekly, "Weekly", 1.0, None)])
        };
        let j = record(ID, &[&r], at(NOW)).unwrap();
        assert_eq!(text(&j, "usageStatusText"), want, "{status:?}");
        assert_eq!(text(&j, "authHelpText"), help, "{status:?}");
        assert_eq!(j.get("limitsStale"), Some(&J::Bool(kept)));
        assert_eq!(j.get("ready"), Some(&J::Bool(status == Status::Ok)));
        assert_eq!(j.get("retryAdvised"), Some(&J::Bool(false)));
    }
}

/// Claude's 15-minute read pace never looks stale; past 20 minutes it is.
#[test]
fn a_reading_is_stale_after_twenty_minutes() {
    let aged = |secs: i64, micros: u32, status| {
        let r = Report {
            fetched_at: Some(at(NOW - secs)),
            ..report(ID, status, vec![])
        };
        is_stale(&r, Timestamp::from_unix(NOW, micros).unwrap())
    };
    assert!(!aged(0, 0, Status::Ok));
    assert!(!aged(15 * 60, 0, Status::Ok));
    assert!(!aged(20 * 60, 0, Status::Ok));
    assert!(aged(20 * 60, 1, Status::Ok));
    assert!(aged(20 * 60 + 1, 0, Status::Ok));
    assert!(!aged(-60, 0, Status::Ok), "a clock that went back");
    assert!(!aged(9999, 0, Status::Error));
    assert!(!is_stale(&report(ID, Status::Ok, vec![]), at(NOW)));
}

fn two_accounts() -> Snapshot {
    let mut work = report(
        ID,
        Status::Paused,
        vec![window(M::Weekly, "Weekly · 7d", 10.0, None)],
    );
    work.account.primary = false;
    work.stale = true;
    work.fetched_at = Some(at(NOW - 3600));
    let mut main = report(
        ID,
        Status::Ok,
        vec![window(M::Weekly, "Weekly · 7d", 90.0, None)],
    );
    main.fetched_at = Some(at(NOW));
    // The primary one is not the first here.
    snapshot(vec![work, main])
}

/// Two or more accounts: `accounts`, the top level is the primary one, and no account name.
#[test]
fn accounts_are_listed_only_when_there_are_two() {
    let s = two_accounts();
    let own: Vec<&Report> = s.reports.iter().collect();
    let j = record(ID, &own, at(NOW)).unwrap();
    assert_eq!(j.get("ready"), Some(&J::Bool(true)));
    let all = j.ascii();
    let tail = concat!(
        r#""hasPromptStats":false,"accounts":["#,
        r#"{"label":"Account 1","limits":[{"label":"Weekly (7-day)","percent":0.1,"resetsAt":"","title":"Weekly"}],"#,
        r#""stale":true,"fetchedAt":1796038496000,"usageStatusText":"Limits paused","#,
        r#""authHelpText":"Sign in with the provider CLI, then Hearthwire shows its limits here."},"#,
        r#"{"label":"Account 2","limits":[{"label":"Weekly (7-day)","percent":0.9,"resetsAt":"","title":"Weekly"}],"#,
        r#""stale":false,"fetchedAt":1796042096000,"usageStatusText":"","authHelpText":""}]}"#
    );
    assert!(all.ends_with(tail), "{all}");
    assert!(!all.contains("SENTINEL") && !all.contains("0123456789ab"));
    let one = record(ID, &own[..1], at(NOW)).unwrap();
    assert!(one.get("accounts").is_none());
    // The bar shows the primary account.
    let bar = bar_content(&s, at(NOW)).unwrap();
    assert_eq!(text(&bar, "tooltip"), "Claude Code: Weekly (7-day) 90%");
    assert_eq!(text(&bar, "text"), "90%");
}

// --- clear, stale ------------------------------------------------------------------------

#[test]
fn clear_removes_ours_but_the_kept_ones() {
    let p = Panel::new("clear");
    let stay = [
        "hearthwire-notes.json",
        "hearthwire-claude.json.bak",
        ".claude.json.0123456789abcdef.tmp",
        ".hearthwire-claude.json.0123.tmp",
        ".hearthwire-Claude.json.0123456789abcdef.tmp",
    ];
    for f in stay {
        write(&p.usage.join(f), b"x");
    }
    for id in ["claude", "codex", "grok"] {
        write(&p.usage.join(format!("hearthwire-{id}.json")), b"x");
    }
    let temporary = p.usage.join(".hearthwire-codex.json.0123456789abcdef.tmp");
    write(&temporary, b"x");
    // Both front ends, and any or no list variable.
    let env = p.with(Some("plasma"), Some("none"), None);
    assert_eq!(
        clear(&[ProviderId::Grok], &env).unwrap().text(),
        r#"{"ok":true,"removed":2}"#
    );
    assert!(!temporary.exists());
    let mut want: Vec<&str> = stay.to_vec();
    want.extend(["claude.json", "hearthwire-grok.json"]);
    want.sort_unstable();
    assert_eq!(tree(&p.usage), want);
    assert_eq!(
        clear(&[], &p.app(None, None)).unwrap().text(),
        r#"{"ok":true,"removed":1}"#
    );
}

/// The numbers, their times and the status stay; Omarchy's records are never touched.
#[test]
fn stale_marks_our_records_and_keeps_the_numbers() {
    let p = Panel::new("stale");
    let env = p.app(Some("claude,codex,cursor,copilot,devin"), None);
    let mut s = fixture();
    s.reports[0].fetched_at = Some(at(NOW));
    publish(&env, &s, &FIVE, at(NOW));
    let before = p.record("claude");
    assert!(before.contains(r#""limitsStale":false"#));
    let cursor = p.record("cursor");
    // Claude, Codex and Devin hold numbers.
    assert_eq!(stale(&env).unwrap().text(), r#"{"ok":true,"marked":3}"#);
    let help = |line: &str| format!(r#""authHelpText":"{line}""#);
    let want = before
        .replace(r#""limitsStale":false"#, r#""limitsStale":true"#)
        .replace(&help(""), &help(STALE_HELP));
    assert_eq!(p.record("claude"), want);
    assert_eq!(mode(&p.usage.join("hearthwire-claude.json")), 0o600);
    assert_eq!(p.record("cursor"), cursor, "no numbers, nothing to mark");
    assert_eq!(
        std::fs::read(p.usage.join("claude.json")).unwrap(),
        OMARCHY_RECORD
    );
    // Again: nothing changes.
    assert_eq!(stale(&env).unwrap().text(), r#"{"ok":true,"marked":0}"#);
    // Every account too; a sign-in line stays.
    publish(&env, &two_accounts(), &FIVE, at(NOW));
    assert_eq!(stale(&env).unwrap().text(), r#"{"ok":true,"marked":1}"#);
    let j = parse(p.record("claude").as_bytes(), 8, Repeats::Refuse).unwrap();
    let accounts = j.get("accounts").and_then(J::as_arr).unwrap();
    assert!(
        accounts
            .iter()
            .all(|a| a.get("stale") == Some(&J::Bool(true)))
    );
    assert_eq!(text(&accounts[0], "authHelpText"), AUTH_HELP);
    assert_eq!(text(&accounts[1], "authHelpText"), STALE_HELP);
}

/// A record 1.3.x wrote (no `title`) is marked; anything not a record of ours is left.
#[test]
fn stale_reads_a_1x_record_and_leaves_what_is_not_ours() {
    let one_x = concat!(
        r#"{"schemaVersion":1,"id":"hearthwire-codex","name":"Codex (Hearthwire)","#,
        r#""updatedAt":"2026-11-30T12:34:56Z","ready":true,"tierLabel":"Plus","#,
        r#""limits":[{"label":"Weekly (7-day)","percent":0.5,"resetsAt":""}],"limitsStale":false,"#,
        r#""limitsFetchedAt":1796042096000,"retryAdvised":false,"usageStatusText":"","authHelpText":"","#,
        r#""hasLocalStats":false,"hasPromptStats":false}"#
    );
    let p = Panel::new("stale-1x");
    let file = p.usage.join("hearthwire-codex.json");
    write(&file, one_x.as_bytes());
    assert_eq!(stale(&p.env).unwrap().text(), r#"{"ok":true,"marked":1}"#);
    let now = p.record("codex");
    assert!(now.contains(r#""percent":0.5"#) && now.contains(r#""limitsStale":true"#));
    let huge = format!("{one_x}{}", " ".repeat(17 * 1024));
    let deep = one_x.replace("[{", &"[".repeat(40));
    for odd in [
        "",
        "{}",
        "[]",
        "not json",
        huge.as_str(),
        deep.as_str(),
        &one_x.replace("hearthwire-codex", "hearthwire-claude"),
        &one_x.replace(r#""schemaVersion":1"#, r#""schemaVersion":2"#),
        &one_x.replace(r#""tierLabel""#, r#""other""#),
    ] {
        write(&file, odd.as_bytes());
        assert_eq!(stale(&p.env).unwrap().text(), r#"{"ok":true,"marked":0}"#);
        assert_eq!(std::fs::read(&file).unwrap(), odd.as_bytes());
    }
}

// --- the bar file ------------------------------------------------------------------------

#[test]
fn the_bar_file_from_the_fixture() {
    let p = Panel::new("bar");
    publish(&p.app(None, Some("1")), &fixture(), &FIVE, at(NOW));
    assert_eq!(
        std::fs::read_to_string(p.bar_path()).unwrap(),
        concat!(
            r#"{"format":"hearthwire-bar","version":1,"updatedAt":"2026-11-30T12:34:56Z","text":"100%","#,
            r#""tooltip":"Claude Code: Session (5-hour) 42%, Weekly (7-day) 89%\nCodex: limit 100%\n"#,
            r#"Cursor: Sign-in expired\nGitHub Copilot: Sign-in expired\nDevin: Daily 0%, limit 60%","#,
            r#""class":"critical"}"#
        )
    );
    assert_eq!(mode(&p.bar_path()), 0o600);
    let folder = p.bar_path().parent().unwrap().to_path_buf();
    assert_eq!(mode(&folder), 0o700);
    assert_eq!(mode(folder.parent().unwrap()), 0o700);
    assert!(p.ours().is_empty(), "the bar is not tied to the panel list");
}

#[test]
fn the_bands() {
    for (used, shown, class) in [
        (84.4, "84%", "warn"),
        (84.5, "85%", "critical"),
        (59.4, "59%", "normal"),
        (59.5, "60%", "warn"),
        (0.0, "0%", "normal"),
        (100.0, "100%", "critical"),
        (250.0, "100%", "critical"),
        (-3.0, "0%", "normal"),
    ] {
        let r = report(
            ID,
            Status::Ok,
            vec![window(M::Weekly, "Weekly", used, None)],
        );
        let j = bar_content(&snapshot(vec![r]), at(NOW)).unwrap();
        assert_eq!((text(&j, "text"), text(&j, "class")), (shown, class));
        assert_eq!(text(&j, "tooltip"), format!("Claude Code: Weekly {shown}"));
    }
    assert_eq!((WARN, CRITICAL), (60, 85));
}

#[test]
fn the_bar_without_data() {
    let failed = Report {
        failure_kind: Some(FailureKind::InvalidResponse),
        ..report(ID, Status::Error, vec![])
    };
    for (reports, tooltip) in [
        (vec![], "Hearthwire: no usage yet"),
        (
            vec![report(ID, Status::Ok, vec![])],
            "Claude Code: no usage yet",
        ),
        (vec![failed], "Claude Code: Usage limits unavailable"),
        (
            vec![report(ID, Status::Paused, vec![])],
            "Claude Code: Limits paused",
        ),
    ] {
        let j = bar_content(&snapshot(reports), at(NOW)).unwrap();
        assert_eq!(text(&j, "tooltip"), tooltip);
        assert_eq!((text(&j, "text"), text(&j, "class")), ("", "none"));
    }
}

/// Lines go from the end until the file fits; the highest percent still counts them all.
#[test]
fn the_bar_file_stays_within_4_kib() {
    let long = "W".repeat(64);
    let windows: Vec<Window> = (0..16)
        .map(|i| window(M::Weekly, &long, 10.0 * f64::from(i), None))
        .collect();
    let s = snapshot(
        ProviderId::ALL
            .into_iter()
            .map(|id| report(id, Status::Ok, windows.clone()))
            .collect(),
    );
    let p = Panel::new("bar-cap");
    publish(&p.app(None, Some("1")), &s, &ProviderId::ALL, at(NOW));
    assert!(std::fs::metadata(p.bar_path()).unwrap().len() <= 4096);
    let j = p.bar();
    assert_eq!(text(&j, "text"), "100%");
    let lines = text(&j, "tooltip").split('\n').count();
    assert!((2..7).contains(&lines), "{lines}");
    assert!(text(&j, "tooltip").starts_with("Claude Code: "));
}

#[test]
fn an_open_state_folder_is_made_private_and_a_link_never_followed() {
    let state = |p: &Panel| p.root.join("home/.local/state/hearthwire");
    let p = Panel::new("bar-open");
    std::fs::create_dir_all(state(&p).join("bar")).unwrap();
    chmod(&state(&p), 0o755);
    chmod(&state(&p).join("bar"), 0o777);
    publish(&p.app(None, Some("1")), &fixture(), &FIVE, at(NOW));
    assert_eq!(mode(&state(&p)), 0o700);
    assert_eq!(mode(&state(&p).join("bar")), 0o700);
    assert!(p.bar_path().exists());
    for linked in ["hearthwire", "hearthwire/bar"] {
        let p = Panel::new("bar-link");
        let elsewhere = p.root.join("elsewhere");
        std::fs::create_dir_all(&elsewhere).unwrap();
        let name: PathBuf = p.root.join("home/.local/state").join(linked);
        std::fs::create_dir_all(name.parent().unwrap()).unwrap();
        symlink(&elsewhere, &name).unwrap();
        publish(&p.app(None, Some("1")), &fixture(), &FIVE, at(NOW));
        assert!(tree(&elsewhere).is_empty(), "{linked}");
    }
    // A linked bar file is replaced, its target untouched.
    let p = Panel::new("bar-file-link");
    let target = p.root.join("target");
    write(&target, b"theirs");
    std::fs::create_dir_all(state(&p).join("bar")).unwrap();
    symlink(&target, p.bar_path()).unwrap();
    publish(&p.app(None, Some("1")), &fixture(), &FIVE, at(NOW));
    assert_eq!(std::fs::read(&target).unwrap(), b"theirs");
    assert!(is_regular(&p.bar_path()));
}

fn is_regular(p: &Path) -> bool {
    std::fs::symlink_metadata(p).unwrap().is_file()
}

#[test]
fn a_bar_temporary_left_behind_is_cleared() {
    let p = Panel::new("bar-temporary");
    let folder = p.bar_path().parent().unwrap().to_path_buf();
    write(&folder.join(".usage.json.0123456789abcdef.tmp"), b"x");
    write(&folder.join("notes.txt"), b"x");
    publish(&p.app(None, Some("1")), &fixture(), &FIVE, at(NOW));
    assert_eq!(tree(&folder), ["notes.txt", "usage.json"]);
}
