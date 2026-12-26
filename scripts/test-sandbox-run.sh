#!/bin/sh
# Checks scripts/sandbox-run.sh's guards with stub binaries only (no app is
# started): a binary without the test-run switch is refused unstarted, and
# so is one that can't stay behind (built before quick builds honoured
# LSKILLS_NO_ACTIVATE); one that never says it's a test run is killed; one
# that opens a file in the (stand-in) real data folder is killed at once;
# the caller's LSKILLS_DEMO_TURN reaches the run only when set. Nothing is
# left behind.
set -u
ROOT=$(cd "$(dirname "$0")/.." && pwd)
RUN="$ROOT/scripts/sandbox-run.sh"
RUNS="${TMPDIR:-/tmp}"; RUNS="${RUNS%/}"
T=$(mktemp -d "$RUNS/lsk-sandbox-test.XXXXXX")
fails=0
check() { if eval "$2"; then echo "ok   $1"; else echo "FAIL $1"; fails=$((fails + 1)); fi; }
before=$(ls "$RUNS" | grep -c '^lsk-sandbox-[0-9]' || true)

printf '#!/bin/sh\necho started >"%s/started"\nsleep 30\n' "$T" >"$T/old"; chmod +x "$T/old"
"$RUN" --bin "$T/old" 2>/dev/null; code=$?
check "a binary without the switch is refused" '[ $code -eq 2 ]'
sleep 0.3
check "and never started" '[ ! -e "$T/started" ]'

# Built with the switch but before it could stay behind in a quick build.
printf '#!/bin/sh\n# LSKILLS_SANDBOX a test run in\necho started >"%s/started"\nsleep 30\n' "$T" >"$T/forward"; chmod +x "$T/forward"
"$RUN" --bin "$T/forward" 2>/dev/null; code=$?
check "a binary that can't stay behind is refused" '[ $code -eq 2 ]'
sleep 0.3
check "and never started" '[ ! -e "$T/started" ]'

printf '#!/bin/sh\n# LSKILLS_SANDBOX a test run in stays behind (LSKILLS_NO_ACTIVATE) a test copy keeps to its own notes\nsleep 30\n' >"$T/mute"; chmod +x "$T/mute"
"$RUN" --bin "$T/mute" 2>/dev/null; code=$?
check "one that never says it's a test run is stopped" '[ $code -eq 2 ]'
sleep 0.3
check "and is gone" '! pgrep -f "MacOS/mute" >/dev/null'

# Built before a test copy kept to its own notes: opened again from the
# Dock it would open the real library.
printf '#!/bin/sh\n# LSKILLS_SANDBOX a test run in stays behind (LSKILLS_NO_ACTIVATE)\necho started >"%s/started"\nsleep 30\n' "$T" >"$T/loose"; chmod +x "$T/loose"
"$RUN" --bin "$T/loose" 2>/dev/null; code=$?
check "one that isn't safe when opened again is refused" '[ $code -eq 2 ]'
sleep 0.3
check "and never started" '[ ! -e "$T/started" ]'

mkdir -p "$T/real"; echo db >"$T/real/library.db"
# It opens the file from a child process, which is watched too.
printf '#!/bin/sh\n# LSKILLS_SANDBOX stays behind (LSKILLS_NO_ACTIVATE) a test copy keeps to its own notes\necho "learning-skills-app: a test run in $2" >&2\ntail -f "%s/real/library.db" &\nwait\n' "$T" >"$T/liar"; chmod +x "$T/liar"
LSK_REAL_DIR="$T/real" "$RUN" --bin "$T/liar" 2>/dev/null; code=$?
check "one with the real library.db open is killed" '[ $code -eq 3 ]'
sleep 0.3
check "and is gone" '! pgrep -f "tail -f $T/real" >/dev/null && ! pgrep -f "MacOS/liar" >/dev/null'

# LSKILLS_DEMO_TURN reaches the run when set, and isn't there when not
# (`open` passes the caller's environment on: nothing to forward).
printf '#!/bin/sh\n# LSKILLS_SANDBOX stays behind (LSKILLS_NO_ACTIVATE) a test copy keeps to its own notes\necho "learning-skills-app: a test run in $2" >&2\necho "demo=${LSKILLS_DEMO_TURN:-none}" >"%s/env-$(basename "$2")"\nsleep 30\n' "$T" >"$T/demo"; chmod +x "$T/demo"
for want in 1 none; do
    if [ "$want" = 1 ]; then out=$(LSKILLS_DEMO_TURN=1 "$RUN" --bin "$T/demo" 2>/dev/null); else out=$(env -u LSKILLS_DEMO_TURN "$RUN" --bin "$T/demo" 2>/dev/null); fi
    pid=$(printf '%s\n' "$out" | sed -n 's/^pid: //p')
    got=$(cat "$T"/env-lsk-sandbox-* 2>/dev/null)
    check "LSKILLS_DEMO_TURN $( [ "$want" = 1 ] && echo "is passed on when set" || echo "is absent when not set")" '[ "$got" = "demo=$want" ]'
    [ -n "$pid" ] && "$RUN" --stop "$pid" >/dev/null
    rm -f "$T"/env-lsk-sandbox-*
done

# A plain binary runs from a throwaway app (so `open -g` starts it
# behind): its own bundle ID, never the real app's; nothing started.
mkdir -p "$T/wrap"
app=$("$RUN" --wrap "$T/old" "$T/wrap")
pl="$app/Contents/Info.plist"
check "the throwaway app's Info.plist is valid" 'plutil -lint "$pl" >/dev/null'
check "its name says it's a test run" '[ "$(/usr/libexec/PlistBuddy -c "Print :CFBundleName" "$pl")" = "Robora (test)" ]'
check "its bundle ID is its own" '[ "$(/usr/libexec/PlistBuddy -c "Print :CFBundleIdentifier" "$pl")" = "io.github.fialy.robora.sandbox" ]'
check "it holds a copy of the binary" 'cmp -s "$app/Contents/MacOS/old" "$T/old"'
check "and its executable is named for it" '[ "$(/usr/libexec/PlistBuddy -c "Print :CFBundleExecutable" "$pl")" = "old" ]'
check "making it started nothing" '[ ! -e "$T/started" ]'

# The app as built, opened without this script, in a throwaway home: which
# folder it goes to (`--clean-thumbs --dry-run` only says it; no window).
built="$ROOT/target/debug/learning-skills-app"
if [ -f "$built" ] && LC_ALL=C grep -qa "a test copy keeps to its own notes" "$built"; then
    home="$T/home"; support="$home/Library/Application Support"; mkdir -p "$support/learning-skills-app"
    copy=$("$RUN" --wrap "$built" "$T/wrap")
    says() { env -u LSKILLS_SANDBOX HOME="$home" "$copy/Contents/MacOS/learning-skills-app" --clean-thumbs --dry-run 2>/dev/null; }
    set_id() { /usr/libexec/PlistBuddy -c "Set :CFBundleIdentifier $1" "$copy/Contents/Info.plist"; }
    check "a test copy opened directly goes to its own folder" 'says | grep -qF "$support/Robora test copies/io.github.fialy.robora.sandbox/"'
    check "and leaves the real one as it is" '[ -z "$(ls -A "$support/learning-skills-app")" ]'
    set_id io.github.fialy.robora
    check "Robora itself goes to the real one" 'says | grep -qF "$support/learning-skills-app/"'
    ln -s "$copy/Contents/MacOS/learning-skills-app" "$T/robora"
    check "also when it is started through a link" 'env -u LSKILLS_SANDBOX HOME="$home" "$T/robora" --clean-thumbs --dry-run 2>/dev/null | grep -qF "$support/learning-skills-app/"'
    set_id "../learning-skills-app"
    check "one whose ID can't be used doesn't start" '! says >/dev/null'
    rm -rf "$support/Robora test copies/x"; ln -s "$support/learning-skills-app" "$support/Robora test copies/x"; set_id x
    check "nor one whose folder leads to the real one" '! says >/dev/null'
else
    echo "FAIL no debug build with test copies' own notes: run cargo build first"; fails=$((fails + 1))
fi

after=$(ls "$RUNS" | grep -c '^lsk-sandbox-[0-9]' || true)
check "nothing left behind" '[ "$after" -eq "$before" ]'
rm -rf "$T"
[ $fails -eq 0 ] && echo "all passed" || { echo "$fails failed"; exit 1; }
