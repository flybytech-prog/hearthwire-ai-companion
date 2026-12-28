//! The command line: the 1.x flag syntax (plan §2.2), `--schema=3` for v3.
//!
//! Every option may be given once, only by its full name (1.x: `allow_abbrev=False`,
//! `_StoreOnce`), as `--name VALUE` or `--name=VALUE`. A value is never echoed.

use hw_contract::catalog::ProviderId;
use hw_desktop::base::plain_int;
use hw_desktop::frontend::MAX_INT_ARGUMENT;
use hw_desktop::webdata::{Container, Site};
use hw_desktop::{
    agentspanel, dropped, httpwarned, omarchysetup, portowner, prompts, settingsbackup,
    usagehistory, webdata,
};

use hw_vault::Operation as Vault;

use crate::desktop::{Desktop, Job};

/// What the arguments ask for.
#[derive(Debug, PartialEq, Eq)]
pub enum Command {
    /// `--catalog` (wins over `--detect`, `--json` and `--providers`, as in 1.x).
    Catalog,
    /// `--detect`: the catalog and the installed providers.
    Detect,
    /// A usage run: `--json` (or nothing), `--providers=IDS`, `--schema=3`.
    Usage {
        schema3: bool,
        /// `None`: every installed provider; `Some`: the ids asked for, each once.
        providers: Option<Vec<ProviderId>>,
    },
    /// A desktop command (task 038).
    Desktop(Desktop),
    /// `--vault` (task 039).
    Vault(Vault),
    /// `--version`: only the version, for the installer.
    Version,
    /// `--help`, `-h`.
    Help,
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
    pub refresh: Vec<ProviderId>,
    /// `--session-bus=IDS` (037 decision 19): the providers whose program may use the
    /// user's session bus; only `antigravity`. Empty = none (the default).
    pub session_bus: Vec<ProviderId>,
}

/// The arguments are unknown, repeated, malformed or combined in a way 2.0 refuses.
#[derive(Debug, PartialEq, Eq)]
pub enum ArgError {
    Invalid,
    SchemaWithCatalog,
    /// `--data` in any form: settings in argv are readable by every local user (1.x audit
    /// M1). `--settings-backup export` reads the settings itself.
    DataRefused,
    /// `--migrate` in any form (plan Q7): 2.0 moves no 1.0-era data, and runs nothing.
    MigrateDropped,
    /// `--refresh` names `claude` (037 decisions 8 and 26, audit L2): refused in every
    /// build until the slice that enables Claude refresh. The helper does not take Claude
    /// Code's `.storage-write.lock` yet, so a refresh could race Claude Code's own write
    /// and drop the rotated tokens (signing Claude Code out), and an account switch in
    /// Omarchy mid-refresh is not re-checked. The refresh code stays (hw-providers, its
    /// own tests) for that slice.
    ClaudeRefreshHeldBack,
}

/// Options without a value.
const FLAGS: [&str; 9] = [
    "--json",
    "--catalog",
    "--detect",
    "--install-info",
    "--none",
    "--all",
    "--keybind",
    "--autostart",
    "--bar",
];

/// Options with one.
const VALUES: [&str; 31] = [
    "--providers",
    "--schema",
    "--http-allow",
    "--refresh",
    "--session-bus",
    "--web-data",
    "--store",
    "--applet",
    "--generation",
    "--keep",
    "--sites",
    "--known",
    "--site",
    "--prompts",
    "--kind",
    "--id",
    "--model",
    "--read-dropped",
    "--port-owner",
    "--address",
    "--usage-history",
    "--sample",
    "--settings-backup",
    "--omarchy-setup",
    "--key",
    "--agents-panel",
    "--keep-providers",
    "--chat-http-warned",
    "--origin",
    "--vault",
    "--method",
];

/// The options that name a desktop command; each stands alone.
const COMMANDS: [&str; 10] = [
    "--web-data",
    "--prompts",
    "--read-dropped",
    "--port-owner",
    "--install-info",
    "--usage-history",
    "--settings-backup",
    "--omarchy-setup",
    "--agents-panel",
    "--chat-http-warned",
];

/// `--help`: every option of this version.
pub const HELP: &str = "\
usage: hearthwire [--json] [--schema 3] [--providers IDS] [--refresh IDS] [--session-bus IDS]
                  [--http-allow LIST]
       hearthwire --catalog | --detect
       hearthwire COMMAND [its options]
       hearthwire --version | --help

Read local AI CLI sessions and print subscription usage as JSON.

usage run:
  --json                 print JSON (the default)
  --schema 3             the 2.0 reply, with every account
  --providers IDS        only these providers, comma-separated
  --refresh IDS          providers whose sign-in may be refreshed (default: none)
  --session-bus IDS      providers whose program may use the session bus (only antigravity)
  --http-allow LIST      hosts that may be asked over plain http
  --catalog              print the provider list; reads no sign-in, no network
  --detect               the same with the installed providers

commands (each stands alone; no network):
  --vault OPERATION      the encrypted chat folder: status, create, unlock, lock,
                         change-passphrase, destroy; add-key, remove-key and auto-unlock
                         are not in this version yet
      --method METHOD    for unlock: passphrase (the default) or wallet;
                         add-key and remove-key take wallet
  --web-data OPERATION   saved sign-ins inside the unlocked folder: prepare, prune,
                         remove-site, remove; purge deletes the encrypted folder
      --store encrypted  --applet N  --generation G  --keep G
      --sites IDS  --known IDS  --site ID
  --prompts OPERATION    saved prompts: list, add, replace, remove, set-persona
      --kind KIND  --id N  --model NAME  --none
  --usage-history OP     read, record or clear one widget's history
      --applet N  --all  --sample PAIRS
  --settings-backup OP   status, export or import
      --applet N
  --chat-http-warned OP  list, add, import or clear the confirmed http sites
      --origin ORIGIN  --applet N
  --omarchy-setup OP     status, add or remove one item
      --keybind  --key KEY  --autostart  --bar
  --agents-panel OP      clear or stale: the records in the Omarchy panel folder
      --keep-providers IDS
  --read-dropped HEX     print the text of one dropped file
  --port-owner PORT      say who listens on this port
      --address IP
  --install-info         say where the helper is installed

  --version              print the version
  -h, --help             print this text
";

/// 1.x `_provider_ids`: comma-separated, items stripped, empty items skipped, every item a
/// catalog id, duplicates dropped (first kept).
fn provider_ids(value: &str) -> Result<Vec<ProviderId>, ArgError> {
    let mut out = Vec::new();
    for item in value.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        let id = ProviderId::parse(item).ok_or(ArgError::Invalid)?;
        if !out.contains(&id) {
            out.push(id);
        }
    }
    Ok(out)
}

/// The options given, each once, with their values. A command takes what it knows; what is
/// left at the end does not belong to it.
struct Given(Vec<(&'static str, String)>);

impl Given {
    fn take(&mut self, name: &str) -> Option<String> {
        let at = self.0.iter().position(|(n, _)| *n == name)?;
        Some(self.0.swap_remove(at).1)
    }
    fn flag(&mut self, name: &str) -> bool {
        self.take(name).is_some()
    }
    /// The option's checked value, if it was given.
    fn read<T>(
        &mut self,
        name: &str,
        check: impl FnOnce(&str) -> Option<T>,
    ) -> Result<Option<T>, ArgError> {
        self.take(name)
            .map(|v| check(&v).ok_or(ArgError::Invalid))
            .transpose()
    }
    fn need<T>(
        &mut self,
        name: &str,
        check: impl FnOnce(&str) -> Option<T>,
    ) -> Result<T, ArgError> {
        self.read(name, check)?.ok_or(ArgError::Invalid)
    }
    fn end(&self) -> Result<(), ArgError> {
        if self.0.is_empty() {
            Ok(())
        } else {
            Err(ArgError::Invalid)
        }
    }
}

/// 1.x `_bounded_int`.
fn number(text: &str) -> Option<u64> {
    plain_int(text, MAX_INT_ARGUMENT)
}

/// An applet or item id: from 1.
fn id(text: &str) -> Option<u64> {
    number(text).filter(|n| *n > 0)
}

fn web_data(op: &str, g: &mut Given) -> Result<(Option<u64>, webdata::Operation), ArgError> {
    use webdata::Operation;
    if op == "purge" {
        return Ok((None, Operation::Purge));
    }
    // The one store; the plaintext one of 1.0 is long gone.
    g.need("--store", |s| (s == "encrypted").then_some(()))?;
    let applet = g.need("--applet", id)?;
    let at = |g: &mut Given| {
        g.need("--generation", number)
            .map(|generation| Container { applet, generation })
    };
    let op = match op {
        "prepare" => {
            let sites = g.read("--sites", Site::parse_list)?;
            Operation::Prepare(at(g)?, sites.unwrap_or_default())
        }
        "prune" => Operation::Prune(at(g)?, g.need("--known", Site::parse_list)?),
        "remove-site" => Operation::RemoveSite(at(g)?, g.need("--site", Site::parse)?),
        "remove" => {
            let keep = g.read("--keep", number)?;
            Operation::Remove { applet, keep }
        }
        _ => return Err(ArgError::Invalid),
    };
    Ok((Some(applet), op))
}

fn prompt(op: &str, g: &mut Given) -> Result<prompts::Operation, ArgError> {
    use prompts::Operation;
    Ok(match op {
        "list" => Operation::List,
        "add" => Operation::Add(g.need("--kind", prompts::Kind::parse)?),
        "replace" => Operation::Replace(g.need("--id", id)?),
        "remove" => Operation::Remove(g.need("--id", id)?),
        "set-persona" => {
            let model = g.need("--model", prompts::Model::parse)?;
            let id = g.read("--id", id)?;
            if id.is_none() != g.flag("--none") {
                return Err(ArgError::Invalid);
            }
            Operation::SetPersona(model, id)
        }
        _ => return Err(ArgError::Invalid),
    })
}

fn omarchy_setup(op: &str, g: &mut Given) -> Result<omarchysetup::Operation, ArgError> {
    use omarchysetup::{Item, Operation};
    if op == "status" {
        return Ok(Operation::Status);
    }
    let items = [
        ("--keybind", Item::Keybind),
        ("--autostart", Item::Autostart),
        ("--bar", Item::Bar),
    ];
    // A second item stays, and is refused as left over.
    let item = items.into_iter().find(|(n, _)| g.flag(n));
    let item = item.ok_or(ArgError::Invalid)?.1;
    match op {
        // The key's value is the setup's business (`bad-key`).
        "add" if item == Item::Keybind => {
            let key = g.take("--key").ok_or(ArgError::Invalid)?;
            Ok(Operation::Add(item, Some(key)))
        }
        "add" => Ok(Operation::Add(item, None)),
        "remove" => Ok(Operation::Remove(item)),
        _ => Err(ArgError::Invalid),
    }
}

/// The desktop command `name`; `value` is its operation.
fn desktop(name: &str, value: &str, g: &mut Given) -> Result<Desktop, ArgError> {
    let mut applet = None;
    let mut own = |g: &mut Given| -> Result<u64, ArgError> {
        applet = Some(g.need("--applet", id)?);
        applet.ok_or(ArgError::Invalid)
    };
    let job = match name {
        "--web-data" => {
            let (id, op) = web_data(value, g)?;
            applet = id;
            Job::WebData(op)
        }
        "--prompts" => Job::Prompts(prompt(value, g)?),
        "--read-dropped" => Job::ReadDropped(dropped::decode_path(value).ok_or(ArgError::Invalid)?),
        "--port-owner" => {
            let port = portowner::parse_port(value).ok_or(ArgError::Invalid)?;
            Job::PortOwner(port, g.read("--address", portowner::private_address)?)
        }
        "--install-info" => Job::InstallInfo,
        "--usage-history" => {
            use usagehistory::Operation;
            Job::UsageHistory(match value {
                "read" => Operation::Read(own(g)?),
                "record" => {
                    let sample = g.take("--sample").ok_or(ArgError::Invalid)?;
                    Operation::Record(own(g)?, sample)
                }
                "clear" if g.flag("--all") => Operation::ClearAll,
                "clear" => Operation::Clear(own(g)?),
                _ => return Err(ArgError::Invalid),
            })
        }
        "--settings-backup" => {
            use settingsbackup::Operation;
            Job::SettingsBackup(match value {
                "export" => Operation::Export(own(g)?),
                // They take the id, and ignore it.
                "status" | "import" => {
                    applet = g.read("--applet", id)?;
                    if value == "status" {
                        Operation::Status
                    } else {
                        Operation::Import
                    }
                }
                _ => return Err(ArgError::Invalid),
            })
        }
        "--omarchy-setup" => Job::OmarchySetup(omarchy_setup(value, g)?),
        "--agents-panel" => match value {
            "clear" => {
                let keep = g.read("--keep-providers", agentspanel::parse_list)?;
                Job::AgentsClear(keep.unwrap_or_default())
            }
            "stale" => Job::AgentsStale,
            _ => return Err(ArgError::Invalid),
        },
        "--chat-http-warned" => {
            use httpwarned::Operation;
            Job::HttpWarned(match value {
                "list" => Operation::List,
                "add" => Operation::Add(g.need("--origin", |o| {
                    httpwarned::valid_origin(o).then(|| o.to_owned())
                })?),
                "import" => Operation::Import(own(g)?),
                "clear" => Operation::Clear,
                _ => return Err(ArgError::Invalid),
            })
        }
        _ => return Err(ArgError::Invalid),
    };
    g.end()?;
    Ok(Desktop { applet, job })
}

/// `--vault OPERATION [--method METHOD]` (1.x cli.py): a key slot command names its method,
/// `auto-unlock` has only one.
fn vault(op: &str, g: &mut Given) -> Result<Vault, ArgError> {
    let method = g.take("--method");
    g.end()?;
    Ok(match (op, method.as_deref()) {
        ("status", None) => Vault::Status,
        ("create", None) => Vault::Create,
        ("unlock", None | Some("passphrase")) => Vault::Unlock,
        ("lock", None) => Vault::Lock,
        ("change-passphrase", None) => Vault::ChangePassphrase,
        ("destroy", None) => Vault::Destroy,
        ("unlock" | "add-key" | "remove-key", Some("wallet")) | ("auto-unlock", None) => {
            Vault::Slot
        }
        _ => return Err(ArgError::Invalid),
    })
}

/// Only the command: no option of a usage run.
fn alone(command: Command) -> Args {
    Args {
        command,
        fixtures: None,
        http_allow: None,
        refresh: Vec::new(),
        session_bus: Vec::new(),
    }
}

/// Parses the arguments after the program name.
pub fn parse(args: &[std::ffi::OsString]) -> Result<Args, ArgError> {
    let mut given = Given(Vec::new());
    let known = FLAGS.iter().chain(&VALUES);
    #[cfg(feature = "test-transport")]
    let known = known.chain([
        &hw_core::test_transport::FIXTURE_FLAG,
        &hw_core::test_transport::PROBE_FLAG,
    ]);
    let known: Vec<&'static str> = known.copied().collect();
    let is_flag = |name: &str| {
        #[cfg(feature = "test-transport")]
        if name == hw_core::test_transport::PROBE_FLAG {
            return true;
        }
        FLAGS.contains(&name)
    };
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        let arg = arg.to_str().ok_or(ArgError::Invalid)?;
        let (name, inline) = match arg.split_once('=') {
            Some((n, v)) if n.starts_with("--") => (n, Some(v)),
            _ => (arg, None),
        };
        match name {
            "--data" => return Err(ArgError::DataRefused),
            "--migrate" => return Err(ArgError::MigrateDropped),
            // At once, whatever follows (as argparse does); neither takes a value.
            "--version" if inline.is_none() => return Ok(alone(Command::Version)),
            "--help" | "-h" if inline.is_none() => return Ok(alone(Command::Help)),
            _ => {}
        }
        let name = *known
            .iter()
            .find(|k| **k == name)
            .ok_or(ArgError::Invalid)?;
        if given.0.iter().any(|(n, _)| *n == name) {
            return Err(ArgError::Invalid);
        }
        let value = match (is_flag(name), inline) {
            (true, None) => String::new(),
            (true, Some(_)) => return Err(ArgError::Invalid),
            (false, Some(v)) => v.to_owned(),
            // `--name VALUE`, VALUE not an option.
            (false, None) => {
                let v = rest.next().and_then(|a| a.to_str());
                let v = v.filter(|v| *v == "-" || !v.starts_with('-'));
                v.ok_or(ArgError::Invalid)?.to_owned()
            }
        };
        given.0.push((name, value));
    }
    if let Some(op) = given.take("--vault") {
        return Ok(alone(Command::Vault(vault(&op, &mut given)?)));
    }
    for name in COMMANDS {
        if let Some(value) = given.take(name) {
            return Ok(alone(Command::Desktop(desktop(name, &value, &mut given)?)));
        }
    }
    snapshot(given)
}

/// `--json`, `--catalog`, `--detect` and their options.
fn snapshot(mut g: Given) -> Result<Args, ArgError> {
    #[cfg(feature = "test-transport")]
    if g.flag(hw_core::test_transport::PROBE_FLAG) {
        g.end()?;
        return Ok(alone(Command::Probe));
    }
    #[cfg(feature = "test-transport")]
    let fixtures = g
        .take(hw_core::test_transport::FIXTURE_FLAG)
        .map(Into::into);
    #[cfg(not(feature = "test-transport"))]
    let fixtures = None;
    g.flag("--json");
    let (catalog, detect) = (g.flag("--catalog"), g.flag("--detect"));
    let schema3 = g.read("--schema", |v| (v == "3").then_some(()))?.is_some();
    let http_allow = g.read("--http-allow", |v| (!v.is_empty()).then(|| v.to_owned()))?;
    let providers = g.take("--providers");
    let mut ids = |name| -> Result<Vec<ProviderId>, ArgError> {
        let ids = g.take(name).as_deref().map(provider_ids).transpose()?;
        Ok(ids.unwrap_or_default())
    };
    let refresh = ids("--refresh")?;
    if refresh.contains(&ProviderId::Claude) {
        return Err(ArgError::ClaudeRefreshHeldBack);
    }
    let session_bus = ids("--session-bus")?;
    // Only a provider that runs a program of its own may get the bus (037 decision 19).
    if session_bus.iter().any(|p| *p != ProviderId::Antigravity) {
        return Err(ArgError::Invalid);
    }
    g.end()?;
    let command = if catalog || detect {
        if schema3 {
            return Err(ArgError::SchemaWithCatalog);
        }
        // 1.x checks the ids only on usage runs (cli.py `_provider_ids` in the usage
        // branch): `--catalog` ignores the value of `--providers`, even a bad one.
        if catalog {
            Command::Catalog
        } else {
            Command::Detect
        }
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
        assert_eq!(p(&["--json", "--version"]), Ok(Command::Version));
        assert_eq!(p(&["--version", "--nope"]), Ok(Command::Version));
        assert_eq!(p(&["--nope", "--version"]), Err(ArgError::Invalid));
        assert_eq!(p(&["--version=1"]), Err(ArgError::Invalid));
        assert_eq!(p(&["--catalog", "-h"]), Ok(Command::Help));
        assert_eq!(p(&["--help"]), Ok(Command::Help));
        assert_eq!(p(&["--help=x"]), Err(ArgError::Invalid));
        assert_eq!(p(&["--detect", "--json"]), Ok(Command::Detect));
        assert_eq!(p(&["--detect", "--catalog"]), Ok(Command::Catalog));
        assert_eq!(
            p(&["--detect", "--schema=3"]),
            Err(ArgError::SchemaWithCatalog)
        );
    }

    /// 1.x test_vault.py `test_vault_cli_rejects_bad_arguments` and cli.py's method rules.
    #[test]
    fn vault_operations_and_methods() {
        use hw_vault::Operation as V;
        for (line, want) in [
            ("status", Some(V::Status)),
            ("create", Some(V::Create)),
            ("unlock", Some(V::Unlock)),
            ("unlock --method passphrase", Some(V::Unlock)),
            ("unlock --method=wallet", Some(V::Slot)),
            ("lock", Some(V::Lock)),
            ("change-passphrase", Some(V::ChangePassphrase)),
            ("destroy", Some(V::Destroy)),
            ("add-key --method wallet", Some(V::Slot)),
            ("remove-key --method wallet", Some(V::Slot)),
            ("auto-unlock", Some(V::Slot)),
            ("add-key", None),
            ("remove-key", None),
            ("add-key --method passphrase", None),
            ("auto-unlock --method wallet", None),
            ("unlock --method fido2", None),
            ("status --method passphrase", None),
            ("lock --method wallet", None),
            ("open", None),
            ("Status", None),
            ("status --vault status", None),
            ("status --applet 1", None),
            ("status --catalog", None),
            ("status --json", None),
            ("status --providers claude", None),
            ("status --prompts list", None),
            ("status --web-data purge", None),
        ] {
            let args: Vec<&str> = ["--vault"].into_iter().chain(line.split(' ')).collect();
            let want = want.map(Command::Vault).ok_or(ArgError::Invalid);
            assert_eq!(p(&args), want, "{line}");
        }
        assert_eq!(p(&["--vault"]), Err(ArgError::Invalid));
        assert_eq!(p(&["--method", "wallet"]), Err(ArgError::Invalid));
        // The hidden ones are options like any unknown one.
        for word in [hw_vault::WORKER_ARGUMENT, hw_vault::RELAY_ARGUMENT] {
            assert_eq!(p(&[word]), Err(ArgError::Invalid));
            assert_eq!(p(&["--vault", "status", word]), Err(ArgError::Invalid));
            assert!(!super::HELP.contains(word));
        }
    }

    #[test]
    fn the_help_names_every_option() {
        for name in super::FLAGS.iter().chain(&super::VALUES) {
            let named = super::HELP
                .split(|c: char| !(c.is_ascii_lowercase() || c == '-'))
                .any(|w| w == *name);
            assert!(named, "{name}");
        }
        assert!(super::HELP.starts_with("usage: hearthwire ") && super::HELP.ends_with('\n'));
        assert!(super::HELP.lines().all(|l| l.len() <= 100));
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
