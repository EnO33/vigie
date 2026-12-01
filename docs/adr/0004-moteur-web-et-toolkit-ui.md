# ADR-0004 — Web engine and interface toolkit

- Status: proposed (accepted when merged by the board)
- Date: 2026-11-27

## Context

Vigie is a browser: it needs an embeddable web engine and a way to draw the interface
(tabs, address bar, AI panel) next to the pages. Order from VISION.md: privacy >
hostile web > robustness > performance > replaceability.

Decision rule of epic #11 (PO arbitration): **any option that does not prove 0 requests not
initiated by the user (captures #17/#18) is eliminated**, whatever its performance.

Sources: three measured annexes in `docs/knowledge/spike-moteur/` (`wry-webkitgtk.md` #17,
`cef.md` #18, `ui.md` #19) and the source readings of #14/#15 in `docs/knowledge/LOG.md`.
The figures below are copied from these annexes; each annex gives its command.

## Options compared

| Option | Engine | Status |
|---|---|---|
| **wry 0.57.3 + tao 0.37.3** | WebKitGTK (Linux), WebView2 (Windows), WKWebView (macOS) | **chosen** |
| CEF 156 (crate `cef` 156.7.0) | Embedded Chromium 156.0.8078.100 | **eliminated** (privacy rule) |

Interface toolkit, on wry (#15, #19): **(A)** chrome in a webview (a dedicated wry view) or **(B)**
native UI with eframe 0.37.0 (egui). iced: eligible but no release of the `iced` crate for 354 days;
Slint: eliminated for its licence (`LOG.md`, recommendation of #15).

## Measurements

Factory container, identical for the three spikes: Debian 13 (trixie), `Linux 6.6.87.2-microsoft-standard-WSL2
x86_64`, Intel Core i9-9900K (recorded in `wry-webkitgtk.md` only; `cef.md` and `ui.md` say "16 CPU"), 16 CPUs, 16,332,988 kB, `rustc 1.100.0`, Xvfb 1280×800×24 without a window manager, X11 only.
Tool: `tools/spike-moteur/measure.sh` (#16). Measurements taken on 2026-11-27.

| | wry 0.57.3 / WebKitGTK 2.54.3 | CEF 156.0.31 |
|---|---|---|
| Prototype SHA | `b09111ba1126add30fc92e79842ecae8c57d9414` (branch `spike/moteur-wry`) | `5c7fd0ce81d75dbc3bf6eb81f54ceb4085896c4f` (`spike/moteur-cef`); startup/memory/A captures measured with the binary of `1325dd1`, identical |
| Startup, 1 tab (median) | 297 ms (**local uncommitted** variant of `b09111b`, without the GTK pump; 310 ms for `b09111b` itself) — `measure.sh startup --runs 10 -- ./target/release/spike-wry --tabs 1` | 161-269 ms depending on the session (series 174/175/175 ms) — `measure.sh startup --runs 10 --timeout 60 -- spike/cef/run.sh --tabs 1` |
| RSS, 1 tab | 652 MB (2 views) — `measure.sh memory --settle 5 -- … --tabs 1` | 779 MiB — same with `run.sh --tabs 1` ("MB" and "MiB": same unit, same `measure.sh`) |
| RSS, 10 tabs | 2599 MB (11 views: panel + 10) | 1752 MiB |
| Network, local page, 60 s (`strace -f`) | **`network_calls=0`**, two captures (with and without the #14 settings) | **26-27 calls**, 8 destinations; 17-18 calls, 6 destinations with nine switches (decrease observed, attribution not established) |
| `cargo deny` (`bans licenses sources`) | ok (cargo-deny 0.22.0) | conflicts with `deny.toml` (established by the architect on 2026-11-26, not rerun; see below) |

Careful readings: the CEF startup variance between sessions (161-269 ms) is of the same order as
the gap with wry; RSS adds up shared pages (no PSS); RSS compares 2 wry views (panel + tab)
with 1 CEF view plus a native panel; CEF was measured **without a sandbox** (`--no-sandbox`,
"No usable sandbox" in the container): its figures only hold for that mode. None of these measurements uses
a real web page (trivial local pages). No conclusion of this ADR depends on these memory gaps. The memory cost per view
is discussed in "Capabilities" and "Known limits".

### Requests observed, per option

**wry / WebKitGTK: none.** 0 `AF_INET`/`AF_INET6` connections in both captures (`wry-webkitgtk.md`
criterion 1). There is therefore nothing to suppress: the second capture (with `with_incognito(true)`,
`set_enable_dns_prefetching(false)`, `set_enable_hyperlink_auditing(false)`) also gives 0, but these
settings have **no measurable effect** on a local page (`with_incognito` is a builder option;
the two `webview()` settings are applied after the first load, `wry-webkitgtk.md` l. 24). `strace -f` does see the whole tree (`WebKitNetworkProcess`, `WebKitWebProcess`, 12 `connect`, all `AF_UNIX`).
Limits: no `tcpdump`, a `send()` on an already connected socket is not traced, local page only.

**CEF: 8 destinations without switches** (capture A1, 26 calls):
`127.0.0.11:53` (the container's DNS), `142.251.156.119:443`, `142.251.209.110:443`, `142.251.39.174:80`,
`192.178.204.139:443`, `213.44.21.206:443`, `34.104.35.123:80`, `[2001:4860:4860::8888]:443`.
A2: 27 calls, same destinations (`192.178.204.113` instead of `.139`). **With** the nine switches
`disable-background-networking`, `disable-component-update`, `disable-sync`, `no-pings`, `disable-domain-reliability`,
`disable-breakpad`, `metrics-recording-only`, `disable-default-apps`, `no-first-run` (B1: 17 calls, B2: 18): 6 destinations,
`192.178.204.x:443` and `213.44.21.206:443` disappear; `127.0.0.11:53`, `142.251.156.119:443`, `142.251.209.110:443`,
`142.251.39.174:80`, `34.104.35.123:80` and `[2001:4860:4860::8888]:443` remain. This decrease is **observed**;
its attribution to the switches is **not established** (`cef.md`). **The traffic is not suppressed.**
Gaps recorded as they are in `cef.md`, not reconstructed: domain names not recorded,
exact SHA and command of B1/B2 not recorded, application of the switches not verified, process
behind the connections not proven.

## Decision

### 1. Engine: wry + tao (WebKitGTK / WebView2 / WKWebView). CEF is eliminated.

CEF 156 does not establish "zero requests not initiated by the user": it issues 26-27 network calls at startup on a
`data:` page, and the decrease observed with the nine switches tried (17-18 calls) leaves traffic, and its attribution to the switches is not established (`cef.md`, "For the ADR (#20)").
Under the epic's rule, it is **eliminated** with no other criterion. No "to be proven later" story
is opened to save it. Secondary, non-decisive factors: it conflicts with `deny.toml`
(see "Consequences") and weighs 333 MB of archive (1.5 GB extracted) downloaded by `build.rs` without an offline integrity check.

wry 0.57.3 is the **latest eligible version** (≥ 7 days) as of 2026-11-27: verified against the crates.io API that day
(`curl https://crates.io/api/v1/crates/wry`): 0.57.3 published on 2026-11-18; 0.57.4 and 0.58.0 (2026-11-25) and
0.58.2 (2026-11-26; 0.58.1 yanked) are too recent. tao 0.37.3 (2026-11-18); 0.38.0 (2026-11-24) too recent.
`cargo info wry` reports 0.58.2. wry 0.57.4 and 0.58.0 become eligible on 2026-12-02, 0.58.2 on 2026-12-03, tao 0.38.0 on 2026-12-01: the measurements in this document hold
for 0.57.3 only; they do not carry over to these versions without being replayed.

### 2. Interface: (A) chrome in a webview.

A 300 px wry view, with `with_ipc_handler`, hosts the interface; each tab is a wry view **without** an IPC handler.

- Isolation proven (`ui.md` criterion 2): `typeof window.ipc` is `undefined` in the page, `postMessage` throws
  `TypeError`, no message from the page reaches the host (positive control: the panel's message does reach it).
  Cause read in the source (`wry-0.57.3/src/webkitgtk/mod.rs` l. 314-316, 351-352, 757). Proven under WebKitGTK. WebView2 (reading from #14, `LOG.md` Q5, not measured): `window.ipc` is only set in `attach_ipc_handler` (`wry-0.57.3/src/webview2/mod.rs` l. 514-517, 993); wry never sets `IsWebMessageEnabled` (`grep -rn IsWebMessageEnabled src/` → 0) and the exposure of `window.chrome.webview` without a handler **is not verified**. WKWebView: not read.
- Same technical base as the engine: tao already pumps GTK (`tao-0.37.3/src/platform_impl/linux/event_loop.rs`
  l. 226 and 1184); no extra X11 library. Startup 291 ms (285-298) versus 444 ms (433-448) for (B). UI figures: prototype `cd850ea09b37bfdda4f9a8fc615997ac1c41a027` (branch `spike/ui`), eframe 0.37.0, commands from `ui.md` (`measure.sh startup --runs 10` and `memory --settle 5`, `--tabs 1`).
- (B) eframe saves ≈ 220 MB (one view fewer: 451 versus 674 MB with 1 tab, `ui.md`) but starts ≈ 150 ms later (share of the `DELAY` not isolated),
  requires `libxkbcommon-x11.so.0` and `libxcb-xkb.so.1`, missing from the image, crashes with `GLXBadWindow` if the views are created
  during the first `ui()` (cause not established), imposes winit instead of tao and a manual GTK pump. Its only measured virtue,
  memory, comes after robustness and privacy in the order of VISION.md. (B) remains feasible; the decision reopens if
  memory becomes blocking (see "Known limits": the cost of ≈ +216 MB per wry view is an upper bound, to be measured again).

## Capabilities for the future `PageEngine` port

Lines of `wry-0.57.3/src/lib.rs` (`LOG.md`, Q6):

- **Navigation**: `load_url`; decision through `with_navigation_handler(Fn(String) -> bool)` l. 1309 (WebKitGTK: `NavigationAction` decisions
  only; WebView2: `NavigationStarting` only, `FrameNavigationStarting` not wired; iframe coverage **not verified**).
- **Title/URL events**: `with_document_title_changed_handler` l. 1426, `with_on_page_load_handler(PageLoadEvent, String)` l. 1448.
- **Several views per window**: `build_as_child` l. 1573, `with_bounds`/`set_bounds`. Measured: panel + 2 views in the same tao window (`wry-webkitgtk.md` criterion 4).
  Stacking order, keyboard focus and resizing **not tested**.
- **Isolation of page scripts**: no `window.ipc` bridge without `with_ipc_handler` (proven on WebKitGTK). Remaining channels to close in the adapter:
  `window.chrome.webview` under WebView2 (exposure by the runtime without a handler not verified, wry does not set `IsWebMessageEnabled`), the document title (Rust handler, seen in `ui.md`), any `with_custom_protocol` (reachable through `fetch`), and navigation of the interface view
  (`with_navigation_handler` limited to the custom scheme, its own `WebContext` not shared with the pages). Execution world of initialisation scripts: **not verified**.
- **Process model and renderer crash**: WebKitGTK, one `WebKitWebProcess` and one `WebKitNetworkProcess` per `WebContext` (2 of each for 2 views
  without a shared context). `kill -9` on the `WebKitWebProcess` processes: **the host survives** (`Sl`), receives `SIGCHLD`, the processes are **not restarted**, the last frame
  stays on screen. wry does not connect `web-process-terminated` (access through `WebViewExtUnix::webview()`; signal on the API side **not tested**): the adapter will have to wire it
  and reload the view. `with_related_view` shares a rendering process between views: a crash can hit several views. WebView2: `ProcessFailed` not handled by wry (`WebViewExtWindows::webview()`), **not measured**.
- **Memory**: ≈ +216 MB per view (one `WebContext` per view). Sharing a `WebContext` has **not** been measured again, and under wry 0.57.3 an **ephemeral** context cannot be shared
  through the public API: see "Known limits". This figure is an **upper bound**: measured without incognito, with one `WebContext` per view (see "Known limits").

## Known limits

- **`build_as_child`: X11 only on Linux**; Wayland goes through `build_gtk` + `gtk::Fixed` (not tested). Panics if `gtk::init` has not been called on that thread
  (`gdk::Display::default()`) or if the default GDK display is not X11 (`.downcast_ref::<X11Display>().unwrap()`, `webkitgtk/mod.rs` l. 157-158). Other `unwrap`/`expect` in wry:
  `webview.uri().unwrap()` (l. 491, 494), `expect("WebView does not have UserContentManager")` (l. 735), `NewWindowResponse::Allow` (5 `unwrap`, empty window on failure) → **never answer `Allow`**, only `Create` or `Deny`.
  With `panic = "abort"` in release (`Cargo.toml`) and `catch_unwind` forbidden (`clippy.toml`), a panic kills Vigie: the adapter must check the X11 display and `gtk::init` before `build_as_child`.
- **Memory and incognito**: with `with_incognito(true)`, the provided `WebContext` is ignored (`webkitgtk/mod.rs` l. 259-263); `WebContext::new_ephemeral` is `pub(crate)`
  (`wry-0.57.3/src/web_context.rs` l. 54); `with_related_view` loses incognito (`LOG.md` Q1). Sharing an **ephemeral** context is therefore impossible through the public API (proven).
  Sharing `WebContext::new(None)` is possible (`web_context.rs` l. 46, `Default` l. 97-98; no `WebsiteDataManager` installed, `webkitgtk/web_context.rs` l. 32-50); whether it persists
  to disk by default is **not verified** (`LOG.md` Q1). Only `WebContext::new(Some(dir))` writes cookies in plain text (proven), against privacy, rank 1 in VISION.md.
  The ≈ +216 MB per view were measured **without incognito**, with one context per view: it is an upper bound, not the cost in incognito. This weighs on the (A)/(B) trade-off if the new measurement does not reduce it.
- A 150 px wide web view stays black (3 attempts, cause not investigated); 300 px displays. Page views start at x = 313 instead of 300 (cause not investigated).
- `Gdk-CRITICAL _gdk_frame_clock_freeze` once at startup (no visible effect).
- **Not measured** (annexes): Windows/WebView2, macOS/WKWebView, Wayland, PSS, HiDPI, accessibility, real web page, network traffic of a real page, persistent profile.
  For Windows/WebView2, for lack of measurement, we stick to the readings of #14 (`LOG.md`, Q2): `with_additional_browser_args` replaces all of wry's defaults
  (`--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection`, to be copied over), the proxy is ignored there without an error, `with_incognito` requires runtime ≥ 101.0.1210.39;
  update, crash and telemetry flags: **not verified**. macOS/WKWebView: no source read.
- The network settings of #14 (`WebViewExtUnix::webview()`: DNS prefetch, hyperlink auditing) are applied **after** `build_as_child`, hence after the first load.
  Resource prefetch, OCSP/CRL, reports: no setting found; the traffic of a real page remains to be measured (see also "Not measured" above).
- The wry prototype uses 6 `unwrap` and 1 `as`: everything is to be rewritten for the real code.

## Consequences

- **`deny.toml`**: wry 0.57.3 + tao 0.37.3 pass `bans`, `licenses`, `sources` (`wry-webkitgtk.md` criterion 6); `advisories` not run. The `duplicate` warnings are `warn`.
  Nothing to change, no `area:factory` issue is opened for the chosen option. CEF (eliminated) would have required: `anyhow` as a build-dependency of `cef-dll-sys`,
  the `bzip2-1.0.6` and `CDLA-Permissive-2.0` licences. eframe (not chosen) required `default-features = false` (OFL-1.1 / Ubuntu-font-1.0 fonts refused).
- **`unsafe`**: 0 `unsafe` block written in the wry prototype (`grep -c unsafe src/main.rs` → 0); wry's `unsafe` (28 occurrences of the word in `src/webkitgtk/`, Xlib/GDK FFI) stays in the dependency.
  On that basis, `unsafe_code = "forbid"` does **not** need to be lifted for `vigie-adapter-*`: no issue is opened. Not verified for the Windows/macOS adapters (not written); if they require `unsafe`, the board will decide in a dedicated issue.
- **Containment**: the engine adapter lives in a `vigie-adapter-*` crate (name required by `cargo xtask arch`, `xtask/src/rules.rs`); `wry`, `tao`, `gtk` appear neither in `vigie-domain` nor in `vigie-app` (allowlists `thiserror`, `url` / `thiserror`), which only know the `PageEngine` port.
  wry's `unwrap`s/panics are defused by prior checks in the adapter, which returns typed errors (ADR-0002).
- **Replaceability**: the `PageEngine` port remains the seam; WebView2 and WKWebView are expected but not measured: they need their own measurement before being declared supported.
- **Next stories** (to be created by the architect, outside this ADR): definition of the `PageEngine` port, wry/Linux adapter, measurement of a real page's network traffic, Windows/macOS measurement, new memory measurement (a shared `WebContext::new(None)`, check of WebKit's default persistence, and incognito; a shared ephemeral context requires a fork or a version that exposes it) with wry 0.57.4 / 0.58.0 / 0.58.2 and tao 0.38.0 as soon as they are eligible (2026-12-01 to 2026-12-03).
- The spike leaves no prototype code in `crates/`; what remains is this ADR, the annexes in `docs/knowledge/spike-moteur/` and `tools/spike-moteur/`.
