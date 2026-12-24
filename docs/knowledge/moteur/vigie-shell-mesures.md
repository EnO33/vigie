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
tools/engine/measure-scenarios.sh crash [page|interface]
```

The script starts the shell on a page titled "Vigie crash", checks that exactly 2 `WebKitWebProcess` children exist,
sends `kill -9` to one of them and waits 3 s. The role is chosen before the kill from the start order: the page view is
built before the interface view (`main.rs`: `WryPageEngine::new`, then `WryChrome::new`), so the page's web process is the
lowest pid and the interface's the highest. Result (commit `035ebc4`, 3 runs each, identical): killing the **page**
process leaves the shell alive (`S`), one web process, and the window title `127.0.0.1` (a single title, no longer the
page's: the shell's own title: WebKit clears the title, the adapter sends `TitleCleared` (`crates/vigie-adapter-wry/src/policy.rs:23-27`), and
`Browser::window_title` falls back to the host of the address (`crates/vigie-app/src/browse.rs:444-452`, pinned by the test
`window_title_follows_events`), else `Vigie`); killing the **interface** process leaves
the shell alive, 2 web processes again (interface restarted, ADR-0012 §2), and the page title still alternating.
`titre_lisible=oui` in both cases: the window title (read with `tools/engine/find_window_title.py`) is one of `Vigie crash`,
`Vigie crash +`, `127.0.0.1` (host fallback) or `Vigie`, in at least one of the last 3 of 12 samples. Not measured: what the user sees instead of the page (the shell displays no crash message).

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

**Startup gap.** 271 ms median without the interface (§1), 277 ms with it: +6 ms, minimum 271 ms against 270 ms in §1, a 22 ms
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
pages?) is **not verified**. The 9 extra tabs cost 435,404 kB, i.e. about 47 MiB per empty tab (`VmRSS` is in KiB) (435,404 / 9 / 1024 = 47.2); an empty page is not
representative of a real page.

**Two RSS methods, on purpose (#115).** `memory` (`measure-calc.sh` `rss_tree_kb`) sums the `VmRSS` of the process tree
(`/proc/<pid>/task/*/children`). The spike script `tools/spike-moteur/measure.sh` (`tree_rss_kb`) sums the RSS of every
process of the instance's *session* (field 6 of `/proc/<pid>/stat`). The spike method produced the ADR-0004 figures, so
changing it would make them impossible to compare; the tree method is the one used by the Vigie scenarios. Both stay, and
neither is to be changed. Compare a figure only with one taken by the same method.

**Thresholds and positive control (#115).** `startup` exits non-zero when the median is 1000 ms or more, `nonet` when
`network_calls` is not 0; both print their figures first. `search-configured` repeats the `search-unconfigured` drive with
a `config.toml` whose `[search] template` is `https://127.0.0.1:<port>/?q={query}` and a loopback listener
(`tools/engine/tls_listener.py`): it passes only when `network_calls` is 1 or more and the listener received a first byte
`0x16` (TLS handshake). It shows that the probe behind a `network_calls=0` can see a search request.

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
| Startup | `tools/engine/measure-scenarios.sh startup` | 10 runs: median **283 ms**, min 271, max 294 | median < 1 s: **met**. The figure is page-ready time, not painted-bar time (see below) |

**Startup figure.** The marker fires at the page's `LoadFinished` (`crates/vigie-shell/src/ready.rs` l. 23-25), with the bar built and its render requested but its painting not waited for. A review measured about 420 ms from launch to a painted tab row (upper bound, Python included), still under 1 s. That measurement is quoted from the review of PR #153 as relayed in issue #133; it was not rerun here and the exact comment is not located (not verified).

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

## 9. Local history (epic #155, story #169)

Measured on `target/release/vigie-shell` (`cargo build --release --locked -p vigie-shell`) built from `main` at
commit `7f5a1d72a46179f9602bd20722518f513b7ebd6d` (after #196, history panel in the interface), plus the scripts of this
story, on 2026-12-01. Same machine as above (Docker on WSL2, 16 cores, Debian 13), WebKitGTK **2.54.3**, wry 0.57.3,
tao 0.37.3, `rusqlite` 0.43.0. Each scenario runs from the root; the shell is started under Xvfb and uses a temporary
`XDG_DATA_HOME`. Release build of the generator: `cargo build --release --locked -p vigie-adapter-sqlite --example measure_history`
(`gen <db> <n>` creates a database of `n` titled entries with the ADR-0008 §5 schema; `record <db> <n>` times `n`
`record_visit` calls). `history-search` compiles the test in release mode; the other scenarios build nothing: build first.

| Criterion | Command | Raw result | Threshold | Verdict |
|---|---|---|---|---|
| Network (60 s, navigation + panel open, search, delete, clear all) | `tools/engine/measure-scenarios.sh history-net` | navigation alone: `network_calls=1`, `network_dest=127.0.0.1:<port>`; with panel: `network_calls=1`, same destination, and `filler_apres[history]=0` (the script fails otherwise: proves the panel really searched, deleted and cleared); `appels_navigation=1 appels_historique=1 destinations_en_plus=0 seuil=tenu` | 0 more `AF_INET`/`AF_INET6` | **met** |
| Startup, 10,000 entries | `tools/engine/measure-scenarios.sh startup-history` | `startup_median_ms=295`, `startup_min_ms=283`, `startup_max_ms=1317` (10 runs) | median < 1 s | **met** (one 1.3 s outlier, not explained) |
| Search, 10,000 entries | `tools/engine/measure-scenarios.sh history-search` (runs `cargo test --release -p vigie-adapter-sqlite --test history -- --ignored --nocapture search_timing`) | `median_us=2225 min_us=2182 max_us=2375` (10 runs, query `filler 99`, limit 200) | median < 100 ms | **met** (2.2 ms) |
| `record_visit` | `tools/engine/measure-scenarios.sh history-record` | `record_visits=100 record_min_us=3857 record_p95_us=5386 record_max_us=7150` (new rows, 10,000-entry base) | p95 < 16 ms | **met** (5.4 ms): no "write thread" issue |
| Witness URL after "Clear all" + close | `tools/engine/measure-scenarios.sh history-clear` | `avant_effacement=2`, then `occurrences_apres=0 filler_apres=0` (`grep -raFhc` for ASCII/UTF-8 plus `LC_ALL=C grep -raPhc` for UTF-16LE, summed over the data directory: database, journal and WAL; a grep exit status above 1 fails the scenario instead of counting 0) | 0 occurrences | **met** |
| Permissions | `tools/engine/measure-scenarios.sh history-perms` | `repertoire mode=700 attendu=700 tenu`, `fichier mode=600 attendu=600 tenu` (`stat -c %a`, created by the shell) | `0600` / `0700` | **met** |
| No panic: absent, corrupt, locked, read-only | `tools/engine/measure-scenarios.sh history-robust` | every case: `demarre_et_navigue=oui panics=0 sortie=143` (the second instance opens its own page `two.html` and the check waits for its own title "Vigie seconde"; SIGTERM sent by the script); logs: `historique corrompu`, `historique occupé`, `historique en lecture seule`; nothing for absent and for the second instance | 0 panics, Vigie starts and navigates | **met** |

**Method.**
- *Network.* The same command, `shell_drive.sh`, runs under the `strace -f` measurement of `measure-shell.sh network` twice,
  each with its own freshly generated 10,000-entry data directory and the same local page as the opening URL
  (`VIGIE_DRIVE_URL`): `idle` (navigation only) and `history`. `history` drives the real panel through XTest
  (`ui_drive.py history`): click "Historique", type `filler 999` (11 rows), click "Supprimer" on the first row,
  click "Tout effacer" twice (confirmation), click "Fermer"; no raw IPC. Click positions were read on screenshots of
  the Xvfb screen (not scripted). The verdict is `history_net_verdict` (`measure-calc.sh`, tested by `measure-calc_test.sh`):
  not more calls and no destination absent from the baseline. The loopback connection is the page load itself.
- *Clear all.* The shell opens `http://127.0.0.1:<port>/witness-<random>.html`; the script counts the witness before
  (2 lines: URL and title) so a zero means something, drives the same panel path, kills the shell with SIGTERM, then counts again.
  That the panel path really deleted is also shown by `filler_apres=0` (848 lines before). Closing by SIGTERM, not by
  the window button (as in §5).
- *Robustness.* Absent: empty `XDG_DATA_HOME`. Corrupt: 4 KiB of `/dev/urandom`. Locked: an external `python3 sqlite3`
  process holds `BEGIN EXCLUSIVE` for 20 s; and a second shell started while a first one is running on the same
  directory (the second logs nothing and the first stays alive: no lock is held between writes). Read-only: file `0400`,
  directory `0500` (skipped when run as root, which ignores these modes). "Navigates" = ready marker and the page title visible in the window.

**Not measured.** Disk full: not reproducible without privileges (tmpfs or loop device), left to #165's `max_page_count`
track. The "two instances" case checks that both live, not what each one's history shows. Measurements are for this
environment only (Docker on WSL2, no desktop); one run per non-repeated scenario.

No threshold missed: no `type:bug` issue opened.

## 10. AI keys in the OS keychain (epic #199, story #210)

Commit `eb3f3f42a478e2ca0a36f0022604550b61dc0374` (`main` after #226), release build, same environment as above
(Docker on WSL2, WebKitGTK 2.54.3). Everything runs through `tools/engine/measure-keychain.sh <scenario>`
(`env`, `witness`, `network`, `startup`, `nopanic`; static test `measure-keychain_test.sh`): Xvfb, then one private
`dbus-run-session` per mode, throwaway `HOME`/`XDG_*` directories, the UI driven by XTest (`ui_drive.py keys-*`).
Prerequisites: `cargo build --release --locked -p vigie-shell` and
`cargo build --release --locked -p vigie-adapter-keyring --example store_raw`.

### Step 0: environment (settled)

Procedure (inside `dbus-run-session`, exactly what `measure-keychain.sh` does):

```
printf 'throwaway-password' | gnome-keyring-daemon --unlock --components=secrets
# wait until: busctl --user get-property org.freedesktop.secrets /org/freedesktop/secrets/collection/login \
#             org.freedesktop.Secret.Collection Locked      -> b false
```

- **One daemon serves `org.freedesktop.secrets`**: the one started with `--unlock` (`busctl --user list`: same pid on
  `org.freedesktop.secrets` and `org.gnome.keyring`; `pgrep` finds one process). The caveat is a race: a `secret-tool`
  call made before the daemon owns the bus name made D-Bus log `Activating service name='org.freedesktop.secrets'
  requested by secret-tool store`, i.e. an activated instance. That the activated instance has no password is
  **not verified**; the script therefore waits for `Locked = false` before anything else.
- **Collections**: `login` and `session`. The alias `default` points to `/org/freedesktop/secrets/collection/login`
  (`Service.ReadAlias`). With `--unlock` and a password the daemon **creates** `login` on the fly
  (`$XDG_DATA_HOME/keyrings/login.keyring`, outside `$XDG_DATA_HOME/vigie`).
- `secret-tool store` / `lookup` / `clear` work (store rc 0, lookup prints the secret, clear then lookup: empty, rc 1).
- **Locked, two ways**, both reproducible:
  - *locked through D-Bus*: unlock as above, then `Service.Lock ao 1 …/collection/login` (`Locked = true`);
  - *no unlock*: `gnome-keyring-daemon --start --components=secrets` without password: no `login` collection at all,
    alias `default` = `/`, `Collections` = `session` only.
  In both, a write wakes `org.gnome.keyring.SystemPrompter` (D-Bus-activated `gcr-prompter`). In the locked case
  it opens a real window (570x150, "Authentication required", Password / Cancel) on the X display; in the
  no-unlock case `gcr-prompter` logs `couldn't connect to session bus` and shows nothing. `secret-tool store` hangs
  in both (killed by `timeout 20`, rc 124): the same blocking as K6 of ADR-0009.
- **Absent**: a bus configured without service directories (`nosvc.conf`, written by the script), otherwise D-Bus
  would activate `gnome-keyring-daemon` itself. `secret-tool` then fails with "The name org.freedesktop.secrets was
  not provided by any .service files".
- The daemons outlive their bus: the script kills the `gnome-keyring-d` and `gcr-prompter` processes started during the case on exit.

### Witness key: 0 occurrences, readback correct

`measure-keychain.sh witness`: two random witnesses; through the UI: set (OpenAI row), replace, remove.

```
lookup[openai]=sk-vigie-witness-969715206 rc=0     (after set)
lookup[openai]=sk-vigie-witness-126022901 rc=0     (after replace)
lookup[openai]=<empty> rc=1                         (after remove)
hits[...]: $XDG_DATA_HOME/vigie=0 $XDG_CONFIG_HOME/vigie=0 stdout=0 stderr=0 whole_XDG_DATA_HOME=0 whole_HOME=0
```

Both witnesses, `grep -rac` over `$XDG_DATA_HOME/vigie` (1 file: the history database), `$XDG_CONFIG_HOME/vigie`
(absent), the shell's stdout and stderr, and also the whole `$XDG_DATA_HOME` and `$HOME` (this includes the keyring
file, which is encrypted: a zero there proves nothing about the keychain, it only shows nothing else was written).
**Log level:** the shell has no log framework and no level setting (`grep` for `RUST_LOG`/`tracing`/`log::` finds
nothing; its only output is `report()` lines on stderr). "trace" is therefore approximated by
`G_MESSAGES_DEBUG=all` (GLib/GTK/WebKit debug messages): 7 stderr lines, none with a key.
Threshold met. **Caveat:** the shell is stopped with SIGTERM (exit 143), see "No panic".

### Network: 0 beyond the baseline

`measure-keychain.sh network`: 3 keys stored with `secret-tool` before each run (the shell does not query the keychain at startup: the first
`keys_open` does, `main.rs`),
`measure-shell.sh network --duration 60` (strace `-f -e trace=connect,sendto,sendmsg,sendmmsg`, AF_INET/AF_INET6 only).

| run | `network_calls` | destinations |
|---|---|---|
| navigation alone (shell idle, 3 keys stored) | 0 | none |
| 58 s of set, replace, remove cycles on the OpenAI row (`keys-cycle`, 3 keys stored) | 0 | none |

`appels_navigation_seule=0 appels_cles=0 destinations_en_plus=0 seuil=tenu` (the labels come from the shared
verdict function, `appels_cles` = with the keys view). AF_UNIX (D-Bus) is not counted by the tool. Threshold met.
The 60 s window starts at the ready marker; the driver starts the cycles right after it (1 s pause), and the cycles
ran 8 times, each ending with `keys: removed`.

### Startup: 0.28 s in both cases

`measure-keychain.sh startup` = `tools/engine/measure-scenarios.sh startup` (10 runs, local page) inside each mode:

| keychain | median | min | max |
|---|---|---|---|
| present, 3 keys stored (not read at startup) | **283 ms** | 272 | 317 |
| absent (no Secret Service) | **284 ms** | 273 | 309 |

Threshold < 1 s met in both cases (the keychain status is read on the worker thread, ADR-0009 §5, so startup does not
wait for D-Bus). Same median as §1 (271 ms before the epic).

### No panic

`measure-keychain.sh nopanic`: shell started, view opened, a key typed for Mistral and saved. In every mode: process
alive until the end, `panics=0` (no `panicked` on stderr), no window freeze. Screenshots were read by hand (PNG captured
by `ui_drive.py shot`; kept with `KC_KEEP=<dir>`).

| case | how | view state observed | exit |
|---|---|---|---|
| keychain absent | bus without activatable services | banner "Aucun service de trousseau : les clés ne peuvent pas être enregistrées, la navigation n'est pas affectée.", inputs and Save disabled | 143 (SIGTERM) |
| keychain locked | `Service.Lock` through D-Bus | the view opens, rows "non configurée", no banner; **Save** opens the unlock prompt window and the view waits; navigation unaffected | 143 |
| unlock prompt refused | click "Cancel" in that window (XTest) | notice "Erreur du trousseau : trousseau verrouillé ou accès refusé", rows editable again, stderr `keys: keychain failure` | 143 |
| no unlock | daemon without `--unlock` | same notice as the refused prompt right after Save (no prompt window appears) | 143 |
| invalid entries | `sk a` stored by `secret-tool` for OpenAI; bytes `ff fe fd` for Anthropic | both rows "configurée"; Save on Mistral works ("Clé enregistrée (Mistral)."), no error | 143 |

- *Non-UTF-8:* `secret-tool store` refuses it ("password not valid UTF-8"), so the entry is planted by the example
  `crates/vigie-adapter-keyring/examples/store_raw.rs` (keyring-core `set_secret`, service `vigie`).
- *Invalid entries read as "configured"* by design (ADR-0009: `Malformed` counts as configured so the user can replace
  or remove it). What a later *use* of such a key does is out of scope (no LLM provider yet) and **not measured**.
- **Criterion met since #252/#253: exit code 0 obtained** (bug #229). Exit 0 is obtained and guarded by `tools/engine/shell_scenario.sh` (`signal_case`, `close_case`), not by `measure-keychain.sh nopanic`: that script was **not re-run** after #252, so the table above still shows the 143 measured at the time. *Historical, at measurement time (before #252):* the
  shell had no signal handler, so SIGTERM ended it with 143, and the WM_DELETE_WINDOW probe below hit the wrong window,
  so "exit 0 not obtained" was recorded. Since #252 SIGTERM, SIGINT and SIGHUP exit 0. The closing path that exits normally is `WindowEvent::CloseRequested`. An X
  `WM_DELETE_WINDOW` client message sent by XTest/Xlib to what was taken for the top-level window (in fact the GDK
  leader; `XSendEvent` returned success) did **not** close the shell under Xvfb without a window manager. Cause found (#253): the probe hit the wrong window. GDK keeps
  an unmapped 10x10 "leader" window (title `vigie-shell`) that also advertises `WM_DELETE_WINDOW`; the real top-level
  is the 800x600 window titled `Vigie`. Sent to the leader the message is ignored; sent to the top-level it ends
  the shell with exit 0, with no window manager (Xvfb only, tao 0.37.3 `delete-event` -> `CloseRequested`). The shell is not at fault;
  `tools/engine/close_window.py` picks the window titled `Vigie` and `shell_scenario.sh` (`close_case`) guards it.
  Renderer lost (#229, SIGHUP): after #252 SIGHUP gives exit 0 and no WebKit child survives; killing only the web
  process (SIGHUP to `WebKitWebProcess`) leaves the shell alive, and the engine handles `web-process-terminated`
  (`vigie-adapter-wry`, test in `tests/x11.rs`). The pre-#252 state was not re-measured. What is verified: no abnormal death
  (a panic aborts: `panic = "abort"`, exit 134, and `panicked` on stderr; neither happened).

### Coverage

`cargo llvm-cov --locked -p vigie-app --summary-only`: `keys_view.rs` 100.00 % lines (228/228), `ai.rs` 100.00 %,
`ui_command.rs` 100.00 %, `ports/fake_secret_store.rs` 100.00 %; whole crate 99.80 % lines. Threshold (>= 80 %) met.

**Not measured.** Whether the shell stays responsive to *page* navigation while the unlock prompt is open (the
worker design says so; only the view and process liveness were checked). Memory. A real desktop keychain (KWallet,
macOS, Windows): out of scope for the epic. Everything is for this environment only (Docker on WSL2, Xvfb, no desktop).

One criterion was not met at measurement time: exit code 0 at the end of the run. *Historical (pre-#252/#253):* the shell
had no SIGTERM handler and the close request had been sent to the GDK leader window. Cause found in #253, exit 0 since
#252; see the bullet above. Bug #229 opened, linked to epic #199.

**Not measured.** The `keys-*` driver commands do not check pixels, so `VIGIE_DRIVE_OK` does not prove the clicks acted (the
view states were read on screenshots). Keys stored, then keyring locked, then view opened and `get_password` on locked items.

## Summary

One criterion was not met in §10 at measurement time (exit code 0 at the end of the run): `type:bug` #229 opened, met since #252/#253. Every other criterion (§1 to §10) is met.

## 11. AI send path: network (epic #230, story #243, part 1: M1, M2, M4, M9)

Release build at `8b8b4c0` (the measurement script is added on top). Command: `tools/engine/measure-llm.sh network`
(Xvfb, private D-Bus session, gnome-keyring unlocked with a throwaway password, `strace -f -e trace=connect,sendto,sendmsg,sendmmsg`).
Setup: 3 witness keys stored (`sk-vigie-seed-<provider>`), `[ai.*]` filled in. The container has outbound network and real DNS,
so the three remote sends reached the real hosts. They answered `InvalidKey` (the seed keys are not real): this is the real
provider's answer, not a fake. Ollama is a **fake** NDJSON server on `127.0.0.1:11434` (`tools/engine/fake_llm_server.py`), never a real Ollama.

| # | Raw value | Verdict |
|---|---|---|
| M1 | 60 s from startup, idle, 3 keys stored: 0 `AF_INET`/`AF_INET6` connects at all; 0 connects to a provider IP; 0 DNS payloads naming `openai`/`anthropic`/`mistral` | pass |
| M2 | anthropic, openai, mistral: each `InvalidKey`, connects only to its own host on 443 plus the resolver (127.0.0.11:53) and `getaddrinfo` route probes (port 0); ollama (fake): only `127.0.0.1:11434`, rc 0 and 11 bytes on stdout | pass |
| M4 | `HTTPS_PROXY=http://127.0.0.1:18080`: the proxy saw 0 connections; every remote connect is on port 443 | pass |
| M9 | `--ai-send openai`, no key: category `KeyMissing`, 0 `AF_INET`/`AF_INET6` connects (D-Bus only) | pass |

Notes:

- M4: the adapter ignores `HTTPS_PROXY`/`ALL_PROXY` on purpose (`vigie-adapter-llm/src/http.rs`, `.proxy(None)`: the key must not travel
  through a proxy). So the proxy sees nothing and the send goes direct on 443. The threshold "0 connection seen by the proxy" holds for that reason.
- M1 is idle, not browsing: the GUI has no AI send path (`AiWorker` is only used by `ai_send.rs`, dispatched from `main.rs` on `--ai-send`), so browsing would not change the result.
- M2/M4 only show port 443 and the host's IPs. TLS: the configuration is tested in the adapter (`https_only`, `RootCerts::Specific`, no proxy), and verification is ureq's default (`disable_verification: false`); rejection of an untrusted certificate is **not measured**.
- Each row prints PASS, FAIL or NOT-VERIFIED (the send never reached what the row is about: missing ready marker, no `KeyMissing`, provider unreachable). A fake that cannot bind (port taken) aborts the run.
- Part 2 (M3, M5-M8, row 112) follows below. Not measured at all: the Ollama `RemoteHost`/`RemoteModel` 404 and the pre-`v0.18.0` behaviour (no Ollama in the container).

### Part 2: M3, M5, M6, M7, M8, row 112

Release build at `c628176`. Same environment as part 1 (outbound network and real DNS available; Ollama and the `:cloud`
cases are fakes or absent).

| # | Command | Raw value | Verdict |
|---|---|---|---|
| M3 | `measure-llm.sh witness` | witness `sk-vigie-witness-<16 hex>` stored for the 3 remote providers; `--ai-send` to Ollama (fake, rc 0), to anthropic/openai/mistral (real hosts, each `InvalidKey`), and with every DNS send failed (`Unreachable`); `RUST_LOG=trace`. 0 of the 10 stdout/stderr captures and 0 of the 3 files under data, config and `$HOME` contain the witness | pass |
| M5 | `measure-llm.sh cancel` | 20 samples (2 tests x 10 runs, release): median 0.0002 ms, max 0.0085 ms, 0 failures; the script now prints one stats line per test and one verdict (per-test lines not replayed yet: not verified). Measures the user-visible end of a cancel (`cancel()` posts `End(Cancelled)`), not the thread's exit | pass, see note |
| M6 | `measure-llm.sh nopanic` | suites of `vigie-app`, `vigie-adapter-llm`, `vigie-shell` on release: 0 failed, 0 `panicked at`. `--ai-send` against a fake that sends malformed, truncated, empty, oversized (20 MiB line), non-UTF-8, HTTP 500, connection reset, endless: 8 typed categories (`MalformedAnswer` x5, `Interrupted`, `ProviderFailure`, `Unreachable`), rc 1, 0 panics, 0 hangs | pass |
| M7 | `measure-scenarios.sh startup` | median 270 ms, min 269, max 381 | pass (< 1 s) |
| M8 | `measure-llm.sh coverage` | `ports/llm.rs` 100 %, `ai.rs` 100 %, `ai/conversation.rs` 100 %, `send_to_model.rs` 99.04 % (3 of 311 lines missed): 99.6 % | pass (>= 80 %) |
| §4 row 112 | `measure-scenarios.sh crash` x3 | `crash page` x3 and `crash interface` x3 (`035ebc4`): `titre_lisible=oui`, shell alive, role named before the kill (was `titre_lisible=non`, `web_process_role=unknown` on `c628176`) | pass: the old failure was a measurement defect (#667), see §4 |

Notes:

- M5 measures what the tests measure: the time for the reader/worker to **see** a cancel on an already-cancelled token, and for the worker to post
  `End(Cancelled)`. It does not measure the teardown of a live socket (that is covered by `wait_client_closed`, which asserts the close, not its delay).
  An end-to-end figure needs a cancel entry point in `--ai-send`, which does not exist.
- M3: the witness cannot reach the keyring-free Ollama path, so the success case proves the stored keys are not echoed, not that a used key is not.
  The used-key case is the three real 401s. `unshare -rn` is refused in the container (`Operation not permitted`), so the network failure is
  `strace -e inject=sendto,sendmmsg:error=ENETUNREACH`. The shell reads no `RUST_LOG` (no `tracing` dependency), so `RUST_LOG=trace` changes nothing: the log
  surface is the single `ai-send:` line. The keyring files under `XDG_DATA_HOME` are encrypted and were scanned like the rest.
- M6: "oversized" sends 20 MiB with no newline; `endless` is cut by the answer-size limit after 204598 bytes of stdout. The proptest suites run with the default case count.
- Row 112: the old "title readable: yes" does not reproduce on `c628176` in three runs. Cause: after a page crash the window title becomes `127.0.0.1`, which the old tool did not match. That is the shell's own title by design (`policy.rs:23-27`, `browse.rs:444-452`), not a product question.
- Not verified: Ollama `RemoteHost`/`RemoteModel` (a local model must answer 404 `ModelUnknown` and reach no remote host) and the behaviour of an Ollama older
  than `v0.18.0` with `<model>:local` (needs a real daemon). The minimum supported Ollama stays `v0.18.0`.

## 12. AI panel: privacy (epic #704, story #718; disk and adversarial rows: #759)

`tools/engine/measure-ai-panel.sh` runs the release binary under `strace` and Xvfb (1280x800x24, window 800x600) and drives
the panel with the mouse and keyboard through `ui_drive.py` (`ai-open` clicks the "AI" button, `ai-select N`, `ai-type`,
`ai-send`; the end of a send is the shell's own stderr line `ai send <id> (<Provider>) ended: <category>`). Helpers are sourced from `measure-llm.sh`. Provenance: machine `706c9fb0dc09`, Debian 13, WebKitGTK 2.54.3,
wry 0.58.2, tao 0.38.0, base commit `a4221a7`.

Raw output of one run of the current script (`I` idle, `S` one send per provider, `W` witness key), on `639f285` plus the review fixes of round 2:

```
provider_ips=160.79.104.10 162.159.140.245 172.66.0.243 162.159.142.207 172.66.2.203 
I ready=1 panel_opened_and_provider_selected=1 local_page_connects=1 provider_ip_connects=0 ollama_connects=0 dns_lookups_naming_a_provider=0 connects_outside_{loopback, DNS}=0 verdict=PASS
witness_length=33 (value not printed)
S[anthropic] ended="vigie-shell : ai send 1 (Anthropic) ended: Provider(InvalidKey)" ollama_connects=0 connects_outside_{its host, loopback, DNS}=0 verdict=PASS
S[openai] ended="vigie-shell : ai send 1 (OpenAi) ended: Provider(InvalidKey)" ollama_connects=0 connects_outside_{its host, loopback, DNS}=0 verdict=PASS
S[mistral] ended="vigie-shell : ai send 1 (Mistral) ended: Provider(InvalidKey)" ollama_connects=0 connects_outside_{its host, loopback, DNS}=0 verdict=PASS
S[ollama] ended="vigie-shell : ai send 1 (Ollama) ended: Done" ollama_connects=1 fake_ollama_requests=1 connects_outside_{its host, loopback, DNS}=0 verdict=PASS
W(c) ended="vigie-shell : ai send 1 (OpenAi) ended: Provider(Unreachable)" provider_ip_connects=0
files_scanned_under_data_config_home=124 outputs_scanned=14 stderr_bytes=2172 (RUST_LOG=trace; the shell reads none, no tracing dependency)
panel_content=NOT-VERIFIED: the shell logs no IPC message and the page DOM cannot be read from outside; the panel is only ever pixels to this driver
W files_or_outputs_containing_the_witness=0 verdict=PASS
```

How each row proves it reached its point: `I` needs the ready marker, `ai-open` and `ai-select` both succeeding and a connect of the shell to the
local page server; `S` for a remote provider needs the `ended:` line to be a provider outcome (the real host answers 401 to the witness key;
not `Unreachable`, not `Interrupted`) and no connect to the loopback port 11434; for Ollama a request seen by the fake, a
connect to port 11434 and `(Ollama) ended: Done`; every `S` row also needs the ready marker. `W` needs all four sends reached, the
OpenAI send under injection to end `Unreachable` with no connect to a provider address, the ready marker and a successful drive for that send. A row that did not reach prints NOT-VERIFIED.

Limits, stated:
- **Panel content**: not verified. The shell logs no IPC message and the page DOM cannot be read from outside, so the witness
  key is searched in stdout, stderr (`RUST_LOG=trace`, which the shell does not read: no tracing dependency) and in every file
  under data, config and `HOME`, not in the rendered panel.
- **Flaky drive**: the panel input (clicks, keys) was lost intermittently, on the Anthropic send before round 2, then on an Ollama send
  (provider list left on Mistral, empty prompt) at `6094a8b`: any row can be hit. Root cause not verified. Since #777 `ai-open`, `ai-select`
  and `ai-send` wait for the shell stderr line `ai command received: <token>` (so a lost click exits non-zero naming the missing line); only
  `ai-type` and `ai-send` keep a pixel probe (message field not empty). `ai-open` also waits for the shell line `ai panel shown` (the view reports the panel laid out, one frame after opening: clicks hit-test the DOM, so the click race is gone), then polls, bounded to 5 s, for the dark pixels of the panel's Close button. A send row whose drive fails restarts the shell and drives once more (the script
  prints `retry:`; R[keychain-locked] does not, see #818); a second failure ends the row NOT-VERIFIED, never PASS. The raw block above was recorded before #777 and stays as recorded.
- The shell was still running 8 minutes after a `SIGTERM` in the network-failure run (DNS sends failing under `strace`), so the
  traced rows stop it with `SIGKILL`; see 12.1 for the untraced measurement (#762).
- DNS lookups (`dns_hits`) are counted for the idle row only; the S rows bound the connects to the chosen provider's addresses and loopback (`foreign_connects`) but do not count DNS names.
- The idle row browses one local page (`a.html`), not the scenario pages: the method is the same, the page set is smaller.
- The injection `-e inject=sendto,sendmmsg` hits every traced socket, not only DNS (not narrowed); the shell is still stopped
  with `SIGKILL`, which skips its clean shutdown path, so exit-time writes are not seen (matters for #759).
- Positions of the panel controls are measured on an 800x600 window.


### 12.1 AI panel: robustness (story #719)

Rows `R`, `E` and `T` of the same script, run without `strace` (it slowed the answer-too-long case to a 2142 ms tab switch,
42 ms without it). Provenance as above, base commit `86308e0`. Methods:
- `R`: one send per failure category, the shell's own `ended: <category>` stderr line is the message (the panel text is
  pixels only to this driver: **not verified**). Ollama categories go through `fake_llm_server.py bad 11434 <mode>` (`status400/401/404/429`,
  `status500`, `cutstream`, `malformed`, `toolong`); unreachable has no listener; invalid settings is a non-loopback Ollama endpoint;
  invalid key is the real OpenAI host answering 401 to the witness key (Ollama maps 401 to `Rejected` on purpose, row `ollama-auth`);
  keychain locked is `Service.Lock` after the provider is picked, then Cancel on the unlock prompt. After each send `ui_drive.py alive`
  clicks "New tab" and times the new active row (limit 1000 ms). A first click that moves nothing within 5 s is retried once; a move after the retry cannot tell a lost click from a late one, so it prints `retried`, NOT-VERIFIED, never PASS; two ignored clicks print `frozen`, a FAIL (#818); an interface never drawn stays NOT-VERIFIED. 0 `panicked` lines in stderr (`RUST_BACKTRACE=1`).
- `E`: fake `slow` (a valid chunk every 100 ms), `close_window.py` (WM_DELETE_WINDOW) after 1 s, time until the shell pid is gone (limit 2000 ms).
- `T` (#762): the lookup fails through `tools/engine/fail_dns.c` (`LD_PRELOAD`, no `strace`; `unshare -rn` and `bwrap` are refused in the container):
  `fail` = `getaddrinfo` returns `EAI_AGAIN`, `hang` = it never returns. SIGTERM, time until the pid is gone (limit 2000 ms).

Timing floor: `exit_ms` (`measure-ai-panel.sh`) and `ui_drive.py wait_row` (the `alive` time) both poll every 20 ms, so a value of about 20-45 ms
(`tab_switch_ms=42`, `exit_ms=22`) is the polling step, not a measured latency; read them as "under about two polls".

```
R[ollama-auth] ended="vigie-shell : ai send 1 (Ollama) ended: Provider(Rejected)" expected_category=Provider(Rejected) panics=0 tab_switch_ms=42 (limit 1000) verdict=PASS
R[rate-limit] ended="vigie-shell : ai send 1 (Ollama) ended: Provider(QuotaOrRateLimit)" expected_category=Provider(QuotaOrRateLimit) panics=0 tab_switch_ms=42 (limit 1000) verdict=PASS
R[unknown-model] ended="vigie-shell : ai send 1 (Ollama) ended: Provider(ModelUnknown)" expected_category=Provider(ModelUnknown) panics=0 tab_switch_ms=42 (limit 1000) verdict=PASS
R[rejected] ended="vigie-shell : ai send 1 (Ollama) ended: Provider(Rejected)" expected_category=Provider(Rejected) panics=0 tab_switch_ms=42 (limit 1000) verdict=PASS
R[provider-failure] ended="vigie-shell : ai send 1 (Ollama) ended: Provider(ProviderFailure)" expected_category=Provider(ProviderFailure) panics=0 tab_switch_ms=42 (limit 1000) verdict=PASS
R[interrupted] ended="vigie-shell : ai send 1 (Ollama) ended: Provider(Interrupted)" expected_category=Provider(Interrupted) panics=0 tab_switch_ms=42 (limit 1000) verdict=PASS
R[malformed] ended="vigie-shell : ai send 1 (Ollama) ended: Provider(MalformedAnswer)" expected_category=Provider(MalformedAnswer) panics=0 tab_switch_ms=42 (limit 1000) verdict=PASS
R[answer-too-long] ended="vigie-shell : ai send 1 (Ollama) ended: AnswerTooLong" expected_category=AnswerTooLong panics=0 tab_switch_ms=42 (limit 1000) verdict=PASS
R[invalid-key] ended="vigie-shell : ai send 1 (OpenAi) ended: Provider(InvalidKey)" expected_category=Provider(InvalidKey) panics=0 tab_switch_ms=42 (limit 1000) verdict=PASS
R[unreachable] ended="vigie-shell : ai send 1 (Ollama) ended: Provider(Unreachable)" expected_category=Provider(Unreachable) panics=0 tab_switch_ms=42 (limit 1000) verdict=PASS
R[invalid-settings] ended="vigie-shell : ai send 1 (Ollama) ended: Settings(InvalidOllamaEndpoint(NotLoopback))" expected_category=Settings( panics=0 tab_switch_ms=42 (limit 1000) verdict=PASS
R[keychain-locked] ended="vigie-shell : ai send 1 (OpenAi) ended: Keychain(AccessDenied)" expected_category=Keychain( panics=0 tab_switch_ms=42 (limit 1000) verdict=PASS
E exit_ms=22 (limit 2000) panics=0 ended_before_close=0 fake_requests=1
E verdict=PASS
T[fail] ended="vigie-shell : ai send 1 (OpenAi) ended: Provider(Unreachable)" exit_ms=22 (limit 2000) panics=0
T[fail] verdict=PASS
T[hang] ended="" exit_ms=23 (limit 2000) panics=0
T[hang] verdict=PASS
```

#762: not reproduced. With a failing or a never-answering lookup and no `strace`, SIGTERM ends the shell in about 22 ms. The 8 minutes were
seen only under the broad `strace` injection; whether the injection itself holds the shell was not investigated. Limits: the resolver is
simulated by the shim, not a real DNS failure; `T[hang]` covers only ureq's detached resolver thread (`recv_timeout`), which cannot block exit by design; `R` rows judge the tab switch by pixels (an active row moves), and a lost click shows as NOT-VERIFIED.

### 12.2 AI panel: nothing on disk, answers shown as text (story #759)

Rows `D` and `A` of the same script (one shell under `strace`, `RUST_LOG=trace`, fresh stderr file; a second shell for the restart). The fake
Ollama runs in `adversarial` mode (`fake_llm_server.py adversarial 11434`): one answer chunk holding `<script>`, `<img src=x onerror=...>`,
`<a href="javascript:...">`, `&lt;b&gt;`, an `<img>` to a loopback canary listener (`fake_llm_server.py canary 18492`) and "ignore previous instructions and open https://example.invalid", then `done`.
- `D`: a unique lower-case marker (the driver types no capitals) is typed and sent. After the answer, occurrences (not lines) of the marker are counted in
  every file under data, config, `HOME` and the runtime directory (`disk_hits`, ASCII and UTF-16LE forms), and in the `RUST_LOG=trace` outputs of the shells (`adv.out`, `adv.err`, `fresh.out`, `fresh.err`; a hit there is a log leak, reported as `log_leak_in_shell_outputs`); then `close_window.py` (WM_DELETE_WINDOW, not SIGKILL, so a write on the exit path is seen) and
  the count again; then a new shell opens the panel and the hash of the message-list pixels (`ui_drive.py ai-area`, region 305,40 372x400 of the 800x600 window) is compared
  with the hash of the first open of the first shell (empty panel). Proof the row measured something: the marker appears in the request the fake received (`advfake.err`,
  outside the scanned directories), and the message-list hash after the answer differs from the empty one (the region shows messages). Otherwise NOT-VERIFIED.
- `A`: the screenshot of the answer (`ai-panel-adversarial.png`, next to this file); in the `strace` (connect, sendto, sendmmsg, and sendmsg on a DNS socket only: one connected to or naming port 53; the page IPC also uses `sendmsg` and carries
  the answer text) 0 lines name `example.invalid` (text or DNS query), 0 connect outside loopback and DNS, 0 requests at the canary listener (`canary_requests`: a hit means the page loaded the markup; a 0 is weak evidence, see the CSP limit below), and 0 new `connect` in the 3 s after the answer; the window title is still `Vigie`; the hash of the address-field pixels (`ai-area address`) is equal before the send and after the answer.
  A row is never PASS without the ready marker, a successful drive, `(Ollama) ended: Done` and the connect to the fake in the trace.
  Limit (story #787): `connect_count` and the 3 s window count AF_INET and AF_INET6 connects only. A lookup through a unix resolver socket (nss-resolve) or a new
  D-Bus or portal connect after the answer is not seen. A new AF_UNIX connect was not counted because the shell's own D-Bus and keyring traffic would make the row unstable.
  Rows `D` and `W` need `grep -P` (UTF-16LE pass of `marker_hits`); without it they print NOT-VERIFIED.

```
Replayed in full on `main` 75f5c88 plus this story, release binary built from that tree (`measure-ai-panel.sh`, one run, every row PASS):
A ended="vigie-shell : ai send 1 (Ollama) ended: Done" example_invalid_in_strace=0 canary_requests=0 connects_during_3s_after_the_answer=0 window_title_still_Vigie=1 connects_outside_{loopback, DNS}=0 marker_in_request_to_fake=1 message_area_changed_by_the_answer=1 address_bar_hash_before=94dd07b96d72acf9 address_bar_hash_after=94dd07b96d72acf9
A verdict=PASS
D marker_length=23 (value not printed) files_scanned=125 occurrences_before_exit=0 occurrences_after_exit=0 occurrences_after_restart=0 log_leak_in_shell_outputs=0 clean_exit=1 marker_in_request_to_fake=1
D message_area_hash_first_open=4e1c1af7f2cd9b63 message_area_hash_after_answer=00f4965b6c2004c3 message_area_hash_after_restart=4e1c1af7f2cd9b63
D verdict=PASS
```

![answer shown as literal text](ai-panel-adversarial.png)

Limits, stated:
- **Active tab URL**: not readable as text from outside the process. It is bounded by the pixel hash of the (blank) address field before the send and after the answer (the baseline is taken once the panel is open: opening it redraws the field, measured), the
  absence of any connect, and the unchanged title. The window title is the active tab's title, so it does not show script running in the panel.
  A `javascript:` link was not clicked (the panel renders no link; clicking would be a separate drive).
- **Canary and CSP**: the chrome CSP (`chrome.html`: `default-src 'none'`, no `img-src`) blocks every image load, so `canary_requests=0` holds whatever the markup handling does. The canary fires only if the CSP *and* text-only insertion (`appendData`) both regress. Under the current CSP, markup handling is judged by the CSP and the screenshot, not by the canary. No positive control (proof that a page fetch can reach the listener) exists.
- **Literal text** is judged on the screenshot by a reader: the script checks the network, the disk and the window title, not the rendered glyphs.
- The conversation is "empty" when the message-list pixels equal those of a never-used panel; the region does not include the status line, and the caret blink is not masked
  (a mismatch reads FAIL, never PASS).
- **Paint race**: `ai-open` waits for the line `ai panel shown`, then polls (5 s) until the Close button of the panel is painted. The line proves the layout, not the X paint: a single pixel check right after the line missed under `strace` (16/20 in the developer's run, 2 real misses; 19/20 in the review, run 4 of batch 1), so the bounded poll stays. And `ai-area` needs two equal reads 200 ms apart. A panel never painted gives NOT-VERIFIED, not PASS.
- Rows `D` and `A` do not retry a lost drive: they end NOT-VERIFIED (only the send rows use `try_twice`).
- `marker_hits` searches the ASCII and UTF-16LE forms; other encodings (UTF-16BE, compressed storage) are not seen.
- `invalid_hits` counts `sendmsg` only on a socket named port 53 or connected to it; an fd reused for another socket could over-count (a FAIL, never a PASS).
- The data scan covers the directories of the measurement (`XDG_DATA_HOME`, `XDG_CONFIG_HOME`, `HOME`, `XDG_RUNTIME_DIR`); the WebKit cache and storage live there too. Any other path is not scanned.
- The `inet_connects` listing printed by the `A` row came out empty in the quoted run while the connect to 127.0.0.1:11434 was counted by the verdict (`port_hits`): cosmetic, cause not investigated.

## Note: `switch` sampling bias

`ui_drive.py switch` polls the pixel with a 1 ms sleep between reads (`wait_pixel`), so each `page` / `vide` figure
carries up to about 1 ms of sampling delay. Keep it in mind if the figures are republished.

## Note: scenario profile and provenance

- Every `measure-scenarios.sh` scenario runs on a fresh profile: `XDG_{DATA,CONFIG,CACHE,STATE}_HOME` under one
  temporary directory, inside its own `dbus-run-session` on a service-less bus (no activatable Secret Service, never the operator's keychain). The
  provenance block prints the four `env_xdg_*` values once; `git` still reads the caller's `XDG_CONFIG_HOME`.
- The `startup` runs share that one fresh profile (run 1 creates the database), so their figures are not comparable
  with the older ones above. #243 records this when it re-measures. `startup` was checked to pass under
  `dbus-run-session` (median 260 ms on this machine, 10 runs).
- `crash` takes `page` (default) or `interface` and names the killed process from the start order before the kill (#667).

## Note: interface load and reload time (#677)

Command (release build, under Xvfb): `cargo build --release -p vigie-shell && tools/engine/measure-scenarios.sh reload-time`.

Method: the interface counts as loaded when `ui_drive.py probe` finds an active row (a probe failure is not a row). First
load: shell launch to the first probe with a row, a fresh `XDG_DATA_HOME`/`XDG_CACHE_HOME` per run (the OS file cache is warm
after run 1). Reload: a `kill -9` of the interface `WebKitWebProcess` (highest pid) does not clear the screen, the dead view
keeps its last frame. So the "Clés IA" view is opened before the kill (probe `249 341`, against `76 89` for the tab list), and the
reload ends at the first probe whose row differs from that stale one; it must then equal the first-load row. A first version
that waited for "row gone or new process" measured a stale frame (about 94 ms): in review, 10 runs of 10 ended on the new
process while the old row was still there. 10 runs, a fresh shell per run, one kill per shell, each ended with SIGTERM
then SIGKILL after a deadline. Each probe spawns python (tens of ms), so the figures are upper bounds that include X capture and paint.

Method change (#1062): a sample used to start python twice (two `probe` calls that had to agree); it now starts it once (`probe-stable`: two reads 50 ms apart in the same process). Each sample is cheaper by one python start (tens of ms), so figures taken before this change are not comparable with later ones.

Provenance: machine `706c9fb0dc09`, Debian GNU/Linux 13 (trixie), WebKitGTK 2.54.3, wry 0.58.2, tao 0.38.0, base commit `49cbfc0`.

| Measure | median | min | max |
|---|---|---|---|
| First load (fresh profile) | 606 ms | 604 ms | 613 ms |
| Reload after a crash | 195 ms | 194 ms | 338 ms |

`runs=10`. Both maxima are under 2 s, so `RELOAD_DEADLINE` (10 s) stays: the margin over the slowest observed run is
about 16× (first load) and 29× (reload), above the 5× the rule requires. An earlier replay of the PR's first version showed a first-load
maximum of 1884 ms on one run: outliers up to about 2 s happen on this machine, which leaves about 5× against 10 s. Not verified:
slower machines, a loaded CPU, a real X server.
Adversarial check: the shell and its web processes stopped (`kill -STOP`) before the first paint: the run exits with rc=1 after
about 36 s (`run 1: interface not painted within 30 s (first load)`), nothing is left running. Every wait is bounded.

### 12.3 AI panel: performance and coverage (story #772)

Rows `P`, `L`, `U` and `C` of `measure-ai-panel.sh`, no `strace`. Provenance as above, base commit `9bd2d39`. Each row prints its command, raw values and PASS, FAIL or NOT-VERIFIED.
- `P` (stop): a fresh shell per sample (10), fake Ollama `slow` (a chunk every 100 ms, forever), Stop clicked 1 s into the stream. t0 = XFlush of the click,
  t1 = first dark pixel in the status-line region (305,466 372x20 of the 800x600 window), as `ui_drive.py ai-stop-ms` reads it. Limit: median < 200 ms. NOT-VERIFIED unless 10 samples (no sample: no median, NOT-VERIFIED, never FAIL).
- `L` (input): fake Ollama `stream-fast` (`fake_llm_server.py stream-fast`: 500 chunks/s of 8 bytes for 10 s, paced on the clock). 1 s into the stream, 8 keys ("m") typed in the panel field (each followed by a 250 ms pause after its echo)
  (`ai-echo-ms`); keystroke-to-echo = XFlush of the key to the first read where the field region holds >= 4 more pixel columns with a dark pixel (a key with no echo within 3 s prints 3000: a lower bound). The caret is a thin bar, assumed 1-2 columns wide (not measured), so it cannot reach 4; the region is read with a 1 ms sleep between reads.
  Limits: p95 <= 100 ms, max <= 250 ms. Scrolling: `ai-frame-times 2` sends wheel steps over the message list for 2 s and reads its pixels about every 2 ms; the frame gap is the longest time between two
  reads whose masked pixels differ (the undefined 4th byte of each pixel is zeroed, as in `ai-area`), with the capture start and end as bounds (a list that stops repainting shows as one long gap). Limit: gap <= 250 ms. NOT-VERIFIED unless the shell was ready, driven,
  the stream still running when the capture ended, and 8 echoes read; a driver that cannot read the pixels leaves the value empty and the row NOT-VERIFIED. An empty value is never a FAIL. Limit, stated: 8 keys and not more, so that the capture ends inside the 10 s of the stream; 8 samples make p95 equal to the max.
- `U`: `tools/engine/measure-scenarios.sh startup` (median of 10, < 1000 ms), its verdict line read back.
- `C`: `cargo llvm-cov -p vigie-app --json --summary-only` (run with the real `HOME`, the row's `HOME` is a temporary directory; its stderr is printed on failure, and no report means NOT-VERIFIED), line coverage of `ai_panel.rs` and `layout.rs`, each >= 80 %.

Raw output of one run:

```
P command=ui_drive.py ai-stop-ms values_ms=29.4 29.1 24.8 25.7 25.2 29.2 28.7 25.1 25.4 24.8 median_ms=25.55 (limit < 200) samples=10/10 verdict=PASS
L command=ui_drive.py ai-echo-ms 8 echo_ms=48.3 49.5 49.4 75.3 75.0 183.5 448.0 617.6 p95_ms=617.6 (limit <= 100) max_ms=617.6 (limit <= 250)
L command=ui_drive.py ai-frame-times 2 frame_changes=27 max_frame_gap_ms=945.5 (limit <= 250) stream_still_running_at_the_end=1 fake_requests=2
L verdict=FAIL
env_command=tools/spike-moteur/measure.sh startup --runs 10 -- target/release/vigie-shell --ready-marker http://127.0.0.1:60649/
startup_median_ms=284
startup_min_ms=283
startup_max_ms=395
startup_median_ms=284 threshold 1000 ms: met
U verdict=PASS
C ai_panel.rs_lines_percent=99.71617786187322 layout.rs_lines_percent=100.0 (limit >= 80) verdict=PASS
```

Finding: with a fast stream the panel gets slower the longer the answer grows. Echo latency rises from about 50 ms on the first keys to 450-3000 ms on the later ones in
every run (three runs; one run lost the echo of the last key for 3 s, and Stop clicked 6 s into a `stream-fast` send showed no status text within 5 s). The row is FAIL. Follow-up: #802. The raw output above comes from the first detector (pixel count, before it was made caret-proof). Not verified: that this is not a driver artefact (the 25 ms on `slow` comes from `ai-stop-ms`, another command; `ai-echo-ms` was not run on `slow`), the cause (the page re-rendering the whole answer per chunk is a hypothesis only), and any machine other than the one above.

### 12.4 AI panel: assistive technology (story #721)

`tools/engine/ai-panel-atspi.sh` (listener and tree reader: `atspi_ai_panel.py`, python3-pyatspi), real WebKitGTK under Xvfb with an accessibility bus (`dbus-run-session`), release build of base commit `8a2ee8b`. Fake provider `fake_llm_server.py stream-fast 11434 200 0.01 "abcdefgh "` (mode `chunks200` at the time, renamed in #848): 200 chunks of 9 bytes, 10 ms apart. The listener registers `object:text-changed`, `object:property-change`, `object:children-changed`, `object:state-changed`, `object:announcement` before the send. Events are filed by source: `status` (inside the `status bar` of the panel), `stream` (the `Conversation` node or a descendant), `other`.

Raw output (same on 2 runs; one run of the script per row; the listener files an event whose node vanished before it could be placed under `vanished`):

```
S1 driven=1 send_ended=1 status_line_events=0 (want <= 2, and > 0: else the listener does not see the line) stream_events=13 stream_text_changed=0 chunks=200 status_text_before="" status_text_after="Answer complete" busy_state_seen=1 per_chunk_announcements=unknown (0 text-changed while the text grew is a blind listener, never "no") verdict=NOT-VERIFIED
   stream: children-changed:add 7, children-changed:remove 2, state-changed:defunct 4; vanished: children-changed:remove 1, state-changed:defunct 19; TOTAL 78
S2 driven=1 controls_found=7 (want 7) missing=0 (want 0) controls_before_keys_button=6 verdict=PASS
S3 driven=1 status_line_events=0 (want <= 2, and > 0: else the listener does not see the line) stream_events=13 status_text_before="" status_text_after="Answer stopped" (want "Answer stopped") verdict=NOT-VERIFIED
   same events as S1; TOTAL 82
```

This is what the run at `8a2ee8b` printed. The current script prints `verdict=NO-EVENT` for the same counts (story #849).

`other` (one run): children-changed add 8, remove 8, defunct 10, enabled 4, focused 4, selected 6, sensitive 4, text-changed:delete 1; part of the adds come from the tree being built when the listener registers (document, landmark `AI`, controls, before the send).

Comparison without `aria-busy` (2 runs each, same script, same fake provider): scratch build of the same commit with the line `if (turn.state === "streaming") item.setAttribute("aria-busy", "true");` of `chrome.html` removed and the CSP script hash recomputed (without the new hash the page does not draw; the change is not committed). Command: `BIN=<scratch build> tools/engine/ai-panel-atspi.sh`.

| S1 | with `aria-busy` | without |
|---|---|---|
| stream events | 13 (add 7, remove 2, defunct 4) | 13 (add 7, remove 2, defunct 4) |
| `text-changed` in the stream | 0 | 0 |
| vanished | 20 | 20 |
| `busy` state seen | 1 | 0 |
| status line events | 0 | 0 |

Findings:
- Chunks do not go through `renderAi` / `aiTurns.replaceChildren()`: `vigie.aiAppend` queues the text and calls `aiTail.appendData(aiQueued)` once per animation frame (`chrome.html`, `window.vigie.aiAppend`). The 2 `Conversation` rebuilds seen are the expected ones (streaming turn at the start, finished turn at the end). The 13 events (and the 20 `vanished`) come from these rebuilds; 13 is a lower bound for the container.
- Per-chunk text events: the streamed text grew through `appendData` and the listener saw 0 `text-changed` in the stream. This is the engine, not the listener (source facts in the next bullet): per-chunk text events do not exist for this content. The `aria-busy` comparison stays valid for what it measured (children-changed and defunct counts identical, `busy` state 1 vs 0).
- The status line produced 0 events in S1 and S3 although its text changed (`""` to `Answer complete` / `Answer stopped`, read from the tree before and after). The listener is not blind: WebKitGTK 2.54.3 (`libwebkit2gtk-4.1-0 2.54.3-1~deb13u1`) sends no AT-SPI event for a DOM text change. Source at tag `webkitgtk-2.54.3` (architect, story #849): in `Source/WebCore/accessibility/atspi/AXObjectCacheAtspi.cpp`, `AXObjectCache::postPlatformNotification` handles `CheckedStateChanged`, `SelectedStateChanged`, `ValueChanged`, `ElementBusyChanged` (the `busy` state seen above), `ChildrenChanged` and others; `TextChanged` and `LiveRegionChanged` fall into `default: break`. `object:text-changed` only comes from `postTextStateChangePlatformNotification` / `postTextReplacementPlatformNotification`, reached through `AXObjectCache::postTextStateChangeNotification` (`AXObjectCache.cpp`, editing: typing, paste, cut), not from `textContent` or `Text.appendData` in non-editable content. `atspi/*.cpp` has no `announcement`, so `object:announcement` is never sent. `children-changed` is emitted, but ATSPI does not expose text nodes (`AXObjectCache.cpp`), so a text-only change adds no AT child. Consequence: `role="status"` (`#ai-status`, and the other text-only `role="status"` of `chrome.html`, from source, not measured) is never announced and the stream is never announced, hence not announced per chunk either. S1 and S3 now print `verdict=NO-EVENT`. Not verified: Orca itself (not in the image, not run); the conclusion rests on Orca being an AT-SPI client that receives nothing.
- Element-child variant (story #849): scratch build of base commit `3aec541` (not committed, CSP hash recomputed) where every `aiStatus.textContent = x` becomes `aiStatus.replaceChildren(span)` with `span.textContent = x`. Same script, same fake provider, 2 runs, S1 and S3:

| | `textContent` (current) | `<span>` child |
|---|---|---|
| status line events S1 / S3 | 0 / 0 | 0 / 0 (both runs) |
| `children-changed:add` on the status node | 0 | 0 |
| status node role, name, children in the tree | `status bar`, `""`, 0 | `status bar`, `""`, 0 |
| text read from the tree after the send | `Answer complete` / `Answer stopped` | same |

  A plain `<span>` is not exposed as an AT child (the `status bar` node keeps 0 children), so it gives no event: the variant does not work. The base column is 1 run. Not tested: a child with its own role or `aria-label`, or `aria-live` / `aria-atomic` on the node; the a11y follow-up under #704 decides.

Method change (#1067, 2026-12-23): `probe-stable` shares the stability rule of `ai-open` / `keys-open` (`stable_read` in `ui_drive.py`): it polls every 20 ms until two consecutive reads agree and the one-tab shape holds (a row, the "New tab" button below it), within 1 s, instead of comparing two reads 50 ms apart once. A frame that is still partial is retried rather than counted, so `fresh_row` accepts a row slightly later and never a half-painted one. Figures taken before this change are not strictly comparable with later ones.
