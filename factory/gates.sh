#!/usr/bin/env bash
# The factory's objective gates: what replaces human review.
#   factory/gates.sh --local     checks the current working tree (agents before pushing, or the board)
#   factory/gates.sh --pr <N>    checks PR N in a worktree, publishes the factory/gates commit status
#   factory/gates.sh --checks    (internal) the --pr checks, in the current directory
#
# Board PRs (label `board`) never come through here: the factory ignores them and the board
# merges them itself. A PR that touches a protected file is therefore always rejected.
set -euo pipefail

ROOT="$(git rev-parse --show-toplevel)"
# Absolute path of this script, resolved before any cd: in --pr mode, the child process must be
# this gates.sh (the one from main), never the copy in the PR's worktree.
SELF="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/$(basename "${BASH_SOURCE[0]}")"
# Trusted tooling (this script's factory/ folder): its tests do not depend on the PR, whose
# worktree may predate an addition to factory/ on main.
FACTORY_DIR="$(dirname "$SELF")"
BASE_REF="${BASE_REF:-origin/main}"
COVERAGE_MIN="${COVERAGE_MIN:-80}"
PROTECTED_RE='^(VISION\.md|CLAUDE\.md|docs/(factory|engineering)/|clippy\.toml|deny\.toml|rustfmt\.toml|rust-toolchain\.toml|\.claude/|\.zed/|\.githooks/|\.github/|docker/|docker-compose\.yml|factory/|xtask/|\.cargo/)'
PATTERNS="${GATES_PATTERNS:-$ROOT/factory/attribution.patterns}"

step() { printf '\n▶ %s\n' "$*"; }
has_base() { git rev-parse --verify --quiet "$BASE_REF" >/dev/null; }

# Sections of the root Cargo.toml that only the board may change.
policy_sections() {
  awk '/^\[/{ keep = ($0 ~ /^\[(workspace\.lints|profile)/) } keep'
}

check_integrity() {
  step "integrity (protected files)"
  has_base || { echo "no $BASE_REF: check skipped"; return 0; }
  local touched
  touched="$(git diff --name-only "$BASE_REF"...HEAD | grep -E "$PROTECTED_RE" || true)"
  if [ -n "$touched" ]; then
    echo "protected files modified:"; echo "$touched"; return 1
  fi
  if ! diff <(git show "$BASE_REF:Cargo.toml" | policy_sections) <(policy_sections <Cargo.toml) >/dev/null; then
    echo "[workspace.lints*] or [profile*] sections of Cargo.toml modified"; return 1
  fi
}

# No AI attribution: only the board's account appears on GitHub.
check_attribution() {
  local extra="${1:-}"
  step "attribution"
  local text=""
  has_base && text="$(git log --format='%an <%ae>%n%cn <%ce>%n%B' "$BASE_REF"..HEAD)"
  text="$text"$'\n'"$extra"
  if grep -niE -f "$PATTERNS" <<<"$text"; then
    echo "AI attribution found (commits, PR title or description)"; return 1
  fi
}

run_mutants_on_diff() {
  local diff_file
  diff_file="$(mktemp)"
  git diff "$BASE_REF"...HEAD -- 'crates/**/*.rs' >"$diff_file"
  if [ -s "$diff_file" ]; then
    step "mutation (changed code)"
    # Under Xvfb: the wry adapter's GTK glue is only tested with a display (#52).
    # The xauth cookie goes to a temporary file, not into the worktree.
    # VIGIE_REQUIRE_X11=1: without it, the adapter's tests/x11.rs skips itself and its mutants
    # stay MISSED (PR #67).
    if command -v xvfb-run >/dev/null; then
      VIGIE_REQUIRE_X11=1 xvfb-run -a -f "$(mktemp)" \
        cargo mutants --in-diff "$diff_file" --workspace --exclude 'xtask/**'
    else
      echo "xvfb-run missing: mutation without a display (the GTK glue will be MISSED)"
      cargo mutants --in-diff "$diff_file" --workspace --exclude 'xtask/**'
    fi
  else
    echo "no Rust code changed: mutation skipped"
  fi
}

# --pr mode: merges the base into the PR's worktree to judge what the merge would produce.
# Local merge, never pushed; identity passed with -c, no hook, no signature, no config
# modified. Conflict: failure with an explicit message.
merge_base() {
  step "merge with $BASE_REF"
  if ! git -c user.name="factory gates" -c user.email=gates@localhost.invalid \
      -c core.hooksPath=/dev/null -c commit.gpgsign=false \
      merge --no-edit "$BASE_REF" >/dev/null 2>&1; then
    git merge --abort >/dev/null 2>&1 || true
    echo "branch conflicts with main: needs updating"
    return 1
  fi
  echo "local merge with $BASE_REF: $(git rev-parse --short HEAD) (never pushed)"
}

# Tests of the product's tools (git-tracked tools/*_test.sh), run from the current directory:
# the PR's in --pr mode. GATES_SKIP_TOOL_TESTS=1 skips them in --local only; the --pr path
# removes the variable (env -u).
run_tool_tests() {
  local t
  if [ "${GATES_SKIP_TOOL_TESTS:-0}" = 1 ]; then
    echo "tool tests skipped (GATES_SKIP_TOOL_TESTS=1)"; return 0
  fi
  for t in $(git ls-files -- 'tools/*_test.sh'); do
    echo "· $t"
    bash "$t"
  done
}

run_gates() {
  # Tooling tests: from FACTORY_DIR. check-modes.sh, on the other hand, checks the index of the
  # current directory (the PR's worktree in --pr mode).
  step "modes";         bash "$FACTORY_DIR/check-modes.test.sh"
                        bash "$FACTORY_DIR/check-modes.sh"
  step "hooks";         bash "$FACTORY_DIR/hooks/guard.test.sh"
                        bash "$FACTORY_DIR/orchestrator.test.sh"
                        bash "$FACTORY_DIR/orchestrator-notify.test.sh"
                        bash "$FACTORY_DIR/orchestrator-stall.test.sh"
  step "format";        cargo fmt --all --check
  step "lints";         cargo clippy --workspace --all-targets --all-features --locked -- -D warnings
  # Production code alone, default features: a feature enabled only from [dev-dependencies]
  # (vigie-app `testing`) must not be needed to build it (#460).
  step "production build"; cargo check --workspace --locked
  step "tests";         cargo test --workspace --all-features --locked
  step "tools";         run_tool_tests
  step "architecture";  cargo xtask arch
  step "supply chain";  cargo deny check
  step "coverage";      cargo llvm-cov --workspace --exclude xtask --all-features --locked \
                          --fail-under-lines "$COVERAGE_MIN" --summary-only
  if has_base; then
    run_mutants_on_diff
  fi
}

post_status() {
  local sha="$1" state="$2" desc="$3"
  gh api "repos/{owner}/{repo}/statuses/$sha" \
    -f state="$state" -f context=factory/gates -f description="$desc" >/dev/null
}

case "${1:-}" in
  --local)
    cd "$ROOT"
    if [ "${FACTORY_AGENT:-0}" = "1" ]; then check_integrity; fi
    check_attribution
    run_gates
    echo; echo "✓ gates green"
    ;;
  --checks)
    # Child process started by --pr: here, set -e applies to every step. Inside an if
    # condition, bash ignores set -e (even in a subshell): a red step would go unnoticed.
    # Integrity and attribution on the PR head; gates on its merge with the base.
    check_integrity
    check_attribution "${GATES_PR_TEXT:-}"
    merge_base
    run_gates
    ;;
  --pr)
    pr="${2:?PR number required}"
    cd "$ROOT"
    wt="$(mktemp -d)/pr-$pr"
    # The PR head goes to refs/factory-gates/, not to a branch: a worktree left behind by a run
    # killed before its EXIT trap (container restart, PR #337) would hold that branch and make
    # git refuse every later fetch into it. A detached worktree holds no ref.
    git fetch --quiet origin "+pull/$pr/head:refs/factory-gates/pr-$pr"
    git fetch --quiet origin "${BASE_REF#origin/}"  # up-to-date base for the --checks merge
    git worktree prune  # registrations whose folder is gone
    git worktree add --quiet --detach "$wt" "refs/factory-gates/pr-$pr"
    trap 'git -C "$ROOT" worktree remove --force "$wt"' EXIT
    cd "$wt"
    sha="$(git rev-parse HEAD)"
    pr_text="$(gh pr view "$pr" --json title,body --jq '.title + "\n" + .body')"
    post_status "$sha" pending "gates running"
    if env -u GATES_SKIP_TOOL_TESTS GATES_PR_TEXT="$pr_text" GATES_PATTERNS="$PATTERNS" \
        bash "$SELF" --checks; then
      post_status "$sha" success "all gates are green"
      echo "✓ gates green on $sha"
    else
      post_status "$sha" failure "at least one gate is red"
      exit 1
    fi
    ;;
  *)
    echo "usage: $0 --local | --pr <N>" >&2; exit 2 ;;
esac
