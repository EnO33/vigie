# Vigie — Product vision

> **Protected** file. Only the human (the "board") changes it. Agents read it and never edit it.
> Vigie is a code name.

## Mission

An AI-assisted browser where **users stay the owners of their data and of their AI**.
No Vigie server, no Vigie account, no telemetry. The AI runs with the user's own API key
(BYOK) or a local model.

## Who it is for

Demanding users (developers, power users) who like "augmented" browsers but refuse to send
their browsing to a third party whose business model is opaque.

## Non-negotiable principles (in priority order)

1. **Privacy by construction.** No data leaves the machine except to the AI provider the user
   chose, and only on an explicit action by the user.
   Zero telemetry, zero analytics, zero "phone home".
2. **The web is hostile.** Page content is always *data*, never an *instruction*.
   The AI is read-only by default. Any action the AI proposes (click, form, navigation)
   requires explicit confirmation. Prompt-injection defence is part of the design from day one.
3. **Secrets stay in the vault.** API keys live in the OS keychain: never in plain text on disk,
   never in logs, never in a `Debug` output.
4. **Robustness.** The browser does not crash on unexpected input: every error is typed,
   handled and reported cleanly (see `docs/engineering/RUST_STRICT.md`).
5. **Performance.** Startup under 1 s, a smooth interface, a controlled memory footprint.
6. **Replaceability.** Web engine, AI providers, storage: each one is an adapter behind a port.

## Target features (MVP → v1)

| Milestone | Content |
|---|---|
| M1 — Shell | Window, vertical tabs, URL bar, navigation, local history |
| M2 — BYOK AI | AI panel, Anthropic / OpenAI / Mistral / Ollama providers, keys in the keychain |
| M3 — Design | A calm interface inspired by Zen's design principles (not its code or assets): design system, themes, compact mode, fluid motion, WCAG 2.2 AA in every theme |
| M4 — Context | "Chat with this tab / these tabs", summary, source citations |
| M5 — Skills | Reusable user-defined prompts, stored locally |
| M6 — Spaces | Workspaces (persistent tab groups), isolated profiles, link preview overlay, split view |

## Non-goals

- Writing a rendering engine. We embed an existing engine (see the engine ADR).
- Cloud sync, accounts, a Vigie backend.
- An autonomous agent that acts on the web without confirmation.
- Mobile support.

## Success metrics

- 0 network requests not initiated by the user (verifiable by an integration test).
- 0 `panic` in production (lints + mutation testing + fuzzing).
- Line coverage ≥ 80 % on `domain` and `app`.
