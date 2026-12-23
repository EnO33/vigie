# Theme measures (story #945, epic #927)

Card and gradient on, against the commit before the epic. Release builds of `vigie-shell`, WebKitGTK 2.54.3, wry 0.58.2, tao 0.38.0,
Xvfb, 16 cores, WSL2 (`env_machine=ae2c46f68ad4`). One machine, one day: numbers compare the two binaries, not other hardware.

- **Pre-epic**: `4589954` (`docs(adr): card ships square ...`, #950). The product code is that of `6b65eaa`; the first epic code commit is `e020122` (#952).
- **After**: `c18889c` (main when measured). Both built with `CARGO_TARGET_DIR=/tmp/t-old` and `/tmp/t-new`, `cargo build --release -p vigie-shell`.
- Stored appearance for the runs: `theme = "light"`, `accent = "blue"`, `backdrop = "gradient"`, `card = true` (`SEED_GRADIENT=1`
  in `measure-scenarios.sh`; the pre-epic binary ignores the file). Light, because the driver's pixel probes read the Light palette.
  The `env_commit=` line of `measure-scenarios.sh` prints the commit of the checkout, not of `BIN`: ignore it for these runs.

## Startup and memory

Commands: `BIN=/tmp/t-<old|new>/release/vigie-shell SEED_GRADIENT=1 tools/engine/measure-scenarios.sh startup` (10 starts) and `... memory --tabs 1`
(three invocations each, RSS of the shell and its descendants once settled).

| | pre-epic `4589954` | after `c18889c` | difference |
|---|---|---|---|
| startup median (10 runs) | 280 ms (min 269, max 402) | 281 ms (min 270, max 392) | +1 ms |
| RSS, one tab (3 runs) | 716,256 / 713,952 / 711,812 KiB, median 713,952 | 720,048 / 721,816 / 722,904 KiB, median 721,816 | +7,864 KiB (+1.1 %) |
| processes | 5 (2 WebKitWebProcess) | 5 (2 WebKitWebProcess) | 0 |

Target: startup median < 1 s: met (281 ms). The 1 ms is inside the run-to-run noise (a second pre-epic series gave 280 ms too).
The RSS runs of one binary spread by up to 4.4 MiB, so +7.7 MiB is about twice that spread: a small real cost, not measured further.

## Theme switch time

`BIN=/tmp/t-new/release/vigie-shell tools/engine/theme-measure.sh switch`. 20 switches Light <-> Dark by arrow key from the Appearance section
(`ui_drive.py theme-switch 20`). Per switch, the time from the XTest key to (a) the new sidebar colour, i.e. the chrome showing the new
class, and (b) a changed pixel of the window background in the top card margin, i.e. the gradient repainted. A switch counts at the slower of the two.

Last run: chrome median 32.9 ms, margin about 21 ms; slower of the two **median 33.0 ms, p95 35.7 ms**, 20/20 seen. Target < 200 ms: met.
An earlier run gave median 32.9 ms, p95 38.2 ms. The key's XTest delivery and the X read are inside the time, so it is an upper bound of
"UI message to paint". The window background repaints before the chrome (about 21 ms against 33 ms), as the shell paints it directly.

## No network

`BIN=... tools/engine/scheme-e2e.sh`, scenario `strace`: `strace -f -e trace=connect` over start + 4 theme changes (Light, Dark, Sage, System, by key)
+ one OS scheme change (the fake portal of #1032 emits dark), card and gradient on. Raw output (Xvfb run of 2026-12-23):
```
picked light sidebar=light
picked dark sidebar=dark
picked sage sidebar=sage
picked system sidebar=light
strace inet_connects=0 control_inet_connects=1 (want 0, control >= 1) theme_changes=4 (want 4; 3 of 4 seen in pixels, the pick light light shows System's Light already) light_back_on_system=PASS sidebar_after_scheme_change=#1b1c1f verdict=PASS
``` The control is a Python `connect` to `127.0.0.1:9` under the same filter.
The run starts Light (the driver reads the Light palette) and ends Dark: the final Dark proves the scheme change reached the shell.

## Restarts

`BIN=... tools/engine/theme-measure.sh restart`: one `appearance-walk` over the four groups (theme, accent, backdrop, card). Same shell and WebKit
processes (pid and start time) before and after, ready marker printed once. The walk is checked, not only run: every accent, backdrop and card control
must be reached (`reached=yes`), and the card checkbox must be seen with its accent before Space and without it after (`card_toggled=yes`), the walk must print the 8 accent, backdrop and card `shot` lines, else the verdict is NOT-VERIFIED.
Raw: `theme_observed=dark`, `card_toggled=yes`, `restart processes_before=5 processes_after=5 ready_markers=1 verdict=PASS`. 0 restarts for theme, accent, backdrop and card.
Limits: no page is loaded in this walk, so the card margin shows the same background pixels on or off: the toggle is seen on the checkbox, not on the layout.
A first replay found the backdrop group entered on Gradient (the saved choice), not Tint: the walk now goes up to the first option before walking down.

## Hostile page and the card margin

`run_hostile_card` in `crates/vigie-adapter-wry/tests/x11.rs`, run by `tools/engine/x11_test.sh`: page at `z-index: 2147483647` painting to its edges,
`requestFullscreen()` on load and on a real XTest click, gradient window background, card margin on. A margin pixel and a chrome pixel do not change; an
XTest click on the chrome's `#new` button reaches the chrome (`UiCommand::NewTab`). Passed. I did not make the test fail on purpose with a page that does escape.

## Screenshots

`tools/engine/theme-shots.sh OUT_DIR`: 4 themes x card on/off, plus the same with the AI panel open (`textarea#ai-prompt`, one tab), 16 PNGs,
published with `tools/screenshots/publish.sh` and linked in the PR. `ai-open any-theme` skips the Light-only active row probe. The four card-on AI PNGs were looked at: `textarea#ai-prompt` shows the theme's field colour, border and caret in each theme. The field is empty, so its text font is not checked in pixels (not verified). Window content is the empty tab: the page area shows the window gradient.

## Not verified

Wayland, real hardware, a compositor, an XDG portal on a real desktop. Memory after many switches (a leak) was not run.
