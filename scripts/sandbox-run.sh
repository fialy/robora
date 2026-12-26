#!/bin/sh
# A throwaway run of the Mac app, for builders' and reviewers' checks
# (docs/tasks/throwaway-launch.md): its own folder under $TMPDIR, no hub,
# its own Keychain entry, no account server unless LSKILLS_SERVER is set,
# in the background: always started by `open -g` from an app bundle (a
# plain binary is wrapped in a throwaway one in the run's folder), so it
# opens behind the window in front; one that comes to the front anyway
# is killed.
#
#   scripts/sandbox-run.sh [--bin <app binary or .app>] [<library to seed>]
#       Prints the folder and the process id. The seed is read only, as
#       SQLite's backup reads it, and the copy's hub is off.
#   scripts/sandbox-run.sh --stop <pid>
#       Stops that run and removes its folder.
#   scripts/sandbox-run.sh --wrap <binary> <folder>
#       Only makes the throwaway app for <binary> in <folder> and prints
#       its path (for the script's own tests). Starts nothing.
set -eu

ROOT=$(cd "$(dirname "$0")/.." && pwd)
RUNS="${TMPDIR:-/tmp}"; RUNS="${RUNS%/}"

if [ "${1:-}" = "--stop" ]; then
    pid=${2:?"--stop needs the process id"}
    rec="$RUNS/lsk-sandbox-$pid.folder"
    [ -f "$rec" ] || { echo "no test run with process id $pid" >&2; exit 2; }
    dir=$(cat "$rec")
    kill "$pid" 2>/dev/null || true
    n=0
    while kill -0 "$pid" 2>/dev/null && [ $n -lt 50 ]; do sleep 0.1; n=$((n + 1)); done
    kill -0 "$pid" 2>/dev/null && kill -9 "$pid" 2>/dev/null || true
    case "$dir" in
        "$RUNS"/lsk-sandbox-*) rm -rf "$dir" ;;
        *) echo "not removing $dir: not a test run's folder" >&2 ;;
    esac
    rm -f "$rec"
    echo "stopped $pid, removed $dir"
    exit 0
fi

# The throwaway app for binary $1 in folder $2: a copy of the binary, its
# own bundle ID (never the real app's), no icon. Prints its path.
wrap() {
    app="$2/Test run.app"
    mkdir -p "$app/Contents/MacOS"
    name=$(basename "$1")
    cp "$1" "$app/Contents/MacOS/$name"
    cat >"$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>Robora (test)</string>
  <key>CFBundleExecutable</key><string>$name</string>
  <key>CFBundleIdentifier</key><string>io.github.fialy.robora.sandbox</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
PLIST
    printf '%s\n' "$app"
}

if [ "${1:-}" = "--wrap" ]; then
    wrap "${2:?"--wrap needs a binary"}" "${3:?"--wrap needs a folder"}"
    exit 0
fi

bin="$ROOT/target/debug/learning-skills-app"
if [ "${1:-}" = "--bin" ]; then
    bin=${2:?"--bin needs a path"}
    shift 2
fi
seed=${1:-}

# A build from before the switch (73ce286) ignores it and opens the real
# library: refuse any binary that doesn't carry it.
exe="$bin"
case "$bin" in
    *.app) exe="$bin/Contents/MacOS/$(/usr/libexec/PlistBuddy -c 'Print :CFBundleExecutable' "$bin/Contents/Info.plist" 2>/dev/null || echo none)" ;;
esac
if [ ! -f "$exe" ] || ! LC_ALL=C grep -qa "a test run in" "$exe" || ! LC_ALL=C grep -qa "LSKILLS_SANDBOX" "$exe"; then
    echo "refusing $bin: it has no test-run switch (built before 73ce286?), so it would open the real library" >&2
    exit 2
fi
# A quick or release build from before it honoured LSKILLS_NO_ACTIVATE
# comes to the front (its flag was debug-only): refuse it unstarted too.
if ! LC_ALL=C grep -qa "stays behind (LSKILLS_NO_ACTIVATE)" "$exe"; then
    echo "refusing $bin: it can't stay behind (built before the quick-build fix?), so it would come to the front; rebuild it" >&2
    exit 2
fi

# Opened again from the Dock or Finder, an app comes without this script's
# folder: it must keep to made-up notes by itself (`sandbox::test_copy`).
# Robora itself is never a test copy.
id=""
case "$bin" in *.app) id=$(/usr/libexec/PlistBuddy -c 'Print :CFBundleIdentifier' "$bin/Contents/Info.plist" 2>/dev/null || true) ;; esac
if [ "$id" != "io.github.fialy.robora" ] && ! LC_ALL=C grep -qa "a test copy keeps to its own notes" "$exe"; then
    echo "refusing $bin: opened again without this script, it would open the real library (built before test copies kept to their own notes); rebuild it" >&2
    exit 2
fi

dir="$RUNS/lsk-sandbox-$(date +%Y%m%d-%H%M%S)-$$"
mkdir -p "$dir"
set -- --sandbox "$dir"
[ -n "$seed" ] && set -- "$@" --sandbox-seed "$seed"

log="$dir/run.log"
# Started directly, a binary can come to the front however it's told
# not to; started by `open -g` from a bundle, it opens behind.
app="$bin"
case "$bin" in
    *.app) ;;
    *) app=$(wrap "$bin" "$dir") ;;
esac
open -g -n --env LSKILLS_SANDBOX="$dir" --env LSKILLS_NO_ACTIVATE=1 --stdout "$log" --stderr "$log" "$app" --args "$@"
pid=""
n=0
while [ -z "$pid" ]; do
    pid=$(pgrep -n -f -- "--sandbox $dir" || true)
    if [ -z "$pid" ] && [ $n -ge 50 ]; then
        rm -rf "$dir"
        echo "it didn't start (no process for $dir)" >&2
        exit 2
    fi
    [ -n "$pid" ] || { sleep 0.1; n=$((n + 1)); }
done
echo "$dir" >"$RUNS/lsk-sandbox-$pid.folder"
# The run and anything it started.
tree() { printf '%s\n' "$pid"; pgrep -P "$pid" 2>/dev/null || true; }
# A start that fails a check leaves nothing behind.
abandon() { for p in $(tree); do kill -9 "$p" 2>/dev/null || true; done; rm -rf "$dir"; rm -f "$RUNS/lsk-sandbox-$pid.folder"; }
# The process id of the app in front, if any.
front_pid() { lsappinfo info -only pid "$(lsappinfo front 2>/dev/null)" 2>/dev/null | sed -n 's/.*"\{0,1\}pid"\{0,1\} *= *\([0-9][0-9]*\).*/\1/p' | head -1; }
# The app says where it runs before it opens anything; no word, no run.
n=0
until grep -q "a test run in $dir" "$log" 2>/dev/null; do
    if [ $n -ge 50 ] || ! kill -0 "$pid" 2>/dev/null; then
        abandon
        echo "stopped $pid: it never said it was a test run in $dir" >&2
        exit 2
    fi
    sleep 0.1; n=$((n + 1))
done
# And for 5 s, nothing in the real data folder may be open (by the run or
# what it started), and it may not be the app in front; either, and the
# run is killed at once. The real folder is always checked; LSK_REAL_DIR
# (the scripts' own tests) only adds a stand-in, it never replaces it.
# As lsof names them: links resolved (/var is /private/var).
resolved() { if [ -d "$1" ]; then (cd "$1" && pwd -P); else printf '%s\n' "$1"; fi; }
real=$(resolved "$HOME/Library/Application Support/learning-skills-app")
extra=""
[ -n "${LSK_REAL_DIR:-}" ] && extra=$(resolved "$LSK_REAL_DIR")
n=0
while [ $n -lt 25 ]; do
    open_now=$(lsof -p "$(tree | paste -sd, -)" -Fn 2>/dev/null || true)
    for watched in "$real" ${extra:+"$extra"}; do
        if printf '%s\n' "$open_now" | grep -qF "n$watched/"; then
            abandon
            echo "!!! KILLED $pid: it had the REAL library folder open ($watched). Tell the owner. !!!" >&2
            exit 3
        fi
    done
    if [ "$(front_pid)" = "$pid" ]; then
        abandon
        echo "!!! KILLED $pid: it came to the front, over the window you were using. !!!" >&2
        exit 4
    fi
    kill -0 "$pid" 2>/dev/null || break
    sleep 0.2; n=$((n + 1))
done
echo "folder: $dir"
echo "pid: $pid"
echo "stop: $0 --stop $pid"
