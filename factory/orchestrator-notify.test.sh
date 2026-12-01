#!/usr/bin/env bash
# Tests of the ntfy notifications of factory/orchestrator.sh.
#   bash factory/orchestrator-notify.test.sh
# Fake curl, gh and claude: we check the headers sent, a single notification per pause
# transition, that an unreachable ntfy breaks nothing, and that agents do not see ntfy.
set -uo pipefail

ORCH="$(cd "$(dirname "$0")" && pwd)/orchestrator.sh"
ORIG_PATH="$PATH"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT
export FAKE="$TMP/fake"
mkdir -p "$TMP/bin" "$FAKE" "$TMP/work/factory"
failures=0

# Fake curl: one call = files argv.N, headers.N (including "-H @file"), url.N, body.N.
cat >"$TMP/bin/curl" <<'EOF'
#!/usr/bin/env bash
n=$(( $(cat "$FAKE/n" 2>/dev/null || echo 0) + 1 )); echo "$n" >"$FAKE/n"
printf '%s\n' "$*" >"$FAKE/argv.$n"
: >"$FAKE/headers.$n"
while [ $# -gt 0 ]; do
  case "$1" in
    -H) if [ "${2#@}" != "$2" ]; then cat "${2#@}" >>"$FAKE/headers.$n"
        else printf '%s\n' "$2" >>"$FAKE/headers.$n"; fi; shift 2 ;;
    --data-binary) printf '%s' "$2" >"$FAKE/body.$n"; shift 2 ;;
    -m|-o|-w) shift 2 ;;
    -*) shift ;;
    *) printf '%s' "$1" >"$FAKE/url.$n"; shift ;;
  esac
done
printf '%s' "${FAKE_CURL_CODE:-200}"
exit "${FAKE_CURL_RC:-0}"
EOF
# Fake gh: final answers (the real gh's --jq is assumed to be applied), except for the list of
# PRs with labels: PR 7, labels kept in $FAKE/labels.7 and modified by "gh pr edit".
cat >"$TMP/bin/gh" <<'EOF'
#!/usr/bin/env bash
arg_after() { local prev="" a; for a in "${@:2}"; do [ "$prev" = "$1" ] && printf '%s' "$a"; prev="$a"; done; }
case "$*" in
  *"pr list"*"--json number,labels"*)
    data="$(jq -R . "$FAKE/labels.7" 2>/dev/null | jq -s '[{number: 7, labels: map({name: .})}]')"
    prev=""
    for a in "$@"; do  # --label: AND filter, like the real gh
      [ "$prev" = --label ] && data="$(jq --arg l "$a" '[.[] | select([.labels[].name] | index($l))]' <<<"$data")"
      prev="$a"
    done
    jq -r "$(arg_after --jq "$@")" <<<"$data" ;;
  "pr edit"*)
    prev=""
    for a in "$@"; do
      case "$prev" in
        --remove-label) { grep -vxF "$a" "$FAKE/labels.7" 2>/dev/null || true; } >"$FAKE/labels.tmp"
                        mv "$FAKE/labels.tmp" "$FAKE/labels.7" ;;
        --add-label) echo "$a" >>"$FAKE/labels.7" ;;
      esac
      prev="$a"
    done ;;
  "pr comment"*) arg_after --body "$@" >"$FAKE/comment" ;;
  "pr merge"*)
    if [ "${FAKE_MERGE_RC:-0}" != 0 ]; then
      echo "GraphQL: Pull request is not mergeable (mergePullRequest) token ghp_FAKEtoken1234567890abcdef" >&2
      exit 1
    fi ;;
  *"issue view"*"--json labels"*) printf 'status:in-review\n' ;;  # status:* labels of the closed issue
  "issue edit"*) echo "$*" >>"$FAKE/issue-edits" ;;
  *"issue list"*"--label area:factory"*)  # JSON issues: the orchestrator's --jq filter applies
    jq -r "$(arg_after --jq "$@")" "$FAKE/wait-factory.json" 2>/dev/null ;;
  *"issue list"*"--label board"*) cat "$FAKE/wait-board" 2>/dev/null ;;
  *"--label factory:halt"*) c="$(cat "$FAKE/halt")"; [ "$c" = error ] && exit 1; echo "$c" ;;
  *"--label type:report"*) echo "https://github.com/test/vigie/issues/5" ;;
  *"pr list"*"--state merged"*) echo 2 ;;
  *"pr list"*"--state open"*) echo 3 ;;
  *"pr view"*mergeStateStatus*)  # BLOCKED for the first FAKE_BLOCKED_POLLS checks, then CLEAN
    n="$(cat "$FAKE/state-polls" 2>/dev/null || echo 0)"; n=$((n + 1)); echo "$n" >"$FAKE/state-polls"
    if [ "$n" -le "${FAKE_BLOCKED_POLLS:-0}" ]; then echo BLOCKED; else echo CLEAN; fi ;;
  *"pr view"*headRefOid*) echo abc123 ;;
  *"pr view"*"--json title"*) echo "fix: PR title" ;;
  *"pr view"*"--json body"*) echo "Closes #2" ;;
  *) exit 0 ;;
esac
EOF
# Fake claude: records the ntfy variables it sees.
cat >"$TMP/bin/claude" <<'EOF'
#!/usr/bin/env bash
echo "${NTFY_TOPIC-absent}|${NTFY_TOKEN-absent}" >"$FAKE/claude-env"
exit "${FAKE_CLAUDE_RC:-0}"
EOF
chmod +x "$TMP/bin/curl" "$TMP/bin/gh" "$TMP/bin/claude"
export PATH="$TMP/bin:$PATH"

export REPO=test/vigie GIT_AUTHOR_EMAIL=t@example.invalid LOG_DIR="$TMP/logs" STATE_DIR="$TMP/state" \
  WORKDIR="$TMP/work" BACKOFF_SECONDS=0 MERGE_WAIT_SECONDS=0 NTFY_URL="https://ntfy.example/" NTFY_TOPIC="vigie-test"
unset NTFY_TOKEN
# shellcheck source=orchestrator.sh
source "$ORCH"
set +e  # orchestrator.sh enables set -e: the test handles its own failures.

calls() { cat "$FAKE/n" 2>/dev/null || echo 0; }
reset() { rm -f "$FAKE"/*; }
ok() { echo "ok   $1"; }
ko() { echo "FAIL $1"; failures=$((failures + 1)); }
expect() { if [ "$2" = "$3" ]; then ok "$1"; else ko "$1: \"$3\", expected \"$2\""; fi; }
has_header() { grep -qxF "$2" "$FAKE/headers.$1"; }

# --- disabled without a topic
reset; NTFY_TOPIC="" notify "x" default rocket
expect "empty NTFY_TOPIC: nothing sent" 0 "$(calls)"

# --- headers, URL, body, token kept out of the arguments
reset; NTFY_TOKEN="tk_secret_test" notify "Red gates: PR #7" high x "https://github.com/test/vigie/pull/7" "Sent back."
expect "one send" 1 "$(calls)"
for h in "Title: Red gates: PR #7" "Priority: high" "Tags: x" "Click: https://github.com/test/vigie/pull/7" \
         "Authorization: Bearer tk_secret_test"; do
  if has_header 1 "$h"; then ok "header \"$h\""; else ko "header \"$h\" missing"; fi
done
expect "URL = NTFY_URL/NTFY_TOPIC" "https://ntfy.example/vigie-test" "$(cat "$FAKE/url.1")"
expect "message body" "Sent back." "$(cat "$FAKE/body.1")"
if grep -q tk_secret_test "$FAKE/argv.1"; then ko "the token appears in curl's arguments"
else ok "token absent from curl's arguments"; fi

# --- without a token or a link: neither Authorization nor Click; body = title
reset; notify "Factory started" default rocket
if grep -qE '^(Authorization|Click):' "$FAKE/headers.1"; then ko "Authorization or Click sent for no reason"
else ok "without a token or a link: neither Authorization nor Click"; fi
expect "default body = title" "Factory started" "$(cat "$FAKE/body.1")"

# --- pause: a single notification per transition
reset; echo 1 >"$FAKE/halt"
r=""; for _ in 1 2 3; do halt_gate; r="$r$?"; done
expect "halt open: pause on every tick" "000" "$r"
expect "halt open: a single notification" 1 "$(calls)"
has_header 1 "Title: Factory paused" && ok "title \"Factory paused\"" || ko "pause title"
echo 0 >"$FAKE/halt"
r=""; for _ in 1 2 3; do halt_gate; r="$r$?"; done
expect "halt lifted: resume on every tick" "111" "$r"
expect "halt lifted: a single extra notification" 2 "$(calls)"
has_header 2 "Title: Factory resumed" && ok "title \"Factory resumed\"" || ko "resume title"
echo error >"$FAKE/halt"
halt_gate; expect "unreadable state: pause as a precaution" 0 "$?"
expect "unreadable state: no notification" 2 "$(calls)"

# --- unreachable ntfy: notify still succeeds, under set -e, and logs without the topic
reset
out="$( (set -e; FAKE_CURL_RC=7 FAKE_CURL_CODE=000 notify "t" high warning; echo "next") 2>&1 )"
case "$out" in *next*) ok "failing curl (code 7): the rest runs" ;; *) ko "failing curl breaks the caller" ;; esac
case "$out" in *"not sent"*) ok "failure logged" ;; *) ko "failure not logged" ;; esac
case "$out" in *vigie-test*|*ntfy.example*) ko "the failure log exposes the URL or the topic" ;; *) ok "failure log without URL or topic" ;; esac
out="$( (set -e; FAKE_CURL_CODE=500 notify "t" high warning; echo "next") 2>&1 )"
case "$out" in *next*"not sent"*|*"not sent"*next*) ok "HTTP 500: logged, the rest runs" ;; *) ko "HTTP 500 mishandled" ;; esac
out="$( (set -e; PATH="$ORIG_PATH" NTFY_URL="http://127.0.0.1:9" notify "t" high warning; echo "next") 2>&1 )"
case "$out" in *next*) ok "real curl, closed port: the rest runs" ;; *) ko "unreachable real curl breaks the caller" ;; esac

# --- agents: neither NTFY_TOPIC nor NTFY_TOKEN; failure = high notification
reset; NTFY_TOKEN="tk_secret_test" run_agent developer "Mission: test." >/dev/null
expect "agent: ntfy variables removed" "absent|absent" "$(cat "$FAKE/claude-env")"
expect "successful agent: no notification" 0 "$(calls)"
reset; FAKE_CLAUDE_RC=1 run_agent developer "Mission: test." >/dev/null
expect "failed agent: one notification" 1 "$(calls)"
has_header 1 "Priority: high" && ok "failed agent: high priority" || ko "failed agent: priority"

# --- merge and gates (fake gates.sh in WORKDIR)
printf '#!/usr/bin/env bash\necho x >>"$FAKE/gates-runs"\nexit "${FAKE_GATES_RC:-0}"\n' \
  >"$TMP/work/factory/gates.sh"
reset; merge_if_green 7 >/dev/null
expect "PR merged: one notification" 1 "$(calls)"
has_header 1 "Click: https://github.com/test/vigie/pull/7" && ok "PR merged: link to the PR" || ko "PR merged: link"
grep -qF -- "issue edit 2 --repo test/vigie --remove-label status:in-review" "$FAKE/issue-edits" 2>/dev/null \
  && ok "PR merged: status:* labels removed from the closed issue (#2)" \
  || ko "PR merged: status:* labels of #2 not removed (\"$(cat "$FAKE/issue-edits" 2>/dev/null)\")"

# --- merge waits until GitHub reports a mergeable state (status just posted), within a bound
reset; FAKE_BLOCKED_POLLS=2 merge_if_green 7 >/dev/null
expect "merge wait: state checked until CLEAN" 3 "$(cat "$FAKE/state-polls")"
expect "merge wait: then merged" 1 "$(calls)"
has_header 1 "Title: PR #7 merged" && ok "merge wait: merged notification" || ko "merge wait: notification"
reset; FAKE_BLOCKED_POLLS=99 MERGE_WAIT_TRIES=3 merge_if_green 7 >/dev/null
expect "merge wait: bounded number of checks" 3 "$(cat "$FAKE/state-polls")"
has_header 1 "Title: PR #7 merged" && ok "merge wait: merge attempted past the bound" \
  || ko "merge wait: no merge past the bound"

# --- merge refused by GitHub: blocked, commented, notified, and not picked up at the next tick
reset; printf '%s\n' status:in-review review:approved security:approved >"$FAKE/labels.7"
expect "PR approved twice: merge candidate" 7 "$(first_fully_approved_pr)"
for _ in 1 2; do
  n="$(first_fully_approved_pr)"
  [ -z "$n" ] || FAKE_MERGE_RC=1 merge_if_green "$n" >/dev/null 2>&1
done
expect "merge refused: gates run only once in two ticks" 1 "$(grep -c x "$FAKE/gates-runs")"
expect "merge refused: remaining labels" "status:blocked" "$(sort "$FAKE/labels.7" | paste -sd, -)"
expect "merge refused: no longer picked up by the reviewer" "" "$(first_in_review_missing review:approved)"
case "$(cat "$FAKE/comment")" in *"not mergeable"*) ok "comment: gh pr merge output" ;;
  *) ko "comment without the gh pr merge output" ;; esac
if grep -q ghp_FAKEtoken "$FAKE/comment"; then ko "comment: GitHub token not masked"
else ok "comment: GitHub token masked"; fi
expect "merge refused: one notification" 1 "$(calls)"
[ ! -s "$FAKE/issue-edits" ] && ok "merge refused: issue labels untouched" || ko "merge refused: issue labels modified"
has_header 1 "Title: Merge refused: PR #7" && has_header 1 "Priority: high" \
  && has_header 1 "Click: https://github.com/test/vigie/pull/7" \
  && ok "merge refused: title, high, link" || ko "merge refused: headers"

reset; FAKE_GATES_RC=1 merge_if_green 7 >/dev/null
expect "red gates: one notification" 1 "$(calls)"
has_header 1 "Priority: high" && ok "red gates: high priority" || ko "red gates: priority"

# --- weekly report (low, link) and daily heartbeat (min, once a day)
reset; notify_weekly_report
has_header 1 "Priority: low" && has_header 1 "Click: https://github.com/test/vigie/issues/5" \
  && ok "weekly report: low + link" || ko "weekly report"
reset; rm -f "$STATE_DIR/last-heartbeat"; heartbeat; heartbeat
expect "heartbeat: once a day" 1 "$(calls)"
has_header 1 "Priority: min" && ok "heartbeat: min priority" || ko "heartbeat: priority"
case "$(cat "$FAKE/body.1")" in *"Merges (24 h): 2"*"Open PRs: 3"*) ok "heartbeat: merges and open PRs" ;;
  *) ko "heartbeat: content \"$(cat "$FAKE/body.1")\"" ;; esac

# --- the factory is waiting for the board: one notification per change of the list, and heartbeat
# factory_issues "<n> [labels…]" …: open area:factory issues, in gh's JSON format.
factory_issues() {
  local spec
  for spec in "$@"; do
    set -- $spec  # intended splitting: number, then labels
    jq -n --argjson n "$1" '{number: $n, labels: ([$ARGS.positional[] | {name: .}] + [{name: "area:factory"}])}' \
      --args "${@:2}"
  done | jq -s . >"$FAKE/wait-factory.json"
}
reset; rm -f "$STATE_DIR/board-waiting"
factory_issues 28 13; echo 28 >"$FAKE/wait-board"
notify_board_waiting; notify_board_waiting
expect "waiting for the board: a single notification for the same list" 1 "$(calls)"
has_header 1 "Title: The factory is waiting for the board: #13, #28" && ok "waiting for the board: sorted list without duplicates" \
  || ko "waiting for the board: title \"$(grep '^Title:' "$FAKE/headers.1")\""
factory_issues 13 "23 status:blocked" "30 status:ready" "31 status:in-progress"; : >"$FAKE/wait-board"
notify_board_waiting
expect "waiting for the board: new notification when the list changes" 2 "$(calls)"
has_header 2 "Title: The factory is waiting for the board: #13" \
  && ok "waiting for the board: area:factory with a status:* (blocked, ready, in-progress) excluded" \
  || ko "waiting for the board: title \"$(grep '^Title:' "$FAKE/headers.2")\""
factory_issues
notify_board_waiting
expect "waiting for the board: empty list, no notification" 2 "$(calls)"
reset; rm -f "$STATE_DIR/last-heartbeat"; factory_issues 13 28; heartbeat
case "$(cat "$FAKE/body.1")" in *"Waiting for the board: #13, #28."*) ok "heartbeat: issues waiting for the board" ;;
  *) ko "heartbeat without the board wait: \"$(cat "$FAKE/body.1")\"" ;; esac

echo
if [ "$failures" -eq 0 ]; then echo "✓ ntfy notifications: all tests pass"
else echo "✗ ntfy notifications: $failures failure(s)"; exit 1; fi
