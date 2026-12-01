# Freshness — do not code with the agents' outdated knowledge

Models have a cutoff date. They know crate versions and APIs that may have changed since.
Golden rule: **the model's memory is never a source of truth**.

## Sources of truth, in order

1. **The exact source code of the resolved version**, available locally:
   `~/.cargo/registry/src/*/<crate>-<version>/` (the version is in `Cargo.lock`).
2. **Locally generated docs**: `cargo doc -p <crate> --no-deps`, then read `target/doc/`.
3. **The registry**: `cargo info <crate>` (latest version, features, MSRV).
4. The crate's release notes / CHANGELOG (in the source folder, or online).
5. Last: the model's memory, only for stable language concepts.

## Rules in force

| Rule | Mechanism |
|---|---|
| Toolchain always up to date | `rust-toolchain.toml` → `channel = "stable"` (floating); Docker image `rust:1` |
| Latest edition | `edition = "2024"`; an edition bump = an issue opened by `tech-watch` |
| Never a version written from memory | before adding a crate: `cargo info <crate>`, then the version in `[workspace.dependencies]`, then `cargo add <crate> -p <member>` |
| Deprecated APIs refused | lint `deprecated = "deny"` |
| Dependencies tracked | Dependabot (cargo, docker) daily + the `dependency-steward` agent |
| Vulnerabilities / yanked crates | `cargo deny check` in the gates |
| Context injected at every session | `SessionStart` hook: today's date, `rustc -V`, `cargo -V`, resolved direct dependencies |
| Weekly watch | `tech-watch` agent: Rust and key crate release notes → `docs/knowledge/LOG.md` + issues |

## 7-day delay and scope

- Always the **latest stable release** published **at least 7 days ago**. A newer one is noted,
  not adopted, except for a security fix. Never a pre-release.
- The rule applies to **everything** that has a version: toolchain, crates, Docker images, Node,
  CLIs, Claude Code plugins (`factory/plugins.lock`), Claude Code settings (official schema).
- Single procedure: the `check-versions` skill.

## Do not conclude too fast

A hint is not proof. Before asserting that an API exists, that a version fixes a bug, that a
setting does what we think: a command or a reading of the source, cited. Whatever could not be
verified is written down as "not verified".

## When an agent is unsure about an API

It **reads the source** of the resolved version before writing the code. A reviewer who sees a
call whose existence is not obvious asks for the proof (path of the source file).
