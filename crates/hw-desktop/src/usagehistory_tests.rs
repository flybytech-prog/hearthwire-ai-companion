//! 1.x tests/test_usagehistory.py.
use super::*;
use crate::testkit::{Fake, as_stranger, home_env, mode, scratch, tree, write};
use std::os::unix::fs::{MetadataExt, symlink};
use std::path::PathBuf;
use std::time::Duration;

const HOUR: i64 = 3600;
const NOW: i64 = 1_793_923_829;
const BUCKET: i64 = NOW - NOW % HOUR;
const FILE: &str = "applet-7.json";

struct Fx {
    root: PathBuf,
    env: Env,
}

fn fx(tag: &str) -> Fx {
    let root = scratch(tag);
    let env = home_env(&root, &[]);
    Fx { root, env }
}

/// A stored file as 1.x writes it.
type Series<'a> = (&'a str, &'a str, &'a [(i64, i64)]);

fn text(series: &[Series<'_>]) -> String {
    let one = |(p, m, points): &(&str, &str, &[(i64, i64)])| {
        let points: Vec<String> = points.iter().map(|(t, u)| format!("[{t},{u}]")).collect();
        format!(
            r#"{{"provider_id":"{p}","metric_id":"{m}","points":[{}]}}"#,
            points.join(",")
        )
    };
    let all: Vec<String> = series.iter().map(one).collect();
    format!(r#"{{"history_version":1,"series":[{}]}}"#, all.join(","))
}

impl Fx {
    fn dir(&self) -> PathBuf {
        self.root.join("data/hearthwire/usage-history")
    }
    #[allow(clippy::needless_pass_by_value)] // Keeps the cases short.
    fn run_at(&self, now: i64, op: Operation) -> J {
        run(&op, &self.env, &Fake::at(now)).unwrap()
    }
    /// The reply's series as a stored file has them, or the error code, or `ok`.
    fn at(&self, now: i64, op: Operation) -> String {
        let r = self.run_at(now, op);
        if let Some(e) = r.get("error") {
            return e.as_str().unwrap().to_owned();
        }
        r.get("series").map_or("ok".into(), |s| {
            format!(r#"{{"history_version":1,"series":{}}}"#, s.text())
        })
    }
    fn record(&self, now: i64, sample: &str) -> String {
        self.at(now, Operation::Record(7, sample.into()))
    }
    fn read(&self, now: i64) -> String {
        self.at(now, Operation::Read(7))
    }
    fn put(&self, name: &str, data: impl AsRef<[u8]>) {
        write(&self.dir().join(name), data.as_ref());
    }
    fn stored(&self) -> String {
        std::fs::read_to_string(self.dir().join(FILE)).unwrap()
    }
    fn ino(&self) -> u64 {
        std::fs::metadata(self.dir().join(FILE)).unwrap().ino()
    }
}

#[test]
fn the_sample_grammar() {
    let good = parse_sample("claude.session=0,codex.weekly=100,grok.weekly=57,codex.credits=1");
    assert_eq!(
        good.unwrap().values().copied().collect::<Vec<_>>(),
        [0, 100, 1, 57]
    );
    let long = "a".repeat(33);
    for bad in [
        "",
        ",",
        "claude.session=5,",
        ",claude.session=5",
        "claude.session=5,,codex.weekly=1",
        "claude.session=101",
        "claude.session=05",
        "claude.session=-1",
        "claude.session=+1",
        "claude.session=1.5",
        "claude.session= 5",
        "claude.session=5 ",
        " claude.session=5",
        "claude.session=5\n",
        "claude.session=",
        "claude.session",
        "claude=5",
        ".session=5",
        "claude.=5",
        "Claude.session=5",
        "claude.Session=5",
        "claude.session=\u{665}",
        "claude-code.session=5",
        "claude.session=5;codex.weekly=1",
        "claude.extra_usage=5",
        "claude.spark=5",
        "nobody.session=5",
        "claude.session=5,claude.session=6",
        &format!("{long}.session=5"),
    ] {
        assert_eq!(parse_sample(bad), None, "{bad:?}");
    }
    // Every percentage of the catalog, and never money.
    let all: Vec<String> = ProviderId::ALL
        .iter()
        .flat_map(|p| p.entry().metrics.iter().map(move |m| (p, m)))
        .filter(|(_, m)| **m != MetricId::ExtraUsage)
        .map(|(p, m)| format!("{}.{}=1", p.as_str(), m.as_str()))
        .collect();
    assert_eq!(parse_sample(&all.join(",")).unwrap().len(), all.len());
    assert_eq!(parse_sample(&vec!["claude.session=1"; 65].join(",")), None);
}

/// The bytes are 1.x's, in both directions; everything is private.
#[test]
fn record_and_read_1xs_file() {
    let f = fx("uh-file");
    let r = f.run_at(NOW, Operation::Read(7));
    let empty =
        r#"{"ok":true,"history_version":1,"bucket_seconds":3600,"now":1793923829,"series":[]}"#;
    assert_eq!(r.text(), empty);
    assert!(tree(&f.root.join("data")).is_empty(), "read makes nothing");
    let want = text(&[
        ("claude", "session", &[(BUCKET, 40)]),
        ("codex", "weekly", &[(BUCKET, 7)]),
    ]);
    assert_eq!(f.record(NOW, "codex.weekly=7,claude.session=40"), want);
    assert_eq!(f.stored(), want);
    assert_eq!(f.read(NOW), want);
    assert_eq!(tree(&f.dir()), [FILE, LOCK]);
    assert_eq!((mode(&f.dir()), mode(&f.dir().join(FILE))), (0o700, 0o600));
    assert_eq!(mode(&f.dir().join(LOCK)), 0o600);
    // Another file of 1.x's.
    let old = text(&[("devin", "daily", &[(BUCKET - HOUR, 3), (BUCKET, 4)])]);
    f.put("applet-9.json", &old);
    assert_eq!(f.at(NOW, Operation::Read(9)), old);
}

#[test]
fn buckets_order_and_seven_days() {
    let f = fx("uh-buckets");
    f.record(BUCKET, "claude.session=10,devin.daily=3");
    f.record(BUCKET + HOUR - 1, "claude.session=20");
    let ino = f.ino();
    f.record(BUCKET + HOUR - 1, "claude.session=20");
    assert_eq!(f.ino(), ino, "nothing to write");
    assert_eq!(
        f.record(BUCKET + HOUR, "claude.session=30"),
        text(&[
            ("claude", "session", &[(BUCKET, 20), (BUCKET + HOUR, 30)]),
            ("devin", "daily", &[(BUCKET, 3)]),
        ])
    );
    let g = fx("uh-week");
    for h in 0..200 {
        g.record(BUCKET + h * HOUR, &format!("claude.session={}", h % 101));
    }
    let now = BUCKET + 199 * HOUR;
    let ino = g.ino();
    let r = g.run_at(now + 5, Operation::Read(7));
    let points = r.get("series").unwrap().as_arr().unwrap()[0].get("points");
    let points = points.unwrap().as_arr().unwrap();
    assert_eq!(points.len(), 169);
    assert_eq!(points[0].as_arr().unwrap()[0], J::Int(now - 168 * HOUR));
    assert_eq!(g.ino(), ino, "a read within the hour writes nothing");
}

#[test]
fn a_file_that_is_not_ours_counts_as_empty() {
    let f = fx("uh-corrupt");
    let one = text(&[("claude", "session", &[(BUCKET, 5)])]);
    for bad in [
        String::new(),
        "not json".into(),
        "[]".into(),
        r#"{"history_version":2,"series":[]}"#.into(),
        r#"{"history_version":true,"series":[]}"#.into(),
        r#"{"history_version":1}"#.into(),
        r#"{"history_version":1,"series":{}}"#.into(),
        r#"{"history_version":1,"series":[],"extra":1}"#.into(),
        r#"{"history_version":1,"history_version":1,"series":[]}"#.into(),
        one.replace(",5]", ",NaN]"),
        one.clone() + &" ".repeat(256 * 1024 + 1 - one.len()),
    ] {
        f.put(FILE, &bad);
        assert_eq!(f.read(NOW), text(&[]), "{bad:.60}");
        assert!(!f.dir().join(FILE).exists(), "nothing usable: deleted");
        f.put(FILE, &bad);
        assert_eq!(f.record(NOW, "claude.session=5"), one);
        assert_eq!(f.stored(), one);
    }
    f.put(FILE, one.clone() + &" ".repeat(256 * 1024 - one.len()));
    assert_eq!(f.read(NOW), one, "exactly the cap");
    // Odd points and unknown series are skipped, and future points.
    let odd = format!(
        r#"{{"history_version":1,"series":[{{"provider_id":"claude","metric_id":"session","points":[[{BUCKET},1],[{a},101],[{b},true],[{c},5],[{d},1.0],[{e}],"x",[{g},9],[{h},2]]}},{{"provider_id":"claude","metric_id":"extra_usage","points":[[{BUCKET},1]]}},{{"provider_id":["claude"],"metric_id":"session","points":[[{BUCKET},1]]}},{{"provider_id":"gone","metric_id":"session","points":[[{BUCKET},1]]}},"junk"]}}"#,
        a = BUCKET - HOUR,
        b = BUCKET - 2 * HOUR,
        c = BUCKET - 1,
        d = BUCKET - 3 * HOUR,
        e = BUCKET - 4 * HOUR,
        g = BUCKET - 5 * HOUR,
        h = BUCKET + HOUR,
    );
    f.put(FILE, &odd);
    let want = text(&[("claude", "session", &[(BUCKET - 5 * HOUR, 9), (BUCKET, 1)])]);
    assert_eq!(f.read(NOW), want);
    assert_eq!(f.stored(), want, "and pruned on disk");
}

#[test]
fn a_bad_sample_or_the_former_names_data_makes_nothing() {
    let f = fx("uh-bad");
    assert_eq!(f.record(NOW, "claude.session=500"), "bad-sample");
    assert!(tree(&f.root.join("data")).is_empty());
    std::fs::create_dir(f.root.join("data").join(base::FORMER_NAME)).unwrap();
    assert_eq!(f.record(NOW, "claude.session=5"), "legacy-data");
    assert_eq!(tree(&f.root.join("data")), [base::FORMER_NAME]);
}

#[test]
fn an_unsafe_place_is_refused() {
    let f = fx("uh-places");
    let away = f.root.join("elsewhere");
    std::fs::create_dir_all(&away).unwrap();
    std::fs::create_dir_all(f.root.join("data/hearthwire")).unwrap();
    symlink(&away, f.dir()).unwrap();
    let all = |f: &Fx| {
        [
            f.record(NOW, "claude.session=1"),
            f.read(NOW),
            f.at(NOW, Operation::Clear(7)),
            f.at(NOW, Operation::ClearAll),
        ]
    };
    assert_eq!(all(&f), ["symlink"; 4]);
    assert!(tree(&away).is_empty() && f.dir().is_symlink());
    std::fs::remove_file(f.dir()).unwrap();
    write(&f.dir(), b"x");
    assert_eq!(all(&f), ["not-directory"; 4]);
    std::fs::remove_dir_all(f.root.join("data/hearthwire")).unwrap();
    symlink(&away, f.root.join("data/hearthwire")).unwrap();
    assert_eq!(all(&f), ["symlink"; 4]);
    for name in [FILE, LOCK] {
        let g = fx("uh-link");
        g.record(NOW, "claude.session=1");
        write(&g.root.join("precious"), b"keep");
        std::fs::remove_file(g.dir().join(name)).unwrap();
        symlink(g.root.join("precious"), g.dir().join(name)).unwrap();
        assert_eq!(g.record(NOW, "claude.session=2"), "symlink", "{name}");
        assert_eq!(std::fs::read(g.root.join("precious")).unwrap(), b"keep");
        // A clear unlinks a linked file, never its target; a linked lock refuses it.
        let want = if name == FILE { "ok" } else { "symlink" };
        assert_eq!(g.at(NOW, Operation::Clear(7)), want);
        assert_eq!(std::fs::read(g.root.join("precious")).unwrap(), b"keep");
    }
    let g = fx("uh-stranger");
    g.record(NOW, "claude.session=1");
    let theirs = Fx {
        root: g.root.clone(),
        env: as_stranger(&g.env),
    };
    assert_eq!(all(&theirs), ["not-owned"; 4]);
    let dir = folder(&g.env, false).unwrap().unwrap();
    let other = dir.expecting(theirs.env.owner).unwrap();
    assert_eq!(read_file(&other, FILE), refuse("not-owned"));
}

#[test]
fn a_held_lock() {
    let f = fx("uh-lock");
    let old = [(BUCKET - 200 * HOUR, 1), (BUCKET - HOUR, 2)];
    f.put(FILE, text(&[("claude", "session", &old)]));
    write(&f.dir().join(LOCK), b"");
    let held = std::fs::File::open(f.dir().join(LOCK)).unwrap();
    held.lock().unwrap();
    let busy = |op: Operation| {
        let sys = Fake::at(NOW);
        let start = sys.mono.get();
        let r = run(&op, &f.env, &sys).unwrap();
        let waited = sys.mono.get() - start;
        assert!(waited >= Duration::from_secs(2) && waited < Duration::from_millis(2200));
        r.get("error").and_then(J::as_str).map(str::to_owned)
    };
    for op in [
        Operation::Record(7, "claude.session=2".into()),
        Operation::Clear(7),
        Operation::ClearAll,
    ] {
        assert_eq!(busy(op).as_deref(), Some("busy"));
    }
    // A read replies all the same; the pruning waits for the next one.
    assert_eq!(busy(Operation::Read(7)), None);
    assert_eq!(f.stored(), text(&[("claude", "session", &old)]));
    drop(held);
    let kept = text(&[("claude", "session", &old[1..])]);
    assert_eq!((f.read(NOW), f.stored()), (kept.clone(), kept));
}

#[test]
fn a_read_with_nothing_to_prune_takes_no_lock() {
    let f = fx("uh-nolock");
    f.record(NOW, "claude.session=1");
    std::fs::remove_file(f.dir().join(LOCK)).unwrap();
    f.read(NOW + 60);
    assert_eq!(tree(&f.dir()), [FILE]);
    // A week later nothing is left, so the file goes.
    assert_eq!(f.read(BUCKET + 169 * HOUR), text(&[]));
    assert_eq!(tree(&f.dir()), [LOCK]);
}

#[test]
fn leftovers_and_the_early_builds_file() {
    let f = fx("uh-left");
    f.record(NOW, "claude.session=1");
    for n in [
        "history.json.0123456789abcdef.tmp",
        "applet-7.json.0123456789abcdef.tmp",
        "applet-12.json.fedcba9876543210.tmp",
        "applet-07.json.0123456789abcdef.tmp", // Not a name of ours.
    ] {
        f.put(n, "junk");
    }
    f.put(FORMER_FILE, text(&[("claude", "session", &[(BUCKET, 50)])]));
    f.record(NOW, "claude.session=2");
    assert_eq!(
        tree(&f.dir()),
        [
            "applet-07.json.0123456789abcdef.tmp",
            FILE,
            FORMER_FILE,
            LOCK
        ]
    );
    assert_eq!(f.at(NOW, Operation::Read(8)), text(&[]), "never read");
}

#[test]
fn clear_is_per_widget_unless_all() {
    let f = fx("uh-clear");
    for op in [Operation::Clear(7), Operation::ClearAll] {
        assert_eq!(f.at(NOW, op), "ok");
        assert!(tree(&f.root.join("data")).is_empty(), "makes nothing");
    }
    let rec = |n| f.at(NOW, Operation::Record(n, "claude.session=1".into()));
    rec(7);
    rec(12);
    f.put(FORMER_FILE, "x");
    assert_eq!(f.at(NOW, Operation::Clear(7)), "ok");
    assert_eq!(tree(&f.dir()), ["applet-12.json", LOCK]);
    assert_eq!(f.at(NOW, Operation::Clear(12)), "ok");
    assert_eq!(
        tree(&f.root.join("data")),
        ["hearthwire"],
        "only the lock was left"
    );
    rec(7);
    f.put("keep-me", "x");
    f.at(NOW, Operation::Clear(7));
    assert_eq!(tree(&f.dir()), [LOCK, "keep-me"]);
    rec(1);
    assert_eq!(f.at(NOW, Operation::ClearAll), "ok");
    assert_eq!(tree(&f.root.join("data")), ["hearthwire"]);
}

/// The front end's own ids only; the app never clears every widget's.
#[test]
fn the_front_ends_ids() {
    let f = fx("uh-app");
    let big = 1u64 << 31;
    let all = |id| {
        [
            Operation::Read(id),
            Operation::Record(id, "claude.session=1".into()),
            Operation::Clear(id),
        ]
    };
    for op in all(big) {
        assert_eq!(f.at(NOW, op), "applet-not-found");
    }
    let app = Fx {
        env: home_env(&f.root, &[("HEARTHWIRE_FRONTEND", "app")]),
        root: f.root.clone(),
    };
    for op in all(7).into_iter().chain([Operation::ClearAll]) {
        assert_eq!(app.at(NOW, op), "applet-not-found");
    }
    assert!(tree(&f.root.join("data")).is_empty());
    app.at(NOW, Operation::Record(big, "claude.session=1".into()));
    assert_eq!(tree(&f.dir()), ["applet-2147483648.json", LOCK]);
    assert_eq!(file_name(0), refuse("applet-not-found"));
    assert_eq!(file_name(big + 1), refuse("applet-not-found"));
}
