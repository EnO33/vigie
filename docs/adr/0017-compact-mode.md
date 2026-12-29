# ADR-0017 — Compact mode: overlay layout, reveal state in `vigie-app`, density as spacing tokens

- Status: proposed (accepted by the board on merge)
- Date: 2026-12-24
- Epic: #1100 (roadmap item 12, compact mode). Prerequisites: ADR-0001 (hexagon), ADR-0002 (typed
  errors), ADR-0011 (one `gtk::Layout`, focus), ADR-0013 §6 (`Ctrl+Shift+A` on the toplevel),
  ADR-0014 C3 and "Constraint: the chrome is always above the page", ADR-0015 (tokens), ADR-0016 §1,
  §3, §4 and §7 (appearance model, class switch, `appearance.toml`, square card).
  Amends: ADR-0016 §4 (missing keys), ADR-0014 C3 "Lives in" (no port trait, see §4).

## Context

Epic #1100 asks for a compact mode (sidebar hidden, revealed **over** the page by hovering the left
edge or by a chord), and a density setting (Standard, Dense), stored next to the theme and applied
without a restart. The PO left six facts to the architect. This ADR settles them from the code, the
spike notes of ADR-0014 and the sources in the image; what stays open is listed in "Not verified"
and is closed by an acceptance criterion of a named story.

Order from `VISION.md`: privacy > hostile web > secrets > robustness > performance > replaceability.

## Facts verified at the source (2026-12-24)

| # | Fact | Source |
|---|---|---|
| F1 | `layout()` returns side-by-side areas: `pages.x = chrome.width + margin`; the only callers are `vigie-shell/src/fit.rs` and `vigie-shell/src/main.rs` (two sites). | `crates/vigie-app/src/layout.rs` l. 72-104; `grep -rn "layout(" crates/vigie-shell/src` |
| F2 | `appearance.toml` is read into a `#[serde(deny_unknown_fields)]` struct whose four fields are all required; a missing key is `Malformed` today. `load` never writes. | `crates/vigie-adapter-config/src/appearance.rs` l. 72-78, 102-113 |
| F3 | Spacing is four tokens `--space-1..4` = 2, 4, 6, 8 px; font sizes are separate tokens. No rule or test enforces a 24 × 24 px target today. | `crates/vigie-app/src/design.rs` l. 233-241; `crates/vigie-adapter-wry/src/tokens_css.rs` l. 177; `grep -n "min-height\|24px" crates/vigie-adapter-wry/assets/chrome.html` |
| F4 | The toplevel chord mechanism (`connect_key_press_event` on the tao window, autorepeat guard, group-0 fallback) is generic; only `is_panel_toggle` names the key. | `crates/vigie-adapter-wry/src/shortcut.rs` l. 24-116 |
| F5 | `Ctrl+Shift+S` is bound by neither the GNOME WM defaults nor openbox's default `rc.xml`; GTK 3's default key theme is empty (bindings are inline in widget code, not read). | `/usr/share/glib-2.0/schemas/org.gnome.desktop.wm.keybindings.gschema.xml` (all defaults use `Alt`, `Super` or `Control+Alt`); `/etc/xdg/openbox/rc.xml` l. 196-316 (`C-A-*`, `S-A-*`, `W-*`, `A-*`, `Print`); `/usr/share/themes/Default/gtk-3.0/gtk-keys.css` |
| F6 | GDK 0.19 has `Display::default_seat`, `Seat::pointer` (both `Option`), `Window::device_position(&Device) -> (Option<Window>, i32, i32, ModifierType)`, `DeviceExt::window_at_position(&self) -> (Option<Window>, i32, i32)`; glib 0.22.11 (the only glib in `Cargo.lock`; `gtk-0.19.0/Cargo.toml` requires `glib = "0.22"`) has `timeout_add_local(Duration, F) -> SourceId`; `gtk::Layout` has `put`, `move_`, and `ContainerExt::remove`. | `gdk-0.19.0/src/auto/display.rs` l. 85, `src/auto/seat.rs` l. 54, `src/auto/window.rs` l. 327, `src/auto/device.rs` l. 230; `glib-0.22.11/src/source.rs` l. 455; `gtk-0.19.0/src/auto/layout.rs` l. 362, 374, `src/auto/container.rs` l. 228 |
| F7 | The card ships square, no Shape (ADR-0016 §7): the card is only the page view's bounds. | `docs/adr/0016-themes.md` §7 |
| F8 | The chrome is driven through concrete `WryChrome` methods (`render`, `focus`, `set_area`…), not a port trait; `WryPageEngine::focus_view(TabId)` exists outside the `PageEngine` port. | `crates/vigie-adapter-wry/src/chrome.rs` l. 472-600; `crates/vigie-adapter-wry/src/engine.rs` l. 336 |
| F9 | `Escape` in the chrome (as merged in #1135, #1140): an edited, unsubmitted address consumes it (l. 195-197); AI stop while sending (l. 771). One listener, registered last (l. 957-962), ignores `defaultPrevented`, `repeat`, modified Escape and IME composition, closes the innermost open panel (appearance, keys, history), and only when none is open posts `conceal`. | `crates/vigie-adapter-wry/assets/chrome.html` |

No new crate, image or tool is needed: every API above is in a dependency already locked
(`gtk 0.19.0`, `gdk 0.19.0`, `glib 0.22.11`, `serde 1.0.230`, `toml 1.2.3`).

## Decision

### 1. Appearance model and storage (epic fact 5)

- `vigie_app::appearance` gains `Density = Standard | Dense` (same `named_enum!`, names `standard`,
  `dense`), and `AppearanceParseError::UnknownDensity`.
- `Appearance` gains `compact: bool` (default `false`) and `density: Density` (default `Standard`).
  `AppearanceCommand` gains `SetCompact(bool)` and `SetDensity(Density)`. `Shown` gains both fields.
- `appearance.toml` gains the keys `compact` (bool) and `density` (string). **Amends ADR-0016 §4:**
  these two keys may be missing; a missing key takes its default (`#[serde(default)]`), so a file
  written before #1100 loads as before with compact off and Standard. The four older keys stay
  required. An unknown key or an unknown value still makes the whole file `Malformed`. `load` still
  never writes; the next user choice writes all six keys.
- Accepted limit: a file written by this version is `Malformed` for an older Vigie (it denies the
  unknown keys) and that version falls back to defaults with its notice. Downgrades are not supported.

### 2. Layout contract (epic fact 6)

`layout()` gains a parameter `mode: ChromeMode` with `ChromeMode = Docked | Overlay`.

- `Docked`: today's result, unchanged, every existing test kept.
- `Overlay`: `chrome` is the same area as `Docked` (x = 0, width `CHROME_WIDTH` or the open-panel
  width, full height); `pages` is computed **as if the chrome were 0 px wide**: x = margin, width =
  window width − 2 × margin, with the same per-axis margin reduction. The pages therefore never
  depend on whether the chrome is shown, which is the "0 px size change" criterion by construction.
  The panel fitting rule and `TooNarrow` stay as in `Docked`, so a window that cannot dock the chrome
  cannot overlay it either.
- Shown or hidden is **not** a layout input: the adapter hides the chrome view, the areas stay the same.

### 3. Reveal state: a pure machine in `vigie-app`

New module `vigie_app::reveal`, no I/O, no GTK type:

- `PointerZone = Edge | Chrome | Page | Outside`, and `pub fn pointer_zone(x: Option<u32>,
  chrome_width: u32, window_width: u32) -> PointerZone`: `None` or `x ≥ window_width` → `Outside`;
  `x < EDGE_ZONE` (`EDGE_ZONE = 4` logical px, the spike's value, `c3-compact.md` "Pointer hover")
  → `Edge`; `x < chrome_width` → `Chrome`; else `Page`.
- `RevealEvent = Compact(ChromeMode) | Pointer(PointerZone) | Chord | Escape | Focus(bool) | Panel(PanelState)`
  (`ChromeMode` and `PanelState` are the `layout` enums; `Panel` is the AI panel), and
  `ChromeReveal::new(ChromeMode)`.
- `ChromeReveal::apply(RevealEvent) -> RevealEffects { show: Option<bool>, focus: Option<FocusTarget> }`,
  `FocusTarget = Chrome | Page`; `show` is set only when visibility changes.
- Rules (compact on; compact off means always shown and every other event is a no-op):
  1. `Pointer(Edge)` while hidden → shown by hover. Entering `Chrome` from `Edge` keeps it shown.
  2. `Pointer(Page | Outside)` → hidden, only if shown by hover, focus is not in the chrome and the
     panel is closed (PO decisions 3 and 4).
  3. `Chord` while hidden → shown by shortcut, focus `Chrome`. `Chord` or `Escape` while shown →
     hidden, focus `Page`, except while the panel is open: then it is a no-op (PO decision 3: the
     panel keeps the chrome shown until it is closed). A chrome revealed by the shortcut stays shown
     until focus has entered it; once focus has entered and then left it, it follows rule 2 (pointer
     not over the chrome or the edge, panel closed).
  4. `Focus(false)` or `Panel(false)` re-evaluates rule 2 with the last pointer zone. A machine
     focus request `Page` clears the focus-inside flag at once; the machine does not wait for a
     toolkit focus-out.
  5. `Panel(true)` → shown, held. `Compact(true)` → hidden, focus `Page` if focus was in the chrome.
     `Compact(false)` → shown (docked). Every compact switch resets the pointer zone to `Outside`;
     the shell feeds the first read of the pointer watch.
  6. After an explicit hide (`Chord` or `Escape`), a pointer still in the edge strip does not reveal
     the chrome; it must leave the strip and come back.
- Rapid chords alternate exactly (one transition per chord): the epic's "rapid presses" check is a
  property test of the machine, not only an X11 run.

### 4. Where the GTK side lives (amends ADR-0014 C3 "Lives in")

All in `vigie-adapter-wry`; the shell carries events in and effects out. There is **no new port
trait**: the chrome is not behind a port today (F8), and the replaceable contract is the pair
`RevealEvent` / `RevealEffects`, which holds no GTK type. A second engine would implement the same
three adapter functions below.

- **Raise**: `WryChrome::reveal()` removes the chrome widget from the `ViewHost` layout, `put`s it
  back (last child is on top), places it at its area and shows it; `WryChrome::conceal()` hides it.
  The re-add on a `gtk::Layout` (not the spike's `Fixed`) is proven by the story's X11 test.
- **Chord**: `Ctrl+Shift+S`, caught on the toplevel by the same mechanism as `Ctrl+Shift+A`
  (`shortcut.rs` gains a chord parameter; one mechanism, two chords). It is caught before WebKit, so
  the page never sees it and WebKit bindings cannot collide (F4). Chosen over `Ctrl+Shift+B`,
  `Ctrl+\`, `F6`: `S` was measured in the spike (24 of 24 keystrokes), no WM default binds it (F5),
  and it does not depend on a layout-specific key such as `\`.
- **Hover**: a `glib::timeout_add_local` poller reads the seat pointer every 16 ms. It first asks
  `DeviceExt::window_at_position` which window is under the pointer: when that is not Vigie's
  toplevel (another client's window, or one of Vigie's own popups), the pointer reads `Outside`.
  Otherwise it reads `device_position` on the toplevel's `gdk::Window`, maps it with `pointer_zone`
  and emits a `PointerZone` only when it changes. The host reads the pointer, so a page script can neither fake nor block a reveal.
  It runs only while compact mode is on (the `SourceId` is removed when it is turned off). No seat,
  no pointer or no `gdk::Window` → `HoverError::Unavailable`, reported once; the chord still works.
- **Focus**: focus-in and focus-out of the chrome widget become `Focus(bool)`; `FocusTarget::Page`
  is carried out by `WryChrome::conceal()` (amendment 1); `FocusTarget::Chrome` calls
  `WryChrome::focus()`.
- **Escape**: the chrome script posts `{ cmd: "conceal" }` (new `UiCommand::Conceal`) for a plain,
  first `Escape` that no control consumed and no panel is open to close (F9: an edited address and
  the AI stop keep priority, an open panel closes first).
  The chrome is our own document (ADR-0006), so this message is trusted like every chrome message.

### 5. Density: spacing tokens only (epic fact 1)

- `vigie_app::design` gains `pub const fn spacing(density: Density) -> Spacing` (the four
  `space_*` values); `spacing(Standard)` equals today's `TOKENS` values. Dense values are chosen in
  the story under three tested constraints: every Dense value ≤ its Standard value, at least the
  tokens of a tab row strictly smaller, no font, colour or radius token changed.
- A new token `--target-min: 24px` (`TARGET_MIN`) and a chrome rule giving every interactive control
  `min-height` and `min-width` of `var(--target-min)`, in both densities (WCAG 2.2 SC 2.5.8).
- The adapter renders a `:root.density-dense { --space-1: …; … }` block, and
  `window.vigie.setAppearance` gains a `density` name checked against a fixed list, switching a class
  as ADR-0016 §3 does for theme and accent. No reload, no recomposition.
- Because density changes no colour token, the contrast cross-product of ADR-0016 §2 is unchanged;
  a test asserts the density block declares only `--space-*` tokens, which is what makes
  "0 contrast pairs below AA in Dense" true by construction.

### 6. Re-raise with the card on (epic fact 4)

The card has no shape (F7): it is the page view's bounds. The re-add touches the chrome widget only,
so it cannot drop a card shape. What stays to prove is stacking and input with the card margin on and
a hostile page, which is an acceptance criterion of the raise story and of the final evidence story.

### 7. Motion

None in this epic (PO decision 1): reveal and conceal are instant, which is also the reduced-motion
behaviour. Roadmap item 14 inherits "motion + compact".

## Rejected

- **`gtk::Overlay`**: loses page clicks and keys with `pass_through = false`, unstable child width
  otherwise (`c3-compact.md` verdict table).
- **A hot-zone `EventBox`** for hover: not tried in the spike, and a WebKit view may take the motion
  events; polling was measured (164 ms upper bound).
- **Hover detected by a script in the page or the chrome**: a page could fake or block it (VISION.md
  principle 2).
- **Density as a `Tokens` axis** (`tokens(theme, accent, density)`): multiplies the colour blocks and
  the contrast cross-product for values that carry no colour.
- **Compact and density in `config.toml`**: ADR-0016 §4, one source per value, both are set from the
  interface (PO decision 6).

## Not verified

- **Idle CPU of the 16 ms poller.** Measured by the hover story (process CPU over 30 s, compact on
  vs off). If the difference exceeds 1 % of one core, the story raises the interval to 33 ms (hover
  threshold 200 ms still holds on paper: not measured).
- **The re-add on `gtk::Layout`** (ADR-0014 C3 open point): proven or refuted by the raise story's
  X11 test, before any shell wiring.
- **`Ctrl+Shift+S` on desktops other than GNOME WM defaults and openbox** (KDE, GNOME Shell's own
  schema, which is not in the image), and in web apps that bind it: such a page loses the chord.
- **Wayland**: `device_position` and stacking unknown (ADR-0014). The chord is the minimum there.
- **The Dense values reaching more rows while every target stays ≥ 24 × 24 px**: measured in WebKit
  by the density story.

## Consequences

- No code changes with this ADR.
- Stories of #1100 implement §1 to §5; the shell wiring waits for the `WindowLoop` extension point
  (#1075).
- ADR-0016 §4 now allows missing keys for `compact` and `density` only.

## Amendment 1 (2026-12-28): `conceal` carries out `FocusTarget::Page` (#1114, PR #1157)

§4 had the shell call `WryPageEngine::focus_view(active)` for `FocusTarget::Page`. That call is
dropped.

- `ChromeReveal` asks for `FocusTarget::Page` only together with `show: Some(false)` (property test
  in `vigie-app/src/reveal.rs`), so `WryChrome::conceal()` always runs first.
- `WryChrome::conceal()` already gives the keyboard to the visible page when the chrome held it
  (`hand_focus_to_page`). The second call changed nothing observable, and the mutation gate reported
  it as a survivor.
- The X11 test of `crates/vigie-shell/tests/window.rs` still checks the behaviour: after the
  concealing chord, a key press reaches the page.

Consequence: if `conceal()` fails, the error is reported and the keyboard is not moved.
A future event that asks for `FocusTarget::Page` without hiding the chrome needs its own focus call.
