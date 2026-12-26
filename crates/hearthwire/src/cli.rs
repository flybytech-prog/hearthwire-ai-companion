//! The command line: the 1.x flag syntax (plan §2.2), `--schema=3` for v3.
//!
//! Every option may be given once, only by its full name (1.x: `allow_abbrev=False`,
//! `_StoreOnce`), as `--name VALUE` or `--name=VALUE`. A value is never echoed.

/// What the arguments ask for.
#[derive(Debug, PartialEq, Eq)]
pub enum Command {
    /// `--catalog` (wins over `--json`/`--providers`, as in 1.x).
    Catalog,
    /// A usage run: `--json` (or nothing), `--providers=IDS`, `--schema=3`.
    Usage {
        schema3: bool,
        /// `None`: every installed provider; `Some`: the ids asked for, each once.
        providers: Option<Vec<hw_contract::catalog::ProviderId>>,
    },
    /// A 1.x command that 2.0 does not have yet.
    NotYet,
    /// The test-transport probe (test-transport builds only).
    #[cfg(feature = "test-transport")]
    Probe,
}

/// The parsed command line.
#[derive(Debug, PartialEq, Eq)]
pub struct Args {
    pub command: Command,
    /// `--test-fixtures DIR` (test-transport builds only).
    pub fixtures: Option<std::path::PathBuf>,
    /// `--http-allow=LIST` as given (design-http-allowlist.md §3: argv only, never env;
    /// given once, never empty). main.rs parses it into `hw_net::HttpAllow`.
    pub http_allow: Option<String>,
    /// `--refresh=IDS` (plan Q4, 037): the providers whose credential Hearthwire may
    /// refresh, each once. Empty = read only (the default). Never `claude` (yet):
    /// `ArgError::ClaudeRefreshHeldBack`.
    pub refresh: Vec<hw_contract::catalog::ProviderId>,
    /// `--session-bus=IDS` (037 decision 19): the providers whose program may use the
    /// user's session bus; only `antigravity`. Empty = none (the default).
    pub session_bus: Vec<hw_contract::catalog::ProviderId>,
}

/// The arguments are unknown, repeated, malformed or combined in a way 2.0 refuses.
#[derive(Debug, PartialEq, Eq)]
pub enum ArgError {
    Invalid,
    SchemaWithCatalog,
    /// `--refresh` names `claude` (037 decisions 8 and 26, audit L2): refused in every
    /// build until the slice that enables Claude refresh. The helper does not take Claude
    /// Code's `.storage-write.lock` yet, so a refresh could race Claude Code's own write
    /// and drop the rotated tokens (signing Claude Code out), and an account switch in
    /// Omarchy mid-refresh is not re-checked. The refresh code stays (hw-providers, its
    /// own tests) for that slice.
    ClaudeRefreshHeldBack,
}

/// The 1.x options 2.0 does not implement yet (src/hearthwire/cli.py `parser()`).
const NOT_YET: &[&str] = &[
    "--detect",
    "--web-data",
    "--store",
    "--applet",
    "--generation",
    "--keep",
    "--sites",
    "--known",
    "--site",
    "--vault",
    "--method",
    "--prompts",
    "--kind",
    "--id",
    "--model",
    "--none",
    "--read-dropped",
    "--port-owner",
    "--address",
    "--install-info",
    "--usage-history",
    "--all",
    "--sample",
    "--settings-backup",
    "--data",
    "--migrate",
    "--omarchy-setup",
    "--keybind",
    "--autostart",
    "--bar",
    "--key",
    "--agents-panel",
    "--keep-providers",
    "--chat-http-warned",
    "--origin",
    "--version",
    "--help",
    "-h",
];

/// 1.x `_provider_ids`: comma-separated, items stripped, empty items skipped, every item a
/// catalog id, duplicates dropped (first kept).
fn provider_ids(value: &str) -> Result<Vec<hw_contract::catalog::ProviderId>, ArgError> {
    let mut out = Vec::new();
    for item in value.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        let id = hw_contract::catalog::ProviderId::parse(item).ok_or(ArgError::Invalid)?;
        if !out.contains(&id) {
            out.push(id);
        }
    }
    Ok(out)
}

/// Parses the arguments after the program name.
pub fn parse(args: &[std::ffi::OsString]) -> Result<Args, ArgError> {
    let mut json = false;
    let mut catalog = false;
    let mut schema: Option<String> = None;
    let mut providers: Option<String> = None;
    let mut http_allow: Option<String> = None;
    let mut refresh: Option<String> = None;
    let mut session_bus: Option<String> = None;
    #[cfg(feature = "test-transport")]
    let mut fixtures: Option<std::path::PathBuf> = None;
    #[cfg(not(feature = "test-transport"))]
    let fixtures: Option<std::path::PathBuf> = None;
    #[cfg(feature = "test-transport")]
    let mut probe = false;
    let mut i = 0;
    while i < args.len() {
        let arg = args[i].to_str().ok_or(ArgError::Invalid)?;
        i += 1;
        let (name, inline) = match arg.split_once('=') {
            Some((n, v)) if n.starts_with("--") => (n, Some(v)),
            _ => (arg, None),
        };
        if NOT_YET.contains(&name) {
            return Ok(Args {
                command: Command::NotYet,
                fixtures: None,
                http_allow: None,
                refresh: Vec::new(),
                session_bus: Vec::new(),
            });
        }
        // A value option: `--name=VALUE` or `--name VALUE` (VALUE not an option).
        let mut value = |inline: Option<&str>| -> Result<String, ArgError> {
            if let Some(v) = inline {
                return Ok(v.to_owned());
            }
            let v = args
                .get(i)
                .and_then(|a| a.to_str())
                .ok_or(ArgError::Invalid)?;
            if v.starts_with("--") {
                return Err(ArgError::Invalid);
            }
            i += 1;
            Ok(v.to_owned())
        };
        let flag = |seen: &mut bool| -> Result<(), ArgError> {
            if inline.is_some() || std::mem::replace(seen, true) {
                return Err(ArgError::Invalid);
            }
            Ok(())
        };
        match name {
            "--json" => flag(&mut json)?,
            "--catalog" => flag(&mut catalog)?,
            "--schema" if schema.is_none() => schema = Some(value(inline)?),
            "--providers" if providers.is_none() => providers = Some(value(inline)?),
            "--refresh" if refresh.is_none() => refresh = Some(value(inline)?),
            "--session-bus" if session_bus.is_none() => session_bus = Some(value(inline)?),
            "--http-allow" if http_allow.is_none() => {
                let v = value(inline)?;
                if v.is_empty() {
                    return Err(ArgError::Invalid);
                }
                http_allow = Some(v);
            }
            #[cfg(feature = "test-transport")]
            n if n == hw_core::test_transport::FIXTURE_FLAG && fixtures.is_none() => {
                fixtures = Some(value(inline)?.into());
            }
            #[cfg(feature = "test-transport")]
            n if n == hw_core::test_transport::PROBE_FLAG => flag(&mut probe)?,
            _ => return Err(ArgError::Invalid),
        }
    }
    let schema3 = match schema.as_deref() {
        None => false,
        Some("3") => true,
        Some(_) => return Err(ArgError::Invalid),
    };
    #[cfg(feature = "test-transport")]
    if probe {
        if json
            || catalog
            || schema3
            || providers.is_some()
            || fixtures.is_some()
            || http_allow.is_some()
            || refresh.is_some()
            || session_bus.is_some()
        {
            return Err(ArgError::Invalid);
        }
        return Ok(Args {
            command: Command::Probe,
            fixtures: None,
            http_allow: None,
            refresh: Vec::new(),
            session_bus: Vec::new(),
        });
    }
    let refresh = refresh
        .as_deref()
        .map(provider_ids)
        .transpose()?
        .unwrap_or_default();
    if refresh.contains(&hw_contract::catalog::ProviderId::Claude) {
        return Err(ArgError::ClaudeRefreshHeldBack);
    }
    let session_bus = session_bus
        .as_deref()
        .map(provider_ids)
        .transpose()?
        .unwrap_or_default();
    // Only a provider that runs a program of its own may get the bus (037 decision 19).
    if session_bus
        .iter()
        .any(|p| *p != hw_contract::catalog::ProviderId::Antigravity)
    {
        return Err(ArgError::Invalid);
    }
    let command = if catalog {
        if schema3 {
            return Err(ArgError::SchemaWithCatalog);
        }
        // 1.x checks the ids only on usage runs (cli.py `_provider_ids` in the usage
        // branch): `--catalog` ignores the value of `--providers`, even a bad one.
        Command::Catalog
    } else {
        let providers = providers.as_deref().map(provider_ids).transpose()?;
        Command::Usage { schema3, providers }
    };
    Ok(Args {
        command,
        fixtures,
        http_allow,
        refresh,
        session_bus,
    })
}

#[cfg(test)]
mod tests {
    use super::{ArgError, Command, parse};
    use hw_contract::catalog::ProviderId;

    fn p(args: &[&str]) -> Result<Command, ArgError> {
        let v: Vec<std::ffi::OsString> = args.iter().map(Into::into).collect();
        parse(&v).map(|a| a.command)
    }

    #[test]
    fn the_1x_syntax() {
        let all = Command::Usage {
            schema3: false,
            providers: None,
        };
        assert_eq!(p(&[]), Ok(all));
        assert_eq!(
            p(&["--json", "--providers=codex, claude,,codex"]),
            Ok(Command::Usage {
                schema3: false,
                providers: Some(vec![ProviderId::Codex, ProviderId::Claude])
            })
        );
        assert_eq!(
            p(&["--providers", "grok", "--schema", "3", "--json"]),
            Ok(Command::Usage {
                schema3: true,
                providers: Some(vec![ProviderId::Grok])
            })
        );
        assert_eq!(
            p(&["--json", "--providers="]),
            Ok(Command::Usage {
                schema3: false,
                providers: Some(vec![])
            })
        );
        assert_eq!(
            p(&["--catalog", "--json", "--providers=claude"]),
            Ok(Command::Catalog)
        );
        // 1.x: `--catalog` does not check the ids (cli.py:627 runs only on usage runs).
        assert_eq!(
            p(&["--catalog", "--providers=nope,Claude"]),
            Ok(Command::Catalog)
        );
        assert_eq!(
            p(&["--providers", "nope", "--catalog"]),
            Ok(Command::Catalog)
        );
        assert_eq!(
            p(&["--catalog", "--providers=a", "--providers=b"]),
            Err(ArgError::Invalid)
        );
        assert_eq!(
            p(&["--catalog", "--schema=3"]),
            Err(ArgError::SchemaWithCatalog)
        );
        assert_eq!(p(&["--vault", "unlock"]), Ok(Command::NotYet));
        assert_eq!(p(&["--json", "--version"]), Ok(Command::NotYet));
        assert_eq!(p(&["--web-data=list"]), Ok(Command::NotYet));
    }

    /// Design §3: the list rides on argv only, given once, as the user stored it.
    #[test]
    fn http_allow_option() {
        let a = |args: &[&str]| {
            let v: Vec<std::ffi::OsString> = args.iter().map(Into::into).collect();
            parse(&v).map(|a| a.http_allow)
        };
        assert_eq!(a(&["--json"]), Ok(None));
        assert_eq!(
            a(&["--http-allow=nas.lan:8080,10.0.0.2", "--json"]),
            Ok(Some("nas.lan:8080,10.0.0.2".into()))
        );
        assert_eq!(
            a(&["--http-allow", "nas.lan", "--catalog"]),
            Ok(Some("nas.lan".into()))
        );
        // An invalid list is the run's business (main.rs), not a usage error.
        assert_eq!(a(&["--http-allow=NOT VALID"]), Ok(Some("NOT VALID".into())));
    }

    /// 037: `--refresh=IDS`, given once, catalog ids only; default read only.
    #[test]
    fn refresh_option() {
        let r = |args: &[&str]| {
            let v: Vec<std::ffi::OsString> = args.iter().map(Into::into).collect();
            parse(&v).map(|a| a.refresh)
        };
        assert_eq!(r(&["--json"]), Ok(vec![]));
        assert_eq!(
            r(&["--refresh=cursor,codex,cursor", "--json"]),
            Ok(vec![ProviderId::Cursor, ProviderId::Codex])
        );
        assert_eq!(r(&["--refresh", "codex"]), Ok(vec![ProviderId::Codex]));
        assert_eq!(r(&["--refresh="]), Ok(vec![]));
        assert_eq!(r(&["--refresh=nope"]), Err(ArgError::Invalid));
        assert_eq!(
            r(&["--refresh=claude", "--refresh=codex"]),
            Err(ArgError::Invalid)
        );
        assert_eq!(r(&["--refresh"]), Err(ArgError::Invalid));
    }

    /// 037 audit L2 (decisions 8 and 26): `claude` in `--refresh` is refused, in every
    /// build and for every command, however it is given; a bad id is still `Invalid`.
    #[test]
    fn claude_refresh_is_held_back() {
        let r = |args: &[&str]| {
            let v: Vec<std::ffi::OsString> = args.iter().map(Into::into).collect();
            parse(&v).map(|a| a.refresh)
        };
        for args in [
            &["--refresh=claude"][..],
            &["--json", "--refresh", "claude"],
            &["--refresh=codex, claude"],
            &["--refresh=claude,claude", "--schema=3"],
            &["--catalog", "--refresh=claude"],
        ] {
            assert_eq!(r(args), Err(ArgError::ClaudeRefreshHeldBack), "{args:?}");
        }
        assert_eq!(r(&["--refresh=claude,nope"]), Err(ArgError::Invalid));
        assert_eq!(r(&["--refresh=Claude"]), Err(ArgError::Invalid));
    }

    /// 037d (decision 19): `--session-bus=IDS`, given once; only `antigravity` (the one
    /// provider that runs a program of its own) may get the user's session bus; default
    /// none.
    #[test]
    fn session_bus_option() {
        let r = |args: &[&str]| {
            let v: Vec<std::ffi::OsString> = args.iter().map(Into::into).collect();
            parse(&v).map(|a| a.session_bus)
        };
        assert_eq!(r(&["--json"]), Ok(vec![]));
        assert_eq!(
            r(&["--session-bus=antigravity", "--json"]),
            Ok(vec![ProviderId::Antigravity])
        );
        assert_eq!(
            r(&["--session-bus", "antigravity,antigravity"]),
            Ok(vec![ProviderId::Antigravity])
        );
        assert_eq!(r(&["--session-bus="]), Ok(vec![]));
        for bad in [
            &["--session-bus=claude"][..],
            &["--session-bus=antigravity,codex"],
            &["--session-bus=nope"],
            &["--session-bus=antigravity", "--session-bus=antigravity"],
            &["--session-bus"],
        ] {
            assert_eq!(r(bad), Err(ArgError::Invalid), "{bad:?}");
        }
        // Parsed for a catalog run too (ignored there), like `--refresh`.
        assert_eq!(
            r(&["--catalog", "--session-bus=antigravity"]),
            Ok(vec![ProviderId::Antigravity])
        );
    }

    #[test]
    fn refused() {
        for bad in [
            &["--json", "--json"][..],
            &["--catalog", "--catalog"],
            &["--json=1"],
            &["--schema=2"],
            &["--schema=3", "--schema=3"],
            &["--schema"],
            &["--schema", "--json"],
            &["--providers=claude", "--providers=codex"],
            &["--providers=Claude"],
            &["--providers=claude,nope"],
            &["--jso"],
            &["--cat"],
            &["json"],
            &["-j"],
            &["--http-allow="],
            &["--http-allow=a.lan", "--http-allow=b.lan"],
            &["--http-allow"],
            &["--http-allow", "--json"],
            &["--test-fixtures", "/tmp"],
            &["--test-transport-probe"],
        ] {
            #[cfg(feature = "test-transport")]
            if bad[0].starts_with("--test-") {
                continue;
            }
            assert_eq!(p(bad), Err(ArgError::Invalid), "{bad:?}");
        }
    }

    #[cfg(feature = "test-transport")]
    #[test]
    fn test_transport_flags() {
        let v: Vec<std::ffi::OsString> = ["--test-fixtures=/x", "--json"]
            .iter()
            .map(Into::into)
            .collect();
        assert_eq!(parse(&v).unwrap().fixtures, Some("/x".into()));
        assert_eq!(p(&["--test-transport-probe"]), Ok(Command::Probe));
        assert_eq!(
            p(&["--test-transport-probe", "--json"]),
            Err(ArgError::Invalid)
        );
        assert_eq!(
            p(&["--test-fixtures=/a", "--test-fixtures=/b"]),
            Err(ArgError::Invalid)
        );
    }
}
