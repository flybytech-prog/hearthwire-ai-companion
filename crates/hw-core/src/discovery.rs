//! Installed-provider discovery (1.x `core/discovery.py`).
//!
//! hw-core does not know the catalog (hw-contract holds it); the caller passes one
//! `ProviderProbe` per catalog entry (crates/hearthwire `discovery.rs` builds them from
//! `hw_contract::catalog::CATALOG`). A provider is installed when one of its executables
//! is an executable regular file in a search-path folder, or one of its installation
//! indicators exists (links followed, as 1.x `Path.exists`). An env home
//! (`CLAUDE_CONFIG_DIR`, `CODEX_HOME`) is checked first, as 1.x inserts it at index 0.
//!
//! 2.0 differences (build.md): a relative search-path entry or indicator is skipped (1.x
//! resolved it against the current folder); `~user` is not expanded (only `~` and `~/`;
//! the catalog has no `~user`).

use std::path::{Path, PathBuf};

/// What to look for, for one provider.
#[derive(Debug, Clone, Copy)]
pub struct ProviderProbe<'a> {
    pub id: &'a str,
    pub executables: &'a [&'a str],
    pub indicators: &'a [&'a str],
    /// The env variable naming the provider's home (an indicator, checked first).
    pub env_home: Option<&'a str>,
}

/// The values discovery reads (rev 3: a trait; `env::LoginShellEnv` is the Linux one).
pub trait EnvValues {
    fn value(&self, name: &str) -> Option<String>;
    /// The merged search path (`:`-separated).
    fn search_path(&self) -> String;
}

impl EnvValues for crate::env::LoginShellEnv<'_> {
    fn value(&self, name: &str) -> Option<String> {
        crate::env::LoginShellEnv::value(self, name)
    }
    fn search_path(&self) -> String {
        crate::env::LoginShellEnv::search_path(self)
    }
}

/// `~` and `~/rest` below `home`; anything else unchanged.
pub fn expand_home(text: &str, home: Option<&Path>) -> Option<PathBuf> {
    let p = if text == "~" {
        home?.to_path_buf()
    } else if let Some(rest) = text.strip_prefix("~/") {
        home?.join(rest)
    } else {
        PathBuf::from(text)
    };
    p.is_absolute().then_some(p)
}

fn is_executable_file(p: &Path) -> bool {
    std::fs::metadata(p).is_ok_and(|m| m.is_file())
        && rustix::fs::access(p, rustix::fs::Access::EXEC_OK).is_ok()
}

/// The ids of the installed providers, in probe (catalog) order.
pub fn detect_installed<'a>(
    probes: &[ProviderProbe<'a>],
    env: &dyn EnvValues,
    home: Option<&Path>,
) -> Vec<&'a str> {
    let path = env.search_path();
    let mut dirs: Vec<PathBuf> = Vec::new();
    for e in path.split(':').filter(|e| !e.is_empty()) {
        if let Some(p) = expand_home(e, home) {
            dirs.push(p);
        }
    }
    let mut out = Vec::new();
    for probe in probes {
        let has_exe = dirs.iter().any(|d| {
            probe
                .executables
                .iter()
                .any(|n| is_executable_file(&d.join(n)))
        });
        let mut indicators: Vec<String> = Vec::new();
        if let Some(v) = probe.env_home.and_then(|n| env.value(n)) {
            indicators.push(v);
        }
        for i in probe.indicators {
            if !indicators.iter().any(|x| x == i) {
                indicators.push((*i).to_owned());
            }
        }
        let has_indicator = indicators
            .iter()
            .filter_map(|i| expand_home(i, home))
            .any(|p| std::fs::metadata(p).is_ok());
        if has_exe || has_indicator {
            out.push(probe.id);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::tests::scratch;
    use std::collections::BTreeMap;
    use std::os::unix::fs::PermissionsExt;

    struct Env(BTreeMap<&'static str, String>);
    impl EnvValues for Env {
        fn value(&self, name: &str) -> Option<String> {
            self.0.get(name).cloned()
        }
        fn search_path(&self) -> String {
            self.0.get("PATH").cloned().unwrap_or_default()
        }
    }

    const PROBES: [ProviderProbe<'static>; 2] = [
        ProviderProbe {
            id: "one",
            executables: &["one"],
            indicators: &["~/.one", "~/.config/one"],
            env_home: Some("ONE_HOME"),
        },
        ProviderProbe {
            id: "two",
            executables: &["two", "two-cli"],
            indicators: &["~/.two"],
            env_home: None,
        },
    ];

    fn exe(p: &Path, mode: u32) {
        std::fs::write(p, b"#!/bin/sh\n").unwrap();
        std::fs::set_permissions(p, std::fs::Permissions::from_mode(mode)).unwrap();
    }

    #[test]
    fn executables_indicators_and_env_homes() {
        let s = scratch("disc");
        let home = s.join("home");
        let bin = s.join("bin");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(&bin).unwrap();
        let env = |pairs: &[(&'static str, String)]| Env(pairs.iter().cloned().collect());
        assert!(detect_installed(&PROBES, &env(&[]), Some(&home)).is_empty());
        exe(&bin.join("two-cli"), 0o755);
        let e = env(&[("PATH", format!("/nonexistent:{}", bin.display()))]);
        assert_eq!(detect_installed(&PROBES, &e, Some(&home)), ["two"]);
        // A non-executable file does not count; a folder named like the CLI neither.
        exe(&bin.join("one"), 0o644);
        assert_eq!(detect_installed(&PROBES, &e, Some(&home)), ["two"]);
        std::fs::remove_file(bin.join("one")).unwrap();
        std::fs::create_dir(bin.join("one")).unwrap();
        assert_eq!(detect_installed(&PROBES, &e, Some(&home)), ["two"]);
        // An indicator below ~ (a dangling link does not count: 1.x Path.exists).
        std::os::unix::fs::symlink(home.join("nowhere"), home.join(".one")).unwrap();
        assert_eq!(detect_installed(&PROBES, &e, Some(&home)), ["two"]);
        std::fs::create_dir_all(home.join(".config/one")).unwrap();
        assert_eq!(detect_installed(&PROBES, &e, Some(&home)), ["one", "two"]);
        // The env home is an indicator.
        std::fs::remove_dir_all(home.join(".config")).unwrap();
        let prof = s.join("profile");
        std::fs::create_dir(&prof).unwrap();
        let e2 = env(&[("ONE_HOME", prof.display().to_string())]);
        assert_eq!(detect_installed(&PROBES, &e2, Some(&home)), ["one"]);
        let e3 = env(&[("ONE_HOME", "relative/profile".into())]);
        assert!(detect_installed(&PROBES, &e3, Some(&home)).is_empty());
        // ~ in a PATH entry is expanded; relative entries are skipped.
        let e4 = env(&[("PATH", "~/b:rel".into())]);
        std::fs::create_dir(home.join("b")).unwrap();
        exe(&home.join("b/two"), 0o755);
        assert_eq!(detect_installed(&PROBES, &e4, Some(&home)), ["two"]);
        assert!(
            detect_installed(&PROBES, &e4, None).is_empty(),
            "no home, no ~"
        );
    }

    #[test]
    fn expand() {
        let h = Path::new("/h");
        assert_eq!(expand_home("~", Some(h)).unwrap(), Path::new("/h"));
        assert_eq!(expand_home("~/.x", Some(h)).unwrap(), Path::new("/h/.x"));
        assert_eq!(expand_home("/abs", None).unwrap(), Path::new("/abs"));
        assert_eq!(expand_home("~other/x", Some(h)), None);
        assert_eq!(expand_home("rel", Some(h)), None);
        assert_eq!(expand_home("~/x", None), None);
    }
}
