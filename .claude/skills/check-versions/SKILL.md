---
name: check-versions
description: Checks at the source, now, the latest stable versions of the Rust toolchain, crates, Docker images, Node, pinned Claude Code plugins and CLIs, then updates what is allowed and opens issues for the rest. Use for "/check-versions", "are we up to date", before adding or pinning anything, before any claim about a version or an API.
---

# check-versions

A version is **never** written from memory. A conclusion is **never** drawn without proof:
each line of the report cites the command that establishes it. Whatever could not be verified is
written "not verified", never guessed.

## Sources, queried now

| What | Command |
|---|---|
| Rust stable | `curl -fsSL https://static.rust-lang.org/dist/channel-rust-stable.toml \| grep -m1 -A2 '^\[pkg.rustc\]'` then `rustc -V` |
| Crate | `cargo info <crate>` (version, MSRV, licence); dates: `curl -fsSL https://crates.io/api/v1/crates/<crate>/versions \| jq -r '.versions[:5][] \| "\(.num) \(.created_at) yanked=\(.yanked)"'` |
| A crate's API | source of the resolved version: `~/.cargo/registry/src/*/<crate>-<version>/` (after `cargo fetch`) |
| Docker image | `curl -fsSL https://hub.docker.com/v2/repositories/library/<image>/tags/<tag> \| jq -r .last_updated`; digest: `docker buildx imagetools inspect <image>:<tag>` |
| Node LTS | `curl -fsSL https://nodejs.org/dist/index.json \| jq -r '[.[] \| select(.lts != false)][0] \| "\(.version) \(.date)"'` |
| Plugin / skill (`factory/plugins.lock`) | `gh api repos/<o>/<r>/releases --jq '[.[] \| select(.prerelease==false and .draft==false)][0:3][] \| "\(.tag_name) \(.published_at)"'`, then tag → commit: `gh api repos/<o>/<r>/git/ref/tags/<tag> --jq '.object.type+" "+.object.sha'` (if `tag`, dereference with `git/tags/<sha>` until `commit`) |
| A CLI option | `<cli> --help` of the installed version (`claude`, `gh`, `cargo <tool>`) |
| Claude Code setting | `curl -fsSL https://json.schemastore.org/claude-code-settings.json \| jq '.properties.<key>'` |

## Rules

1. **7-day delay**: a release less than 7 days old is noted, not adopted, except for a security
   fix (a cited RustSec advisory, GHSA or CVE).
2. **No pre-release.**
3. **Major bump**: read the release notes and the migration guide in the source before anything
   else; it is a separate story (`type:chore`, `build(deps)!:`).
4. **Protected files** (`factory/plugins.lock`, `rust-toolchain.toml`, `docker/`, lints):
   the agent does not modify them; it opens an `area:factory` issue with the exact line to change,
   the source and the verification date.
5. Cross-check two sources when possible (registry + Git tag, Docker Hub + digest).

## Steps

1. List what is pinned: `Cargo.toml` (`[workspace.dependencies]`), `Cargo.lock`,
   `docker/agent.Dockerfile`, `factory/plugins.lock`, `rust-toolchain.toml`.
2. Query each source above.
3. Apply what is allowed (patch/minor crates past the delay) with `cargo update -p <crate>`
   or a story; open an issue for each protected or major item.
4. Add a dated entry to `docs/knowledge/LOG.md`.
5. Report: **changed**, **held back (and why)**, **not verified**.
