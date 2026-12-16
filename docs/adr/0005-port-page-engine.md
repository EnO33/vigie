# ADR-0005 — `PageEngine` port: shape, events and test strategy

- Status: proposed (accepted when merged by the board)
- Date: 2026-11-27
- Epic: #40. Prerequisites: ADR-0001 (hexagon), ADR-0002 (typed errors), ADR-0004 (wry 0.57.3 + tao 0.37.3).

## Context

ADR-0004 chose wry/WebKitGTK but left open the shape of the port, how engine events are reported,
and how to test an adapter that requires an X11 display. Epic #40 lists these
points "to be verified by the architect". Order from VISION.md: privacy > hostile web >
robustness > performance > replaceability.

## Facts verified at the source (2026-11-27)

Sources read in `/usr/local/cargo/registry/src/index.crates.io-1949cf8c6b5b557f/`.

| # | Fact | Proof |
|---|---|---|
| F1 | wry 0.57.3 (2026-11-18, MSRV 1.85, `Apache-2.0 OR MIT`) and tao 0.37.3 (2026-11-18, MSRV 1.85, `Apache-2.0`) are the latest eligible versions; 0.57.4/0.58.x and tao 0.38.0 are less than 7 days old. | `GET https://crates.io/api/v1/crates/{wry,tao}/versions` |
| F2 | wry 0.57.3 pins `webkit2gtk = "=2.0.2"` (feature `v2_38`), `gtk = "0.18"`, `gdkx11 = "0.18"`. Resolved: gtk 0.18.2, gdkx11 0.18.2, glib 0.18.5 (MIT). | `wry-0.57.3/Cargo.toml` l. 200-227; `Cargo.lock` of a throwaway project |
| F3 | The `web-process-terminated` signal is exposed: `WebViewExt::connect_web_process_terminated(Fn(&Self, WebProcessTerminationReason))`, feature `v2_20`, included in `v2_38`. Access goes through `WebViewExtUnix::webview() -> webkit2gtk::WebView`. Runtime behaviour **not tested**. | `webkit2gtk-2.0.2/src/auto/web_view.rs` l. 2850-2853; `Cargo.toml` l. 76, 112; `wry-0.57.3/src/lib.rs` l. 2430 |
| F4 | Without `with_url` or `with_html`, `build_as_child` loads nothing: the initial load only happens if one of the two is provided. The settings `set_enable_dns_prefetching(false)` and `set_enable_hyperlink_auditing(false)` can therefore be applied **before** the first `load_url`. Both are **deprecated** in the installed WebKitGTK 2.54.3 (DNS prefetch since 2.48, default `FALSE`; hyperlink auditing since 2.50, default `TRUE`: the #51 baseline therefore differs for both) with no documented replacement: their real effect is **not verified** (hyperlink auditing: no effect, see Amendment 2). | `wry-0.57.3/src/webkitgtk/mod.rs` l. 384-389; `webkit2gtk-2.0.2/src/auto/settings.rs` l. 1485, 1549; `/usr/share/gir-1.0/WebKit2-4.1.gir` l. 20588-20592, 20749-20753, 22282 |
| F5 | `with_incognito(true)` replaces any provided context with webkit2gtk's `WebContext::new_ephemeral()`. What is written to disk in incognito remains **not measured**. | `wry-0.57.3/src/webkitgtk/mod.rs` l. 259-261; `web_context.rs` l. 54-58 |
| F6 | Initialisation scripts go through `UserScript::new(…)` without an execution world: they run in the page's world (no `new_for_world` used). They can therefore be read and modified by the page. | `wry-0.57.3/src/webkitgtk/mod.rs` l. 828-841 |
| F7 | `NewWindowResponse` has three variants: `Allow`, `Create { webview }`, `Deny`. | `wry-0.57.3/src/lib.rs` l. 458-480 |
| F8 | Navigation available on `WebView`: `load_url`, `reload`, `go_back`, `go_forward` (l. 2216-2232). | `wry-0.57.3/src/lib.rs` |
| F9 | `tao::EventLoop::new()` panics without a display (`expect("Failed to initialize gtk backend!")`) and requires the main thread (`assert_is_main_thread`). `gtk::init()` calls `gtk_init_check` and returns `Err` instead of exiting; it panics if called from a second thread. `build_as_child` returns `X11DisplayNotFound` without a GDK display, but `unwrap`s the downcast to `X11Display`. | `tao-0.37.3/src/platform_impl/linux/event_loop.rs` l. 212-226; `gtk-0.18.2/src/rt.rs` l. 110-140; `wry-0.57.3/src/webkitgtk/mod.rs` l. 157-158 |
| F10 | `cargo deny --offline check` (cargo-deny 0.22.0, local advisory database `c5279d0` of 2026-11-27, the repository's `deny.toml`) on wry 0.57.3 + tao 0.37.3 + webkit2gtk 2.0.2 + gtk 0.18.2: `advisories ok, bans ok, licenses ok, sources ok`. Yet the database contains RUSTSEC-2024-0415 (gtk, "unmaintained") and RUSTSEC-2024-0429 (glib < 0.20, "unsound"); RUSTSEC-2024-0415 carries `withdrawn = "2026-08-14"` (`advisory-db-3157b0e258782691/crates/gtk/RUSTSEC-2024-0415.md`), which explains its absence; RUSTSEC-2024-0429 only targets `glib::VariantStrIter::*` (`[affected.functions]`). Why cargo-deny does not report 0429: **not verified**. | command run in a throwaway project |
| F11 | The gates run `cargo test --workspace` without a display, then every `tools/**/*_test.sh` (`git ls-files -- 'tools/*_test.sh'` finds `tools/spike-moteur/measure_test.sh`); the image contains `xvfb-run` and `strace`. The required line coverage (80 %) covers the whole workspace except `xtask`. | `factory/gates.sh` (`run_tool_tests`, steps `"tests"`, `"tools"` and `"coverage"` of `run_gates`); the `apt-get install` of `docker/agent.Dockerfile` that lists `xvfb xauth strace` |

## Decision

### 1. Synchronous, single-threaded port, commands only

In `vigie-app` (`ports::page_engine`), with no wry/tao/gtk type:

```rust
pub trait PageEngine {
    fn create_view(&mut self, tab: TabId) -> Result<(), PageEngineError>;
    fn load(&mut self, tab: TabId, url: &WebUrl) -> Result<(), PageEngineError>;
    fn history(&mut self, tab: TabId, step: HistoryStep) -> Result<(), PageEngineError>;
    fn reload(&mut self, tab: TabId) -> Result<(), PageEngineError>;
    fn close_view(&mut self, tab: TabId) -> Result<(), PageEngineError>;
}
pub enum HistoryStep { Back, Forward }
```

Every call happens on the main thread (GTK requires it, F9). No async, no channel in `vigie-app`.
`create_view` is separate from `load`: an empty view must exist to apply the settings before the
first load (F4) and to measure startup without a URL.

### 2. Events pushed to a sink, relayed by the shell's loop

At construction, the adapter receives a sink `Rc<dyn Fn(PageEvent)>` (one clone per callback:
wry/GTK callbacks are `Fn`/`FnMut + 'static` without `Send`, `wry-0.57.3/src/lib.rs` l. 1309-1450, `with_download_started_handler` l. 1364 is `FnMut`). The callbacks
translate each signal into `PageEvent { tab: TabId, kind: PageEventKind }`:
`LoadStarted`, `LoadFinished`, `TitleChanged(PageTitle)`, `UrlChanged(WebUrl)`, `UrlCleared`, `RendererLost`,
`NewWindowRequested(Option<WebUrl>)`, `ViewClosed`. An event whose `TabId` is unknown (view already closed) is ignored. There is no `LoadFailed` in this epic: a TLS error looks like a `LoadFinished`. The shell wires this sink to tao's `EventLoopProxy::send_event`
(`Result<(), EventLoopClosed>`, `tao-0.37.3/src/event_loop.rs` l. 382: a failure means the
loop is closed; the event is dropped and logged, without a panic), and it is the event loop that calls the use case. This way no use case
runs **inside** a GTK callback, which prevents a command to the engine from re-entering an engine callback.

Alternative rejected: an `mpsc` polled by the use case. It requires an extra wake-up of the loop
and simplifies nothing. Another alternative rejected: a port that returns events
(`poll_events`). It forces the adapter to store events and hides their order.

### 3. Source of load events

`with_on_page_load_handler` is **forbidden**: it does `webview.uri().unwrap()` in a GTK callback
(`wry-0.57.3/src/webkitgtk/mod.rs` l. 491, 494); a panic across the FFI aborts the process.
All signals are `connect_*` set directly on `WebViewExtUnix::webview()` (main
frame only); the wry builder is used for settings, with three named exceptions: `with_navigation_handler` (decision 4), `with_download_started_handler` and `with_new_window_req_handler` (decision 5), for lack of a simpler equivalent signal; #49 evaluates replacing them with `connect_decide_policy`/`connect_create`. `LoadStarted` and `LoadFinished` come
from `connect_load_changed` (`webkit2gtk-2.0.2/src/auto/web_view.rs` l. 2287), `TitleChanged` from
`connect_title_notify` (l. 3206).

`UrlChanged` is emitted on `LoadEvent::Committed`, by reading `webview.uri()` (`None` handled, no event).
`webkit_web_view_get_uri` returns the *active* URI: during a navigation that is starting, it is the
requested URI, not the committed URI (GIR `WebKit2-4.1.gir`, docs of `get_uri`). Emitting on `uri` notify
would display the address of a blocked or failed target while the old content stays on screen
(address spoofing). `connect_uri_notify` is only allowed after a commit, for the same page
(`pushState`): its behaviour is **not verified**.

### 4. A page URL that is not a `WebUrl` clears the tab address

`UrlChanged` only carries a `WebUrl` (`http`/`https`). The adapter's navigation handler
(`with_navigation_handler`, which also sees subframes, `webkitgtk/mod.rs` l. 563-566, so
`about:srcdoc`, `data:` and `blob:` are refused there too: to be decided in the story) refuses any other
scheme, except `about:blank`, which produces no `UrlChanged`: its main-frame commit produces
`UrlCleared` and the tab becomes blank again (no address, no title, no history write; #292). A `uri`
notification with a non-web URI still emits nothing: only the commit counts.
A page's title is hostile data: cleaning (control characters removed, length
bounded) lives **only** in the domain's `PageTitle` newtype; the adapter only calls
`PageTitle::parse`.

`PageTitle::parse` removes every `Default_Ignorable_Code_Point` (UCD 18.0.0, a private table in
the domain, no dependency), plus `U+FFF9..=U+FFFB` and the `Cc` controls: these points hide
text from the user while a model still reads it (prompt injection, VISION.md principle 2).
Four points are kept in context only: `U+FE0E`/`U+FE0F` right after a visible character, and
`U+200C`/`U+200D` between a visible character (or a kept selector) and a following visible
character, never repeated. Residual risk: `Pay\u{200D}Pal` displays as "PayPal". Stacked
diacritics are visible, bounded by `MAX_CHARS` and clipped by the UI: not handled. Parsing is a
single lazy pass that stops at `MAX_CHARS` output characters.

### 5. Rules for building a page view (adapter `vigie-adapter-wry`)

A **single** view-building function in the adapter sets each setting explicitly,
and a unit test checks a configuration struct of the adapter (`WebViewBuilder.attrs` is private,
`lib.rs` l. 903, with no getter): the translation of that struct into the builder stays untested:

- `with_incognito(true)` (decision 1 of the PO in #40, F5);
- `with_devtools(false)` **explicitly**: wry's default is `true` in debug builds
  (`wry-0.57.3/src/lib.rs` l. 872-875), which enables `set_enable_developer_extras(true)`
  (`webkitgtk/mod.rs` l. 458) in `cargo test`, under Xvfb and in dev builds;
- `with_download_started_handler(|_, _| false)`: wry's default accepts everything
  (`lib.rs` l. 868, `webkitgtk/mod.rs` l. 681-686). The refusal is silent in this epic; a
  refused-download event will come back with the dedicated epic. Test in #49. This refusal comes late
  (`decide-destination`, after the request is sent, `web_context.rs` l. 318-356; without a URI the
  handler is not called and wry returns `true`, l. 319, 362: effect not verified); #49 evaluates a
  `connect_decide_policy` of type `Response` on `webview()` that ignores the response;
- never `with_ipc_handler`, `with_custom_protocol`, `with_initialization_script*` (F6: an initialisation
  script is readable by the page), `with_on_page_load_handler` (decision 3);
- building **without a URL**, then DNS prefetch and hyperlink auditing disabled through
  `WebViewExtUnix::webview()`, then `load_url` (F4). These two settings are deprecated: their effect on
  2.54.3 is to be measured (does an `<a ping>` go out?) in #51;
- `with_new_window_req_handler` always returns `NewWindowResponse::Deny` and emits
  `NewWindowRequested` (F7; `Allow` contains 5 `unwrap`, ADR-0004). It is not always called:
  wry exits through `?` when the request has no URI (`webkitgtk/mod.rs` l. 504-507), so no
  event in that case; the story's tests cover it;
- `connect_web_process_terminated` emits `RendererLost` for `Crashed` and `ExceededMemoryLimit`; `TerminatedByApi` (`webkit2gtk-2.0.2/src/auto/enums.rs` l. 4365) is requested by the application and emits nothing: to be confirmed in the story (F3); no automatic reload
  (no crash loop), the use case exposes `reload` (which is not a history step);
- `window.close()`: wry always sets `connect_close(|webview| unsafe { webview.destroy() })`
  (`webkitgtk/mod.rs` l. 478 in wry 0.58.2), with no option. A hostile page would destroy the view without an event and the app
  would believe the tab is alive. The adapter therefore hooks `destroy` on
  `webview()` (`watch_destroy` in `engine.rs`). It adds no `connect_close` handler (not verified:
  the assumption is that wry's own `connect_close` already destroys the view, so ours would add nothing).
  The handler sets `alive = false` and emits `ViewClosed`; it never touches `views`. `live_views()`
  drops the dead view at the next engine call; any later command on that `TabId`
  returns a typed `PageEngineError` (`UnknownView`), never a panic. The real effect (order of the
  wry/adapter handlers, actual destruction) is **not verified**. `Drop for InnerWebView`
  calls `destroy()` synchronously (`webkitgtk/mod.rs` l. 101-105): `close_view` drops the
  view, and `Drop for View` sets `host_closing` first, so a host close (`close_view`) emits no
  `ViewClosed`.

Adapter dependencies, pinned exactly to freeze the direct versions (wry pins `webkit2gtk =2.0.2`, `webkit2gtk-sys =2.0.2` and `javascriptcore-rs =1.1.2`, `wry-0.57.3/Cargo.toml` l. 208-209, 225-226; `gtk` and `gdkx11` are at `"0.18"`, F2). Pinning does **not** avoid wry/gtk's transitive duplicates (see Consequences, Lints):
`wry = "=0.57.3"`, `webkit2gtk = { version = "=2.0.2", features = ["v2_38"] }`, `gtk = "=0.18.2"`,
`gdkx11 = "=0.18.2"`. The adapter is generic over `wry::raw_window_handle::HasWindowHandle`
(re-exported, `wry-0.57.3/src/lib.rs` l. 373): `tao = "=0.37.3"` is a dependency of `vigie-shell` only.

### 6. Checking the environment before tao and wry

The adapter exposes `X11Environment::check() -> Result<X11Environment, EnvironmentError>`:
`gdk::set_allowed_backends("x11")` (`gdk-0.18.2/src/auto/functions.rs` l. 355) **before** `gtk::init()`,
otherwise a Wayland session with XWayland (WSLg) picks Wayland and the check fails; the backend choice
at runtime is **not verified**. Then `gtk::init()` (returns `Err` without a display) and a check that `gdk::Display::default()` is a
`gdkx11::X11Display`. The shell calls it **before** `EventLoop::new()` (which panics, F9); it
returns a failure `ExitCode` with a message, without a panic. `X11Environment` is the only token
that allows building a `WryPageEngine`: the check cannot be forgotten.

### 7. Tests: pure logic without a display, GTK integration under Xvfb

- Every decision (allowed schemes, translation of callbacks into `PageEvent`, answer to new
  windows, title cleaning) is a pure function of the adapter, tested by `cargo test` without a
  display. The wry/GTK glue stays thin to keep the 80 % coverage (F11).
- **Mutation.** The gates run `cargo mutants --in-diff … --workspace` (`run_mutants_on_diff` in
  `factory/gates.sh`). When this was written it ran without a display; the board then chose to run
  it under `xvfb-run` with `VIGIE_REQUIRE_X11=1` (#52; PR #63 for `xvfb-run`, PR #72 for `VIGIE_REQUIRE_X11=1`, motivated by PR #67), and `run_mutants_on_diff` now falls back to
  a run without a display, with a warning, only when `xvfb-run` is missing. Historical reasoning,
  for a run without a display: a mutant in the GTK glue (e.g. body of the view-building function → `()`)
  is killed by no test without `DISPLAY` → `MISSED`, red gates (reproduced: throwaway crate, one
  untested function, cargo-mutants 27.1.0 → `1 missed`, `exit=2`). There is no `.cargo/mutants.toml`
  and `.cargo/` is protected. The strategy was a `type:chore` `area:factory` issue for the board to exclude the adapter's
  glue from mutation or run this step under `xvfb-run`; the board chose `xvfb-run` in #52. The alternative
  `#[mutants::skip]` would have required adding the `mutants` crate (allowlist, `check-versions`) and was not
  chosen. The adapter's stories were blocked by #52, since resolved (historical).
- Tests that require GTK have no `HasWindowHandle` parent: gtk 0.18.2 does not implement it,
  `WindowHandle::borrow_raw` is `unsafe` (raw-window-handle 0.6.2 `borrowed.rs` l. 247) and
  `unsafe_code = "forbid"`. The story chooses `tao` as a dev-dependency of the adapter or
  `WebViewBuilderExtUnix::build_gtk` (`wry-0.57.3/src/lib.rs` l. 2041) on a `gtk::Window`.
- Tests that require GTK (x11 backend forced before any scenario) live in **one** target `tests/x11.rs` with `harness = false` (hence without `cfg(test)`; the `clippy.toml` tolerances probably do not apply to the `main`, not verified: it returns an `ExitCode`, without `unwrap`): a
  single `main`, scenarios in sequence on the main thread (F9 forbids `gtk::init` from the
  harness threads). The full scenarios only run if `VIGIE_REQUIRE_X11=1` (otherwise `cargo test`,
  coverage and mutation would vary with an inherited `DISPLAY`, e.g. WSLg); without this variable, the
  target only checks the "no display → `EnvironmentError`" path; with the variable and without
  a display, it fails.
- `tools/engine/x11_test.sh` runs `VIGIE_REQUIRE_X11=1 xvfb-run -a cargo test --locked --all-features -p vigie-adapter-wry --test x11`.
  Its name puts it in the "tools" step of the gates (F11): no protected file to modify **for the tests**; mutation, however, needed the board issue #52 (historical, resolved: see the Mutation item).
- The network measurement (60 s, `strace -f`) stays a versioned script run by hand
  (`tools/engine/`, through `tools/spike-moteur/measure.sh network`): 60 s per pass and access to the real
  web are not suited to the gates.

## Consequences

- `vigie-app` depends on `vigie-domain` (allowed, ADR-0001); the dependency allowlist does not change.
- **Lints.** `[workspace.lints.clippy]` sets `multiple_crate_versions = "warn"`, inherited by every
  crate, with `clippy ... -- -D warnings` (`step "lints"` of `run_gates` in `factory/gates.sh`):
  wry/gtk's transitive duplicates (reviewer's list: bitflags, syn, thiserror, proc-macro-crate,
  toml_edit, toml_datetime, winnow, jni-sys, windows-sys; 10 errors, not replayed by the author)
  turned the `lints` gate red when the adapter arrived. Historical: this needed board issue #53
  and blocked the adapter's stories (with #52); both are closed. The current state is
  `allowed-duplicate-crates` in `clippy.toml`, added in PR #63.
- The domain gains `PageTitle`, and a tab can be empty (`Tab::url() -> Option<&WebUrl>`).
- `cargo deny` passes today (F10); if an update of the advisory database reports
  RUSTSEC-2024-0429, lifting it goes through the board (`deny.toml` is protected).
- Incognito per view = one `WebContext::new_ephemeral()` per tab (`webkitgtk/mod.rs` l. 259-261):
  cookies not shared between tabs, and a memory cost per view.
- The port does not show, hide or resize a view: enough for this epic, to be completed with
  the tabs epic.
- Not verified, to be established by the stories: real effect of `web-process-terminated` after `kill -9`,
  disk writes in incognito, iframe coverage by the navigation handler, traffic
  of a real page, effect of the deprecated settings (F4; hyperlink auditing settled in Amendment 2), `pushState` (decision 3), GDK backend choice, destruction by
  `window.close()` (decision 5), reachability of an `EventLoop::new` panic after `check()`
  (`app.register(cancellable)?` → `expect`, `tao-0.37.3/src/platform_impl/linux/event_loop.rs` l. 219-231).
- Windows/macOS/Wayland remain out of scope (#40): `vigie-adapter-wry` only compiles on
  Linux in this epic.

## Amendment 1 (2026-12-04): UI stack moved to wry 0.58 / tao 0.38 / gtk 0.19 / webkit2gtk 3 (#306)

The pins named in this ADR (F1, F2: wry 0.57.3, later 0.57.4 via #276, tao 0.37.3, gtk/gdkx11 0.18.2, webkit2gtk 2.0.2)
are dated facts and stay as written. They are now:

| crate | pin |
|---|---|
| wry | `=0.58.2` |
| tao | `=0.38.0` |
| gtk, gdkx11 | `=0.19.0` |
| webkit2gtk | `=3.0.0` (feature `v2_38`) |

Facts, read in the crate sources (architect decision on #306):

- wry 0.58.2 needs gtk/gdkx11 0.19, webkit2gtk 3, webkit2gtk-sys 3, javascriptcore-rs 2, soup3 0.9
  (`wry-0.58.2/Cargo.toml` l. 200-227); tao 0.38.0 needs gtk 0.19 (`tao-0.38.0/Cargo.toml` l. 275-276).
- `webkit2gtk 3.0.0` depends on `webkit2gtk-sys = "3.0.0"` (caret): `Cargo.lock` holds webkit2gtk-sys
  and javascriptcore-rs(-sys) at 3.0.0 / 2.0.0 by hand, because 3.1.0 / 2.1.0 (2026-12-02) are
  younger than 7 days. A later tech watch moves them.
- `UserContentManagerExt::add_filter` is still ignored in webkit2gtk 3.0.0 and 3.1.0: `<a ping>`
  blocking (#79 §3) is unchanged.
- ADR-0011 needs no amendment: our `gtk::Layout` is neither a `gtk::Box` nor a `gtk::Fixed`, so
  the wry 0.58 changes to those paths do not apply.
- No ADR-0004 measurement was replayed. Regression coverage after the upgrade: `x11_test.sh` and
  `wm_focus_scenario_test.sh` (behaviour), and `net_attribution_test.sh` (parser only, on fixed
  strace lines). Startup, RSS and real-page traffic on wry 0.58.2 are not re-measured (ADR-0004
  next stories).
- wry 0.58.2 `set_visible(true)` calls `queue_resize()` itself (`wry-0.58.2/src/webkitgtk/mod.rs`
  l. 1052-1055). #581 removed the `queue_resize()` from `ViewHost::place`
  (`crates/vigie-adapter-wry/src/view_host.rs`) and relies on this. Check it again on each wry
  upgrade.
- Code change: glib 0.22 no longer re-exports `ObjectExt` at the root of `glib`; the `use` at the top of `engine.rs`
  imports it from `gtk::glib::prelude`.
- Since #581 the engine reaches its views only through `live_views()` (`engine.rs`), which
  prunes destroyed views; `host_closing` (field of `View`) stays.
- `Cargo.lock` holds `system-deps` at 7.0.8 and 9.0.1. 7.0.8 comes from `soup3-sys`, a `webkit2gtk` 3 dependency
  (direct and through wry 0.58; `cargo tree -i system-deps@7.0.8`; re-check it on upgrade): ignore the `cargo deny`
  duplicate warning.

## Amendment 2 (2026-12-04): `<a ping>` goes out, limit accepted by the board (#79)

F4 and decision 5 left the effect of the two deprecated settings "not verified" and handed the
measurement to #51. It was measured in #49 (PR #77). F4 and decision 5 are dated facts; this
amendment supersedes their "not verified" for hyperlink auditing.

Facts:

- The installed WebKitGTK is 2.54.3 (`pkg-config --modversion webkit2gtk-4.1`, 2026-12-04). Both
  setters are `WEBKIT_DEPRECATED` (`/usr/include/webkitgtk-4.1/webkit/WebKitSettings.h` l. 158-163
  for hyperlink auditing, l. 277-282 for DNS prefetch). WebKitGTK logs "deprecated and does nothing"
  at runtime (#79).
- **Hyperlink auditing: no effect.** With `set_enable_hyperlink_auditing(false)` applied before the
  first load (`crates/vigie-adapter-wry/src/engine.rs`, `fn build_view`), a click on
  `<a ping="/pinged">` still
  sends `POST /pinged` to the address the page chose, with the `Ping-From` and `Ping-To` headers. The
  `x11` target asserts that the ping **is** received (`fn hardening` in
  `crates/vigie-adapter-wry/tests/x11.rs`), so a WebKitGTK change that stops it turns the test red.
- The click in that test is a scripted `element.click()`, not a user gesture: a page script can
  fire a ping too, and the x11 fixture pings without any user click. Whether WebKit also sends the
  ping for a real user gesture is not what that test shows.
- **The getters prove nothing.** A deprecated getter returning `FALSE` says nothing about what the
  engine does. No test or measurement may use `get_enable_hyperlink_auditing` or
  `get_enable_dns_prefetching` as proof.
- **DNS prefetch: not verified.** No current measurement can see it. A prefetch is only a DNS query
  to the loopback resolver (`127.0.0.11:53`), and `tools/engine/net_attribution.py` drops loopback
  destinations (l. 77-78) and lists only `connect`/`send*` destinations; DNS answers only name IPs
  (l. 64-71). A working prefetch leaves no trace in its output, so
  `docs/knowledge/moteur/vigie-shell-mesures.md` §3 staying green says nothing about it. A
  measurement that could see it would compare the DNS query names in the trace with the hosts
  actually fetched.
- **No safe way to block the ping.** `UserContentManagerExt::add_filter` is still commented out as
  `/*Ignored*/` in webkit2gtk 3.0.0 (`webkit2gtk-3.0.0/src/auto/user_content_manager.rs` l. 50-53).
  Amendment 1 (l. 229) says the same for 3.1.0. Calling the C function directly would need `unsafe`, which is
  forbidden (`unsafe_code = "forbid"`, RUST_STRICT).

Decision (board, 2026-11-30, recorded in #79). The board's premise in #79, "ping only on user
click", is corrected by the facts above (script can fire a ping). The decision still holds, for
this reason:

1. **The ping leak is an accepted known limit.** Vigie never disables JavaScript (no
   `set_enable_javascript` call in `crates/`, checked 2026-12-04). A page script can therefore already
   send the same request with `navigator.sendBeacon` or `fetch`, click or no click. `<a ping>` opens no
   new tracking path. The adapter keeps calling `set_enable_hyperlink_auditing(false)`, which is
   harmless and becomes effective again if a future WebKitGTK restores it. The `x11` assertion stays
   "ping received" until a story inverts it.
2. **How the network measurements classify a ping.** A ping is traffic **initiated by the page**.
   It is tied to the page that holds the `<a ping>` and to the click (user or script) that fired it.
   It is **not** an unsolicited connection and does not make the "zero unsolicited connection"
   criterion red:
   - the "no URL" measurement has no page and no click, so it can see no ping. A connection there
     stays a `prio:p0` bug;
   - a real-page measurement that includes a click lists the ping destination like any other
     resource of the page. `net_attribution.py` names a ping host only when it resolved through
     DNS; a ping to an IP literal shows as `NON-RATTACHEE`, so check the trace by hand against the
     `ping` attributes of the page. No `real` scenario clicks today (`measure-scenarios.sh real` only
     loads the page), so a click scenario has to be added first. The result names the page and the
     click. A ping destination is not a reason to open a `type:bug`
     issue;
   - a destination that neither the page, nor its resources, nor a ping from that page explains
     still counts as unattributed, and a `type:bug` issue is opened.
3. **Re-check at every webkit2gtk upgrade** (tech watch / dependency upgrade story): does
   `add_filter`, or another API usable without `unsafe`, now let the adapter block the ping? If yes,
   open a story that blocks it and inverts the `x11` assertion. Does WebKitGTK restore the effect of
   `set_enable_hyperlink_auditing`? If yes, the `x11` test turns red. A red test can also mean
   WebKit ignores pings from scripted clicks, so the story that inverts the assertion first checks
   with a real gesture.

Consequences: the "not verified" item "effect of the deprecated settings (F4)" in Consequences is
settled for hyperlink auditing (no effect, accepted). DNS prefetch stays not verified. No user-side
mitigation exists short of not visiting the page. A known-limits page for users is out of scope
here.

## Amendment 3 (2026-12-09): termination reasons and handlers during `destroy` (#78)

Decision 5 says `TerminatedByApi` "emits nothing: to be confirmed in the story". The code emits
`RendererLost` for every reason (`crates/vigie-adapter-wry/src/engine.rs`, the `connect_web_process_terminated` closure). #78 also asks
whether the other handlers must be disconnected before the view is destroyed.

Facts (checked 2026-12-09):

- `TerminatedByApi` is only produced by `webkit_web_view_terminate_web_process`
  (`webkit2gtk-3.0.0/src/auto/web_view.rs` l. 2051-2054). Nothing calls it: `grep -rn
  terminate_web_process` finds no match in `crates/`, `tools/` or `wry-0.58.2/src`.
- `View::drop` disconnects `web-process-terminated` before the view is destroyed
  (`impl Drop for View` in `engine.rs`). `load-changed`, `notify::uri`, `notify::is-loading`, `notify::title`
  and the new-window handler stay connected while `destroy()` runs.
- The shell's page sink only queues an event on the tao event loop. The closure the engine
  receives is the `Rc` closure in `crates/vigie-shell/src/main.rs` that calls `forward` with
  `|e| page_proxy.send_event(e)`. When the send fails, `forward` calls `report` synchronously;
  `report` only writes a line to stderr. No handler runs `Browser` code synchronously.
- No handler touches `views`. The closures only borrow their own `RefCell<UrlTracker>`, and
  `View::drop` holds no borrow on it.
- `Browser::on_page_event` ignores any event for a tab it does not know (its `require` guard,
  in `crates/vigie-app/src/browse.rs`). `TabId` comes from a counter that is never reused
  (`checked_add` in `TabStrip::push`, `crates/vigie-domain/src/tab.rs`).
- What WebKit actually emits during `destroy()` is **not verified**.

Decision:

1. **Every termination reason emits `RendererLost`, `TerminatedByApi` included.** This replaces the
   `TerminatedByApi` sentence of decision 5. The reason is unreachable today, so the uniform mapping
   costs nothing. It is also the safe default: a view whose web process is gone and that emits
   nothing is a silent dead tab, the same failure mode decision 5 rules out for `window.close()`.
   ADR-0012 (PR #567) maps the interface view the same way. If Vigie ever calls
   `terminate_web_process` (memory policy, for example), that story revisits this point in an ADR.
2. **The other handlers stay connected during `destroy()`.** Disconnecting them adds code and
   state for no gain. An event emitted during a host close (`close_view`) reaches `Browser` after
   the tab is removed and is ignored. An event emitted during a page close (`window.close()`)
   is applied before or after `ViewClosed`: before, it updates a tab about to be removed; after,
   it is ignored. On that path the handlers are already gone when the engine next runs, so
   they cannot be disconnected anyway (`View::alive` in `engine.rs`). The invariant to keep:
   **no page-view handler touches `views` or calls `Browser` synchronously.** A story that breaks it
   (a synchronous sink, a handler that edits `views`) must disconnect every handler in
   `View::drop` first.
3. **The `/iso` `postMessage` effect is not observed, by design.** That fixture checks that the page
   sees neither `window.ipc` nor `window.webkit.messageHandlers` (its title). A same-window
   `postMessage` reaches nothing in the host; no story is opened.

Consequences: the uniform mapping is now the documented behaviour, no code change. The French comment
"La raison … n'est pas remontée" (`engine.rs`) can be updated by the next story that touches
that file. The `x11.rs` comment "la valeur attendue relève de l'architecte (#49, critère 3)" was
removed by #826.
