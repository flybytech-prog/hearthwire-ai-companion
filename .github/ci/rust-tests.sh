#!/usr/bin/bash
# CI (tests.yml, jobs rust, msrv and supply-chain; task 034): the Rust workspace
# checks, the same commands as the lab gate's `rust` step (.claude/work/checks.sh
# step 9; keep the two in step by hand). Runs inside a container started like
# the gate's: no network, read-only root, the repo read-only at /repo, only /tmp
# writable, no capability, a user without root. cargo works from vendor/ only
# (--frozen = --locked --offline), with a new CARGO_HOME and target dir in /tmp.
#   rust-tests.sh full        guard, feature graph, release build of the helper
#                             alone + release checks, fmt, clippy -D warnings and
#                             tests, each without and with test-transport
#   rust-tests.sh msrv        the same without fmt and clippy, with the distro
#                             rustc (Ubuntu 26.04: rustc 1.93 >= rust-version 1.89)
#   rust-tests.sh guard DIR   the cargo config guard alone on the checkout DIR
#                             (supply-chain job, before cargo-deny/audit/vet)
# Order (034 audit H2): nothing that compiles or runs repo code comes before the
# release build and its checks, so a test or build script cannot plant anything
# they read. fmt and clippy are the cargo-fmt / cargo-clippy binaries, never
# `cargo fmt` / `cargo clippy` (a cargo alias can shadow an external subcommand).
# The helper is built on its own: built together with another package, cargo
# unifies features across both (033 round 3 note).
# Release checks: test-transport neither in the release feature graph (a
# dependency entry could turn it on below the helper, 034 audit M2) nor as the
# marker in the binary (plan §2.2), and no libfido2 link (033 round 3: FIDO2 is
# the fido2-assert program only).
set -euo pipefail
shopt -s inherit_errexit
mode=${1:-}
case "$mode" in
    full|msrv) repo=/repo ;;
    guard) repo=${2:?usage: rust-tests.sh guard DIR} ;;
    *) echo "usage: rust-tests.sh full|msrv|guard DIR" >&2; exit 2 ;;
esac
cd "$repo"

# Cargo config guard (034 audit H1, L1): cargo prefers `.cargo/config` over
# `.cargo/config.toml`, cargo-audit reads `.cargo/audit.toml`, and cargo reads
# a `.cargo/` folder in every parent of its working directory: the repo's
# `.cargo/` holds exactly the regular file config.toml, and there is no other.
guard() {
    local entries others
    entries=$(find .cargo -mindepth 1 -maxdepth 1 -printf '%f %y\n' 2>/dev/null | LC_ALL=C sort)
    if [ "$entries" != "config.toml f" ] || [ -L .cargo ]; then
        echo "FAIL: .cargo/ must hold exactly the regular file config.toml"
        return 1
    fi
    others=$(find . \( -path ./.git -o -path ./target -o -path ./vendor -o -path ./.claude \) -prune \
        -o -name .cargo ! -path ./.cargo -print)
    if [ -n "$others" ]; then
        echo "FAIL: another .cargo folder in the tree:"; printf '%s\n' "$others"
        return 1
    fi
    echo "cargo config guard: OK"
}
guard
[ "$mode" = guard ] && exit 0

w=$(mktemp -d /tmp/rust.XXXXXX)
log="$w/cargo.log"
MARKER=hearthwire-test-transport-marker-v1
FEATURE=hearthwire/test-transport

run() {
    env -i HOME="$w" TMPDIR="$w" PATH=/usr/bin:/bin LANG=C.UTF-8 \
        CARGO_HOME="$w/cargo-home" CARGO_TARGET_DIR="$w/target" CARGO_NET_OFFLINE=true CARGO_TERM_COLOR=never \
        timeout -k 10 1800 "$@" 2>&1 | tee -a "$log"
}
# The test-transport feature in the helper's release graph (normal and build
# edges, no dev): one line of enabled features per package.
graph_hits() {   # set -e stops the script when cargo tree fails
    run cargo tree --frozen -p hearthwire -e normal,build --target x86_64-unknown-linux-gnu \
        --prefix none --no-dedupe -f '{f}' "$@" >"$w/tree.txt"
    grep -c -E '(^|,)test-transport(,|$)' "$w/tree.txt" || true
}

bad=0
run rustc --version
run cargo --version
hits=$(graph_hits)
control=$(graph_hits --features "$FEATURE")
echo "feature graph: release $hits, control $control"
if [ "$hits" -ne 0 ]; then
    echo "FAIL: test-transport is on in the helper's release feature graph"
    bad=1
fi
if [ "$control" -eq 0 ]; then
    echo "FAIL: the feature-graph control lacks test-transport (the graph check is blind)"
    bad=1
fi

run cargo build --frozen --release -p hearthwire
bin="$w/target/release/hearthwire"
if grep -q -a -F "$MARKER" "$bin"; then
    echo "FAIL: the release binary contains the test-transport marker"
    bad=1
fi
ldd "$bin"
if ldd "$bin" | grep -q -i fido2; then
    echo "FAIL: the helper links libfido2"
    bad=1
fi

if [ "$mode" = full ]; then
    run /usr/bin/cargo-fmt --all --check
    run /usr/bin/cargo-clippy clippy --frozen --workspace --all-targets -- -D warnings
    run /usr/bin/cargo-clippy clippy --frozen --workspace --all-targets --features "$FEATURE" -- -D warnings
fi
# The shipped configuration's tests (review M1), then the fixture build's.
run cargo test --frozen --workspace
run cargo test --frozen --workspace --features "$FEATURE"
# Positive control: the test build (with the feature, built last) must contain
# the marker, so the release check above can see it at all.
if ! grep -q -a -F "$MARKER" "$w/target/debug/hearthwire"; then
    echo "FAIL: the test-transport build lacks the marker (the release check is blind)"
    bad=1
fi
# Belt and braces (034 audit H2): cargo's own warning for a shadowing alias or
# a second config file.
if grep -q -E "user-defined alias|both .* exist\. Using" "$log"; then
    echo "FAIL: cargo warned about an alias or a second config file"
    bad=1
fi
[ "$bad" -eq 0 ] && echo "rust-tests ($mode): OK"
exit "$bad"
