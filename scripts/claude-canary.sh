#!/bin/sh
# The canary for each new Claude Code version (claude-bare-ready.md).
# Opt-in, never part of `cargo test`: it makes one real Claude Code turn,
# on your plan and over the network.
#
#   scripts/claude-canary.sh [--bin <app binary>] [--shape <file>]
#
# --shape saves the stream's shape for a test fixture: each kind of line
# once, with its fields' names and types, and only the values of type,
# subtype, status, error, is_error and apiKeySource (and the server
# names in init). No ids, session, folder, model or text, as values or
# as keys.
#
# It runs the exact command a typed turn runs (printed by the app's own
# `--print-claude-args`, never copied by hand) in a throwaway folder with
# an empty library, with a made-up prompt that calls one of the app's
# tools. It checks that:
#   - init lists the app's MCP server as connected;
#   - a call to one of the app's tools comes back without an error;
#   - the result isn't an error.
# It prints Claude Code's version, how the turn signed in (init's
# apiKeySource: "none" is your Claude login, with the app's runs reading
# none of your settings files), and PASS or FAIL. It also prints the
# names (never the values) of CLAUDE* variables in this shell that the
# app's runs neither drop (claude_bin::PARENT_SESSION_ENV) nor keep on
# purpose (CLAUDE_CODE_OAUTH_TOKEN, CLAUDE_CODE_USE_*), so a new one a
# parent session passes on gets noticed. The folder and the stream are
# removed afterwards; nothing of the turn is printed.
set -eu

ROOT=$(cd "$(dirname "$0")/.." && pwd)
bin="$ROOT/target/debug/learning-skills-app"
shape=""
while [ $# -gt 0 ]; do
    case "$1" in
        --bin) bin=${2:?"--bin needs a path"}; shift 2 ;;
        --shape) shape=${2:?"--shape needs a file"}; shift 2 ;;
        *) echo "unknown option $1" >&2; exit 2 ;;
    esac
done
[ -x "$bin" ] || { echo "no app binary at $bin (cargo build first, or --bin)" >&2; exit 2; }

RUNS="${TMPDIR:-/tmp}"; RUNS="${RUNS%/}"
dir=$(mktemp -d "$RUNS/lsk-canary.XXXXXX")
trap 'rm -rf "$dir"' EXIT INT TERM
export LSKILLS_SANDBOX="$dir"

prompt="This is an automated check of the app's tools. Call the list_notes tool once, then reply with the single word DONE."
if ! "$bin" --print-claude-args "$prompt" >"$dir/args" 2>"$dir/args.err"; then
    echo "FAIL: the app couldn't give its command: $(tail -1 "$dir/args.err")"
    exit 1
fi

# The command, one word per line: `-u NAME` pairs, the program, its arguments.
set --
dropped=""
claude=""
expect_name=0
while IFS= read -r word; do
    set -- "$@" "$word"
    if [ $expect_name -eq 1 ]; then dropped="$dropped $word"; expect_name=0; continue; fi
    if [ -z "$claude" ]; then
        if [ "$word" = "-u" ]; then expect_name=1; else claude="$word"; fi
    fi
done <"$dir/args"

echo "Claude Code: $("$claude" --version 2>/dev/null | head -1)"

# The turn, at most 3 minutes, from the folder a typed turn runs in.
status=0
(cd "$dir" && perl -e 'alarm shift; exec @ARGV' 180 env "$@" </dev/null >"$dir/stream.jsonl" 2>"$dir/stderr.txt") || status=$?

verdict=$(python3 -I - "$dir/stream.jsonl" "$shape" <<'PY'
import json, sys
server = "learning-skills-app"
connected = tool_ok = False
result_error = None
calls, problems = {}, []
for raw in open(sys.argv[1], encoding="utf-8", errors="replace"):
    try:
        v = json.loads(raw)
    except ValueError:
        continue
    t = v.get("type")
    if t == "system" and v.get("subtype") == "init":
        for s in v.get("mcp_servers") or []:
            if s.get("name") == server:
                connected = s.get("status") == "connected"
                if not connected:
                    problems.append("our MCP server is " + str(s.get("status")))
        if server in json.dumps(v.get("mcp_server_errors") or []):
            problems.append("our MCP server has errors at init")
    content = ((v.get("message") or {}).get("content")) if isinstance(v.get("message"), dict) else None
    for c in content if isinstance(content, list) else []:
        if c.get("type") == "tool_use" and str(c.get("name", "")).startswith("mcp__" + server + "__"):
            calls[c.get("id")] = c.get("name")
        if c.get("type") == "tool_result" and c.get("tool_use_id") in calls:
            if c.get("is_error"):
                problems.append(calls[c["tool_use_id"]] + " came back with an error")
            else:
                tool_ok = True
    if t == "result":
        result_error = bool(v.get("is_error"))
if not connected and not any("MCP" in p for p in problems):
    problems.append("init didn't list our MCP server as connected")
if not tool_ok and not any("came back" in p for p in problems):
    problems.append("no call to our tools came back")
if result_error is None:
    problems.append("no result")
elif result_error:
    problems.append("the result is an error")

# The shape (--shape): names and types; values only where they're a kind.
KEEP = {"type", "subtype", "status", "error", "is_error", "apiKeySource"}
import re
def key_of(k):
    # An id or a hash used as a key (a tool use's, a usage scope's) is
    # never kept: four digits or more, eight hex characters in a row, or
    # a run of 12 letters and digits with a digit in it. Field names are
    # words split by "_" (ephemeral_5m_input_tokens) and stay.
    runs = re.findall(r"[A-Za-z0-9]{12,}", k)
    if len(re.findall(r"[0-9]", k)) >= 4 or re.search(r"[0-9a-f]{8}", k) or any(re.search(r"[0-9]", r) for r in runs):
        return "<key>"
    return k
def shape(v, key=None, parent=None):
    if isinstance(v, dict):
        out = {}
        for k, x in sorted(v.items()):
            out.setdefault(key_of(k), shape(x, k, key))
        return out
    if isinstance(v, list):
        kinds = []
        for x in v:
            s = shape(x, key, parent)
            if s not in kinds:
                kinds.append(s)
        return kinds
    if key in KEEP and isinstance(v, (str, bool)) and len(str(v)) <= 40:
        return v
    if key == "name" and parent == "mcp_servers":
        return v
    return type(v).__name__
key_source = None
if len(sys.argv) > 2 and sys.argv[2]:
    seen, out = set(), []
    for raw in open(sys.argv[1], encoding="utf-8", errors="replace"):
        try:
            v = json.loads(raw)
        except ValueError:
            continue
        line = json.dumps(shape(v), sort_keys=True)
        if line not in seen:
            seen.add(line)
            out.append(line)
    with open(sys.argv[2], "w", encoding="utf-8") as f:
        f.write("\n".join(out) + "\n")
answered = False
for raw in open(sys.argv[1], encoding="utf-8", errors="replace"):
    try:
        v = json.loads(raw)
    except ValueError:
        continue
    if v.get("type") == "system" and v.get("subtype") == "init":
        key_source = v.get("apiKeySource")
    # The model answered (text or a tool call): signed in, whatever
    # happened after.
    if v.get("type") == "assistant":
        answered = True
verdict = "PASS" if not problems else "FAIL: " + "; ".join(problems)
signed = "worked" if answered else "didn't work"
print(verdict + "\nSign-in: " + signed + " (apiKeySource: " + str(key_source) + ")")
PY
)
signin=$(printf '%s\n' "$verdict" | sed -n 2p)
verdict=$(printf '%s\n' "$verdict" | sed -n 1p)
[ $status -ne 0 ] && [ "$verdict" = PASS ] && verdict="FAIL: claude exited with $status"
echo "$signin"
echo "$verdict"

# Names only, never values.
new=""
for name in $(env | sed -n 's/^\(CLAUDE[A-Za-z0-9_]*\)=.*/\1/p' | sort -u); do
    case " $dropped " in *" $name "*) continue ;; esac
    case "$name" in CLAUDE_CODE_OAUTH_TOKEN|CLAUDE_CODE_USE_*) continue ;; esac
    new="$new $name"
done
if [ -n "$new" ]; then
    echo "CLAUDE* variables here that the app's runs pass on (names only):$new"
    echo "  If a parent session sets one, add it to claude_bin::PARENT_SESSION_ENV."
else
    echo "No other CLAUDE* variables here."
fi
[ "$verdict" = PASS ]
