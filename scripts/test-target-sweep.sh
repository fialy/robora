#!/bin/sh
# Checks scripts/target-sweep.py on a fake target/ folder only (never a
# real one): units unused for N days go whole, used ones stay, --dry-run
# removes nothing, a folder that isn't a cargo target/ is refused, and a
# target/ cargo is building in is left alone. Then with-throwaway-target.sh:
# its folder is gone afterwards, also when the command fails.
set -u
ROOT=$(cd "$(dirname "$0")/.." && pwd)
SWEEP="$ROOT/scripts/target-sweep.py"
TMP="${TMPDIR:-/tmp}"; TMP="${TMP%/}"
T=$(mktemp -d "$TMP/lsk-sweep-test.XXXXXX")
trap 'rm -rf "$T"' EXIT INT TERM
fails=0
check() { if eval "$2"; then echo "ok   $1"; else echo "FAIL $1"; fails=$((fails + 1)); fi; }

# A fake target/: two profiles, old and fresh units, old and fresh incremental.
make() {
  rm -rf "$T/target"
  F="$T/target"; mkdir -p "$F"; echo 'Signature: 8a477f597d28d172789f06886806bc55' >"$F/CACHEDIR.TAG"
  for p in debug quick; do
    mkdir -p "$F/$p"; : >"$F/$p/.cargo-lock"
    for u in old/aaa fresh/bbb; do
      mkdir -p "$F/$p/build/$u/fingerprint" "$F/$p/build/$u/out"
      echo fp >"$F/$p/build/$u/fingerprint/lib-x"
      head -c 200000 /dev/zero >"$F/$p/build/$u/out/libx.rlib"
    done
    mkdir -p "$F/$p/incremental/old-1/s-1" "$F/$p/incremental/fresh-2/s-2"
    head -c 100000 /dev/zero >"$F/$p/incremental/old-1/s-1/dep-graph.bin"
    head -c 100000 /dev/zero >"$F/$p/incremental/fresh-2/s-2/dep-graph.bin"
    # Last used 20 days ago (read and written), against today.
    touch -a -m -t "$(date -v-20d +%Y%m%d%H%M)" "$F/$p/build/old/aaa/fingerprint/lib-x" "$F/$p/build/old/aaa/out/libx.rlib" "$F/$p/incremental/old-1/s-1/dep-graph.bin"
  done
  # An old unit whose fingerprint was read today (a fresh build checked it): kept.
  mkdir -p "$F/debug/build/reused/ccc/fingerprint"
  echo fp >"$F/debug/build/reused/ccc/fingerprint/lib-y"
  touch -m -t "$(date -v-20d +%Y%m%d%H%M)" "$F/debug/build/reused/ccc/fingerprint/lib-y"
}

make
out=$(python3 -I "$SWEEP" "$T/target" --days 7 --dry-run); code=$?
check "a dry run succeeds" '[ $code -eq 0 ]'
check "and says what it would free" 'echo "$out" | grep -q "would free"'
check "and removes nothing" '[ -d "$T/target/debug/build/old/aaa" ] && [ -d "$T/target/debug/incremental/old-1" ]'

out=$(python3 -I "$SWEEP" "$T/target" --days 7); code=$?
check "a real run succeeds" '[ $code -eq 0 ]'
check "unused units go whole, in each profile" '[ ! -e "$T/target/debug/build/old/aaa" ] && [ ! -e "$T/target/quick/build/old/aaa" ]'
check "an empty package folder goes too" '[ ! -e "$T/target/debug/build/old" ]'
check "unused incremental caches go" '[ ! -e "$T/target/debug/incremental/old-1" ]'
check "fresh units stay" '[ -f "$T/target/debug/build/fresh/bbb/out/libx.rlib" ] && [ -d "$T/target/quick/build/fresh/bbb" ]'
check "a unit a build read today stays" '[ -d "$T/target/debug/build/reused/ccc" ]'
check "fresh incremental caches stay" '[ -d "$T/target/debug/incremental/fresh-2" ]'
check "it reports what it freed" 'echo "$out" | grep -q "freed 0.00 GB" && echo "$out" | grep -q "2 units, 2 incremental caches"'

mkdir -p "$T/notatarget/build/x/1/fingerprint"
python3 -I "$SWEEP" "$T/notatarget" --days 0 >/dev/null 2>&1; code=$?
check "a folder that isn't a cargo target/ is refused" '[ $code -eq 2 ] && [ -d "$T/notatarget/build/x/1" ]'
mkdir -p "$T/other/target/debug/build/x/1/fingerprint"; echo fp >"$T/other/target/debug/build/x/1/fingerprint/f"
python3 -I "$SWEEP" "$T/other/target" --days 0 >/dev/null 2>&1; code=$?
check "a folder named target/ without cargo's CACHEDIR.TAG is refused" '[ $code -eq 2 ] && [ -d "$T/other/target/debug/build/x/1" ]'
python3 -I "$SWEEP" "$T/target" --days -1 >/dev/null 2>&1; code=$?
check "a negative age is refused" '[ $code -eq 2 ]'

# cargo holds .cargo-lock while it builds: that profile is skipped.
make
python3 -I -c 'import fcntl,sys,time; f=open(sys.argv[1],"a"); fcntl.flock(f, fcntl.LOCK_EX); open(sys.argv[2],"w").close(); time.sleep(8)' "$T/target/debug/.cargo-lock" "$T/locked" &
holder=$!
i=0; while [ ! -e "$T/locked" ] && [ $i -lt 50 ]; do sleep 0.1; i=$((i + 1)); done
out=$(python3 -I "$SWEEP" "$T/target" --days 7); code=$?
kill $holder 2>/dev/null; wait $holder 2>/dev/null
check "a profile cargo is building in is left alone" '[ -d "$T/target/debug/build/old/aaa" ] && echo "$out" | grep -q "busy"'
check "the others are still swept" '[ ! -e "$T/target/quick/build/old/aaa" ] && [ $code -eq 0 ]'

# with-throwaway-target.sh: CARGO_TARGET_DIR set, the folder gone afterwards.
W="$ROOT/scripts/with-throwaway-target.sh"
seen=$("$W" sh -c 'echo "$CARGO_TARGET_DIR"; mkdir -p "$CARGO_TARGET_DIR/debug"; echo x >"$CARGO_TARGET_DIR/debug/f"')
check "the command gets its own CARGO_TARGET_DIR" '[ -n "$seen" ] && [ "$seen" != "$ROOT/target" ]'
check "and it's deleted afterwards" '[ ! -e "$seen" ]'
seen=$("$W" sh -c 'echo "$CARGO_TARGET_DIR"; exit 3'); code=$?
check "also when the command fails, whose code is kept" '[ ! -e "$seen" ] && [ $code -eq 3 ]'

[ $fails -eq 0 ] && echo "all passed" || echo "$fails failed"
[ $fails -eq 0 ]
