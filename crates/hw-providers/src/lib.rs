//! hw-providers: one module per provider on a shared base (plan §2.1). Protected from
//! 035 on (plan §4.3); 037 edits it with the user's go (037 decision 2).
//!
//! 037a: the shared base, the last-good cache, other tools' files, the refresh rule
//! (fail closed), Claude and Codex. Cursor, Antigravity, Copilot, Devin and Grok follow
//! in 037b/c; until then `run` gives them a fixed "not implemented" reading.
//!
//! Nothing here prints: every outcome is a `Reading` with a vocabulary sentence.
#![forbid(unsafe_code)]

pub mod base;
pub mod cache;
pub mod claude;
pub mod codex;
pub mod ctx;
pub mod ojson;
pub mod pacing;
pub mod parse;
pub mod refresh;
pub mod run;
pub mod sha256;

#[cfg(test)]
pub(crate) mod testkit;

// The approved graph (task 034); rusqlite is used from 037b (Cursor) on.
use rusqlite as _;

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
        ("ctx.rs", include_str!("ctx.rs")),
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
        // Other tools' files: only through hw_core::foreign.
        for name in ["claude.rs", "codex.rs"] {
            let c = code(SOURCES.iter().find(|(n, _)| *n == name).unwrap().1);
            assert!(
                c.contains("foreign::read(") && c.contains("foreign::replace("),
                "{name}"
            );
            assert!(
                !c.contains("std::fs::read"),
                "{name}: a read outside foreign"
            );
        }
    }
}
