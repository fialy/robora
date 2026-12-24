#!/bin/sh
# Runs a command with CARGO_TARGET_DIR in a throwaway folder, deleted
# afterwards (also when the command fails or is interrupted), and keeps
# the command's exit code. For mutation runs, so their builds never pile
# up in a worktree's target/:
#
#   scripts/with-throwaway-target.sh python3 -I mutants.py "$PWD"
#
# The first build in it is cold. The folder goes in $TMPDIR.
set -u
[ $# -gt 0 ] || { echo "usage: $0 <command> [args...]" >&2; exit 2; }
TMP="${TMPDIR:-/tmp}"; TMP="${TMP%/}"
D=$(mktemp -d "$TMP/lsk-throwaway-target.XXXXXX") || exit 2
cleanup() { rm -rf "$D"; }
trap cleanup EXIT
trap 'cleanup; exit 130' INT
trap 'cleanup; exit 143' TERM
CARGO_TARGET_DIR="$D" "$@"
