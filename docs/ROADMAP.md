# Roadmap

> Maintained by the `product-owner` agent. Each line becomes a GitHub epic (`type:epic`).
> The order is the priority. Derived from `VISION.md`.

## M1 — Shell

1. **Engine and UI toolkit spike** ([#11](https://github.com/EnO33/vigie/issues/11)): compare WebView2/wry, CEF (crate `cef`) and the interface
   toolkit (chrome webview vs native UI). Deliverable: ADR-0004 with a measured throwaway prototype
   (startup, memory, multi-webview, control of the engine's telemetry).
2. **`PageEngine` port + chosen adapter** ([#40](https://github.com/EnO33/vigie/issues/40)): open a page, navigate, title/URL events.
3. **Tab model → UI** ([#84](https://github.com/EnO33/vigie/issues/84)): vertical tab bar wired to `vigie-domain::tab`.
4. **URL bar** ([#116](https://github.com/EnO33/vigie/issues/116)): input → `WebUrl` or search (configurable search engine).
5. **Local history** ([#155](https://github.com/EnO33/vigie/issues/155)): SQLite adapter, no data leaves the machine.

## M2 — BYOK AI

6. **Keychain** ([#199](https://github.com/EnO33/vigie/issues/199)): `SecretStore` adapter on the OS keychain.
7. **`LlmProvider` port** ([#230](https://github.com/EnO33/vigie/issues/230)) + Anthropic, OpenAI, Mistral, Ollama adapters (streaming).
8. **AI panel**: conversation, provider choice, error handling (invalid key, quota).

## M3 — Context

9. **Content extraction** from the active tab (readable text), treated as untrusted data.
10. **Prompt-injection defence**: strict separation of instructions / content, adversarial tests.
11. **Multiple tabs** and source citations.

## M4 — Skills · M5 — Spaces

To be detailed by the PO once M3 is done.
