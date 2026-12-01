# Engine spike — wry 0.57.3 + tao 0.37.3 (WebKitGTK), Linux X11 under Xvfb

Story #17, epic #11. Throwaway prototype, never merged: branch `spike/moteur-wry`, SHA **`b09111ba1126add30fc92e79842ecae8c57d9414`**
(`spike/wry/`, screenshots in `spike/wry/captures/`, `Cargo.lock` committed). The figures in this document come from the binary built at this SHA
(`cargo build --release --locked`); the two commits of the branch (`70a7fe0`, `b09111b`) differ by the panel width (150 → 300 px), the position/width of the tabs (150/850 → 300/700), the `--all-visible` layout (425 → 350) and the panel's background colour, and `b09111b` adds the screenshot. The "no pump" measurements (criteria 2 and 3) come from an uncommitted local variant of `b09111b` (see "Prototype bias").
Tool: `tools/spike-moteur/measure.sh` (`main` at `da9b69b`). Every figure comes from a command copied below.

## Machine and conditions

| | |
|---|---|
| OS / kernel | `Debian GNU/Linux 13 (trixie)`, `Linux 6.6.87.2-microsoft-standard-WSL2 x86_64` (factory container) |
| CPU / memory | Intel Core i9-9900K, 16 CPUs, `MemTotal` 16,332,988 kB |
| WebKitGTK | `pkg-config --modversion webkit2gtk-4.1` → **2.54.3** |
| Crates | `wry =0.57.3`, `tao =0.37.3`, `webkit2gtk =2.0.2` (feature `v2_38`), `gtk 0.18.2`; `release` profile, `rustc 1.100.0` |
| Display | `Xvfb :98 -screen 0 1280x800x24` (`run.sh`), X11 only |

Versions: 0.57.3 / 0.37.3 are the latest eligible ones (≥ 7 days), checked against the crates.io API on 2026-11-27: wry 0.57.3 published on 2026-11-18, 0.57.4 on 2026-11-25 (< 7 d); tao 0.37.3 on 2026-11-18, 0.38.0 on 2026-11-24 (< 7 d). Review of PR #33, round 2.
The build against WebKitGTK 2.54.3 **succeeds** (the arbitration's "not verified" point: cleared).

The prototype (`src/main.rs`, ~70 lines): a 1000×600 tao window, `gtk::init()` before the views, inline HTML (`with_html`, no network URL),
a "panel" view (300 px, yellow background) plus `--tabs N` child views (`build_as_child`), `with_bounds`; panel and tab 0 visible without `--all-visible`, tabs 1..N-1 hidden
(`set_visible(false)`). `VIGIE_SPIKE_READY` at the first `PageLoadEvent::Finished` of tab 0 (`println!` + `flush`).
`--net-settings`: `with_incognito(true)` + `set_enable_dns_prefetching(false)` + `set_enable_hyperlink_auditing(false)` through `WebViewExtUnix::webview()` (settings from #14), applied **after** `build_as_child`: the first load happens without these two settings.
**`--tabs N` creates N tab views plus the panel**: "1 tab" = 2 views, "10 tabs" = 11 views.

Launch: `cd spike/wry && cargo build --release`, then `DISPLAY=:98 measure.sh … -- ./target/release/spike-wry --tabs N` (Xvfb `:98` started beforehand, `run.sh` does it).

## Criterion 1 — network (`strace -f`, 60 s)

```
DISPLAY=:98 measure.sh network --duration 60 -- ./target/release/spike-wry --tabs 1
→ network_calls=0   (no network_dest line)
DISPLAY=:98 measure.sh network --duration 60 -- ./target/release/spike-wry --tabs 1 --net-settings
→ network_calls=0
```

**No AF_INET/AF_INET6 connection observed**: no second capture needed; I made one anyway with the settings from #14: also 0.
Check that `strace -f` really sees the whole tree: a `strace -f -e trace=connect,execve` run shows the execution of `WebKitNetworkProcess` and `WebKitWebProcess` (2 of each); 12 `connect` calls, all `AF_UNIX`.
Limitations: **no `tcpdump` and no `CAP_NET_RAW`** (board decision, #13): we see the processes' `connect`/`sendto`/`sendmsg` calls, not the packets; a `send()` on an already-connected socket is not traced.
Local page only: the result says nothing about the traffic of a real web page. The #14 settings (applied after the first load) therefore have **no measurable effect here** (nothing to turn off).

## Criterion 2 — startup

```
DISPLAY=:98 measure.sh startup --runs 10 -- ./target/release/spike-wry --tabs 1
startup_median_ms=310  startup_min_ms=296  startup_max_ms=338
```
Xvfb already running (outside the measurement). Spread of this binary: 296–338 ms, i.e. about ±7 % around the median.
**Bias**: this binary adds `ControlFlow::Poll`, a second GTK pump and `sleep(5 ms)` on every event (`main.rs` l. 62-66). Variant without these lines, same machine, same day (`--runs 10`):
`startup_median_ms=297  startup_min_ms=285  startup_max_ms=298`. The same `b09111b` binary remeasured right afterwards: `310 / 297 / 322`. For the comparison with CEF (ADR-0004), prefer the no-pump variant (297 ms); the 13 ms gap stays of the same order as the spread.

## Criterion 3 — memory (total RSS of the session, `--settle 5`)

```
DISPLAY=:98 measure.sh memory --settle 5 -- ./target/release/spike-wry --tabs 1    → memory_rss_mb=652   (2 views)
DISPLAY=:98 measure.sh memory --settle 5 -- ./target/release/spike-wry --tabs 10   → memory_rss_mb=2599  (11 views)
```
≈ +216 MB per additional view (no-pump variant: 655 then 2616 MB, ≈ +218 MB per view; the pump bias is therefore negligible here). **Context bias**: the prototype does not pass `with_web_context`, so each view creates its own `WebContext` (`wry-0.57.3/src/webkitgtk/mod.rs` l. 259-269, `Default::default()`; `new_ephemeral()` per view in incognito) and launches its own `WebKitNetworkProcess` (2 for 2 views, see criterion 1). A real browser would share the context: **this +216 MB per view is an upper bound, not remeasured with a shared `WebContext`**. **Bias**: `measure.sh` adds up the RSS figures, so it counts shared pages (WebKitGTK/GTK libraries) several times: a high value, no PSS.
Since the 10 pages are trivial, a real tab will weigh more.

## Criterion 4 — several web views next to a panel: **YES**

Command: `spike-wry --tabs 2 --all-visible` under `DISPLAY=:98`, then `import -window root captures/tabs2-panel.png` (ImageMagick `import`; `xwd` missing from the image).
Proof: `spike/wry/captures/tabs2-panel.png` (branch `spike/moteur-wry`, 1280×800): yellow "panneau" panel (x 0-300) and two views "onglet 0" (x 300-650) and "onglet 1" (x 650-1000) in the same tao window.
Finding: **a 150 px wide web view stays black** (content not painted, 3 attempts, including with the panel created after the tabs); 300 px is displayed. Cause **not investigated**. The screenshot is taken without a window manager.
Only `with_bounds` positions the views (each view = a child X11 window, `webkitgtk/mod.rs` l. 196-225); stacking order and keyboard focus **are not tested**.

## Criterion 5 — `kill -9` of the render process

Command: the host (`spike-wry --tabs 1`) is running; `kill -9` on the two `WebKitWebProcess` processes (one panel view + one tab view); observation 4 s later.
- **The host survives** (`ps`: state `Sl`, still alive), nothing on stderr, no window closed.
- **Signal received by the host: `SIGCHLD`.** Replayed with `strace -f -e trace=none -e signal=SIGCHLD` then `kill -9` of the host's child `WebKitWebProcess`: the host (pid 39950, identical `Tgid`) receives `SIGCHLD {si_code=CLD_KILLED, si_status=SIGKILL}` for the killed pid; the `WebKit*Process` processes are its direct children (`ps -o ppid=`), with no intermediate process. The "pid 7374" of an earlier trace was very probably a thread of the host (`strace -f` prefixes with the tid); **not proven** for that pid, and the bubblewrap sandbox hypothesis is abandoned. The other `SIGCHLD`s seen are children that exited with code 1.
- The `WebKitWebProcess` processes **are not relaunched** (no process of that name any more); the last frame stays on screen (pixels unchanged in the screenshot). The prototype does not register `web-process-terminated`: the **signal on the WebKit API side is not tested**.

## Criterion 6 — `cargo deny`

```
cd spike/wry && cargo deny --config ../../deny.toml check bans licenses sources
→ bans ok, licenses ok, sources ok   (cargo-deny 0.22.0)
```
Warnings: 10 `duplicate` (toml_edit, syn, proc-macro-crate, winnow, windows-sys, toml_datetime, thiserror-impl, thiserror, heck, bitflags) and 2 `license-not-encountered`: in line with the architect's finding.
`advisories` not requested, not run.

## Criterion 7 — `unsafe`

- `unsafe` blocks **written** in the prototype: **0** (`grep -c unsafe spike/wry/src/main.rs` → 0).
- In wry 0.57.3 (source reading, outside Vigie's code): 28 occurrences of the word `unsafe` in `src/webkitgtk/` (22 in `mod.rs`, 4 `web_context.rs`, 2 `drag_drop.rs`) and 1 in `src/lib.rs` (`grep -rc unsafe`), mostly Xlib/GDK FFI of the X11 branch. Not classified as block/keyword.
- Gap with the strict rules: no line of the prototype breaks the `unsafe` rule, but it uses `unwrap` (6 `unwrap()`, `grep -o` on `main.rs`), `as` (1) and no typed error: everything is to be rewritten for the real shell.

## To keep for ADR-0004

- **wry on Linux = X11 only** for `build_as_child` (wry doc l. 1558-1566, reread by #14); here the test is under X11, **Wayland not tested**.
- **tao already pumps GTK**: `tao-0.37.3/src/platform_impl/linux/event_loop.rs` l. 226 (`gtk::init()?`) and l. 1184 (`gtk::main_iteration_do(blocking)`). The pump added to the prototype is useless: without `ControlFlow::Poll`, without a pump and without `sleep`, the variant renders the yellow panel and two tabs (`--tabs 2 --all-visible`, screenshot `import -window root`, pixels (100,100) yellow, (400,100) and (800,300) white) and emits `VIGIE_SPIKE_READY`. wry's `winit.rs` example is about winit, not tao.
- `Gdk-CRITICAL _gdk_frame_clock_freeze` is written once on stderr at startup: no visible effect, cause not investigated.
- Not verified: `Gdk-CRITICAL` not reproduced on every run, `cargo deny` not rerun since the measurement.
- Not measured: a real web page, real network traffic, Windows/macOS, memory PSS, HiDPI.
