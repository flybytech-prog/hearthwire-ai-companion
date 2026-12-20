#!/bin/sh
# After hearthwire-hyprland alone is installed in a fresh Arch container:
# check every file the app package installs (path, type, mode, owner root),
# the helper and the Plasma widget's files inside it (task 027: one package
# per computer; it provides hearthwire-helper of exactly its own version,
# conflicts with hearthwire and hearthwire-helper and replaces
# hearthwire-helper, so neither is installed as a package of its own, and it
# never provides hearthwire, so pacman refuses the widget package next to it
# even in one transaction; the plasmoid's file list is the
# source tree's plasmoid/ next to this script), the folders above
# hearthwire-askpass (the helper
# takes askpass only from a root-owned path no one else can write to), the
# hardening the linker left in both binaries (RELRO, immediate binding,
# PIE, no RPATH/RUNPATH, fortified libc calls, and the app build's full
# check, app/tests/check_install.py --hardened, from the same source tree),
# that no Plasma package came along, and that the app answers --version
# without a display. The helper's own run (python3 -P -m hearthwire) is
# checked by check-install.sh --helper-only --package hearthwire-hyprland, the
# widget's (with Plasma) by check-install.sh --package hearthwire-hyprland.
#
# Usage: packaging/check-install-app.sh [--root DIR] VERSION
# --root DIR reads the files under DIR instead of / (tests/test_check_install_app.py
# runs it on a staged tree); package queries always go to pacman.
# Needs readelf (binutils) and python3; run it from the unpacked source tree.
set -eu

usage() {
    echo "Usage: $0 [--root DIR] VERSION" >&2
    exit 2
}
root=
if [ "$#" -ge 1 ] && [ "$1" = --root ]; then
    [ "$#" -ge 2 ] || usage
    root=$2
    shift 2
    case "$root" in
        /*) ;;
        *) usage ;;
    esac
fi
[ "$#" -eq 1 ] || usage
version=$1
case "$version" in
    "" | *[!0-9.]*) usage ;;
esac
app=hearthwire-hyprland
plugin=io.github.flybytechprog.hearthwire
plasmoid=/usr/share/plasma/plasmoids/$plugin
# The source tree this script comes from (the package was built from it).
source_tree="$(dirname -- "$0")/.."
failures=0

fail() {
    echo "FAIL: $*" >&2
    failures=$((failures + 1))
}
pass() {
    echo "ok: $*"
}
# The file for an installed path: under --root when given.
at() {
    if [ "$1" = / ]; then
        printf '%s' "${root:-/}"
    else
        printf '%s%s' "$root" "$1"
    fi
}
# has TEXT REGEX: whether a line of TEXT matches the extended REGEX.
has() {
    printf '%s\n' "$1" | grep -Eq -- "$2"
}

# node PATH KIND MODE: PATH exists, is KIND (stat's %F), has exactly MODE and
# belongs to root. Never follows a symlink.
node() {
    path=$1
    kind=$2
    want=$3
    info=$(stat -c '%u %a %F' -- "$(at "$path")" 2>/dev/null) || {
        fail "missing $path"
        return 0
    }
    owner=${info%% *}
    rest=${info#* }
    mode=${rest%% *}
    found=${rest#* }
    if [ "$found" != "$kind" ]; then
        fail "$path: a $found, expected a $kind"
        return 0
    fi
    if [ "$mode" != "$want" ]; then
        fail "$path: mode $mode, expected $want"
    elif [ "$owner" != 0 ]; then
        fail "$path: owner $owner, expected root (0)"
    else
        pass "$path ($kind, $mode, root)"
    fi
}

# guarded PATH: a folder above askpass is root's and no one else can write to it.
guarded() {
    path=$1
    info=$(stat -c '%u %a' -- "$(at "$path")" 2>/dev/null) || {
        fail "missing $path"
        return 0
    }
    owner=${info%% *}
    mode=${info#* }
    if [ "$owner" != 0 ]; then
        fail "$path: owner $owner, expected root (0)"
    elif [ $((0$mode & 022)) -ne 0 ]; then
        fail "$path: writable by group or others (mode $mode)"
    else
        pass "$path: root's, not writable by others"
    fi
}

# hardened PATH: what the linker left in the ELF file.
hardened() {
    path=$1
    file=$(at "$path")
    header=$(readelf -h -W -- "$file" 2>/dev/null) || {
        fail "$path: readelf can't read it"
        return 0
    }
    dynamic=$(readelf -d -W -- "$file" 2>/dev/null || true)
    segments=$(readelf -l -W -- "$file" 2>/dev/null || true)
    symbols=$(readelf --dyn-syms -W -- "$file" 2>/dev/null || true)
    if has "$header" '^[[:space:]]*Type:[[:space:]]+DYN[[:space:]]' \
        && has "$dynamic" '\(FLAGS_1\)[[:space:]]+Flags:.*[[:space:]]PIE([[:space:]]|$)'; then
        pass "$path: PIE"
    else
        fail "$path: not a PIE (ELF type DYN with FLAGS_1 PIE)"
    fi
    if has "$segments" '^[[:space:]]*GNU_RELRO[[:space:]]'; then
        pass "$path: GNU_RELRO"
    else
        fail "$path: no GNU_RELRO segment"
    fi
    if has "$dynamic" '\(FLAGS_1\)[[:space:]]+Flags:.*[[:space:]]NOW([[:space:]]|$)'; then
        pass "$path: BIND_NOW"
    else
        fail "$path: no immediate binding (FLAGS_1 NOW)"
    fi
    if has "$dynamic" '\((RPATH|RUNPATH)\)'; then
        fail "$path: has an RPATH or RUNPATH"
    else
        pass "$path: no RPATH or RUNPATH"
    fi
    if has "$symbols" '[[:space:]]UND[[:space:]]+__[A-Za-z0-9_]+_chk(@|[[:space:]]|$)'; then
        pass "$path: fortified libc calls"
    else
        fail "$path: no fortified __*_chk import"
    fi
}

# Scratch space: the file lists, and HOME for the app's --version.
scratch=$(mktemp -d)
trap 'rm -rf -- "$scratch"' EXIT
mkdir -p -- "$scratch/home"

# --- the packages -----------------------------------------------------------------------------
installed() {
    # installed NAME: pacman's "NAME VERSION-REL" for this version.
    line=$(pacman -Q "$1" 2>/dev/null) || {
        fail "$1 is not installed"
        return 0
    }
    case "$line" in
        "$1 $version"-*) pass "$line" ;;
        *) fail "$1 is '$line', expected $version-*" ;;
    esac
}
if command -v pacman >/dev/null 2>&1; then
    installed "$app"
    # The helper is inside: pacman answers the name hearthwire-helper with the
    # package that provides it, the app (a separate package would answer with
    # its own name).
    provider=$(pacman -Qq hearthwire-helper 2>/dev/null || true)
    if [ "$provider" = "$app" ]; then
        pass "hearthwire-helper is provided by $app"
    else
        fail "hearthwire-helper is '$provider', expected $app (inside it, no separate package)"
    fi
    # The widget's files are inside too, but the name hearthwire answers
    # nothing: no widget package, and the app does not provide it (pacman
    # would then install the app alone from a transaction with both).
    if found=$(pacman -Qq hearthwire 2>/dev/null); then
        fail "hearthwire is '$found', expected no package (one package per computer)"
    else
        pass "no hearthwire next to $app"
    fi
    # Exactly the relations of plan 027 section 1: the 1.2 helper package of
    # the app's own VERSION-RELEASE (pacman -Qi joins the values with two
    # spaces, in the PKGBUILD's order).
    release=$(pacman -Q "$app" 2>/dev/null || true)
    release=${release#"$app "}
    info=$(LC_ALL=C pacman -Qi "$app" 2>/dev/null || true)
    for pair in "Provides|hearthwire-helper=$release" \
        "Conflicts With|hearthwire  hearthwire-helper" "Replaces|hearthwire-helper"; do
        field=${pair%%|*}
        want=${pair#*|}
        found=$(printf '%s\n' "$info" | sed -n "s/^$field *: *//p" | sed 's/[[:space:]]*$//')
        if [ "$found" = "$want" ]; then
            pass "$field: $found"
        else
            fail "$field is '$found', expected '$want'"
        fi
    done
    # The app needs no Plasma: none of it may come along as a dependency.
    for package in plasma-workspace libplasma kirigami; do
        if pacman -Q "$package" >/dev/null 2>&1; then
            fail "$package is installed (the app must not pull in Plasma)"
        else
            pass "$package not installed"
        fi
    done
    # Exactly these files and folders, nothing more (no tests, no planted
    # plugins, no fixture build), besides the helper's Python package below.
    expected="/usr/
/usr/bin/
/usr/bin/hearthwire
/usr/bin/hearthwire-hyprland
/usr/lib/
/usr/lib/hearthwire-hyprland/
/usr/lib/hearthwire-hyprland/hearthwire-askpass
/usr/share/
/usr/share/applications/
/usr/share/applications/hearthwire-hyprland.desktop
/usr/share/doc/
/usr/share/doc/hearthwire-hyprland/
/usr/share/doc/hearthwire-hyprland/README.md
/usr/share/hearthwire-hyprland/
/usr/share/hearthwire-hyprland/omarchy-bar/
/usr/share/hearthwire-hyprland/omarchy-bar/hearthwire-usage/
/usr/share/hearthwire-hyprland/omarchy-bar/hearthwire-usage/BarLogic.js
/usr/share/hearthwire-hyprland/omarchy-bar/hearthwire-usage/BarWidget.qml
/usr/share/hearthwire-hyprland/omarchy-bar/hearthwire-usage/manifest.json
/usr/share/icons/
/usr/share/icons/hicolor/
/usr/share/icons/hicolor/scalable/
/usr/share/icons/hicolor/scalable/apps/
/usr/share/icons/hicolor/scalable/apps/hearthwire-settings-ai.svg
/usr/share/icons/hicolor/scalable/apps/hearthwire-settings-chat.svg
/usr/share/icons/hicolor/scalable/apps/hearthwire-settings-general.svg
/usr/share/icons/hicolor/scalable/apps/hearthwire.svg
/usr/share/knotifications6/
/usr/share/knotifications6/hearthwire.notifyrc
/usr/share/licenses/
/usr/share/licenses/hearthwire-hyprland/
/usr/share/licenses/hearthwire-hyprland/LICENSE
/usr/share/plasma/
/usr/share/plasma/plasmoids/"
    printf '%s\n' "$expected" > "$scratch/expected-unsorted"
    # The plasmoid: exactly the source tree's plasmoid/ (the PKGBUILD copies
    # all of it), folders with a trailing slash as pacman lists them.
    if [ -d "$source_tree/plasmoid" ]; then
        printf '%s/\n' "$plasmoid" >> "$scratch/expected-unsorted"
        (cd "$source_tree/plasmoid" && find . -mindepth 1 \( -type d -printf "$plasmoid/%P/\n" \) \
            -o -printf "$plasmoid/%P\n") >> "$scratch/expected-unsorted"
    fi
    LC_ALL=C sort "$scratch/expected-unsorted" > "$scratch/expected"
    (pacman -Qlq "$app" 2>/dev/null || true) | LC_ALL=C sort > "$scratch/all"
    # The helper's Python package: one /usr/lib/python3.N/ folder holding only
    # site-packages/hearthwire/ and its hearthwire-VERSION.dist-info/, with
    # the files the helper can't run without.
    python_lines='^/usr/lib/python3\.[0-9]+/'
    LC_ALL=C grep -Ev "$python_lines" "$scratch/all" > "$scratch/listed" || true
    LC_ALL=C grep -E "$python_lines" "$scratch/all" > "$scratch/python" || true
    python_dirs=$(sed -n 's#^\(/usr/lib/python3\.[0-9]*/\).*#\1#p' "$scratch/python" | LC_ALL=C sort -u)
    python_dir=
    case "$python_dirs" in
        "") fail "no helper Python package in the file list" ;;
        *"
"*) fail "the helper is in more than one Python folder: $(printf '%s' "$python_dirs" | tr '\n' ' ')" ;;
        *) python_dir=$python_dirs ;;
    esac
    if [ -n "$python_dir" ]; then
        # The folder and the version as regular expressions (their dots literal).
        folder_re=$(printf '%s' "$python_dir" | sed 's/\./\\./g')
        version_re=$(printf '%s' "$version" | sed 's/\./\\./g')
        stray=$(LC_ALL=C grep -Ev "^${folder_re}(site-packages/((hearthwire|hearthwire-${version_re}\.dist-info)/.*)?)?\$" \
            "$scratch/python" || true)
        if [ -n "$stray" ]; then
            printf '%s\n' "$stray" | while IFS= read -r line; do
                echo "FAIL: file list (+ extra, - missing): +$line" >&2
            done
            failures=$((failures + 1))
        fi
        for needed in site-packages/hearthwire/__init__.py site-packages/hearthwire/__main__.py \
            site-packages/hearthwire/cli.py "site-packages/hearthwire-$version.dist-info/METADATA" \
            "site-packages/hearthwire-$version.dist-info/RECORD"; do
            if LC_ALL=C grep -Fqx -- "$python_dir$needed" "$scratch/python"; then
                pass "$python_dir$needed"
            else
                fail "file list (+ extra, - missing): -$python_dir$needed"
            fi
        done
    fi
    differences=$(LC_ALL=C comm -3 "$scratch/expected" "$scratch/listed" \
        | sed -e 's/^\t/+/' -e 's/^\([^+]\)/-\1/')
    if [ -z "$differences" ]; then
        pass "the package's file list"
    else
        printf '%s\n' "$differences" | while IFS= read -r line; do
            echo "FAIL: file list (+ extra, - missing): $line" >&2
        done
        failures=$((failures + 1))
    fi
else
    fail "pacman not found (this check is for Arch)"
fi

# --- the files --------------------------------------------------------------------------------
# The plasmoid's file list comes from the source tree next to this script.
if [ ! -d "$source_tree/plasmoid" ]; then
    fail "plasmoid/ not found next to this script"
fi
node /usr/bin/hearthwire-hyprland "regular file" 755
node /usr/lib/hearthwire-hyprland/hearthwire-askpass "regular file" 755
node /usr/lib/hearthwire-hyprland directory 755
for folder in /usr/lib /usr /; do
    guarded "$folder"
done
node /usr/share/applications/hearthwire-hyprland.desktop "regular file" 644
for folder in /usr/share/hearthwire-hyprland /usr/share/hearthwire-hyprland/omarchy-bar \
    /usr/share/hearthwire-hyprland/omarchy-bar/hearthwire-usage /usr/share/licenses/hearthwire-hyprland \
    /usr/share/doc/hearthwire-hyprland; do
    node "$folder" directory 755
done
for name in BarLogic.js BarWidget.qml manifest.json; do
    node "/usr/share/hearthwire-hyprland/omarchy-bar/hearthwire-usage/$name" "regular file" 644
done
node /usr/share/licenses/hearthwire-hyprland/LICENSE "regular file" 644
node /usr/share/doc/hearthwire-hyprland/README.md "regular file" 644
# The helper's command and the app icon (the helper's run is check-install.sh's).
node /usr/bin/hearthwire "regular file" 755
node /usr/share/icons/hicolor/scalable/apps/hearthwire.svg "regular file" 644
# The widget package's files: the settings icons, the alert events and every
# folder and file of the plasmoid (0755 and 0644, root's).
for icon in hearthwire-settings-general hearthwire-settings-ai hearthwire-settings-chat; do
    node "/usr/share/icons/hicolor/scalable/apps/$icon.svg" "regular file" 644
done
node /usr/share/knotifications6/hearthwire.notifyrc "regular file" 644
if [ -d "$source_tree/plasmoid" ]; then
    node "$plasmoid" directory 755
    (cd "$source_tree/plasmoid" && find . -mindepth 1 \( -type d -printf 'directory %P\n' \) \
        -o -printf 'file %P\n') > "$scratch/plasmoid"
    while IFS= read -r line; do
        case "$line" in
            "directory "*) node "$plasmoid/${line#directory }" directory 755 ;;
            *) node "$plasmoid/${line#file }" "regular file" 644 ;;
        esac
    done < "$scratch/plasmoid"
fi

# --- the binaries -----------------------------------------------------------------------------
if readelf=$(command -v readelf 2>/dev/null); then
    hardened /usr/bin/hearthwire-hyprland
    hardened /usr/lib/hearthwire-hyprland/hearthwire-askpass
    # The app build's own full check as well (app/tests/check_install.py
    # --hardened, from the same source tree as this script): no executable
    # stack, the stack protector, fortified calls and, on x86-64, CET (IBT
    # and SHSTK), besides what the checks above read.
    checker="$(dirname -- "$0")/../app/tests/check_install.py"
    if [ ! -f "$checker" ]; then
        fail "app/tests/check_install.py not found next to this script"
    else
        report=$(python3 -I "$checker" --readelf "$readelf" --hardened \
            "$(at /usr/bin/hearthwire-hyprland)" "$(at /usr/lib/hearthwire-hyprland/hearthwire-askpass)" 2>&1) \
            && status=0 || status=$?
        found=0
        while IFS= read -r line; do
            case "$line" in
                "FAIL: "*)
                    fail "check_install.py --hardened: ${line#FAIL: }"
                    found=1
                    ;;
            esac
        done <<EOF
$report
EOF
        if [ "$status" -eq 0 ]; then
            pass "check_install.py --hardened: both binaries"
        elif [ "$found" -eq 0 ]; then
            fail "check_install.py --hardened exited with $status"
        fi
    fi
else
    fail "readelf not found (install binutils)"
fi

# The app, the way a user starts it, without a display (offscreen is one of
# the platforms it accepts) and with an empty environment and a throwaway
# HOME: --version only, which reads no settings and starts no helper.
said=$(cd "$scratch" && env -i HOME="$scratch/home" PATH=/usr/bin:/bin LANG=C.UTF-8 QT_QPA_PLATFORM=offscreen \
    "$(at /usr/bin/hearthwire-hyprland)" --version </dev/null 2>"$scratch/stderr") && status=0 || status=$?
if [ "$status" -ne 0 ]; then
    fail "$app --version exited with $status"
elif [ "$said" != "$app $version" ]; then
    fail "$app --version said '$said', expected '$app $version'"
else
    pass "$app --version: $said"
fi

if [ "$failures" -ne 0 ]; then
    echo "$failures check(s) failed." >&2
    exit 1
fi
echo "$app $version is installed correctly."
