# ADR-0003 — BYOK AI (user API key) or a local model

- Status: accepted
- Date: 2026-11-26

## Context

Signing in with a consumer subscription (Claude, ChatGPT…) from a third-party application is
generally not allowed by the providers' terms. An API key, on the other hand, is made for this,
and a local model (Ollama) sends no data out at all.

## Decision

Providers supported through an API key: Anthropic, OpenAI, Mistral. Plus Ollama locally, with no key.
Keys are stored in the OS keychain through the `SecretStore` port.

## Consequences

No Vigie backend. Users pay their provider per use and see exactly what goes out.
