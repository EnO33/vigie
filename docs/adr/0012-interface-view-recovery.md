# ADR-0012 — Recovering the interface view after its web process dies

- Status: proposed (accepted by the board on merge)
- Date: 2026-12-08
- Issue: #111. Completes ADR-0006 §4 (interface view) and mirrors ADR-0005 (`RendererLost` for
  page views).

## Context

The interface view (`WryChrome`, `crates/vigie-adapter-wry/src/chrome.rs`) shows the tabs, the
URL bar, the history panel and the "AI keys" view; the AI panel (roadmap item 8) will live in
it too. Before #569 it had no `web-process-terminated` handler.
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
| F2 | wry's `WebView::load_html(html)` calls `webkit_web_view_load_html(html, None)`, the same call `with_html` makes at build time, and always returns `Ok(())`: a reload that never finishes is not reported. | `wry-0.58.2/src/webkitgtk/mod.rs` l. 391-392, 898-901 |
| F3 | wry's navigation handler is a `decide-policy` handler on `NavigationAction`: it sees the `about:blank` load of `load_html` exactly like the initial one, so `InitialLoadOnly` would refuse a second `load_html`. | `wry-0.58.2/src/webkitgtk/mod.rs` l. 566-595 |
| F4 | wry's `evaluate_script` is `run_javascript` on the WebKit view once the page is committed (scripts before that are queued and replayed at `Committed`). `WebViewExt::run_javascript` is available without the `v2_40` feature. | `wry-0.58.2/src/webkitgtk/mod.rs` l. 783-815; `webkit2gtk-3.0.0/src/auto/web_view.rs` l. 1494-1497. `run_javascript` is deprecated under `v2_40`: moving the workspace to that feature needs `evaluate_javascript` first (`#[allow]` is forbidden) |
| F5 | The shell only re-renders what changed (`Shown` in `crates/vigie-shell/src/events.rs`), and the page counts "AI keys" openings from 1 since its own load (`keysOpening` in `crates/vigie-adapter-wry/assets/chrome.html`), while the shell's `KeysGeneration` counts since startup (`events.rs`). | read |

**Verified in PR #569** (issue #111, real `kill -9` under Xvfb): `load_html` on the dead view
brings the page back and the IPC handler answers. The fallback of rebuilding the `WebView` is
not needed.

## Decision

Option 3.

### 1. Adapter: detect, then reload on request

- `WryChrome` connects `web-process-terminated` on the WebKit view, for **every** reason.
  `WryChrome::restart()` (amendment, #646) is the one place Vigie calls `terminate_web_process`
  on this view, when the reload deadline expired: it sets a "termination requested" flag, kills
  the hung process, then reloads like `reload()`. A `TerminatedByApi` with the flag set consumes
  it, does **not** call `on_lost` (so no `ChromeLost`) and leaves `Loading` to `restart()`,
  which already reset it through `reload()`; kept renders survive. Any other case (including `TerminatedByApi` without the flag) is reported as
  before. A non-API reason leaves the flag set: only Vigie calls the API, so that is accepted.
  The flag makes the signal's timing (synchronous or not) irrelevant.
- `Finished` is gated on `Started` (amendment, #646): `Loading` records whether a
  `LoadEvent::Started` was seen since its last reset (`restart()`, `lose()`). A `Finished` with
  none does nothing, and kept scripts are not dropped by `Started`. This stops a stray `Finished`
  of a load cancelled by `load_html` from marking the new load `Loaded`.
- The handler, synchronously: puts `Loading` back to `Pending` (empty), so every later
  `render*` call is kept and sent once the new page has loaded instead of being lost or
  "succeeding" into a dead page; then calls a new `on_lost` callback given to `WryChrome::new`.
  The reason is not passed on (same rule as ADR-0005). Nothing reloads by itself in the adapter.
- New method `WryChrome::reload(&self) -> Result<(), ChromeError>`: adds one `InitialLoadOnly` admission per call (a counter of outstanding loads, #692; cleared at the `Finished` that counts), puts `Loading` back to `Pending` if it was `Loaded` (a load cut short may never emit `Finished`; scripts already kept are not dropped), then calls `load_html(CHROME_HTML)` (F2, F3). `WryChrome::is_loaded` reports the state. The guard still
  refuses every navigation the page itself starts.
- `evaluate_with_callback` keeps refusing while `Pending`, so it refuses between the crash and
  the end of the reload.

### 2. Shell: replay and crash-loop guard

- New `ShellEvent::ChromeLost`. On it, the loop asks a small pure type (in `events.rs`, tested
  without a display) whether a rebuild is still allowed: **at most 3 rebuilds per session**.
  The budget is a count, not a rate, on purpose: it is the simplest guard against a crash loop,
  and a view that dies three times in one session is not trustworthy. The cost is that three
  crashes hours apart also end a long session. A window (N in T) is a possible follow-up.
  - Allowed: `chrome.reload()`, then reset `Shown` so the next refresh replays the page state.
    Everything is replayed **except** the window title (it belongs to the window, which a rebuild
    does not touch) and the history status (a rebuild is not a new failure to log). The history
    query is restored too: a replayed filter next to an empty field was a visible bug (#585).
    Start a new "AI keys" epoch (below). Then run the usual refresh.
  - Spent, or `reload()` fails: log one line on stderr (no page data) and leave the loop with
    exit code `FAILURE`, like any other fatal `ShellError`.
- "AI keys" epoch: after a reload the page counts openings from 1 again (F5) and starts with the
  view closed. The gate must (a) mark the view closed on reload, (b) send page-relative opening
  numbers, and (c) never render an answer the worker computed for an opening before the reload.
- **Reload that never finishes.** F2: `load_html` returns `Ok` even if the page never reaches
  `Finished`. Then `Loading` stays `Pending`, every `render*` is queued and never flushed, and
  no `ChromeLost` fires: the same dead strip this ADR removes. Decision: **guard it in the
  shell.** After each rebuild (`rebuild_chrome`) and the first load (`guard_first_load`) the shell arms a
  deadline; if the page has not reported `Finished` when it expires, the shell spends one rebuild
  and restarts the web process (`restart()`), or ends with `FAILURE` once the budget is spent.
  Decided in #625, extended in #646, #655 and #656:
  1. One recovery path, one budget: an expired deadline on a page that is not loaded is
     `Recovery::Hung` (`reload_wanted`, `crates/vigie-shell/src/main.rs`). `recover_chrome` spends
     one rebuild and calls `WryChrome::restart()`, not `reload()`, then starts a new deadline
     (`rebuild_chrome`). A lost web process (`ChromeLost`, `Recovery::Lost`) still calls `reload()`.
     Both go through `rebuild_chrome`, which starts the timer only after the rebuild succeeded.
  2. Tickets, not cancellation: each rebuild (`rebuild_chrome`) and the first load
     (`guard_first_load`) arms a new `ReloadTicket` that voids the earlier ones, so a crash before
     `Finished` spends one rebuild, not two, unless `ChromeReloadDue` is handled first (see known
     limits). `Finished` disarms through `chrome.is_loaded()`, read
     when the deadline arrives; the adapter has no new callback.
  3. A detached thread sleeps and posts `ShellEvent::ChromeReloadDue` through an
     `EventLoopProxy`, not `ControlFlow::WaitUntil`: in `tao-0.38.0`
     `src/platform_impl/linux/event_loop.rs` (l. 1119-1143, 1188) it is only compared with
     `Instant::now()` when the loop wakes up, the loop blocks in `gtk::main_iteration_do(true)`
     and arms no glib timer.
  4. The deadline is 10 s (`RELOAD_DEADLINE`). The first load is armed too (`guard_first_load`) with
     the same value, so it also bounds a cold first load. Measured in #677 (release, Xvfb, 10 runs):
     first load (fresh profile) median 606 ms, max 613 ms; reload after a crash (stale frame told from the new
     document) median 195 ms, max 338 ms. Both maxima are under 2 s, so the margin is at least 5× and the constant stays. See
     [vigie-shell-mesures.md](../knowledge/moteur/vigie-shell-mesures.md), section "interface load and reload time".
  5. If the timer thread cannot start, one stderr line is logged and the session goes on without
     the guard.
- Known limits, left as follow-ups: `is_loaded()` turns `true` after a failed reload too (WebKit emits `Finished` after `load-failed`), so it does not mean "the reload succeeded"; `rearm` adds one admission per `load_html` under the
  ADR-0006 §4 amendment (#686, #692: URI exactly `about:blank`); the count is cleared at the `Finished` that counts, so admissions
  left by a load that never reaches `decide-policy` do not outlive the loaded document (measured, #692: with a flag, `restart()` then `reload()` back to back left the view unloaded; with the counter, both that and `reload(); reload()` load, under WebKitGTK 2.54.3 via Xvfb); not verified: if a cancelled first load emitted `Started` + `Finished` after the second `load_html` but before its `decide-policy`, the reset would close the gate on the surviving load and `is_loaded()` would be wrong, so no `Hung`; the chrome `web-process-terminated` handler is not
  disconnected on drop (page views do it, ADR-0005 amendment 3; what WebKit emits on destroy is
  not verified).
- Known limit (PO decision, #656): if `ChromeReloadDue` is handled before a queued `ChromeLost` after a crash near the deadline, the first is `Hung` (`restart()`) and the second `Lost` (`reload()`): two rebuilds are spent. The user sees the interface rebuilt one extra time and the budget stays bounded: once spent, the session ends in `FAILURE`. Fixing it means making `ChromeLost` carry or check a ticket; not done for a rare race. It comes back as a story if a measurement or report shows it happens.
- Known limit, not verified: a hung web process may be killed by WebKit after the deadline already spent a rebuild; the resulting `ChromeLost` then spends a second one, since `ChromeLost` is never checked against a ticket. The double spend is closed for the `TerminatedByApi` case (`restart()`); a `Crashed` landing after the deadline still spends twice.
- Not verified (#646): whether WebKit emits `Finished` for a load cancelled by `load_html`, and in which order relative to the new `Started`; whether `web-process-terminated` fires synchronously inside `terminate_web_process`; whether the initial `Started` reaches the handler connected after `build_gtk` (the X11 scenarios "renders at startup" and "after a renderer crash" check it).

### 3. Simplification that falls out of it

Both handlers (`load-changed` `Finished` and `web-process-terminated`) are connected on the
WebKit view after `build_gtk`, like `engine.rs` does, and the `Finished` flush runs scripts with
`run_javascript` (F4). `WryChrome` holds its `WebView` directly: the `Rc<OnceCell<WebView>>`, the
`Weak` and the unreachable `"vue absente"` use of `ChromeError::Build` go away; the variant stays (used by `new()` and `reload()`).

## Consequences

- A crash of the interface process costs at most a blink, an unsent draft in the address
  field and an unsent draft in the "AI keys" view (`KeysGate::reloaded` closes it); tabs, pages and history are kept. A repeated crash ends the session cleanly instead
  of leaving a dead window.
- State that lives only in the page is lost or must be restored by hand on a rebuild. Today:
  the history query and whether the "AI keys" view is open. The AI panel epic inherits this:
  its state must be replayable from the core, or added to that list on purpose.
- Page views are unchanged (ADR-0005: no automatic reload).
- `evaluate_with_callback` stays public, as decided in PR #110; out of scope here.
