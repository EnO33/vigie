# Design spike (epic #856) — C4 motion: sidebar slide, tab-switch fade, `prefers-reduced-motion`

Story #863. Throwaway prototype, never merged: branch `spike/m3-motion`, SHA **`58a3c3e2d557af75520544ac6cd33d6e3138bd8c`**
(`spike/m3/`, built on the #861 prototype `b9e9ce8a9a2514b314f21c65d108cf7901876c41`, `Cargo.lock` unchanged, `cargo build --release --locked`).
Scripts: `tools/design-spike/motion.sh`, `motion_test.sh`. Fixture: `fixtures/compact.html` (page `#22AA44`, chrome `#336699`, second tab `#8844CC`).
Same machine and conditions as `baseline.md` (WebKitGTK 2.54.3, `wry =0.58.2`, `gtk =0.19.0`, `tao =0.38.0`, Xvfb 1600x1000, no compositor, no GPU).
Run: `tools/design-spike/motion.sh /workspace/target/m3motion/release/spike-m3 /tmp/c4shots` (about 70 s, exit 0).

## Limit of every figure below

Xvfb has no GPU and no vblank. The GDK frame clock ticks on a software timer (every 16.667 ms here) and WebKit paints in software: the intervals
measure the CPU-side clocks, **not what a monitor would show**. Whether 60 fps holds on real hardware is **not verified**. The optional cross-check with
screen pixels sampled at a fixed rate was **not done**: only the final pixels are read from the X server (`pixel.sh`, never a GTK buffer).

## Verdict

**C4 is feasible with either method; chosen: (G), GTK side, for the slide; GTK widget opacity for the tab switch.**

| | (G) move the chrome widget from a tick callback | (W) CSS `transform` + `opacity` in a transparent chrome view |
|---|---|---|
| Works | yes: 20 in + 20 out, final pixel right every time | yes: same |
| Frame interval (slide, 20 in + 20 out, 200 ms) | median 16.67 ms, p95 16.67 ms, 0 over 16.7 ms, 0 over 33 ms | median 16.00 ms, p95 17.00 ms, 102 over 16.7 ms, 3 over 33 ms |
| Frames per slide | 13 | 13 to 14 |
| Reads `prefers-reduced-motion` | not in the page: decided by GTK (`gtk-enable-animations`) | in the page: `matchMedia` |
| Needs a transparent chrome over the page | no | yes (worked here: see below) |
| Startup / RSS vs baseline | no cost | RSS +29 MB (single sample), no startup cost |

Why (G): steadier intervals in this setup, no change to the chrome view (it keeps its bounds, hidden when out), and no dependence on a transparent view over the
page. Why not (W) despite being the idiomatic web way: the rAF timestamps are whole milliseconds, so 16/17 ms jitter counts as "over 16.7 ms" (that figure is
partly the 1 ms resolution of `requestAnimationFrame` timestamps in WebKit, not only jitter); the chrome view permanently covers the left 300 px, it is always
painting and it holds the +29 MB. Click behaviour of the transparent strip while the panel is out (does it eat clicks meant for the page?) was **not tested**: a point against (W) that is not verified.
(W) remains viable: its content moves with the compositor-friendly properties, which only a GPU run could weigh. Not verified.

## Method

- (G): `animate()` in the prototype adds a tick callback to the `gtk::Fixed` (`gtk-0.19.0/src/widget.rs` l. 206 `add_tick_callback`, trait `WidgetExtManual`),
  reads `FrameClock::frame_time` (`gdk-0.19.0/src/auto/frame_clock.rs` l. 56) at every tick and moves the chrome with `set_bounds` from x=-300 to 0 (in) or 0 to -300 (out) over 200 ms, linear. Show first re-adds the chrome to the `Fixed` (C3 finding), hides it after the slide out.
  `FrameClock::timings` (l. 68) was not used.
- (W): the chrome view (`with_transparent(true)`, `with_html` with a transparent body) stays at its final bounds, always visible; `evaluate_script("slide(true|false)")`
  runs a `requestAnimationFrame` loop of 200 ms that sets `transform: translateX(…)` and `opacity` on a 300 px panel, then posts the timestamps through `window.ipc.postMessage`
  (`with_ipc_handler`, `wry-0.58.2/src/lib.rs` l. 1178), which the prototype prints on stdout. **A transparent chrome view over the page is feasible here**: with the panel out the
  pixels at x=2 and x=297 (y=400) are the page's `#22AA44` (`motion.sh`: "start: chrome out" and every "out" round).
- Tab switch: two full-size page views in one `Fixed`; the incoming view is re-added (top), its widget opacity (`WidgetExt::set_opacity`) animated 0 → 1 over 150 ms by the same engine, then the outgoing view is hidden.
  The page view **can** fade: the final pixel is the new tab's colour. `--effects motion` alone selects this scenario (the story's wording); `--effects tabs` is accepted too.
- Intervals are taken inside each animation and pooled over the 20 runs (`frame_stats` in `motion.sh`, tested by `motion_test.sh`: series, even count, thresholds, single frame, no frame, empty input exit 1).
  p95 is the nearest rank. Over-threshold counts are strict (`> 16.7 ms`, `> 33 ms`).

## Measurements (`motion.sh`, exit 0)

```
== [g] sidebar slide in and out, 20 times (compact,motion)
ok   20 in + 20 out: both edges (x=2, x=297) were the chrome after each in, the page after each out
stat G in : frames=260 intervals=240 median=16.67 p95=16.67 over16.7=0 over33=0
stat G out: frames=260 intervals=240 median=16.67 p95=16.67 over16.7=0 over33=0
== [w] sidebar slide in and out, 20 times (compact,motion)
ok   20 in + 20 out: both edges (x=2, x=297) were the chrome after each in, the page after each out
stat W in : frames=276 intervals=256 median=16.00 p95=17.00 over16.7=52 over33=3
stat W out: frames=280 intervals=260 median=16.00 p95=17.00 over16.7=50 over33=0
== [G] tab switch fade 150 ms, 20 times (--effects motion)
ok   20 switches to B and 20 back: final pixel was #8844CC, then #22AA44
stat G tab-b: frames=200 intervals=180 median=16.67 p95=16.67 over16.7=0 over33=0
stat G tab-a: frames=200 intervals=180 median=16.67 p95=16.67 over16.7=0 over33=0
```

Final position by pixels: "chrome fully in" = `#336699` at both x=2 and x=297 (y=400, the two edges of the 300 px chrome), "fully out" = `#22AA44` at both, read from the X server
after every one of the 40 transitions (the summary `ok` line is printed only when all 80 reads pass; a single pixel in the middle would not tell half in from fully in). Intermediate positions were not sampled. The 3 (W) frames over 33 ms: which slides they belong to, and why, was not investigated. The (G) figures were the same in the runs made (a regular software timer, not a measured display).

## `prefers-reduced-motion`

Mechanism: WebKitGTK's own library contains the strings `notify::gtk-enable-animations` and `prefers-reduced-motion` (`strings libwebkit2gtk-4.1.so.0`), which hints that the media
feature follows the GTK setting `gtk-enable-animations`; **the WebKit source is not in the image, so the link is not verified at the source, only observed**: the prototype calls
`gtk::Settings::default().set_gtk_enable_animations(false)` (`gtk-0.19.0/src/auto/settings.rs` l. 710, trait `GtkSettingsExt`) before creating any view when started with `--reduced-motion 1`, and the chrome then reads `true`.
Setting it from outside the process (XSETTINGS / a settings daemon, `GTK_*` environment, gsettings) was **not tried**: not verified.

```
ok   [G] matchMedia('(prefers-reduced-motion: reduce)').matches = false with --reduced-motion 0
stat [G] reduced=0 slide in: frames=13 intervals=12 median=16.67 p95=16.67 over16.7=0 over33=0
ok   [G] no-preference: animated
ok   [G] matchMedia('(prefers-reduced-motion: reduce)').matches = true with --reduced-motion 1
stat [G] reduced=1 slide in: frames=0 intervals=0 median=n/a p95=n/a over16.7=0 over33=0
ok   [G] reduce: 0 intermediate frames
ok   [W] matchMedia('(prefers-reduced-motion: reduce)').matches = false with --reduced-motion 0
stat [W] reduced=0 slide in: frames=14 intervals=13 median=16.00 p95=18.00 over16.7=3 over33=0
ok   [W] no-preference: animated
ok   [W] matchMedia('(prefers-reduced-motion: reduce)').matches = true with --reduced-motion 1
stat [W] reduced=1 slide in: frames=0 intervals=0 median=n/a p95=n/a over16.7=0 over33=0
ok   [W] reduce: 0 intermediate frames
```

With `reduce` the final state is applied at once in both methods (0 intermediate frames). In (G) the prototype reads the GTK setting itself (the chrome's `matchMedia` is only reported);
in the product the app would pass the value read from the chrome, or read the same setting. The tab-switch fade skips the same way (checked by hand: 0 frames, final pixel right; not in `motion.sh`).

## Focus with motion on (#861 scenario, openbox)

```
== [G] focus under openbox with motion on: 4 rounds, 24 keystrokes
ok   [G] all 24 keystrokes reached the clicked view, 0 lost (chrome 'abcabcabcabc', page 'xyzxyzxyzxyz')
== [W] focus under openbox with motion on: 4 rounds, 24 keystrokes
ok   [W] all 24 keystrokes reached the clicked view, 0 lost (chrome 'abcabcabcabc', page 'xyzxyzxyzxyz')
```

0 keystrokes lost with both methods. Clicks during the animation were not tested (the script waits 0.8 s after each chord).

## Cost against the #858 baseline

Same commands and session as `c3-compact.md` (`tools/spike-moteur/measure.sh startup --runs 10` and `memory --settle 3`, same page file; `/tmp/cost.sh` not kept; one memory sample each):

| | startup median / min / max (ms) | RSS (MB) |
|---|---|---|
| #861 prototype, `--effects ""` (baseline layout) | 294 / 282 / 294 | 671 |
| compact + motion, (G) | 271 / 270 / 304 | 665 |
| compact + motion, (W) | 282 / 271 / 284 | 700 |
| motion alone (tab switch) | 272 / 270 / 283 | 643 |

(G) and the tab switch: no cost (within the noise noted in `baseline.md`). (W): +29 MB RSS, probably the always-live transparent view and its rAF loop (cause not isolated).

## Where it would live

`vigie-adapter-wry`: the tick-driven move belongs next to the chrome re-add of C3 in `ViewHost`; the page-view fade needs `set_opacity` on the webview widget. `vigie-app` only
needs "reduced motion" as a boolean the adapter reads, no GTK type crosses it.

## Not verified

- Real display timing (GPU, vblank, compositor); Wayland; screen-pixel sampling during the animation.
- That WebKitGTK maps `gtk-enable-animations` to `prefers-reduced-motion` (observed, not read in source); other ways to set it.
- Clicks on a transparent (W) strip while the panel is out; clicks during an animation; an animation interrupted by the opposite trigger (the engine cancels the older one, no test).
- Opacity of a page view over a compositing manager; the `gtk::Layout` host of the product; easing curves.
