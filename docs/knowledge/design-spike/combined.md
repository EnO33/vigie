# Design spike (epic #856) — combined measurement, every feasible effect on

Story #864. Throwaway prototype, never merged: branch `spike/m3-all`, SHA **`aec40502235e7e5d1d95deb5780f195e97d77b74`**
(`spike/m3/`, `Cargo.lock` unchanged from `spike/m3-motion`, `cargo build --release --locked`). Script: `tools/design-spike/all.sh`, `all_test.sh`.
Run: `tools/design-spike/all.sh spike-m3 vigie-shell Inter-Regular.ttf /tmp/m3all-out` (about 5 min).

## How the branch was made

Start: `spike/m3-motion` `58a3c3e2d557af75520544ac6cd33d6e3138bd8c` (it already holds `spike/m3-compact` `b9e9ce8a9a2514b314f21c65d108cf7901876c41`
and the #858 prototype `822cdf51756c5b1265b298ca4f11a6e7187cfdf7`). Merged: `spike/m3-card` `c6b96a37ce4541d53f8d1a34b0d8de44be2b0f7b`
(conflict in `main.rs`, resolved by hand) and `spike/m3-font` `10b49b95e72da050f9e8b3563175283330e32ceb` (recorded with `merge -s ours`: its `main.rs`
was re-done by hand, only the `data:` mechanism that #862 chose, and its fixture file was taken as is).

What the combination required, beyond the merge:

- Effects are one comma-separated list: `card`, `tint`, `gradient`, `compact`, `motion`, `tabs`, `font` (`--font-file` with `font`). An unknown name is a usage error.
- `compact` makes the chrome an overlay, so the card's rectangle has no chrome strip (`page_rect(.., strip = 0, ..)`); the paint handler skips the clip for the
  card in that layout (the clip would cut the chrome in the margin). The X11 Shape on the page view is the same.
- `tabs` (the #863 tab-switch scenario, also what `--effects motion` alone selects) stays a separate layout with its own two views: **card, tint and font do not apply to it**.
- A gradient replaces the tint (one background), so `card,gradient,…` is its own combination.
- Combined = `card,tint,compact,motion,font`. Not combined: `--mechanism overlay` / `overlay-box` and motion method W (#861 and #863 did not choose them).

## Conditions

Same as `baseline.md`: WebKitGTK 2.54.3, `wry =0.58.2`, `gtk =0.19.0`, `tao =0.38.0`, Xvfb, no compositor, no GPU.
`env_uname=Linux 6.6.87.2-microsoft-standard-WSL2 x86_64`, `env_nproc=16`, `env_memtotal_kb=16332980`. `vigie-shell` built with `cargo build --release -p vigie-shell` at `44411e2`.
Font: Inter-Regular.ttf, 310,252 bytes (as in #862). Page: `fixtures/white.html`, empty XDG profile.

## Startup and memory

```
$ tools/design-spike/all.sh …    (second full run; first run: 271 / 260 / 360 and 658 MB for the combined prototype)
prototype startup_median_ms=283   min=271 max=349   memory_rss_mb=684      (no effect)
vigie-shell startup_median_ms=271 min=271 max=283   memory_rss_mb=688
combined startup_median_ms=282    min=260 max=361   memory_rss_mb=660      (card,tint,compact,motion,font)
startup difference: combined - vigie-shell = +11 ms; combined - no effect = -1 ms
rss MB: effects on 660, effects off 684, difference -24 MB
```

- Startup median **282 ms < 1 s** (first run 271 ms). The difference to today's `vigie-shell` is +11 ms (first run +0 ms): within the run-to-run variation (±12 ms in these runs).
- The first all.sh run printed a 1332 ms maximum for the no-effect prototype (one run in 10): the median is not affected.
- Memory: effects on is **lower** than off by 24 MB in both runs (658 vs 682, 660 vs 684). #862 measured +15 to +19 MB for the font alone and #860 saw no change for card/tint, so
  this is **not** "the effects free memory": in the combined run the chrome is hidden at start (compact) and the page is smaller (card margin). Not isolated, one effect at a time:
  not verified. Do not read it as a saving.

## Checks on the combined binary

`card.sh` (C1/C2, #860) is run through a shim that adds `font` to every `--effects`; `compact.sh` (C3, hostile page, #861) with `font`, and again with `font,motion`.
`compact.sh` also runs the variants #861 rejected, so it exits 1 by design (`c3-compact.md` §"exit 1"); `all.sh` only counts the FAIL lines that are not those (`page click count`, `round N`, `page right of the chrome`).

| Check | Result |
|---|---|
| C1/C2 pixel checks, `card.sh` + font | all `ok` (2 runs) |
| C3 incl. hostile page, chrome stays on top, `compact.sh` + font | all `ok` except the rejected variants' lines (2 runs) |
| C3 `compact.sh` + font + motion | **one check is flaky**, see below |
| Card + compact together, chrome shown (`combined-chrome-shown.png`) | chrome pixel `150,400` and `6,400` `#336699`, page `400,400` `#22AA44`: the chrome draws over the card's native X window and its margin. Read once, by hand (`xtest_input.py chord ctrl,shift s`), not part of `all.sh` |

**Motion (C4) with compact: `chrome follows the new height` is flaky.** Check from `compact.sh` ("window grows to 1500x900 while the chrome is shown", pixel `150,880` want `#336699`).
With `motion` added: FAIL (`#22AA44`) in the first `all.sh` run, FAIL with the combined binary alone (`--effects compact,motion`), FAIL with the **#863 binary alone**
(`/workspace/target/m3motion`, same `compact,motion`), pass in the second `all.sh` run. Without motion (`font` only, `tint` only, original #861 binary): pass in every run (4 runs).
So the combination of C3 and C4 can leave the chrome at its old height after a resize (read straight after it); it is not caused by the merge (#863 alone does it) and not by card/tint/font.
Cause: **not verified** (the slide's tick callback is the suspect, as the check passes without it). The story that ships C3+C4 must resize the chrome in the same step as the page and test it.

Other differences between runs seen in the logs, from `compact.sh` informational lines only: the overlay child allocation (`w=300` or `w=1280`) and whether `set_visible(true)` alone raises the chrome
(`info …` lines) vary between runs; both are for the rejected variants and the non-chosen raise, and were not chased.

## Screenshots

`all.sh` saves one PNG per combination, 1280×800, in the output directory:
`none` (no effect), `card-tint`, `card-gradient`, `font`, `combined` (`card,tint,compact,motion,font`, chrome hidden), `combined-gradient` (`card,gradient,compact,motion,font`), plus `card/`
and `compact/` from the two scripts. Not scripted: the combined prototype with the chrome shown.

**`tools/screenshots/capture.sh` gave a wrong result in every one of them**: it picked a window of 0 px (`import` failed on `0x200001`), the problem of #874 (open). `all.sh` falls back to a crop
of the root window at the window's origin (`xdrive.py origin`) and prints which way it took; remove the fallback when #874 is merged. Every PNG was checked to be 1280×800 (`identify`).
The PNGs are not committed (`docs/` keeps text); they are published for the ADR PR with `publish.sh`, see the PR.

## Verdict

Every feasible effect together: startup 282 ms (< 1 s, +11 ms against `vigie-shell`), no effect that pushes it to 1 s, memory not higher than the no-effect prototype.
Effects that break a check when combined: **none from card, tint, gradient, font**; **motion with compact: the resize check is flaky** (above).
Not verified: Wayland, a compositor, HiDPI, real hardware (the numbers are Xvfb software rendering), the cost of each effect alone in the combined binary, the `tabs` layout with card/tint/font.
