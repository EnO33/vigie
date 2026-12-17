# ADR-0015 — Design tokens, bundled font and contrast check

- Status: proposed (accepted by the board on merge)
- Date: 2026-12-17
- Epic: #886 (roadmap item 10, design system). Prerequisites: ADR-0001 (hexagon), ADR-0002 (typed
  errors), ADR-0006 (chrome through `with_html`, CSP), ADR-0014 (C5 bundled font, "Lives in").
  Amends: ADR-0006 §4 (the CSP gains `font-src data:`; the chrome document is composed at start).

## Context

The chrome (`crates/vigie-adapter-wry/assets/chrome.html`) writes every colour, size and spacing
by hand, and its font is `14px sans-serif`, which changes with each machine's fontconfig. Items 11
to 14 of the roadmap (themes, compact mode, essentials, motion) need one source of visual values that
both the chrome's CSS and Rust can read (ADR-0014: the card margin and radius, the slide duration,
reach Rust as plain numbers, never as a GTK type). M3 promises WCAG 2.2 AA "in every theme", which
needs an automated check.

## Facts verified at the source (2026-12-17)

| # | Fact | Proof |
|---|---|---|
| F1 | Inter's latest stable release upstream is **v4.1**, published 2024-11-16, not a pre-release. Asset `Inter-4.1.zip`, 33,707,794 bytes, SHA-256 `9883fdd4a49d4fb66bd8177ba6625ef9a64aa45899767dde3d36aa425756b11e`. It holds `extras/ttf/Inter-*.ttf`, `extras/woff-hinted/Inter-Regular.woff2` (140,944 bytes), `Inter-Bold.woff2` (144,636 bytes), `InterVariable.ttf` and `LICENSE.txt` (4,380 bytes). | `gh api repos/rsms/inter/releases/latest`; download into a fresh temporary directory, `sha256sum`, `unzip -l` |
| F2 | Inter's licence is SIL OFL 1.1, "Copyright (c) 2016 The Inter Project Authors", with **no Reserved Font Name** declared. Condition 2: the copyright notice and licence may ship "as stand-alone text files … or in the appropriate machine-readable metadata fields". Condition 3 (RFN) does not apply, so a subset may keep a name containing "Inter". | `gh api repos/rsms/inter/contents/LICENSE.txt?ref=v4.1` |
| F3 | Subsetting tool: **fonttools 4.69.1** (PyPI, MIT, Python ≥ 3.11, uploaded 2026-11-25, so more than 7 days old). It is **not installed** in the factory image (`import fontTools` fails; Python 3.13.5 is present). Whether its WOFF2 output needs the `brotli` module: **not verified**. | `https://pypi.org/pypi/fonttools/json`; `python3 -c "import fontTools"` |
| F4 | WCAG 2.2 relative luminance: `L = 0.2126 R + 0.7152 G + 0.0722 B`, each channel linearised as `c/12.92` if `c ≤ 0.04045`, else `((c+0.055)/1.055)^2.4` (the threshold was 0.03928 before May 2021). Contrast ratio `(L1 + 0.05) / (L2 + 0.05)`, L1 the lighter. | `https://www.w3.org/TR/WCAG22/`, glossary |
| F5 | SC 1.4.3: text ≥ 4.5:1, large-scale text (≥ 18 pt, or 14 pt bold) ≥ 3:1; text of an **inactive** component has no requirement. SC 1.4.11: visual information required to identify UI components and states ≥ 3:1 against adjacent colours, except inactive components and appearance "determined by the user agent and not modified by the author". | same |
| F6 | Today's pairs, computed with F4: text `#222` on `#f6f5f4` 14.61, on `#fff` 15.91, on `#e8eefc` 13.69; error `#8a1c1c` on `#f6f5f4` 8.52, on `#fff` 9.28, on `#e8eefc` 7.98; muted `#4a4a4a` on `#fff` 8.86, on `#f6f5f4` 8.14; focus ring `#0b57d0` on `#f6f5f4` 5.86, on `#fff` 6.39, on `#e8eefc` 5.49; input border `#6b6b6b` on `#fff` 5.33, on `#f6f5f4` 4.89. **All pass.** Active tab background `#fff` against the sidebar `#f6f5f4`: 1.09. | script in #886's planning comment |
| F7 | `base64 0.23.1` (MIT OR Apache-2.0, MSRV 1.71, published 2026-08-04, not yanked) is already a workspace dependency (dev-dependency of `vigie-adapter-wry`). Adapters have no dependency allowlist; `vigie-app` allows only `thiserror`. | `cargo info base64`; `crates.io/api/v1/crates/base64`; `xtask/src/rules.rs` |
| F8 | The chrome is loaded with `with_html(CHROME_HTML)` and reloaded with `load_html(CHROME_HTML)` (ADR-0012). The CSP hash covers the one `<script data-vigie>` only; styles are allowed by `style-src 'unsafe-inline'`. | `crates/vigie-adapter-wry/src/chrome.rs` (`CHROME_HTML`, `csp_hash_matches_script`) |

**Not verified** (owned by the research story of #886): whether WebKitGTK 2.54.3 loads a `data:`
font under the product's `default-src 'none'` with `font-src data:` added and is blocked without it;
whether it loads WOFF2 from a `data:` URL; the size of the subsets.

## Decision

### 1. Tokens are Rust constants in `vigie-app`; the adapter renders them to CSS

- Module `vigie_app::design`, with no dependency and no CSS or GTK type:
  - value newtypes `Rgb { r: u8, g: u8, b: u8 }` (opaque: no alpha), `Px(u32)` (same type as `layout::CHROME_WIDTH`), `Millis(u32)`,
    `FontWeight(u16)`, with `const fn` constructors;
  - one `pub const TOKENS: Tokens` holding today's values (colour, typography, spacing, radius,
    elevation, motion). The sidebar width token **is** `layout::CHROME_WIDTH` (today it is also written
    `300px` in the CSS: one value, one place);
  - the pure contrast functions of F4 and the list of declared foreground/background pairs (§3).
- `vigie-adapter-wry` renders `TOKENS` to a `:root { --name: value; … }` block (a pure function, no
  I/O) and composes the chrome document **once at start**: the asset keeps a single marker in its
  `<style>`, replaced by the rendered block (and by the `@font-face`, §2). `with_html` and `load_html`
  use the composed document; the script, so its `sha256`, is untouched.
- `chrome.html` refers to tokens only by `var(--…)`. A test on the **raw asset** forbids colour,
  font-size, spacing and radius literals in CSS declaration values (§4): the values exist nowhere else.

Rejected:

- **A `:root` block written in `chrome.html`, read by Rust tests.** Smallest for the CSS, but the
  values Rust needs (item 11's card margin and radius, items 12 and 14's durations) would then be parsed
  from CSS at run time, or written twice. The epic requires one source for both.
- **A data file (TOML/JSON) turned into CSS and Rust by `build.rs`.** One more format, a build
  script and generated code for the same result as Rust constants; nothing outside the binary reads
  the tokens.
- **Tokens in `vigie-domain`.** Visual values are not a browsing rule; `vigie-app` already owns the
  window layout (`layout.rs`), so presentation values sit next to it.

### 2. One font: Inter v4.1, Latin subset, Regular and Bold, inlined as `data:`

- Source: `Inter-4.1.zip` (F1), never a crate's bundled copy (ADR-0014 C5). Faces: **Regular (400)
  and Bold (700)**: the UI uses `font-weight: bold` (active tab, provider name), and without a bold
  face WebKit would synthesise one, which changes the look the epic keeps.
- Subset with fonttools (F3) to fixed ranges: Basic Latin, Latin-1 Supplement, Latin Extended-A,
  General Punctuation, `€` (U+20AC) and `™` (U+2122). This covers every UI string today (accented
  French, `«`, `»`, `’`, `…`) and European page titles; any other character falls back per glyph to the
  stack below. The subset keeps the name table records 0, 13 and 14 (copyright, licence, licence URL),
  which with `LICENSE.txt` next to the asset meets OFL condition 2 inside the binary (F2). Format:
  WOFF2 if the research story shows WebKitGTK loads it from `data:`, else TTF.
- The subset files are committed with a reproducing script under `tools/` and a provenance file (zip
  URL, version, zip SHA-256, tool version, ranges, SHA-256 of each output). A Rust test checks the
  embedded bytes against those SHA-256. fonttools runs on a developer machine once, not in the build
  nor in the gates.
- The adapter embeds the files with `include_bytes!`, base64-encodes them once at start
  (`base64`, F7, moved from dev-dependency to dependency) and writes two `@font-face` rules with a
  **private family name** `Vigie Inter`, so a system-installed Inter never stands in for a failed face.
  Stack: `"Vigie Inter", sans-serif`; `sans-serif` is today's font, so a failed load gives today's look.
- CSP becomes exactly `default-src 'none'; style-src 'unsafe-inline'; font-src data:; script-src
  'sha256-…'`. A test asserts the exact policy.

If the Latin subset made the chrome HTML larger than the full font would, or missed a UI character,
the font story ships the full faces instead and reports the cost (PO decision 3 of #886).

### 3. Contrast check: declared pairs, WCAG 2.2 formula, in `cargo test`

- `vigie_app::design` declares each pair the UI really draws, with its requirement:
  `NormalText` (4.5), `LargeText` (3.0), `NonText` (3.0, focus ring and input border, SC 1.4.11).
  Today's set is the F6 list. Colours are opaque, so nothing needs compositing; an alpha token would
  first need an amendment that composites it over its background.
- Not declared, with the reason in the code: disabled controls (`opacity`, inactive: no requirement,
  F5); buttons left to the user agent (F5 exception); the active tab's background against the sidebar
  (1.09, F6), because the active state is carried by the bold weight, which the bundled Bold face
  keeps; item 11 may add a contrasting indicator.
- A unit test in `vigie-app` computes every pair and fails below its threshold; it runs in the
  normal test suite, so in the gates, with no change to `factory/`. Item 11 adds its themes' pairs to
  the same list.

### 4. What "no literal" means in `chrome.html`

Inside the `<style>` block, a declaration value may not contain a hex colour, `rgb(`, `rgba(`,
`hsl(`, `hsla(`, or a number with the unit `px`, `em` or `rem`, nor the `font` shorthand with a size.
Allowed: `var(--…)`, `calc()` of `var()`, keywords, `0`, unitless numbers (`flex: 1`), `%` and `vh`.
The check reads declaration values only: selectors such as `#address` (hex letters) and the
`#802` issue reference in a script comment are not colours.

## Consequences

- `vigie-app` gains `design.rs`, pure and dependency-free (`cargo xtask arch` unchanged).
- `vigie-adapter-wry` gains a composed chrome document, `base64` as a normal dependency, a font
  asset of the size the research story measures, and the `font-src data:` CSP entry.
- The interface looks the same except the font; each PR that changes the look links before and after
  screenshots (ADR-0014 "Screenshots").
- Themes (item 11) become new `Tokens` values plus their contrast pairs; no CSS literal to edit.
