#!/bin/sh
# Checks scripts/claude-canary.sh with a stub app and a fake claude (no
# real turn, no network): a good stream passes; our server not connected,
# a tool error, an error result or no tool call fail; an app that won't
# give its command fails; CLAUDE* names are listed, never values, minus
# the dropped and the kept ones; nothing is left behind.
set -u
ROOT=$(cd "$(dirname "$0")/.." && pwd)
CANARY="$ROOT/scripts/claude-canary.sh"
RUNS="${TMPDIR:-/tmp}"; RUNS="${RUNS%/}"
T=$(mktemp -d "$RUNS/lsk-canary-test.XXXXXX")
fails=0
check() { if eval "$2"; then echo "ok   $1"; else echo "FAIL $1"; fails=$((fails + 1)); fi; }
before=$(ls "$RUNS" | grep -c '^lsk-canary\.' || true)

# The fake claude: its version, or the stream named by CANARY_FAKE.
cat >"$T/claude" <<'FAKE'
#!/bin/sh
[ "$1" = --version ] && { echo "9.9.9 (Claude Code)"; exit 0; }
[ -n "${CLAUDECODE:-}" ] && { echo "CLAUDECODE reached the run" >&2; exit 9; }
server=connected; result=false; tool=false; call=1
answer=1; end=1
case "$CANARY_FAKE" in
    failed) server=failed ;; tool_error) tool=true ;; error) result=true ;; no_call) call=0 ;;
    cut) tool=true; end=0 ;; no_answer) call=0; answer=0; result=true ;;
esac
echo '{"type":"system","subtype":"init","session_id":"sess-secret","cwd":"/Users/someone/x","apiKeySource":"none","tools":["mcp__learning-skills-app__list_notes"],"mcp_servers":[{"name":"learning-skills-app","status":"'$server'"}]}'
if [ $call = 1 ]; then
    echo '{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t1","name":"mcp__learning-skills-app__list_notes","input":{}}]},"wire_tool_inputs":{"toolu_01SecretKeyAb2Cd":{}}}'
    echo '{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t1","is_error":'$tool',"content":"[]"}]}}'
    echo '{"type":"rate_limit_event","rate_limit_info":{"status":"allowed","usageScopes":{"others":{"264d05e766ec":{"utilization":0.5}}}},"usage":{"ephemeral_5m_input_tokens":3}}'
fi
[ $end = 1 ] || exit 0
[ $answer = 1 ] && echo '{"type":"assistant","message":{"content":[{"type":"text","text":"DONE-text"}]}}'
echo '{"type":"result","subtype":"success","is_error":'$result',"session_id":"sess-secret","result":"DONE-text"}'
FAKE
chmod +x "$T/claude"
# The stub app: the command as the real one prints it (a dropped variable,
# the program, its arguments), or a refusal.
cat >"$T/app" <<STUB
#!/bin/sh
[ -n "\${STUB_REFUSE:-}" ] && { echo "refused" >&2; exit 2; }
[ "\$1" = --print-claude-args ] || exit 3
printf '%s\n' -u CLAUDECODE "$T/claude" -p "\$2"
STUB
chmod +x "$T/app"

for mode in pass failed tool_error error no_call cut no_answer; do
    out=$(CANARY_FAKE=$mode CLAUDECODE=1 "$CANARY" --bin "$T/app" 2>&1); code=$?
    if [ $mode = pass ]; then
        check "a good turn passes" '[ $code -eq 0 ] && printf "%s\n" "$out" | grep -qx PASS'
        check "the version is printed" 'printf "%s\n" "$out" | grep -q "Claude Code: 9.9.9"'
    else
        check "$mode fails" '[ $code -ne 0 ] && printf "%s\n" "$out" | grep -q "^FAIL"'
    fi
done
out=$(STUB_REFUSE=1 CANARY_FAKE=pass "$CANARY" --bin "$T/app" 2>&1); code=$?
check "an app that won't give its command fails" '[ $code -ne 0 ] && printf "%s\n" "$out" | grep -q "^FAIL: the app"'

out=$(CANARY_FAKE=pass CLAUDECODE=1 CLAUDE_CODE_USE_BEDROCK=0 CLAUDE_CODE_OAUTH_TOKEN=tok-value CLAUDE_CANARY_NEW=hunter2 "$CANARY" --bin "$T/app" 2>&1)
check "a new CLAUDE* name is listed" 'printf "%s\n" "$out" | grep -q "CLAUDE_CANARY_NEW"'
check "never a value" '! printf "%s\n" "$out" | grep -q -e hunter2 -e tok-value'
check "not the dropped or kept ones" '! printf "%s\n" "$out" | grep -q -e "CLAUDECODE" -e "CLAUDE_CODE_USE_BEDROCK" -e "CLAUDE_CODE_OAUTH_TOKEN"'

# The shape: names and fields, the few status values, never ids or text.
out=$(CANARY_FAKE=pass "$CANARY" --bin "$T/app" --shape "$T/shape.jsonl" 2>&1); code=$?
check "--shape still passes" '[ $code -eq 0 ]'
check "the shape is written" '[ -s "$T/shape.jsonl" ]'
check "it keeps the kinds and statuses" 'grep -q "\"subtype\": \"init\"" "$T/shape.jsonl" && grep -q "\"status\": \"connected\"" "$T/shape.jsonl" && grep -q "\"apiKeySource\": \"none\"" "$T/shape.jsonl"'
check "never an id, a session or text" '! grep -q -e "\"t1\"" -e "sess-secret" -e "DONE-text" -e "/Users/" "$T/shape.jsonl"'
check "the sign-in is reported" 'printf "%s\n" "$out" | grep -q "^Sign-in: worked"'
check "never an id or hash used as a key" '! grep -q -e "toolu_01SecretKeyAb2Cd" -e "264d05e766ec" "$T/shape.jsonl"'
check "field names with a digit stay" 'grep -q "ephemeral_5m_input_tokens" "$T/shape.jsonl"'
# Sign-in comes from whether the model answered, not from the result.
out=$(CANARY_FAKE=cut "$CANARY" --bin "$T/app" 2>&1)
check "a turn cut off after the model answered: sign-in worked" 'printf "%s\n" "$out" | grep -q "^Sign-in: worked" && printf "%s\n" "$out" | grep -q "^FAIL"'
out=$(CANARY_FAKE=no_answer "$CANARY" --bin "$T/app" 2>&1)
check "no answer from the model: sign-in not working" 'printf "%s\n" "$out" | grep -q "^Sign-in: didn"'

after=$(ls "$RUNS" | grep -c '^lsk-canary\.' || true)
check "nothing left behind" '[ "$after" -eq "$before" ]'
rm -rf "$T"
[ $fails -eq 0 ] && echo "all passed" || { echo "$fails failed"; exit 1; }
