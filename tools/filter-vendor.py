#!/usr/bin/env python3
"""Filter a vendored crate tree for Linux-only builds (task 033 decision 4, options b+c; task 034).

Usage: tools/filter-vendor.py --workspace REPO_ROOT --vendor VENDOR_DIR [--target T ...] [--dry-run]

Re-vendoring (user go only; plan §3, the tree is protected):
  1. cargo vendor --locked into a NEW empty folder (the only network step),
  2. this script on that folder, 3. replace vendor/ with it, 4. cargo build --frozen.

- Crates outside the Linux dependency graph (cargo metadata --filter-platform, for every
  --target; default x86_64 and aarch64 linux-gnu) become stubs: only the original
  Cargo.toml stays, every target file it names becomes an empty file, and
  .cargo-checksum.json lists only Cargo.toml.
- DROP_PATHS (below, committed data) removes unused files from kept crates, e.g. the
  bundled SQLite C source (we link the system lib; deny.toml bans the `bundled` feature,
  so a build that needs it fails instead of silently using a stub).
- TEST_DIR_NAMES (task 034 fix round 5, user go 2026-12-22): in every kept crate each
  directory named exactly tests, test, testdata, test-data, benches or examples, at any
  depth, is dropped whole (the outermost one), with its entries in `files`. Upstream test
  vectors (private keys included) never land in our public repo. A dependency's test,
  bench and example targets are never built for our helper, and cargo does not need their
  files. Exceptions, decided from the crate's own files: a folder that holds a target the
  build needs (Cargo.toml `package.build`, `lib.path`, `bin.path`) stays by itself; a folder
  a build script or a non-test `include_*!` needs goes into KEEP_TEST_DIRS with its reason
  (build.md, fix round 5). test_dir_drops() is the one rule; verify-vendor.py reuses it.
- ROOT_LOCK (task 060, user go 2026-12-29): in every kept crate the Cargo.lock next to its
  Cargo.toml is dropped, with its entry in `files`. Cargo never reads a dependency's lock
  file, but scanners (OpenSSF Scorecard) do, and report advisories for old versions we do not
  build. Only that one file: a nested or renamed lock stays. Part of test_dir_drops() too.
- Provenance: the `package` checksum (= Cargo.lock = crates.io) is never touched; for every
  kept file the crates.io sha256 from .cargo-checksum.json is kept and re-verified here.
  Removed files are simply dropped from `files`; stub files are new and unlisted.
- Offline only. Run it on a COPY or in a clean re-vendor, never on the only tree.
Stdlib only.
"""
import argparse, hashlib, json, os, shutil, subprocess, sys, tomllib
from pathlib import Path

DEFAULT_TARGETS = ["x86_64-unknown-linux-gnu", "aarch64-unknown-linux-gnu"]
# crate name -> paths (files or dirs) inside the crate to drop. Keep this list short and reviewed.
DROP_PATHS = {
    "libsqlite3-sys": ["sqlite3/sqlite3.c", "sqlite3/sqlite3.h", "sqlite3/sqlite3ext.h", "sqlite3/wasm32-wasi-vfs.c"],
}
# Fix round 5: names of test-only folders dropped from every kept crate (see the docstring).
TEST_DIR_NAMES = frozenset({"tests", "test", "testdata", "test-data", "benches", "examples"})
# crate name -> crate-relative folders that keep their test-like name but are needed by a build
# script or a non-test include_*! (each one listed with its reason in build.md). None today.
KEEP_TEST_DIRS = {}
# Task 060: the crate's own lock file, dropped from the root of every kept crate (see the docstring).
ROOT_LOCK = "Cargo.lock"


def sha256(p: Path) -> str:
    h = hashlib.sha256()
    with open(p, "rb") as f:
        for b in iter(lambda: f.read(1 << 20), b""):
            h.update(b)
    return h.hexdigest()


def linux_packages(ws: Path, targets) -> set:
    keep = set()
    for t in targets:
        out = subprocess.run(
            ["cargo", "metadata", "--offline", "--locked", "--format-version", "1", "--filter-platform", t],
            cwd=ws, check=True, capture_output=True, text=True).stdout  # cwd: the workspace's .cargo/config.toml
        m = json.loads(out)
        ids = {n["id"] for n in m["resolve"]["nodes"]}
        for p in m["packages"]:
            if p["id"] in ids and p["source"]:  # registry crates only
                keep.add((p["name"], p["version"]))
    return keep


def target_files(manifest: dict) -> list:
    pkg = manifest.get("package", {})
    files = []
    if isinstance(pkg.get("build"), str):
        files.append(pkg["build"])
    if "path" in manifest.get("lib", {}):
        files.append(manifest["lib"]["path"])
    for kind in ("bin", "test", "bench", "example"):
        files += [t["path"] for t in manifest.get(kind, []) if "path" in t]
    return files


def build_paths(manifest: dict) -> list:
    """Target paths cargo needs to build the crate as a dependency: build script, lib, bins."""
    pkg = manifest.get("package", {})
    paths = [pkg["build"]] if isinstance(pkg.get("build"), str) else []
    if "path" in manifest.get("lib", {}):
        paths.append(manifest["lib"]["path"])
    paths += [t["path"] for t in manifest.get("bin", []) if "path" in t]
    return [Path(p).as_posix().removeprefix("./") for p in paths]


def test_dir_drops(name: str, manifest: dict, rels) -> set:
    """The rule for every kept crate: the crate-relative files (of `rels`) that it drops.

    A file goes when one of its folders is named in TEST_DIR_NAMES; the outermost such folder
    decides, and it stays whole if a build path lies inside it or KEEP_TEST_DIRS names it.
    ROOT_LOCK goes too, only at the crate root and only under that exact name."""
    keep = build_paths(manifest) + [d.rstrip("/") + "/" for d in KEEP_TEST_DIRS.get(name, [])]
    out = set()
    for rel in rels:
        if rel == ROOT_LOCK:
            out.add(rel)
            continue
        parts = rel.split("/")
        for i, part in enumerate(parts[:-1]):
            if part in TEST_DIR_NAMES:
                top = "/".join(parts[: i + 1]) + "/"
                if not any(k.startswith(top) for k in keep):
                    out.add(rel)
                break
    return out


def strip_test_dirs(crate: Path, name: str, manifest: dict, ck: dict, dry: bool) -> int:
    """Apply test_dir_drops to a kept crate: drop the files from `files`, remove the folders and the lock."""
    on_disk = [f.relative_to(crate).as_posix() for f in crate.rglob("*") if f.is_file() or f.is_symlink()]
    victims = test_dir_drops(name, manifest, set(on_disk) | set(ck["files"]))
    freed = 0
    tops = set()
    for rel in victims:
        f = crate / rel
        if f.is_file() and not f.is_symlink():
            freed += f.stat().st_size
        ck["files"].pop(rel, None)
        if rel == ROOT_LOCK:
            continue
        parts = rel.split("/")
        tops.add("/".join(parts[: next(i for i, p in enumerate(parts) if p in TEST_DIR_NAMES) + 1]))
    if not dry:
        for top in sorted(tops):
            p = crate / top
            if p.is_symlink() or not p.is_dir():
                sys.exit(f"test-folder rule: not a real folder: {crate.name}/{top}")
            shutil.rmtree(p)
        if ROOT_LOCK in victims:
            p = crate / ROOT_LOCK
            if p.is_symlink() or not p.is_file():
                sys.exit(f"Cargo.lock rule: not a real file: {crate.name}/{ROOT_LOCK}")
            p.unlink()
    return freed


def stub(crate: Path, ck: dict, dry: bool) -> int:
    manifest = tomllib.loads((crate / "Cargo.toml").read_text())
    freed = sum(f.stat().st_size for f in crate.rglob("*") if f.is_file()) - (crate / "Cargo.toml").stat().st_size
    if dry:
        return freed
    for e in crate.iterdir():
        if e.name in ("Cargo.toml", ".cargo-checksum.json"):
            continue
        shutil.rmtree(e) if e.is_dir() and not e.is_symlink() else e.unlink()
    for rel in target_files(manifest) or ["src/lib.rs"]:
        p = crate / rel
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_text("// hearthwire filter-vendor stub: not built on Linux\n")
    ck["files"] = {"Cargo.toml": ck["files"]["Cargo.toml"]}
    return freed


def drop(crate: Path, rels, ck: dict, dry: bool) -> int:
    freed = 0
    for rel in rels:
        p = crate / rel
        if not p.exists():
            sys.exit(f"DROP_PATHS entry missing: {crate.name}/{rel} (re-check the list after re-vendoring)")
        victims = [p] if p.is_file() else [f for f in p.rglob("*") if f.is_file()]
        for f in victims:
            freed += f.stat().st_size
            ck["files"].pop(f.relative_to(crate).as_posix(), None)
        if not dry:
            shutil.rmtree(p) if p.is_dir() else p.unlink()
    return freed


def verify(crate: Path, ck: dict, lock_sum: str):
    if ck.get("package") != lock_sum:
        sys.exit(f"package checksum mismatch vs Cargo.lock: {crate.name}")
    for rel, want in ck["files"].items():
        if sha256(crate / rel) != want:
            sys.exit(f"kept file differs from crates.io checksum: {crate.name}/{rel}")


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--workspace", required=True, type=Path)
    ap.add_argument("--vendor", required=True, type=Path)
    ap.add_argument("--target", action="append")
    ap.add_argument("--dry-run", action="store_true")
    a = ap.parse_args()
    keep = linux_packages(a.workspace, a.target or DEFAULT_TARGETS)
    lock = tomllib.loads((a.workspace / "Cargo.lock").read_text())
    lock_sums = {(p["name"], p["version"]): p.get("checksum") for p in lock["package"]}
    stubbed, dropped, tested, freed = [], [], [], 0
    for crate in sorted(p for p in a.vendor.iterdir() if p.is_dir()):
        man = tomllib.loads((crate / "Cargo.toml").read_text())["package"]
        key = (man["name"], man["version"])
        ckp = crate / ".cargo-checksum.json"
        ck = json.loads(ckp.read_text())
        verify(crate, ck, lock_sums.get(key))  # before: the input tree must be intact
        if key not in keep:
            freed += stub(crate, ck, a.dry_run); stubbed.append(f"{key[0]} {key[1]}")
        else:
            if man["name"] in DROP_PATHS:
                freed += drop(crate, DROP_PATHS[man["name"]], ck, a.dry_run); dropped.append(man["name"])
            n = strip_test_dirs(crate, man["name"], tomllib.loads((crate / "Cargo.toml").read_text()), ck, a.dry_run)
            if n:
                freed += n; tested.append(man["name"])
        if not a.dry_run:
            ckp.write_text(json.dumps(ck, sort_keys=True, separators=(",", ":")))
            verify(crate, ck, lock_sums.get(key))  # after: every kept file still matches crates.io
    print(f"kept {len(keep)} linux crates; stubbed {len(stubbed)}; dropped paths in {dropped}; "
          f"test folders or Cargo.lock dropped in {len(tested)} crates; freed {freed / 2**20:.1f} MiB")
    for s in stubbed:
        print("  stub", s)


if __name__ == "__main__":
    main()
