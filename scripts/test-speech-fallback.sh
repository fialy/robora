#!/bin/sh
# crates/speech builds its SpeechAnalyzer shim with swiftc, and without it
# when swiftc is missing or fails (then SFSpeechRecognizer only). This
# builds and tests the crate all three ways, in its own target folder.
# --app: also checks that the app compiles without the shim.
set -eu
cd "$(dirname "$0")/.."
export CARGO_TARGET_DIR=target/speech-fallback
run() {
  echo "== $1"
  shift
  out=$(env "$@" cargo test -p learning_skills_speech 2>&1) || { echo "$out"; exit 1; }
  echo "$out" | grep -E "SpeechAnalyzer not built|^test result" | head -3
}
run "with swiftc" LSK_EXPECT_ANALYZER=1
run "swiftc missing" LSK_EXPECT_ANALYZER=0 LSK_SWIFTC=/nonexistent/swiftc
run "swiftc fails" LSK_EXPECT_ANALYZER=0 LSK_SWIFTC=/usr/bin/false
if [ "${1:-}" = "--app" ]; then
  echo "== the app, without the shim"
  LSK_SWIFTC=/nonexistent/swiftc cargo build -p learning-skills-app --profile quick 2>&1 | grep -E "^error|SpeechAnalyzer not built|Finished" | head -5
fi
echo ok
