# ADR-0012 — Recovering the interface view after its web process dies

- Status: proposed (accepted by the board on merge)
- Date: 2026-12-08
- Issue: #111. Completes ADR-0006 §4 (interface view) and mirrors ADR-0005 (`RendererLost` for
  page views).

## Context

The interface view (`WryChrome`, `crates/vigie-adapter-wry/src/chrome.rs`) shows the tabs, the
URL bar, the history panel and the "AI keys" view; the AI panel (roadmap item 8) will live in
it too. It has no `web-process-terminated` handler (`grep -n terminated chrome.rs`: nothing).
If its WebKit web process dies, the `Loading` state stays `Loaded`, so `render`,
`render_history` and `render_keys` keep returning `Ok` into a dead page. The window then shows
a blank strip and the user can no longer switch tabs, type an address or quit from the
interface. Page views already handle the same event (ADR-0005: `RendererLost`, reload on user
request, `engine.rs` l. 272-279); the interface view has no "reload" button to offer, since it is
the place such buttons live.

Options:

1. **Typed error only** (`ChromeError::Lost` from every later call). Honest, but the browser
   stays unusable until the user kills it.
2. **End the session** at once. Simple, but a single renderer crash costs every open tab.
3. **Rebuild the interface in place and replay the state**, with a crash-loop guard that ends
   the session when the rebuild keeps failing.

## Facts verified at the source (2026-12-08)

Sources read in `/usr/local/cargo/registry/src/index.crates.io-1949cf8c6b5b557f/`.

| # | Fact | Proof |
|---|---|---|
| F1 | `WebViewExt::connect_web_process_terminated(Fn(&Self, WebProcessTerminationReason))` exists under feature `v2_20` (the workspace enables `v2_38`). Reasons: `Crashed`, `ExceededMemoryLimit`, `TerminatedByApi`. | `webkit2gtk-3.0.0/src/auto/web_view.rs` l. 2958-2966; `src/auto/enums.rs` l. 4361-4365; `Cargo.toml` l. 24 |
| F2 | wry's `WebView::load_html(html)` calls `webkit_web_view_load_html(html, None)`, the same call `with_html` makes at build time. | `wry-0.58.2/src/webkitgtk/mod.rs` l. 391-392, 898-901 |
| F3 | wry's navigation handler is a `decide-policy` handler on `NavigationAction`: it sees the `about:blank` load of `load_html` exactly like the initial one, so `InitialLoadOnly` would refuse a second `load_html`. | `wry-0.58.2/src/webkitgtk/mod.rs` l. 566-595 |
| F4 | wry's `evaluate_script` is `run_javascript` on the WebKit view once the page is committed (scripts before that are queued and replayed at `Committed`). `WebViewExt::run_javascript` is available without the `v2_40` feature. | `wry-0.58.2/src/webkitgtk/mod.rs` l. 783-815; `webkit2gtk-3.0.0/src/auto/web_view.rs` l. 1494-1497 |
| F5 | The shell only re-renders what changed (`Shown`, `crates/vigie-shell/src/events.rs` l. 167-179), and the page counts "AI keys" openings from 1 since its own load (`assets/chrome.html` l. 474), while the shell's `KeysGeneration` counts since startup (`events.rs` l. 31-46). | read |

**Not verified**: that WebKitGTK 2.x actually starts a new web process for a `load_html` on a
view whose process was killed (`kill -9`), and that wry's IPC handler (a script message handler
on the view's `UserContentManager`) answers after that restart. The implementing story proves
both with a real `kill -9` under Xvfb; if either fails, see "Fallback" below.

## Decision

Option 3.

### 1. Adapter: detect, then reload on request

- `WryChrome` connects `web-process-terminated` on the WebKit view, for **every** reason
  (nothing in Vigie calls `terminate_web_process` on this view, so `TerminatedByApi` is also an
  unexpected death).
- The handler, synchronously: puts `Loading` back to `Pending` (empty), so every later
  `render*` call is kept and sent once the new page has loaded instead of being lost or
  "succeeding" into a dead page; then calls a new `on_lost` callback given to `WryChrome::new`.
  The reason is not passed on (same rule as ADR-0005). Nothing reloads by itself in the adapter.
- New method `WryChrome::reload(&self) -> Result<(), ChromeError>`: re-arms `InitialLoadOnly`
  for exactly one admission, then calls `load_html(CHROME_HTML)` (F2, F3). The guard still
  refuses every navigation the page itself starts.
- `evaluate_with_callback` keeps refusing while `Pending`, so it refuses between the crash and
  the end of the reload.

### 2. Shell: replay and crash-loop guard

- New `ShellEvent::ChromeLost`. On it, the loop asks a small pure type (in `events.rs`, tested
  without a display) whether a rebuild is still allowed: **at most 3 rebuilds per session**.
  - Allowed: `chrome.reload()`, then reset `Shown` to its default so the next refresh replays the
    tab bar, the address bar, the window title and the history panel in full, and start a new
    "AI keys" epoch (below). Then run the usual refresh.
  - Spent, or `reload()` fails: log one line on stderr (no page data) and leave the loop with
    exit code `FAILURE`, like any other fatal `ShellError`.
- "AI keys" epoch: after a reload the page counts openings from 1 again (F5) and starts with the
  view closed. The gate must (a) send page-relative opening numbers, and (b) never render an
  answer the worker computed for an opening before the reload. Suggested shape: `KeysGate`
  keeps a monotonic generation plus the generation at the last reload; `opening()` is relative
  to it.

### 3. Simplification that falls out of it

Both handlers (`load-changed` `Finished` and `web-process-terminated`) are connected on the
WebKit view after `build_gtk`, like `engine.rs` does; each receives `&webkit2gtk::WebView`, so
the `Finished` flush runs scripts with `run_javascript` (F4). `Rc<OnceCell<WebView>>`, the `Weak`
and the unreachable `ChromeError::Build { "vue absente" }` go away: `WryChrome` holds its
`WebView` directly. wry's `with_on_page_load_handler` is no longer used by the chrome view.

### Fallback

If the story shows that `load_html` on the dead view does not bring the interface back (F-not
verified), the adapter instead drops the dead `WebView` and builds a new one in the same
`ViewHost` with the same builder (one private function shared by `new` and `reload`). The shell
side (§2) does not change. The developer records which path holds in the PR.

## Consequences

- A crash of the interface process costs at most a blink and an unsent draft in the address
  field; tabs, pages and history are kept. A repeated crash ends the session cleanly instead
  of leaving a dead window.
- The AI panel epic inherits this: its state must be replayable from the core, never only held
  in the page, or it is lost on a rebuild.
- Page views are unchanged (ADR-0005: no automatic reload).
- `evaluate_with_callback` stays public, as decided in PR #110; out of scope here.
