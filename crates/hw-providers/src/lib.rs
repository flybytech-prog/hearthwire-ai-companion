//! hw-providers: one module per provider on a shared base (plan §2.1). Protected from
//! 035 on (plan §4.3); 037 edits it with the user's go (037 decision 2).
//!
//! 037a: the shared base, the last-good cache, other tools' files, the refresh rule
//! (fail closed), Claude and Codex. 037b: Grok, Cursor (with the CLI `auth.json`, never
//! written in any mode) and Copilot. Antigravity and Devin follow in 037c; until then
//! `run` gives them a fixed "not implemented" reading.
//!
//! Nothing here prints: every outcome is a `Reading` with a vocabulary sentence.
#![forbid(unsafe_code)]

pub mod base;
pub mod cache;
pub mod claude;
pub mod codex;
pub mod copilot;
pub mod ctx;
pub mod cursor;
pub mod grok;
pub mod ojson;
pub mod pacing;
pub mod parse;
pub mod refresh;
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
        ("base.rs", include_str!("base.rs")),
        ("cache.rs", include_str!("cache.rs")),
        ("claude.rs", include_str!("claude.rs")),
        ("codex.rs", include_str!("codex.rs")),
        ("copilot.rs", include_str!("copilot.rs")),
        ("ctx.rs", include_str!("ctx.rs")),
        ("cursor.rs", include_str!("cursor.rs")),
        ("grok.rs", include_str!("grok.rs")),
        ("ojson.rs", include_str!("ojson.rs")),
        ("pacing.rs", include_str!("pacing.rs")),
        ("parse.rs", include_str!("parse.rs")),
        ("refresh.rs", include_str!("refresh.rs")),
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
        assert_eq!(opens, 2, "the cache and the pacing folder");
        // Other tools' files: only through hw_core::foreign. Only the providers that
        // may refresh (with the tool's lock) ever replace a file.
        let src = |name: &str| code(SOURCES.iter().find(|(n, _)| *n == name).unwrap().1);
        for name in [
            "claude.rs",
            "codex.rs",
            "grok.rs",
            "cursor.rs",
            "copilot.rs",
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
            let writes = ["claude.rs", "codex.rs", "grok.rs"].contains(&name);
            assert_eq!(c.contains("foreign::replace("), writes, "{name}: replace");
        }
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
            "\"SELECT value FROM ItemTable WHERE key = ?1 LIMIT 1\"",
            "open_with_flags(sqlite_uri(&name), flags)",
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
        assert_eq!(c.matches("query_row(").count(), 1, "one statement");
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
}
