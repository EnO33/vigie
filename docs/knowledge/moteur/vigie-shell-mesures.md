# `vigie-shell` measurements (epic #40, story #51)

All measurements are taken on `target/release/vigie-shell` (`cargo build --release -p vigie-shell --locked`),
under Xvfb, at commit `723dc1317f9ff150e8c195e232d13221dd689a46` (`main` after #80). Commands run from the
repository root; the scripts are in `tools/engine/`.

**Environment** (recorded by `tools/engine/measure-shell.sh`): Docker container on WSL2
(`Linux 6.6.87.2-microsoft-standard-WSL2 x86_64`), 16 cores, 16,335,032 kB of RAM, Debian 13 (trixie),
WebKitGTK `pkg-config --modversion webkit2gtk-4.1` = **2.54.3**, wry **0.57.3**, tao **0.37.3** (`Cargo.lock`).
This is not a desktop machine: the durations hold for this environment only.

The reviewer reruns: `tools/engine/measure-scenarios.sh startup` (10 startups, fixed count) and `tools/engine/measure-scenarios.sh nonet`.

## 1. Startup — green

Command (local page served on `127.0.0.1`, free port):

```
tools/engine/measure-shell.sh startup --runs 10 -- target/release/vigie-shell --ready-marker http://127.0.0.1:<port>/
```

Result: `startup_median_ms=271`, `startup_min_ms=270`, `startup_max_ms=282`. Epic threshold: median < 1 s → **met**.
The marker is emitted at the first `LoadFinished` (local page, hence no network latency). It is also emitted for an unreachable URL (`http://127.0.0.1:1/`): the scenario therefore checks the server first.

## 2. Zero non-initiated connections — green

```
tools/engine/measure-shell.sh network --duration 60 -- target/release/vigie-shell --ready-marker
```

Result: `network_calls=0` (no `connect`/`sendto`/`sendmsg`/`sendmmsg` `AF_INET`/`AF_INET6`) for 60 s,
WebKitGTK 2.54.3. A limit of `measure.sh`: a `send()` without an address on an already connected socket is not traced;
since no inet `connect` appears, no connected inet socket exists.

## 3. Traffic of a real page — green, nothing orphaned

```
tools/engine/measure-scenarios.sh real https://example.org/
tools/engine/measure-scenarios.sh real https://www.debian.org/
```

Each one runs `strace -f -e trace=network -s 512` for 60 s (`timeout -s INT 60`), then
`tools/engine/net_attribution.py` attributes each destination (`connect`, `sendto`, `sendmsg`, `sendmmsg`, IPv4 and
IPv6; test: `net_attribution_test.sh`) to a name: the DNS responses read in the `recvfrom` buffers (port 53) give
IP → requested name. Port-0 `connect` calls (`getaddrinfo` route probing, no packet) and the loopback (Docker resolver
`127.0.0.11:53`) are discarded. Several names on the same IP (CDN) are all listed. A non-loopback resolver
(`resolv.conf` outside Docker) would show up as `NON-RATTACHEE` ("unattributed") on port 53.

| Page | Destination | Attributed name |
|---|---|---|
| `https://example.org/` | `172.66.157.237:443` | `example.org` |
| `https://www.debian.org/` (richer page: CSS, images, same host) | `130.89.148.77:443` | `www.debian.org` |

An earlier run of `example.org` gave `104.20.26.136:443` (CDN rotation): the IP changes, the name does not.
**No unattributable destination** (no OCSP, no prefetch, no report, no telemetry): no `type:bug` issue.
Limit: `www.debian.org` served all its resources from its own host; a page with third-party resources has not been
measured.

## 4. Surviving a renderer crash — green

```
tools/engine/measure-scenarios.sh crash
```

The script starts the shell on a page titled "Vigie crash", sends `kill -9` to the `WebKitWebProcess` (direct child),
waits 3 s. Result: `web_process_vivant=non` (web process alive: no), `shell_state=S (sleeping)` (`/proc/<pid>/status`),
`titre_lisible=oui` (title readable: yes) (`tools/engine/find_window_title.py`). `vigie-shell` survives and the title
stays readable. Not measured: what the user sees instead of the page (the shell displays no crash message).

## 5. Nothing in plain text on disk (fact F5 of ADR-0005) — green

```
tools/engine/measure-scenarios.sh disk
```

`HOME` and `XDG_{CONFIG,DATA,CACHE,STATE}_HOME` point to an empty directory; the page sets a unique cookie
(`document.cookie`) and a unique `localStorage` value; the title "Vigie stocke" proves the script ran;
shutdown via `SIGTERM` (closing the window by the user: not measured). `find "$HOME" -type f`:
13 files on the first run, all system caches (Mesa: `$HOME/ca/mesa_shader_cache_db/`; the reviewer counted 108 with
fontconfig and `dconf/user`: the number depends on the environment), no WebKit file (no cookies, no local storage,
no HTTP cache). `grep -rF` for the cookie and the `localStorage` value: **0** files each. F5 confirmed on this scenario.
Limit: the system caches depend on the driver and contain no page data; they were not analysed further.

## 6. `file:` and `data:` iframes — covered

```
tools/engine/measure-scenarios.sh iframes
```

Local page (`http://127.0.0.1:<port>/`) with four iframes: `http://127.0.0.1:<port>/child.html` (control),
`data:text/html,…`, `file:///etc/passwd`, `file://<probe>` (a file created for the occasion). Each executable iframe
sends a `postMessage` that appends to the window title.

- `http` control: loaded (title `iframes:http`), so the method works;
- `data:`: **not loaded** (the title is not `iframes:data,http`) → blocked, including as a subframe;
- `file:`: **no opening** of the probe file via `openat` (`strace -f -e trace=openat`) → blocked.

Limit: blocking `file:` from an `http` page is also one of WebKit's own rules; the measurement does not tell the
navigation handler apart from that rule for `file:`. For `data:`, WebKit normally allows it in an `http` page: the
blocking is attributable to the handler (`policy.rs`), by inference (not isolated by a test without the handler).

## 7. With the interface (epic #84, story #96)

Measurements on `target/release/vigie-shell` at commit `fd87c4f21165739d0258f710b7b03907ff34f180` (`main` after #112,
interface composed), same machine and same WebKitGTK **2.54.3** (wry 0.57.3, tao 0.37.3) as above, on 2026-11-30.
Commands run from the root; the interface is part of the measured binary (no option to disable it).

| Criterion | Command | Result | Threshold |
|---|---|---|---|
| Startup | `tools/engine/measure-scenarios.sh startup` | 10 runs: median **277 ms**, min 271, max 293 | median < 1 s: **met** |
| Network | `tools/engine/measure-scenarios.sh nonet` | 60 s without a URL, interface displayed: `network_calls=0` | 0 `AF_INET`/`AF_INET6` connections: **met** |
| Renderer crash | `tools/engine/measure-scenarios.sh crash` | renderer process killed, shell alive (`S`), title readable | unchanged |
| Switch | `tools/engine/measure-scenarios.sh switch` | see below | < 100 ms: **met** |
| Memory | `tools/engine/measure-scenarios.sh memory --tabs N` | see below | none (PO decision 3) |

**Startup gap.** 271 ms median without the interface (§1), 277 ms with it: +6 ms, same minimum (271 ms), a 22 ms
spread. The gap is within the measurement noise; its cause was **not investigated**. The marker is emitted at the
page's first `LoadFinished`: whether the interface view is loaded at that moment is **not verified**.

**Network and the interface view.** No `AF_INET`/`AF_INET6` connection during the 60 s with the interface displayed:
so no resource is loaded from the network, by any view, the interface included. The capture (`strace -f`) does not
attribute the calls to a view: the attribution to the interface view follows from the total being zero. The interface
page also carries a `default-src 'none'` CSP (`crates/vigie-adapter-wry/assets/chrome.html`), not tested here.

**Tab switch (`switch`).** 10 tabs (tab 1 on a page with a red `#f00` background, the other 9 empty), 20 alternating
switches between tab 1 and tab 10. The method differs from that of `interface.md` §5: the adapter does not expose the
internal view (no `draw` hook), and adding a measurement hook to production code was outside the story. The script
therefore drives the real binary from outside (`tools/engine/ui_drive.py`, XTest + `XGetImage`): t0 right after the
click is sent (`XFlush`), t1 when the pixel at the centre of the page area takes the expected colour, read on the X
server. This measures click → IPC → core → `hide`/`show` → pixel: an **upper bound** of the perceived latency, where
§5 (median 11.40 ms, without the interface) gave a lower bound up to the first `draw`.

- towards the red page (red only appears after `show`): median **3.96 ms**, min 3.52, max 4.37 (10 switches);
- towards the empty tab: median 2.29 ms, min 2.11, max 2.43 (10 switches). An empty tab is displayed **in black**
  (pixel `000000` measured), not in white. Black appears as soon as the tab being left is hidden (`hide`): this
  direction is a lower bound; the threshold applies to the "page" direction;
- 20 switches: median 2.98 ms, min 2.11, max 4.37. 100 ms threshold: **not reached**, no comment to post on #84.

Limit: Xvfb without a window manager or compositor, 1 run of 20 switches (a single launch); the pixel read is the X
server's, not what a screen would display.

**Memory (`memory --tabs N`).** RSS = sum of the `VmRSS` (`/proc/<pid>/status`) of the shell and all its descendants
(`/proc/<pid>/task/*/children`). Stabilised: two readings 2 s apart differ by less than 1 % (30 s at most). A single
launch per N.

| Tabs | Total RSS | Stabilised | Processes | `WebKitWebProcess` |
|---|---|---|---|---|
| 1 | 678,044 kB (662 MB) | yes | 5 | 2 |
| 10 | 1,113,448 kB (1,087 MB) | yes | 14 | 2 |

A sum of RSS counts shared libraries several times: it is an upper bound of the memory actually used. The number of
`WebKitWebProcess` (2, whatever N) is the one observed; why 2 (one interface view and one process shared by the
pages?) is **not verified**. The 9 extra tabs cost 435,404 kB, i.e. about 48 MB per empty tab; an empty page is not
representative of a real page.

Calculations (median/min/max, RSS sum, stabilisation criterion): `tools/engine/measure-calc.sh`, tested by
`tools/engine/measure-calc_test.sh`. X11 driving is still launched by hand (ADR-0005 §7).

## 8. With the URL bar (epic #116, story #129)

Measurements on `target/release/vigie-shell` at commit `9a52128300afbd02ac5eb0573462db78b48a7f07` (`main` after #128,
URL bar composed), same machine (Docker container on WSL2, 16 cores, Debian 13), WebKitGTK **2.54.3**, wry **0.57.3**,
tao **0.37.3**, under Xvfb, on 2026-12-01. Commands run from the root; `cargo build --release -p vigie-shell --locked`
beforehand.

| Criterion | Command | Result | Threshold |
|---|---|---|---|
| Typing | `tools/engine/measure-scenarios.sh typing` | 60 s of continuous typing in the field, without Enter: `network_calls=0` | 0 `AF_INET`/`AF_INET6` connections: **met** |
| Search without an engine | `tools/engine/measure-scenarios.sh search-unconfigured` | `recette pâtes` + Enter, no `config.toml`, 10 s: `network_calls=0` | 0 connections: **met** |
| Startup | `tools/engine/measure-scenarios.sh startup` | 10 runs: median **283 ms**, min 271, max 294 | median < 1 s, URL bar included: **met** |

**Method.** `typing` and `search-unconfigured` run `tools/engine/shell_drive.sh` under the `strace -f` measurement of
`measure-shell.sh network` (delegates to `tools/spike-moteur/measure.sh network`; `connect`, `sendto`, `sendmsg`,
`sendmmsg`, `AF_INET`/`AF_INET6` families only). The script starts the shell, then `tools/engine/ui_drive.py` waits
for the interface (tab row drawn), clicks in the address field (150, 24) and types through XTest: `typing` repeats
`example.com`, a URL with a query, `127.0.0.1:8080/x`, `recette pâtes`, `vigie navigateur`, `a.b.c.d`, clearing the
field between two texts (Ctrl+A, BackSpace), for 62 s (the 60 s of measurement start at the marker); `search` types the
text then Enter. Each character goes through a free remapped key (no Shift or keyboard layout to handle; direct
Latin-1 keysym, `0x01000000 | code point` beyond). `search-unconfigured` sets `XDG_CONFIG_HOME` to an empty and
**absolute** temporary directory: `config_path` ignores a relative or empty path and would then read `$HOME/.config`.

**Checking that the input reaches the field.** A zero only means something if the typing arrives: with the same string
(`shell_drive.sh search 127.0.0.1:PORT/b`) and a raw TCP listener, the first byte received is `0x16` (TLS ClientHello,
https scheme by default). The typed text, including the accent of `pâtes`, was however **not** read back from the
field: only the absence of connections is measured for these texts.

Limits: Xvfb without a window manager, one launch per scenario; a `send()` without an address on an already connected
socket is not traced (a limit of `measure.sh`). Verdict computed by `drive_verdict` then `network_verdict`
(`tools/engine/measure-calc.sh`, tested on fixtures by `measure-calc_test.sh`). `ui_drive.py` creates the file
`VIGIE_DRIVE_OK` after typing; `shell_drive.sh` deletes it if the driver fails; without this file the verdict is
"pilote en échec" (driver failed), code 1, never "tenu" (met). This does not prove that the click reached the field:
the ClientHello check above remains manual (not scripted).

No threshold missed: no `type:bug` issue opened.

## Summary

No red criterion (§1 to §8): no `type:bug` or `prio:p0` issue opened by this story.
