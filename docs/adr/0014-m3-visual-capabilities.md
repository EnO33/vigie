# ADR-0014 — M3 visual capabilities of GTK + WebKitGTK

- Status: proposed (accepted by the board on merge)
- Date: 2026-12-17
- Epic: #856 (M3 design spike). Story: #865. Prerequisites: ADR-0001 (hexagon), ADR-0004,
  ADR-0006 (interface view through `with_html`). Amends: ADR-0011 (one `gtk::Layout`, focus,
  amendment 1; see "Interaction with ADR-0011").

## Context

M3 wants a Zen-like interface: the page as a rounded floating card, a tinted or gradient window
behind it, a compact mode where the sidebar slides over the page, motion, a bundled font
(`docs/ROADMAP.md` items 9 to 14). Whether GTK + WebKitGTK allow it was unknown. Epic #856 measured it
with throwaway prototypes that never reach `main` (branches `spike/m3-*`, listed below). The
measurement notes are in `docs/knowledge/design-spike/`; every figure here cites one.

Conditions of all figures (`baseline.md` l. 7-14): Debian trixie, WebKitGTK 2.54.3, `wry =0.58.2`,
`tao =0.38.0`, `gtk =0.19.0`, **Xvfb, X11 only, no compositor, no GPU**. Timings are software
timings, not what a monitor shows.

| Story | Capability | Branch (full SHA) | Note |
|---|---|---|---|
| #858 | baseline | `spike/m3-design` `822cdf51756c5b1265b298ca4f11a6e7187cfdf7` | `baseline.md` |
| #860 | C1, C2 | `spike/m3-card` `c6b96a37ce4541d53f8d1a34b0d8de44be2b0f7b` | `c1-c2-card.md` |
| #861 | C3 | `spike/m3-compact` `b9e9ce8a9a2514b314f21c65d108cf7901876c41` | `c3-compact.md` |
| #862 | C5 | `spike/m3-font` `10b49b95e72da050f9e8b3563175283330e32ceb` | `c5-font.md` |
| #863 | C4 | `spike/m3-motion` `58a3c3e2d557af75520544ac6cd33d6e3138bd8c` | `c4-motion.md` |
| #864 | all together | `spike/m3-all` `aec40502235e7e5d1d95deb5780f195e97d77b74` | `combined.md` |

Capabilities: **C1** page as a rounded card with a margin; **C2** tinted or gradient window
background; **C3** compact mode (chrome slides over the page); **C4** motion; **C5** bundled font.

## Verdicts

Paths are relative to `docs/knowledge/design-spike/`; "l." is the line in that file.

| | Verdict | Mechanism | Measured cost | Source |
|---|---|---|---|---|
| **C1** | **feasible at a cost** (superseded by ADR-0016 §7: ships square, no Shape) | page view's `GdkWindow` made native (`ensure_native`), then cut with the X11 Shape extension (`shape_combine_region`); margin = the view's bounds | startup 293 ms vs 293 ms, RSS 653 vs 659 MB: no measurable cost. Costs: X11 only, 1-bit edge (no anti-aliasing), shape re-applied after each size allocation | `c1-c2-card.md` l. 12, 15, 93-94. (Superseded by ADR-0016 §7: ships square, no Shape) |
| **C2** | **feasible** | the parent container's `draw` handler paints a colour or a cairo linear gradient under the children | `card,tint` 293 ms / 656 MB, `card,gradient` 288 ms / 654 MB: none | `c1-c2-card.md` l. 13, 95-96 |
| **C3** | **feasible** | chrome and page views in one container; the chrome is raised by removing and re-adding it, then placed. A `gtk::Overlay` works only with `pass_through = true` and was not chosen | startup 271 ms, RSS 656 MB vs 293 ms / 671 MB for the baseline run: none. Show delay 52 ms (shortcut), 164 ms (hover), upper bounds, one 50 ms pixel read included | `c3-compact.md` l. 11-29, 110-130 |
| **C4** | **feasible** | GTK-side: tick callback on the container moves the chrome (slide, 200 ms); widget opacity for the tab fade (150 ms). CSS `transform`/`opacity` in a transparent chrome view also works, not chosen | 0 of 240 intervals over 16.7 ms, each direction (software clock). Method W: +29 MB RSS | `c4-motion.md` l. 15-32, 53-54, 62, 112 |
| **C5** | **feasible** | `@font-face` with a base64 `data:` URL in the chrome HTML, loaded with `with_html` | +15 to +19 MB RSS, no startup change; HTML grows to about 414 KB | `c5-font.md` l. 105-106, 110, 114 |

### C1 — rounded card

Mechanisms 1 to 3 (GTK CSS `border-radius`, a cairo clip in the parent, `shape_combine_region`
without a native window) left the corner pixel `#FFFFFF`; only the native window plus Shape gave the
tint colour `#CCD6EB` (`c1-c2-card.md` l. 24-27). Why 1 to 3 fail is **not verified**. The mask is on the
view, so a hostile page cannot paint its corner (l. 61) (superseded by ADR-0016 §7: no shape is
built; #930 also measured this claim false after a resize or a tab switch, `c1-layout.md` hostile
and tabs sections). The card follows a window growth
(l. 64-68). **Not feasible yet**: shrinking the window with the card on; the corners came back square
and the width stuck (l. 77-80, cause not established). (Amended by ADR-0016 §7, #930: shrink works on the product `Layout`, but the corners do not stay rounded; the card ships square.)

- Fallback, no X11 or no Shape: square card with the same margin (margin = bounds, no shape needed).
  (Superseded by ADR-0016 §7: the square card with the margin is the only path, not a fallback; no
  shape is built.) The RGBA-visual / compositor fallback is never triggered: the mechanism worked
  with `composited=false` (l. 41-43). A truly transparent window was not tried: **not verified**.
- Lives in: `vigie-adapter-wry` (`ViewHost`: bounds and shape on every resize). `vigie-app` knows
  only a card margin and radius as numbers (superseded by ADR-0016 §5 and §7: no shape is built and
  `card_radius` was added in #953 and removed in #958 (closes #954); `vigie-app` knows only the card
  margin, through `layout::layout`).

### C2 — tint, gradient

Fallback: with no painting possible the window shows the GTK theme background (`#F6F5F4` in one run,
l. 73). With `tint` and `gradient` together the gradient wins, by construction in `paint`; not checked by `card.sh` (l. 83). Lives in
`vigie-adapter-wry`; the colours reach it through a port in `vigie-app` that carries values
(RGBA numbers, an optional second stop), never a GTK type. Grain (roadmap 11): **not measured**.

### C3 — compact mode

The decisive facts, all `c3-compact.md`: 24 of 24 keystrokes reached the clicked view under
openbox (l. 20-21); the chrome stays above a hostile page with `z-index: 2147483647` and a fullscreen
request (l. 55-73), without `card`; a resize while shown is followed (l. 119). Two traps found:

- On wry 0.58.2, `set_visible(true)` alone did not raise a chrome built below the page; remove and
  re-add did (l. 33-53). Page views are created after the chrome, so they start above it.
- `gtk::Overlay` with `pass_through = false` loses page clicks (l. 20) and keystrokes (l. 21).

Fallback with no hover support: shortcut only; the chrome stays reachable from the keyboard.
Reduced motion does not touch hover: the chrome is shown at once (see C4) and hover reveal is kept
(measured working without motion, 164 ms, l. 114). Hover under reduced motion was **not run together**: `c4-motion.md` l. 75-88 covers the shortcut only. Lives in `vigie-adapter-wry` (`ViewHost`: show chrome over page; pointer hover polling at
16 ms, l. 104-108); `vigie-app` holds a state (hidden / shown, by hover or by shortcut) and a port
event, no GTK type (l. 134-138).

Amendment (#1050): page-initiated fullscreen is disabled with `WebKitSettings:enable-fullscreen = false` on page views
(`build_view`, called from `WryPageEngine::create_view`). The page sees no Fullscreen API (`requestFullscreen` is
undefined), so "the size of the chrome after a fullscreen request" can no longer arise through the Fullscreen API:
that open point is closed for it. The `HTMLVideoElement.webkitEnterFullscreen` path is closed too (#1055, measured):
under openbox, a playing `<video>` (currentTime advancing) that calls `webkitEnterFullscreen()` on a real click, and again
500 ms later, reports `webkitDisplayingFullscreen === false`; the toplevel is not `FULLSCREEN`, the window size and the
page view allocation are unchanged, and a click on the chrome still reaches the chrome (`hostile_page_stays_windowed`,
`/video-card`, `tools/engine/x11_test.sh`). Not verified: the same test with `enable-fullscreen = true`, so it is not
proven that the setting is what refuses the request; no adapter handler was needed. Allowing fullscreen later, with a
visible exit cue, needs its own ADR.

### C4 — motion

`c4-motion.md`: method G, 20 slides in and out, `median 16.67, p95 16.67, 0 over 16.7 ms` (l. 53-54);
method W `102 over 16.7 ms` partly from the 1 ms resolution of `requestAnimationFrame` timestamps (l. 22, 28-30).
With reduced motion the final state is applied at once, 0 intermediate frames (l. 80). The tab-switch
fade works on a page view (l. 44). **Not verified**: 60 fps on real hardware (l. 11-13).

- Fallback, reduced motion: no animation, final state at once. Source of the flag: the GTK setting
  `gtk-enable-animations` (the chrome's `prefers-reduced-motion` followed it in the prototype; WebKit's
  mapping was observed, not read at the source, l. 68-73). Reading the setting from the OS: **not verified**.
- Lives in `vigie-adapter-wry` (tick-driven move next to the chrome re-add, opacity on the view widget).
  `vigie-app` needs one boolean "reduced motion".

### C5 — bundled font

`data:` URL mechanism renders the font: the pixel digest equals a reference render of Inter
(`c5-font.md` l. 56-58) and 0 `AF_INET`/`AF_INET6` connects in 30 s (l. 76). A missing, corrupt, empty or truncated
file falls back to the CSS fallback font with text still drawn (l. 65-70). It is the only mechanism that
keeps ADR-0006 (a custom protocol would break "never `with_custom_protocol`, never `with_url`",
l. 15-25). Fallback: the product's own CSS font stack. Lives in the chrome HTML and the adapter that builds it; nothing in `vigie-app`.
Provenance: the prototype used the Inter file vendored in `cosmic-text 0.15.0`, not verified identical to
upstream; the shipping story must take it from upstream, record URL, version, SHA-256 and ship the OFL licence (l. 31-38, 117-122).

## Constraint: the chrome is always above the page

PO decision 2 of the epic. Proof (#861, `c3-compact.md` l. 55-73): the chrome is a sibling GTK widget
above the page widget, so page `z-index` is inside the page's own view and cannot cover it; with a hostile page
(`z-index 2147483647`, `requestFullscreen()` on load and click) the pixel at 150,400 stayed `#336699`, and the click
reached the chrome. Conditions: it must be re-raised by removing and re-adding on every show (see C3); it was
measured on a `gtk::Fixed`, not the product's `gtk::Layout` (not verified). The size of the chrome after a fullscreen
request was not measured in #861 (l. 69-73); the #1050 amendment below closes it for the Fullscreen API and for the
`<video>` path (#1055), and only the case `enable-fullscreen = true` stays not verified. The proof ran without `card`, and `compact.sh` ran only with `font` and `font,motion` (`combined.md` l. 48), so chrome above a hostile page with `card` on is **not verified**; the card story's hostile-page test must include `card` (VISION.md principle 2). Every M3 story that adds a view or an overlay keeps this rule and its hostile-page test.

## Interaction with ADR-0011

**Kept, with one amendment.** One toplevel and one container for all views is what makes the focus work: 24 of 24
keystrokes reached the clicked view with the chrome shown and hidden, under openbox
(`c3-compact.md` l. 88-102), and again with motion on (`c4-motion.md` l. 93-100).
Amendment: stacking is part of the host's contract. The adapter raises the chrome by re-adding it (C3). Open points,
all **not verified**: the re-add on a `gtk::Layout` (the prototype used a `Fixed`, whose minimum size is the very
reason for ADR-0011 amendment 1). Two suspects explain the "cannot shrink" limit of C1, cause not established: wry's `set_size_request` on the page view, and the `Fixed` asking for its children's extent (`c1-c2-card.md` l. 77-79);
a `gtk::Overlay` is not adopted. Not superseded.

## Combined measurement (#864)

All effects together (`card,tint,compact,motion,font`): startup median 277 ms (< 1 s), RSS 660 MB, against 283 ms / 675 MB for
the same prototype with no effect (`combined.md` l. 34-35). The memory drop is **not** a saving (l. 42-44).
**Motion with compact breaks three checks of the chosen mechanism** (rapid shortcut presses, transition count,
chrome height after resize; `combined.md` l. 56-63, cause **not verified**, tick callback suspected). The resize check is
known to be flaky; the other two come from one run, whether they are flaky is **not verified**. The story that ships
C3 and C4 must keep the chrome's visible state and size in step with the page and test it. `tabs` (tab-switch fade) with card, tint and font is not combined
(l. 82); the fade re-adds the page view (`c4-motion.md` l. 43), see "Not verified".

## Not verified

- **Wayland**: everything above is X11. The Shape extension of C1, stacking, overlay, hover polling on Wayland: unknown
  (`c1-c2-card.md` l. 15; `c3-compact.md` l. 142). Not verified.
- **Windows and macOS**: nothing measured. The prototype uses GTK, X11 Shape and WebKitGTK, which exist on neither. Not verified.
- A compositing manager, HiDPI, real hardware, GPU paths (`combined.md` l. 82); a transparent window and anti-aliased card corners (`c1-c2-card.md` l. 43, 109).
- **Card with tab fade**: the fade re-adds the page view (`c4-motion.md` l. 43) and tabs were never
  combined with the card (`combined.md` l. 19, 82) (superseded by #930: a tab switch with the card
  on was measured, `c1-layout.md` §4, and the corner is lost). Whether the fade itself keeps a shape
  is not verified, and the question is moot since ADR-0016 §7 builds no shape.
- Other window managers than openbox; IME and non-QWERTY layouts (`c3-compact.md` l. 140-148).

## Inputs for the next epics (`docs/ROADMAP.md` items 10 to 14)

| Item | Decision | Deciding measurement |
|---|---|---|
| 10 Design system (tokens, bundled fonts) | **Stays, with a note on the radius token**: C1 gives a 1-bit-edged radius on X11 only, or a square card (degraded option below). Fonts are inlined in the chrome HTML (a Latin subset is probably needed: 414 KB unsubset, subset size not measured). | C1 `c1-c2-card.md` l. 12, 77-80; C5 mechanism 1, 0 connections, `c5-font.md` l. 76, 114 |
| 11 Themes (OS light/dark, four themes, accent, gradient with grain, no restart) | **Reduced**: tint and gradient stay; **grain is dropped from the story until measured** (not verified); following the OS light/dark setting is not measured. | C2, `c1-c2-card.md` l. 13, 95-96 |
| 12 Compact mode (sidebar hidden, hover or shortcut, density) | **Stays**, hover and shortcut both measured; "density is only a layout value" is **not verified** (not measured). Must include the re-add and a hostile-page test, test hover under reduced motion (not run together), and cover motion + compact (see "Combined measurement"). | C3, `c3-compact.md` l. 21, 110-130; `combined.md` l. 56-63 |
| 13 Pinned essentials (icon grid in the sidebar) | **Stays as written**: chrome HTML content, no new capability. Not spiked, **not verified**. | none; unaffected by C1-C5 |
| 14 Motion ("transform and opacity only", 60 fps measured, reduced motion) | **Reduced**: the sidebar slide and tab fade are GTK moves and widget opacity, not CSS `transform`; "60 fps measured" can only be shown on real hardware (not verified), not on Xvfb. Reduced motion is honoured through `gtk-enable-animations` (OS path not verified). Tab open/close and panel motion were not spiked. After the tab-fade re-add, re-apply the card shape and test it (card + tab fade not verified). | C4, `c4-motion.md` l. 11-13, 53-54, 68-73 |

Roadmap item 9 (this spike) is done by this ADR. Milestone acceptance "startup stays under 1 s" holds with
`card,tint,compact,motion,font` (277 ms, `combined.md` l. 34-35); `gradient` was measured separately at 288 ms (`c1-c2-card.md` l. 96) and
`tabs` at 272 ms (`c4-motion.md` l. 113). C1 degraded option, if the board dislikes the limits listed in the C1 row: a square card with a margin
(item 10 then ships the radius token as 0, and the card story ships square). The story that ships the floating card
is assigned by the PO decision of 2026-12-17 (#880): **the floating page card (C1) ships with roadmap item 11 (Themes)**, because the card's margin is what shows the tint or gradient. Item 10 stays tokens only; item 12 owns the compact layout only. Its hostile-page test runs with `card` on.

## Screenshots

M3 interface PRs show each theme with the procedure in `docs/knowledge/design-spike/screenshots.md`
(`tools/screenshots/capture.sh`, then `tools/screenshots/publish.sh <pr>` to the orphan `screenshots` branch).
Known problem: `capture.sh` picked a 0 px window in the spike runs (#874, fixed by #877; the spike runs predate it, `combined.md` l. 74-75).

## Consequences

- No code changes with this ADR. `crates/` is untouched.
- ADR-0011 stays in force; the stacking contract and open points above are inputs to the stories of items 11 to 14.
- Prototype code stays on the `spike/m3-*` branches and is never merged.
