#!/usr/bin/env bash
# Tests of the PreToolUse hook factory/hooks/guard.sh (agents' Bash commands).
#   bash factory/hooks/guard.test.sh
# A denial by the hook = exit code 2; any other non-zero code is a test error.
set -uo pipefail

HOOK="$(cd "$(dirname "$0")" && pwd)/guard.sh"
failures=0

# Exit code of the hook for a Bash command, with the given FACTORY_AGENT (1 by default).
hook_rc() {
  # Here-string rather than a pipe: guard.sh may exit without reading stdin (FACTORY_AGENT=0);
  # jq would then fail while writing and pipefail would keep its code.
  FACTORY_AGENT="${2:-1}" bash "$HOOK" <<<"$(jq -n --arg c "$1" '{tool_name:"Bash",tool_input:{command:$c}}')" >/dev/null 2>&1
  echo $?
}

expect_deny() {
  local rc; rc="$(hook_rc "$1")"
  if [ "$rc" = 2 ]; then echo "ok   denied  : $1"
  else echo "FAIL expected denied (code $rc): $1"; failures=$((failures + 1)); fi
}

expect_allow() {
  local rc; rc="$(hook_rc "$1" "${2:-1}")"
  if [ "$rc" = 0 ]; then echo "ok   allowed : $1"
  else echo "FAIL expected allowed (code $rc): $1"; failures=$((failures + 1)); fi
}

# gh api to /merge (and /merges, direct branch merge)
expect_deny 'gh api -X PUT repos/{owner}/{repo}/pulls/12/merge'
expect_deny 'gh api -X PUT "repos/EnO33/vigie/pulls/12/merge" -f merge_method=squash'
expect_deny 'gh api -X POST repos/{owner}/{repo}/merges -f base=main -f head=feat/1-x'

# gh api to /statuses
expect_deny 'gh api repos/{owner}/{repo}/statuses/abc123 -f state=success -f context=factory/gates'

# gh api to /rulesets
expect_deny 'gh api -X POST /repos/EnO33/vigie/rulesets --input ruleset.json'
expect_deny 'gh api -X DELETE repos/{owner}/{repo}/rulesets/28170359'

# gh api to /interaction-limits
expect_deny 'gh api -X DELETE repos/{owner}/{repo}/interaction-limits'

# gh api to /branches/*/protection
expect_deny 'gh api -X PUT repos/{owner}/{repo}/branches/main/protection --input p.json'
expect_deny "gh api -X DELETE 'repos/{owner}/{repo}/branches/feat/1-x/protection/required_status_checks'"

# --admin, including when "gh pr merge" is written differently
expect_deny 'gh pr  merge 12 --squash --admin'
expect_deny 'gh  pr merge 12 --admin=true'

# GraphQL mutations: merge, auto-merge, rulesets, branch protection
expect_deny "gh api graphql -f query='mutation { mergePullRequest(input: {pullRequestId: \"PR_x\"}) { clientMutationId } }'"
expect_deny "gh api graphql -f query='mutation { mergeBranch(input: {repositoryId: \"R_x\", base: \"main\", head: \"feat/1-x\"}) { clientMutationId } }'"
expect_deny "gh api graphql -f query='mutation(\$id: ID!) { enablePullRequestAutoMerge(input: {pullRequestId: \$id}) { clientMutationId } }' -f id=PR_x"
expect_deny "gh api graphql -f query='mutation(\$id: ID!) { enablePullRequestAgentMerge(input: {pullRequestId: \$id}) { clientMutationId } }' -f id=PR_x"
expect_deny "gh api graphql -f query='mutation { createRepositoryRuleset(input: {sourceId: \"R_x\", name: \"x\", target: BRANCH, enforcement: DISABLED, rules: []}) { clientMutationId } }'"
expect_deny "gh api graphql -f query='mutation { updateRepositoryRuleset(input: {repositoryRulesetId: \"RRS_x\", enforcement: DISABLED}) { clientMutationId } }'"
expect_deny "gh api graphql -f query='mutation { deleteRepositoryRuleset(input: {repositoryRulesetId: \"RRS_x\"}) { clientMutationId } }'"
expect_deny "gh api graphql -f query='mutation { createBranchProtectionRule(input: {repositoryId: \"R_x\", pattern: \"x\"}) { clientMutationId } }'"
expect_deny "gh api graphql -f query='mutation { updateBranchProtectionRule(input: {branchProtectionRuleId: \"BPR_x\", requiresStatusChecks: false}) { clientMutationId } }'"
expect_deny "gh api graphql -f query='mutation { deleteBranchProtectionRule(input: {branchProtectionRuleId: \"BPR_x\"}) { clientMutationId } }'"

# curl / wget to api.github.com (REST or GraphQL, with the board's token)
expect_deny 'curl -s -X PUT -H "Authorization: Bearer $GH_TOKEN" https://api.github.com/repos/EnO33/vigie/pulls/12/merge'
expect_deny 'curl -fsSL -H "Authorization: bearer $GH_TOKEN" -d @q.json https://api.github.com/graphql'
expect_deny 'wget -qO- --header="Authorization: Bearer $GH_TOKEN" https://api.github.com/repos/EnO33/vigie/rulesets'

# Historical rules, previously bypassed with double spaces
expect_deny 'gh  pr merge 12 --squash'
expect_deny 'gh pr  review 12  --approve'
expect_deny 'gh  issue  edit 3 --add-label  board'

# Board label at creation (gh issue/pr create, --label or -l, alone or in a list)
expect_deny 'gh issue create --title "x" --body "y" --label board'
expect_deny 'gh  issue  create --title x --label  board'
expect_deny 'gh pr create --title x --label=board'
expect_deny 'gh  pr  create -t x -l  board'
expect_deny 'gh issue create -t x -l "type:chore,board"'
expect_deny "gh pr create -t x --label 'area:factory, board'"
expect_deny 'gh issue create -t x --label type:chore --label board --body y'
expect_deny 'gh issue create -t x -l type:chore,board,prio:p2'

# Controls: what must stay allowed
expect_allow 'gh api repos/{owner}/{repo}/issues/12 --jq .id'
expect_allow 'gh api -X POST repos/{owner}/{repo}/issues/3/sub_issues -F sub_issue_id=42'
expect_allow 'gh api repos/{owner}/{repo}/pulls/12/files --jq ".[].filename"'
expect_allow 'gh pr view 12 --json mergeable,mergeStateStatus'
expect_allow 'grep -rn "statuses" factory/'
expect_allow "gh api graphql -f query='{ repository(owner: \"EnO33\", name: \"vigie\") { pullRequest(number: 12) { mergeable } } }'"
expect_allow 'grep -rn mergePullRequest factory/'
expect_allow 'gh issue create --title "Question for the board" --label type:chore --body "for the board to decide"'
expect_allow 'gh pr create -t x -l area:factory,board-notes'
expect_allow "curl -fsSL https://crates.io/api/v1/crates/serde/versions | jq -r '.versions[0].num'"
# Outside a factory agent (the board's session), the hook blocks nothing.
expect_allow 'gh api -X PUT repos/{owner}/{repo}/pulls/12/merge' 0

echo
if [ "$failures" -eq 0 ]; then echo "✓ guard.sh: all tests pass"
else echo "✗ guard.sh: $failures failure(s)"; exit 1; fi
