# ADR-0001 — Hexagonal Cargo workspace

- Status: accepted
- Date: 2026-11-26

## Context

A browser mixes domain logic (tabs, sessions, AI policy) with heavy integrations
(web engine, network, keychain). Agents must be able to test the logic without a graphical
interface, inside Docker, and the web engine must stay replaceable.

## Decision

A Cargo workspace split into layers (`domain` → `app` → `adapter-*` → `shell`), with dependencies
pointing inwards only, checked by `cargo xtask arch`. Ports are traits in `vigie-app`.
`vigie-shell` is the only composition root.

## Consequences

- `domain` and `app` are tested in milliseconds, without an engine or a network.
- Changing engines (WebView2 → CEF) = writing a new adapter.
- Cost: more crates, and a dependency allowlist to maintain (an ADR to widen it).
