from __future__ import annotations

import argparse
import json
import re
import resource
import signal
from collections.abc import Sequence

from . import __version__
from .core import (
    agentspanel, droppedfile, frontend, httpwarned, installinfo, legacy, omarchysetup, portowner, promptstore,
    settingsbackup, termination, usagehistory, vault, webdata, worker,
)
from .core.catalog import PROVIDER_IDS
from .core.snapshot import catalog_snapshot, collect_snapshot, detect_snapshot
from .core.webdata import HelperError

# Largest applet id or profile generation the plasmoid may pass.
MAX_INT_ARGUMENT = 2**31
# The plasmoid prints numbers plainly, so 0 or no leading zero (audit SEC-I2).
_INT_ARGUMENT = re.compile(r"0|[1-9][0-9]{0,9}")
# A port the plasmoid prints: no leading zero (audit SEC-I2).
_PORT_ARGUMENT = re.compile(r"[1-9][0-9]{0,4}")


def _bounded_int(value: str) -> int:
    """A plain decimal 0..2**31: no sign, leading zero, spaces, underscores or other digits."""
    if not _INT_ARGUMENT.fullmatch(value) or int(value) > MAX_INT_ARGUMENT:
        raise argparse.ArgumentTypeError(f"expected an integer from 0 to {MAX_INT_ARGUMENT}")
    return int(value)


def _port(value: str) -> int:
    """A plain decimal TCP port 1..65535: no sign, leading zero, spaces, underscores or other digits."""
    if not _PORT_ARGUMENT.fullmatch(value) or not portowner.MIN_PORT <= int(value) <= portowner.MAX_PORT:
        raise argparse.ArgumentTypeError("expected a port from 1 to 65535")
    return int(value)


def _private_address(value: str) -> str:
    """--address: exactly a private added site's host (192.168.1.20, [fd00::20]); see portowner."""
    if portowner.private_address(value) is None:
        raise argparse.ArgumentTypeError(
            "expected a canonical home-network IP address (10/8, 172.16/12, 192.168/16, or [IPv6] in fc00::/7)")
    return value


def _item_id(value: str) -> int:
    """A library item id: a plain decimal 1..2**31."""
    number = _bounded_int(value)
    if number < 1:
        raise argparse.ArgumentTypeError(f"expected an integer from 1 to {MAX_INT_ARGUMENT}")
    return number


def _model(value: str) -> str:
    if not promptstore.valid_model(value):
        raise argparse.ArgumentTypeError("expected a model name ([A-Za-z0-9._:/+-], 1 to 200, no leading -)")
    return value


def _hex_path(value: str) -> str:
    if droppedfile.decode_path(value) is None:
        raise argparse.ArgumentTypeError("expected an absolute path as lowercase hex")
    return value


def _site_ids(value: str) -> tuple[str, ...]:
    """1 to 207 comma-separated chat site ids, each checked, none twice."""
    try:
        return webdata.site_ids(value)
    except ValueError:
        raise argparse.ArgumentTypeError(
            "expected 1 to 207 distinct site ids (built-in or user- plus 8 hex digits), comma-separated"
        ) from None


def _provider_list(value: str) -> tuple[str, ...]:
    """``none`` or catalog ids, comma-joined, each once (the HEARTHWIRE_AGENTS_PANEL grammar)."""
    ids = agentspanel.parse_list(value)
    if ids is None:
        raise argparse.ArgumentTypeError("must be none or catalog provider ids, comma-separated, each once")
    return ids


def _origin(value: str) -> str:
    """--origin: exactly a canonical http://host:port (ChatSites.js httpWarnOrigin); never echoed."""
    if not httpwarned.valid_origin(value):
        raise argparse.ArgumentTypeError("expected an origin http://host:port as the widget writes it")
    return value


def _site_id(value: str) -> str:
    if not webdata.valid_site_id(value):
        raise argparse.ArgumentTypeError("expected a site id (built-in or user- plus 8 hex digits)")
    return value


def _given_once(argument_parser: argparse.ArgumentParser, namespace: argparse.Namespace,
                dest: str, option_string: str | None) -> None:
    """Refuse an option given a second time (also under an abbreviation or another of its names).

    argparse keeps the last one silently, so `--site a --site b` would act on b
    (audit SEC-I2). The message names the option, never its value.
    """
    given = getattr(namespace, "_given_options", None)
    if given is None:
        given = set()
        setattr(namespace, "_given_options", given)
    if dest in given:
        argument_parser.error(f"{option_string} may be given only once")
    given.add(dest)


class _StoreOnce(argparse.Action):
    """``store``, but only once."""

    def __call__(self, argument_parser, namespace, values, option_string=None):
        _given_once(argument_parser, namespace, self.dest, option_string)
        setattr(namespace, self.dest, values)


class _StoreTrueOnce(argparse.Action):
    """``store_true``, but only once."""

    def __init__(self, option_strings, dest, default=False, **kwargs):
        super().__init__(option_strings, dest, nargs=0, const=True, default=default, **kwargs)

    def __call__(self, argument_parser, namespace, values, option_string=None):
        _given_once(argument_parser, namespace, self.dest, option_string)
        setattr(namespace, self.dest, True)


def parser() -> argparse.ArgumentParser:
    result = argparse.ArgumentParser(
        prog="hearthwire",
        description="Read local AI CLI sessions and print subscription usage as JSON.",
        # Only the full option names (006 SEC INFO-A): `--addr` is not `--address`.
        # The widget and the scripts always spell them out (tests/test_cli_options.py).
        allow_abbrev=False,
    )
    # Every option below may appear at most once.
    result.register("action", None, _StoreOnce)
    result.register("action", "store", _StoreOnce)
    result.register("action", "store_true", _StoreTrueOnce)
    result.add_argument("--json", action="store_true", help="Print JSON (the default).")
    result.add_argument(
        "--providers",
        metavar="IDS",
        help="Comma-separated tracked provider IDs.",
    )
    result.add_argument(
        "--catalog",
        action="store_true",
        help="Print the provider catalog without reading credentials or using the network.",
    )
    result.add_argument(
        "--detect",
        action="store_true",
        help="Print the catalog and installed provider IDs without reading credentials or using the network.",
    )
    result.add_argument(
        "--web-data",
        choices=(*webdata.OPERATIONS, "purge"),
        help="Create, prune or delete Chat tab profile folders inside the unlocked encrypted folder; "
        "purge deletes the encrypted folder (no network, no credentials).",
    )
    result.add_argument(
        "--store",
        choices=webdata.STORES,
        help="Profile store for --web-data prepare/prune/remove-site/remove (only 'encrypted').",
    )
    result.add_argument(
        "--applet",
        type=_bounded_int,
        metavar="N",
        help="Applet id (1 or more) for --web-data, --usage-history and --settings-backup; "
        "2147483648 is the hearthwire-hyprland app's, and the only one it may use.",
    )
    result.add_argument(
        "--generation", type=_bounded_int, metavar="G", help="Generation for --web-data prepare/prune/remove-site.",
    )
    result.add_argument("--keep", type=_bounded_int, metavar="G", help="Generation --web-data remove keeps.")
    result.add_argument(
        "--sites", type=_site_ids, metavar="IDS", help="Site folders --web-data prepare creates (comma-separated).",
    )
    result.add_argument(
        "--known", type=_site_ids, metavar="IDS", help="Site folders --web-data prune keeps (comma-separated).",
    )
    result.add_argument("--site", type=_site_id, metavar="ID", help="Site folder --web-data remove-site deletes.")
    result.add_argument(
        "--vault",
        choices=vault.OPERATIONS,
        help="Manage the passphrase-encrypted Chat folder (no network, no credentials).",
    )
    result.add_argument(
        "--method",
        choices=vault.METHODS,
        help="Unlock method for --vault unlock (default passphrase); add-key and remove-key take wallet. "
             "wallet is KDE Wallet in the Plasma widget and the Secret Service keyring in the app "
             "(HEARTHWIRE_FRONTEND=app).",
    )
    result.add_argument(
        "--prompts",
        choices=promptstore.OPERATIONS,
        help="Saved prompts and personas inside the unlocked encrypted folder (no network, no credentials).",
    )
    result.add_argument("--kind", choices=promptstore.KINDS, help="Item kind for --prompts add.")
    result.add_argument("--id", type=_item_id, metavar="N", help="Item id for --prompts replace/remove/set-persona.")
    result.add_argument("--model", type=_model, metavar="NAME", help="Ollama model for --prompts set-persona.")
    result.add_argument("--none", action="store_true", help="Clear the model's persona (--prompts set-persona).")
    result.add_argument(
        "--read-dropped",
        type=_hex_path,
        metavar="HEX",
        help="Print the text of one dropped text file (path as UTF-8 hex; no network, no credentials).",
    )
    result.add_argument(
        "--port-owner",
        type=_port,
        metavar="PORT",
        help="Say whether you, a trusted system account, another user, or nobody listens on "
        "this loopback port (reads /proc/net only; no network, no credentials).",
    )
    result.add_argument(
        "--address",
        type=_private_address,
        metavar="IP",
        help="With --port-owner: a home-network address instead of loopback; 'remote' when it isn't "
        "one of this computer's own addresses (reads /proc/net only).",
    )
    result.add_argument(
        "--install-info",
        action="store_true",
        help="Say where the helper and the widget are installed (user, system or other) and which "
        "distribution family this is, to spot a script install hiding the package "
        "(fixed words only; no network, no credentials).",
    )
    result.add_argument(
        "--usage-history",
        choices=usagehistory.OPERATIONS,
        help="Opt-in usage history of one widget (--applet N): read the last 7 days, record one "
        "sample, or clear it; clear --all deletes every widget's (no network, no credentials).",
    )
    result.add_argument(
        "--all",
        action="store_true",
        dest="all_applets",
        help="Every widget's history, for --usage-history clear (instead of --applet; not in app mode).",
    )
    result.add_argument(
        "--sample",
        metavar="PAIRS",
        help="provider.metric=PERCENT_USED,... for --usage-history record.",
    )
    result.add_argument(
        "--settings-backup",
        choices=settingsbackup.OPERATIONS,
        help="Settings backup file: status, export (the applied settings of widget --applet N, read "
        "from Plasma's own config, or from the app's settings file in app mode) or import "
        "(no network, no credentials).",
    )
    # Settings once came in argv, readable by every local user (audit M1). The
    # option stays only to be refused by name, without echoing its value.
    result.add_argument("--data", help=argparse.SUPPRESS)
    result.add_argument(
        "--migrate",
        choices=legacy.OPERATIONS,
        help="One-time move of the former release's data, wallet key and widgets "
        "(run by scripts/install.sh only, never in app mode; no network, no credentials).",
    )
    result.add_argument(
        "--omarchy-setup",
        choices=omarchysetup.OPERATIONS,
        help="Omarchy extras for the hearthwire-hyprland app: status, or add/remove one item "
        "(--keybind, --autostart or --bar) (no network, no credentials).",
    )
    result.add_argument(
        "--keybind", action="store_true",
        help="The Hyprland key and window rules, for --omarchy-setup add/remove (add needs --key).",
    )
    result.add_argument(
        "--autostart", action="store_true", help="Start at login, for --omarchy-setup add/remove.",
    )
    result.add_argument("--bar", action="store_true", help="The Omarchy bar module, for --omarchy-setup add/remove.")
    result.add_argument(
        "--key", metavar="KEY",
        help="The key for --omarchy-setup add --keybind, exactly as SUPER+CTRL+ALT+SHIFT+K "
        "(modifiers in that order, at least one of SUPER, CTRL and ALT; K is A-Z, 0-9 or F1-F12).",
    )
    result.add_argument(
        "--agents-panel",
        choices=agentspanel.OPERATIONS,
        help="clear: delete Hearthwire's records in Omarchy's Agents panel folder (no network, no credentials).",
    )
    result.add_argument(
        "--keep-providers", type=_provider_list, metavar="IDS",
        help="Records --agents-panel clear keeps: catalog ids, comma-separated, or none.",
    )
    result.add_argument(
        "--chat-http-warned",
        choices=httpwarned.OPERATIONS,
        help="The http sites whose 'not secure' warning you confirmed, kept in a private file: list, "
        "add one (--origin), import widget --applet N's list from Plasma's config once, or clear "
        "(no network, no credentials).",
    )
    result.add_argument(
        "--origin", type=_origin, metavar="ORIGIN",
        help="The site for --chat-http-warned add, exactly http://host:port.",
    )
    result.add_argument("--version", action="version", version=__version__)
    return result


def _check_setup_arguments(args: argparse.Namespace, argument_parser: argparse.ArgumentParser) -> None:
    """--omarchy-setup status takes no item; add and remove take exactly one; --key only with add --keybind.

    The key's own value is checked by the setup itself (bad-key) and never echoed here.
    """
    items = [name for name, used in (("--keybind", args.keybind), ("--autostart", args.autostart),
                                     ("--bar", args.bar)) if used]
    operation = args.omarchy_setup
    if operation is None:
        for name in [*items, *(["--key"] if args.key is not None else [])]:
            argument_parser.error(f"{name} needs --omarchy-setup")
        return
    if operation == "status":
        if items or args.key is not None:
            argument_parser.error(f"{(items or ['--key'])[0]} cannot be combined with --omarchy-setup status")
        return
    if len(items) != 1:
        argument_parser.error(f"--omarchy-setup {operation} needs exactly one of --keybind, --autostart and --bar")
    needs_key = operation == "add" and items == ["--keybind"]
    if needs_key and args.key is None:
        argument_parser.error("--omarchy-setup add --keybind needs --key")
    if not needs_key and args.key is not None:
        argument_parser.error("--key is only for --omarchy-setup add --keybind")


def _check_prompt_arguments(args: argparse.Namespace, argument_parser: argparse.ArgumentParser) -> None:
    """--kind only for add; --id for replace/remove/set-persona; --model/--none for set-persona."""
    operation = args.prompts
    if operation is None:
        for name, used in (("--kind", args.kind is not None), ("--id", args.id is not None),
                           ("--model", args.model is not None), ("--none", args.none)):
            if used:
                argument_parser.error(f"{name} needs --prompts")
        return
    if (args.kind is not None) != (operation == "add"):
        argument_parser.error("--prompts add needs --kind" if operation == "add" else "--kind is only for --prompts add")
    if operation in ("replace", "remove") and args.id is None:
        argument_parser.error(f"--prompts {operation} needs --id")
    if operation in ("list", "add") and args.id is not None:
        argument_parser.error(f"--id cannot be combined with --prompts {operation}")
    if (args.model is not None) != (operation == "set-persona"):
        argument_parser.error("--prompts set-persona needs --model" if operation == "set-persona"
                              else "--model is only for --prompts set-persona")
    if args.none and operation != "set-persona":
        argument_parser.error("--none is only for --prompts set-persona")
    if operation == "set-persona" and (args.id is None) == (not args.none):
        argument_parser.error("--prompts set-persona needs exactly one of --id and --none")


def _check_http_warned_arguments(args: argparse.Namespace, argument_parser: argparse.ArgumentParser) -> None:
    """--origin only and always with --chat-http-warned add; --applet N (N >= 1) only and always with import."""
    operation = args.chat_http_warned
    if (args.origin is not None) != (operation == "add"):
        argument_parser.error("--chat-http-warned add needs --origin" if operation == "add"
                              else "--origin is only for --chat-http-warned add")
    if operation is None:
        return
    if (args.applet is not None) != (operation == "import"):
        argument_parser.error("--chat-http-warned import needs --applet" if operation == "import"
                              else f"--applet cannot be combined with --chat-http-warned {operation}")
    if args.applet is not None and args.applet < 1:
        argument_parser.error(f"--applet must be from 1 to {MAX_INT_ARGUMENT}")


def _check_history_and_backup_arguments(args: argparse.Namespace, argument_parser: argparse.ArgumentParser) -> None:
    """--sample only and always with --usage-history record. --usage-history needs --applet N (N >= 1),
    except clear --all, which takes none. --settings-backup export needs --applet N; status and import
    accept it and ignore it. --data is refused everywhere."""
    if args.data is not None:
        argument_parser.error("--data is not accepted: --settings-backup export --applet N reads the settings itself")
    if (args.sample is not None) != (args.usage_history == "record"):
        argument_parser.error("--usage-history record needs --sample" if args.usage_history == "record"
                              else "--sample is only for --usage-history record")
    if args.all_applets and args.usage_history != "clear":
        argument_parser.error("--all is only for --usage-history clear")
    if args.usage_history is None and args.settings_backup is None:
        return
    if args.applet is not None and args.applet < 1:
        argument_parser.error(f"--applet must be from 1 to {MAX_INT_ARGUMENT}")
    if args.usage_history is not None and args.all_applets == (args.applet is not None):
        argument_parser.error("--usage-history clear needs exactly one of --applet and --all"
                              if args.usage_history == "clear" else f"--usage-history {args.usage_history} needs --applet")
    if args.settings_backup == "export" and args.applet is None:
        argument_parser.error("--settings-backup export needs --applet")


def _check_helper_arguments(args: argparse.Namespace, argument_parser: argparse.ArgumentParser) -> None:
    """--web-data, --vault, --prompts, --read-dropped, --port-owner, --install-info,
    --usage-history, --settings-backup, --migrate, --omarchy-setup, --agents-panel and
    --chat-http-warned stand alone."""
    if args.method is not None and args.vault is None:
        argument_parser.error("--method needs --vault")
    if args.address is not None and args.port_owner is None:
        argument_parser.error("--address needs --port-owner")
    if args.vault is not None:
        if args.method is not None and args.vault not in vault.METHOD_OPERATIONS:
            argument_parser.error(f"--method cannot be combined with --vault {args.vault}")
        if args.vault in ("add-key", "remove-key") and args.method != "wallet":
            argument_parser.error(f"--vault {args.vault} needs --method wallet")
    _check_prompt_arguments(args, argument_parser)
    _check_history_and_backup_arguments(args, argument_parser)
    _check_setup_arguments(args, argument_parser)
    _check_http_warned_arguments(args, argument_parser)
    if args.keep_providers is not None and args.agents_panel is None:
        argument_parser.error("--keep-providers needs --agents-panel")
    modes = [
        name for name, used in (
            ("--web-data", args.web_data is not None),
            ("--vault", args.vault is not None),
            ("--prompts", args.prompts is not None),
            ("--read-dropped", args.read_dropped is not None),
            ("--port-owner", args.port_owner is not None),
            ("--install-info", args.install_info),
            ("--usage-history", args.usage_history is not None),
            ("--settings-backup", args.settings_backup is not None),
            ("--migrate", args.migrate is not None),
            ("--omarchy-setup", args.omarchy_setup is not None),
            ("--agents-panel", args.agents_panel is not None),
            ("--chat-http-warned", args.chat_http_warned is not None),
        ) if used
    ]
    if len(modes) > 1:
        argument_parser.error(f"{modes[0]} and {modes[1]} cannot be combined")
    snapshot_options = [
        name for name, used in (
            ("--json", args.json),
            ("--providers", args.providers is not None),
            ("--catalog", args.catalog),
            ("--detect", args.detect),
        ) if used
    ]
    web_options = [
        name for name, used in (
            ("--store", args.store is not None),
            ("--applet", args.applet is not None),
            ("--generation", args.generation is not None),
            ("--keep", args.keep is not None),
            ("--sites", args.sites is not None),
            ("--known", args.known is not None),
            ("--site", args.site is not None),
        ) if used
    ]
    if args.usage_history is not None or args.settings_backup is not None or args.chat_http_warned is not None:
        # --applet is theirs too (checked above).
        others = snapshot_options + [name for name in web_options if name != "--applet"]
        if others:
            argument_parser.error(f"{others[0]} cannot be combined with {modes[0]}")
        return
    if (args.port_owner is not None or args.prompts is not None or args.read_dropped is not None
            or args.migrate is not None or args.install_info or args.omarchy_setup is not None
            or args.agents_panel is not None):
        others = snapshot_options + web_options
        if others:
            argument_parser.error(f"{others[0]} cannot be combined with {modes[0]}")
        return
    if args.web_data is None and args.vault is None:
        if web_options:
            argument_parser.error(f"{web_options[0]} needs --web-data")
        return
    if args.web_data is not None and args.vault is not None:
        argument_parser.error("--web-data and --vault cannot be combined")
    if snapshot_options:
        argument_parser.error(f"{snapshot_options[0]} cannot be combined with --web-data or --vault")
    if args.vault is not None:
        if web_options:
            argument_parser.error(f"{web_options[0]} needs --web-data")
        return
    if args.web_data == "purge":
        if web_options:
            argument_parser.error(f"{web_options[0]} cannot be combined with --web-data purge")
        return
    if args.store is None or args.applet is None:
        argument_parser.error("--web-data needs --store and --applet")
    if args.applet < 1:
        # Plasma applet ids start at 1, as for --usage-history.
        argument_parser.error(f"--applet must be from 1 to {MAX_INT_ARGUMENT}")
    if args.web_data == "remove":
        if args.generation is not None:
            argument_parser.error("--generation is not for --web-data remove")
    else:
        if args.generation is None:
            argument_parser.error(f"--web-data {args.web_data} needs --generation")
        if args.keep is not None:
            argument_parser.error("--keep is only for --web-data remove")
    for option, value, operation in (
        ("--sites", args.sites, "prepare"), ("--known", args.known, "prune"), ("--site", args.site, "remove-site"),
    ):
        if value is not None and args.web_data != operation:
            argument_parser.error(f"{option} is only for --web-data {operation}")
    if args.web_data == "prune" and args.known is None:
        argument_parser.error("--web-data prune needs --known")
    if args.web_data == "remove-site" and args.site is None:
        argument_parser.error("--web-data remove-site needs --site")


def _provider_ids(value: str | None, argument_parser: argparse.ArgumentParser):
    if value is None:
        return None
    ids = [item.strip() for item in value.split(",") if item.strip()]
    invalid = [item for item in ids if item not in PROVIDER_IDS]
    if invalid:
        argument_parser.error(f"unsupported provider(s): {', '.join(invalid)}")
    return list(dict.fromkeys(ids))


def _frontend() -> str | None:
    """The front end from HEARTHWIRE_FRONTEND (never from argv); None for a bad value (task 011)."""
    try:
        return frontend.mode()
    except HelperError:
        return None


def _default_sigchld() -> None:
    """SIGCHLD to its default for every command (task 011d, audit N4).

    Inherited as ignored, the kernel reaps exited children itself: their exit
    codes are lost and a pid could be reused while it is still held.
    """
    try:
        signal.signal(signal.SIGCHLD, signal.SIG_DFL)
    except ValueError:
        pass  # Not the main thread (an in-process caller): left as it is.


def _no_core_dumps() -> None:
    """RLIMIT_CORE 0/0 for every command (task 017 H2 round 2).

    A run the widget starts inherits plasmashell's limit, and a core file
    would hold what the helper had in memory (a token, a prompt, a key). Soft
    and hard are both 0, so no child can raise it again. Lowering a limit
    cannot normally fail, and a helper that stops over it would be worse than
    one that runs, so an error is left quiet (the same stance as the worker's
    PR_SET_DUMPABLE, which "may fail"); nothing is printed (the helper keeps
    stderr empty).
    """
    try:
        resource.setrlimit(resource.RLIMIT_CORE, (0, 0))
    except (OSError, ValueError):
        pass


def main(argv: Sequence[str] | None = None, *, split: bool | None = None) -> int:
    """Run one command; its exit status.

    ``split`` (task 011d): --vault and --prompts run in a worker process
    (core/worker.py). The default is to split only for the real command line
    (``argv`` None: ``python3 -m hearthwire`` and the console script).
    """
    _no_core_dumps()
    _default_sigchld()
    argument_parser = parser()
    args = argument_parser.parse_args(argv)
    _check_helper_arguments(args, argument_parser)
    current = _frontend()
    # Task 011: --migrate rewrites Plasma's own files, so the app may never run it.
    refused = current is None or (current == frontend.APP and args.migrate is not None)
    stopped = False
    publish = False
    if refused:
        payload = {"ok": False, "error": "bad-frontend"}
    elif args.applet is not None and not frontend.applet_allowed(args.applet, current):
        # Task 011: the app's reserved id in app mode only, never in Plasma mode.
        payload = {"ok": False, "error": "applet-not-found"}
    elif current == frontend.APP and args.all_applets:
        # Task 011: --all would clear the widgets' history too; the app clears its own with --applet.
        payload = {"ok": False, "error": "applet-not-found"}
    elif args.port_owner is not None:
        payload = _port_owner_reply(args.port_owner, args.address)
    elif args.install_info:
        payload = _helper_reply(installinfo.run)
    elif args.web_data == "purge":
        payload = _helper_reply(vault.purge)
    elif args.web_data is not None:
        payload = _helper_reply(lambda: webdata.run(
            args.web_data, args.store, args.applet, generation=args.generation, keep=args.keep,
            sites=args.sites, known=args.known, site=args.site,
        ))
    elif args.vault is not None or args.prompts is not None:
        if (argv is None) if split is None else split:
            # Task 011d: the same run, in a worker that a SIGKILL of this process still stops.
            return worker.run(lambda: main(argv, split=False))
        if args.vault is not None:
            payload, stopped = _stoppable_reply(lambda: vault.run(args.vault, method=args.method))
        else:
            payload, stopped = _stoppable_reply(lambda: promptstore.run(
                args.prompts, kind=args.kind, item=args.id, model=args.model,
            ))
    elif args.read_dropped is not None:
        payload = _dropped_reply(args.read_dropped)
    elif args.usage_history is not None:
        payload = _helper_reply(lambda: usagehistory.run(
            args.usage_history, applet=args.applet, every_applet=args.all_applets, sample=args.sample,
        ))
    elif args.settings_backup is not None:
        payload = _helper_reply(lambda: settingsbackup.run(args.settings_backup, applet=args.applet))
    elif args.migrate is not None:
        payload = _helper_reply(lambda: legacy.run_operation(args.migrate))
    elif args.omarchy_setup is not None:
        item = "keybind" if args.keybind else "autostart" if args.autostart else "bar" if args.bar else None
        # Review A L4: a stop signal during the configerrors check puts the old bytes back first.
        payload, stopped = _stoppable_reply(lambda: omarchysetup.run(args.omarchy_setup, item=item, key=args.key))
    elif args.agents_panel is not None:
        payload = _helper_reply(lambda: agentspanel.clear(args.keep_providers or ()))
    elif args.chat_http_warned is not None:
        payload = _helper_reply(lambda: httpwarned.run(args.chat_http_warned, origin=args.origin, applet=args.applet))
    elif args.catalog:
        payload = catalog_snapshot()
    elif args.detect:
        payload = detect_snapshot()
    else:
        requested = _provider_ids(args.providers, argument_parser)
        payload = collect_snapshot(
            provider_ids=requested,
        )
        # Task 015: the app's usage run (--providers) may ask for Agents-panel records and the bar file.
        publish = args.providers is not None
    print(json.dumps(payload, ensure_ascii=False, separators=(",", ":")))
    if publish:
        agentspanel.publish(payload, requested=requested)  # Flushes the reply first; never raises or prints.
    if refused:
        return 2
    if stopped:
        return termination.EXIT_CODE
    return 0


def _helper_reply(action) -> dict[str, object]:
    """Run a helper action (--web-data, --vault, --usage-history...); any surprise becomes a bare error code.

    No traceback, path or message may reach stdout or stderr.
    """
    try:
        return action()
    except Exception:  # noqa: BLE001 - fail closed with a code only
        return {"ok": False, "error": "os-error"}


def _stoppable_reply(action) -> tuple[dict[str, object], bool]:
    """--vault and --prompts, the flows whose children can wait for the user (task 011c).

    SIGTERM, SIGHUP and SIGINT stop the run at its next wait point. By the time
    Stopped gets here the flow has stopped its own children and undone the
    unfinished step; the reply is fixed, and so is the exit status (main).
    """
    with termination.handling():
        try:
            return _helper_reply(action), False
        except termination.Stopped:
            return termination.reply(), True


def _dropped_reply(value: str) -> dict[str, object]:
    """The file's text or a code only; any surprise fails closed as os-error."""
    try:
        return droppedfile.run(value)
    except Exception:  # noqa: BLE001 - fail closed with a code only
        return {"ok": False, "error": "os-error"}


def _port_owner_reply(port: int, address: str | None = None) -> dict[str, object]:
    """The owner word only; any surprise fails closed as unreadable."""
    try:
        return portowner.run(port) if address is None else portowner.run(port, address=address)
    except Exception:  # noqa: BLE001 - fail closed with a code only
        return {"ok": False, "error": "unreadable"}


def print_json() -> int:
    """Console-script compatibility entry point."""
    return main()
