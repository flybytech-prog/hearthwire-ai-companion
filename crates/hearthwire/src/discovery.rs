//! Installed-provider discovery on the hw-contract catalog (1.x `core/discovery.py`):
//! hw-core's `detect_installed` with one probe per catalog entry. Claude's
//! `CLAUDE_CONFIG_DIR` and Codex's `CODEX_HOME` are indicators checked first (1.x
//! `provider_descriptors`). The usage runs of 037 call `installed`.
#![cfg_attr(not(test), allow(dead_code))]

use std::path::Path;

use hw_contract::catalog::{CATALOG, ProviderId};
use hw_core::discovery::{EnvValues, ProviderProbe, detect_installed};

/// The env variable that names a provider's home, as 1.x reads it, plus `GROK_HOME`
/// (2.0, 037c: Omarchy selects a Grok account by it).
fn env_home(id: ProviderId) -> Option<&'static str> {
    match id {
        ProviderId::Claude => Some("CLAUDE_CONFIG_DIR"),
        ProviderId::Codex => Some("CODEX_HOME"),
        ProviderId::Grok => Some("GROK_HOME"),
        _ => None,
    }
}

/// One probe per catalog entry, in catalog order.
pub fn probes() -> Vec<ProviderProbe<'static>> {
    CATALOG
        .iter()
        .map(|p| ProviderProbe {
            id: p.id,
            executables: p.executable_names,
            indicators: p.installation_indicators,
            env_home: env_home(p.provider),
        })
        .collect()
}

/// The installed providers, in catalog order.
pub fn installed(env: &dyn EnvValues, home: Option<&Path>) -> Vec<ProviderId> {
    detect_installed(&probes(), env, home)
        .into_iter()
        .filter_map(ProviderId::parse)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;

    struct Env(BTreeMap<&'static str, String>);
    impl EnvValues for Env {
        fn value(&self, name: &str) -> Option<String> {
            self.0.get(name).cloned()
        }
        fn search_path(&self) -> String {
            self.0.get("PATH").cloned().unwrap_or_default()
        }
    }

    fn env(pairs: &[(&'static str, String)]) -> Env {
        Env(pairs.iter().cloned().collect())
    }

    fn scratch(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("hw-disc-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("home")).unwrap();
        d
    }

    fn exe(p: &Path) {
        std::fs::write(p, b"#!/bin/sh\n").unwrap();
        std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    fn ids(v: &[ProviderId]) -> Vec<&'static str> {
        v.iter().map(|p| p.as_str()).collect()
    }

    /// 1.x test_detects_executables_and_installation_indicators.
    #[test]
    fn executables_and_env_homes() {
        let s = scratch("exe");
        let bin = s.join("bin");
        std::fs::create_dir(&bin).unwrap();
        exe(&bin.join("claude"));
        std::fs::create_dir(s.join("codex-home")).unwrap();
        std::fs::create_dir(s.join("grok-home")).unwrap();
        let e = env(&[
            ("PATH", bin.display().to_string()),
            ("CODEX_HOME", s.join("codex-home").display().to_string()),
            ("GROK_HOME", s.join("grok-home").display().to_string()),
        ]);
        assert_eq!(
            ids(&installed(&e, Some(&s.join("home")))),
            ["claude", "codex", "grok"]
        );
    }

    /// 1.x test_non_executable_file_does_not_count_as_cli.
    #[test]
    fn a_non_executable_file_is_no_cli() {
        let s = scratch("noexe");
        let bin = s.join("bin");
        std::fs::create_dir(&bin).unwrap();
        std::fs::write(bin.join("claude"), b"not executable").unwrap();
        let e = env(&[
            ("PATH", bin.display().to_string()),
            (
                "CLAUDE_CONFIG_DIR",
                s.join("missing-claude").display().to_string(),
            ),
            ("CODEX_HOME", s.join("missing-codex").display().to_string()),
        ]);
        assert!(installed(&e, Some(&s.join("home"))).is_empty());
    }

    /// 1.x test_custom_claude_directory_is_an_installation_indicator.
    #[test]
    fn claude_config_dir_is_an_indicator() {
        let s = scratch("ccd");
        std::fs::create_dir(s.join("claude-profile")).unwrap();
        let e = env(&[
            ("PATH", String::new()),
            (
                "CLAUDE_CONFIG_DIR",
                s.join("claude-profile").display().to_string(),
            ),
        ]);
        assert_eq!(ids(&installed(&e, Some(&s.join("home")))), ["claude"]);
    }

    /// 1.x test_detects_all_reference_cli_names_in_catalog_order.
    #[test]
    fn every_reference_cli_name() {
        let s = scratch("all");
        let bin = s.join("bin");
        std::fs::create_dir(&bin).unwrap();
        for n in [
            "claude",
            "codex",
            "cursor-agent",
            "agy-ide",
            "github-copilot",
            "devin",
            "grok",
        ] {
            exe(&bin.join(n));
        }
        let e = env(&[("PATH", bin.display().to_string())]);
        assert_eq!(
            ids(&installed(&e, Some(&s.join("home")))),
            [
                "claude",
                "codex",
                "cursor",
                "antigravity",
                "copilot",
                "devin",
                "grok"
            ]
        );
    }

    /// Every catalog installation indicator, one at a time, in a fixture HOME.
    #[test]
    fn every_catalog_indicator() {
        for p in &CATALOG {
            for ind in p.installation_indicators {
                let s = scratch(&format!("ind-{}", p.id));
                let home = s.join("home");
                let rel = ind
                    .strip_prefix("~/")
                    .expect("catalog indicators are below ~");
                std::fs::create_dir_all(home.join(rel)).unwrap();
                let got = installed(&env(&[]), Some(&home));
                assert_eq!(got, [p.provider], "{ind}");
                std::fs::remove_dir_all(&s).unwrap();
            }
        }
        let s = scratch("none");
        assert!(installed(&env(&[]), Some(&s.join("home"))).is_empty());
    }
}
