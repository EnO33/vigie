# ADR-0015 — Design tokens, bundled font and contrast check

- Status: proposed (accepted by the board on merge)
- Date: 2026-12-17
- Epic: #886 (roadmap item 10, design system). Prerequisites: ADR-0001 (hexagon), ADR-0002 (typed
  errors), ADR-0006 (chrome through `with_html`, CSP), ADR-0014 (C5 bundled font, "Lives in").
  Amends: ADR-0006 §4 (the CSP gains `font-src data:`; the chrome document is composed at start).
  Amended: §2 by the #894 amendment below (base64 at start, licence distribution); §1 by #906;
  §2, §3 and §4 by #895 (contrast pairs derived from the CSS, `em` and `!important`);
  §4 and amendment #895 point 1 by #921 (gradients in `background`, script styling).
  §1 and §3 by ADR-0016 §2 (`CONTRAST_PAIRS` replaced by `contrast_pairs(theme, accent)`, token
  `focus` renamed `accent`, the §3 user-agent button exception removed by the `control` token);
  amendment #921 point 6 settled by ADR-0016 §5 (gradient painted by GTK, outside the chrome CSS).
  §4, amendment #895 point 1 and amendment #921 points 2, 4 and 5 by #926 (escapes, extra sinks,
  one needle list, `-webkit-text-fill-color`). Amendment #926 points 3, 6 and 8 by #968 (one exact
  `<style>`, needles matched without whitespace, string-keyed brackets, CSSOM and decoders,
  `transparent` in text-painting properties). Amendment #926 point 7 is extended by #968 point 5,
  and §4 by #968 point 1. Amendment #968 points 2 and 8 updated by #1022 (needles added by #1018, PR #1027) and #1030
  (bare `Function` and `.write`, Unicode whitespace, one script element).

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
  - value newtypes `Rgb { r: u8, g: u8, b: u8 }` (opaque: no alpha), `Px(u32)`, `Millis(u32)`,
    `FontWeight(u16)`, with `const fn` constructors (see the Amendment (#906) section);
  - one `pub const TOKENS: Tokens` holding today's values (colour, typography, spacing, radius,
    elevation, motion). The sidebar width token is `Px(layout::CHROME_WIDTH)`:
    `layout::CHROME_WIDTH` stays a bare `u32` (it is used in arithmetic in `layout.rs`), `TOKENS` wraps
    it, and the CSS gets it through the rendered `--sidebar-width` (today `300px` is also written in the
    CSS: one value, one place);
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
  General Punctuation, `€` (U+20AC), `™` (U+2122) and `⚠` (U+26A0, the error mark `chrome.html`
  draws with `mark.textContent`). This covers every UI string today (accented French, `…`, `⚠`;
  the ranges also cover `«`, `»` and `’`) and European page titles; whether Inter 4.1 has a U+26A0
  glyph is **not verified**, so it is on the research story's checklist (a missing glyph falls back
  per glyph, which is acceptable for this mark); any other character falls back per glyph to the
  stack below. The subset keeps the name table records 0, 13 and 14 (copyright, licence description, licence URL);
  the story must set this through the tool's name-ID options so that the other records (1 to 6, family
  and style names) are not dropped, and the tool's defaults are **not verified**. Name ID 13 is a
  description, not the licence text, so the full `LICENSE.txt` is also embedded with `include_str!`
  and made reachable in the product (the story names where, for example an "About" text or the
  provenance file), which meets OFL condition 2 inside the binary (F2). Format:
  WOFF2 if the research story shows WebKitGTK loads it from `data:`, else TTF.
- The subset files are committed with a reproducing script under `tools/` and a provenance file (zip
  URL, version, zip SHA-256, tool version, ranges, SHA-256 of each output). A Rust test checks the
  embedded bytes (decoded from the `@font-face` file) against those SHA-256. fonttools runs on a developer machine once, not in the build
  nor in the gates.
- The same script writes the two `@font-face` rules, with the base64 text already computed, to a
  committed CSS file; the adapter embeds it with `include_str!` and the fonts are not encoded at
  start. `base64` (F7) stays a dev-dependency: the test decodes the embedded `data:` payloads and
  checks the SHA-256 of the decoded bytes. The rules use a
  **private family name** `Vigie Inter`, so a system-installed Inter never stands in for a failed face.
  Stack: `"Vigie Inter", sans-serif`; `sans-serif` is today's font, so a failed load gives today's look.
- CSP becomes exactly `default-src 'none'; style-src 'unsafe-inline'; font-src data:; script-src
  'sha256-…'`. A test asserts the exact policy.

If the composed chrome document exceeds 256 KiB with the subset, or the subset misses a UI character
other than `⚠`, the font story reports the measured cost and proposes the full faces (PO decision 3
of #886). For reference, the two upstream WOFF2 files are 285,580 bytes before base64 (F1).

### 3. Contrast check: declared pairs, WCAG 2.2 formula, in `cargo test`

- `vigie_app::design` declares each pair the UI draws (plus the cross-product pairs of the #895
  amendment), with its requirement:
  `NormalText` (4.5), `LargeText` (3.0), `NonText` (3.0, focus ring and input border, SC 1.4.11).
  Today's set is the F6 list. Colours are opaque, so nothing needs compositing; an alpha token would
  first need an amendment that composites it over its background.
- Not declared, with the reason in the code: disabled controls (`opacity`, inactive: no requirement,
  F5); buttons whose face is left to the user agent (SC 1.4.11 exception, F5), except
  that `button.entry .addr` is **text** with an author-set colour (`#4a4a4a`) on the user-agent button
  face: SC 1.4.3 applies to it and has no such exception. F6 measured it on `#fff`, a surface it is not
  drawn on, and the real face colour is **not verified**; the research story measures it (screenshot)
  and declares the pair; the active tab's background against the sidebar
  (1.09, F6), because the active state is carried by the bold weight, which the bundled Bold face
  keeps; item 11 may add a contrasting indicator.
- A unit test in `vigie-app` computes every pair and fails below its threshold; it runs in the
  normal test suite, so in the gates, with no change to `factory/`. Item 11 adds its themes' pairs to
  the same list.

### 4. What "no literal" means in `chrome.html`

An **allow-list**, not a deny-list. Inside the `<style>` block, a declaration value (selectors and
at-rule preludes are not values; `#address` is not a colour) may contain only:

- `var(--…)`, and `calc()` whose operands are `var()`, unitless numbers or `%`;
- `0`, unitless numbers (`flex: 1`, `font-weight` through a token), `%`, `vh`;
- ~~`em` for line-relative sizes~~: withdrawn, see Amendment (#895) point 2;
- a closed keyword set (`none`, `auto`, `solid`, `bold`, `normal`, `inherit`, `transparent`,
  `currentColor`, `sans-serif`, and the other layout keywords the story lists), which excludes colour
  names (`white`, `red`, …).

Everything else fails the test: hex colours, any colour function (`rgb(`, `hsl(`, `hwb(`, `oklch(`,
`color-mix(`, …), any other unit (`px`, `rem`, `pt`, `ms`, `s`), and the `font` shorthand with a size.
Also forbidden, checked on the raw asset: `style="…"` attributes in the markup and `.style.` /
`setAttribute("style"` / `cssText` in the script, so a value cannot bypass the `<style>` check;
the script changes appearance by toggling classes only. (`style-src 'unsafe-inline'` stays, ADR-0006.)
The `#802` issue reference in a script comment is not a colour.

## Consequences

- `vigie-app` gains `design.rs`, pure and dependency-free (`cargo xtask arch` unchanged).
- `vigie-adapter-wry` gains a composed chrome document, `base64` as a normal dependency (amendment #894), a font
  asset of the size the research story measures, and the `font-src data:` CSP entry.
- The interface looks the same except the font; each PR that changes the look links before and after
  screenshots (ADR-0014 "Screenshots").
- Themes (item 11) become new `Tokens` values plus their contrast pairs; no CSS literal to edit.

## Amendment (#894)

Decisions from the review of PR #904, settled by the architect on 2026-12-17. They replace the
parts of §2 and of "Consequences" they contradict.

1. **Fonts are base64-encoded at start, not precomputed.** The adapter embeds the two WOFF2 files
   with `include_bytes!` and encodes them once, in the `LazyLock` that composes the chrome document.
   No committed `@font-face` CSS file: it would be a 76 KB generated artifact that a second tool
   must keep in step with the WOFF2 files. Cost: one encode of about 57 KB of bytes per process,
   and `base64` becomes a normal dependency of `vigie-adapter-wry`.
   - `base64` is declared in the root `[workspace.dependencies]` with
     `default-features = false, features = ["std"]`. Fact: in `base64-0.23.1/src/lib.rs` (l. 254,
     281-285) the default feature `simd-unsafe` is "the only source of `unsafe`", and without it the
     crate is `forbid(unsafe_code)`; `engine::general_purpose::STANDARD` is not behind that feature
     (`src/engine/general_purpose/mod.rs`, l. 436), and `Engine::encode` needs only `alloc`, which
     `std` enables (`src/engine/mod.rs`, l. 146). Encoding 57 KB once does not need SIMD.
   - The SHA-256 test decodes the two `data:` payloads of the composed document (not the raw
     `include_bytes!`) and compares them with `PROVENANCE.md`, as §2 asked.
2. **Where the OFL text lives.** Vigie is distributed as source only today: there is no binary
   package, installer or "About" page. OFL 1.1 condition 2 allows the licence "as stand-alone text
   files" (F2). So:
   - `crates/vigie-adapter-wry/assets/fonts/Inter-LICENSE.txt` (upstream `LICENSE.txt`, byte for
     byte) is that stand-alone file, and the font subsets keep name records 0 to 6, 13 and 14;
   - the README's "License" section names the bundled font, its licence and that file;
   - no `include_str!` of the licence and no Rust function returning it: an unused function does
     not reach the user, and the linker drops it from the `vigie-shell` binary anyway.
   The first story that ships a binary distribution (package, archive, installer) must ship this
   file next to the binary, or display it in the product. That story does not exist yet.

## Amendment (#906)

The rule "a newtype is built only through a fallible constructor" exists so that an existing value is
always valid. It is applied by type:

- `Rgb`, `Px`, `Millis`, `Em` keep an infallible `const fn` constructor: every value of the inner type
  is valid, so a fallible one would have no error case.
- `FontWeight` has no `new`. Its only constructor is `FontWeight::checked::<W>()`, which asserts
  `1 <= W <= 1000` in an inline `const` block: an invalid weight is a compile error, with no runtime
  panic path. No runtime `TryFrom<u16>` until something parses a weight from input.
- `Requirement::minimum` returns a `ContrastRatio`, and `ContrastError::TooLow` holds `ContrastRatio`
  values. The error message is unchanged.
- The `scalar!` macro is removed: `Px`, `Millis` and `FontWeight` are explicit structs. `css_unit!`
  stays, since it only generates `Display` impls.

## Amendment (#895)

Decisions from the follow-ups of the ADR-0015 review, settled by the architect on 2026-12-17. They
replace the parts of §3 and §4 they contradict.

1. **Contrast pairs are derived from the CSS, as a cross product.** The declared list (§3) is
   written by hand, so the CSS could draw a pair the list does not hold. A raw-asset test in
   `vigie-adapter-wry` closes that gap. Inside the `<style>` block of `chrome.html`:
   - a **background** is a colour token in a `var()` of `background` or `background-color`;
   - a **foreground** is any other colour token in a `var()`, in any property. In `color` it needs
     `NormalText`; in every other property (`outline*`, `border*`, `box-shadow`, `caret-color`,
     `text-decoration-color`, `fill`, `stroke`, …) it needs `NonText`. When one token sits in several
     properties, the **strictest** requirement wins;
   - a colour token in any other `background-*` property (for example a gradient in
     `background-image`) is neither: the test **fails** until an amendment classifies it;
   - **every** foreground must have a declared pair against **every** background of the
     stylesheet, whatever the rule. The declared pair's `Requirement::minimum` must be at least the
     strictest one the token's properties need (a `NormalText` pair also covers `NonText`).

   Why the cross product: most rules set `color` without `background` and inherit the background
   from an ancestor (`#notice`, `#keys-banner` and `#ai-status` draw `--danger` on the inherited
   `--sidebar-bg`). A same-rule check misses them. A per-selector background map would need a model
   of the DOM and the cascade in a test, and it drifts as soon as the markup changes. The cross
   product over-approximates: it never misses a pair **between two tokens**, and it needs no model.
   It does not see colours that are not tokens: the §3 duty on `button.entry .addr` over the
   user-agent button face stays. The cost is a
   few declared pairs that the UI may not draw. Today that is two pairs, and both pass:
   `text-muted` on `user-turn` (`#4a4a4a` on `#e8eefc`, 7.62:1) and `border` on `user-turn`
   (`#6b6b6b` on `#e8eefc`, 4.58:1). Adding them does not change the look.

   The #895 implementation removes `every_foreground_colour_is_in_a_pair` (`design.rs`), whose
   hard-coded background list the derived check replaces.

   Out of scope: background against background, for example the active tab (`--surface` on
   `--sidebar-bg`, 1.09:1). The PO's decision on #886 covers it, and item 11 adds a 3:1 state
   indicator. There is no exclusion list today. If a theme needs to exclude a pair that is
   provably never drawn, it first adds a reasoned exclusion through an amendment to this ADR.
2. **No `em` in the raw asset.** Since #900 every `em` value is an `Em` token (`status-line`,
   `prompt-min-height`), so the §4 bullet that allows `em` on `min-height`/`min-width`/`line-height`
   is withdrawn. A `<number>em` in a declaration value fails the allow-list (once #903 lands; the
   current scanner is still a deny-list).
3. **`!important` is allowed.** `[hidden] { display: none !important; }` stays. `!important`
   joins the closed set of §4. It is a priority marker, not a value.

## Amendment (#921)

Decisions of the architect on 2026-12-17: fail closed in both cases. They tighten §4 and point 1 of
Amendment (#895), whose wording was weaker than their intent ("a gradient fails until classified",
"a value cannot bypass the `<style>` check"). The scanner changes are made by #920 (point 1) and
#908 (point 2). Facts checked on `main` f1b5817: `chrome.html` has no `gradient`, `url(`,
`image-set` or `cross-fade`; the `<script data-vigie>` body has no case-insensitive `style`, and its
6 `setAttribute` calls all take `"aria-label"`, `"aria-current"`, `"aria-busy"` or `"role"`. Neither
rule fails on today's asset.

1. **Property names are compared ASCII-lowercased.** CSS property names are case-insensitive, so
   without this `Background:` gets around every rule below.
2. **`background` shorthand: any image fails until classified.** A `background` value that holds a
   function other than `var(` or `calc(` fails as `unclassified image`. Function names are compared
   lowercased. This covers `linear-`/`radial-`/`conic-`/`repeating-*-gradient(`, `url(`,
   `image-set(`, `cross-fade(`, `element(` and `paint(`. The rule is an allow-list of functions, not
   a list of `gradient(`/`url(`, because a deny-list misses the next image function. Colour
   functions already fail the literal check of §4. Today
   `background: linear-gradient(var(--a), var(--b))` passes as two plain backgrounds while the same
   value in `background-image` fails; this closes the gap.
3. **`currentColor` fails in every `background*` property** (`background`, `background-color` and
   each `background-*`), in any case. It makes the background equal to the foreground, so no contrast
   pair can describe it. Unchanged: a colour token in a `background-*` property other than
   `background-color` fails; a colour token in `background` or `background-color` without an image is
   a background.
4. **Script styling: no `style` token, no markup or stylesheet sink.** On the `<script data-vigie>`
   body, from the raw asset, comments included (a comment that trips the check is reworded):
   - **No `style`**, case-insensitive, as a substring. It catches `.style`, `el.style =`,
     `["style"]`, `setAttribute('style'`, `setAttributeNS(…, "style"`, `Object.assign(el.style`,
     `createElement("style")`, `CSSStyleSheet`, `adoptedStyleSheets`, `attributeStyleMap`. It also
     catches `getComputedStyle`, which only reads: accepted false positive.
   - **None of** `cssText`, `insertRule`, `replaceSync`, `innerHTML`, `outerHTML`,
     `insertAdjacentHTML`, `document.write`, `createContextualFragment`, `DOMParser`, `.animate(`.
     Markup sinks can carry a `style=` attribute or a `<style>` element, and the Web Animations API
     sets styles.
   - **`setAttribute`, `setAttributeNS`, `toggleAttribute`**: the attribute name must be a string
     literal that starts with `aria-` or equals `role`. A computed name (`"sty" + "le"`, a variable)
     fails.
   - Unchanged: the markup `style=` check, which becomes case-insensitive and tolerates spaces
     around `=`. The script still changes appearance by toggling classes only (§4).
5. **Residual risk.** A text scan cannot see computed property access (`el[k]` with `k` built at run
   time). The guard is against accidents in a first-party script whose `sha256` is pinned in the CSP
   (ADR-0006), not against an adversary who writes the script. Review catches the rest.
6. **Left to the Themes epic (roadmap item 11).** Classifying a gradient (for example "each colour
   stop is a background in the cross product") needs its own amendment. Grain through `url(data:…)`
   also needs a CSP decision: `default-src 'none'` gives `img-src 'none'` today (ADR-0006). Both
   belong to the Themes ADR, not here.

## Amendment (#926)

Decisions of the architect on 2026-12-18, from the review of PR #925. They replace the parts of §4,
of amendment (#895) point 1 and of amendment (#921) they contradict. Fail closed, and add no second
list of rules.

Facts checked on `main` c0f98ae and on PR #907 (head of `chore/903-css-allow-list`):

| # | Fact | Proof |
|---|---|---|
| G1 | No `.rs` file under `crates/` checks markup `style=` or script styling today. PR #907 adds `style_escapes` (exact needles `style=`, `.style.`, `setAttribute("style"`, `cssText`). | `grep -rn 'style=' crates`, `grep -rn cssText crates`; `gh pr diff 907` |
| G2 | On `main`, `literal_declarations` matches only `rgb(`, `rgba(`, `hsl(`, `hsla(`. In PR #907, `value_allowed` removes `var(--name)` and `calc(…)`, then accepts only numbers, `N%`, `Nvh`, `!important` and `KEYWORDS`. Any other function (`oklch(`, `color-mix(`, `linear-gradient(`, `url(`, …) is left as a word outside `KEYWORDS` and fails, in every property. `currentcolor` is in `KEYWORDS`. | `crates/vigie-adapter-wry/src/tokens_css.rs:99`; `gh pr diff 907`, `value_allowed` |
| G3 | The raw `chrome.html` holds no `\`, in the markup, the `<style>` or the script, on `main` or in PR #907. | `grep -c '\\' crates/vigie-adapter-wry/assets/chrome.html` → 0; same on the PR #907 asset diff |
| G4 | The script holds none of `KeyframeEffect`, `getAnimations`, `setKeyframes`, `setHTML`, `parseHTML`, `createAttribute`, `setAttributeNode`, `setNamedItem`, `execCommand`, `setAttributeNS`, `toggleAttribute`. "Animation" appears only in `requestAnimationFrame` and `cancelAnimationFrame`. Its 6 `setAttribute` calls are all `setAttribute("aria-…"` or `setAttribute("role"`, each followed directly by `(`. | `grep -cF` for each needle on `chrome.html` |
| G5 | `FORBIDDEN` (`crates/vigie-adapter-wry/src/chrome.rs`, test `asset_has_no_dangerous_dom_api`) is checked as substrings of `CHROME_HTML`, the raw `include_str!` asset. It already holds `innerHTML`, `outerHTML`, `insertAdjacentHTML`, `document.write`, `createContextualFragment`. | `chrome.rs`, `const CHROME_HTML` and `FORBIDDEN` |
| G6 | The asset has no SVG, no `fill`, no `-webkit-text-fill-color`. | `grep -cF` → 0 |

Not verified, and not needed: whether WebKitGTK 2.54 supports `KeyframeEffect`, `setHTMLUnsafe`,
`parseHTMLUnsafe` or `setHTML`. Each is forbidden whether or not it is supported.

1. **The markup `style=` check does not exist yet** (G1). The story that lands it (#903, PR #907)
   creates it; #908 makes it case-insensitive and tolerant of spaces around `=`, as amendment (#921)
   point 4 says. "Unchanged" in that point means "the rule of §4 is unchanged", not "a check exists".
2. **Colour and image functions: the §4 allow-list is the only check.** Once #903 lands, every
   function other than `var(` and `calc(` fails in every property (G2). So:
   - no list of colour functions is written anywhere: `rgb(`, `hsl(`, `hwb(`, `lab(`, `lch(`,
     `oklab(`, `oklch(`, `color(`, `color-mix(`, `light-dark(` and the next one fail as literals;
   - amendment (#921) point 2 (a function in `background` fails) needs **no separate code**: the
     allow-list already fails it, in `background` and in `border-image`, `mask`, `-webkit-mask-image`,
     `list-style-image`, `content`, `cursor`, `filter` and every other property. #920 adds only a
     test case, `background: linear-gradient(var(--a), var(--b))` reported by `literal_declarations`;
   - until #903 merges, the gap is real on `main`. #908 and #920 are blocked by #903.
   Amendment (#921) point 3 stays: `currentcolor` is an allowed keyword (G2), so `pair_failures`
   still fails it in every `background*` property.
3. **No backslash in the raw asset.** `\` is added to `FORBIDDEN`, so it is checked on the whole raw
   `chrome.html`: markup, `<style>` and script. This closes CSS escapes in property names and values
   (`b\61ckground-color`, `4p\78`) and JavaScript escapes in strings and identifiers
   (`el['\x73tyle']`, `el.\u0073tyle`, `'\163tyle'`, `\u{73}`). Today's asset has none (G3). A
   future script that needs a newline in a string uses a template literal with a real line break.
   This is simpler than parsing property names or escape forms, and it does not miss a form.
4. **More sinks, in `FORBIDDEN`.** Added: `KeyframeEffect`, `getAnimations`, `setKeyframes` (Web
   Animations without `.animate(`: an effect comes from a new `KeyframeEffect` or from an existing
   animation, so `new Animation` is harmless without one, and it is not listed because the substring
   `Animation` is in `requestAnimationFrame`), `setHTML` (covers `setHTMLUnsafe`), `parseHTML` (covers
   `parseHTMLUnsafe`), `createAttribute` (covers `createAttributeNS`), `setAttributeNode` (covers
   `setAttributeNodeNS`), `setNamedItem` (covers `setNamedItemNS`), `execCommand` (`insertHTML`),
   `setAttributeNS` (point 5). None is in today's asset (G4).
5. **`setAttributeNS` is forbidden outright**, not checked on its 2nd argument. Nothing uses it (G4),
   and a namespaced attribute is never needed in the chrome. `setAttribute` and `toggleAttribute`
   keep the rule of amendment (#921) point 4, made precise: each occurrence of the identifier must be
   followed, spaces allowed, by `(` and a string literal (`"…"` or `'…'`) that starts with `aria-` or
   equals `role`. Any other occurrence fails, including `setAttribute.call(`, `.apply(`, `[…]` and a
   computed name.
6. **One needle list.** `FORBIDDEN` in `chrome.rs` holds every fixed substring: the five already
   there (G5), the amendment (#921) point 4 entries not yet in it (`cssText`, `insertRule`,
   `replaceSync`, `DOMParser`, `.animate(`), and points 3 to 5 above. #908 extends it, and
   `style_escapes` keeps only what a substring cannot express: the case-insensitive `style` check on
   the script, the markup `style=` check, and the `setAttribute`/`toggleAttribute` name rule. No needle
   is written in two places.
7. **Text-painting properties.** In `pair_failures`, the text requirement (`NormalText` today,
   `text_requirement(theme)` once ADR-0016 amendment point 6 lands) applies to `color` **and**
   `-webkit-text-fill-color`, which paints glyphs over `color`. Every other foreground property keeps
   `NonText`. `fill` and `stroke` stay `NonText`: the asset has no SVG (G6); an SVG with text first
   needs an amendment. The property name is compared lowercased (amendment (#921) point 1).
8. **Residual risk** (amendment (#921) point 5) becomes: a text scan cannot see computed access (`el[k]`
   with `k` built at run time, for example from `String.fromCharCode`). Escapes are no longer part of
   that risk (point 3). The guard still targets accidents in a first-party script pinned by its
   `sha256` (ADR-0006).

Owners: #908 implements points 1, 3, 4, 5 and 6; #920 implements points 2 (test case) and 7, with
the rest of amendment (#921). Both are blocked by #903.

## Amendment (#968)

Decisions of the architect on 2026-12-18, from the review of PR #967. They complete amendment
(#926) and replace its points 3, 6 and 8 where they contradict. Fail closed, one needle list.

Facts checked on `main` af29458 and on the PR #907 head 5da68b6 (`chore/903-css-allow-list`):

| # | Fact | Proof |
|---|---|---|
| H1 | The asset holds one `<style` opening (written `<style>`), no `<STYLE`/`<Style`. On `main`, `style_declarations` splits on `"<style>"`; in PR #907 on `"<style"`. Both are case-sensitive. | `grep -cF '<style'` → 1 on both; `tokens_css.rs:80` on `main`, line 68 on PR #907 |
| H2 | `FORBIDDEN` (`chrome.rs:654`) holds 10 entries: `innerHTML`, `outerHTML`, `insertAdjacentHTML`, `document.write`, `eval(`, `new Function`, `<iframe`, `setAttribute("on`, `createContextualFragment`, `setAttribute("href"`. | `chrome.rs:654-665` |
| H3 | With every ASCII space, tab, CR, LF and FF removed, the asset still holds none of the needles of amendment (#926) or of points 2 to 4 below (`newFunction` written without its space), and no `["`, `['` or `` [` ``. Same result on the PR #907 asset. | `tr -d ' \t\n\r\f' < chrome.html`, then `grep -oF` for each needle → 0 |
| H4 | The asset holds none of `sheet`, `cssRules`, `selectorText`, `mediaText`, `deleteRule`, `appendRule`, `atob`, `decodeURI`, `unescape`, `fromCharCode`, `fromCodePoint`, `TextDecoder`. | same command |
| H5 | The asset holds no `transparent`, no `currentcolor` in any case, no `-webkit-text-stroke`, no `-webkit-text-fill-color`. `pair_failures` builds the cross product of every foreground token with every background token, not per rule. `Rgb` holds `r`, `g`, `b` only: every token is opaque. | `grep -ciF`; `tokens_css.rs:208`; `crates/vigie-app/src/design.rs:10` |

Update (#1022, `main` 590edbf; #1030, `main` 6d95a35; #1039, PR #1042, `main` c18889c): H2 and H3 record `main`
af29458 and stay as written. `FORBIDDEN` had 39 entries on 6d95a35 and has 37 on c18889c (`git show
c18889c:crates/vigie-adapter-wry/src/chrome.rs`, `FORBIDDEN: [&str; 37]`); #1018 (PR #1027) changed five of them: bare
`eval` replaces `eval(`, bare `animate` replaces `.animate(`, and `Function(`, `Reflect` and `.write(` are added. PR
#1027 also made the guard fail closed when the `<script data-vigie>` marker is missing. #1030 swapped four needles for
two (39 − 4 + 2 = 37, #1039 (PR #1042)); the four needles are named in point 2.
See `FORBIDDEN` in `crates/vigie-adapter-wry/src/chrome.rs`.

1. **One style element, written exactly `<style>`.** Compared ASCII-lowercased on the raw asset,
   `<style` occurs exactly once and `</style` exactly once, and the raw asset contains the exact
   bytes `<style>` and the exact bytes `</style>` (the parser splits on both). Otherwise the scanner fails. This closes
   `<style media="all">` and `<STYLE>`, which would skip the allow-list and `pair_failures`. A second style element is
   never needed: tokens come from the composed `:root` block (§1).
2. **Needles are matched without whitespace; no string-keyed brackets in the script.**
   - `FORBIDDEN` is checked on the raw asset with every whitespace character removed: every `char` for which
     `char::is_whitespace` is true (Unicode `White_Space`: VT, NBSP, U+2028/2029 and Zs included) plus U+FEFF, which
     is not `White_Space` (#1030). Needles are written without whitespace: `new Function` is covered by the bare
     needle `Function` (#1030). #1030 replaced the four needles `newFunction` and `Function(` by `Function`, and
     `document.write` and `.write(` by `.write`. Short needles (`atob`, `sheet`) could trip on UI text joined without
     spaces; #908 may run the new short needles on the script body only (0 hits today: H3 and H4 for the #968 needles;
     `eval`, `animate`, `Reflect`, `Function` and `.write` checked on `main` 6d95a35, #1030). This catches `eval (x)`,
     `el.animate ({…})`, `document . write(` (needles `eval`, `animate`, `.write`, #1022, #1030). A comment that trips
     a needle once joined is reworded (accepted false positive). Comments are not stripped, so a comment inside a
     needle is not caught unless listed as caught in point 8. Bare `eval` catches `eval/**/(s)`.
   - In the `<script data-vigie>` body, with whitespace removed, `[` directly followed by `"`, `'`
     or `` ` `` fails. This closes `el["animate"](…)`, `document['write'](…)`, `` el[`style`] ``
     written directly. Other forms of literal key are not closed (point 8).
     Cost: an array of string literals is written another way, for example
     `Array.of("a", "b")`. Indexing with a number or a variable (`rows[i]`) stays allowed.
   - **One script element** (#1030). Compared ASCII-lowercased on the raw asset, `<script` occurs exactly once, and the
     raw asset contains the exact bytes `<script data-vigie>` exactly once; otherwise the guard fails (`script marker`).
     This closes a second script, or one written `<SCRIPT>`, that the bracket rule would not scan. The CSP hash already
     blocks running such a script; the rule keeps the scan and the CSP on the same single element.
3. **CSSOM, in `FORBIDDEN`.** Added: `sheet` (covers `.sheet`; `CSSStyleSheet`, `styleSheets` and
   `adoptedStyleSheets` are caught by the `style` check), `cssRules`, `selectorText`,
   `mediaText`, `deleteRule`, `appendRule`. `insertRule` is already listed by amendment (#926).
   None is in today's asset (H4).
4. **Decoders, in `FORBIDDEN`.** Added: `atob`, `decodeURI` (covers `decodeURIComponent`),
   `unescape`, `fromCharCode`, `fromCodePoint`, `TextDecoder`. None is in today's asset (H4). They
   build `style` without a `\`; a fixed needle costs nothing while the asset does not use them.
5. **`transparent` fails in text-painting properties.** In `color` and `-webkit-text-fill-color`,
   the keyword `transparent`, compared lowercased, fails as `unclassified colour`. Glyphs are then
   painted by a colour that is not the keyword `transparent` (`opacity`, allowed, can still fade
   them: known limit); `-webkit-text-stroke*`,
   `text-shadow` and other foreground properties only add paint on top and keep `NonText`. This
   closes both `-webkit-text-fill-color: transparent` with a stroke and `color: transparent` with a
   `text-shadow`. `currentcolor` stays allowed in both: it resolves to the element's own `color`, which is
   itself checked, and pairs are a cross product of tokens (H5). Tokens are opaque in `TOKENS`
   (H5), but the asset could redefine one locally (`.x{--text:transparent;color:var(--text)}`):
   `pair_failures` reads `TOKENS`, not the local value. So the raw asset `<style>` declares no
   property whose name starts with `--`: such a declaration fails. Tokens come only from the
   composed `:root` (§1). Today's asset has none (`grep -cE -- '--[a-z0-9-]+[[:space:]]*:'` → 0).
   A non-token `var(--x)` already fails through `every_var_in_chrome_is_a_token`.
6. **Wording of amendment (#926) point 6 and G5.** `FORBIDDEN` holds 10 entries on `main` (H2), not
   five. Every existing entry stays, except `setAttribute("on` and `setAttribute("href"`: the
   `setAttribute` name rule (amendment (#926) point 5) already fails both, so they are removed, and
   no needle is written in two places. Scope narrows slightly: the name rule runs on the script,
   `FORBIDDEN` on the whole asset. Accepted: the script is pinned by `sha256` in the CSP (ADR-0006).
   The two needles are removed only in the same change that lands the name rule and its test
   (#908), so there is no gap. `new Function` is covered by the bare needle `Function` (see point 2).
7. **Living without `\`** (amendment (#926) point 3). A newline in a string: a template literal with
   a real line break. A quote inside a string: the other quote type or a template literal. A
   regular expression: character classes instead of escapes (`/[0-9]+/` for `\d+`). A class
   holding a quote (`/["']/`) trips the bracket rule: use string methods (`includes('"')`,
   `split`). A class with a real space or tab does not match CR or LF, so it is not `\s`.
8. **Residual risk** (replaces amendment (#926) point 8; updated by #1022 and #1030). A text scan cannot see run-time
   computed access (`el[k]` with `k` built at run time, for example `(n).toString(36)` or string concatenation). The sorting
   below is by inspection of `FORBIDDEN` (substring match after removing Unicode whitespace), not a test result.
   - Now caught (needles added by #1018): `el[("animate")](…)`, `el[/**/'animate'](…)`, `const {animate:a}=el`,
     `Reflect.get(el,"animate")`, `document/**/.write(x)`. Also caught (#1030): `Function.call(0,"c")()`,
     `Function?.("c")()`, `` Function`c` ``, `const F=Function`, `new/**/Function/**/(x)`, `document?.write(x)`,
     `document.writeln(x)`, `document.write.call(document,x)`, and any needle split by Unicode whitespace or U+FEFF.
   - Still not caught, non-exhaustive: `document[0,'write'](…)`, `const {write}=document`, DOM traversal to the
     existing style element (`document.head.firstElementChild.textContent = …`), `createElement('sty'+'le')`, and
     reaching `Function` through `.constructor`: any object reaches it through `x.constructor.constructor`
     (`({}).constructor.constructor("c")`, `(()=>{}).constructor("c")`), and the async and generator function
     constructors are related cases (no `constructor` needle, it would also hit ordinary code). The CSP has no
     `'unsafe-eval'` (`crates/vigie-adapter-wry/assets/chrome.html:5`, ADR-0006), and blocking the `Function`
     constructor is what CSP specifies (WebKitGTK enforcement: not verified). Also not caught: a comment inside a
     needle other than those listed as caught (`document./**/write(x)`: the dot is followed by `/`, so `.write` does
     not match; and, for example, `docu/**/ment.write` is caught by `.write`, but `in/**/nerHTML` is not).

   Escapes (amendment (#926) point 3) and the decoders listed in point 4 are no longer part of that risk (others, such
   as `Blob.text()`, `Response.text()` or `normalize('NFKC')`, need no `\` either). Not decided: a bracket rule
   (after stripping comments, `[` must be followed by an identifier character or a digit). The guard targets accidents
   in a first-party script pinned by its `sha256` (ADR-0006).

Not decided: replacing the `setAttribute` name rule with ARIA reflection (`el.ariaLabel`,
`el.role`) and banning `setAttribute` outright. WebKitGTK 2.54 support for ARIA reflection is not
verified, so the rule of amendment (#926) point 5 stays.

Owners: #908 implements points 1 to 4 and 6; #920 implements point 5 and its `--*` rule. Both stay blocked by #903.
