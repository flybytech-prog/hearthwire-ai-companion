#!/usr/bin/env python3
"""Compare the committed, filtered vendor/ with a fresh `cargo vendor` from crates.io (task 034).

Usage: tools/verify-vendor.py --vendor vendor --fresh FRESH_DIR --lock Cargo.lock

033 decision 4 (audit addition): the filtered tree keeps the crates.io checksums of every
kept file, and an online CI job compares every kept file. FRESH_DIR is the output of
`cargo vendor --locked` (CI, the only place with network for this). Checks:
- the tree (034 audit M1, review L4): every top-level entry of vendor/ is a real folder
  (no file, no symlink) holding one crate; its folder name is cargo vendor's own,
  `name` or `name-version`; no (name, version) is there twice (cargo's directory
  source keeps one of them, and which one depends on readdir order);
- per crate: it is in Cargo.lock with the same version, and `package` (the .crate
  sha256) equals Cargo.lock's checksum and the fresh copy's;
- every file our .cargo-checksum.json lists has the same sha256 in the fresh
  .cargo-checksum.json (which cargo vendor verified against the .crate), and our
  bytes on disk match it;
- files dropped from a kept crate (034 audit L2, fix round 5): exactly the filter's
  DROP_PATHS for that crate plus what its test-folder rule drops (test_dir_drops in
  tools/filter-vendor.py, applied to the fresh file list and the fresh Cargo.toml),
  nothing more and nothing less;
- a file we keep but do not list is a filter stub: allowed only in a stubbed crate
  (whose checksum file lists Cargo.toml alone), and only as a one-line stub;
- every crate of the fresh tree is present here.
Stdlib only, reads files, prints one line per problem; exit 0 clean, 1 on any problem.
"""
import argparse, hashlib, importlib.util, json, sys, tomllib
from pathlib import Path

STUB = "// hearthwire filter-vendor stub: not built on Linux\n"


def sha256(p: Path) -> str:
    h = hashlib.sha256()
    with open(p, "rb") as f:
        for b in iter(lambda: f.read(1 << 20), b""):
            h.update(b)
    return h.hexdigest()


def filter_module():
    """tools/filter-vendor.py: its DROP_PATHS and test_dir_drops (one rule for the filter and this check)."""
    spec = importlib.util.spec_from_file_location("filter_vendor", Path(__file__).with_name("filter-vendor.py"))
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


def crates(root: Path, where: str, problems: list) -> dict:
    """(name, version) -> crate folder; every odd entry of the tree is a problem."""
    out = {}
    for d in sorted(root.iterdir()):
        if d.is_symlink() or not d.is_dir():
            problems.append(f"{where}: {d.name}: not a crate folder (a file or a symlink at the top level)")
            continue
        manifest = d / "Cargo.toml"
        if manifest.is_symlink() or not manifest.is_file():
            problems.append(f"{where}: {d.name}: no Cargo.toml (not a crate folder)")
            continue
        m = tomllib.loads(manifest.read_text())["package"]
        key = (m["name"], m["version"])
        if d.name not in (key[0], f"{key[0]}-{key[1]}"):
            problems.append(f"{where}: {d.name}: folder name is not cargo vendor's ({key[0]} or {key[0]}-{key[1]})")
        if key in out:
            problems.append(f"{where}: {key[0]} {key[1]}: twice ({out[key].name}, {d.name})")
            continue
        out[key] = d
    return out


def dropped_ok(rel: str, entries) -> bool:
    return any(rel == e or rel.startswith(e.rstrip("/") + "/") for e in entries)


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--vendor", required=True, type=Path)
    ap.add_argument("--fresh", required=True, type=Path)
    ap.add_argument("--lock", required=True, type=Path)
    a = ap.parse_args()
    lock = {(p["name"], p["version"]): p.get("checksum")
            for p in tomllib.loads(a.lock.read_text())["package"] if "source" in p}
    problems = []
    ours, fresh = crates(a.vendor, "vendor/", problems), crates(a.fresh, "fresh", problems)
    flt = filter_module()
    drops = flt.DROP_PATHS
    for key in sorted(set(fresh) - set(ours)):
        problems.append(f"missing in vendor/: {key[0]} {key[1]}")
    for key in sorted(set(lock) - set(ours)):
        problems.append(f"in Cargo.lock but not in vendor/: {key[0]} {key[1]}")
    files_checked = 0
    for key, d in sorted(ours.items()):
        name = f"{key[0]} {key[1]}"
        if key not in lock:
            problems.append(f"{name}: not in Cargo.lock")
            continue
        if key not in fresh:
            problems.append(f"{name}: not in the fresh vendor tree")
            continue
        ck = json.loads((d / ".cargo-checksum.json").read_text())
        fck = json.loads((fresh[key] / ".cargo-checksum.json").read_text())
        if not (ck.get("package") == fck.get("package") == lock[key]):
            problems.append(f"{name}: package checksum differs (vendor/, fresh, Cargo.lock)")
        stubbed = list(ck["files"]) == ["Cargo.toml"] and len(fck["files"]) > 1
        if not stubbed:
            entries = drops.get(key[0], [])
            gone = set(fck["files"]) - set(ck["files"])
            by_paths = {rel for rel in fck["files"] if dropped_ok(rel, entries)}
            fman = tomllib.loads((fresh[key] / "Cargo.toml").read_text())
            by_rule = flt.test_dir_drops(key[0], fman, fck["files"]) - by_paths
            for rel in sorted(gone - by_paths - by_rule):
                problems.append(f"{name}: {rel}: dropped, but neither DROP_PATHS nor the test-folder rule drops it")
            for rel in sorted(by_paths - gone):
                problems.append(f"{name}: {rel}: in the filter's DROP_PATHS, but kept")
            for rel in sorted(by_rule - gone):
                problems.append(f"{name}: {rel}: in a test folder the filter drops, but kept")
        for rel, want in sorted(ck["files"].items()):
            files_checked += 1
            if fck["files"].get(rel) != want:
                problems.append(f"{name}: {rel}: checksum differs from crates.io")
            elif sha256(d / rel) != want:
                problems.append(f"{name}: {rel}: bytes differ from the checksum")
        listed = set(ck["files"]) | {".cargo-checksum.json"}
        for f in sorted(p for p in d.rglob("*") if p.is_file() or p.is_symlink()):
            rel = f.relative_to(d).as_posix()
            if rel in listed:
                continue
            if not stubbed:
                problems.append(f"{name}: {rel}: unlisted file in a kept crate")
            elif f.is_symlink() or f.read_text(errors="replace") != STUB:
                problems.append(f"{name}: {rel}: unlisted file is not a filter stub")
    for p in problems:
        print(p)
    print(f"verify-vendor: {len(ours)} crates, {files_checked} listed files checked, {len(problems)} problem(s)")
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main())
