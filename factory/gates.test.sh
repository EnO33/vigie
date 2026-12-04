#!/usr/bin/env bash
# Tests of the "gates.sh --pr" path: a red step must publish the failure status.
#   bash factory/gates.test.sh
# Throwaway environment: a bare origin (main = current HEAD, refs/pull/7/head = main + a clean
# commit), a fake cargo that fails on the requested step and a fake gh that records the
# published statuses instead of calling GitHub.
set -uo pipefail

GATES="$(cd "$(dirname "$0")" && pwd)/gates.sh"
REPO_ROOT="$(git -C "$(dirname "$0")" rev-parse --show-toplevel)"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT
failures=0

mkdir -p "$TMP/bin"
cat >"$TMP/bin/cargo" <<'EOF'
#!/usr/bin/env bash
# fake cargo: records the step, fails if it is FAIL_STEP. At the test step, also fails if
# REQUIRE_FILE is missing, or if all the files of BREAK_IF_ALL are present together.
echo "$1" >>"$GATES_TEST_DIR/calls"
[ "$1" = "${FAIL_STEP:-}" ] && { echo "fake cargo: $1 failed" >&2; exit 1; }
if [ "$1" = test ]; then
  if [ -n "${REQUIRE_FILE:-}" ] && [ ! -f "$REQUIRE_FILE" ]; then
    echo "fake cargo: $REQUIRE_FILE missing" >&2; exit 1
  fi
  if [ -n "${BREAK_IF_ALL:-}" ]; then
    all=1; for f in $BREAK_IF_ALL; do [ -f "$f" ] || all=0; done
    [ "$all" = 0 ] || { echo "fake cargo: broken combination" >&2; exit 1; }
  fi
fi
exit 0
EOF
cat >"$TMP/bin/gh" <<'EOF'
#!/usr/bin/env bash
# fake gh: fixed PR title and body; "gh api …/statuses/… -f state=X" records X.
case "$1 $2" in
  "pr view") printf 'docs: test\nBody of the test PR.\n' ;;
  api\ *)
    for arg in "$@"; do
      case "$arg" in
        */statuses/*) echo "${arg##*/}" >>"$GATES_TEST_DIR/status-shas" ;;
        state=*) echo "${arg#state=}" >>"$GATES_TEST_DIR/statuses" ;;
      esac
    done ;;
esac
exit 0
EOF
chmod +x "$TMP/bin/cargo" "$TMP/bin/gh"

git init -q --bare --initial-branch=main "$TMP/origin.git"
git -C "$REPO_ROOT" push -q "$TMP/origin.git" HEAD:refs/heads/main
git clone -q "$TMP/origin.git" "$TMP/wd"
# Base without tool tests (tools/*_test.sh): the "tools" step is tested separately, by PRs 13
# to 15, with fast fake tests.
tool_tests="$(git -C "$TMP/wd" ls-files -- 'tools/*_test.sh')"
if [ -n "$tool_tests" ]; then
  git -C "$TMP/wd" rm -q -- $tool_tests  # intended word splitting: one path per word
  git -C "$TMP/wd" -c core.hooksPath=/dev/null -c user.name=t -c user.email=t@example.invalid \
    commit -q -m "test: base without tool tests"
  git -C "$TMP/wd" push -q origin HEAD:refs/heads/main
fi
git -C "$TMP/wd" -c core.hooksPath=/dev/null -c user.name=t -c user.email=t@example.invalid \
  commit -q --allow-empty -m "docs: test"
git -C "$TMP/wd" push -q origin HEAD:refs/pull/7/head
# PR 8: replaces gates.sh with a script that approves everything.
printf '#!/usr/bin/env bash\nexit 0\n' >"$TMP/wd/factory/gates.sh"
git -C "$TMP/wd" -c core.hooksPath=/dev/null -c user.name=t -c user.email=t@example.invalid \
  commit -q -am "chore: lenient gates"
git -C "$TMP/wd" push -q origin HEAD:refs/pull/8/head

# PRs behind main, all started from an older base B. main then moves on:
# C restores a tooling test missing from B, D changes the 1st line of the README, E adds
# marqueur-main. No PR touches a protected file.
g() { git -C "$TMP/wd" -c core.hooksPath=/dev/null -c user.name=t -c user.email=t@example.invalid "$@"; }
g checkout -q -B base origin/main
g rm -q factory/orchestrator-notify.test.sh
g commit -q -m "chore: base without the ntfy test"
B="$(git -C "$TMP/wd" rev-parse HEAD)"
# PR 9: behind, no conflict.
g checkout -q -B pr9 "$B"
g commit -q --allow-empty -m "docs: PR started from the old base"
g push -q origin pr9:refs/pull/9/head
# PR 11: changes the same README line as D (conflict).
g checkout -q -B pr11 "$B"
sed -i '1s/.*/# Vigie (PR)/' "$TMP/wd/README.md"
g commit -q -am "docs: README title on the PR side"
g push -q origin pr11:refs/pull/11/head
# PR 12: adds marqueur-pr, which breaks only together with marqueur-main (E).
g checkout -q -B pr12 "$B"
echo pr >"$TMP/wd/marqueur-pr"; g add marqueur-pr
g commit -q -m "feat: marker on the PR side"
g push -q origin pr12:refs/pull/12/head
# main: C, D, E.
g checkout -q base
g checkout -q origin/main -- factory/orchestrator-notify.test.sh
g commit -q -m "chore: main gets the ntfy test"
sed -i '1s/.*/# Vigie (main)/' "$TMP/wd/README.md"
g commit -q -am "docs: README title on the main side"
echo main >"$TMP/wd/marqueur-main"; g add marqueur-main
g commit -q -m "feat: marker on the main side"
g push -q origin base:refs/heads/main

# PRs 13 and 14: a tool test (tools/*_test.sh) that fails, one that passes.
tool_pr() {  # tool_pr <n> <exit code>
  g checkout -q -B "pr$1" base
  mkdir -p "$TMP/wd/tools/demo"
  printf '#!/usr/bin/env bash\necho "fake tool test: code %s"\necho x >>"$GATES_TEST_DIR/tool-runs"\nexit %s\n' \
    "$2" "$2" >"$TMP/wd/tools/demo/factice_test.sh"
  chmod +x "$TMP/wd/tools/demo/factice_test.sh"  # otherwise, on Linux, disk mode ≠ index
  g add tools/demo/factice_test.sh
  g update-index --chmod=+x tools/demo/factice_test.sh
  g commit -q -m "test: fake tool (code $2)"
  g push -q origin "pr$1:refs/pull/$1/head"
}
tool_pr 13 1
tool_pr 14 0

# Runs "gates.sh --pr <N>" (7 by default); empty FAIL_STEP = no failure.
run_pr() {
  : >"$TMP/calls"; : >"$TMP/statuses"; : >"$TMP/status-shas"; rm -f "$TMP/tool-runs"
  (cd "$TMP/wd" && PATH="$TMP/bin:$PATH" GATES_TEST_DIR="$TMP" FAIL_STEP="$1" \
    bash "$GATES" --pr "${2:-7}" >"$TMP/out" 2>&1)
}

last_status() { tail -n 1 "$TMP/statuses"; }

check() {
  local label="$1" want="$2" got; got="$(last_status)"
  if [ "$got" = "$want" ]; then echo "ok   $label: status $got"
  else
    echo "FAIL $label: status \"$got\", expected \"$want\""; failures=$((failures + 1))
    sed 's/^/     | /' "$TMP/out" | tail -n 15
  fi
}

run_pr ""
check "no red step" success

# A run killed before its EXIT trap (container restart, PR #337) leaves its worktree behind.
# Legacy layout: that worktree holds the local branch gates/pr-7, so a fetch into that branch
# is refused. The next run must not depend on it.
g fetch -q origin "pull/7/head:gates/pr-7"
g worktree add -q "$TMP/killed-legacy" gates/pr-7
run_pr ""
check "worktree left by a killed run (legacy branch gates/pr-7)" success
# Current layout: the killed run left a detached worktree on the PR head.
g worktree add -q --detach "$TMP/killed-detached" "refs/factory-gates/pr-7"
run_pr ""
check "worktree left by a killed run (detached)" success
g worktree remove --force "$TMP/killed-legacy"
g worktree remove --force "$TMP/killed-detached"
g branch -q -D gates/pr-7

for step in fmt clippy test xtask deny llvm-cov; do
  run_pr "$step"
  check "cargo step $step red" failure
  # set -e must stop the checks at the red step: the next one does not run.
  next="$(grep -A1 -x "$step" "$TMP/calls" | sed -n 2p)"
  if [ -n "$next" ]; then
    echo "FAIL cargo step $step red: \"$next\" ran after the failure"; failures=$((failures + 1))
  fi
done

# PR behind without conflict: tooling tests taken from main, gates judged on the merge
# (the fake cargo requires marqueur-main, which only exists on main).
export REQUIRE_FILE=marqueur-main
run_pr "" 9
check "PR behind without conflict: gates on the merge with main" success
unset REQUIRE_FILE
head9="$(git -C "$TMP/wd" rev-parse refs/heads/pr9)"
if [ "$(sort -u "$TMP/status-shas")" = "$head9" ]; then echo "ok   status published on the PR head, not on the merge"
else echo "FAIL status published on \"$(sort -u "$TMP/status-shas" | paste -sd' ' -)\", expected $head9"; failures=$((failures + 1)); fi

# PR in conflict with main: failure, explicit message, no cargo step.
run_pr "" 11
check "PR in conflict with main" failure
if grep -q "branch conflicts with main: needs updating" "$TMP/out"; then echo "ok   PR in conflict: explicit message"
else echo "FAIL PR in conflict: message missing"; failures=$((failures + 1)); fi
if [ -s "$TMP/calls" ]; then echo "FAIL PR in conflict: cargo ran"; failures=$((failures + 1))
else echo "ok   PR in conflict: no cargo step"; fi

# PR behind that breaks only once merged with main.
export BREAK_IF_ALL="marqueur-main marqueur-pr"
run_pr "" 12
check "PR behind that breaks once merged" failure
unset BREAK_IF_ALL

# "tools" step: the PR's tools/*_test.sh run, and their failure fails the gates.
run_pr "" 14
check "tool test that passes" success
expect_tool_runs() {
  if [ "$(grep -c x "$TMP/tool-runs" 2>/dev/null || echo 0)" = "$2" ]; then echo "ok   $1"
  else echo "FAIL $1: tool test run $(grep -c x "$TMP/tool-runs" 2>/dev/null || echo 0) times, expected $2"
    failures=$((failures + 1)); fi
}
expect_tool_runs "PR tool test executed" 1
run_pr "" 13
check "tool test that fails" failure
# GATES_SKIP_TOOL_TESTS is removed (env -u) on the --pr path: it cannot hide the failure.
export GATES_SKIP_TOOL_TESTS=1
run_pr "" 13
check "tool test that fails, GATES_SKIP_TOOL_TESTS=1 in the environment" failure
expect_tool_runs "GATES_SKIP_TOOL_TESTS ignored in --pr mode" 1
unset GATES_SKIP_TOOL_TESTS

# The checks come from the trusted gates.sh, not from the PR's copy.
run_pr "" 8
check "PR that replaces gates.sh with \"exit 0\"" failure

echo
if [ "$failures" -eq 0 ]; then echo "✓ gates.sh --pr: all tests pass"
else echo "✗ gates.sh --pr: $failures failure(s)"; exit 1; fi
