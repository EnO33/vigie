# Engine spike — CEF 156 (crate `cef` 156.7.0+156.0.31), Linux X11 under Xvfb

Story #18, epic #11. Throwaway prototype, never merged: branch `spike/moteur-cef`, SHA **`5c7fd0ce81d75dbc3bf6eb81f54ceb4085896c4f`**
(`spike/cef/`, screenshots in `spike/cef/captures/` on that branch). This SHA adds to `a8ed63b` `run.sh` (Xvfb launched with `setsid -f` since `5c7fd0c`, no effect on the binary), the choice of window style
`VIGIE_SPIKE_WINDOW_STYLE` and the `set_background_color` / `add_child_view` order. The startup and memory measurements, and the network captures without switches (A1, A2), were made with the binary of `1325dd1` (identical to that of `5c7fd0c`, only `run.sh` changes). The network captures with switches (B1, B2): exact SHA and exact command **not recorded** (`run.sh` does not exist at `a8ed63b`). Also not recorded: exact SHA and command of the first `kill -9` attempt.
Prototype mode: **incognito**. `main.rs` l. 148-151 only sets `root_cache_path`; `cache_path` is empty, so (`cef-dll-sys` bindings l. 17810) "browsers will be created in "incognito mode" where in-memory caches are used for storage and no profile-specific data is persisted to disk (installation-specific data will still be persisted in root_cache_path)". In this document, "warm cache", "empty profile" and "existing profile" therefore only refer to the installation data in `/tmp/vigie-spike-cef`, never to a persistent profile.
Xvfb (pid 21406, `:99`) **was already running** during the published measurements (launched outside `measure.sh`); I did **not** replay from cold (not verified: with the old `run.sh` without `setsid`, a missing Xvfb would have been counted in the measured session).
Measurements of 2026-11-27, tool `tools/spike-moteur/measure.sh` (`main` at `1eeb836`). Every figure comes from a command below, copied verbatim.

## Machine and conditions

| | |
|---|---|
| OS / kernel | `Debian GNU/Linux 13 (trixie)` (`/etc/os-release`), `uname -srm`: `Linux 6.6.87.2-microsoft-standard-WSL2 x86_64` (factory container) |
| CPU / memory | 16 CPUs, `MemTotal` 16,332,988 kB |
| CEF / Chromium | `156.0.31+ge603d97+chromium-156.0.8078.100` (`minimal` archive, `linux64`) |
| Crate | `cef = { version = "=156.7.0", default-features = false }`, `release` profile, `rustc 1.100.0` |
| Display | `Xvfb :99 -screen 0 1280x800x24`, X11 only (no `--ozone-platform=headless`) |
| Launch | `spike/cef/run.sh [--tabs N]`: prepares `/tmp/cefrun`, starts Xvfb `:99` if missing (`setsid -f`), exports `DISPLAY=:99 LD_LIBRARY_PATH=/tmp/cefrun VIGIE_SPIKE_NO_SANDBOX=1` (see "Sandbox") |

The prototype (`src/main.rs`, ~150 lines): a Views window in **Alloy** style, a 150 px panel (`panel_create`) and `--tabs N`
`BrowserView`s in a horizontal box (flex 1), local page `data:text/html,<h1>vigie spike</h1>` (no network requested by the page).
`VIGIE_SPIKE_READY` is printed on the first `on_load_end` of the main frame. `VIGIE_SPIKE_SWITCHES=a,b` adds `--a --b` in
`on_before_command_line_processing` (browser process only).

Reproduce: `CEF_PATH=/tmp/cefdl cargo build --release` in `spike/cef` (archive already extracted in `/tmp/cefdl/156.0.31/`), then `spike/cef/run.sh --tabs N`
(`run.sh` copies the binary and the CEF files into `/tmp/cefrun`; the list is in `run.sh`).
The binary has no `rpath`: `LD_LIBRARY_PATH` is mandatory (set by `run.sh`). Without `run.sh`, the command dies (`libcef.so` not found, or code 133 without `VIGIE_SPIKE_NO_SANDBOX`). Two builds of the same SHA (with and without network, see criterion 7) give identical binaries (`cmp`).

## Chromium sandbox: `--no-sandbox` needed here

Without `VIGIE_SPIKE_NO_SANDBOX`, `spike-cef --tabs 1` stops (code 133, `SIGTRAP`) with:

```
FATAL:content/browser/zygote_host/zygote_host_impl_linux.cc:130] No usable sandbox! If you are running on Ubuntu 23.10+ or another Linux distro
that has disabled unprivileged user namespaces with AppArmor, see https://chromium.googlesource.com/chromium/src/+/main/docs/security/apparmor-userns-restrictions.md.
Otherwise see https://chromium.googlesource.com/chromium/src/+/main/docs/linux/suid_sandbox_development.md for more information on developing with the (older) SUID sandbox.
If you want to live dangerously and need an immediate workaround, you can try using --no-sandbox.
```

All measurements use `Settings.no_sandbox = 1` (variable `VIGIE_SPIKE_NO_SANDBOX`), so **without a sandbox**: the memory
and startup figures hold for that mode. I did not try a setuid `chrome-sandbox` (not verified): this container has no privileges.
In the container, `unshare -rn true` also fails (`Operation not permitted`). Not verified: the behaviour on a machine with user namespaces.

## Criterion 6 — libraries, `unsafe`

- `ldd libcef.so | grep 'not found'`: **no line** (81 `ldd` lines, including libX11, libnss3, libatk-1.0, libatk-bridge-2.0, libcups, libgbm, libasound,
  libxkbcommon, libpango, libcairo, libdbus-1). The image provides them all. `ldd spike-cef`: only `libcef.so => not found` without `LD_LIBRARY_PATH`.
- Loading errors at runtime (stderr): no `dlopen` error. Constant noise: `ERROR:dbus/bus.cc:405 Failed to connect to the bus`
  (no D-Bus bus in the container), `Failed to send GetTerminationStatus message to zygote` at shutdown.
- `unsafe` blocks **written** in the prototype: **0** (`grep -c unsafe src/main.rs`). `unsafe {` blocks **in the expanded code** of the crate's
  `wrap_*!` macros: **16** for 8 wrapped types (2 per type: `Clone::clone`, which calls `add_ref`, and `Rc::as_base`, which does `std::mem::transmute(&base.cef_object)`; no `Drop`; `macro_rules! wrap_client` at `cef-156.7.0+156.0.31/src/bindings/x86_64_unknown_linux_gnu.rs` l. 28082, the 66 `macro_rules! wrap_*` of the file have 2 `unsafe {`, 1 `transmute` and no `impl Drop`, verified by the reviewer), measured with
  `RUSTC_BOOTSTRAP=1 cargo rustc --release -- -Zunpretty=expanded | grep -c 'unsafe {'`. Each expansion also emits `#[allow(clippy::new_ret_no_self)]` on `new` (same line). The project's rules forbid `unsafe`, `transmute` and `#[allow]`: one would have to
  check whether the lints see code coming from an external macro. Test replayed by the reviewer (`rustc 1.100.0`, `cargo clippy`, `[lints.rust] unsafe_code = "forbid"` and `[lints.clippy] allow_attributes = "deny"`, the workspace values) with two test crates: `#[allow]` and `unsafe { transmute }` in a `macro_rules!` of a crate A, called from a crate B → **0 diagnostics**, rc 0; control: the same `unsafe { transmute }` written in B → `error: usage of an unsafe block`. The 16 blocks would therefore pass silently. The null pointers passed to `execute_process`/`initialize`
  (`windows_sandbox_info`) do not require any `unsafe`.
- The crate itself contains `unsafe` everywhere (e.g. `impl Default for BoxLayoutSettings` uses `std::mem::zeroed()`): it is the FFI surface, outside Vigie's code.

## Criterion 7 — CEF archive and offline build

- **URL**: `https://cef-builds.spotifycdn.com` (`DEFAULT_CDN_URL`, `download-cef-3.0.1/src/lib.rs` l. 137), overridable with `CEF_DOWNLOAD_URL`.
  `index.json` of that CDN, archive `cef_binary_156.0.31+ge603d97+chromium-156.0.8078.100_linux64_minimal.tar.bz2` (333,321,290 bytes).
- **Checksum**: SHA-1 `0adb813face4ca098f17210fe471b172c2bc1950` (`archive.json` written by the build; `sha1sum` of the archive gives the same value).
  A **SHA-1** checksum only, taken from the index of the same CDN: no signature (not verified: whether the index is authenticated elsewhere).
  **This checksum is checked on download** (`download-cef-3.0.1/src/lib.rs` l. 329, `calculate_file_sha1 != sha`) **and on a `.tar.bz2` archive already present** (l. 267-268; deleted if corrupted, l. 275-280); **no check if `cef_linux_x86_64/` already exists**. **Offline, no integrity check is done**: `check_archive` → `check_archive_json` (l. 102-123) only reads the **name** in `archive.json` and accepts any version `<=` 156.0.31 (l. 114, `archive <= expected`), so an older version too; no hash of the extracted files. A "valid" `CEF_PATH` is not a checked `CEF_PATH`.
- `cef-dll-sys/build.rs` downloads the archive **during `cargo build`**: without `CEF_PATH` (l. 109-110 → `resolve_cef_dir` l. 25-55), and **also with** `CEF_PATH` in the cases listed below.
- **Offline build: yes, in two cases** (`build.rs` l. 87-108): `CEF_PATH/156.0.31/cef_linux_x86_64/` exists with a valid `archive.json` (`resolve_from_versioned` l. 57-66, `check_archive` l. 64); or a flat `CEF_PATH` (without `156.0.31/`) contains a valid `archive.json` (l. 99).
  **Download** if `CEF_PATH` does not exist (l. 107), if a flat `CEF_PATH` is invalid (l. 100), or if `156.0.31/` exists without `cef_linux_x86_64/` (`resolve_cef_dir` l. 28-52). `CEF_PATH/156.0.31/` with an invalid `archive.json`: no download, the build **fails** (`check_archive`, l. 64). Tested here: the first case only. `build.rs` l. 14-16 only reruns for `FLATPAK`, `NIX_CEF_BINARY`,
  `CEF_PATH` (not `CEF_DOWNLOAD_URL`): the proof is therefore made from a **fresh** `target/` (`rm -rf` then `CARGO_TARGET_DIR=/tmp/target-cef-clean`):
  `CEF_DOWNLOAD_URL=http://127.0.0.1:9 CEF_PATH=/tmp/cefdl cargo build --release --offline` succeeds ("Finished `release` profile in 21.23s", `cef-dll-sys` recompiled);
  a download would have failed on port 9. I did not cut the kernel's network (`unshare` refused): indirect proof.
  Size: `du -sh /tmp/cefdl/156.0.31/cef_linux_x86_64` = **1.5 GB** (extracted archive); `du -sh /tmp/cefdl` = 1.9 GB (extraction + `.tar.bz2` of 333,321,290 bytes). `libcef.so` is 1,480,586,408 bytes.
- `cargo deny` gaps (established by the architect on 2026-11-26, **not rerun today**): `anyhow 1.0.105` forbidden through the build-dependency
  of `cef-dll-sys` (`default-features = false` changes nothing); licences `bzip2-1.0.6` (`libbz2-rs-sys` through `download-cef`) and `CDLA-Permissive-2.0` (`webpki-roots` through `ureq`).

## Criterion 2 — startup

Command (Xvfb and environment variables handled by `run.sh`):
`bash tools/spike-moteur/measure.sh startup --runs 10 --timeout 60 -- spike/cef/run.sh --tabs N`, 10 launches each, installation data in `/tmp/vigie-spike-cef` already present ("warm", incognito mode, see the header)
except for the very first launch. Measurement = spawn → `VIGIE_SPIKE_READY` (first load of the local page), not the first visible pixel; it includes the `bash` of `run.sh`, **not measured**: a `pgrep -f` and, if the binary is newer than `/tmp/cefrun` (`run.sh` l. 8 compares the binary only, not `libcef.so` or the `.pak` files), a `cp -r` of about 1.5 GB; the measurements below have the binary in `/tmp/cefrun` up to date and Xvfb already running.
Three series of 10 launches per case, one after the other (machine load = first value of `uptime`, 1 min):

| `--tabs` | series | load (1 min) | median | min | max |
|---|---|---|---|---|---|
| 1 | 1 | 1.70 | **174 ms** | 162 ms | 188 ms |
| 1 | 2 | 1.80 | **175 ms** | 161 ms | 188 ms |
| 1 | 3 | 3.10 | **175 ms** | 162 ms | 216 ms |
| 10 | 1 | 1.70 | **294 ms** | 248 ms | 345 ms |
| 10 | 2 | 2.06 | **257 ms** | 245 ms | 342 ms |
| 10 | 3 | 3.10 | **313 ms** | 244 ms | 353 ms |

Other series, same container, binary of `5c7fd0c`, Xvfb already running, command `bash tools/spike-moteur/measure.sh startup --runs N --timeout 60 -- spike/cef/run.sh --tabs T`:

| load (1 min) | runs | 1 view: median (min-max) | 10 views: median (min-max) |
|---|---|---|---|
| 0.57 | 3 | 229 (213-268) ms | 376 (340-459) ms |
| 1.21 | 5 | 257 (247-286) ms | 336 (311-362) ms |
| 1.21 | 5 | 203 (199-230) ms | 397 (322-421) ms |
| 0.05 | 3 | 269 (262-318) ms | 385 (360-410) ms |
| 0.10 | 3 | 162 (162-1216) ms (1 outlier) | 246 (242-259) ms |

Other measurements at SHA `1325dd1` (medians): 1 view 161-162 ms, 10 views 257-258 ms (load 1.9); with the binary of `a8ed63b`: 203-221 ms (1 view).
**Honest reading: the median varies from one session to the next: bounds = min and max of the medians of all the tables, including the `1325dd1` line above: 161-269 ms for 1 view and 246-397 ms for 10 views; a new session may fall outside this range.** No visible link between the load and the median (the series at 0.10 is the fastest, the one at 0.05 one of the slowest). Cause **not verified**.
For the ADR: the variance between sessions is of the same order as the gap between 1 and 10 views.

Replay: `bash tools/spike-moteur/measure.sh startup --runs 10 --timeout 60 -- spike/cef/run.sh --tabs 1` (from the repository root, `run.sh` taken from `spike/moteur-cef`).
With 10 views, `VIGIE_SPIKE_READY` is printed at the **first** loaded page: the other 9 are not waited for.

## Criterion 3 — memory

Command: `measure.sh memory --settle 5 --timeout 60 -- spike/cef/run.sh --tabs N` (sum of the session's RSS, 5 s after READY; one measurement per case, redone with the binary of `1325dd1` (identical to `5c7fd0c`, `cmp`)).

| `--tabs` | Total RSS (MiB, `measure.sh` l. 139: kB / 1024) |
|---|---|
| 1 | **779 MiB** |
| 10 | **1752 MiB** |

Limitation: RSS adds up the pages shared between processes (`libcef.so` mapped by each Chromium process), so it **overestimates**
the memory actually used. No PSS measured (not done). Gap from 1 → 10 views: +973 MiB, i.e. ~108 MiB per additional view.

## Criterion 1 — network, local page, no URL

Command: `rm -rf /tmp/vigie-spike-cef` (cache emptied before each capture), then `measure.sh network --duration 60 --timeout 90 -- spike/cef/run.sh --tabs 1` (`strace -f`, `connect/sendto/sendmsg/sendmmsg`).
Counting convention: **destinations = `network_dest` lines, container DNS `127.0.0.11:53` included**. Two captures per case (A1, A2 without switches; B1, B2 with), the first of each case below. **All are a first launch, in incognito mode** (see the header): the startup above is measured with the installation data already present, the traffic with a real `cache_path` is not captured.
**CEF emits network traffic on its own**, even though the page is a `data:` URL:

```
network_calls=26
network_dest=127.0.0.11:53
network_dest=142.251.156.119:443
network_dest=142.251.209.110:443
network_dest=142.251.39.174:80
network_dest=192.178.204.139:443
network_dest=213.44.21.206:443
network_dest=34.104.35.123:80
network_dest=[2001:4860:4860::8888]:443
```

(`127.0.0.11:53` is the container's DNS.) A2 (without switches): 27 calls, the same 8 destinations, except `192.178.204.113` instead of `192.178.204.139`.
The IPs of a family change from one capture to the next (DNS, load balancing); the ports and the sets stay stable.

The domain names were **not recorded**. DNS queries probably go through already-connected UDP sockets, where glibc emits `sendto(fd, buf, len, 0, NULL, 0)`:
`measure.sh` already traces `sendto`, so the DNS packet is in the raw trace, but it is not counted (counting requires `sa_family=`). The names would be readable in those
`sendto`/`sendmmsg` calls to the sockets connected on :53, with `strace -s 256`: **not attempted**. (My attempt with `strace -e trace=send,sendmsg` proved nothing: x86_64 has no `send` system call.)
**I do not attribute them**: `2001:4860:4860::8888` is a Google Public DNS address
(general knowledge, not verified here); the rest is unidentified. The `connect` calls observed in A2 come from a single thread/process identifier
(`-f` traces threads); the executed `--type=utility` process (`network.mojom.NetworkService`) has another PID: the link is **probable, not proven**.

**B captures (with switches).** #14 did not establish switch names ("not verified", `docs/knowledge/LOG.md`, Q3). I therefore took names
known from Chromium and only checked that they are strings present in `libcef.so` (`grep -c -a -F -- <name> libcef.so` ≥ 1 for each): this is **not** proof of their effect.
`VIGIE_SPIKE_SWITCHES=disable-background-networking,disable-component-update,disable-sync,no-pings,disable-domain-reliability,disable-breakpad,metrics-recording-only,disable-default-apps,no-first-run`: exact launch command **not recorded** (the command above, with `run.sh`, applies to A only). **Application of the switches: not verified.** `append_switch` in `on_before_command_line_processing` modifies CEF's `CommandLine`, not the kernel argv: `/proc/<pid>/cmdline` does not show them (replayed by a reviewer: 0 occurrences). The only hint: the drop in the number of network calls below. Result:

```
network_calls=17
network_dest=127.0.0.11:53
network_dest=142.251.156.119:443
network_dest=142.251.209.110:443
network_dest=142.251.39.174:80
network_dest=34.104.35.123:80
network_dest=[2001:4860:4860::8888]:443
```

B2: 18 calls, the same 6 destinations.

**Result: drop observed (26-27 → 17-18 calls, 8 → 6 destinations, 2 captures per case); attribution to the switches not established (binary and command of B not recorded, another variable may explain it); the traffic is not removed.** The two destinations `192.178.204.x:443` and `213.44.21.206:443` disappear in both captures with switches; variance beyond 2 captures not measured. There remain connections I could not
attribute. For the ADR (#20): "zero requests at startup" is **not** achieved with CEF 156; a dedicated story is needed (`--log-net-log` logs
or `--enable-logging=stderr --v=1` to name the destinations, on the Chromium 156 source). The connections may also be mere blocked
attempts (`connect … = -1 ENETUNREACH` seen on IPv6), since the container has partial Internet access.

## Criterion 4 — several views in one window

**Yes, with one condition.** Screenshot: `DISPLAY=:99 import -window root shot.png` (ImageMagick 7.1.1-43, `xwd` missing), after 6 s, `--tabs 2`: a 150 px panel on the left
(light grey panel background; the colour `0xFF336699` requested through `set_background_color` is **not** applied) and **two web views** side by side,
each showing "vigie spike" (`spike/cef/captures/multiview-2tabs-panel.png` on `spike/moteur-cef`).

Condition established by the test: with the default (Chrome) style for the **views**, the second `BrowserView` is refused:
`ERROR:cef/libcef/browser/views/browser_view_impl.cc:324] Cannot add multiple Chrome style BrowserViews`. The **Alloy style for each view** is therefore required
(`BrowserViewDelegate::browser_runtime_style`), which is what the prototype does. The C doc of `cef_runtime_style_t` (`cef-dll-sys` bindings l. 17569, `x86_64_unknown_linux_gnu.rs`) says:
"Alloy style Windows with the Views framework can host only Alloy style BrowserViews but Chrome style Windows can host both style BrowserViews. Additionally, a Chrome style
Window can host at most one Chrome style BrowserView but potentially multiple Alloy style BrowserViews. See CefWindowInfo.runtime_style documentation for any additional platform-specific limitations."
**The window style therefore does not need to be Alloy.** Tested (`VIGIE_SPIKE_WINDOW_STYLE=chrome spike/cef/run.sh --tabs 2`, screenshot `spike/cef/captures/multiview-2tabs-chrome-window.png`):
window in Chrome style + 2 Alloy views, both pages are displayed, no `Cannot add multiple` error in the output. What I did not observe: **the 150 px panel is not visible** on this screenshot (x 0-150 white, indistinguishable from the views; it is grey with an Alloy window), cause not established: the "panel + 2 views" criterion is therefore only demonstrated with an Alloy window; no Chrome toolbar is visible either (cause not established; no window manager under Xvfb); the actual benefit of the Chrome style for the window (UI, extensions) is therefore not evaluated. Without flex, the views keep their preferred size (100×100): `set_flex_for_view` and
`cross_axis_alignment = STRETCH` are required. Tested with 2 views (visual, Alloy window and Chrome window) and 10 views (startup, memory, Alloy window); no screenshot with 10 views.

Panel colour: hypothesis (`cef-dll-sys` bindings l. 32590: "background color will be automatically reset when OnThemeChanged is called";
l. 32260: `OnThemeChanged` is called when the view is added to a window). Tested: `set_background_color` moved **after** `add_child_view` (`main.rs` of the SHA above):
the screenshot is **byte-for-byte identical** (`cmp`) to the previous one. The cause therefore remains **unknown**; the OnThemeChanged-on-add hypothesis does not explain the failure on its own
(lead, not tested: `cef-dll-sys` bindings l. 33886 says that the Chrome theme colours are applied and `on_theme_changed` triggered when a `BrowserView` is added to the window hierarchy; since the panel is added **before** the views, adding them would reset the colour, which would be consistent with the identical screenshot. Lead to test: `set_background_color` in `ViewDelegate::on_theme_changed`, which l. 32260 recommends for overriding theme colours. Another lead: colour ignored for a `Panel` without an opaque background.)

## Criterion 5 — render process killed (`kill -9`)

`--tabs 1`, ~6 s after launch. The renderers keep the zygote's command line; several children of the zygote exist and only the renderer triggers the callback.
Command that worked twice in a row (the renderer is the highest child PID of the zygote without `--no-zygote-sandbox`; empirical rule, 2 attempts):
`Z=$(pgrep -f -- '--type=zygote --no-sandbo[x]' | head -1); kill -9 "$(pgrep -P "$Z" | sort -n | tail -1)"` (the brackets avoid killing the calling shell, whose command line contains the pattern).
During a first manual attempt, `kill -9` on the two other children of the zygote triggered nothing and the host survived. Prototype output:

```
VIGIE_SPIKE_RENDER_TERMINATED status=TerminationStatus(TS_PROCESS_WAS_KILLED) code=9 msg=9
```

**The host survives** (`ps`: browser process still `Ssl` 3 s later). The callback is
`RequestHandler::on_render_process_terminated` (`ImplRequestHandler`, wired through `Client::request_handler`). The view turned **plain grey** (light window background; Xvfb screenshot 3 s
after the kill): no error page and no automatic reload; it is up to the application to reload. A single case tested (1 view, renderer killed); not tested: GPU, `network service`,
several views sharing a renderer.

## Not verified

- Running with the sandbox enabled; startup and memory figures valid only without a sandbox.
- Domain names contacted; actual effect of each switch; process behind the connections.
- `cargo deny` on the project (taken from the architect, not rerun).
- Any machine other than this WSL2 container; Wayland (CEF Views under X11 only here).
- Cause of the ignored panel background colour; benefit of the Chrome style for the window; behaviour with 10 views on screen; cause of the startup variance between sessions (161-269 ms for 1 view, no visible link with the load).
- Startup and network traffic with a real `cache_path` (persistent profile, Vigie's case): the prototype runs in incognito mode, the captures are a first launch.
- Panel invisible with a Chrome window (cause not established).
- Exact command and SHA of the B1/B2 network captures and of the first `kill -9`; PSS (not measured); renderer PID rule (2 attempts); Xvfb never launched cold by `run.sh`; a single offline build case tested.
