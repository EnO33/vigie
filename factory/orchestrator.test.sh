#!/usr/bin/env bash
# Tests of the ready-work selection in factory/orchestrator.sh.
#   bash factory/orchestrator.test.sh
# A fake gh applies the --label flags (with AND, like gh) and then the --jq filter on a fixed set
# of issues: we check the pick-up order and the WIP counter.
set -uo pipefail

ORCH="$(cd "$(dirname "$0")" && pwd)/orchestrator.sh"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT
failures=0

mkdir -p "$TMP/bin"
cat >"$TMP/bin/gh" <<'EOF'
#!/usr/bin/env bash
# Fake gh: "gh issue list … --label A --label B --jq EXPR" on $GH_FIXTURE.
labels=(); expr='.'; path=""; cmd="$1"
while [ $# -gt 0 ]; do
  case "$1" in
    --label) labels+=("$2"); shift 2 ;;
    --jq) expr="$2"; shift 2 ;;
    repos/*) path="$1"; shift ;;
    *) shift ;;
  esac
done
# "gh api repos/o/r/issues/N": the issue (or PR) N of the fixture, 404 (exit 1) if absent.
if [ "$cmd" = api ]; then
  one="$(jq --argjson n "${path##*/}" '[.[] | select(.number == $n)][0]' "$GH_FIXTURE")"
  [ "$one" != null ] || exit 1
  jq -r "$expr" <<<"$one"; exit
fi
data="$(cat "$GH_FIXTURE")"
for l in "${labels[@]}"; do
  data="$(jq --arg l "$l" '[.[] | select([.labels[].name] | index($l))]' <<<"$data")"
done
jq -r "$expr" <<<"$data"
EOF
chmod +x "$TMP/bin/gh"

# Open issues: number, then labels.
issue() { local n="$1"; shift; jq -n --argjson n "$n" '{number: $n, labels: [$ARGS.positional[] | {name: .}]}' --args "$@"; }
{
  issue 9  type:story status:ready prio:p1
  issue 10 type:story status:ready prio:p1
  issue 11 type:bug   status:ready prio:p0
  issue 12 type:chore status:ready prio:p2
  issue 13 type:epic  status:ready prio:p0
  issue 14 type:bug   status:ready prio:p0 board
  issue 15 type:story status:backlog prio:p0
  issue 16 type:story status:ready
  issue 20 type:chore status:in-progress prio:p1
  issue 21 type:epic  status:in-progress prio:p1
  issue 22 type:story status:in-progress prio:p1 board
  # Split parent (#649): a chore in progress with sub-issues is not work in progress.
  issue 23 type:chore status:in-progress prio:p1 | jq '. + {sub_issues_summary: {total: 2, completed: 0}}'
} | jq -s . >"$TMP/issues.json"
export GH_FIXTURE="$TMP/issues.json"
export PATH="$TMP/bin:$PATH"

export REPO=test/vigie GIT_AUTHOR_EMAIL=t@example.invalid LOG_DIR="$TMP/logs" STATE_DIR="$TMP/state"
# shellcheck source=orchestrator.sh
source "$ORCH"
set +e  # orchestrator.sh enables set -e: the test handles its own failures.

expect_eq() {
  if [ "$2" = "$3" ]; then echo "ok   $1: $3"
  else echo "FAIL $1: \"$3\", expected \"$2\""; failures=$((failures + 1)); fi
}

# Pick-up order: remove each chosen issue and ask again.
order=""
for _ in 1 2 3 4 5 6 7; do
  n="$(next_ready_story)"
  [ -n "$n" ] || break
  order="$order $n"
  jq --argjson n "$n" '[.[] | select(.number != $n)]' "$GH_FIXTURE" >"$TMP/next.json"
  mv "$TMP/next.json" "$GH_FIXTURE"
done
expect_eq "order (p0 bug, p1 stories by number, p2 chore, no priority; neither epic nor board)" \
  "11 9 10 12 16" "${order# }"

expect_eq "WIP: in-progress story/chore/bug, excluding epic, board and split parent" "1" "$(wip_count)"

# Dependabot PRs: the steward goes over the same head only once per UTC day.
pr() { jq -n --argjson n "$1" --arg h "$2" '{number: $n, headRefOid: $h, labels: [$ARGS.positional[] | {name: .}]}' --args "${@:3}"; }
{ pr 22 aaa type:chore; pr 23 ccc type:chore review:approved security:approved; } | jq -s . >"$GH_FIXTURE"
triage_tick() {  # same sequence as tick(): pick, mark, (run the steward)
  local n head
  read -r n head <<<"$(next_dependabot_pr)" || true
  [ -z "$n" ] || mark_steward_seen "$n" "$head"
  echo "$n"
}
runs="$(triage_tick) $(triage_tick) $(triage_tick)"
expect_eq "same head, same day: a single pass in three ticks (approved PR ignored)" "22" "$(echo $runs)"
{ pr 22 bbb type:chore; pr 23 ccc type:chore review:approved security:approved; } | jq -s . >"$GH_FIXTURE"
expect_eq "Dependabot updates the PR: new pass" "22" "$(triage_tick)"
expect_eq "then nothing more on the same day" "" "$(triage_tick)"
echo "bbb 2000-01-01" >"$STATE_DIR/steward-pr22"
expect_eq "next day, same head: re-check" "22" "$(triage_tick)"

# Backlog triage by the product-owner: at most every TRIAGE_HOURS, only if there is untriaged work
# (story/chore/bug in status:backlog or without any status:*), never an epic, a report or a board issue.
due() { if backlog_triage_due; then echo due; else echo no; fi; }
{
  issue 30 type:epic status:backlog
  issue 31 type:report
  issue 32 type:chore status:backlog board
  issue 33 type:story status:ready
  issue 36 type:chore area:factory
} | jq -s . >"$GH_FIXTURE"
expect_eq "nothing to triage (epic, report, board, ready, factory): not due" "no" "$(due)"
{ issue 34 type:chore status:backlog; } | jq -s . >"$GH_FIXTURE"
expect_eq "backlog chore: due" "due" "$(due)"
{ issue 35 type:bug prio:p1; } | jq -s . >"$GH_FIXTURE"
expect_eq "bug without any status: due" "due" "$(due)"
mark_backlog_triaged
expect_eq "just triaged: not due" "no" "$(due)"
echo "$(( $(date -u +%s) - TRIAGE_HOURS * 3600 + 600 ))" >"$STATE_DIR/last-triage"
expect_eq "triaged less than TRIAGE_HOURS ago: not due" "no" "$(due)"
echo "$(( $(date -u +%s) - TRIAGE_HOURS * 3600 - 60 ))" >"$STATE_DIR/last-triage"
expect_eq "triaged more than TRIAGE_HOURS ago: due again (same day)" "due" "$(due)"
echo "2000-01-01" >"$STATE_DIR/last-triage"
expect_eq "old date stamp (previous format): due" "due" "$(due)"


# Worktree sweep: an agent worktree goes once its issue or PR is closed; an unknown number (API
# error) is kept; a name without a number goes after WT_IDLE_HOURS without change.
export WT_DIR="$TMP/wt"
mkdir -p "$WT_DIR"/{40,41,rev42,43,scratch,fresh}/target
touch -d '3 days ago' "$WT_DIR/scratch"
st() { jq -n --argjson n "$1" --arg s "$2" '{number: $n, state: $s, labels: []}'; }
{ st 40 closed; st 41 open; st 42 closed; } | jq -s . >"$GH_FIXTURE"
sweep_worktrees >/dev/null 2>&1
expect_eq "sweep: closed 40 and rev42, idle scratch removed; open 41, unknown 43, fresh kept" \
  "41 43 fresh" "$(ls "$WT_DIR" | sort | paste -sd' ' -)"

# Temporary directory sweep: a directory untouched for TMP_IDLE_HOURS goes, with the worktree it held;
# a recent one, Claude Code's own and plain files stay.
export TMP_SWEEP_DIR="$TMP/scratch-tmp" TMP_IDLE_HOURS=6
sweep_repo="$TMP/sweep-repo"
git init -q "$sweep_repo" && git -C "$sweep_repo" -c user.name=t -c user.email=t@example.invalid commit -q --allow-empty -m init
OLD_WORKDIR="$WORKDIR"; WORKDIR="$sweep_repo"
mkdir -p "$TMP_SWEEP_DIR"/{pr40-target/debug,recent,claude-1000}
git -C "$sweep_repo" worktree add -q --detach "$TMP_SWEEP_DIR/pr40"
touch "$TMP_SWEEP_DIR/old.md"
touch -d '7 hours ago' "$TMP_SWEEP_DIR"/{pr40,pr40-target,claude-1000,old.md}
touch -d '5 hours ago' "$TMP_SWEEP_DIR/recent"
sweep_tmp >/dev/null 2>&1
expect_eq "tmp sweep: idle pr40 and pr40-target removed; recent, claude-1000 and files kept" \
  "claude-1000 old.md recent" "$(ls "$TMP_SWEEP_DIR" | sort | paste -sd' ' -)"
expect_eq "tmp sweep: the removed worktree is no longer registered" \
  "1" "$(git -C "$sweep_repo" worktree list | wc -l | tr -d ' ')"
WORKDIR="$OLD_WORKDIR"

# Disk guard: pause above MAX_DISK_USED_GB, one notification per transition, resume below.
notified="$TMP/notified"; : >"$notified"
notify() { echo "$1" >>"$notified"; }
fake_used=10
disk_used_gb() { echo "$fake_used"; }
paused() { if disk_gate; then echo paused; else echo running; fi; }
MAX_DISK_USED_GB=100
expect_eq "disk: 10 GB used, limit 100: running" "running" "$(paused)"
fake_used=150
expect_eq "disk: 150 GB used: paused" "paused" "$(paused)"
expect_eq "disk: still full: still paused" "paused" "$(paused)"
expect_eq "disk: a single pause notification" "1" "$(grep -c 'paused' "$notified")"
fake_used=40
expect_eq "disk: back to 40 GB: running" "running" "$(paused)"
expect_eq "disk: one resume notification" "1" "$(grep -c 'resumed' "$notified")"
fake_used="?"
expect_eq "disk: unreadable usage: running (no pause on a measurement error)" "running" "$(paused)"

echo
if [ "$failures" -eq 0 ]; then echo "✓ orchestrator.sh: all tests pass"
else echo "✗ orchestrator.sh: $failures failure(s)"; exit 1; fi
