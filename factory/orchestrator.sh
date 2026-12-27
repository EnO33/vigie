#!/usr/bin/env bash
# Vigie factory orchestrator.
# Pull loop: on each tick, the first applicable rule wins (see docs/factory/FACTORY.md).
# Bootstrap in bash; a natural candidate for a rewrite in Rust by the factory itself.
set -euo pipefail

: "${REPO:?REPO=owner/name required}"
: "${GIT_AUTHOR_EMAIL:?GIT_AUTHOR_EMAIL required: author of the squash commits}"
WORKDIR="${WORKDIR:-/workspace/repo}"
WIP_LIMIT="${WIP_LIMIT:-1}"
TICK_SECONDS="${TICK_SECONDS:-60}"
BACKOFF_SECONDS="${BACKOFF_SECONDS:-1800}"
LOG_DIR="${LOG_DIR:-/workspace/logs}"
STATE_DIR="${STATE_DIR:-/workspace/state}"
# ntfy notifications (optional): empty NTFY_TOPIC = disabled. See .env.example.
NTFY_URL="${NTFY_URL:-https://ntfy.sh}"

mkdir -p "$LOG_DIR" "$STATE_DIR"

log() { printf '%s [orchestrator] %s\n' "$(date -u +%FT%TZ)" "$*"; }

# ---------------------------------------------------------------- notifications (ntfy)

# notify <title> <priority> <tags> [link] [message]   (default message: the title)
# Never makes the loop fail: curl -m 10, a failure is only logged, without the URL (the topic is
# a password). The token goes through "-H @file" (process substitution): it appears neither in
# curl's arguments, nor in the message, nor in the logs.
notify() {
  local title="$1" priority="$2" tags="$3" click="${4:-}" message="${5:-$1}"
  [ -n "${NTFY_TOPIC:-}" ] || return 0
  local args=(-s -m 10 -o /dev/null -w '%{http_code}'
    -H "Title: $title" -H "Priority: $priority" -H "Tags: $tags")
  [ -z "$click" ] || args+=(-H "Click: $click")
  local code="" rc=0
  if [ -n "${NTFY_TOKEN:-}" ]; then
    code="$(curl "${args[@]}" -H @<(printf 'Authorization: Bearer %s\n' "$NTFY_TOKEN") \
      --data-binary "$message" "${NTFY_URL%/}/$NTFY_TOPIC" 2>/dev/null)" || rc=$?
  else
    code="$(curl "${args[@]}" --data-binary "$message" "${NTFY_URL%/}/$NTFY_TOPIC" 2>/dev/null)" || rc=$?
  fi
  case "$rc:$code" in
    0:2??) ;;
    *) log "ntfy: notification \"$title\" not sent (curl $rc, http ${code:-?})" ;;
  esac
  return 0
}

# ---------------------------------------------------------------- agents

run_agent() {
  local agent="$1" prompt="$2"
  local out="$LOG_DIR/$(date -u +%Y%m%dT%H%M%SZ)-$agent.json"
  log "→ $agent: $prompt"
  # Agents have nothing to notify: neither the ntfy topic nor the token is in their environment.
  if (cd "$WORKDIR" && env -u NTFY_TOPIC -u NTFY_TOKEN claude -p "$prompt" \
        --agent "$agent" \
        --dangerously-skip-permissions \
        --output-format json >"$out" 2>&1); then
    log "✓ $agent (log: $out)"
    return 0
  fi
  log "✗ $agent failed (probable usage limit). Pausing ${BACKOFF_SECONDS}s. Log: $out"
  notify "Agent $agent failed" high warning "" \
    "Probable usage limit: pausing ${BACKOFF_SECONDS}s before the next tick. Log: $out"
  sleep "$BACKOFF_SECONDS"
  return 1
}

# ---------------------------------------------------------------- GitHub queries

# PRs labelled `board` belong to the human: the factory never touches them.
NOT_BOARD='select(([.labels[].name] | index("board")) | not)'

# ---------------------------------------------------------------- "no effect" safeguard

# An agent pass that changes neither the state, the labels, the PR head nor the number of
# sub-issues of its target sets that target aside for STALL_HOURS hours: selection moves on to the
# next candidate instead of relaunching the same agent on every tick. Comments do not count as an
# effect. Target "plan": the product-owner's planning (number of epics).
STALL_HOURS="${STALL_HOURS:-24}"

fingerprint() {
  local key="$1" fp head=""
  if [ "$key" = plan ]; then
    gh issue list --repo "$REPO" --state all --label type:epic --limit 500 --json number --jq 'length'
    return
  fi
  fp="$(gh api "repos/$REPO/issues/$key" --jq '[.state, ([.labels[].name] | sort | join(",")),
    (.sub_issues_summary.total // 0 | tostring), (if .pull_request then "pr" else "issue" end)] | join("|")')" \
    || return 1
  if [ "${fp##*|}" = pr ]; then
    head="$(gh api "repos/$REPO/pulls/$key" --jq '.head.sha')" || return 1
  fi
  printf '%s|%s\n' "${fp%$'\r'}" "${head%$'\r'}"
}

# True if the target was set aside less than STALL_HOURS hours ago and has not changed since.
is_stalled() {
  local file="$STATE_DIR/stalled-$1" ts fp
  [ -f "$file" ] || return 1
  read -r ts fp <"$file" || return 1
  [ $(( $(date -u +%s) - ts )) -lt $(( STALL_HOURS * 3600 )) ] || return 1
  [ "$(fingerprint "$1" 2>/dev/null)" = "$fp" ]
}

# First candidate (one per input line) that is not set aside.
first_unstalled() {
  local n
  while read -r n; do
    n="${n%$'\r'}"
    [ -n "$n" ] || continue
    is_stalled "$n" || { echo "$n"; return 0; }
  done
}

# run_guarded <agent> <target> <mission>: run_agent, then set the target aside if the pass had no effect.
# A failed agent (usage limit) is not set aside: run_agent already handles the backoff.
run_guarded() {
  local agent="$1" key="$2" prompt="$3" before after
  before="$(fingerprint "$key" 2>/dev/null)" || before=""
  run_agent "$agent" "$prompt" || return 1
  after="$(fingerprint "$key" 2>/dev/null)" || after=""
  if [ -n "$before" ] && [ "$before" = "$after" ]; then
    echo "$(date -u +%s) $after" >"$STATE_DIR/stalled-$key"
    local label="#$key" link="https://github.com/$REPO/issues/$key"
    if [ "$key" = plan ]; then
      label="planning"; link="https://github.com/$REPO/issues?q=label%3Atype%3Aepic"
    fi
    log "⚠ $agent had no effect on $label: set aside for ${STALL_HOURS} h"
    notify "Agent $agent had no effect on $label" high warning "$link" \
      "Neither the state, the labels nor the PR head changed. Target set aside for ${STALL_HOURS} h."
  else
    rm -f "$STATE_DIR/stalled-$key"
  fi
}

# Wake-up: when the repository's number of closed issues changes between two ticks (a merge or a
# manual close), a dependency may have been lifted. Every set-aside target is released, except
# planning, which does not depend on closed issues. Unreadable count: nothing is released.
wake_on_closed_issues() {
  local count file="$STATE_DIR/closed-issues" f n=0
  count="$(gh api graphql -f query='query($o: String!, $n: String!) {
      repository(owner: $o, name: $n) { issues(states: CLOSED) { totalCount } } }' \
    -f o="${REPO%%/*}" -f n="${REPO#*/}" --jq '.data.repository.issues.totalCount' 2>/dev/null)" || return 0
  count="${count%$'\r'}"
  [[ "$count" =~ ^[0-9]+$ ]] || return 0
  if [ -f "$file" ] && [ "$(cat "$file")" != "$count" ]; then
    for f in "$STATE_DIR"/stalled-*; do
      [ -e "$f" ] && [ "$f" != "$STATE_DIR/stalled-plan" ] || continue
      rm -f "$f"; n=$((n + 1))
    done
    [ "$n" = 0 ] || log "closed issues: $(cat "$file") → $count, $n set-aside target(s) released"
  fi
  echo "$count" >"$file"
}

# Set-aside targets that have not expired: "#19, #20 set aside until 08:00 UTC" (the earliest
# deadline), or nothing. Planning appears under that name.
stalled_summary() {
  local f key ts fp now next="" labels=()
  now="$(date -u +%s)"
  for f in "$STATE_DIR"/stalled-*; do
    [ -e "$f" ] || continue
    read -r ts fp <"$f" || continue
    [[ "$ts" =~ ^[0-9]+$ ]] && [ $(( ts + STALL_HOURS * 3600 )) -gt "$now" ] || continue
    key="${f##*/stalled-}"
    if [ "$key" = plan ]; then labels+=("~planning"); else labels+=("#$key"); fi
    if [ -z "$next" ] || [ "$ts" -lt "$next" ]; then next="$ts"; fi
  done
  [ ${#labels[@]} -gt 0 ] || return 0
  local until=$(( next + STALL_HOURS * 3600 )) when
  when="$(date -u -d "@$until" +%H:%M)"
  [ "$(date -u -d "@$until" +%F)" = "$(date -u +%F)" ] || when="tomorrow $when"
  printf '%s set aside until %s UTC\n' \
    "$(printf '%s\n' "${labels[@]}" | sort -t'#' -k2 -n | sed 's/^~//' | paste -sd, - | sed 's/,/, /g')" \
    "$when"
}

# Tick with no work and some set-aside targets: one notification per change of the list.
notify_idle() {
  local summary list file="$STATE_DIR/idle-list"
  summary="$(stalled_summary)"
  list="${summary%% set aside*}"
  [ "$list" != "$(cat "$file" 2>/dev/null)" ] || return 0
  printf '%s\n' "$list" >"$file"
  [ -n "$list" ] || return 0
  log "the factory is idle: $summary"
  notify "The factory is idle: $summary" default zzz "https://github.com/$REPO/issues" \
    "Nothing for the agents to do; these targets will be retried when the delay expires, or as soon as an issue is closed."
}

# ---------------------------------------------------------------- endless review

# On the MAX_REVIEW_ROUNDS-th pass of a PR through status:changes-requested (counted in its GitHub
# timeline), the developer is no longer relaunched: the PR moves to status:blocked for the board.
MAX_REVIEW_ROUNDS="${MAX_REVIEW_ROUNDS:-4}"

review_rounds() {
  gh api --paginate "repos/$REPO/issues/$1/timeline?per_page=100" \
    --jq '.[] | select(.event == "labeled" and .label.name == "status:changes-requested") | .event' \
    2>/dev/null | grep -c . || true
}

# Returns 0 if the PR was blocked.
block_endless_review() {
  local pr="$1" rounds
  rounds="$(review_rounds "$pr")"
  [[ "$rounds" =~ ^[0-9]+$ ]] && [ "$rounds" -ge "$MAX_REVIEW_ROUNDS" ] || return 1
  gh pr comment "$pr" --repo "$REPO" --body "PR blocked by the orchestrator: $rounds passes through status:changes-requested without agreement between review and development. The board decides." \
    >/dev/null
  gh pr edit "$pr" --repo "$REPO" --remove-label status:changes-requested --add-label status:blocked >/dev/null
  log "✗ PR #$pr: $rounds review rounds without agreement, blocked for the board"
  notify "PR #$pr: $rounds review rounds without agreement" high warning "https://github.com/$REPO/pull/$pr" \
    "The developer is no longer relaunched; the PR waits for a board decision (status:blocked)."
}

# ---------------------------------------------------------------- selection

prs_with() {
  gh pr list --repo "$REPO" --state open --label "$1" --json number,labels \
    --jq ".[] | $NOT_BOARD | .number"
}
first_pr_with() { prs_with "$1" | first_unstalled; }

# PRs in review that lack the label $1
in_review_missing() {
  gh pr list --repo "$REPO" --state open --label status:in-review --json number,labels \
    --jq ".[] | $NOT_BOARD | select(([.labels[].name] | index(\"$1\")) | not) | .number"
}
first_in_review_missing() { in_review_missing "$1" | first_unstalled; }

first_fully_approved_pr() {
  gh pr list --repo "$REPO" --state open --json number,labels \
    --jq "[.[] | $NOT_BOARD | select(([.labels[].name] | index(\"review:approved\")) and ([.labels[].name] | index(\"security:approved\")))][0].number // empty"
}

# Dependabot PR to triage ("<number> <head>"): not approved, and not already seen by the steward
# today (UTC) on the same head. A refusal (version too recent…) becomes a daily re-check, or a
# re-check at Dependabot's next update of the PR, instead of a loop.
next_dependabot_pr() {
  local today n head
  today="$(date -u +%F)"
  while read -r n head; do
    head="${head%$'\r'}"  # jq on Windows ends its lines with CRLF
    [ -n "$n" ] || continue
    if [ "$(cat "$STATE_DIR/steward-pr$n" 2>/dev/null)" != "$head $today" ]; then
      echo "$n $head"
      return 0
    fi
  done < <(gh pr list --repo "$REPO" --state open --author app/dependabot \
    --json number,labels,headRefOid \
    --jq '.[] | select(([.labels[].name] | index("review:approved")) | not) | "\(.number) \(.headRefOid)"')
}

mark_steward_seen() { echo "$2 $(date -u +%F)" >"$STATE_DIR/steward-pr$1"; }

# Work taken by the developer: stories, chores (dependency-steward, tech watch) and bugs
# (security-auditor). gh combines --label flags with AND: the type is therefore filtered in jq.
WORK_TYPES='select([.labels[].name] | any(. == "type:story" or . == "type:chore" or . == "type:bug"))'

# Work in progress, counted against WIP_LIMIT (board issues excluded).
# A parent split into sub-issues is a container, not work in progress, whatever its type (#649).
# An unreadable sub-issue count counts the issue: better a held slot than two stories at once.
wip_count() {
  local n count=0
  for n in $(gh issue list --repo "$REPO" --state open --label status:in-progress \
      --json number,labels --limit 100 \
      --jq ".[] | $NOT_BOARD | $WORK_TYPES | .number"); do
    n="${n%$'\r'}"
    if [ "$(sub_issue_total "$n" 2>/dev/null || echo 0)" = "0" ]; then count=$((count + 1)); fi
  done
  echo "$count"
}

# Ready issues (story, chore or bug) by priority: p0 < p1 < p2 < no priority, then number.
ready_work() {
  gh issue list --repo "$REPO" --state open --label status:ready \
    --json number,labels --limit 100 \
    --jq "[.[] | $NOT_BOARD | $WORK_TYPES
           | {n: .number, p: ([.labels[].name | select(startswith(\"prio:\"))][0] // \"prio:p9\")}]
          | sort_by(.p, .n) | .[].n"
}
next_ready_story() { ready_work | first_unstalled; }

# Untriaged work: story, chore or bug in status:backlog or without any status:* label. Board and
# area:factory issues are left out: they wait for the board (protected files), not for the PO.
untriaged_count() {
  gh issue list --repo "$REPO" --state open --limit 200 --json number,labels \
    --jq "[.[] | $NOT_BOARD | $WORK_TYPES
           | select([.labels[].name] | index(\"area:factory\") | not)
           | select([.labels[].name] | (index(\"status:backlog\") or (any(startswith(\"status:\")) | not)))]
          | length"
}

# The product-owner triages the backlog when nothing is ready (see tick), at most every
# TRIAGE_HOURS, and only if there is something to triage. Once a day was too rare: the 3 issues it
# made ready were done by early afternoon and the factory idled until the next day (2026-12-03).
TRIAGE_HOURS="${TRIAGE_HOURS:-2}"

backlog_triage_due() {
  local count last
  last="$(cat "$STATE_DIR/last-triage" 2>/dev/null)" || last=""
  # A non-numeric stamp (the former YYYY-MM-DD format) counts as "long ago".
  if [[ "$last" =~ ^[0-9]+$ ]] && [ $(( $(date -u +%s) - last )) -lt $(( TRIAGE_HOURS * 3600 )) ]; then
    return 1
  fi
  count="$(untriaged_count 2>/dev/null)" || return 1
  count="${count%$'\r'}"
  [[ "$count" =~ ^[0-9]+$ ]] && [ "$count" -gt 0 ]
}
mark_backlog_triaged() { date -u +%s >"$STATE_DIR/last-triage"; }

blocked_issues() {
  gh issue list --repo "$REPO" --state open --label status:blocked --json number --jq '.[].number'
}

epics_with_status() {
  gh issue list --repo "$REPO" --state open --label type:epic --label "$1" \
    --json number --jq '.[].number'
}

sub_issue_total() {
  gh api "repos/$REPO/issues/$1" --jq '.sub_issues_summary.total // 0'
}

sub_issue_completed() {
  gh api "repos/$REPO/issues/$1" --jq '.sub_issues_summary.completed // 0'
}

# Returns 0 if the factory must stay paused (open factory:halt issue). Notifies only once per
# transition (state file $STATE_DIR/halted). Unreadable state (gh error): pause as a precaution,
# without notifying or changing the state.
halt_gate() {
  local count marker="$STATE_DIR/halted"
  if ! count="$(gh issue list --repo "$REPO" --state open --label factory:halt \
      --json number --jq 'length' 2>/dev/null)" || ! [[ "$count" =~ ^[0-9]+$ ]]; then
    log "factory:halt state unreadable: pausing as a precaution"
    return 0
  fi
  if [ "$count" != 0 ]; then
    if [ ! -f "$marker" ]; then
      touch "$marker"
      notify "Factory paused" default pause_button \
        "https://github.com/$REPO/issues?q=is%3Aopen+label%3Afactory%3Ahalt" \
        "Open factory:halt issue: no agent runs any more."
    fi
    return 0
  fi
  if [ -f "$marker" ]; then
    rm -f "$marker"
    notify "Factory resumed" default arrow_forward "" "No open factory:halt issue any more: resuming."
  fi
  return 1
}

# ---------------------------------------------------------------- disk

# Agent worktrees (`../wt/<n>` of the developer, `rev<n>`…) each keep a target/ of ~7 GB: 75 of them
# filled the host disk on 2026-12-02 (361 GB). A worktree goes once its issue or PR <n> is closed;
# one whose name has no number goes after WT_IDLE_HOURS without change. An unreadable state keeps it.
WT_DIR="${WT_DIR:-$(dirname "$WORKDIR")/wt}"
WT_IDLE_HOURS="${WT_IDLE_HOURS:-24}"

sweep_worktrees() {
  local dir name n state
  [ -d "$WT_DIR" ] || return 0
  for dir in "$WT_DIR"/*/; do
    dir="${dir%/}"
    [ -d "$dir" ] || continue
    name="${dir##*/}"
    n="${name//[!0-9]/}"
    if [ -n "$n" ]; then
      state="$(gh api "repos/$REPO/issues/$n" --jq '.state' 2>/dev/null)" || continue
      [ "${state%$'\r'}" = closed ] || continue
    else
      [ -n "$(find "$dir" -maxdepth 0 -mmin +$((WT_IDLE_HOURS * 60)))" ] || continue
    fi
    git -C "$WORKDIR" worktree remove --force "$dir" 2>/dev/null || rm -rf "$dir"
    log "worktree $name removed"
  done
  git -C "$WORKDIR" worktree prune 2>/dev/null || true
}

# Reviewers and auditors check PRs out in /tmp (`pr<n>`, `rv<n>`, `sec<n>`, `pr<n>-target`…) and leave
# them there: about fifty held 57 GB on 2026-12-14. Agents run one at a time, between two sweeps, so a
# directory of TMP_SWEEP_DIR untouched for TMP_IDLE_HOURS is a leftover. Only the factory user's own
# directories go; Claude Code's own (`claude-*`) stays.
TMP_SWEEP_DIR="${TMP_SWEEP_DIR:-/tmp}"
TMP_IDLE_HOURS="${TMP_IDLE_HOURS:-6}"

sweep_tmp() {
  local dir
  [ -d "$TMP_SWEEP_DIR" ] || return 0
  while IFS= read -r -d '' dir; do
    rm -rf "$dir" && log "temporary directory ${dir##*/} removed"
  done < <(find "$TMP_SWEEP_DIR" -mindepth 1 -maxdepth 1 -type d -user "$(id -u)" ! -name 'claude-*' \
    -mmin +$((TMP_IDLE_HOURS * 60)) -print0)
  # The removed checkouts were registered worktrees of the main repository.
  git -C "$WORKDIR" worktree prune 2>/dev/null || true
}

# Docker's data disk is a virtual disk that grows on the host: `df` inside the container shows its
# virtual size (~1 TB), not the host's free space. The guard therefore bounds the space used.
MAX_DISK_USED_GB="${MAX_DISK_USED_GB:-150}"

disk_used_gb() { df -P -k "$(dirname "$WORKDIR")" 2>/dev/null | awk 'NR == 2 { print int($3 / 1048576) }'; }

# Returns 0 if the factory must pause: more than MAX_DISK_USED_GB used on the workspace disk.
# Notifies once per transition (state file $STATE_DIR/disk-full). Unreadable usage: no pause.
disk_gate() {
  local used marker="$STATE_DIR/disk-full"
  used="$(disk_used_gb)"
  [[ "$used" =~ ^[0-9]+$ ]] || return 1
  if [ "$used" -gt "$MAX_DISK_USED_GB" ]; then
    if [ ! -f "$marker" ]; then
      touch "$marker"
      notify "Factory paused: disk full" high floppy_disk "" \
        "$used GB used on the workspace disk (limit $MAX_DISK_USED_GB GB). Free space, then the factory resumes on its own."
    fi
    return 0
  fi
  if [ -f "$marker" ]; then
    rm -f "$marker"
    notify "Factory resumed: disk space back" default arrow_forward "" "$used GB used (limit $MAX_DISK_USED_GB GB)."
  fi
  return 1
}

# ---------------------------------------------------------------- steps

# GitHub takes a few seconds to take a freshly posted factory/gates status into account: a merge
# sent right after it is refused ("the base branch policy prohibits the merge", PRs #60 and #213,
# status posted 7 s before the refusal). Wait until GitHub reports a mergeable state, within a
# bound; past it, the merge is attempted anyway and its refusal handled as before.
MERGE_WAIT_TRIES="${MERGE_WAIT_TRIES:-12}"
MERGE_WAIT_SECONDS="${MERGE_WAIT_SECONDS:-5}"

wait_mergeable() {
  local pr="$1" i state
  for ((i = 1; i <= MERGE_WAIT_TRIES; i++)); do
    state="$(gh pr view "$pr" --repo "$REPO" --json mergeStateStatus --jq .mergeStateStatus 2>/dev/null)" \
      || state=""
    case "${state%$'\r'}" in CLEAN | HAS_HOOKS | UNSTABLE) return 0 ;; esac
    sleep "$MERGE_WAIT_SECONDS"
  done
  log "PR #$pr: GitHub still reports \"${state:-?}\" after $MERGE_WAIT_TRIES checks, merging anyway"
}

merge_if_green() {
  local pr="$1" head title closes merge_out
  head="$(gh pr view "$pr" --repo "$REPO" --json headRefOid --jq .headRefOid)"
  log "gates on PR #$pr ($head)"
  if (cd "$WORKDIR" && bash factory/gates.sh --pr "$pr") >"$LOG_DIR/gates-pr$pr.log" 2>&1; then
    # Squash in the board's name, with a controlled message (no Co-authored-by generated by
    # GitHub), and only if the PR head is the one the gates validated.
    title="$(gh pr view "$pr" --repo "$REPO" --json title --jq .title)"
    closes="$(gh pr view "$pr" --repo "$REPO" --json body --jq .body | grep -oiE '^(closes|fixes) #[0-9]+' || true)"
    wait_mergeable "$pr"
    if merge_out="$(gh pr merge "$pr" --repo "$REPO" --squash --delete-branch \
        --match-head-commit "$head" \
        --author-email "$GIT_AUTHOR_EMAIL" \
        --subject "$title (#$pr)" \
        --body "${closes:-PR #$pr}" 2>&1)"; then
      log "✓ PR #$pr merged"
      notify "PR #$pr merged" default white_check_mark "https://github.com/$REPO/pull/$pr" "$title"
      local issue
      for issue in $(grep -oE '[0-9]+' <<<"$closes"); do clear_status_labels "$issue"; done
    else
      # Without approvals or status:in-review, no tick rule picks the PR up again: no
      # reviewer → gates → refusal loop. status:blocked leaves it to the board.
      log "✗ merge of PR #$pr refused by GitHub: PR blocked"
      gh pr comment "$pr" --repo "$REPO" --body "merge refused by GitHub despite green gates. PR blocked for the board. gh pr merge output:
\`\`\`
$(printf '%s\n' "$merge_out" | tail -n 30 | sed -E 's/(gh[pousr]_|github_pat_)[A-Za-z0-9_]+/[token masked]/g')
\`\`\`"
      gh pr edit "$pr" --repo "$REPO" \
        --remove-label review:approved --remove-label security:approved --remove-label status:in-review \
        --add-label status:blocked
      notify "Merge refused: PR #$pr" high warning "https://github.com/$REPO/pull/$pr" "$title"
    fi
  else
    gh pr comment "$pr" --repo "$REPO" --body "red gates. excerpt:
\`\`\`
$(tail -n 60 "$LOG_DIR/gates-pr$pr.log")
\`\`\`"
    gh pr edit "$pr" --repo "$REPO" \
      --remove-label review:approved --remove-label security:approved --remove-label status:in-review \
      --add-label status:changes-requested
    log "✗ PR #$pr sent back to changes-requested"
    notify "Red gates: PR #$pr" high x "https://github.com/$REPO/pull/$pr" \
      "PR sent back to changes-requested."
  fi
}

# Issue closed by a merge: remove its status:* labels (otherwise it keeps status:in-review).
clear_status_labels() {
  local issue="$1" l args=()
  while read -r l; do
    l="${l%$'\r'}"
    [ -z "$l" ] || args+=(--remove-label "$l")
  done < <(gh issue view "$issue" --repo "$REPO" --json labels \
    --jq '.labels[].name | select(startswith("status:"))' 2>/dev/null)
  [ ${#args[@]} -eq 0 ] || gh issue edit "$issue" --repo "$REPO" "${args[@]}" >/dev/null 2>&1 \
    || log "status:* labels of #$issue not removed"
}

notify_weekly_report() {
  local url
  url="$(gh issue list --repo "$REPO" --state all --label type:report --limit 1 \
    --json url --jq '.[0].url // empty' 2>/dev/null || true)"
  notify "Weekly report published" low memo "$url" "Product-owner report to the board."
}

# Issues waiting for the board ("#13, #28"): board label, or area:factory without any status:*
# label (a blocked, ready or in-progress issue is followed by the factory, not by the board).
board_waiting() {
  {
    gh issue list --repo "$REPO" --state open --label area:factory --limit 100 --json number,labels \
      --jq '.[] | select([.labels[].name] | any(startswith("status:")) | not) | .number'
    gh issue list --repo "$REPO" --state open --label board --limit 100 --json number --jq '.[].number'
  } 2>/dev/null | tr -d '\r' | grep -E '^[0-9]+$' | sort -n -u | sed 's/^/#/' | paste -sd, - | sed 's/,/, /g'
}

# Tick with no work: notifies the list of issues waiting for the board, once per change.
notify_board_waiting() {
  local list file="$STATE_DIR/board-waiting"
  list="$(board_waiting)"
  [ "$list" != "$(cat "$file" 2>/dev/null)" ] || return 0
  printf '%s\n' "$list" >"$file"
  [ -n "$list" ] || return 0
  log "the factory is waiting for the board: $list"
  notify "The factory is waiting for the board: $list" default hourglass \
    "https://github.com/$REPO/issues?q=is%3Aopen+label%3Aarea%3Afactory" \
    "Nothing for the agents to do. Issues waiting for the board: $list."
}

# Heartbeat (min priority), on the first pass of each UTC day.
heartbeat() {
  local stamp="$STATE_DIR/last-heartbeat" today since merged open state="active"
  today="$(date -u +%F)"
  [ "$(cat "$stamp" 2>/dev/null)" != "$today" ] || return 0
  echo "$today" >"$stamp"
  since="$(date -u -d '24 hours ago' +%FT%TZ)"
  merged="$(gh pr list --repo "$REPO" --state merged --search "merged:>=$since" --limit 100 \
    --json number --jq 'length' 2>/dev/null || echo '?')"
  open="$(gh pr list --repo "$REPO" --state open --limit 100 --json number --jq 'length' 2>/dev/null || echo '?')"
  [ ! -f "$STATE_DIR/halted" ] || state="paused"
  local waiting idle; waiting="$(board_waiting)"; idle="$(stalled_summary)"
  notify "Vigie: heartbeat" min heartpulse "https://github.com/$REPO/pulls" \
    "Factory $state. Merges (24 h): $merged. Open PRs: $open.${waiting:+ Waiting for the board: $waiting.}${idle:+ Idle: $idle.}"
}

close_finished_epics() {
  local epic total completed
  for epic in $(epics_with_status status:in-progress); do
    total="$(sub_issue_total "$epic")"
    completed="$(sub_issue_completed "$epic")"
    if [ "$total" -gt 0 ] && [ "$total" = "$completed" ]; then
      gh issue close "$epic" --repo "$REPO" --comment "all sub-issues closed ($completed/$total)."
      log "✓ epic #$epic closed"
    fi
  done
}

weekly_due() {
  local stamp="$STATE_DIR/last-weekly"
  [ ! -f "$stamp" ] || [ -n "$(find "$stamp" -mtime +6)" ]
}

sync_main() {
  (cd "$WORKDIR" && git fetch --prune origin && git checkout --quiet main && git reset --quiet --hard origin/main)
}

# ---------------------------------------------------------------- tick

tick() {
  local n
  sync_main
  wake_on_closed_issues
  close_finished_epics

  if weekly_due; then
    run_agent tech-watch "Weekly tech watch mission." &&
      run_agent product-owner "Mission: weekly report to the board." &&
      touch "$STATE_DIR/last-weekly" &&
      notify_weekly_report
    return
  fi

  n="$(first_pr_with status:changes-requested)"
  if [ -n "$n" ]; then
    block_endless_review "$n" && return
    run_guarded developer "$n" "Mission: fix PR #$n."; return
  fi

  n="$(first_in_review_missing review:approved)"
  if [ -n "$n" ]; then run_guarded reviewer "$n" "Mission: review PR #$n."; return; fi

  n="$(first_in_review_missing security:approved)"
  if [ -n "$n" ]; then run_guarded security-auditor "$n" "Mission: audit PR #$n."; return; fi

  n="$(first_fully_approved_pr)"
  if [ -n "$n" ]; then merge_if_green "$n"; return; fi

  local head=""
  read -r n head <<<"$(next_dependabot_pr)" || true
  if [ -n "$n" ]; then
    mark_steward_seen "$n" "$head"
    run_agent dependency-steward "Mission: handle Dependabot PR #$n."; return
  fi

  if [ "$(wip_count)" -lt "$WIP_LIMIT" ]; then
    n="$(next_ready_story)"
    if [ -n "$n" ]; then run_guarded developer "$n" "Mission: implement issue #$n."; return; fi
  fi

  for n in $(epics_with_status status:ready); do
    n="${n%$'\r'}"
    if [ "$(sub_issue_total "$n")" = "0" ] && ! is_stalled "$n"; then
      run_guarded architect "$n" "Mission: break down epic #$n."; return
    fi
  done

  n="$(blocked_issues | first_unstalled)"
  if [ -n "$n" ]; then run_guarded architect "$n" "Mission: unblock issue #$n."; return; fi

  # Nothing ready: the backlog is triaged (and its useful items made ready) before a new epic is planned.
  if backlog_triage_due; then
    run_agent product-owner "Mission: triage the backlog." && mark_backlog_triaged
    return
  fi

  if [ -z "$(epics_with_status status:ready)" ] && [ -z "$(epics_with_status status:in-progress)" ] \
      && ! is_stalled plan; then
    run_guarded product-owner plan "Mission: plan the next epic."; return
  fi

  log "nothing to do"
  notify_board_waiting
  notify_idle
}

main() {
  log "starting (repo=$REPO, wip=$WIP_LIMIT)"
  # First heartbeat the day after the first start, not at the same time as the start notification.
  [ -f "$STATE_DIR/last-heartbeat" ] || date -u +%F >"$STATE_DIR/last-heartbeat"
  notify "Factory started" default rocket "https://github.com/$REPO" "Repository $REPO, WIP $WIP_LIMIT."
  while true; do
    heartbeat
    if halt_gate; then
      log "factory:halt issue open: paused"
    else
      # Before the disk guard: removing finished worktrees is what frees the space.
      sweep_worktrees || log "worktree sweep failed"
      sweep_tmp || log "temporary directory sweep failed"
      if disk_gate; then
        log "workspace disk above ${MAX_DISK_USED_GB} GB: paused"
      else
        tick || log "tick failed, carrying on at the next one"
      fi
    fi
    sleep "$TICK_SECONDS"
  done
}

# Sourced (factory/orchestrator.test.sh): defines the functions without starting the loop.
if [ "${BASH_SOURCE[0]}" = "$0" ]; then
  main "$@"
fi
