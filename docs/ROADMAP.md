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
8. **AI panel** ([#704](https://github.com/EnO33/vigie/issues/704)): conversation, provider choice, error handling (invalid key, quota).

## M3 — Design

Direction: inspired by Zen Browser's principles (an interface that gets out of the way, a colour
per space, the page as a floating card). Original implementation only: no code, CSS, icons, names
or branding taken from Zen (MPL-2.0).

9. **Spike first** ([#856](https://github.com/EnO33/vigie/issues/856)): an ADR on what GTK + WebKit views allow (rounded page corners and margins, a
9. **Spike first** ([#856](https://github.com/EnO33/vigie/issues/856), ADR-0014): an ADR on what GTK + WebKit views allow (rounded page corners and margins, a
   tinted or gradient window background behind the pages, a sidebar sliding over the page in
   compact mode), measured with a throwaway prototype, and how screenshots reach a PR (`gh`
   cannot attach images: for example an orphan `screenshots` branch, never merged, linked from
   the PR body).
10. **Design system** ([#886](https://github.com/EnO33/vigie/issues/886)): tokens (colour, type, spacing, radius, elevation, motion) as the single
    source of the interface; fonts bundled, nothing loaded from the network.
11. **Themes**: follow the OS (light/dark), at least four curated themes including a high-contrast
    one, accent colour, optional gradient with grain; choice stored locally, applied without a
    restart. Includes the page as a floating card (rounded corners and a margin that shows the
    background, ADR-0014 C1; PO decision in [#880](https://github.com/EnO33/vigie/issues/880)).
12. **Compact mode**: sidebar hidden, revealed on hover or shortcut; density setting.
13. **Pinned essentials**: a grid of pinned site icons at the top of the sidebar.
14. **Motion**: tab open/close/switch, sidebar, panels; transform and opacity only, 60 fps
    measured, `prefers-reduced-motion` honoured.

Milestone acceptance: a test checks WCAG 2.2 AA contrast over every theme's tokens; keyboard
navigation and visible focus everywhere; startup stays under 1 s; every interface PR attaches
Xvfb screenshots of each theme for the board.

## M4 — Context

15. **Content extraction** from the active tab (readable text), treated as untrusted data.
16. **Prompt-injection defence**: strict separation of instructions / content, adversarial tests.
17. **Multiple tabs** and source citations.

## M5 — Skills

To be detailed by the PO once M4 is done.

## M6 — Spaces

To be detailed by the PO once M5 is done. Already planned:

- **Link preview overlay**: open a link in an overlay above the current page.
- **Split view**: two tabs side by side.
