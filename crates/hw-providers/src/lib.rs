//! hw-providers: one module per provider on a shared base (plan §2.1). Protected from
//! 035 on (plan §4.3); 037 edits it with the user's go (037 decision 2).
//!
//! 037a: the shared base, the last-good cache, other tools' files, the refresh rule
//! (fail closed), Claude and Codex. 037b: Grok, Cursor (with the CLI `auth.json`, never
//! written in any mode) and Copilot. 037c: Devin (read-only), Antigravity only through
//! its official CLI `agy` (run isolated by `hw_core::program`), and several accounts per
//! provider (the env homes, the default home, Omarchy's registry: `registry.rs`).
//!
//! Nothing here prints: every outcome is a `Reading` with a vocabulary sentence.
#![forbid(unsafe_code)]

pub mod antigravity;
pub mod base;
pub mod cache;
pub mod claude;
pub mod codex;
pub mod copilot;
pub mod ctx;
pub mod cursor;
pub mod devin;
pub mod grok;
pub mod ojson;
pub mod pacing;
pub mod parse;
pub mod refresh;
pub mod registry;
pub mod run;
pub mod sha256;

#[cfg(test)]
pub(crate) mod testkit;

/// 036 review I1 / 037 slice 2, pinned on the sources: `PrivateDir` (which resets folder
/// modes to 0700 and refuses links) is only used on Hearthwire's own folders (the cache
/// below `cache_home()`, pacing below `runtime_dir()`); other tools' files are only read
/// and replaced through `hw_core::foreign`; nothing here writes, chmods or creates a file
/// by any other way.
#[cfg(test)]
mod policy_tests {
    const SOURCES: &[(&str, &str)] = &[
        ("antigravity.rs", include_str!("antigravity.rs")),
        ("base.rs", include_str!("base.rs")),
        ("cache.rs", include_str!("cache.rs")),
        ("claude.rs", include_str!("claude.rs")),
        ("codex.rs", include_str!("codex.rs")),
        ("copilot.rs", include_str!("copilot.rs")),
        ("ctx.rs", include_str!("ctx.rs")),
        ("cursor.rs", include_str!("cursor.rs")),
        ("devin.rs", include_str!("devin.rs")),
        ("grok.rs", include_str!("grok.rs")),
        ("ojson.rs", include_str!("ojson.rs")),
        ("pacing.rs", include_str!("pacing.rs")),
        ("parse.rs", include_str!("parse.rs")),
        ("refresh.rs", include_str!("refresh.rs")),
        ("registry.rs", include_str!("registry.rs")),
        ("run.rs", include_str!("run.rs")),
        ("sha256.rs", include_str!("sha256.rs")),
    ];

    /// The code before the file's test module.
    fn code(src: &str) -> &str {
        src.find("#[cfg(test)]").map_or(src, |i| &src[..i])
    }

    /// 037a review L4: every module of the crate is in `SOURCES`, so a new provider
    /// module is scanned too (the test-only `testkit` comes after `#[cfg(test)]`).
    #[test]
    fn every_module_is_scanned() {
        let mut modules = Vec::new();
        for line in code(include_str!("lib.rs")).lines() {
            let words: Vec<&str> = line.split_whitespace().collect();
            if let Some(i) = words.iter().position(|w| *w == "mod") {
                let name = words.get(i + 1).and_then(|n| n.strip_suffix(';'));
                modules.push(format!("{}.rs", name.expect("mod <name>;")));
            }
        }
        for m in &modules {
            assert!(SOURCES.iter().any(|(f, _)| f == m), "{m} is not in SOURCES");
        }
        assert_eq!(
            modules.len(),
            SOURCES.len(),
            "SOURCES names a file that is no module"
        );
    }

    #[test]
    fn private_dir_only_on_our_own_folders() {
        let mut opens = 0;
        for (name, src) in SOURCES {
            let c = code(src);
            for bad in [
                "std::fs::write",
                "fs::write(",
                "File::create",
                "OpenOptions",
                "set_permissions",
                "create_dir",
                "remove_file",
                "rename(",
                "fchmod",
            ] {
                assert!(!c.contains(bad), "{name}: {bad}");
            }
            if c.contains("PrivateDir") {
                assert!(
                    ["cache.rs", "pacing.rs"].contains(name),
                    "{name}: PrivateDir outside the cache and pacing"
                );
            }
            for (i, _) in c.match_indices("PrivateDir::open(") {
                opens += 1;
                let before = &c[..i];
                let ok = (*name == "cache.rs" && before.contains("dirs.cache_home()"))
                    || (*name == "pacing.rs" && before.contains("dirs.runtime_dir()"));
                assert!(ok, "{name}: PrivateDir::open on a base that is not ours");
                assert!(
                    c[i..].starts_with("PrivateDir::open(&base, &[APP_DIR"),
                    "{name}: PrivateDir below another folder than hearthwire/"
                );
            }
        }
        // The limits cache, hearthwire/ itself (the 1.x Antigravity cache, removed by
        // name), and the pacing folder.
        assert_eq!(opens, 3, "the cache folders and the pacing folder");
        // Other tools' files: only through hw_core::foreign. Only Claude may refresh
        // (with Claude Code's locks; 037 decision 14: never Codex or Grok), so only
        // claude.rs ever replaces a file.
        let src = |name: &str| code(SOURCES.iter().find(|(n, _)| *n == name).unwrap().1);
        for name in [
            "claude.rs",
            "codex.rs",
            "grok.rs",
            "cursor.rs",
            "copilot.rs",
            "devin.rs",
            "registry.rs",
        ] {
            let c = src(name);
            assert!(c.contains("foreign::read("), "{name}");
            // Reading a link's text (Cursor: the handle's name, 037b review M1) reads no
            // file; every other `std::fs::read*` is a read outside foreign.
            let c_reads = c.replace("std::fs::read_link(", "");
            assert!(
                !c_reads.contains("std::fs::read") && !c.contains("fs::File::open"),
                "{name}: a read outside foreign"
            );
            let writes = name == "claude.rs";
            assert_eq!(c.contains("foreign::replace("), writes, "{name}: replace");
        }
        // Antigravity reads no file at all: `agy` reads its own sign-in.
        let c = src("antigravity.rs");
        assert!(!c.contains("foreign::") && !c.contains("std::fs::read"));
        // rusqlite only in cursor.rs.
        for (name, src) in SOURCES {
            if *name != "cursor.rs" {
                assert!(
                    !code(src).contains("rusqlite"),
                    "{name}: SQLite outside Cursor"
                );
            }
        }
    }

    /// 037b, plan §2.5 (Cursor write-back removed in every mode): `state.vscdb` is opened
    /// read-only, immutable and `query_only`, through `foreign::open`, and no statement
    /// can write. The runtime proof is in `cursor::tests` (bytes, times, no `-wal`/`-shm`).
    /// 037b review M1: SQLite opens the handle's own name, never through a link
    /// (`SQLITE_OPEN_NOFOLLOW`), and that name must hold the checked file before the open
    /// and after the reads (the runtime proofs: `cursor::tests::the_checked_file_*`).
    #[test]
    fn cursor_reads_sqlite_only_read_only() {
        let c = code(include_str!("cursor.rs"));
        for must in [
            "foreign::open(",
            "OpenFlags::SQLITE_OPEN_READ_ONLY",
            "OpenFlags::SQLITE_OPEN_NOFOLLOW",
            "\"?mode=ro&immutable=1\"",
            "pragma_update(None, \"query_only\", true)",
            "\"SELECT CASE WHEN typeof(value) = 'text' AND octet_length(value) <= ?2 THEN value END FROM main.ItemTable WHERE key = ?1 LIMIT 1\"",
            "open_with_flags(sqlite_uri(&name), flags)",
            // 037 audit M1: the hardened connection, the plain-table check and the
            // deadline around every read (runtime proofs: `cursor::tests`).
            "    let values = with_deadline(&conn, READ_DEADLINE, |conn| {\n        (harden(conn) && plain_item_table(conn)).then(|| keys.map(|key| value_of(conn, key)))\n    })",
            "const READ_DEADLINE: Duration = Duration::from_secs(2);",
            "const MAX_VALUE_BYTES: i64 = 1024 * 1024;",
            "conn.set_db_config(DbConfig::SQLITE_DBCONFIG_DEFENSIVE, true)",
            "pragma_update(None, \"trusted_schema\", false)",
            "std::fs::read_link(format!(\"/proc/self/fd/{}\", file.as_raw_fd()))",
            "const UNLINKED_MARK: &[u8] = b\" (deleted)\";",
        ] {
            assert!(c.contains(must), "cursor.rs lacks {must}");
        }
        assert_eq!(c.matches("open_with_flags(").count(), 1, "one SQLite open");
        assert_eq!(
            c.matches("if !same_file(&name, &file) {").count(),
            2,
            "the same-file check before the open and after the reads"
        );
        // The fixed statements only: the SELECT and the two schema checks.
        assert_eq!(c.matches("query_row(").count(), 3, "three statements");
        for q in [
            "conn.query_row(SELECT, ",
            "conn.query_row(SCHEMA, [], ",
            "conn.query_row(COLUMNS, [], ",
        ] {
            assert_eq!(c.matches(q).count(), 1, "{q}");
        }
        for bad in [
            "SQLITE_OPEN_READ_WRITE",
            "SQLITE_OPEN_CREATE",
            "Connection::open(",
            "open_in_memory",
            "execute",
            "INSERT",
            "UPDATE",
            "DELETE",
            "REPLACE",
            "journal_mode",
            "BEGIN",
            "transaction",
            "prepare",
        ] {
            assert!(!c.contains(bad), "cursor.rs: {bad}");
        }
        // No refresh code for Cursor at all: nothing is ever sent but the two reads.
        for bad in ["refresh::", "oauth/token", "refresh_post", "Memo"] {
            assert!(!c.contains(bad), "cursor.rs: {bad}");
        }
    }

    /// 037b: Copilot reads its files and the keyring only, and never refreshes. copilot.rs
    /// itself runs no program (no `gh` or other CLI that could prompt). The keyring lookup
    /// (`ctx.keyring`) is 036's `SecretTool`, which runs the read-only
    /// `secret-tool lookup service gh:github.com` (5 s timeout, supervised), as 1.x did
    /// and as Codex and Cursor do (037b review L1; whether it prompts on a locked
    /// collection is a lab-VM check, build-fix2-b.md).
    #[test]
    fn copilot_runs_no_program_itself_and_never_refreshes() {
        let c = code(include_str!("copilot.rs"));
        for bad in ["Command", "process::", "spawn", "refresh::", "SecretTool"] {
            assert!(!c.contains(bad), "copilot.rs: {bad}");
        }
        assert!(c.contains("ctx.keyring.lookup("));
    }

    /// 037c, plan Q5: Antigravity is read only through `agy`, run by
    /// `hw_core::program::run` (argv list, exact environment, closed stdin, a new session,
    /// the group killed at the deadline) in a private scratch HOME; no token is read,
    /// sent, refreshed or cached, no keyring is asked, no request is made here, and the
    /// fixed argv and environment are the ones in the module docs. Runtime proofs:
    /// `antigravity::tests`.
    #[test]
    fn antigravity_runs_only_agy_isolated_and_reads_no_token() {
        let c = code(include_str!("antigravity.rs"));
        for must in [
            "program::run(\n        agy,\n        &ARGS,\n        &env,\n        &scratch.home(),\n        timeout,\n        MAX_BYTES,\n        SIGN_IN_PROMPT,\n    );",
            "pub const SIGN_IN_PROMPT: &[u8] = b\"authentication required\";",
            "Scratch::create(ctx.dirs, ctx.owner, \"agy\")",
            "    for opener in OPENERS {\n        if scratch.stub(opener).is_err() {",
            "pub const OPENERS: [&str; 7] = [\n    OPENER,\n    \"gio\",\n    \"kde-open\",\n    \"kde-open5\",\n    \"sensible-browser\",\n    \"x-www-browser\",\n    \"www-browser\",\n];",
            // 037 decision 19: the bus only with the opt-in and an accepted address.
            "os(\"DBUS_SESSION_BUS_ADDRESS\"),\n            bus.map_or_else(|| os(\"disabled:\"), OsStr::to_os_string),",
            "    if !ctx.session_bus_on(ProviderId::Antigravity) {\n        return None;\n    }\n    let address = ctx.bus_address.as_deref()?;",
            "program::session_bus(address, &runtime, ctx.owner)",
            // 037 decision 21: an empty stand-in of ours, only with the bus and the
            // user's marker; never a link to it.
            "    let marker = bus.is_some() && has_unified_session(home, ctx.owner);",
            "    if marker && scratch.empty_file(&parents, UNIFIED_SESSION).is_err() {",
            // The owner rule (`of_ours`, tested itself) on what lstat saw.
            "    if !of_ours(d.is_dir(), d.uid(), owner) {\n        return false;\n    }",
            "    std::fs::symlink_metadata(gemini.join(UNIFIED_SESSION))\n        .is_ok_and(|m| of_ours(m.file_type().is_file(), m.uid(), owner))",
            // 037 decision 18: one run per account every 5 minutes, whatever it gave.
            "interval_us: 5 * 60 * 1_000_000,",
            "every_outcome: true,",
            "pub const TIMEOUT: Duration = Duration::from_secs(30);",
            "pub const MAX_BYTES: usize = 1024 * 1024;",
            "pub const MAX_PARALLEL: usize = 2;",
            "static RUNS: program::Slots = program::Slots::new(MAX_PARALLEL);",
            "    let _slot = RUNS.take();\n    let Ok(scratch) = Scratch::create(",
        ] {
            assert!(c.contains(must), "antigravity.rs lacks {must}");
        }
        for bad in [
            "ctx.transport",
            "ctx.keyring",
            "refresh::",
            "Command",
            "spawn",
            "token",
            "secret",
            "oauth",
            "DISPLAY",
            "XDG_RUNTIME_DIR\"",
            "SSH_AUTH_SOCK",
            "env::var",
        ] {
            // The code, not the docs (they say what is gone).
            let lines: String = c
                .lines()
                .filter(|l| !l.trim_start().starts_with("//"))
                .collect::<Vec<_>>()
                .join("\n");
            // Lower-case words in any case; a variable name exactly.
            let hit = if bad.bytes().all(|b| b.is_ascii_lowercase()) {
                lines.to_lowercase().contains(bad)
            } else {
                lines.contains(bad)
            };
            assert!(!hit, "antigravity.rs: {bad}");
        }
        // The argv is the fixed list, nothing else.
        assert!(c.contains(
            "pub const ARGS: [&str; 6] = [\n    \"-p\",\n    \"/usage\",\n    \"--output-format\",\n    \"json\",\n    \"--log-file\",\n    \"/dev/null\",\n];"
        ));
        assert_eq!(c.matches("program::run(").count(), 1);
        // Ours, its one caller, and hw-core's check inside it.
        assert_eq!(c.matches("session_bus(").count(), 3);
        assert_eq!(c.matches("bus_address").count(), 1);
        // 037 decision 21: one link only, agy's own folder (the marker is a stand-in).
        assert_eq!(c.matches("scratch.link(").count(), 1);
    }

    /// 037 decision 14: Codex and Grok are never refreshed: no refresh code, no POST, no
    /// write, and their host sets hold only the usage hosts (a POST to the token host
    /// would be refused before any socket).
    #[test]
    fn codex_and_grok_never_refresh() {
        for (name, src, hosts) in [
            (
                "codex.rs",
                include_str!("codex.rs"),
                "hosts: &[\"chatgpt.com\"],",
            ),
            (
                "grok.rs",
                include_str!("grok.rs"),
                "hosts: &[\"cli-chat-proxy.grok.com\"],",
            ),
        ] {
            // The code, not the docs (they say why there is no refresh).
            let c: String = code(src)
                .lines()
                .filter(|l| !l.trim_start().starts_with("//"))
                .collect::<Vec<_>>()
                .join("\n");
            for bad in [
                "refresh::",
                "refresh_on",
                "refresh_post",
                "Method::Post",
                "oauth",
                "foreign::replace(",
                "ctx.memo",
                "lock",
            ] {
                assert!(!c.contains(bad), "{name}: {bad}");
            }
            assert!(c.contains(hosts), "{name}: {hosts}");
        }
    }

    /// 037c review L3: only antigravity.rs runs a program (`hw_core::program`); no other
    /// module names it, so no other provider can start a process.
    #[test]
    fn only_antigravity_runs_a_program() {
        for (name, src) in SOURCES {
            if *name != "antigravity.rs" {
                assert!(!code(src).contains("program::"), "{name}: program::");
            }
        }
    }

    /// 037c review L5 (plan §2.5): every usage run removes 1.x's Antigravity token cache,
    /// before any account is read.
    #[test]
    fn every_usage_run_removes_the_1x_antigravity_cache() {
        let c = code(include_str!("run.rs"));
        assert!(c.contains(
            "    crate::cache::remove_legacy_antigravity(ctx.dirs, ctx.owner);\n    reports_with(\n"
        ));
        assert_eq!(c.matches("remove_legacy_antigravity(").count(), 1);
    }

    /// 037c: Devin is read-only in every mode (1.x never refreshed its API key): no
    /// refresh, no file written, no program run, and the key only to the vendor's hosts.
    #[test]
    fn devin_never_refreshes_or_writes() {
        let c = code(include_str!("devin.rs"));
        for bad in [
            "refresh::",
            "foreign::replace(",
            "Command",
            "spawn",
            "ctx.keyring",
            "Target::Override",
        ] {
            assert!(!c.contains(bad), "devin.rs: {bad}");
        }
        assert!(c.contains("hosts: &[\"server.codeium.com\"]"));
        assert!(c.contains("ctx.transport.send(&HOSTS, &req)"));
    }
}
