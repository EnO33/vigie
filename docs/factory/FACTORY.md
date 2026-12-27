# The software factory

A miniature company: each agent has **one role, one scope, its own rights**. The GitHub backlog
is the only shared memory. No human in the decision loop: agents make the decisions and they are
**validated by objective gates**, not by another LLM alone.

## Org chart

| Role | Agent (`.claude/agents/`) | Model | Produces | Never does |
|---|---|---|---|---|
| Board (human) | — | — | `VISION.md`, weekly report read asynchronously, kill switch | block the flow |
| Product Owner | `product-owner` | opus | Epics, priorities, backlog triage, `docs/ROADMAP.md` | write code |
| Architect | `architect` | opus | Ready-to-code sub-issues, ADRs | implement a story |
| Developer | `developer` | sonnet | One PR per story, in TDD | touch protected files |
| Reviewer | `reviewer` | opus | Quality review (`/code-review`, `/simplify`) | fix the code itself |
| Security auditor | `security-auditor` | opus | Security review (`/security-review`) + threat model | approve an unaudited PR |
| Dependency steward | `dependency-steward` | haiku | Triage of Dependabot PRs | bump a major version without an issue |
| Tech watch | `tech-watch` | sonnet | `docs/knowledge/LOG.md`, upgrade issues | modify code |

## State machine (GitHub labels)

```
Epic   : status:backlog ─PO─▶ status:ready ─Architect─▶ status:in-progress ─(all sub-issues closed)─▶ closed
Story  : status:backlog ─PO (triage)─▶ status:ready ─Dev─▶ status:in-progress ─PR─▶ status:in-review
         status:in-review ─Reviewer + Security─▶ review:approved + security:approved ─green gates─▶ merge (closed)
                          └──────────────▶ status:changes-requested ─Dev─▶ status:in-review
         status:blocked : unresolved dependency, the architect arbitrates
                          (also a review question only the architect can settle: the story
                          goes blocked, its PR stays changes-requested, then back to in-review)
```

Other labels: `type:epic|story|bug|chore`, `prio:p0|p1|p2`, `area:domain|app|adapter|shell|factory`.

## Orchestrator loop (`factory/orchestrator.sh`)

A **pull** system: finish before starting. On each tick, the first rule that applies wins:

1. PR in `status:changes-requested` → `developer` fixes it.
2. PR in `status:in-review` without a verdict → `reviewer`, then `security-auditor`.
3. PR approved twice → `factory/gates.sh` → squash merge if green, otherwise `changes-requested`.
4. Open Dependabot PR → `dependency-steward`.
5. Story in `status:ready` (WIP < `WIP_LIMIT`) → `developer`.
6. Epic in `status:ready` without sub-issues → `architect`.
7. Issue in `status:blocked` → `architect` arbitrates.
8. Untriaged story, chore or bug (`status:backlog` or no `status:*`, outside `board` and
   `area:factory`), at most every 2 h (`TRIAGE_HOURS`) → `product-owner` triages the backlog:
   closes what is done, obsolete or duplicated, fills the ready queue up to 3 useful issues.
9. Nothing ready → `product-owner` plans the next epic.

Once a week: `tech-watch`, then the `product-owner` report (a `type:report` issue).
When the Claude usage limit is reached, the orchestrator waits and resumes (backoff).

Disk: before each tick, the orchestrator removes the agent worktrees (`/workspace/wt/<n>`, each
with a `target/` of several GB) whose issue or PR `<n>` is closed, and those without a number left
unchanged for 24 h (`WT_IDLE_HOURS`). If the workspace disk still holds more than
`MAX_DISK_USED_GB` (150 by default), the factory pauses and notifies the board, then resumes on
its own once space is back. Docker's data disk grows on the host and does not shrink by itself:
after a big cleanup, compact `docker_data.vhdx` (Docker Desktop stopped, `diskpart` →
`compact vdisk`).

## Gates (`factory/gates.sh`) — what replaces human review

| Gate | Command | Blocks if |
|---|---|---|
| Format | `cargo fmt --check` | formatting diff |
| Strict lints | `cargo clippy --all-targets -- -D warnings` | a single warning |
| Production build | `cargo check --workspace --locked` (default features) | production code needs a test-only feature |
| Tests | `cargo test --workspace --locked` | a failure |
| Architecture | `cargo xtask arch` | a forbidden dependency between layers |
| Supply chain | `cargo deny check` | CVE, licence, banned crate (`anyhow`…), unknown source |
| Coverage | `cargo llvm-cov --fail-under-lines 80` | < 80 % |
| Mutation | `cargo mutants --in-diff` | a surviving mutant in changed code |
| Integrity | diff of protected files | a PR weakens the rules |
| Attribution | commits, PR title and body vs `factory/attribution.patterns` | a mention of Claude/AI, a `Co-Authored-By` |

The result is published as the `factory/gates` **commit status** on GitHub. Everything runs
locally, in Docker. The (squash) merge is done in the board's name, with a controlled message,
and only if the PR head is the one the gates validated (`--match-head-commit`).

## A single GitHub account: yours

The factory uses your token and your Git identity: **only your account appears** as author and
contributor. No bot account, no AI attribution (Claude Code's `attribution` setting left empty,
`commit-msg` hook, PreToolUse hook and the "attribution" gate). Squash commits of Dependabot PRs
are also signed with your address; Dependabot remains the author of its PRs, which is unavoidable.

## Protected files (anti-cheating)

An agent in a hurry may be tempted to weaken a lint to get through. Agents cannot modify
(PreToolUse hook), and the gates reject any PR that modifies: `VISION.md`, `CLAUDE.md`, `docs/factory/`, `docs/engineering/`,
`clippy.toml`, `deny.toml`, `rustfmt.toml`, `rust-toolchain.toml`, `.claude/`, `.zed/`, `.githooks/`, `.github/`, `docker/`, `docker-compose.yml`,
`factory/` (including `plugins.lock`), `xtask/`, `.cargo/`, or the `[workspace.lints*]` and
`[profile*]` sections of the root `Cargo.toml`.

The board changes these files in a PR labelled **`board`**: the factory ignores it entirely,
and the board merges it itself (administrator rights on the branch rule).

## Skills and plugins

Pinned by SHA in `factory/plugins.lock` (latest release ≥ 7 days old), installed in the Docker
image by `factory/bin/install-plugins.sh`. Role → skills mapping: `CLAUDE.md`.

| Source | Contribution |
|---|---|
| caveman (JuliusBrussee) | compressed communication (hooks) |
| ponytail (DietrichGebert) | simplicity, YAGNI (hooks), `ponytail-review` |
| ECC (affaan-m) | `rust-patterns`, `rust-testing`, `hexagonal-architecture`, `architecture-decision-records`, `security-review`; ~28 Node hooks |
| mattpocock/skills | `to-spec`, `to-tickets`, `domain-modeling`, `code-review`, `diagnosing-bugs`, `tdd` |
| impeccable (pbakaus), hallmark (Nutlope) | interface quality (shell crate) |
| security-audit (Cloudflare) | full audit via `security-audit-run` |
| Project skills | `check-versions`, `tdd`, `work-issue`, `next-issue`, `plan-epic`, `security-audit-run` (adapted from your projects) |

## Token economy

- **caveman** for all inter-agent exchanges, review comments and logs.
  Issues, ADRs and docs stay in clear prose, in English (a human can audit them).
- Small stories (≤ 1 human day, ≤ ~300 lines of diff): less context per session.
- Model matched to the role (haiku → sonnet → opus).
- `WIP_LIMIT=1` to start with.
