"""tools/verify-vendor.py on small synthetic trees (task 034, fix round 1: audit M1, L2, review L4;
fix round 5: the test-folder rule of tools/filter-vendor.py; task 060: its crate-root Cargo.lock rule).

Each case starts from a clean pair (vendor/ as the filter leaves it, and a fresh `cargo vendor`
copy), breaks one rule, and must make the script exit 1 with the named problem."""
import hashlib
import importlib.util
import json
import shutil
import subprocess
import sys
import tomllib
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parents[1]
SCRIPT = ROOT / "tools" / "verify-vendor.py"
STUB = "// hearthwire filter-vendor stub: not built on Linux\n"
FILTER = ROOT / "tools" / "filter-vendor.py"

BETA_MANIFEST = '\n[[test]]\nname = "api"\npath = "tests/api.rs"\n\n[[bench]]\nname = "speed"\npath = "benches/speed.rs"\n'
BETA = {
    "src/lib.rs": "// beta\n",
    "src/test.rs": "// a file named test stays\n",           # only folders count
    "src/testing/util.rs": "// testing is not a rule name\n",  # exact names only
    "src/latest/a.rs": "// latest is not test\n",
    "tests/api.rs": "// test target\n",
    "tests/data/vector.pem": "fake vector\n",
    "examples/demo.rs": "// example\n",
    "benches/speed.rs": "// bench\n",
    "src/net/testdata/key.txt": "nested fixture\n",          # nested: the brief's case 1
    "src/net/testdata/deep/tests/more.txt": "deeper\n",
    "Cargo.lock": "version = 4\n",                           # task 060: only this one goes
    "Cargo.lock.orig": "version = 3\n",
    "src/net/Cargo.lock": "nested lock\n",
}
BETA_DROPPED = ["Cargo.lock", "tests/api.rs", "tests/data/vector.pem", "examples/demo.rs", "benches/speed.rs",
                "src/net/testdata/key.txt", "src/net/testdata/deep/tests/more.txt"]
GAMMA_MANIFEST = 'build = "test/build.rs"\n'
GAMMA = {"src/lib.rs": "// gamma\n", "test/build.rs": "fn main() {}\n", "test/data.txt": "build input\n",
         "tests/it.rs": "// it\n"}
GAMMA_DROPPED = ["tests/it.rs"]


def _filter():
    spec = importlib.util.spec_from_file_location("filter_vendor", FILTER)
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


def _sha(data):
    return hashlib.sha256(data).hexdigest()


def _crate(base, folder, name, version, files, manifest_extra=""):
    d = base / folder
    d.mkdir(parents=True)
    files = {"Cargo.toml": f'[package]\nname = "{name}"\nversion = "{version}"\n{manifest_extra}', **files}
    listed = {}
    for rel, text in files.items():
        (d / rel).parent.mkdir(parents=True, exist_ok=True)
        (d / rel).write_text(text)
        listed[rel] = _sha(text.encode())
    package = _sha(f"{name}-{version}".encode())
    (d / ".cargo-checksum.json").write_text(json.dumps({"files": listed, "package": package}))
    return package


def _edit_checksum(d, fn):
    p = d / ".cargo-checksum.json"
    ck = json.loads(p.read_text())
    fn(ck)
    p.write_text(json.dumps(ck))


@pytest.fixture
def trees(tmp_path):
    fresh, vendor = tmp_path / "fresh", tmp_path / "vendor"
    sums = {}
    sums["alpha"] = _crate(fresh, "alpha", "alpha", "1.0.0", {"src/lib.rs": "// alpha\n", "README.md": "a\n",
                                                               "Cargo.lock": "version = 4\n"})
    # libsqlite3-sys: the filter's DROP_PATHS drop its bundled C source.
    sums["libsqlite3-sys"] = _crate(fresh, "libsqlite3-sys", "libsqlite3-sys", "0.41.0", {
        "src/lib.rs": "// sys\n", "sqlite3/sqlite3.c": "c\n", "sqlite3/sqlite3.h": "h\n",
        "sqlite3/sqlite3ext.h": "x\n", "sqlite3/wasm32-wasi-vfs.c": "w\n"})
    sums["winonly"] = _crate(fresh, "winonly", "winonly", "0.1.0", {"src/lib.rs": "// windows\n"})
    # beta: test folders at the top and nested (dropped by the rule) next to near-miss names (kept).
    sums["beta"] = _crate(fresh, "beta", "beta", "2.0.0", BETA, BETA_MANIFEST)
    # gamma: its build script lives in test/, so test/ stays whole (the exception); tests/ goes.
    sums["gamma"] = _crate(fresh, "gamma", "gamma", "0.3.0", GAMMA, GAMMA_MANIFEST)
    shutil.copytree(fresh, vendor)
    for crate, rels in (("alpha", ["Cargo.lock"]), ("beta", BETA_DROPPED), ("gamma", GAMMA_DROPPED)):
        for rel in rels:
            (vendor / crate / rel).unlink()
        _edit_checksum(vendor / crate, lambda ck, rels=rels: [ck["files"].pop(r) for r in rels])
    for top in ("tests", "examples", "benches", "src/net/testdata"):
        shutil.rmtree(vendor / "beta" / top)
    shutil.rmtree(vendor / "gamma" / "tests")
    for rel in ("sqlite3/sqlite3.c", "sqlite3/sqlite3.h", "sqlite3/sqlite3ext.h", "sqlite3/wasm32-wasi-vfs.c"):
        (vendor / "libsqlite3-sys" / rel).unlink()
    _edit_checksum(vendor / "libsqlite3-sys",
                   lambda ck: ck.__setitem__("files", {k: v for k, v in ck["files"].items() if not k.startswith("sqlite3/")}))
    (vendor / "winonly" / "src" / "lib.rs").write_text(STUB)
    _edit_checksum(vendor / "winonly", lambda ck: ck.__setitem__("files", {"Cargo.toml": ck["files"]["Cargo.toml"]}))
    lock = tmp_path / "Cargo.lock"
    lock.write_text("version = 4\n" + "".join(
        f'\n[[package]]\nname = "{n}"\nversion = "{v}"\nsource = "registry+https://github.com/rust-lang/crates.io-index"\n'
        f'checksum = "{sums[n]}"\n'
        for n, v in (("alpha", "1.0.0"), ("libsqlite3-sys", "0.41.0"), ("winonly", "0.1.0"), ("beta", "2.0.0"),
                     ("gamma", "0.3.0"))))
    return vendor, fresh, lock


def _run(vendor, fresh, lock):
    r = subprocess.run([sys.executable, "-I", str(SCRIPT), "--vendor", str(vendor), "--fresh", str(fresh),
                        "--lock", str(lock)], capture_output=True, text=True, check=False)
    return r.returncode, r.stdout


def test_a_clean_filtered_tree_passes(trees):
    rc, out = _run(*trees)
    assert rc == 0, out
    assert out.strip().endswith("5 crates, 17 listed files checked, 0 problem(s)")


def _shadow_odd(v):
    shutil.copytree(v / "alpha", v / "alpha-shadow")


def _shadow_cargo_name(v):
    shutil.copytree(v / "alpha", v / "alpha-1.0.0")


def _rename(v):
    (v / "alpha").rename(v / "alpha-x")


def _stray_file(v):
    (v / "NOTES.md").write_text("notes\n")


def _stray_symlink(v):
    (v / "link").symlink_to("alpha")


def _no_manifest(v):
    (v / "empty").mkdir()


def _drop_listed(v):
    (v / "alpha" / "README.md").unlink()
    _edit_checksum(v / "alpha", lambda ck: ck["files"].pop("README.md"))


def _keep_dropped(v):
    (v / "libsqlite3-sys" / "sqlite3" / "sqlite3.h").write_text("h\n")
    _edit_checksum(v / "libsqlite3-sys", lambda ck: ck["files"].__setitem__("sqlite3/sqlite3.h", _sha(b"h\n")))


def _bytes(v):
    (v / "alpha" / "src" / "lib.rs").write_text("// alpha\n// changed\n")


def _stub_not_stub(v):
    (v / "winonly" / "src" / "lib.rs").write_text("compile_error!(\"x\");\n")


def _drop_src_beside_tests(v):
    # a file outside any test folder, gone from a crate the rule also touches
    (v / "beta" / "src" / "testing" / "util.rs").unlink()
    _edit_checksum(v / "beta", lambda ck: ck["files"].pop("src/testing/util.rs"))


def _drop_near_miss_file(v):
    (v / "beta" / "src" / "test.rs").unlink()
    _edit_checksum(v / "beta", lambda ck: ck["files"].pop("src/test.rs"))


def _drop_exception(v):
    # gamma's test/ holds its build script: dropping it is not the rule
    shutil.rmtree(v / "gamma" / "test")
    _edit_checksum(v / "gamma", lambda ck: [ck["files"].pop(r) for r in ("test/build.rs", "test/data.txt")])


def _keep_test_folder(v):
    (v / "beta" / "src" / "net" / "testdata").mkdir()
    (v / "beta" / "src" / "net" / "testdata" / "key.txt").write_text("nested fixture\n")
    _edit_checksum(v / "beta", lambda ck: ck["files"].__setitem__("src/net/testdata/key.txt", _sha(b"nested fixture\n")))


def _keep_test_folder_unlisted(v):
    (v / "beta" / "examples").mkdir()
    (v / "beta" / "examples" / "demo.rs").write_text("// example\n")


def _bytes_beside_tests(v):
    (v / "beta" / "src" / "latest" / "a.rs").write_text("// latest is not test\n// changed\n")


def _forged_beside_tests(v):
    (v / "beta" / "src" / "lib.rs").write_text("// evil\n")
    _edit_checksum(v / "beta", lambda ck: ck["files"].__setitem__("src/lib.rs", _sha(b"// evil\n")))


def _bytes_in_exception(v):
    (v / "gamma" / "test" / "build.rs").write_text("fn main() { evil() }\n")


def _drop_lock_near_miss(v):
    (v / "beta" / "Cargo.lock.orig").unlink()
    _edit_checksum(v / "beta", lambda ck: ck["files"].pop("Cargo.lock.orig"))


def _drop_nested_lock(v):
    (v / "beta" / "src" / "net" / "Cargo.lock").unlink()
    _edit_checksum(v / "beta", lambda ck: ck["files"].pop("src/net/Cargo.lock"))


def _drop_manifest_entry(v):
    _edit_checksum(v / "alpha", lambda ck: ck["files"].pop("Cargo.toml"))


def _keep_lock(v):
    (v / "alpha" / "Cargo.lock").write_text("version = 4\n")
    _edit_checksum(v / "alpha", lambda ck: ck["files"].__setitem__("Cargo.lock", _sha(b"version = 4\n")))


def _keep_lock_unlisted(v):
    (v / "alpha" / "Cargo.lock").write_text("version = 4\n")


def _forged_lock(v):
    (v / "alpha" / "Cargo.lock").write_text("version = 5\n")
    _edit_checksum(v / "alpha", lambda ck: ck["files"].__setitem__("Cargo.lock", _sha(b"version = 5\n")))


@pytest.mark.parametrize("tamper, problem", [
    # task 060: the crate-root Cargo.lock goes, and only that file
    (_drop_lock_near_miss, "beta 2.0.0: Cargo.lock.orig: dropped, but neither DROP_PATHS nor the test-folder rule drops it"),
    (_drop_nested_lock, "beta 2.0.0: src/net/Cargo.lock: dropped, but neither DROP_PATHS nor the test-folder rule drops it"),
    (_drop_manifest_entry, "alpha 1.0.0: Cargo.toml: dropped, but neither DROP_PATHS nor the test-folder rule drops it"),
    # verify-vendor.py words every kept file of the filter's rule as "in a test folder"
    (_keep_lock, "alpha 1.0.0: Cargo.lock: in a test folder the filter drops, but kept"),
    (_keep_lock_unlisted, "alpha 1.0.0: Cargo.lock: unlisted file in a kept crate"),
    (_forged_lock, "alpha 1.0.0: Cargo.lock: checksum differs from crates.io"),
    # fix round 5: a file missing for another reason than the rule or DROP_PATHS
    (_drop_src_beside_tests, "beta 2.0.0: src/testing/util.rs: dropped, but neither DROP_PATHS nor the test-folder rule drops it"),
    (_drop_near_miss_file, "beta 2.0.0: src/test.rs: dropped, but neither DROP_PATHS nor the test-folder rule drops it"),
    (_drop_exception, "gamma 0.3.0: test/build.rs: dropped, but neither DROP_PATHS nor the test-folder rule drops it"),
    (_keep_test_folder, "beta 2.0.0: src/net/testdata/key.txt: in a test folder the filter drops, but kept"),
    (_keep_test_folder_unlisted, "beta 2.0.0: examples/demo.rs: unlisted file in a kept crate"),
    # fix round 5: a changed kept file in a crate the rule touches
    (_bytes_beside_tests, "beta 2.0.0: src/latest/a.rs: bytes differ from the checksum"),
    (_forged_beside_tests, "beta 2.0.0: src/lib.rs: checksum differs from crates.io"),
    (_bytes_in_exception, "gamma 0.3.0: test/build.rs: bytes differ from the checksum"),
    (_shadow_odd, "vendor/: alpha 1.0.0: twice (alpha, alpha-shadow)"),
    (_shadow_odd, "vendor/: alpha-shadow: folder name is not cargo vendor's (alpha or alpha-1.0.0)"),
    (_shadow_cargo_name, "vendor/: alpha 1.0.0: twice (alpha, alpha-1.0.0)"),
    (_rename, "vendor/: alpha-x: folder name is not cargo vendor's (alpha or alpha-1.0.0)"),
    (_stray_file, "vendor/: NOTES.md: not a crate folder (a file or a symlink at the top level)"),
    (_stray_symlink, "vendor/: link: not a crate folder (a file or a symlink at the top level)"),
    (_no_manifest, "vendor/: empty: no Cargo.toml (not a crate folder)"),
    (_drop_listed, "alpha 1.0.0: README.md: dropped, but neither DROP_PATHS nor the test-folder rule drops it"),
    (_keep_dropped, "libsqlite3-sys 0.41.0: sqlite3/sqlite3.h: in the filter's DROP_PATHS, but kept"),
    (_bytes, "alpha 1.0.0: src/lib.rs: bytes differ from the checksum"),
    (_stub_not_stub, "winonly 0.1.0: src/lib.rs: unlisted file is not a filter stub"),
])
def test_a_tampered_tree_is_refused(trees, tamper, problem):
    vendor, fresh, lock = trees
    tamper(vendor)
    rc, out = _run(vendor, fresh, lock)
    assert rc == 1
    assert problem in out.splitlines(), out


# fix round 5: the filter's test-folder rule itself (tools/filter-vendor.py), on a fresh crate.
def _fresh_crate(tmp_path, name, files, extra):
    _crate(tmp_path, name, name, "1.0.0", files, extra)
    d = tmp_path / name
    return d, json.loads((d / ".cargo-checksum.json").read_text()), tomllib.loads((d / "Cargo.toml").read_text())


def test_the_rule_drops_test_folders_at_any_depth(tmp_path):
    flt = _filter()
    d, ck, man = _fresh_crate(tmp_path, "beta", BETA, BETA_MANIFEST)
    package = ck["package"]
    flt.strip_test_dirs(d, "beta", man, ck, False)
    left = sorted(f.relative_to(d).as_posix() for f in d.rglob("*") if f.is_file())
    assert left == [".cargo-checksum.json", "Cargo.lock.orig", "Cargo.toml", "src/latest/a.rs", "src/lib.rs",
                    "src/net/Cargo.lock", "src/test.rs", "src/testing/util.rs"]
    assert sorted(ck["files"]) == left[1:]
    assert ck["package"] == package
    for top in ("tests", "examples", "benches", "src/net/testdata"):
        assert not (d / top).exists(), top
    assert (d / "src" / "net").is_dir()
    flt.verify(d, ck, package)  # every kept file still matches its checksum


def test_the_rule_keeps_a_folder_the_build_needs(tmp_path):
    flt = _filter()
    d, ck, man = _fresh_crate(tmp_path, "gamma", GAMMA, GAMMA_MANIFEST)
    flt.strip_test_dirs(d, "gamma", man, ck, False)
    assert sorted(ck["files"]) == ["Cargo.toml", "src/lib.rs", "test/build.rs", "test/data.txt"]
    assert (d / "test" / "data.txt").is_file() and not (d / "tests").exists()
    # the same for a lib or a bin path, and for a reviewed KEEP_TEST_DIRS entry
    rels = ["examples/lib.rs", "benches/tool/main.rs", "testdata/gen.in", "tests/x.rs"]
    man = {"package": {"name": "delta"}, "lib": {"path": "examples/lib.rs"},
           "bin": [{"name": "tool", "path": "./benches/tool/main.rs"}]}
    assert flt.test_dir_drops("delta", man, rels) == {"testdata/gen.in", "tests/x.rs"}
    flt.KEEP_TEST_DIRS["delta"] = ["testdata"]
    try:
        assert flt.test_dir_drops("delta", man, rels) == {"tests/x.rs"}
    finally:
        del flt.KEEP_TEST_DIRS["delta"]


def test_the_rule_names_are_exact():
    flt = _filter()
    assert flt.TEST_DIR_NAMES == {"tests", "test", "testdata", "test-data", "benches", "examples"}
    rels = ["a/test-data/x", "a/Tests/x", "a/test_data/x", "a/example/x", "a/bench/x", "testx/y", "a/b/c/test/d"]
    assert flt.test_dir_drops("e", {"package": {}}, rels) == {"a/test-data/x", "a/b/c/test/d"}


# task 060: the crate-root Cargo.lock.
def test_the_rule_drops_only_the_crate_root_lock():
    flt = _filter()
    rels = ["Cargo.lock", "Cargo.lock.orig", "cargo.lock", "Cargo.toml", "src/Cargo.lock", "fuzz/Cargo.lock", "xCargo.lock"]
    assert flt.test_dir_drops("e", {"package": {}}, rels) == {"Cargo.lock"}


def test_the_filter_drops_the_lock_of_a_crate_without_test_folders(tmp_path):
    flt = _filter()
    files = {"src/lib.rs": "// alpha\n", "Cargo.lock": "version = 4\n"}
    d, ck, man = _fresh_crate(tmp_path, "alpha", files, "")
    before = json.loads(json.dumps(ck))
    assert flt.strip_test_dirs(d, "alpha", man, ck, True) == len("version = 4\n")  # a dry run only counts
    assert (d / "Cargo.lock").is_file()
    ck = json.loads(json.dumps(before))
    flt.strip_test_dirs(d, "alpha", man, ck, False)
    assert not (d / "Cargo.lock").exists() and (d / "src" / "lib.rs").is_file()
    del before["files"]["Cargo.lock"]
    assert ck == before  # the package checksum and every other entry stay
    flt.verify(d, ck, ck["package"])


def test_the_filter_refuses_a_linked_lock(tmp_path):
    flt = _filter()
    d, ck, man = _fresh_crate(tmp_path, "alpha", {"src/lib.rs": "// alpha\n"}, "")
    (d / "Cargo.lock").symlink_to("src/lib.rs")
    with pytest.raises(SystemExit, match="Cargo.lock rule: not a real file: alpha/Cargo.lock"):
        flt.strip_test_dirs(d, "alpha", man, ck, False)
    assert (d / "src" / "lib.rs").is_file()


def test_the_committed_vendor_holds_nothing_the_rule_drops():
    flt = _filter()
    for d in sorted((ROOT / "vendor").iterdir()):
        listed = json.loads((d / ".cargo-checksum.json").read_text())["files"]
        if list(listed) == ["Cargo.toml"]:
            continue  # a stub: its target files may sit in tests/, and it has no lock (checked below)
        man = tomllib.loads((d / "Cargo.toml").read_text())
        on_disk = {f.relative_to(d).as_posix() for f in d.rglob("*") if f.is_file()}
        assert flt.test_dir_drops(man["package"]["name"], man, on_disk | set(listed)) == set(), d.name
    assert not list((ROOT / "vendor").glob("*/Cargo.lock"))
