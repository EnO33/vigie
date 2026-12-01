#!/usr/bin/env bash
# Attaches issue <child> as a sub-issue of <parent> (GitHub REST API; gh has no native flag).
set -euo pipefail
parent="${1:?usage: link-sub-issue.sh <parent> <child>}"
child="${2:?usage: link-sub-issue.sh <parent> <child>}"
child_id="$(gh api "repos/{owner}/{repo}/issues/$child" --jq .id)"
gh api -X POST "repos/{owner}/{repo}/issues/$parent/sub_issues" -F sub_issue_id="$child_id" --jq '.number' >/dev/null
echo "#$child attached to #$parent"
