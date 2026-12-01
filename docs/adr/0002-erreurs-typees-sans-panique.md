# ADR-0002 — Typed errors, zero panics

- Status: accepted
- Date: 2026-11-26

## Decision

- Errors: one `thiserror` enum per crate, propagated with `?`. `anyhow`/`eyre` are banned
  (equivalents of `unknown`).
- `unwrap`, `expect`, `panic!`, indexing, arithmetic overflow and `catch_unwind` are forbidden outside tests.
- `#[allow]` is forbidden; only `#[expect(lint, reason = "...")]` is accepted.
- Release: `panic = "abort"`.

## Consequences

More verbose code, but every failure path is visible in the signatures. Residual panics can
only come from dependencies, and they are immediately visible.
Details: `docs/engineering/RUST_STRICT.md`.
