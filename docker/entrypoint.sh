#!/usr/bin/env bash
# Container startup: clones the repository on first run, then starts the orchestrator.
# Git identity = the board's: only its account appears on GitHub (no bot account).
set -euo pipefail
: "${GH_TOKEN:?GH_TOKEN required: fine-grained token of the board account}"
: "${CLAUDE_CODE_OAUTH_TOKEN:?CLAUDE_CODE_OAUTH_TOKEN required: claude setup-token}"
: "${REPO:?REPO=owner/name required}"
: "${GIT_AUTHOR_NAME:?GIT_AUTHOR_NAME required: your GitHub name}"
: "${GIT_AUTHOR_EMAIL:?GIT_AUTHOR_EMAIL required: your GitHub noreply address}"

export GIT_COMMITTER_NAME="$GIT_AUTHOR_NAME" GIT_COMMITTER_EMAIL="$GIT_AUTHOR_EMAIL"
gh auth setup-git
git config --global user.name "$GIT_AUTHOR_NAME"
git config --global user.email "$GIT_AUTHOR_EMAIL"

if [ ! -d /workspace/repo/.git ]; then
  gh repo clone "$REPO" /workspace/repo
fi
# The repository's commit-msg hook: rejects any AI attribution
git -C /workspace/repo config core.hooksPath .githooks

exec bash /workspace/repo/factory/orchestrator.sh
