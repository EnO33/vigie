# Tech watch log (kept by `tech-watch`)

Verified, dated, sourced facts. Most recent first.

## 2027-01-02 — compact mode evidence (#1117, epic #1100)

Integrated `vigie-shell` (release, `main` at `ec603b6`), Xvfb + openbox, card on, compact on. Commands and figures are in the PR; the scripts are `tools/engine/compact-evidence.sh` (cases and `--units`), `measure-scenarios.sh` (`SEED_COMPACT=1 startup|memory --tabs 1`, `compact-net`) and `compact-shots.sh`.
- Chord to chrome pixel (ADR-0014 C3 method, pixel read included), 10 runs: first reveal of the session 222 ms (three runs: 222, 220, 221), the next nine 3 to 4 ms. **Threshold < 100 ms not met on the first reveal.** After any earlier reveal (hover included) the chord took 5 to 6 ms: the cost is the first reveal of a session, not the chord.
- Pointer at x = 1 to chrome pixel, 10 runs: first reveal 73 to 282 ms over four runs (two above 200 ms), the others 5 to 19 ms. **Threshold < 200 ms met in 2 of 4 runs.** With `gtk-enable-animations = false` (GTK opens `gtk-3.0/settings.ini` under `XDG_CONFIG_HOME`, strace `openat`; that the value takes effect is not verified): first reveal 83 ms, others 5 to 10 ms, one run.
- Passed: C3 reproduction 4 rounds, 24 of 24 keystrokes; page view allocation 776x576 before and after chord and hover, reveal and hide (0 px); hostile page with card on (chrome pixels, click and keys stay in the chrome, page keydown log empty); chrome stays shown with a context menu open (panel closed), pointer on it (the provider `<select>` lives in the AI panel, which pins the chrome by itself: holds by construction, not measured); openbox + left dock strut of 40 px: hover does not reveal (the pointer is over the dock), the chord does. Real KWin: not verified.
- Startup median of 10, release, same binary: 331 ms default profile, 342 ms compact + card on (< 1 s). Resident memory after settling, one tab: 718 to 721 MB default, 673 MB compact + card on (the default run drives the chrome, the compact run cannot: single sample pair, not a controlled difference).
- 30 s of compact, density, hover and chord toggling under `strace -f`: 0 AF_INET/AF_INET6 connections, toggles confirmed in `appearance.toml`.

## 2026-12-31 — weekly watch

Toolchain
- Stable is `1.101.0 (4fe83d837 2026-12-22)` (`channel-rust-stable.toml`, `[pkg.rustc]`); the local `rustc`/`cargo` are 1.100.1, behind 1.101.0, which has been eligible (>= 7 days) since 2026-12-31 (`rust-toolchain.toml` floats on `stable`). `RELEASES.md` on rust-lang/rust master still tops out at 1.101.0 (2026-12-24). No new edition. The rustc lint `let_underscore_drop_guard` default level: not verified; tracked on #1094.

Direct dependencies (crates.io API with a User-Agent, non-yanked, checked 2026-12-31)
- At latest and in the lock: serde 1.0.230, toml 1.2.3 (`max_stable_version`), webkit2gtk 3.1.0, gtk/gdkx11 0.19.0, sha2 0.11.3, base64 0.23.1, rusqlite 0.44.0, rustls 0.23.49, rustls-native-certs 0.8.5, secret-service 6.0.0, zbus-secret-service-keyring-store 2.0.0, url 2.5.9, proptest 1.12.0, futures-core 0.3.34, libc 0.2.192, rustix 1.1.7. The #509 major gap (store v2, secret-service 6) is closed in `Cargo.toml`.
- Held, under 7 days (eligible on the date shown): serde_json 1.0.158 (2026-12-30, eligible 2027-01-06), wry 0.58.3 and tao 0.38.1 (2026-12-30, eligible 2027-01-06; both are pinned with `=`), ureq 3.6.1 (2026-12-26, eligible 2027-01-02), signal-hook 0.4.7 (2026-12-27, eligible 2027-01-03), keyring-core 1.1.1 (2026-12-25, eligible 2027-01-01).
- Already past the delay rule in the lock: `Cargo.lock` has thiserror 2.0.27 (published 2026-12-28) and zbus 6.11.0 (2026-12-29, pinned `=6.11.0`). zbus came with commit `8e3788a` "for RUSTSEC-2026-0740", a security exception; for thiserror no exception: commit `edd1cea` (Dependabot #1235, titled 2.0.21 to 2.0.24) moved the lock to 2.0.27, so Dependabot's cooldown covers only the titled version and the resolver pulls newer ones. Newer: zbus 6.11.1 (2026-12-30), thiserror 2.0.28 (2026-12-31), both under 7 days.
- cargo_metadata 0.23.1: last release 2025-11-12 (> 12 months), dev tooling only, no deprecation found. Watch.
- Not verified: deprecation notices on any crate (only versions and dates were read).

Plugins (`factory/plugins.lock`, GitHub APIs)
- Past 7 days: security-audit-skill `c1c8a8c` -> `ff8913ca900023b4b50b7d0db54fb9c321d7d29f` (2026-12-17, pinned `c1c8a8c` is from 2026-09-14), ponytail v5.4.0 (`4b36f09c`, 2026-12-12), impeccable `skill-v4.13.20` (`d2467a4d`, 2026-12-21). caveman v5.1.0 (`35c0b306`) is a major bump. Under 7 days: impeccable `skill-v4.13.21` (2026-12-25) and `skill-v4.13.22` (2026-12-28). ECC v2.2.3, mattpocock/skills v1.3.2, hallmark `04977e1` unchanged. Lines posted on #307 (lock file is protected).

## 2026-12-24 — weekly watch

Toolchain
- Stable is `1.101.0 (4fe83d837 2026-12-22)` (`channel-rust-stable.toml`, `[pkg.rustc]`); the local `rustc`/`cargo` are still 1.100.1. `RELEASES.md` on rust-lang/rust master: "Version 1.101.0 (2026-12-24)". No new edition.
- 1.101 highlights (RELEASES.md): `#[optimize]` stabilised; new rustc lint `let_underscore_drop_guard` (default level not verified); `profile.trim-paths` and `build.profile` / `install.profile` in Cargo; stabilised `Result::into_ok`/`into_err`, `String::into_chars`, `Vec::try_remove`, `<[T]>::split_once`/`rsplit_once`. Compatibility notes: stricter `#[cfg]` on expressions, match-guard mutation rules. No new Clippy section in the notes. Whether the workspace builds warning-free on 1.101 not verified (not run).

Direct dependencies (crates.io API with a User-Agent; the API answers 403 without one; checked 2026-12-24)
- At latest and in the lock: serde 1.0.230, serde_json 1.0.157, toml 1.2.3, wry 0.58.2, tao 0.38.0, webkit2gtk 3.1.0, gtk/gdkx11 0.19.0, sha2 0.11.3, base64 0.23.1, signal-hook 0.4.6, keyring-core 1.1.0, ureq 3.6.0, rustls-native-certs 0.8.5, rusqlite 0.44.0, url 2.5.9, proptest 1.12.0.
- rustls 0.23.49 (2026-12-11) is past the delay and already in `Cargo.lock`.
- Held, under 7 days: thiserror 2.0.24 (2026-12-23, eligible 2026-12-30), rustix 1.1.7 (2026-12-22, eligible 2026-12-29), libc 0.2.192 (2026-12-20, eligible 2026-12-27). All patch bumps.
- Major gap: `zbus-secret-service-keyring-store` 2.0.0 (2026-12-23, MSRV 1.89) depends on `secret-service ^6`, `zbus ^6`, `keyring-core ^1`; secret-service 6.0.0 (2026-11-22) vs 5.2.0 in use; zbus 6.8.0 (2026-12-19) vs `=5.19.0` pinned (latest 5.x is 5.19.0). Eligible 2026-12-30; already tracked on #509.
- cargo_metadata 0.23.1: last release 2025-11-12 (> 12 months), dev tooling only, no deprecation found. Watch.

Plugins (`factory/plugins.lock`, GitHub APIs)
- ponytail v5.4.0 (2026-12-12) is now past 7 days; pinned v5.3.3. caveman v5.1.0 (2026-11-30) is a major bump over pinned v4.1.0. impeccable `skill-v4.13.20` (2026-12-21) is under 7 days. ECC v2.2.3 and mattpocock/skills v1.3.2 unchanged; hallmark `main` unchanged (`04977e1`, 2026-11-11). security-audit-skill `main` at `ff8913c` (2026-12-17, past 7 days). Tracked on #307; the lock file is protected.

## 2026-12-17 — weekly watch

Toolchain
- `rustc 1.100.1 (2026-11-25)` / `cargo 1.100.1` = current stable (`channel-rust-stable.toml`, `[pkg.rustc]`). `RELEASES.md` on rust-lang/rust master tops out at 1.100.1. No new edition. 1.101 not released yet (expected ~2026-12-24, assumption, not verified).

Direct dependencies (crates.io API, non-yanked, checked 2026-12-17)
- At latest: thiserror 2.0.21, url 2.5.9, proptest 1.12.0, rustix 1.1.6, serde 1.0.230, serde_json 1.0.157, toml 1.2.3, wry 0.58.2, tao 0.38.0, webkit2gtk 3.1.0, gtk/gdkx11 0.19.0, sha2 0.11.3, base64 0.23.1, signal-hook 0.4.6, keyring-core 1.1.0, zbus-secret-service-keyring-store 1.0.1, ureq 3.6.0, rustls-native-certs 0.8.5, libc 0.2.191.
- rusqlite 0.44.0 (2026-12-10) is now past the delay; 0.43.0 pinned. Notes: bundled SQLite 3.55.0, `ToSql` refactor, chrono deprecated. Issue #909.
- Held: rustls 0.23.49 (2026-12-11), under 7 days (eligible 2026-12-18); lock has 0.23.48.
- Major gap: secret-service 6.0.0 vs 5.2.0, blocked by the store on v5 (#509). No new store release.
- cargo_metadata 0.23.1: last release 2025-11-12 (> 12 months), dev tooling only, no deprecation found. Watch.

Plugins (`factory/plugins.lock`, GitHub APIs)
- ponytail v5.4.0 (2026-12-12, `4b36f09c`) and impeccable `skill-v4.13.16` (2026-12-14) are under 7 days. caveman v5.1.0 is a major bump. ECC, mattpocock/skills, hallmark unchanged. security-audit-skill `main` moved to `ff8913c` (today), held. Recorded on #307.
## 2026-12-23 — Theme measures, card and gradient on (#945, epic #927)

- Release builds of pre-epic `4589954` and `c18889c`, Xvfb. Startup median 280 ms vs 281 ms (10 runs, target < 1 s met); RSS one tab, median of 3: 713,952 vs 721,816 KiB (+7,864 KiB, +1.1 %). Theme switch (20 Light/Dark switches, key to new chrome class and repainted window background): median 33.0 ms, p95 35.7 ms (target < 200 ms met). `strace -f -e trace=connect` over start + 4 theme changes + one OS scheme change: 0 `AF_INET`/`AF_INET6` (control 1). 0 restarts over a theme/accent/backdrop/card walk, card toggled by Space and seen on its checkbox, not on the layout (5 processes before and after, one ready marker). Hostile page with the card margin: margin and chrome pixels unchanged, chrome click reached. Details and commands: `design-system/themes-measures.md`.

## 2026-12-18 — C1 floating card on the product's `gtk::Layout` (#930, epic #927)

- Prototype branch `spike/927-card-layout` at `14b2b08ba0fcc5e1495fab5a4029316c3371035b`. On `ViewHost` the window grows and shrinks (800x600 to 1500x900 to 600x500, the page view follows), the `Layout` `draw` handler paints tint and gradient (`#FEB348` / `#4876E5` at the ends), a hostile page (`z-index: 2147483647`, `requestFullscreen`) leaves margin and chrome pixels unchanged (the corner held in the `hostile` run, not deterministic at start, lost after a resize or tab switch), a simulated `ensure_native` false gives the square card with its margin. But after a resize or a tab switch the measured corners show the page again although `XShapeGetRectangles` reads the right shape; 7 repaint variants did not fix it, cause not established. Startup 272 ms vs 277 ms, RSS 708,624 vs 711,848 KiB. Xvfb cannot disable SHAPE. Details: `design-spike/c1-layout.md`; ADR-0016 §7 amended: the card ships square.

## 2026-12-17 — OS colour scheme on X11 (#929, epic #927)

- Prototype branch `spike/927-color-scheme` at `2710d442f3ac2b943efc1b6826d7f497187d3539`. XDG portal `org.freedesktop.appearance color-scheme` through `zbus 5.19.0` (`blocking-api`, `async-io`, already enabled by the keyring) reads `dark` and follows `SettingChanged` without restart on a private bus with a fake portal; no bus or no portal fails in 0.7 to 2.3 ms; 0 `AF_INET` (positive control seen, run about 9 s). GTK `Settings` under Xvfb reports `Adwaita`, not the OS preference. Real desktop, Wayland, 30 s strace not verified. Details: `design-system/color-scheme.md`; ADR-0016 §6 amended.

## 2026-12-17 — ADR-0014, M3 visual capabilities (#865, epic #856)

- ADR-0014 records a verdict per capability on GTK + WebKitGTK 2.54.3 under Xvfb: C1 rounded card feasible at a cost (X11 Shape, 1-bit edge, cannot shrink the window),
  C2 tint/gradient, C3 compact mode, C4 motion and C5 bundled font feasible. Motion with compact fails three checks of the combined prototype (#864). Wayland, Windows,
  macOS, compositor, real hardware not verified. Details: `adr/0014-m3-visual-capabilities.md`.

## 2026-12-17 — Design spike C4, motion (#863, epic #856)

- Sidebar slide measured two ways under Xvfb (software frame clock, no vblank): GTK tick callback moving the chrome (G: median 16.67 ms, 0 frames over 16.7 ms)
  and CSS transform + opacity in a transparent chrome view (W: median 16.00 ms, p95 17.00 ms; rAF timestamps have 1 ms resolution). Tab switch fades the
  incoming page widget with `set_opacity` (150 ms). WebKitGTK reads `prefers-reduced-motion` true after `gtk-enable-animations=false` (observed, not read in source).
  0 keystrokes lost under openbox. W costs +29 MB RSS. Prototype on the unmerged branch `spike/m3-motion`. Details: `design-spike/c4-motion.md`.

## 2026-12-17 — Design spike, combined measurement (#864)

- Prototype branch `spike/m3-all` at `aec40502235e7e5d1d95deb5780f195e97d77b74` (card, tint, gradient, compact, motion, font in one binary). `tools/design-spike/all.sh` prints startup (3 programs), RSS on/off, checks and screenshots.
- Combined startup 277 ms (vigie-shell 271 ms on another page, no effect 283 ms on the same page), RSS 660 MB vs 675 MB without effects (same page and screen). C1/C2 pass; C3 passes with font, but with motion 3 checks of the chosen mechanism fail (rapid shortcut presses, chrome height after a resize); the earlier label filter hid two of them. `capture.sh` needs #874. Details: `design-spike/combined.md`.

## 2026-12-17 — Bundled font facts (#889)

- Prototype branch `spike/886-font` at `76e52983c22a51104768d51638007da3ad6b2b2a`. Under the product CSP, WebKitGTK 2.54.3 blocks a `data:` `@font-face`; `font-src data:` loads it, pixels equal a reference render. WOFF2 from `data:` loads. Subset (a) WOFF2: Regular 37,232 and Bold 38,176 base64 chars (fonttools 4.69.1, brotli 1.2.1 needed for WOFF2; outputs reproducible). 0 `AF_INET` in 30 s. `⚠` U+26A0 in `chrome.html` is outside range (a). Details: `design-system/font.md`.
## 2026-12-16 — Design spike C5, bundled font in the chrome (#862, epic #856)

- Chrome font through `@font-face` with a base64 `data:` URL in the `with_html` content: loaded, pixels equal a reference render of the same
  font (Inter, OFL 1.1), 0 `AF_INET`/`AF_INET6` connects in 30 s under `strace -f` (positive control seen). A custom protocol also works but breaks
  ADR-0006; `file://` does not load from `with_html` content. Missing or corrupt file: system fallback, text drawn. RSS about +15 to +19 MB, startup unchanged.
  Prototype on the unmerged branch `spike/m3-font`. Details: `design-spike/c5-font.md`.

## 2026-12-16 — Design spike baseline (#858, epic #856)

- Prototype of today's layout (one `gtk::Fixed`, 300 px chrome view + page view, wry 0.58.2 / tao 0.38.0, WebKitGTK 2.54.3) on
  the unmerged branch `spike/m3-design`. Startup median 294 ms (prototype) vs 272 ms (`vigie-shell`), RSS 663 vs 690 MB, both under
  Xvfb. Pixels read from the X server by `tools/design-spike/pixel.sh`. Details: `design-spike/baseline.md`.

## 2026-12-16 — Screenshot procedure for PRs (#859)

- `tools/screenshots/{capture,publish}.sh`: window capture under Xvfb, publication to the orphan branch `screenshots`.
  Procedure and guards: `design-spike/screenshots.md`.

## 2026-12-16 — Design spike C1/C2, card and background (#860)

- Prototype branch `spike/m3-card` at `c6b96a37ce4541d53f8d1a34b0d8de44be2b0f7b`. Rounded page view: GTK CSS `border-radius` and a cairo clip in the
  parent's `draw` do not clip a WebKitGTK 2.54.3 view; `ensure_native()` + `shape_combine_region` (X11 Shape) does. No RGBA visual or compositor needed.
- Tint/gradient: `draw` handler of the parent `gtk::Fixed`. Startup 293 ms and RSS ~655 MB with or without effects (noise). Details: `design-spike/c1-c2-card.md`.

## 2026-12-16 — Design spike C3, compact mode (#861)

- Prototype branch `spike/m3-compact` at `b9e9ce8a9a2514b314f21c65d108cf7901876c41`. Chrome over the page: one `gtk::Fixed`, chrome re-added to the container on show (on wry 0.58.2, with the chrome built below the page, `set_visible(true)` alone did not raise it, on a first show and on show-hide-show; §5 measured the opposite on 0.57.3, cause not established), 24/24 keystrokes reach the clicked view under openbox, a hostile page cannot cover the chrome. A `gtk::Overlay` works only with `pass_through = true` (otherwise page clicks are lost).
- No startup/RSS cost vs #858. Details and what is not verified (Wayland, compositor, `Layout` host): `design-spike/c3-compact.md`.

## 2026-12-11 — LLM measurements, part 2 (#243)

- Release `c628176`: witness key in 0 outputs/files (3 real 401s, fake Ollama success, DNS failure); 8 broken-stream cases end
  typed, no panic; cancel seen in < 0.01 ms (test-level, not socket teardown); startup median 270 ms; coverage of the AI
  port, use case and domain types 99.6 %. the old "title readable: yes" result of row 112 (title after a web process crash) no longer reproduces (it now fails): #667.
  Not verified: Ollama `RemoteHost`, Ollama < v0.18.0. Details: `moteur/vigie-shell-mesures.md` §11.

## 2026-12-11 — AI send path network measurements (#243, part 1)

- Release at `8b8b4c0`: M1, M2, M4, M9 pass (0 provider connects at startup and for 60 s, only the provider's host on 443 per send,
  0 connections to a proxy, 0 network connections with no key). Remote sends reached the real hosts (`InvalidKey`); Ollama is a fake.
  Details: `moteur/vigie-shell-mesures.md` §11. Remaining rows (M3, M5-M8) in a second PR.
- `vigie-adapter-llm` ignores `HTTPS_PROXY` by design, so the M4 proxy never sees a connection.

## 2026-12-10 — weekly watch

Toolchain
- `rustc 1.100.1 (2026-11-25)` / `cargo 1.100.1` = current stable (`channel-rust-stable.toml`, `[pkg.rustc]` version
  `1.100.1 (20ddd0171 2026-11-25)`). `RELEASES.md` (rust-lang/rust master) has no entry above 1.100.1. No new edition.
  1.101 expected ~2026-12-24 by the 6-week cycle (assumption, not verified).

Direct dependencies (crates.io API `versions`, non-yanked, checked 2026-12-10)
- At latest, nothing to do: thiserror 2.0.21, url 2.5.9, proptest 1.12.0, rustix 1.1.6, toml 1.2.3, wry 0.58.2, tao 0.38.0,
  gtk/gdkx11 0.19.0, sha2 0.11.3, base64 0.23.1, signal-hook 0.4.6, keyring-core 1.1.0,
  zbus-secret-service-keyring-store 1.0.1, rustls 0.23.48, rustls-native-certs 0.8.5, libc 0.2.191
  (libc 1.0.0-alpha.* is a pre-release, ignored).
- Correction to the 2026-12-03 entry: serde 1.0.229 is yanked; the lock stays on 1.0.228. serde 1.0.230 (2026-12-08) becomes
  eligible 2026-12-15: already tracked by #596.
- serde_json 1.0.157 (2026-12-07) is in `Cargo.lock` but is under 7 days old (eligible 2026-12-14); no security advisory
  checked (not verified).
- Held (< 7 days): rusqlite 0.44.0 (2026-12-10, 0.x minor bump from 0.43.0), ureq 3.6.0 (2026-12-05, eligible 2026-12-12),
  webkit2gtk 3.1.0 (2026-12-02, eligible 2026-12-09, already in the lock).
- Major gap: secret-service 6.0.0 (2026-11-22) vs 5.2.0 pinned; blocked by the store on v5, tracked by #509.
- cargo_metadata 0.23.1: last release 2025-11-12 (~13 months, above the 12-month threshold). Repository
  `oli-obk/cargo_metadata` not archived, last push 2026-04-10 (GitHub API). No deprecation notice found. Dev tooling only
  (xtask). Watch, no action.

Plugins (`factory/plugins.lock`, GitHub releases + git tag APIs)
- ponytail v5.3.3, ECC v2.2.3, mattpocock/skills v1.3.2, hallmark (`04977e1`): still the latest / HEAD equals the pin.
- impeccable: pin `skill-v4.10.0`. Eligible now: `skill-v4.13.1` (2026-12-02) -> commit
  `1fa36c1d1b478d7bb3bc8ec51c9a5e94ce2e7b61` (annotated tag `e5ef4aaf…` dereferenced). `skill-v4.13.2` (2026-12-03)
  is eligible after 2026-12-10 19:48Z.
- caveman: pin v4.1.0. `v4.2.0` -> commit `70f4f34e…` (see #307). `v5.0.0` (2026-11-29) and `v5.1.0` (2026-11-30) are now
  past the delay but are a major bump (new compression runtime, per the v5.0.0 release notes): needs its own story.
- security-audit: pin `c1c8a8c`; `main` HEAD is `b76cf16` (2026-12-09, "Rebuild the skill around a scripted unit review"),
  < 7 days, held.
- Action: comment on #307 (impeccable v4.13.1 now the eligible target).

## 2026-12-03 — weekly watch

Toolchain
- `rustc 1.100.1 (2026-11-25)` / `cargo 1.100.1` = current stable: `channel-rust-stable.toml`
  (`[pkg.rustc]` version `1.100.1 (20ddd0171 2026-11-25)`). Corrects the 2026-11-26 note: 1.100.1 is now published.
- 1.100.1 (`RELEASES.md`): only a fix for an `Iterator` (const) inference regression. No new edition,
  no 1.101 yet (not verified: expected ~2026-12-24 from the 6-week cycle, an assumption).
- `rust-toolchain.toml` floats on `stable`; Docker `rust:1-trixie` last updated 2026-12-03 (Docker Hub API).
  Node: `node:26-trixie-slim`; latest LTS per `nodejs.org/dist/index.json` is v26.14.0 (2026-11-30).

Direct dependencies (crates.io API `versions`, `Cargo.lock`)
- At latest, none yanked: thiserror 2.0.21, serde 1.0.229, serde_json 1.0.154, url 2.5.9, toml 1.2.3,
  rusqlite 0.43.0, keyring-core 1.1.0, signal-hook 0.4.6, zbus-secret-service-keyring-store 1.0.1.
  `Cargo.toml` still says `toml = "1.2.2"` (lock has 1.2.3): consistent.
- Linux UI stack, pinned with `=` (0.x minor gap): wry 0.57.4 -> 0.58.2 (2026-11-26, eligible; 0.58.1 is yanked),
  tao 0.37.3 -> 0.38.0 (2026-11-24), gtk/gdkx11 0.18.2 -> 0.19.0 (2026-09-08), webkit2gtk 2.0.2 -> 3.0.0 (2026-11-19;
  3.1.0 is 2026-12-02, too recent). wry CHANGELOG 0.58.0: "Breaking change: On Linux, updated `gtk` and `gdkx11`
  to 0.19, `webkit2gtk` ... to 3 ... `tao` and any other GTK crates you use must be updated to the matching versions";
  MSRV 1.92. 0.58.0 also changes `gtk::Fixed` bounds/reparent behaviour; 0.58.2 fixes on Linux X11 "dropping a webview
  created with `WebViewBuilder::build` destroying the window". Must move as one set. Not verified: that tao 0.38.0
  depends on gtk 0.19 (dependency query failed), nor the effect on our code.
- cargo_metadata 0.23.1: last release 2025-11-12, ~12.7 months, above the 12-month threshold. Still the latest, not
  yanked, no deprecation notice observed (not verified on the repository). Dev tooling only (xtask).

Plugins (`factory/plugins.lock`, GitHub releases API)
- ponytail v5.3.3, ECC v2.2.3, mattpocock/skills v1.3.2: still the latest release.
- hallmark (`04977e1`) and security-audit (`c1c8a8c`): HEAD of `main` identical to the pin.
- impeccable: pin `skill-v4.10.0`. Releases `skill-v4.11.0` (2026-11-24), `skill-v4.11.1` (2026-11-26, eligible) ->
  commit `2fc5e1459efbbf06d92c7306517c286bf12490cf`; v4.12.0/v4.12.1/v4.13.0/v4.13.1 are < 7 days, held.
- caveman: pin v4.1.0. `v4.2.0` (2026-11-22, eligible) -> commit `70f4f34e834893ea9af9f4fc6022266bd56d18b1`
  (annotated tag dereferenced). `v5.0.0` (2026-11-29) and `v5.1.0` (2026-11-30) are < 7 days and a major bump, held.

## 2026-12-02 — LLM wire facts (#233, ADR-0010)

- Key echo, live with a witness key: Anthropic and Mistral 401 **bodies** contain no part of it (header values: not
  verified); **OpenAI echoes a masked
  form** (first 8 and last 4 characters) in the 401 body, and base64 of the body in the `x-error-json` header.
- Mistral: host `https://api.mistral.ai`, `Authorization: Bearer`, auth error body `{"detail":"…"}`. Ollama (tag
  v0.40.19): default `127.0.0.1:11434`, errors `{"error":"…"}`, 404 for an unknown model, a mid-stream error is an extra
  NDJSON line, the stream ends at `done:true`. Anthropic `anthropic-version: 2026-10-21` still current; the 400 spend
  limit has no distinguishing `error.type` (maps to `Rejected`).
- **Ollama cloud/remote models leave the machine**: a `:cloud` model name (or a local model with `RemoteHost`) is
  proxied by `/api/chat` to ollama.com, so a loopback endpoint does not guarantee a local conversation, and 401/403/502
  can happen. Recommendation for #236/#241: reject the `:cloud` suffix in `ModelName` for Ollama, or ask the architect.
  Source: `server/routes.go` l. 3080-3089, `server/model_resolver.go`, `server/cloud_proxy.go` (row L8).
- Default models: `gpt-6-luna`, `mistral-small-2603`, `gemma3:4b`. Not verified: OpenAI and Mistral unknown-model,
  too-large and mid-stream error shapes. Details: `llm/wire-facts.md`.

## 2026-12-02 — keychain measurements (#210)

- gnome-keyring in the container: `gnome-keyring-daemon --unlock --components=secrets` (password on stdin) under
  `dbus-run-session` creates and unlocks the `login` collection, which the `default` alias points to; one daemon
  serves `org.freedesktop.secrets`. Wait for `Locked = false` before the first call (a racing `secret-tool` makes D-Bus
  activate a second instance). Locked: `Service.Lock` over D-Bus (prompt is a real `gcr-prompter` window, cancellable
  by XTest) or a daemon started without `--unlock` (no `login` collection, prompt cannot show).
- `vigie-shell` release at `eb3f3f4`: witness key 0 occurrences after set/replace/remove; keychain readback correct;
  0 `AF_INET`/`AF_INET6` in 60 s (navigation alone and set/replace/remove cycles, 3 keys at startup); median startup
  283 ms (3 keys) and 284 ms (keychain absent); no panic in absent, locked, refused-prompt, no-unlock and invalid-entry
  cases; `vigie-app` key use cases 100 % line coverage. Criterion not met: exit code 0 (X close request not honoured
  without a window manager, SIGTERM gives 143; cause not verified), bug #229. Details: `moteur/vigie-shell-mesures.md` §10.
- `secret-tool` refuses non-UTF-8 secrets ("password not valid UTF-8").

## 2026-12-01 — keychain crates for epic #199 (ADR-0009)

- `keyring` 4.2.0 (2026-08-29) caches the platform store in a `LazyLock`: a Secret Service absent
  at first use stays absent for the process. `keyring-core` 1.1.0 (2026-11-20) +
  `zbus-secret-service-keyring-store` 1.0.1 (2026-08-15) let the caller build and retry its own store.
- `keyring_core::Error::{BadEncoding, BadDataFormat}` carry the raw secret bytes and derive `Debug`:
  never format these errors.
- Locked / prompt dismissed → `NoStorageAccess`; other failures → `PlatformFailure`; unlock prompts
  block the calling thread with no timeout. Pure Rust tree (zbus 5.19.0 on async-io), 57 new crates,
  licences allowed by `deny.toml`. Details and line references: ADR-0009, facts K1-K11.

## 2026-12-01 — history measurements on `vigie-shell` (story #169)

All thresholds of epic #155 met on `target/release/vigie-shell` (7f5a1d7), WebKitGTK 2.54.3, `rusqlite` 0.43.0:
startup with 10,000 entries median 295 ms; search median 2.2 ms; `record_visit` p95 5.4 ms; 0 extra
`AF_INET`/`AF_INET6` call with the panel; witness URL 0 occurrences after "Clear all"; modes `0600`/`0700`; no panic on
absent, corrupt, locked or read-only database. Disk full not measured. Commands and raw results:
`moteur/vigie-shell-mesures.md` §9.

## 2026-12-01 — local history, SQLite (epic #155)

- `rusqlite` 0.43.0 (2026-11-15, MIT, MSRV 1.89) → `libsqlite3-sys` 0.40.0, bundled SQLite 3.54.1. The default
  feature `ffi-sqlite-wasm-rs` only applies to `wasm32-unknown-unknown`.
- `PRAGMA secure_delete = ON`: 0 occurrences of a marker URL after deletion and closing; without it, 1 to 2.
- The journal and the WAL inherit the permissions of the database file; creating the file as `0600` before SQLite is enough.
- The `Display` of a rusqlite `CannotOpen` error contains the path: never propagate it.
- `url` keeps `user:pass@` in `as_str()`. Details: `historique/sqlite.md`, ADR-0008.

## 2026-12-01 — URL bar measurements (#129)

- `vigie-shell` release at commit `9a52128`: 0 `AF_INET`/`AF_INET6` connections during 60 s of typing without Enter and during the
  search without `config.toml`; median startup 283 ms (10 runs). Details: `moteur/vigie-shell-mesures.md` §8.
- XTest: remapping a free key (`XChangeKeyboardMapping`, keycode 255) avoids handling Shift and the keyboard layout to type `â`, `?`, `:`.

## 2026-11-30 — URL bar: `uri` notification and keyboard focus between views (story #119)

Measured under Xvfb (WebKitGTK 2.54.3, wry 0.57.3, tao 0.37.3), details and commands in `docs/knowledge/moteur/barre-url.md`:
`connect_uri_notify` fires once, with the new URL, on `pushState`, `replaceState`, `#fragment` and
Back/Forward within the same document, but is **not** to be followed on its own for loads: for a host `load_url` with a slow server, it fires
**before `Started`, 2.5 s before `Committed`** (the old page stays displayed); for a navigation by the page, it coincides
with `Committed` (proposed rule: the notification for the same document, `Committed` for loads);
an XTest click in a test `<input>` (`with_html`, not `chrome.html`) of either view gives keyboard focus to that view, without
`WebView::focus()` on the host side; 60 s of typing in that same `<input>`: 0 `AF_INET*` `connect`, with or without
`set_enable_dns_prefetching(false)`. `document.hasFocus()` is `false` without a window manager: do not rely on it.
Not verified: first load, redirects, Back/Forward between documents, a real window manager.

## 2026-11-30 — interface view under WebKitGTK 2.54.3 / wry 0.57.3 (story #87)

Measured under Xvfb, details and commands in `docs/knowledge/moteur/interface.md`: `with_html` loads `about:blank`
(origin `null`), the navigation handler receives only one call there ("first call allowed" rule); `evaluate_script`
runs under `script-src 'none'` and a `fetch`/`<img>` it creates is blocked (0 `AF_INET*` `connect`); the
`serde_json` literal with U+2028/U+2029/`</script>` runs and renders the exact string; `set_visible` switches in 0.48 ms
(median, n = 20) and the first `draw` follows at 11.40 ms; the x = 313 offset and the black view at 150 px come from
the missing `size_allocate` at creation (fixed by a `set_bounds` after `build_as_child`); `with_visible(false)`
does not hide the X window. Differences from ADR-0006 reported on #84.

## 2026-11-26 — engine spike: interface toolkits (webview chrome or native Rust UI)

Sources: `R` = `/usr/local/cargo/registry/src/index.crates.io-1949cf8c6b5b557f/`. Versions and dates: `cargo info`
and the `crates.io/api/v1/crates/<crate>/versions` API (`created_at` date, `yanked` field). 7-day threshold:
published on 2026-11-19 at the latest. Nothing was compiled or run: everything was read.
wry reference: **0.57.3** (2026-11-18, 8 days), as requested. `cargo info wry` gives today
0.58.2 (published today, so not eligible); 0.58.1 is yanked; 0.58.0 dates from 2026-11-25 (not yanked,
MSRV 1.92 against 1.85 in 0.57.x, crates.io API); 0.57.4 dates from 2026-11-25. Not evaluated here.
Allowed licences (`deny.toml`, `[licenses] allow`): MIT, Apache-2.0 (± LLVM-exception), BSD-2/3-Clause,
ISC, MPL-2.0, Unicode-3.0, Zlib. The MSRV criterion only applies to the top-level crate (`rust-version` in
its `Cargo.toml`); that of the transitive dependencies was not recorded.
Choice of the three candidates: egui/eframe, iced, Slint. Not examined: gtk4 (MIT, 0.11.5, MSRV 1.92 according to
`cargo info`), which would add GTK 4 next to the GTK 3 that wry requires on Linux, Xilem, Dioxus-native, etc.

### Option (B) — native Rust UI: three candidates

wry constraint (`R/wry-0.57.3/src/lib.rs` l. 1573): `build_as_child<W: HasWindowHandle>(self, window: &'a W)`,
`raw-window-handle` **0.6** with `std` (`Cargo.toml` l. 149-151). On Linux (doc l. 1558-1566): X11
only (panics outside X11: see the entry "2026-11-26 — engine spike: network settings and process
model", bullet "Multiple views"); `gtk::init` and `gtk::main_iteration_do` with the event
loop; no automatic resizing, call `WebView::set_bounds` (l. 1539, doc of `build`). Wayland+X11 alternative cited by the docs: `build_gtk` with `gtk::Fixed`.
`W` is implicitly `Sized`, but `impl<H: HasWindowHandle + ?Sized> HasWindowHandle for &H`
(`R/raw-window-handle-0.6.2/src/borrowed.rs` l. 166): `build_as_child(&w)` with `w: &dyn Window` gives
`W = &dyn Window`, which is `Sized`. No adapter is needed (read, not compiled).

| | eframe 0.37.0 | iced 0.14.0 | Slint 1.19.0 (1.19.1 not eligible) |
|---|---|---|---|
| Published | 2026-10-15 (42 d) | 2025-12-07 (354 d) | 1.19.0: 2026-11-16 (10 d); 1.19.1: 2026-11-24 (2 d), not eligible |
| Licence | Top-level: `MIT OR Apache-2.0`. Allowed without `default_fonts` (see "Licence condition") | Top-level: `MIT`. Transitive licences: **not verified** | `GPL-3.0-only OR LicenseRef-Slint-Royalty-free-2.0 OR LicenseRef-Slint-Software-3.0` (crates.io `license` field of 1.19.0, identical in 1.19.1): **eliminated (licence)** |
| MSRV (top-level crate) | 1.95 | 1.88 | 1.95 (crates.io `rust_version` field of 1.19.0) |
| `raw-window-handle` | 0.6.2, `eframe-0.37.0/Cargo.toml` l. 169-170 | 0.6, `iced_runtime-0.14.0/Cargo.toml` l. 57-58 | 0.6 behind the `raw-window-handle-06` feature, absent from `default` (`slint-1.19.1/Cargo.toml.orig` l. 95-97; 1.19.0 not read) |
| `HasWindowHandle` | **implemented directly**: `impl HasWindowHandle for Frame` (`eframe-0.37.0/src/epi.rs` l. 750) and for `CreationContext` (l. 101) | not on an application type: `window::run(id, f: impl FnOnce(&dyn Window) -> T + Send + 'static)` (`iced_runtime-0.14.0/src/window.rs` l. 463-466), `trait Window: HasWindowHandle + HasDisplayHandle` (l. 196) | `slint::WindowHandle: HasWindowHandle` (`i-slint-core-1.19.1/api.rs` l. 412-419; 1.19.0 not read) |
| X11 | `x11` feature l. 113-121 of `eframe-0.37.0/Cargo.toml`, in `default` (`cargo info`) | `x11` and `wayland` in `default` (`cargo info`) | not examined (eliminated) |
| GTK initialised | **not verified** (no eframe code touches GTK) | same | not examined |
| CEF child view | **not examined** (no reading of `cef` for this criterion) | not examined | not examined (eliminated) |
| Public example with a child web view | none: `emilk/egui/examples` (GitHub API) contains none: "not verified" | none in `iced-rs/iced/examples`: "not verified" | none in `slint-ui/slint/examples`: "not verified" |

Related facts:
- The examples `wry-0.57.3/examples/winit.rs` (l. 22-24 `build_as_child(&window)`, l. 57-67 `gtk::main_iteration_do`,
  l. 84 `gtk::init()`) and `multiwebview.rs` (l. 29-62: four `build_as_child` in one window) show the pattern
  with winit 0.30 (`wry` dev-dependency `winit = "0.30"`). `egui-winit-0.37.0` depends on `winit` 0.30.13
  (`Cargo.toml` l. 133-134), iced_winit 0.14.1 on `winit` 0.30 with `rwh_06` (`Cargo.toml` l. 91-93). Same
  winit family, but **no toolkit + wry combination was compiled**: not verified.
- iced: `window::run` requires `Send + 'static` and returns the result through `Task<T>` with `T: Send`. A
  `wry::WebView` wraps GTK objects; I did not prove by compiling that it is `!Send`
  (no `unsafe impl Send` for `WebView` in `lib.rs`, only `RequestAsyncResponder` l. 446 has one). If that is
  the case, it must be built inside the closure and stored in a `thread_local`. Not verified, but it is
  friction that eframe does not have (`Frame` can be used directly, without going through a `Send` closure).
  This fallback also assumes that the `window::run` closure runs on the thread where `gtk::init` was called
  (wry doc l. 1569-1572): **not verified: execution thread of `window::run` in `iced_winit`.**
- Wayland: `build_as_child` does not work there (doc l. 1558-1559). eframe and iced enable Wayland by default
  (eframe: `default` l. 61-72 of `Cargo.toml`, which contains `wayland` **and** `winit/default`, whose
  `default` enables `wayland`: `winit-0.30.13/Cargo.toml` l. 73-79; iced: `default`); Slint not examined.
  Disabling the `wayland` feature therefore does not prevent Wayland: GDK picks its backend on its own, and wry
  panics (`webkitgtk/mod.rs` l. 158, `downcast_ref::<X11Display>().unwrap()`). Leads, **all not
  verified**: on the eframe side, `NativeOptions::event_loop_builder` (`eframe-0.37.0/src/epi.rs` l. 354) with
  `EventLoopBuilderExtX11::with_x11` (`winit-0.30.13/src/platform/x11.rs` l. 116); on the GDK side, force the
  X11 backend before `gtk::init` (e.g. `GDK_BACKEND=x11`).
- wry example `winit.rs` l. 84-91: after `gtk::init()`, it checks `is_wayland()` then calls
  `winit::platform::x11::register_xlib_error_hook` to ignore X error code 170. The eframe
  prototype must decide whether it needs it: not verified.

### Option (A) — webview chrome: interface / page isolation

wry 0.57.3 API (`src/lib.rs`):
- `with_ipc_handler` (l. 1177): receives `window.ipc.postMessage(..)` messages. On Linux, the JS
  channel only exists if the handler is provided: `src/webkitgtk/mod.rs` l. 314-316 (`ipc_enabled = ipc_handler.is_some()`,
  `attach_ipc_handler` only if `Some`), l. 731-758, `register_script_message_handler("ipc")` l. 757; l. 351-352: `window.ipc` is injected
  (`w.init(..)`) only if `ipc_enabled`, which is the proof that there is no bridge without a handler).
  Therefore: **only the interface view receives `with_ipc_handler`**; page views are built without it
  (`ipc_handler: None` by default, l. 865) and do not have this bridge under WebKitGTK. Verified for WebKitGTK;
  WebView2 and WKWebView: not read.
- Page events without JS: Rust callbacks set on each page view, `with_navigation_handler`
  (l. 1309, `Fn(String) -> bool`, can refuse; see the pattern below for the interface view), `with_on_page_load_handler` (l. 1448),
  `with_document_title_changed_handler` (l. 1426), `with_new_window_req_handler` (l. 1407),
  `with_download_started_handler` (l. 1362). They run on the Rust side, in the host process.
- Rust to interface: `WebView::evaluate_script` (l. 2103) on the **interface view only**.
  No `with_initialization_script` (l. 1011) on page views: the page has no injected script.
- Loading the interface: `with_custom_protocol` (l. 1076) serves the local HTML/CSS; no remote URL.
- Pattern: page → (Rust callbacks) → application state → `evaluate_script` → interface view;
  interface → `ipc_handler` → typed Rust commands (validate each message: untrusted data) → actions
  on the page `WebView`s (`load_url`, `set_bounds`). The page never sees `window.ipc` as long as the
  conditions below hold.
- Same Linux limitation as (B) (see above).

Isolation conditions (interface view):
1. **Navigation**: `window.ipc` is injected by `init(.., true)` (`mod.rs` l. 351-352), i.e.
   `UserContentInjectedFrames::TopFrame` (l. 832-833): only the top-level documents of this view.
   A followed link or redirect would hand the bridge to a remote document. The interface view therefore gets a
   `with_navigation_handler` (l. 1309) that refuses everything that is not its custom scheme.
2. **IPC origin**: the `Request` carries `webview.uri()` (`mod.rs` l. 745), the top-level URI **of the
   view**, not that of the sending frame. The handler's origin check therefore only protects what (1) already
   covers. The `ipc` handler is registered on the `UserContentManager` (l. 757), not on a frame.
3. **No iframe** in the interface (e.g. CSP `frame-src 'none'`, not verified): a remote sub-frame
   calling `window.webkit.messageHandlers.ipc.postMessage` directly would pass check (2).
   **Not verified: access of a sub-frame to `window.webkit.messageHandlers.ipc` under WebKitGTK.**
4. **Its own `WebContext`**: `with_custom_protocol` registers on the **`WebContext`**, not on the view
   (`webkitgtk/mod.rs` l. 381 `web_context.register_uri_scheme`; `webkitgtk/web_context.rs` l. 130-144
   `register_uri_scheme_as_secure`). Without `new_with_web_context`, each view gets a fresh context
   (`mod.rs` l. 263-268). The interface view must have its own `WebContext`, never shared with the
   pages, otherwise a page can request the interface's scheme (actual reachability: not verified).

Not verified: that a page script cannot reach the interface view (separate views, so no
origin sharing expected; not tested).

### Recommendation

Prototype **(B) with eframe 0.37.0**. Verified reasons: the only candidate that is both eligible (MSRV 1.95 ≤ 1.100, 42-day-old release, the more recent of the two eligible ones) and whose `Frame` implements
`HasWindowHandle` (`epi.rs` l. 750): `build_as_child(&frame)` works without an adapter (read, not compiled). iced is eligible but
has had no release of the `iced` crate for 354 days (`iced_winit` 0.14.1: 2026-09-13) and has no type carrying the handle (`Send` closure). Slint is eliminated (licence).
**Licence condition**: eframe's `default` (`Cargo.toml` l. 61-72) contains `default_fonts` → `egui/default_fonts`
(`egui-0.37.0/Cargo.toml` l. 63) → `epaint_default_fonts` (`epaint-0.37.0/Cargo.toml` l. 64), licensed
`(MIT OR Apache-2.0) AND OFL-1.1 AND Ubuntu-font-1.0` (`epaint_default_fonts-0.37.0/Cargo.toml` l. 46).
OFL-1.1 and Ubuntu-font-1.0 are not in the `deny.toml` `allow` list, with no exception: `cargo deny` rejects them.
Two ways: (a) a `type:chore` `area:factory` issue to the board to widen `deny.toml`; (b) `default-features = false`,
which also removes `wgpu`, `x11`, `winit/default` and `system_fonts`: re-enable `x11`, `wgpu` or `glow`
(`NativeOptions::event_loop_builder` and `create_native` only exist under
`cfg(any(feature = "glow", feature = "wgpu_no_default_features"))`, `epi.rs` l. 353-354, `lib.rs` l. 375-376),
and a font source: `system_fonts` (`Cargo.toml` l. 92), or an embedded font under a licence in `allow`.
Without a font, `MissingGlyphPolicy` is `Tofu` by default (`epaint-0.37.0/src/text/fonts.rs` l. 57-61) and eframe
installs `MissingSystemFontsWarning` (`src/native/epi_integration.rs` l. 151-165, 262-263). Transitive licences
of these features: **not verified**. `deny.toml` has `[graph] all-features = true`: the condition must hold for
all the workspace's features, none of which may pass on `eframe/default` or `default_fonts`.
The prototype must settle the unverified points: X11 forced under a Wayland session, `gtk::init` +
`main_iteration_do` from the eframe loop (also try `eframe::create_native`, `eframe-0.37.0/src/lib.rs`
l. 376, with its own winit loop like the wry example; otherwise `main_iteration_do` in `ui()` is not called
when the window is idle: not verified), `set_bounds` on every resize, keyboard input between
the child web view and egui. If it fails, fallback: (A), whose isolation is described above.

## 2026-11-26 — engine spike: network settings and process model (wry 0.57.3, cef 156.7.0)

Sources: `R` = `$CARGO_HOME/registry/src/index.crates.io-1949cf8c6b5b557f/` (here
`/usr/local/cargo/registry/src/…`). Crates read: `wry-0.57.3` (bytes identical to the `.crate` downloaded
from static.crates.io, `diff -rq`: only `.cargo-ok` differs), `webkit2gtk-2.0.2` (version required by
`wry-0.57.3/Cargo.toml` l. 221, with the `v2_38` feature, l. 222; `v2_40` only with the wry feature
`linux-body`, l. 52-53, absent from `default`, l. 47-50), `cef-156.7.0+156.0.31`,
`cef-dll-sys-156.7.0+156.0.31`. Nothing was run: everything was read, nothing is "measured".
`tao 0.37.3` was not read (no question requires it).
The doc comments of `webkit2gtk-2.0.2` are empty: the semantics come from the official WebKitGTK
documentation, `stable` page (displayed version **2.42.5**, `webkitgtk.org/reference/webkit2gtk/stable/`).
The version targeted by wry is the `v2_38` API: any finding drawn from that page is "doc 2.42.5, not
verified for 2.38" (CA2). It is not necessarily the version installed on the user's machine: to
re-check with `pkg-config`.

### Q1 — WebKitGTK (Linux)
- Access to the WebKitGTK `WebView`: `WebViewExtUnix::webview()` → `webkit2gtk::WebView`
  (`R/wry-0.57.3/src/lib.rs`: trait `WebViewExtUnix` l. 2414, `fn webview` l. 2430, impl l. 2447). Every setting below therefore goes through it,
  after `build_gtk`/`build_as_child`. `WebViewBuilder` exposes none of these settings.
  But the build already loads the page: `src/webkitgtk/mod.rs` l. 385-389 (`web_context.load_uri(…)` if
  `attributes.url`, otherwise `load_html`). Settings set after the build may leave the first page
  with WebKit's defaults (`load_uri` may be asynchronous: not verified; not measured). Lead: build without `with_url`/`with_html`, set the settings through
  `webview()`, then `load_url`. Actual order: **not measured.**
- What wry already does (`src/webkitgtk/mod.rs`): ephemeral context if `with_incognito(true)`
  (l. 259-260, `WebContext::new_ephemeral()`), proxy through `WebsiteDataManager` (l. 271-282),
  `Settings`: webgl, webaudio, page cache, user agent, devtools, JS, `set_enable_back_forward_navigation_gestures`
  (l. 443-444) and, if `attributes.clipboard`, `set_javascript_can_access_clipboard(true)` (l. 447-449)
  (l. 439-465 in total; clipboard access from JS touches Q5).
  Pitfall: with `with_incognito(true)`, the provided `WebContext` is **silently ignored** (`mod.rs` l. 259-263;
  doc `lib.rs` l. 1434 "WebContext will be ignored if incognito is enabled").
  Pitfall: a `with_related_view` view does not call `builder.web_context(…)` (l. 419-423). That view's
  `with_incognito` and `with_proxy_config` are set on a context that is not used
  (l. 259-282 then l. 419-420): they are silently lost (`register_uri_scheme`, l. 381, also goes to that unused context; effect
  on the WebKit side **not verified**). What the related view inherits comes from WebKitGTK,
  docs not read: **not verified.** Matters for "nothing on disk" and for `PageEngine`.
  "Nothing on disk": `WebContext::new(Some(dir))` writes cookies **in plain text** in `dir/cookies`
  (`src/webkitgtk/web_context.rs` l. 42-45, `CookiePersistentStorage::Text`); see also
  `set_persistent_credential_storage_enabled` (`webkit2gtk-2.0.2/src/auto/website_data_manager.rs` l. 606).
  Without `with_web_context` or `with_incognito`, wry takes `WebContext::default()` = `Self::new(None)`
  (`R/wry-0.57.3/src/web_context.rs` l. 97-98): wry provides no `WebsiteDataManager`
  (`src/webkitgtk/web_context.rs` l. 32-50). WebKit's default persistence: **not verified.** **No** setting for
  DNS prefetching, hyperlink auditing, TLS or reports is set: WebKit's defaults apply.
- Existing network settings on the `webkit2gtk-2.0.2` side:
  - `SettingsExt::set_enable_dns_prefetching` (`src/auto/settings.rs` l. 1485). Doc 2.42.5 (not verified for 2.38):
    "prefetch domain names… before the user follows a link". Default: not verified.
  - `SettingsExt::set_enable_hyperlink_auditing` (l. 1549). Doc 2.42.5 (not verified for 2.38): "hyperlink auditing is enabled".
    Default: not verified.
  - `WebContextExt::set_tls_errors_policy` (`src/auto/web_context.rs` l. 688): **deprecated since 2.32**
    (doc 2.42.5, `class.WebContext.html`, not verified for 2.38; the webkit2gtk source also carries
    `#[cfg_attr(feature = "v2_32", deprecated = "Since 2.32")]`, `webkit2gtk-2.0.2/src/auto/web_context.rs`
    l. 685, `fn set_tls_errors_policy` l. 688); `WebsiteDataManagerExt::set_tls_errors_policy`
    (`website_data_manager.rs` l. 618) is to be preferred. Values: `Ignore`/`Fail` (`enums.rs` l. 3616); they only govern how
    invalid certificates are handled; that no traffic is cut is deduced from the names, without docs (`enums.rs` l. 3616-3622): **not verified.** Calling the `WebContextExt` version breaks the
    build: the workspace has `deprecated = "deny"` (`Cargo.toml` l. 27).
  - `WebsiteDataManager` (`website_data_manager.rs`): `is_ephemeral` l. 566 is a read-only **getter**
    (`fn is_ephemeral(&self) -> bool`), not a switch. On the `webkit2gtk` side: `WebsiteDataManager::new_ephemeral()`
    (l. 43), builder `is_ephemeral(self, bool)` (l. 157), `set_itp_enabled` (l. 577), `set_network_proxy_settings`
    (l. 589). **Out of reach of wry 0.57.3 without a fork**: no wry API accepts a `WebsiteDataManager` or a
    `webkit2gtk::WebContext`; `WebContext::new_ephemeral` is `pub(crate)` (`R/wry-0.57.3/src/web_context.rs` l. 54, field `os`
    `pub(crate)` l. 29) and `WebContextImpl::new_ephemeral` (`src/webkitgtk/web_context.rs` l. 54) is in
    `pub(crate) mod webkitgtk` (`lib.rs` l. 371): unreachable. The only public entry point:
    `with_incognito(true)` (`lib.rs` l. 1442), which calls `new_ephemeral` internally (`src/webkitgtk/mod.rs`
    l. 259-260). `with_related_view` loses that incognito (see above).
- Resource prefetching (`<link rel=prefetch>`): no setting found. **Not verified.**
- Online certificate checking (OCSP/CRL) and reports/telemetry: no setting found in the
  source read; the behaviour comes from libsoup/GnuTLS, outside the crates read. **Not verified.**
- The only safe way to say "no uninitiated traffic" is measurement (measurement stories of epic #11).

### Q2 — WebView2 (Windows), "not measured"
- `WebViewBuilderExtWindows::with_additional_browser_args` exists: `R/wry-0.57.3/src/lib.rs` l. 1794
  (declaration), l. 1880-1881 (impl), value stored l. 1753. It lives in `lib.rs`, not in
  `src/webview2/`; it is consumed in `src/webview2/mod.rs` l. 334-367
  (`options.set_additional_browser_arguments`, l. 367).
- wry's default if it is not called (`src/webview2/mod.rs` l. 337):
  `--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection`, plus `--autoplay-policy=…` and
  `--proxy-server=…` depending on the attributes (l. 339-359). **Calling the method replaces the whole default**
  (doc l. 1786-1793): it must be copied over. Webviews with different arguments require different
  data folders (same doc).
- SmartScreen: `msSmartScreenProtection` is already in wry's `--disable-features` list
  (source above). Semantics of the flag on Microsoft's side ("WebView2 features and flags" page,
  URL and runtime version not recorded): **not verified.**
- Updates, crash reports, telemetry: no flag verified. **Not verified.**
- `with_incognito`: InPrivate profile through `SetIsInPrivateModeEnabled` (`src/webview2/mod.rs` l. 449).
  Minimum WebView2 runtime version: 101.0.1210.39, no effect below it (doc `lib.rs` l. 1439).

### Q3 — CEF 156.7.0
- Entry point for switches: `ImplApp::on_before_command_line_processing(&self, process_type:
  Option<&CefString>, command_line: Option<&mut CommandLine>)` —
  `R/cef-156.7.0+156.0.31/src/bindings/x86_64_unknown_linux_gnu.rs` l. 33805. `CommandLine` API:
  `append_switch` (l. 28723), `append_switch_with_value` (l. 28725), `has_switch` (l. 28717).
  C doc (`cef-dll-sys-156.7.0+156.0.31/src/bindings/x86_64_unknown_linux_gnu.rs` l. 30666):
  `process_type` is `NULL` for the browser process; the `CefSettings` values equivalent to a
  switch are set before the call; `command_line_args_disabled` starts with an empty line.
  Modifying the child processes can cause "undefined behavior including crashes".
- Another point: `ImplBrowserProcessHandler::on_before_child_process_launch` (`cef` bindings, l. 29342).
- `Settings` (`cef::Settings`, `cef-156.7.0+156.0.31/src/bindings/x86_64_unknown_linux_gnu.rs` l. 556-589;
  C equivalent `_cef_settings_t`, `cef-dll-sys-…/x86_64_unknown_linux_gnu.rs` l. 17791): `no_sandbox`, `cache_path`, `root_cache_path`,
  `persist_session_cookies`, `command_line_args_disabled`, `accept_language_list`, `disable_signal_handlers`.
  C doc of `cache_path` (`cef-dll-sys-…` doc l. 17810, field l. 17811): empty → "incognito mode", caches in memory,
  nothing profile-specific on disk, **but** "installation-specific data will still be persisted
  in root_cache_path". Doc of `root_cache_path` (doc l. 17812, field l. 17813): if both are empty, default
  directory `~/.config/cef_user_data` on Linux; singleton lock based on that value since CEF 120.
  So "nothing on disk" is not a given: installation data is still written. Rest of the C doc of
  `root_cache_path`: the default is "not recommended in production", several instances on the same folder: "data corruption",
  singleton lock; customise `root_cache_path` and implement `OnAlreadyRunningAppRelaunch` (cef-dll-sys doc l. 17812): to pick up for the CEF prototype.
- Preferences and policies: `cef::Settings.chrome_policy_id` (`cef` l. 584; C doc `cef-dll-sys-…` doc l. 17845, field l. 17846:
  enables Chrome policies through the OS platform/user, e.g. `/etc/opt/chrome/policies` on
  Linux, "Only supported with Chrome style"). Runtime preferences: `ImplPreferenceManager`
  (`has_preference`, `can_set_preference`, `set_preference`, l. 10822-10830 of the `cef` bindings). Names of
  useful preferences or policies (updates, telemetry, Safe Browsing): **not verified**, no
  list read; the C doc of `set_preference` was not read either.
- Chromium switch names (component updates, Safe Browsing, crash reports, domain
  reliability, prefetching, variations): **not verified.** They do not appear in the `cef` crates
  (search for `disable-component-update`, `disable-background-networking`, `no-pings`,
  `disable-domain-reliability`, `disable-field-trial`…: no occurrence), and the Chromium sources
  of version 156 could not be read (`raw.githubusercontent.com`: HTTP 429;
  `chromium.googlesource.com`: 404). To be established in a dedicated story, with the Chromium 156.0.8078.100 source (`cef-dll-sys` bindings l. 39: `CEF_VERSION =
  "156.0.31+ge603d97+chromium-156.0.8078.100"`; 156.0.31 is the CEF version, not the Chromium one).

### Q4 — Process model
- CEF: a renderer crash is reported to the browser process by
  `ImplRequestHandler::on_render_process_terminated(browser, status: TerminationStatus, error_code,
  error_string)` (`cef` l. 27024; C doc `cef-dll-sys` l. 28920: "Called on the browser process UI
  thread when the render process terminates unexpectedly"). Separate render process by default: **not verified**;
  single-process mode exists (C doc of `_cef_request_context_t`, cef-dll-sys l. 24586: "When running in
  single-process mode there is only a single render process (the main process)"). Whether the host survives a
  crash remains **not measured**. Also `on_render_process_unresponsive` (`cef` l. 27014; C doc cef-dll-sys
  l. 28908: 15 s without an input event).
- WebKitGTK: `WebViewExt::connect_web_process_terminated` (`webkit2gtk-2.0.2/src/auto/web_view.rs`
  l. 2853); wry 0.57.3 does not connect it (`grep web_process_terminated src/`: no result),
  it has to go through `WebViewExtUnix::webview()`. Host survival: **not measured**.
  `with_related_view`: "sharing the same web process" (`lib.rs` l. 2048, applied in `webkitgtk/mod.rs`
  l. 419-420): a renderer crash can affect several related views (to keep in mind for `PageEngine`).
- WebView2: wry does not handle the `ProcessFailed` event (`grep ProcessFailed src/`: no result);
  reachable through `WebViewExtWindows::webview() -> ICoreWebView2` (`lib.rs` l. 2351). **Not measured.**

### Q5 — Script isolation
- WebKitGTK: without `with_ipc_handler`, wry registers neither the `ipc` message handler nor `window.ipc`
  (`src/webkitgtk/mod.rs` l. 314-316, 351-352, 757; `ipc_enabled` gates l. 351). WebView2:
  same, `window.ipc` is only set in `attach_ipc_handler` (`src/webview2/mod.rs` l. 516-517, 984-993).
  No wry bridge without `with_ipc_handler`; a registered custom protocol (`register_uri_scheme`,
  `src/webkitgtk/mod.rs` l. 381; WebView2: `add_WebResourceRequested`, `src/webview2/mod.rs` l. 1076) remains a page→host channel through `fetch`. Whether `window.chrome.webview` is exposed by the WebView2 runtime even
  without a handler: **not verified.** `grep -rn IsWebMessageEnabled R/wry-0.57.3/src`: no result,
  so wry does not cut that channel on the runtime side.
- `with_initialization_script` (`lib.rs` l. 1011): WebKitGTK creates `UserScript::new(…, &[], &[])` at
  `UserScriptInjectionTime::Start` (`src/webkitgtk/mod.rs` l. 829-841). Execution world of
  `UserScript::new`: **not verified** (`user_script.rs` l. 20-37 without docs; concluding from the absence of
  `world_name` would be an assumption). `webkit2gtk-2.0.2` does however offer `UserScript::for_world(…, world_name, …)`
  (`src/auto/user_script.rs` l. 44, under `v2_22`, enabled through `v2_38`) and `UserStyleSheet::for_world`
  (`user_style_sheet.rs` l. 44). Possible access: `WebViewExtUnix::webview()` (wry `lib.rs` l. 2430, trait l. 2414) then
  `user_content_manager()` (`webkit2gtk` `web_view.rs` l. 1227). Whether `world_name` creates a truly isolated
  world: **not verified** (WebKitGTK docs not read). WebView2: `AddScriptToExecuteOnDocumentCreated` (`src/webview2/mod.rs` l. 1444);
  page world according to Microsoft's docs: **not verified** (docs not read). On Windows, scripts
  always go into sub-frames (doc `lib.rs` l. 1004 and 1029).
- CEF: absence of a bridge by default **not verified** (no source read proves it). Possible injection point
  on the renderer side: `ImplRenderProcessHandler::on_context_created` (`cef` l. 32690; C doc l. 30458:
  "immediately after the V8 context for a frame has been created"); `Frame::execute_java_script`
  (`cef` l. 7599) also exists. No CEF initialisation script read. `src/wrapper/message_router.rs` provides a message
  router; it is only active if it is installed. Isolated world: **not verified.**

### Q6 — Capabilities for `PageEngine` (wry)
All lines are in `R/wry-0.57.3/src/lib.rs`:
- Title: `with_document_title_changed_handler(impl Fn(String))` l. 1426.
- Load: `with_on_page_load_handler(impl Fn(PageLoadEvent, String))` l. 1448.
- Allowed navigation: `with_navigation_handler(impl Fn(String) -> bool)` l. 1309. Exact scope, WebKitGTK: the built WebView, not popups; a decision only for
  `PolicyDecisionType::NavigationAction` (`src/webkitgtk/mod.rs` l. 563-566, otherwise `return false`); without a URI
  in the request, `false` without a decision (l. 589): WebKit default. WebView2: wired to `add_NavigationStarting`
  only (`src/webview2/mod.rs` l. 781); `grep FrameNavigationStarting src/webview2/mod.rs`: 0, wry does not wire
  `FrameNavigationStarting`. Whether `NavigationStarting` covers iframes: **not verified** (Microsoft docs not read);
  whether sub-frames go through `NavigationAction` on the WebKitGTK side: **not verified** (Linux/Windows difference on iframes unknown).
- New window: `with_new_window_req_handler` l. 1407. Caveat on `NewWindowResponse::Allow`, Linux
  (`src/webkitgtk/mod.rs` l. 518-552): wry itself creates a related view with `WebViewAttributes { ..Default::default() }`
  (l. 537-546): default wry attributes: no navigation handler, no init script. Context (incognito, proxy)
  inherited from the related view on the WebKit side, since `builder.web_context(…)` is not called (l. 419-423): **not verified**
  (touches "nothing on disk" and Q5); 5 `unwrap`s: `toplevel()` l. 520, `downcast::<gtk::ApplicationWindow>()` l. 521,
  `application()` l. 523, panics if the view is not in a `gtk::ApplicationWindow` tied to an
  application; (and `related_webviews.lock().unwrap()` l. 534 and 550); the error of `new_gtk` is swallowed by `.ok()` l. 553
  after `window.show_all()` l. 537: an empty window stays on screen. Windows: `Allow` → `SetHandled(false)` (`src/webview2/mod.rs` l. 874), popup opened by the
  runtime outside wry; exact effect **not verified** (Microsoft docs not read). `PageEngine`: never `Allow`
  (`Create` or `Deny`). Proxy: `with_proxy_config` l. 1460; on Windows, with `with_additional_browser_args`, it is **silently ignored**:
  `--proxy-server` is only added in the `unwrap_or_else` default (`src/webview2/mod.rs` l. 334-362).
- Multiple views: `build_as_child` l. 1573; Linux **X11 only**, Wayland through
  `WebViewBuilderExtUnix::build_gtk` (l. 2041, 2061) with `gtk::Fixed`; `gtk::init` required, the GTK loop must be
  advanced with `gtk::main_iteration_do`; **panics** if `gtk::init` was not called **on the same
  thread** (doc of `build` l. 1541-1544, doc of `build_as_child` l. 1569-1572, doc of `build_gtk` l. 2040). The docs also say "panics if the
  handle is invalid" (l. 1571), but the Linux source differs: `build_as_child` → `new_as_child`
  (l. 1576) → `new_x11` (`src/webkitgtk/mod.rs`: call l. 132, `fn new_x11` l. 144; without the `x11` feature, l. 139:
  `Err(Error::UnsupportedWindowHandle)`): a non-Xlib handle returns
  `Err(Error::UnsupportedWindowHandle)` (l. 150-152), without panicking; two panics
  on Linux: l. 157 `gdk::Display::default()` calls `assert_initialized_main_thread!()`
  (`R/gdk-0.18.2/src/auto/display.rs` l. 301; macro `gdk-0.18.2/src/rt.rs` l. 16-25: "GDK may only be used
  from the main thread" or "GDK has not been initialized"); l. 158
  `gdk_display.downcast_ref::<X11Display>().unwrap()` when the default GDK display is not X11.
  Caveat: wry asks for `gtk = "0.18"` (`wry-0.57.3/Cargo.toml` l. 204-205), gtk-0.18.2 asks for
  `gdk = "0.18"` (l. 74-75); gdk-0.18.2 is the only version in the registry, no Cargo.lock in the repository
  resolves wry: effective version **not verified.** Panic on an invalid handle outside Linux: **not verified.** At runtime, on Linux: `with_on_page_load_handler` → `webview.uri().unwrap()`
  (`src/webkitgtk/mod.rs` l. 491 and 494). At build time: IPC → `.expect("WebView does not have UserContentManager")` (l. 735,
  `attach_ipc_handler` called l. 316 from `new_gtk`, `UserContentManager` always set l. 408). `set_bounds` (l. 2266) only acts on a child or on `build_gtk` + `gtk::Fixed`.
- Consequence: the future `PageEngine` must check that the GDK display is X11 and that `gtk::init` was
  called on this thread before `build_as_child`; validating the handle is not enough (the panic cannot be caught
  in strict Rust: `catch_unwind` forbidden, `clippy.toml` l. 18; `panic = "abort"` in release, `Cargo.toml` l. 85).
- CEF: title `on_title_change` (`cef` l. 17770), URL `on_address_change` (l. 17762), load
  `on_load_start` (l. 21584) / `on_load_end` (l. 21592), navigation `on_before_browse` (l. 26940).
  Multiple views on the CEF side: **not verified.**

### Not verified (summary)
- Q1: defaults of the WebKit settings; OCSP/CRL and reports; `<link rel=prefetch>`; meaning of `Ignore`/`Fail` (TLS);
  asynchronous `load_uri`; order of settings vs first load; inheritance of the context (incognito, proxy) by a
  `with_related_view` view; default persistence without a `WebsiteDataManager`; findings drawn from the 2.42.5 docs (not verified for 2.38).
- Q2: WebView2 flags for updates/crashes/telemetry; semantics of `msSmartScreenProtection`; URL and version of the Microsoft pages.
- Q3: all of CEF's Chromium switches; names of CEF preferences/policies; C doc of `set_preference`.
- Q4: host survival after a renderer crash (3 engines); separate render process by default on the CEF side (single-process mode exists).
- Q5: `window.chrome.webview` without a handler; world of `UserScript::new` and semantics of `world_name` (`for_world`);
  execution world of WebView2 and CEF scripts; CEF default bridge.
- Q6: panic on an invalid handle outside Linux; scope of the navigation handler (coverage of iframes by
  `NavigationStarting` on the WebView2 side and of sub-frames by `NavigationAction` on the WebKitGTK side); WebKit default applied
  to a request without a URI (the absence of a decision is read, l. 589); effect of `Allow` on Windows; CEF multiple views.
- `tao` not read.

## 2026-11-26 — weekly watch

Toolchain
- `rustc 1.100.0 (2026-11-09)` / `cargo 1.100.0` = current stable: `channel-rust-stable.toml`
  (`date = "2026-11-12"`, version `1.100.0`).
- `RELEASES.md` (master branch of rust-lang/rust) announces `1.100.1 (2026-11-27)`, a fix for an
  `Iterator` (const) regression. Not yet published on the stable channel: not verified on the
  installation side, to watch next week.
- 1.100.0: `!` type stabilised, `extern "custom"`, custom allocators (`Allocator`, `Vec::new_in`),
  `bool::toggle`, `str::trim_prefix`/`trim_suffix`, `Box::map`/`Rc::map`/`Arc::map`, `core::mem::DropGuard`.
  None is required by the current code. No new edition.
- Clippy 1.100 (rust-clippy `CHANGELOG.md`): new lints `option_zip_none` (suspicious) and
  `needless_nonzero_get` (complexity), already covered by `clippy::all` = deny. `unwrap_used`:
  `allow-unwrap-in-tests` also applies to integration tests. Nothing to enable.

Direct dependencies (`cargo info` + crates.io API)
- thiserror 2.0.21 (2026-09-23), serde 1.0.229 (2026-07-18), cargo_metadata 0.23.1 (2025-11-12),
  url 2.5.9 (2026-11-20), toml 1.2.3 (2026-11-25): all at the latest version, none yanked,
  no major version gap, no deprecation observed.
- Point of attention: url 2.5.9 (6 days) and toml 1.2.3 (1 day) are more recent than the 7-day
  delay. Latest eligible versions: url 2.5.8, toml 1.2.1 (2026-11-06); toml 1.2.2 is 5 days old.
- cargo_metadata: last release 2025-11-12, i.e. ~12 months. Abandonment threshold to watch.

Plugins (`factory/plugins.lock`, GitHub releases API)
- ponytail v5.3.3, ECC v2.2.3, mattpocock/skills v1.3.2: still the latest release.
- hallmark and security-audit: no release, pin on `main` unchanged (HEAD identical to the pinned SHA).
- impeccable: pin `skill-v4.10.0` (2026-11-18). More recent: `skill-v4.11.0` (2026-11-24),
  `skill-v4.11.1` (2026-11-26), all < 7 days, so noted, not adopted. Eligible: v4.11.0 on 2026-12-01.
- caveman: pin v4.1.0; `v4.2.0` published on 2026-11-22 (4 days), eligible on 2026-11-29.
  Annotated tag `b32e5af2…`: to dereference to the commit before pinning (not done).
- No release older than 7 days pending: no `area:factory` issue.

## 2026-11-26 — initial state (bootstrap)

- Toolchain: `rustc 1.100.0`, `cargo 1.100.0` (image `rust:1-bookworm`).
- Edition 2024, resolver 3.
- Versions resolved through `cargo info`: thiserror 2.0.21, url 2.5.9, cargo_metadata 0.23.1,
  serde 1.0.229, toml 1.2.3.
- `cargo_metadata` 0.23: `Package::name` is a `PackageName` newtype (no longer a `String`),
  `DependencyKind` has a hidden `Unknown` variant. Source: `src/lib.rs`, `src/dependency.rs`.
- Cargo reports unused workspace dependencies (`cargo::unused_workspace_dependencies`).
- Clippy: lint `assert_is_empty` (pedantic) available; `disallowed-types` reports paths that
  cannot be found unless `allow-invalid = true`.

