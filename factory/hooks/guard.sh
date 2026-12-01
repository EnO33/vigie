#!/usr/bin/env bash
# PreToolUse hook (factory agents only, FACTORY_AGENT=1).
# Exit 2 = action denied, the stderr message is sent back to the agent.
#
# Defence in depth, not a security boundary: this hook recognises the usual forms of the
# forbidden commands (gh, curl, wget). It sees neither a python or node script, nor a command
# encoded or rebuilt at run time, and does not try to. The real barriers are elsewhere: the
# main ruleset, the objective gates, the token's limited rights.
# Tests: bash factory/hooks/guard.test.sh (run by the "hooks" step of factory/gates.sh).
set -euo pipefail
[ "${FACTORY_AGENT:-0}" = "1" ] || exit 0

ROOT="$(git rev-parse --show-toplevel 2>/dev/null || pwd)"
PROTECTED_RE='^(VISION\.md|CLAUDE\.md|docs/(factory|engineering)/|clippy\.toml|deny\.toml|rustfmt\.toml|rust-toolchain\.toml|\.claude/|\.zed/|\.githooks/|\.github/|docker/|docker-compose\.yml|factory/|xtask/|\.cargo/)'
input="$(cat)"
tool="$(jq -r '.tool_name' <<<"$input")"

deny() { echo "denied by the factory: $1" >&2; exit 2; }

# A single form for a path: C:\…, C:/… and /c/… (Windows) like Linux.
canon() {
  local p="${1//\\//}"
  if command -v cygpath >/dev/null 2>&1; then p="$(cygpath -u "$p")"; fi
  realpath -m "$p"
}

# Path relative to the repository root; an agent worktree (../wt/<n>/) counts as the repository.
relative_to_repo() {
  local rel
  rel="$(realpath -m --relative-to="$(canon "$ROOT")" "$(canon "$1")")"
  sed -E 's#^(\.\./)*wt/[^/]+/##' <<<"$rel"
}

no_attribution() {
  if grep -qiE -f "$ROOT/factory/attribution.patterns" <<<"$1"; then
    deny "AI attribution forbidden (commit, PR, issue): only the board's account appears"
  fi
}

case "$tool" in
  Bash)
    cmd="$(jq -r '.tool_input.command // ""' <<<"$input")"
    grep -qE 'push[^|;&]*(--force|-f( |$))' <<<"$cmd" && deny "no force-push"
    grep -qE -- '--no-verify' <<<"$cmd" && deny "no --no-verify"
    grep -qE 'core\.hooksPath' <<<"$cmd" && deny "the repository's Git hooks cannot be disabled"
    grep -qE 'gh[[:space:]]+pr[[:space:]]+merge' <<<"$cmd" && deny "only the orchestrator merges"
    grep -qE 'gh[[:space:]]+pr[[:space:]]+review[^|;&]*--approve' <<<"$cmd" && deny "approval through labels only"
    grep -qE 'gh[[:space:]]+(pr|issue)[[:space:]]+edit[^|;&]*--add-label[^|;&]*\bboard\b' <<<"$cmd" && deny "the board label is reserved for the board"
    # Same rule at creation: --label/-l board, alone or in a list "x,board".
    grep -qE 'gh[[:space:]]+(pr|issue)[[:space:]]+create[^|;&]*[[:space:]](--label|-l)([[:space:]]+|=)["'\'']?([^[:space:]"'\'',]*,[[:space:]]*)*board([,"'\''[:space:]]|$)' <<<"$cmd" \
      && deny "the board label is reserved for the board"
    # Board and orchestrator endpoints: merge, gates status, repository rules.
    grep -qE 'gh[[:space:]]+api[^|;&]*/(merges?|statuses|rulesets|interaction-limits|branches/[^[:space:]]+/protection)([/?"'\''[:space:]]|$)' <<<"$cmd" \
      && deny "endpoint reserved for the board and the orchestrator (merge, statuses, repository rules)"
    grep -qE '(^|[[:space:]])--admin([[:space:]=]|$)' <<<"$cmd" && deny "no --admin: no bypassing of branch rules"
    # Same operations in GraphQL: merge, auto-merge, rulesets, branch protection.
    if grep -qE 'graphql' <<<"$cmd" \
      && grep -qE '\b(mergePullRequest|mergeBranch|enablePullRequest(Auto|Agent)Merge|(create|update|delete)(RepositoryRuleset|BranchProtectionRule))\b' <<<"$cmd"; then
      deny "GraphQL mutation reserved for the board and the orchestrator (merge, rulesets, protection)"
    fi
    # Direct calls to the GitHub API: go through gh, which this hook can read.
    grep -qE '\b(curl|wget)\b[^|;&]*api\.github\.com' <<<"$cmd" && deny "no curl/wget to api.github.com: use gh"
    no_attribution "$cmd"
    ;;
  Edit|Write|MultiEdit|NotebookEdit)
    path="$(jq -r '.tool_input.file_path // .tool_input.notebook_path // ""' <<<"$input")"
    rel="$(relative_to_repo "$path")"
    grep -qE "$PROTECTED_RE" <<<"$rel" \
      && deny "$rel is protected (board only). Open an area:factory issue."
    ;;
esac
exit 0
