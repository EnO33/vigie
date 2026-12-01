#!/usr/bin/env bash
# Tests of the "pass with no effect" safeguard of factory/orchestrator.sh.
#   bash factory/orchestrator-stall.test.sh
# An agent pass that changes neither the state, the labels nor the PR head of its target sets
# that target aside for STALL_HOURS hours: selection moves on to the next candidate instead of looping.
# Fake gh: issues as JSON in $FAKE/issues/<n>.json; fake claude: effect chosen per test.
set -uo pipefail

ORCH="$(cd "$(dirname "$0")" && pwd)/orchestrator.sh"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT
export FAKE="$TMP/fake"
mkdir -p "$TMP/bin" "$FAKE/issues"
failures=0

cat >"$TMP/bin/gh" <<'EOF'
#!/usr/bin/env bash
arg_after() { local prev="" a; for a in "${@:2}"; do [ "$prev" = "$1" ] && printf '%s' "$a"; prev="$a"; done; }
expr="$(arg_after --jq "$@")"; expr="${expr:-.}"
all() { cat "$FAKE"/issues/*.json 2>/dev/null | jq -s .; }
path=""; for a in "$@"; do case "$a" in repos/*) path="${a%%\?*}"; break ;; esac; done
case "$1 $2" in
  "api graphql") cat "$FAKE/closed-count" ;;  # number of closed issues (the real gh's --jq applied)
  "api "*)
    case "$path" in
      */timeline) n="${path%/timeline}"; jq -r "$expr" "$FAKE/timeline-${n##*/}.json" 2>/dev/null ;;
      */issues/*) jq -r "$expr" "$FAKE/issues/${path##*/}.json" ;;
      */pulls/*)  jq -r "$expr" "$FAKE/issues/${path##*/}.json" ;;
    esac ;;
  "pr edit")
    f="$FAKE/issues/$3.json"; prev=""
    for a in "$@"; do
      case "$prev" in
        --remove-label) jq --arg l "$a" '.labels |= map(select(.name != $l))' "$f" >"$f.tmp" && mv "$f.tmp" "$f" ;;
        --add-label) jq --arg l "$a" '.labels += [{name: $l}]' "$f" >"$f.tmp" && mv "$f.tmp" "$f" ;;
      esac
      prev="$a"
    done ;;
  "pr comment") arg_after --body "$@" >"$FAKE/comment-$3" ;;
  "issue list"|"pr list")
    if [ "$1" = pr ]; then kind='select(.pull_request != null)'; else kind='select(.pull_request == null)'; fi
    data="$(all | jq "[.[] | $kind]")"
    [ "$(arg_after --state "$@")" = all ] || data="$(jq '[.[] | select(.state == "open")]' <<<"$data")"
    [ -z "$(arg_after --author "$@")" ] || data='[]'
    prev=""
    for a in "$@"; do
      [ "$prev" = --label ] && data="$(jq --arg l "$a" '[.[] | select([.labels[].name] | index($l))]' <<<"$data")"
      prev="$a"
    done
    jq -r "$expr" <<<"$data" ;;
esac
EOF
# Fake claude: records "<agent> <target>"; effect "touch" = adds a label to the target.
cat >"$TMP/bin/claude" <<'EOF'
#!/usr/bin/env bash
prompt="" agent=""
while [ $# -gt 0 ]; do case "$1" in -p) prompt="$2"; shift 2 ;; --agent) agent="$2"; shift 2 ;; *) shift ;; esac; done
target="$(grep -oE '#[0-9]+' <<<"$prompt" | head -n 1 | tr -d '#')"
echo "$agent ${target:-plan}" >>"$FAKE/runs"
if [ "$(cat "$FAKE/effect" 2>/dev/null)" = touch ]; then
  if [ -n "$target" ]; then
    f="$FAKE/issues/$target.json"; jq '.labels += [{name: "touched"}]' "$f" >"$f.tmp" && mv "$f.tmp" "$f"
  else
    jq -n '{number: 99, state: "open", pull_request: null, labels: [{name: "type:epic"}, {name: "status:backlog"}], sub_issues_summary: {total: 0}}' >"$FAKE/issues/99.json"
  fi
fi
exit "${FAKE_CLAUDE_RC:-0}"
EOF
chmod +x "$TMP/bin/gh" "$TMP/bin/claude"
export PATH="$TMP/bin:$PATH"

issue() {  # issue <n> <labels…>
  local n="$1"; shift
  jq -n --argjson n "$n" '{number: $n, state: "open", pull_request: null, sub_issues_summary: {total: 0},
    labels: [$ARGS.positional[] | {name: .}]}' --args "$@" >"$FAKE/issues/$n.json"
}
issue 23 type:chore status:ready prio:p1
issue 30 type:story status:ready prio:p2

export REPO=test/vigie GIT_AUTHOR_EMAIL=t@example.invalid LOG_DIR="$TMP/logs" STATE_DIR="$TMP/state" \
  WORKDIR="$TMP" BACKOFF_SECONDS=0 NTFY_TOPIC=""
# shellcheck source=orchestrator.sh
source "$ORCH"
set +e
# Out of scope here: Git sync, finished epics, weekly missions; notify is recorded.
sync_main() { :; }
close_finished_epics() { :; }
weekly_due() { return 1; }
notify() { echo "$1 | ${5:-}" >>"$FAKE/notifs"; }  # title | message

expect() { if [ "$2" = "$3" ]; then echo "ok   $1"; else echo "FAIL $1: \"$3\", expected \"$2\""; failures=$((failures + 1)); fi; }
runs() { paste -sd, "$FAKE/runs" 2>/dev/null; }
notifs() { grep -c . "$FAKE/notifs" 2>/dev/null || echo 0; }
reset_runs() { rm -f "$FAKE/runs" "$FAKE/notifs"; }

# --- passes with no effect: each target runs once, then selection moves on to the next one
echo none >"$FAKE/effect"
for _ in 1 2 3 4; do tick >/dev/null 2>&1; done
expect "4 ticks with no effect: #23, then #30, then planning, then nothing" \
  "developer 23,developer 30,product-owner plan" "$(runs)"
expect "one \"no effect\" notification per set-aside target" 3 "$(grep -c 'had no effect' "$FAKE/notifs")"
grep -q "^The factory is idle" "$FAKE/notifs" && echo "ok   4th tick with no work: \"idle\" notification" \
  || { echo "FAIL 4th tick with no work: no \"idle\" notification"; failures=$((failures + 1)); }
grep -q "Agent developer had no effect on #23" "$FAKE/notifs" && echo "ok   notification naming the agent and the target" \
  || { echo "FAIL notification without agent or target"; failures=$((failures + 1)); }

# --- the target changes state (the board relabels it): picked up again
reset_runs
issue 23 type:chore status:ready prio:p1 area:factory
tick >/dev/null 2>&1
expect "state changed outside an agent: #23 picked up again" "developer 23" "$(runs)"

# --- 24 h elapsed: picked up again
reset_runs
read -r _ fp <"$STATE_DIR/stalled-30"
echo "$(( $(date -u +%s) - 25 * 3600 )) $fp" >"$STATE_DIR/stalled-30"
tick >/dev/null 2>&1
expect "set-aside expired: #30 picked up again" "developer 30" "$(runs)"

# --- pass with an effect: not set aside, no notification
reset_runs; rm -f "$STATE_DIR"/stalled-*
echo touch >"$FAKE/effect"
tick >/dev/null 2>&1
expect "pass with an effect: agent run" "developer 23" "$(runs)"
[ ! -f "$STATE_DIR/stalled-23" ] && echo "ok   pass with an effect: not set aside" \
  || { echo "FAIL pass with an effect set aside"; failures=$((failures + 1)); }
expect "pass with an effect: no \"no effect\" notification" 0 "$(notifs)"

# --- failed agent (usage limit): not set aside
reset_runs; rm -f "$STATE_DIR"/stalled-*
echo none >"$FAKE/effect"
FAKE_CLAUDE_RC=1 tick >/dev/null 2>&1
[ ! -f "$STATE_DIR/stalled-23" ] && echo "ok   failed agent: not set aside" \
  || { echo "FAIL failed agent set aside"; failures=$((failures + 1)); }

# --- endless review: on the 4th pass through status:changes-requested, the PR is blocked
reset_runs; rm -f "$FAKE"/issues/*.json "$STATE_DIR"/stalled-*
jq -n '{number: 40, state: "open", pull_request: {}, sub_issues_summary: {total: 0},
  labels: [{name: "status:changes-requested"}]}' >"$FAKE/issues/40.json"
timeline() {  # timeline <n>: n passes through status:changes-requested, plus another label
  jq -n --argjson n "$1" '[range($n) | {event: "labeled", label: {name: "status:changes-requested"}}]
    + [{event: "labeled", label: {name: "status:in-review"}}, {event: "commented"}]' >"$FAKE/timeline-40.json"
}
timeline 3
tick >/dev/null 2>&1
expect "3 passes: the developer fixes the PR" "developer 40" "$(runs)"
reset_runs; rm -f "$STATE_DIR"/stalled-*
timeline 4
tick >/dev/null 2>&1
expect "4th pass: no more developer" "" "$(runs)"
expect "4th pass: PR in status:blocked, without status:changes-requested" "status:blocked" \
  "$(jq -r '[.labels[].name] | join(",")' "$FAKE/issues/40.json")"
grep -q "PR #40: 4 review rounds without agreement" "$FAKE/notifs" 2>/dev/null \
  && echo "ok   4th pass: notification \"PR #40: 4 review rounds without agreement\"" \
  || { echo "FAIL 4th pass: notification missing"; failures=$((failures + 1)); }
[ -s "$FAKE/comment-40" ] && echo "ok   4th pass: comment on the PR" \
  || { echo "FAIL 4th pass: no comment"; failures=$((failures + 1)); }
reset_runs
tick >/dev/null 2>&1
case "$(runs)" in *"developer 40"*) echo "FAIL blocked PR picked up at the next tick"; failures=$((failures + 1)) ;;
  *) echo "ok   blocked PR: not picked up at the next tick" ;; esac

# --- wake-up: a closed issue (merge or manual) releases set-aside targets, except "plan"
stall_now() { local k; for k in "$@"; do echo "$(date -u +%s) x" >"$STATE_DIR/stalled-$k"; done; }
stalled_keys() { ls "$STATE_DIR" | sed -n 's/^stalled-//p' | sort | paste -sd' ' -; }
rm -f "$STATE_DIR"/stalled-* "$STATE_DIR/closed-issues"
stall_now 19 20 plan
echo 12 >"$FAKE/closed-count"; wake_on_closed_issues
expect "first count: nothing released" "19 20 plan" "$(stalled_keys)"
wake_on_closed_issues
expect "same number of closed issues: nothing released" "19 20 plan" "$(stalled_keys)"
echo 13 >"$FAKE/closed-count"; wake_on_closed_issues
expect "one more closed issue: set-aside targets released, except \"plan\"" "plan" "$(stalled_keys)"
echo error >"$FAKE/closed-count"; stall_now 19; wake_on_closed_issues
expect "unreadable count: nothing released" "19 plan" "$(stalled_keys)"

# --- idle factory: one notification per change of the list of set-aside targets
rm -f "$FAKE/notifs" "$STATE_DIR"/stalled-* "$STATE_DIR/idle-list"
stall_now 20 19
notify_idle; notify_idle
expect "idle: a single notification for the same list" 1 "$(notifs)"
grep -qE "^The factory is idle: #19, #20 set aside until (tomorrow )?[0-9]{2}:[0-9]{2} UTC" "$FAKE/notifs" \
  && echo "ok   idle: \"#19, #20 set aside until HH:MM UTC\"" \
  || { echo "FAIL idle: title \"$(head -n 1 "$FAKE/notifs")\""; failures=$((failures + 1)); }
stall_now 23; notify_idle
expect "idle: new notification when the list changes" 2 "$(notifs)"
for k in 19 20 23; do echo "$(( $(date -u +%s) - 25 * 3600 )) x" >"$STATE_DIR/stalled-$k"; done
notify_idle
expect "idle: set-aside targets expired, empty list, no notification" 2 "$(notifs)"
rm -f "$FAKE/notifs" "$STATE_DIR/last-heartbeat"; stall_now 19
heartbeat
grep -qE "Idle: #19 set aside until (tomorrow )?[0-9]{2}:[0-9]{2} UTC" "$FAKE/notifs" \
  && echo "ok   heartbeat: set-aside targets" \
  || { echo "FAIL heartbeat: \"$(cat "$FAKE/notifs")\""; failures=$((failures + 1)); }

echo
if [ "$failures" -eq 0 ]; then echo "✓ no-effect safeguard: all tests pass"
else echo "✗ no-effect safeguard: $failures failure(s)"; exit 1; fi
