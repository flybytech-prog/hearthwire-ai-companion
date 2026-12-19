#!/usr/bin/bash
# CI (tests.yml, job app-tests; ledger 78): the hearthwire-hyprland app's
# own tests as the lab gate's step 7 runs them. Runs inside the test
# container started like the gate's (no network, read-only root and repo at
# /repo, writable /tmp only, no capability but SYS_CHROOT for Chromium's
# sandbox, a user without root): a release build and a fixture build of
# app/ with HW_TESTS=ON, each with its ctest (the C++ unit tests, the bus
# tests on their own private bus through dbus-run-session, tests/qml under
# the stand-ins through the app's QuickTest runner), and the fixture
# build's --checks. Every command runs with no inherited environment,
# offscreen, both bus addresses on a socket nobody listens on.
# Printed like step 7: the build log, the compiler warning count, each
# ctest's summary with its passed/failed/skipped rows and the skipped rows.
# Stricter than step 7 in one point: a compiler warning fails the job (the
# project rule is 0 warnings; step 7 counts them for the reviewer who reads
# the gate's report, and nobody reads a CI log before a green check).
# Not here: a qmllint of the build tree. The gate's step 7 runs one, but it
# only reports a count for the reviewer and never fails, so a CI copy would
# add time and no check (a QML warning while the app runs fails --checks,
# which counts them).
set -euo pipefail
cd /repo
w=/tmp/w
install -d -m 0700 "$w" "$w/home" "$w/tmp" "$w/xdg" "$w/cfg"

run() {
    env -i HOME="$w/home" TMPDIR="$w/tmp" XDG_RUNTIME_DIR="$w/xdg" \
        DBUS_SESSION_BUS_ADDRESS="unix:path=$w/no-bus" DBUS_SYSTEM_BUS_ADDRESS="unix:path=$w/no-bus" \
        PATH=/usr/bin:/bin LANG=C.UTF-8 QT_QPA_PLATFORM=offscreen QT_QUICK_BACKEND=software \
        timeout -k 10 2400 "$@"
}

# ctest-log name: the ctest summary, the QtTest/QuickTest rows and the skipped rows.
report() {
    local log=$1 name=$2 passed=0 failed=0 skipped=0 p f s
    while read -r p f s; do
        passed=$((passed + p)); failed=$((failed + f)); skipped=$((skipped + s))
    done < <(sed -nE 's/.*Totals: ([0-9]+) passed, ([0-9]+) failed, ([0-9]+) skipped.*/\1 \2 \3/p' "$log")
    printf '%s: %s (rows: %d passed, %d failed, %d skipped)\n' "$name" \
        "$(sed -nE '/tests passed|tests failed/h; ${x;p}' "$log")" "$passed" "$failed" "$skipped"
    printf 'rows skipped, %s:\n' "$name"
    sed -nE 's/^[0-9]+: (SKIP .*)/\1/p' "$log" | sort -u
    printf 'failures, %s:\n' "$name"
    sed -nE '/\*\*\*Failed|\*\*\*Timeout|\*\*\*Exception|^[0-9]+: FAIL!/p' "$log"
}

bad=0

echo "== release build (HW_TESTS=ON)"
built=0
if run cmake -S app -B "$w/b" -DCMAKE_BUILD_TYPE=Release -DHW_TESTS=ON -DCMAKE_CXX_FLAGS="-Wall -Wextra" >"$w/build.log" 2>&1 \
    && run cmake --build "$w/b" -j "$(nproc)" >>"$w/build.log" 2>&1; then
    built=1
else
    bad=1
fi
cat "$w/build.log"
warnings=$(grep -c 'warning:' "$w/build.log" || true)
echo "compiler warnings: $warnings"
[ "$warnings" -eq 0 ] || bad=1

if [ "$built" -eq 1 ]; then
    # The QML tests are part of the run: never none.
    qml=$(run ctest --test-dir "$w/b" -N -R '^(app_)?qml_' | sed -nE 's/^Total Tests: ([0-9]+)$/\1/p') || qml=0
    echo "QML tests: ${qml:-0}"
    [ "${qml:-0}" -gt 0 ] || bad=1
    run ctest --test-dir "$w/b" -V --output-on-failure -j 4 --timeout 300 >"$w/ctest-release.log" 2>&1 || bad=1
    report "$w/ctest-release.log" "release ctest"
fi

echo "== fixture build (HW_FIXTURES=ON HW_TESTS=ON): ctest + --checks"
if run cmake -S app -B "$w/f" -DCMAKE_BUILD_TYPE=Release -DHW_FIXTURES=ON -DHW_TESTS=ON >"$w/fixtures-build.log" 2>&1 \
    && run cmake --build "$w/f" -j "$(nproc)" >>"$w/fixtures-build.log" 2>&1; then
    run ctest --test-dir "$w/f" -V --output-on-failure -j 4 --timeout 300 >"$w/ctest-fixtures.log" 2>&1 || bad=1
    report "$w/ctest-fixtures.log" "fixture ctest"
    run "$w/f/hearthwire-hyprland" --checks --config-dir "$w/cfg" >"$w/checks.log" 2>&1 || bad=1
    sed -nE '/SPIKE CHECK .*: FAIL|SPIKE CHECKS: /p' "$w/checks.log"
else
    cat "$w/fixtures-build.log"
    bad=1
fi

if [ "$bad" -ne 0 ]; then
    echo "app tests: FAIL"
    for log in "$w/ctest-release.log" "$w/ctest-fixtures.log" "$w/checks.log"; do
        if [ -f "$log" ]; then
            echo "== last lines of ${log##*/}"
            tail -n 200 "$log"
        fi
    done
fi
exit "$bad"
