# ADR-0006 — Interface view (tab bar) and the interface ↔ core protocol

- Status: proposed (accepted by the board on merge)
- Amended by: ADR-0007, #100, #835, ADR-0015
- Date: 2026-11-30
- Epic: #84. Prerequisites: ADR-0001 (hexagon), ADR-0002 (typed errors), ADR-0004 (chrome in a
  webview, option A), ADR-0005 (`PageEngine` port).

## Context

Epic #84 adds Vigie's first interface: a 300 px vertical tab bar, served by a wry view fitted
with an IPC bridge (ADR-0004, decision 2). It is the only view that talks to the host: it sets the
trust boundary between the interface and the pages. The `PageEngine` port also has to be
completed (ADR-0005, Consequences: "does not show, hide or resize a view").
Order from VISION.md: privacy > hostile web > robustness > performance > replaceability.

## Facts verified at the source (2026-11-30)

Sources read in `/usr/local/cargo/registry/src/index.crates.io-1949cf8c6b5b557f/`. Installed
WebKitGTK: 2.54.3 (`pkg-config --modversion webkit2gtk-4.1`).

| # | Fact | Proof |
|---|---|---|
| G1 | `with_html` loads the page through `load_html(&html, None)` (no base URI); the wry docs announce a `null` origin. The effective URI (`about:blank`?) and what `with_navigation_handler` sees on the initial load are **not verified**. | `wry-0.57.3/src/lib.rs` l. 1255-1263; `src/webkitgtk/mod.rs` l. 385-389 |
| G2 | Each view gets its own `UserContentManager::new()`; the `ipc` handler and `window.ipc` are only set on the view that has an `ipc_handler`. A page view therefore has no access to the interface view's handler (proved at runtime in `ui.md`, criterion 2). | `webkitgtk/mod.rs` l. 408, 350-353, 731-760; `docs/knowledge/spike-moteur/ui.md` l. 40-48 |
| G3 | The IPC handler receives a `Request<String>` whose URI is that of the **main frame**, whatever the sending frame. The URI therefore does not prove the origin of the message. | `lib.rs` l. 1165-1183; `webkitgtk/mod.rs` l. 746-748 |
| G4 | `with_incognito(true)` gives the view its own `WebContext::new_ephemeral()`: the interface view shares no context, network process or storage with the pages. | `webkitgtk/mod.rs` l. 259-261; ADR-0005 F5 |
| G5 | `WebView::set_visible(bool)`: for an X11 child view, `XMapWindow`/`XUnmapWindow` of its window, then `show_all`/`hide` of the widget. `set_bounds(Rect)`: `move_` + `resize` of the child GTK window, then `size_allocate`. Visual effect, stacking order and switching cost **not measured**. | `webkitgtk/mod.rs` l. 978-1037 |
| G6 | `evaluate_script` goes through `eval`: before the first `LoadEvent::Committed`, the script is queued and run at commit. The effect of a `script-src 'none'` CSP on these scripts (`run_javascript`) is **not verified**. | `lib.rs` l. 2103-2108; `webkitgtk/mod.rs` l. 360-377, 791-800 |
| G7 | `with_navigation_handler` only handles `PolicyDecisionType::NavigationAction` (not `NewWindowAction`, not `Response`). | `webkitgtk/mod.rs` l. 562-580 |
| G8 | `with_new_window_req_handler` only receives the URL and `NewWindowFeatures` (opener): the navigation action is not passed on. `webkit2gtk::NavigationAction::is_user_gesture()` exists, but reading it requires a `connect_create` set directly on `webview()`. Its behaviour for a script-initiated `window.open` is **not verified** (PO decision 2: out of the epic). | `webkitgtk/mod.rs` l. 503-507; `webkit2gtk-2.0.2/src/auto/navigation_action.rs` l. 76 |
| G9 | `TabId` has no public constructor (private `TabId(u64)`): the interface cannot designate a tab without a conversion provided by the domain. | `crates/vigie-domain/src/tab.rs` l. 7 |
| G10 | `vigie-app` only allows `thiserror` (`xtask/src/rules.rs` l. 42); adapters and the shell have no allowlist (l. 43). | `xtask/src/rules.rs` |
| G11 | serde_json 1.0.154 (2026-10-11, not yanked, `MIT OR Apache-2.0`, MSRV 1.71) is the latest version; it is already in `Cargo.lock` (through `cargo_metadata`). serde 1.0.229 is already a workspace dependency. | `cargo info serde_json`; `GET https://crates.io/api/v1/crates/serde_json/versions`; `Cargo.lock` |

## Decision

### 1. `PageEngine` port: show, hide, size

Three methods are added to the `vigie-app` port (no wry/tao/gtk type):

```rust
fn show_view(&mut self, tab: TabId) -> Result<(), PageEngineError>;
fn hide_view(&mut self, tab: TabId) -> Result<(), PageEngineError>;
fn set_page_area(&mut self, area: PageArea) -> Result<(), PageEngineError>;
```

- `PageArea { x, y, width, height }` (physical pixels, `u32`) is a `vigie-app` type;
  `PageArea::new` rejects a zero width or height (`PageAreaError::Empty`): the adapter's
  `checked_size` check (Xlib `BadValue`) moves up into the type.
- `set_page_area` applies to **all** views, present and future; it does nothing if the area has
  not changed (#81). It replaces `WryPageEngine::resize`.
- A view is born **hidden**: the use case decides which one to show. The use case hides the
  previously active view **before** showing the new one (epic criterion).
- The window geometry is computed in `vigie-app` by a pure function
  `layout(width, height, panel) -> Result<Layout, LayoutError>` (amended, #835): a `CHROME_WIDTH = 300` px bar on
  the left, pages on the rest. A window that is too narrow (≤ 300 px) is a typed error, not a
  panic; the x = 313 offset and the black view at 150 px (ADR-0004) are established by the
  research story before the layout compensates for them.

### 2. Interface → core protocol: closed type in `vigie-app`, wire format in the adapter

- `vigie-app` defines `UiCommand { Activate(TabId), Close(TabId), Reload(TabId), NewTab }` and
  `Browser::handle(engine, UiCommand) -> Result<(), BrowseError>`. No serialisation in `app`
  (G10 unchanged).
- The domain exposes `TabId::from_raw(u64)` and `TabId::get(self) -> u64`. Forging an identifier
  gains nothing: each use case checks that it exists (`TabStripError::NotFound`).
- The wire format is **JSON**, decoded and encoded in `vigie-adapter-wry` by serde (G11) on
  structures private to the adapter (`#[serde(tag = "cmd", deny_unknown_fields)]`), never on the
  `app` types. The decoder is a pure function `decode(&str) -> Result<UiCommand, UiMessageError>`:
  a message longer than 256 bytes is rejected **before** parsing (`TooLong`) (amended by ADR-0007 §5: 65,536 bytes; an unknown field gives `Malformed`), invalid JSON
  (`Malformed`), unknown command (`Unknown`). A `TabId` missing from the bar is a use-case
  error (`BrowseError::Tabs(NotFound)`), not a decoder error. Errors are logged without the message
  content.
- Rejected alternative: a home-made text format (`activate 3`). It avoids serde for decoding but
  not for encoding (§3), where hand-escaping a hostile title into a JavaScript literal is the main
  risk (rank 2).

**Amended (#100):** ids (`TabId`, `HistoryEntryId`) are encoded as decimal strings on the wire, because a JS number is exact only up to 2^53.

### 3. Core → interface: untrusted data rendered as text

- `vigie-app` projects the state: `Browser::tab_bar() -> Vec<TabRow>` with `TabRow { id, label,
  active, renderer_lost }`. `label` follows the window-title rule: the title, otherwise the host,
  otherwise « Nouvel onglet ».
- The adapter encodes the list as JSON (serde_json) and calls `evaluate_script("vigie.render(<json>)")`.
  JSON is a subset of ECMAScript since ES2019 (U+2028/U+2029 allowed): an adversarial X11 test
  confirms it under WebKitGTK 2.54.3 with a title containing U+2028, `</script>`, `"` and `\`.
- The interface script creates text only through `textContent` (never `innerHTML`,
  `insertAdjacentHTML`, `document.write`, or an attribute built by concatenation). An adversarial
  test checks that a title `<img src=x onerror=…>` creates no element.

### 4. Interface view: embedded, no network, no navigation

- HTML, CSS and JS in a single file `crates/vigie-adapter-wry/assets/chrome.html`, embedded with
  `include_str!` and loaded through `with_html` (G1). Never `with_custom_protocol` (ADR-0005 §5),
  never `with_url`.
- Same hardening as page views (`incognito`, `devtools(false)`, downloads refused, new windows
  `Deny`), plus `with_ipc_handler`. Its `with_navigation_handler` refuses any navigation after the
  initial load (exact rule according to G1, established by the research story).
- CSP in a `<meta>`: `default-src 'none'`; `style-src 'unsafe-inline'`; scripts: `script-src 'none'`
  if `evaluate_script` is still allowed under this CSP (G6), otherwise a `sha256` hash of the only
  inline script, checked by a test. The choice follows the research story.
- No `<iframe>` in the interface: only the main frame talks to the host (G3).

### 5. Interface events: same path as the engine's

The shell moves from `EventLoop<PageEvent>` to `EventLoop<ShellEvent>` with
`ShellEvent { Page(PageEvent), Ui(Result<UiCommand, UiMessageError>) }`; the IPC handler sends to
the proxy like the engine sink (ADR-0005 §2). No use case runs inside a GTK callback.

### 6. Last tab closed

The window stays open with an empty bar and the « Nouvel onglet » button; the window title falls
back to "Vigie" (`Browser::window_title`). Closing the window on a click in the bar would surprise
the user without protecting anything (rank 4).

## Consequences

- `vigie-adapter-wry` gains `serde` (workspace) and `serde_json = "1.0.154"` (new workspace
  dependency). `vigie-app` and `vigie-domain` keep their allowlists.
- `ViewClosed` (a page calling `window.close()`) now changes the active tab: the use case needs
  the engine to show the neighbour, so `on_page_event` takes `&mut dyn PageEngine`. Reporting it
  from the adapter remains #78.
- Nothing changes for `NewWindowRequested`: still `Deny` (PO decision 2). G8 gives the lead
  (`connect_create` + `is_user_gesture`) for the epic that will open these requests in a tab.
- Memory: one view (hence one ephemeral context) more than the number of tabs; RSS at 1 and 10
  tabs measured and recorded (PO decision 3).
- Not verified, to be established by the research story: effective URI and origin under
  `with_html`, navigation decision on the initial load, CSP and `evaluate_script`, effect and cost
  of `set_visible`/`set_bounds`, cause of the x = 313 offset and of the black view at 150 px.

## Amendment (#686): navigation rule fails closed

G1 is now **verified (wry 0.58.2, #686)**: `with_html` and `load_html(CHROME_HTML)` both call
`webkit_web_view_load_html(html, None)`; the `decide-policy` handler receives exactly the string
`about:blank`, one call per load (WebKitGTK 2.54.3, Xvfb; `location = 'about:blank'` presents the same URI, `about:blank#x` and
`https://…` are distinct strings).

Rule (§4): the interface view's navigation handler admits a navigation only if the gate is armed
**and** the URI is exactly `about:blank` (string equality). The gate is a counter of outstanding
loads (#692): one at build time, plus one per `rearm()` (ADR-0012, one per `load_html`). Every call
takes one off, whatever its URI, so a refusal consumes an admission. Admissions left by a load that never reaches `decide-policy` stay open until a navigation
consumes them; they can only admit `about:blank`, which can only empty the view.
Any navigation other than `about:blank` is refused; a script's `about:blank` can only empty the view.

## Amendment (#835): `layout` signature

§3 describes the first shape of `layout`. Since #834 it is
`layout(width: u32, height: u32, panel: PanelState) -> Result<Layout, LayoutError>`.
`LayoutError` has `TooNarrow` (the window leaves fewer than `MIN_PAGES_WIDTH` px beside the
chrome) and `Area` (wraps the `PageAreaError` of `PageArea::new`); `PageAreaError` no longer
carries `TooNarrow`.
