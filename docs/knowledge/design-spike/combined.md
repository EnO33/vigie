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
Font: Inter-Regular.ttf, 310,252 bytes (as in #862). Empty XDG profile. Rows **combined** and **no effect**: same Xvfb screen (1600x1000x24), same page `fixtures/white.html`, measured one after the other in one run.
Row **vigie-shell** (and the first-run `prototype` row of `baseline.sh`, not used): `baseline.sh`, its own Xvfb 1280x800x24 and an inline red page, so not the same page as the other two.

## Startup and memory

```
$ tools/design-spike/all.sh …    (one run of the reworked script, 2026-12-17; the earlier runs compared unlike conditions and are dropped)
combined startup_median_ms=277   memory_rss_mb=660   (card,tint,compact,motion,font; white.html, 1600x1000)
prototype startup_median_ms=283  memory_rss_mb=675   (no effect; same page, same screen)
vigie-shell startup_median_ms=271                    (baseline.sh conditions)
startup difference: combined - vigie-shell = +6 ms; combined - no effect = -6 ms
rss MB: effects on 660, effects off 675, difference -15 MB
```

- Startup median **277 ms < 1 s**. The difference to `vigie-shell` is +6 ms, within the run-to-run variation seen before (±12 ms); the vigie-shell row is on another page and screen.
- Memory: effects on is 15 MB **lower** than off on the same page and screen. #862 measured +15 to +19 MB for the font alone and #860 saw no change for card/tint, so
  this is **not** "the effects free memory": in the combined run the chrome is hidden at start (compact) and the page is smaller (card margin). Not isolated, one effect at a time:
  not verified. Do not read it as a saving. The conclusion of the first version (memory not higher than without effects) holds on the like-for-like pair, with a smaller gap (-15 instead of -24 MB).

## Checks on the combined binary

`card.sh` (C1/C2, #860) is run through a shim that adds `font` to every `--effects`; `compact.sh` (C3, hostile page, #861) with `font`, and again with `font,motion`.
`compact.sh` also runs the variants #861 rejected, so it exits 1 by design (`c3-compact.md` §"exit 1"). `all.sh` treats an exit of 2 (could not run) as an error and drops only the
FAIL lines that sit under the headers `== [overlay pt=0]` and `== [overlay-box …]` (the last header before the line decides); a FAIL of `fixed` or `overlay pt=1` counts (`all_test.sh` has a fixture log for it).

| Check | Result |
|---|---|
| C1/C2 pixel checks, `card.sh` + font | all `ok` |
| C3 incl. hostile page, chrome stays on top, `compact.sh` + font | no unexpected FAIL |
| C3 `compact.sh` + font + motion | **3 FAIL on the chosen mechanism `fixed`**, see below |
| Card + compact together, chrome shown (`combined-chrome-shown.png`) | chrome pixel `150,400` and `6,400` `#336699`, page `400,400` `#22AA44`: the chrome draws over the card's native X window and its margin. Read once, by hand (`xtest_input.py chord ctrl,shift s`), not part of `all.sh` |

**Motion with compact breaks C3 checks of `fixed`.** In the reworked run, `compact.sh` with `font,motion` printed, under `== [fixed pt=0]`:
`FAIL after 20 presses: hidden: 150,400 #336699 (want #22AA44)`, `FAIL transition count: 10 shown, 9 hidden`, `FAIL chrome follows the new height: 150,880 #22AA44 (want #336699)`.
`font` alone: none. The first version of `all.sh` filtered FAIL lines by label and hid the first two (they were not seen then); the resize one was already known as flaky
(FAIL in the first `all.sh` run, FAIL with the #863 binary alone `--effects compact,motion`, pass in the second run). One run of the reworked script: whether the first two are flaky too is **not verified**.
Cause: **not verified** (the slide's tick callback is the suspect, as the checks pass without motion). The story that ships C3+C4 must keep the chrome visible state and height in step with the page and test it.

Other differences between runs seen in the logs, from `compact.sh` informational lines only: the overlay child allocation (`w=300` or `w=1280`) and whether `set_visible(true)` alone raises the chrome
(`info …` lines) vary between runs; both are for the rejected variants and the non-chosen raise, and were not chased.

## Screenshots

`all.sh` saves one PNG per combination, 1280×800, in the output directory:
`none` (no effect), `card-tint`, `card-gradient`, `font`, `combined` (`card,tint,compact,motion,font`, chrome hidden), `combined-gradient` (`card,gradient,compact,motion,font`), plus `card/`,
`compact-font/` and `compact-font-motion/` (with `compact-*.log`; the motion failures are in `compact-font-motion*`) from the two scripts. Not scripted: the combined prototype with the chrome shown.

**`tools/screenshots/capture.sh` gave a wrong result in every one of them**: it picked a window of 0 px (`import` failed on `0x200001`), the problem of #874 (open). `all.sh` falls back to a crop
of the root window at the window's origin (`xdrive.py origin`) and prints which way it took; remove the fallback when #874 is merged. **Update:** #884 removed the fallback; `all.sh` no longer crops the root window. Every PNG was checked to be 1280×800 (`identify`).
The PNGs are not committed (`docs/` keeps text); they are published for the ADR PR with `publish.sh`, see the PR.

## Verdict

Every feasible effect together: startup 277 ms (< 1 s, +6 ms against `vigie-shell`), no effect that pushes it to 1 s, memory not higher than the no-effect prototype on the same page.
Effects that break a check when combined: **none from card, tint, gradient, font**; **motion with compact: the rapid-shortcut and the resize checks of `fixed` fail** (above), so `all.sh` exits 1 on the combined binary.
Not verified: Wayland, a compositor, HiDPI, real hardware (the numbers are Xvfb software rendering), the cost of each effect alone in the combined binary, the `tabs` layout with card/tint/font.
