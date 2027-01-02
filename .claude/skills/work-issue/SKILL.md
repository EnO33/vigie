---
name: work-issue
description: Takes a Vigie story from reading to a green PR ready for review — read, verify the facts, branch, build in TDD, run the gates, open the PR. Use for "/work-issue 12", "work on issue 12", and by the developer agent.
argument-hint: "<issue number>"
---

# work-issue

Issue: `$ARGUMENTS`. Without a number: run `next-issue` and take the first one.

## 1. Understand

1. `gh issue view <n> --json number,title,body,labels,state,comments`. Stop (caveman comment
   on the issue) if it is closed, not `status:ready`, blocked by an open issue, or already has
   an open PR (`gh pr list --state open --search "<n> in:body"`).
2. Read `CLAUDE.md`, the cited ADRs, and only the files involved.
3. **Verify before concluding.** Every fact the issue depends on (a crate's API, a CLI option,
   an engine's behaviour) is checked at the source (`check-versions`, the crate source in
   `~/.cargo/registry/src/`, `--help`). An unverifiable fact → `status:blocked` + a comment
   for the architect, no assumption.

## 2. Plan

- Worktree from an up-to-date `origin/main`:
  `git fetch origin && git worktree add ../wt/<n> -b <type>/<n>-<slug> origin/main`.
- Turn the acceptance criteria into a list of tests. Look for what exists (newtypes, ports,
  errors) and extend it rather than duplicate it.

## 3. Build

- Skill `tdd`, innermost layer first. For idiomatic Rust: skills `ecc:rust-patterns`,
  `ecc:rust-testing`. For the interface (shell crate): `impeccable`, `hallmark`.

## 4. Verify

1. `factory/gates.sh --local` green.
2. `/simplify` on the diff; apply what removes duplication or dead code, then the gates again.
3. **README.** If the change makes a statement of `README.md` false or incomplete (feature state,
   shortcut, `config.toml` key, prerequisite, crate list, known issue), update it in the same PR.
   State only what works once this PR is merged. Nothing affected: leave it alone.

## 5. Deliver

1. Commit: Conventional subject with a scope, a body that says why, written to a temporary file
   outside the repository and committed with `git commit -F <file>`. **No mention of Claude or
   AI, no Co-Authored-By line** (the `commit-msg` hook refuses it).
2. `git push -u origin <branch>`.
3. `gh pr create --base main --body-file <file>`; title = commit subject; body:
   `## What`, `## Why`, `## Risks`, `## Validation` (gates, versions verified and how),
   `Closes #<n>`. Label `status:in-review`.
4. Do not merge. Caveman report: PR link, gates, what is not verified.

Everything you write (code, comments, commit, PR) is in English.
