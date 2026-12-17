# Design spike (epic #856) — prototype of today's layout and baseline

Story #858. Throwaway prototype, never merged: branch `spike/m3-design`, SHA **`822cdf51756c5b1265b298ca4f11a6e7187cfdf7`**
(`spike/m3/`, `Cargo.lock` committed, built with `cargo build --release --locked`). Scripts: `tools/design-spike/` (added by this PR, on top of `main` at `cc570178fbea22c6268eb350fecaad7a3c1be514`).

## Machine and conditions

| | |
|---|---|
| OS / kernel | `Debian GNU/Linux 13 (trixie)`, `Linux 6.6.87.2-microsoft-standard-WSL2 x86_64` (factory container) |
| CPU / memory | Intel Core i9-9900K, 16 CPUs, `MemTotal` 16,332,980 kB |
| WebKitGTK | `pkg-config --modversion webkit2gtk-4.1` → **2.54.3** |
| Crates | `wry =0.58.2`, `tao =0.38.0`, `gtk =0.19.0`, `webkit2gtk =3.1.0`; `release` profile, `rustc 1.100.1` |
| Display | `xvfb-run -a -s "-screen 0 1280x800x24"`, X11 only, no window manager, no compositor |

## Prototype

1280×800 tao window, one `gtk::Fixed` packed in `default_vbox()`, a chrome view (inline HTML, background `#336699`) at `(0,0,300,800)` and a page view at `(300,0,980,800)` loading `--page <file>`. `VIGIE_SPIKE_READY` at the first `PageLoadEvent::Finished` of the page view. `--effects ""` is accepted; no other value exists yet. Errors: `ProtoError`, printed, exit 2.

Note: the product's `ViewHost` uses a `gtk::Layout` (ADR-0011, amendment 1); this prototype uses a `gtk::Fixed` as the story asks. The two are not compared here.

## Pixels (read from the X server)

```
DISPLAY=:97 spike-m3 --page fixtures/red.html &
DISPLAY=:97 tools/design-spike/pixel.sh 640 400   → 640,400 #FF0000
DISPLAY=:97 tools/design-spike/pixel.sh 150 400   → 150,400 #336699   (chrome background)
```

## Baseline — startup and memory

```
tools/design-spike/baseline.sh /workspace/target/m3/release/spike-m3 /workspace/target/shell/release/vigie-shell
prototype    startup_median_ms=294  startup_min_ms=270  startup_max_ms=361  memory_rss_mb=663
vigie-shell  startup_median_ms=272  startup_min_ms=271  startup_max_ms=295  memory_rss_mb=690
```

Not like-for-like: the prototype loads a local file (`with_html`), vigie-shell loads a page over HTTP from a local server.

10 runs each through `tools/spike-moteur/measure.sh startup --runs 10`; RSS through `measure.sh memory --settle 3` (sum over the session: the shell and its WebKit processes). The prototype loads a local red page, `vigie-shell` runs `--ready-marker http://127.0.0.1:<port>/` on a local fixture, with an empty XDG profile. Both medians are < 1 s: criterion met. Variation between runs is of the order of tens of ms (prototype max 361 ms): compare later figures with that margin.

## Checks

- `tools/design-spike/pixel_test.sh` → ok (parsing of a recorded Q16 `txt:` line, Q8 line, garbage, bad arguments → exit 2 with a usage line).
- A prototype that never prints the marker (`exec sleep 60`): `baseline.sh` prints `VIGIE_SPIKE_READY absent après 30s`, exit 2, no process left. It does not hang.
- Not verified: behaviour with a compositing manager (none in the image).
