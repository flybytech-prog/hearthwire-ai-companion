"""The Chat tab's "http is not secure" confirmations, kept by the helper (task 017 H2c, --chat-http-warned).

Every folder here is under tmp_path; the real data folder and Plasma's real
rc file are never read.
"""

import ast
import json
import os
import stat
import subprocess
import sys
from pathlib import Path

import pytest

from hearthwire import cli
from hearthwire.core import appletconfig, httpwarned

SOURCE = Path(httpwarned.__file__)
SRC = SOURCE.parents[2]
APPLET = 21
FILE = "sites.json"


@pytest.fixture
def home(tmp_path, monkeypatch):
    """Every XDG base and HOME inside tmp_path; returns the store folder path."""
    monkeypatch.setenv("HOME", str(tmp_path / "home"))
    monkeypatch.setenv("XDG_DATA_HOME", str(tmp_path / "data"))
    monkeypatch.setenv("XDG_CONFIG_HOME", str(tmp_path / "config"))
    (tmp_path / "home").mkdir()
    return tmp_path / "data" / "hearthwire" / "chat-http-warned"


def cli_reply(capsys, *argv):
    assert cli.main(list(argv)) == 0
    captured = capsys.readouterr()
    assert captured.err == ""
    assert captured.out.count("\n") == 1
    return json.loads(captured.out)


def listed(capsys):
    return cli_reply(capsys, "--chat-http-warned", "list")


def add(capsys, origin):
    return cli_reply(capsys, "--chat-http-warned", "add", "--origin", origin)


def stored(home):
    return json.loads((home / FILE).read_text(encoding="ascii"))


def write_store(home, document):
    home.mkdir(parents=True, exist_ok=True)
    home.parent.chmod(0o700)
    home.chmod(0o700)
    data = document if isinstance(document, (bytes, str)) else json.dumps(document)
    (home / FILE).write_bytes(data.encode() if isinstance(data, str) else data)
    (home / FILE).chmod(0o600)


def document(origins):
    return {"format": "hearthwire-http-warned", "version": 1, "origins": origins}


def write_rc(tmp_path, sites_line, *, applet=APPLET, plugin=appletconfig.PLUGIN):
    """Plasma's appletsrc with one widget whose General group holds ``sites_line`` (None: no key)."""
    config = tmp_path / "config"
    config.mkdir(exist_ok=True)
    group = f"[Containments][2][Applets][{applet}]"
    text = f"{group}\nimmutability=1\nplugin={plugin}\n\n{group}[Configuration][General]\nrefreshInterval=300\n"
    if sites_line is not None:
        text += f"chatHttpWarnedSites={sites_line}\n"
    path = config / appletconfig.APPLETSRC
    path.write_text(text, encoding="utf-8")
    path.chmod(0o644)  # As Plasma leaves it.
    return path


def many(count, start=0):
    return [f"http://host{index}.lan:80" for index in range(start, start + count)]


# --- list and add ---------------------------------------------------------------------------------


def test_list_with_nothing_stored_is_empty_and_creates_nothing(home, tmp_path, capsys):
    assert listed(capsys) == {"ok": True, "origins": []}
    assert not (tmp_path / "data").exists()


def test_add_stores_the_origin_privately_and_list_returns_it(home, capsys):
    assert add(capsys, "http://printer.lan:80") == {"ok": True, "origins": ["http://printer.lan:80"]}
    assert listed(capsys) == {"ok": True, "origins": ["http://printer.lan:80"]}
    assert stat.S_IMODE(os.stat(home).st_mode) == 0o700
    assert stat.S_IMODE(os.stat(home.parent).st_mode) == 0o700
    assert stat.S_IMODE(os.stat(home / FILE).st_mode) == 0o600
    assert stat.S_IMODE(os.stat(home / "sites.lock").st_mode) == 0o600
    assert stored(home) == document(["http://printer.lan:80"])
    assert sorted(os.listdir(home)) == ["sites.json", "sites.lock"]


def test_files_are_private_even_with_an_open_umask(home, capsys):
    old = os.umask(0)
    try:
        add(capsys, "http://printer.lan:80")
    finally:
        os.umask(old)
    assert stat.S_IMODE(os.stat(home).st_mode) == 0o700
    assert stat.S_IMODE(os.stat(home / FILE).st_mode) == 0o600
    assert stat.S_IMODE(os.stat(home / "sites.lock").st_mode) == 0o600


def test_a_too_open_folder_or_file_is_made_private_again(home, capsys):
    write_store(home, document(["http://a.lan:80"]))
    home.chmod(0o755)
    (home / FILE).chmod(0o644)
    assert listed(capsys) == {"ok": True, "origins": ["http://a.lan:80"]}
    assert stat.S_IMODE(os.stat(home).st_mode) == 0o700
    assert stat.S_IMODE(os.stat(home / FILE).st_mode) == 0o600


def test_new_origins_go_last_and_a_known_one_keeps_its_place(home, capsys):
    add(capsys, "http://a.lan:80")
    add(capsys, "http://b.lan:8080")
    assert add(capsys, "http://a.lan:80")["origins"] == ["http://a.lan:80", "http://b.lan:8080"]
    assert add(capsys, "http://c.lan:1")["origins"] == ["http://a.lan:80", "http://b.lan:8080", "http://c.lan:1"]


def test_adding_a_known_origin_writes_nothing(home, capsys):
    add(capsys, "http://a.lan:80")
    before = os.stat(home / FILE)
    add(capsys, "http://a.lan:80")
    after = os.stat(home / FILE)
    assert (after.st_ino, after.st_mtime_ns) == (before.st_ino, before.st_mtime_ns)


def test_at_most_200_origins_are_kept_the_newest(home, capsys):
    write_store(home, document(many(200)))
    reply = add(capsys, "http://newest.lan:80")
    assert len(reply["origins"]) == 200
    assert reply["origins"][0] == "http://host1.lan:80"
    assert reply["origins"][-1] == "http://newest.lan:80"
    assert "http://host0.lan:80" not in reply["origins"]
    assert stored(home)["origins"] == reply["origins"]


def test_writes_are_atomic_through_an_exclusive_temporary(home, capsys, monkeypatch):
    add(capsys, "http://a.lan:80")
    calls = []
    real_open, real_replace = os.open, os.replace

    def spy_open(path, flags, *args, **kwargs):
        if str(path).startswith(FILE + "."):
            calls.append(("open", flags))
        return real_open(path, flags, *args, **kwargs)

    def spy_replace(source, target, *args, **kwargs):
        calls.append(("replace", str(source), str(target)))
        return real_replace(source, target, *args, **kwargs)

    monkeypatch.setattr(os, "open", spy_open)
    monkeypatch.setattr(os, "replace", spy_replace)
    add(capsys, "http://b.lan:80")
    assert calls[0][0] == "open"
    flags = calls[0][1]
    assert flags & os.O_EXCL and flags & os.O_NOFOLLOW and flags & os.O_CREAT
    assert calls[1][0] == "replace" and calls[1][2] == FILE
    assert sorted(os.listdir(home)) == ["sites.json", "sites.lock"]


def test_a_failed_write_keeps_the_old_file_and_leaves_no_temporary(home, capsys, monkeypatch):
    add(capsys, "http://a.lan:80")

    def fail(*args, **kwargs):
        raise OSError("disk full")

    monkeypatch.setattr(os, "fsync", fail)
    assert add(capsys, "http://b.lan:80") == {"ok": False, "error": "os-error"}
    assert stored(home) == document(["http://a.lan:80"])
    assert sorted(os.listdir(home)) == ["sites.json", "sites.lock"]


def test_stale_temporaries_are_removed_under_the_lock(home, capsys):
    add(capsys, "http://a.lan:80")
    (home / "sites.json.0123456789abcdef.tmp").write_text("x")
    (home / "keep-me").write_text("x")
    add(capsys, "http://b.lan:80")
    assert sorted(os.listdir(home)) == ["keep-me", "sites.json", "sites.lock"]


@pytest.mark.parametrize("content", [
    b"", b"not json", b"[]", b'{"format":"hearthwire-http-warned","version":2,"origins":[]}',
    b'{"format":"other","version":1,"origins":["http://a.lan:80"]}',
    b'{"format":"hearthwire-http-warned","version":true,"origins":["http://a.lan:80"]}',
    b'{"format":"hearthwire-http-warned","version":1,"origins":"http://a.lan:80"}',
    b'{"format":"hearthwire-http-warned","version":1,"origins":[],"extra":1}',
    b'{"format":"hearthwire-http-warned","format":"hearthwire-http-warned","version":1,"origins":[]}',
    b'{"format":"hearthwire-http-warned","version":1,"origins":[[["http://a.lan:80"]]]}',
    b"\xff\xfe",
])
def test_a_corrupt_or_wrong_format_file_counts_as_empty(home, capsys, content):
    write_store(home, content)
    assert listed(capsys) == {"ok": True, "origins": []}
    assert add(capsys, "http://b.lan:80")["origins"] == ["http://b.lan:80"]


def test_an_oversized_file_counts_as_empty(home, capsys):
    write_store(home, json.dumps(document(["http://a.lan:80"])) + " " * (64 * 1024))
    assert listed(capsys) == {"ok": True, "origins": []}


def test_odd_and_repeated_stored_entries_are_skipped(home, capsys):
    write_store(home, document(["http://a.lan:80", 7, None, "https://b.lan:443", "http://a.lan:80",
                                "http://B.lan:80", "http://c.lan:80"]))
    assert listed(capsys)["origins"] == ["http://a.lan:80", "http://c.lan:80"]


# --- the origin grammar: ChatSites.js httpWarnOrigin(item) === item ------------------------------


@pytest.mark.parametrize("origin", [
    "http://a.lan:80", "http://example.com:8080", "http://192.168.1.20:3000", "http://[::1]:11434",
    "http://localhost:1", "http://x:65535", "http://a-b.c-d:80", "http://example.com.:80", "http://-:80",
    "http://" + "a" * 287 + ":65535",  # 300 characters.
])
def test_canonical_origins_are_valid(origin):
    assert httpwarned.valid_origin(origin)


@pytest.mark.parametrize("origin", [
    "", "http://", "http://a.lan", "http://a.lan:", "http://a.lan:80/", "http://a.lan:80/x", "http://a.lan:80?q",
    "http://a.lan:80#f", "https://a.lan:443", "HTTP://a.lan:80", "Http://a.lan:80", "http://A.lan:80",
    "http://a.lan:080", "http://a.lan:0", "http://a.lan:65536", "http://a.lan:123456", "http://a.lan:+80",
    "http://.a.lan:80", "http://a..lan:80", "http://user@a.lan:80", "http://a_b.lan:80", "http://a lan:80",
    "http://a.lan:80\n", " http://a.lan:80", "http://[::2]:80", "http://[::1]", "http://[::1]:080",
    "http://[fd00::1]:80", "http://a%2e.lan:80", "http://a\\b:80", "http:/a.lan:80", "http:a.lan:80",
    "http://a.lan:٨٠", "http://ａ.lan:80", "http://a.lan:80:80", "javascript:alert(1)",
    "http://" + "a" * 288 + ":65535",  # 301 characters.
    None, 80, ["http://a.lan:80"],
])
def test_everything_else_is_refused(origin):
    assert not httpwarned.valid_origin(origin)


def test_the_module_refuses_a_bad_origin_and_writes_nothing(home, tmp_path):
    assert httpwarned.run("add", origin="http://a.lan:80/") == {"ok": False, "error": "bad-origin"}
    assert not (tmp_path / "data").exists()


@pytest.mark.parametrize("origin", ["http://a.lan:80/", "https://a.lan:443", "http://secret.example"])
def test_the_cli_refuses_a_bad_origin_without_echoing_it(home, tmp_path, capsys, origin):
    with pytest.raises(SystemExit) as raised:
        cli.main(["--chat-http-warned", "add", "--origin", origin])
    assert raised.value.code == 2
    captured = capsys.readouterr()
    assert captured.out == ""
    assert origin not in captured.err and "a.lan" not in captured.err and "secret" not in captured.err
    assert not (tmp_path / "data").exists()


# --- refused places -------------------------------------------------------------------------------


def test_a_symlinked_store_folder_is_refused(home, tmp_path, capsys):
    elsewhere = tmp_path / "elsewhere"
    elsewhere.mkdir()
    home.parent.mkdir(parents=True)
    home.symlink_to(elsewhere)
    assert add(capsys, "http://a.lan:80") == {"ok": False, "error": "symlink"}
    assert listed(capsys) == {"ok": False, "error": "symlink"}
    assert cli_reply(capsys, "--chat-http-warned", "clear") == {"ok": False, "error": "symlink"}
    assert os.listdir(elsewhere) == []
    assert home.is_symlink()


def test_a_symlinked_app_folder_is_refused(home, tmp_path, capsys):
    elsewhere = tmp_path / "elsewhere"
    elsewhere.mkdir()
    (tmp_path / "data").mkdir()
    home.parent.symlink_to(elsewhere)
    assert add(capsys, "http://a.lan:80") == {"ok": False, "error": "symlink"}
    assert os.listdir(elsewhere) == []


@pytest.mark.parametrize("name", [FILE, "sites.lock"])
def test_a_symlinked_file_is_refused_and_its_target_untouched(home, tmp_path, capsys, name):
    add(capsys, "http://a.lan:80")
    target = tmp_path / "precious"
    target.write_text("keep")
    target.chmod(0o644)
    (home / name).unlink()
    (home / name).symlink_to(target)
    assert add(capsys, "http://b.lan:80") == {"ok": False, "error": "symlink"}
    assert target.read_text() == "keep"
    assert stat.S_IMODE(os.stat(target).st_mode) == 0o644
    if name == FILE:
        assert listed(capsys) == {"ok": False, "error": "symlink"}


def test_a_file_in_place_of_the_folder_is_refused(home, capsys):
    home.parent.mkdir(parents=True)
    home.write_text("x")
    assert add(capsys, "http://a.lan:80") == {"ok": False, "error": "not-directory"}
    assert listed(capsys) == {"ok": False, "error": "not-directory"}
    assert home.read_text() == "x"


def test_someone_elses_folder_is_refused(home, capsys, monkeypatch):
    add(capsys, "http://a.lan:80")
    monkeypatch.setattr(os, "getuid", lambda: os.geteuid() + 1)
    assert listed(capsys) == {"ok": False, "error": "not-owned"}
    assert add(capsys, "http://b.lan:80") == {"ok": False, "error": "not-owned"}


def test_nothing_is_created_while_the_old_versions_data_waits(home, tmp_path, capsys, monkeypatch):
    from hearthwire.core import legacy

    monkeypatch.setattr(legacy, "legacy_data_present", lambda environ=None: True)
    assert add(capsys, "http://a.lan:80") == {"ok": False, "error": "legacy-data"}
    assert not (tmp_path / "data").exists()


# --- the lock -------------------------------------------------------------------------------------


def test_a_held_lock_is_busy_after_two_seconds(home, capsys):
    import fcntl

    add(capsys, "http://a.lan:80")
    clock = [0.0]

    def sleep(seconds):
        clock[0] += seconds

    holder = os.open(home / "sites.lock", os.O_RDWR)
    try:
        fcntl.flock(holder, fcntl.LOCK_EX)
        with pytest.raises(httpwarned.HelperError) as raised:
            httpwarned.add("http://b.lan:80", monotonic=lambda: clock[0], sleep=sleep)
        assert raised.value.code == "busy"
        assert 2.0 <= clock[0] < 2.2
    finally:
        os.close(holder)
    assert stored(home) == document(["http://a.lan:80"])


def test_concurrent_adds_from_separate_processes_all_land(home, tmp_path):
    origins = many(12)
    environment = {**os.environ, "PYTHONPATH": str(SRC)}
    environment.pop("HEARTHWIRE_FRONTEND", None)
    children = [
        subprocess.Popen([sys.executable, "-P", "-m", "hearthwire", "--chat-http-warned", "add", "--origin", origin],
                         env=environment, cwd=tmp_path, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        for origin in origins
    ]
    for child in children:
        out, err = child.communicate(timeout=60)
        assert child.returncode == 0 and err == b""
        assert json.loads(out)["ok"] is True
    assert sorted(stored(home)["origins"]) == sorted(origins)
    assert sorted(os.listdir(home)) == ["sites.json", "sites.lock"]


# --- import: the one-time move out of Plasma's rc file --------------------------------------------


def test_import_reads_the_widgets_rc_list_itself(home, tmp_path, capsys):
    write_rc(tmp_path, "http://a.lan:80,http://[::1]:11434")
    reply = cli_reply(capsys, "--chat-http-warned", "import", "--applet", str(APPLET))
    assert reply == {"ok": True, "origins": ["http://a.lan:80", "http://[::1]:11434"]}
    assert stored(home) == document(["http://a.lan:80", "http://[::1]:11434"])
    assert stat.S_IMODE(os.stat(home / FILE).st_mode) == 0o600


def test_import_puts_the_rc_list_before_what_is_stored_and_skips_odd_entries(home, tmp_path, capsys):
    add(capsys, "http://new.lan:80")
    write_rc(tmp_path, "http://old.lan:80,https://x.lan:443,junk,http://new.lan:80,http://old.lan:80")
    reply = cli_reply(capsys, "--chat-http-warned", "import", "--applet", str(APPLET))
    assert reply["origins"] == ["http://old.lan:80", "http://new.lan:80"]


def test_import_is_idempotent(home, tmp_path, capsys):
    add(capsys, "http://new.lan:80")
    write_rc(tmp_path, ",".join(many(205)))
    first = cli_reply(capsys, "--chat-http-warned", "import", "--applet", str(APPLET))
    assert len(first["origins"]) == 200 and first["origins"][-1] == "http://new.lan:80"
    before = os.stat(home / FILE)
    second = cli_reply(capsys, "--chat-http-warned", "import", "--applet", str(APPLET))
    assert second == first
    after = os.stat(home / FILE)
    assert (after.st_ino, after.st_mtime_ns) == (before.st_ino, before.st_mtime_ns)


def test_import_after_the_widget_cleared_its_key_changes_nothing(home, tmp_path, capsys):
    write_rc(tmp_path, "http://a.lan:80")
    first = cli_reply(capsys, "--chat-http-warned", "import", "--applet", str(APPLET))
    write_rc(tmp_path, None)
    assert cli_reply(capsys, "--chat-http-warned", "import", "--applet", str(APPLET)) == first
    write_rc(tmp_path, "")
    assert cli_reply(capsys, "--chat-http-warned", "import", "--applet", str(APPLET)) == first


def test_an_unreadable_rc_value_is_an_error_so_the_widget_keeps_its_key(home, tmp_path, capsys):
    write_rc(tmp_path, ",".join(["x"] * 1001))
    assert cli_reply(capsys, "--chat-http-warned", "import", "--applet", str(APPLET)) == \
        {"ok": False, "error": "settings-unreadable"}
    assert not home.exists()


def test_import_of_an_unknown_or_foreign_widget_is_applet_not_found(home, tmp_path, capsys):
    write_rc(tmp_path, "http://a.lan:80", plugin="org.kde.plasma.other")
    assert cli_reply(capsys, "--chat-http-warned", "import", "--applet", str(APPLET)) == \
        {"ok": False, "error": "applet-not-found"}
    assert cli_reply(capsys, "--chat-http-warned", "import", "--applet", "99") == \
        {"ok": False, "error": "applet-not-found"}
    assert not (tmp_path / "data").exists()


def test_a_symlinked_rc_file_is_settings_unreadable(home, tmp_path, capsys):
    real = write_rc(tmp_path, "http://a.lan:80")
    moved = tmp_path / "moved-rc"
    real.rename(moved)
    real.symlink_to(moved)
    assert cli_reply(capsys, "--chat-http-warned", "import", "--applet", str(APPLET)) == \
        {"ok": False, "error": "settings-unreadable"}


def test_the_app_never_imports_from_plasma(home, tmp_path, capsys, monkeypatch):
    write_rc(tmp_path, "http://a.lan:80", applet=2**31)
    monkeypatch.setenv("HEARTHWIRE_FRONTEND", "app")
    for applet in (str(APPLET), str(2**31)):
        assert cli_reply(capsys, "--chat-http-warned", "import", "--applet", applet) == \
            {"ok": False, "error": "applet-not-found"}
    assert not (tmp_path / "data").exists()


def test_a_bad_front_end_runs_nothing(home, tmp_path, capsys, monkeypatch):
    monkeypatch.setenv("HEARTHWIRE_FRONTEND", "nonsense")
    assert cli.main(["--chat-http-warned", "add", "--origin", "http://a.lan:80"]) == 2
    assert json.loads(capsys.readouterr().out) == {"ok": False, "error": "bad-frontend"}
    assert not (tmp_path / "data").exists()


def test_the_widget_may_not_use_the_apps_id(home, tmp_path, capsys):
    write_rc(tmp_path, "http://a.lan:80", applet=2**31)
    assert cli_reply(capsys, "--chat-http-warned", "import", "--applet", str(2**31)) == \
        {"ok": False, "error": "applet-not-found"}


# --- clear ----------------------------------------------------------------------------------------


def test_clear_deletes_the_folder(home, capsys):
    add(capsys, "http://a.lan:80")
    assert cli_reply(capsys, "--chat-http-warned", "clear") == {"ok": True, "origins": []}
    assert not home.exists()
    assert home.parent.exists()
    assert listed(capsys) == {"ok": True, "origins": []}


def test_clear_with_nothing_there_is_success_and_creates_nothing(home, tmp_path, capsys):
    assert cli_reply(capsys, "--chat-http-warned", "clear") == {"ok": True, "origins": []}
    assert not (tmp_path / "data").exists()


# --- the CLI --------------------------------------------------------------------------------------


def test_errors_never_carry_an_origin_or_a_path(home, tmp_path, capsys):
    add(capsys, "http://secret-site.lan:80")
    (home / FILE).chmod(0o600)
    os.chmod(home, 0o700)
    target = tmp_path / "precious"
    target.write_text("x")
    (home / "sites.lock").unlink()
    (home / "sites.lock").symlink_to(target)
    assert cli.main(["--chat-http-warned", "add", "--origin", "http://other.lan:80"]) == 0
    captured = capsys.readouterr()
    assert "secret-site" not in captured.out and str(tmp_path) not in captured.out
    assert "other.lan" not in captured.out and captured.err == ""


def test_cli_turns_any_surprise_into_os_error(home, capsys, monkeypatch):
    def boom(*args, **kwargs):
        raise RuntimeError("http://secret.lan:80")

    monkeypatch.setattr(httpwarned, "read", boom)
    assert listed(capsys) == {"ok": False, "error": "os-error"}


@pytest.mark.parametrize("argv", [
    ["--chat-http-warned", "add"],
    ["--chat-http-warned", "list", "--origin", "http://a.lan:80"],
    ["--chat-http-warned", "clear", "--origin", "http://a.lan:80"],
    ["--chat-http-warned", "import", "--origin", "http://a.lan:80", "--applet", "21"],
    ["--origin", "http://a.lan:80"],
    ["--chat-http-warned", "import"],
    ["--chat-http-warned", "import", "--applet", "0"],
    ["--chat-http-warned", "list", "--applet", "21"],
    ["--chat-http-warned", "add", "--origin", "http://a.lan:80", "--applet", "21"],
    ["--chat-http-warned", "nope"],
    ["--chat-http-warned", "list", "--json"],
    ["--chat-http-warned", "list", "--providers", "claude"],
    ["--chat-http-warned", "list", "--usage-history", "read", "--applet", "7"],
    ["--chat-http-warned", "list", "--settings-backup", "status"],
    ["--chat-http-warned", "list", "--store", "encrypted"],
    ["--chat-http-warned", "list", "--chat-http-warned", "list"],
    ["--chat-http-warned", "add", "--origin", "http://a.lan:80", "--origin", "http://b.lan:80"],
    ["--chat-http", "list"],
    ["--chat-http-warned", "add", "--orig", "http://a.lan:80"],
])
def test_cli_argument_rules_exit_2(home, tmp_path, capsys, argv):
    with pytest.raises(SystemExit) as raised:
        cli.main(argv)
    assert raised.value.code == 2
    assert capsys.readouterr().out == ""
    assert not (tmp_path / "data").exists()


# --- the module -----------------------------------------------------------------------------------


def test_the_module_imports_only_the_standard_library_and_no_network():
    tree = ast.parse(SOURCE.read_text(encoding="utf-8"))
    imported = set()
    for node in ast.walk(tree):
        if isinstance(node, ast.Import):
            imported |= {alias.name.split(".")[0] for alias in node.names}
        elif isinstance(node, ast.ImportFrom) and not node.level:
            imported.add((node.module or "").split(".")[0])
        elif isinstance(node, ast.ImportFrom):
            assert node.module in ("appletconfig", "frontend", "jsondepth", "legacy", "settingsbackup",
                                   "webdata"), node.module
    assert imported <= {"__future__", "collections", "contextlib", "errno", "fcntl", "json", "os", "re",
                        "stat", "time", "typing"}, imported
    for banned in ("socket", "http", "urllib", "ssl", "subprocess", "logging"):
        assert banned not in imported


def test_the_module_never_writes_to_stderr_or_logs():
    tree = ast.parse(SOURCE.read_text(encoding="utf-8"))
    names = {node.id for node in ast.walk(tree) if isinstance(node, ast.Name)}
    attributes = {node.attr for node in ast.walk(tree) if isinstance(node, ast.Attribute)}
    assert not {"print", "sys", "logging", "warnings"} & names
    assert not {"stderr", "stdout"} & attributes


def test_the_limits_match_chat_sites_js():
    script = (SRC.parent / "plasmoid" / "contents" / "ui" / "ChatSites.js").read_text(encoding="utf-8")
    assert "var MAX_WARNED_SITES = 200\n" in script
    assert "item.length > 300" in script
    assert httpwarned.MAX_ORIGINS == 200
