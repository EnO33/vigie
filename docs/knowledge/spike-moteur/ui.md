# UI spike — webview chrome (A) against native Rust UI (B), on wry 0.57.3

Story #19, epic #11. Throwaway prototype, never merged: branch `spike/ui`, SHA **`cd850ea09b37bfdda4f9a8fc615997ac1c41a027`**
(`spike/ui-a/`, `spike/ui-b/`, screenshots in `spike/captures/`, `Cargo.lock` files committed). Binaries: `cargo build --release` in each crate.
Branched from `spike/moteur-wry` (`b09111b`, #17). Tool: `tools/spike-moteur/measure.sh` (`main`). Figures copied from the commands below.

## Machine and conditions

Same container as #17: Debian 13, `Linux 6.6.87.2-microsoft-standard-WSL2 x86_64`, 16 CPUs, `MemTotal` 16,332,988 kB, WebKitGTK 2.54.3, `rustc 1.100.0`, `Xvfb :98 -screen 0 1280x800x24`, no window manager.
Versions: `wry =0.57.3`, `tao =0.37.3` (A), `eframe =0.37.0` with `default-features = false, features = ["x11", "glow", "system_fonts", "accesskit"]` (B, configuration from the architect's arbitration). wry 0.57.3 kept to stay comparable with #17.

**Environment gap (for the board)**: the image has neither `libxkbcommon-x11.so.0` nor `libxcb-xkb.so.1`, which winit loads at runtime: (B) panics without them (`Library libxkbcommon-x11.so could not be loaded.`). Local workaround, nothing installed in the system: Debian trixie `.deb` packages `libxkbcommon-x11-0 1.7.0-2` and `libxcb-xkb1 1.17.0-2+b1`, SHA256 checked against the repository's `Packages` index (not verified: the index signature), extracted with `dpkg -x` into `/tmp/xkb/root`, then `LD_LIBRARY_PATH=/tmp/xkb/root/usr/lib/x86_64-linux-gnu`. (A) does not need them.

## Variants

- **(A)** `spike/ui-a/src/main.rs`: tao window, **panel = 300 px wry view with `with_ipc_handler`**, page views (`--tabs N`) **without** `with_ipc_handler`, like #17 but without a GTK pump (tao already pumps it). "1 tab" = 2 views, "10 tabs" = 11 views.
- **(B)** `spike/ui-b/src/main.rs`: **eframe's winit window**, native egui panel (`Panel::left(..).exact_size(300.0)`), page views = wry views that are children of the window (`build_as_child(frame)`), **without** `ipc_handler`. "1 tab" = 1 view, "10 tabs" = 10 views. GTK is pumped by hand on every `ui()` (winit does not do it). **tao is not used: eframe provides the winit loop**; wry and eframe coexist.
- Same setting as #17: no shared `with_web_context`, so each view has its own `WebContext`: the RSS figures are **upper bounds** (see #17).

## Criterion 1 — startup and memory

```
DISPLAY=:98 measure.sh startup --runs 10 -- ./ui-a/target/release/spike-ui-a --tabs 1
→ startup_median_ms=291  startup_min_ms=285  startup_max_ms=298
DISPLAY=:98 measure.sh startup --runs 10 -- ./ui-b/target/release/spike-ui-b --tabs 1
→ startup_median_ms=444  startup_min_ms=433  startup_max_ms=448
DISPLAY=:98 measure.sh memory --settle 5 -- … --tabs 1 / --tabs 10
→ A : memory_rss_mb=674 / 2637      B : memory_rss_mb=451 / 2415
```

| | (A) webview chrome | (B) native eframe | Ref. #17 (no pump) |
|---|---|---|---|
| median startup (min–max) | 291 ms (285–298) | 444 ms (433–448) | 297 ms |
| RSS, 1 tab | 674 MB (2 views) | 451 MB (1 view) | 655 MB |
| RSS, 10 tabs | 2637 MB (11 views) | 2415 MB (10 views) | 2616 MB |

Reading: (B) saves one web view, i.e. **≈ 220 MB** (2637 − 2415 = 222; 674 − 451 = 223), i.e. the cost of one #17 view (≈ 216-218 MB): the egui panel + eframe/glow cost **≈ nothing in measured RSS** by comparison. But (B) starts **≈ 150 ms later** (444 against 291).
**Biases**: (1) `DELAY`: (B) only creates the views at the 6th frame (see criterion 3), with `request_repaint_after(16 ms)`; the share of the delay due to this is **not isolated**. (2) (A)'s READY comes from tab 0, created after the panel; (B)'s from its single view. (3) The RSS figures count shared pages several times (no PSS). Trivial pages. Spread: ±2-3 % over 10 runs.

## Criterion 2 — IPC isolation (variant A): **the message does not reach the host**

```
DISPLAY=:98 ./ui-a/target/release/spike-ui-a --tabs 1 --ipc-test   (host stderr)
HOST_IPC_PANEL body="panel-x"
PAGE_PROBE tab=0 title="ipc:undefined:TypeError mh:undefined"
```
The test page runs `window.ipc.postMessage('x')`: `typeof window.ipc` = `undefined`, the call throws `TypeError`, and `window.webkit.messageHandlers.ipc` is also `undefined`. **The host log contains no `body="x"` line**: only the panel (positive control, `panel-x`) is received. The page's finding is reported through the document title (`with_document_title_changed_handler`, a test instrument, not a bridge).
Cause, read in the source (`wry-0.57.3/src/webkitgtk/mod.rs` l. 314-316, 351-352 and 757): `window.ipc` and the "ipc" `script_message_handler` are only installed if `ipc_handler` is `Some` for that view. Each view is separate: a handler on the panel exposes nothing to the page views.
Limitation: the **title → host** bridge exists (the title handler), and it is a channel not to leave in the real shell. Only `ipc` is tested; no `custom_protocol`, no navigation to another scheme. The reviewer reruns: the command above.

## Criterion 3 — variant B under Xvfb: native panel and page view **visible together**

Screenshot: `spike/captures/ui-b.png` (`import -window root`, 1280×800): dark grey egui panel "panneau / 1 onglet(s)" (x 0-300) and a white "onglet 0" view. The screenshot of (A): `spike/captures/ui-a.png`.
What failed first (**to keep for ADR-0004**):
1. `libxkbcommon-x11` / `libxcb-xkb` missing from the image (see above).
2. **`GLXBadWindow` (`XMapRaised`) if the wry views are created during the first `ui()`**: winit panics (`Failed to call XMapRaised: XError { description: "GLXBadWindow", error_code: 170, … }`). The same binary without views (`--no-views`) is displayed; views created after 5 frames (`DELAY=5`) work. Cause (GLX/`XCreateSimpleWindow` creation order or mapping delayed by eframe) **not established**. `LIBGL_ALWAYS_SOFTWARE=1` and an Xvfb with `+extension GLX` change nothing. The `wgpu` fallback from the arbitration was not needed: `glow` renders under Xvfb.
3. The page view starts at x = 313 instead of 300 in **both** screenshots (in (A) the yellow panel also extends to 313, so it is not specific to egui; in (B) a 13 px black band appears between the egui panel and the view). Cause **not investigated**; it skews the reading of widths, not the comparison.
Not tested: stacking order with an egui menu overflowing onto the view, keyboard focus, resizing, Wayland.

## Criterion 4 — network (`strace -f`, 60 s)

```
DISPLAY=:98 measure.sh network --duration 60 -- ./ui-a/target/release/spike-ui-a --tabs 1   → network_calls=0
DISPLAY=:98 measure.sh network --duration 60 -- ./ui-b/target/release/spike-ui-b --tabs 1   → network_calls=0
```
No AF_INET/AF_INET6 connection, like the wry variant of #17 (`network_calls=0`, value from the #17 document, **not remeasured here**). `system_fonts` adds no observed connection. Same limitations as #17: no packets, `send()` without an address not seen, local page.

## Criterion 5 — `cargo deny` (variant B)

```
cd spike/ui-b && cargo deny --config ../../deny.toml check bans licenses sources
→ bans ok, licenses ok, sources ok
```
eframe configuration without the default features: in line with the architect's decision 2 (the default OFL-1.1 / Ubuntu-font-1.0 fonts are rejected by `deny.toml`). Warnings: some `duplicate` entries (bitflags, objc2*, rustix, thiserror, windows-*, …). `advisories` not run.

## To keep for ADR-0004

- Figures: (B) −220 MB (one view fewer) but +150 ms at startup; (A) has the same baseline as #17.
- (A): IPC isolation **proven** (`window.ipc` only exists on the panel). (B) has no bridge by construction.
- (B) has an integration cost: winit (eframe) instead of tao, GTK to pump by hand, `GLXBadWindow` to work around (views created after a few frames), two extra X11 libraries at runtime, more dependencies (not counted).
- Not measured: a real web page, PSS, HiDPI, Wayland, Windows/macOS, accessibility (`accesskit` compiled, not tested), rendering of system fonts, `wgpu`.
