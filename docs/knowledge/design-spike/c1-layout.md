# Design spike #930 (epic #927) — C1 floating card on the product's `gtk::Layout`

Research story, no product code. Prototype branch `spike/927-card-layout`, SHA **`14b2b08ba0fcc5e1495fab5a4029316c3371035b`** (never merged),
built on `main` at `6b65eaa`: `ViewHost` (a `gtk::Layout`, ADR-0011) gets, behind env variables, the 12 px margin, `gdk::Window::ensure_native()` on each
page view, `shape_combine_region` (12 px quarter-circle corners) re-applied in `glib::idle_add_local_once` after each `size-allocate`, and a `draw`
handler on the `Layout` (tint, two-stop cairo gradient). Scripts on that branch: `tools/design-spike/card-layout.sh <binary> <scenario>`,
`shape_probe.py`, `fixtures/hostile-card.html`. Machine and conditions: as `baseline.md` (Xvfb 1600x1000, no window manager, no compositor, WebKitGTK 2.54.3),
product shell 800x600 at start (chrome 0..300, page view at 312,12 with the margin). Screenshots: not committed (run `card-layout.sh`; `OUT=` sets the directory).

## Verdict: the card ships **square** with the margin (no `Card` type, decided on #951)

On the product's `Layout` the card is rounded only at the first paint. After the window is resized or a page view is hidden and shown again, the measured
corners show the page's pixels again, although the X11 shape is correct (read back from the server). The cause was not established (below).
ADR-0016 §7 therefore applies: the card ships square.

## 1. Shrink

The window itself **does shrink** on the `Layout`: it follows `XResizeWindow` 800x600 → 1500x900 → 1000x700 → 800x600 → 600x500, and the page view follows
(`window_tree.py`: 476x576 → 1176x876 → 676x676 → 476x576 → 276x476). The `Layout` does not raise the minimum size (ADR-0011 amendment 1);
`set_size_request(w, h)` of `ViewHost::place` did not prevent the shrink. The "cannot shrink" doubt of #860 most likely came from the `Fixed` (not verified: the spike did not re-run the `Fixed` as a control).

The corners do **not** stay rounded. One run (default build, `shrink` scenario; `top-left` = pixel 312,12; tint `#CCD6EB`, page white; coordinates are the `corners` formula of `card-layout.sh` (14b2b08 l. 38-48) applied to the **requested** window size, as the `shrink` scenario calls `corners "$1" "$2"` (l. 62); the window size was also read back with `window_tree.py` and matched (above)):

| Step | Window | top-left | top-right | bottom-right | margin right |
|---|---|---|---|---|---|
| start | 800x600 | `#CCD6EB` | `#CCD6EB` (787,12) | `#CCD6EB` (787,587) | `#CCD6EB` (794,300) |
| grow | 1500x900 | `#FFFFFF` | `#CCD6EB` (1487,12) | `#CCD6EB` (1487,887) | `#CCD6EB` (1494,450) |
| shrink | 1000x700 | `#FFFFFF` | `#FFFFFF` (987,12) | `#FFFFFF` (987,687) | `#CCD6EB` (994,350) |
| back | 800x600 | `#FFFFFF` | `#FFFFFF` (787,12) | `#FFFFFF` (787,587) | `#CCD6EB` (794,300) |
| shrink | 600x500 | `#FFFFFF` | `#FFFFFF` (587,12) | `#FFFFFF` (587,487) | `#CCD6EB` (594,250) |

Coordinates are x,y in screen pixels, from the `corners` function of `tools/design-spike/card-layout.sh` on `spike/927-card-layout` (14b2b08): top-left `312,12`, top-right `W-13,12`, bottom-right `W-13,H-13`, margin right `W-6,H/2`, computed from the window size as the script does (the script prints them in its labels).

The margin is always the tint and the page's last pixel is always white: only the corners fail. The right-hand corners after the grow changed from run to run
(a timing effect).

What was checked to find the cause (all by a run):

- **The X11 shape is right at every step.** `shape_probe.py` reads `XShapeGetRectangles` on the page's X window: 15 rectangles, first row `(9, 0, w-18, 1)`, with
  `w x h` equal to the view's allocation, at each of the five sizes. The shape is not lost and not stale.
- **The corner belongs to the parent.** The deepest X window under 312,12 is the toplevel (`0x200003`), at the first step (tint) and at the failing ones (white).
  The white is therefore stale pixels in the parent, not the page painting outside its shape.
- **The parent does draw.** A log in the `Layout` `draw` handler fires after each shape, with the whole window as clip extents.
- Variants applied after the shape, none fixed it: apply after 50 ms instead of idle; `queue_draw` on the toplevel; `invalidate_rect(None, true)` on the `Layout`'s
  `GdkWindow`; `shape_combine_region(None)` before the region; `hide()`/`show()` of the `GdkWindow` right after; `hide()` of the view, shape and `show()` 80 ms
  later (the repaint window); hide, show in the same callback (this one also lost the first-step rounding).
- Waiting 6 s instead of 1.5 s after each resize does not heal it.

Not established: why the parent leaves the hole stale. A plausible cause, **not verified at the GTK/GDK source** (not read): the parent's draw is clipped by the
native child's rectangle, not by its shape, so holes are only painted before the child first maps; the variant that hides the view for a repaint contradicts it
unless the show path resets something. The product story must treat the corners as unreliable until a mechanism is shown.

## 2. Background on the `Layout`

Works. A `draw` handler connected on the `gtk::Layout` paints under the page and chrome views, as on the `Fixed`. Gradient `#FFB347` → `#4776E6`, 800x600, card on:

```
margin top (306,2): #FEB348    margin middle (306,300): #A39497    margin bottom (306,597): #4876E5    chrome strip (150,400): #F6F5F4
```

Top and bottom are within 1 of the stops; the middle is a blend (not a stop). The tint reads `#CCD6EB` in the margin (every run above). The chrome view is opaque,
so neither colour shows in the chrome strip: "under the chrome" is only visible where the chrome view is transparent (not tried).

## 3. Hostile page, card on

`hostile-card.html`: `z-index: 2147483647` red layer, `html`/`body` red to the edges, `requestFullscreen()` on load and on each click. Same pixels as a white page:

| | white page (reference) | hostile, after load | after a click on the page |
|---|---|---|---|
| corner 312,12 | `#CCD6EB` | `#CCD6EB` | `#CCD6EB` |
| margin 306,300 | `#CCD6EB` | `#CCD6EB` | `#CCD6EB` |
| chrome 150,400 | `#F6F5F4` | `#F6F5F4` | `#F6F5F4` |
| page centre | `#FFFFFF` | `#FF0000` | `#FF0000` |

The window stayed 800x600 and the page view 476x576 (`window_tree.py`): no fullscreen happened (whether the request was denied or ignored was not logged).
A click on the chrome button "Nouvel onglet" (150,113) reached the chrome: the window title went from `hostile-card` to `Vigie` (a new tab). These pixels hold
only at the start (no resize yet); after a resize the corner is red, as in section 1.

## 4. Recovery and tabs

- **Interface view recreated** (`kill -9` of the highest-pid web process, `recovery` scenario): corner `#CCD6EB`, margin `#CCD6EB`, page `#FF0000`, chrome strip
  `#F6F5F4`, still shaped. The shape belongs to the page view, which is untouched. After that, resizing to 1000x700 gives square corners (section 1).
- **Page view recovered** (`kill -9` of the lowest pid): the page view comes back at 676x676 after the resize, with the corner `#FF0000` (square). Not tried without
  a resize first.
- **Tab switch**: "Nouvel onglet", then back to the first tab row. After the switch back the corner is `#FF0000` (square) and the margin `#CCD6EB`. One run
  read `#FF0000` at the corner already before the switch, the other `#CCD6EB`: not deterministic. After "Nouvel onglet" with no page view shown, the corner reads
  `#F6F5F4`, not the tint. Not established whether this is the GTK background or the chrome `--sidebar-bg` (same value); do not conclude the draw handler skipped it. An empty tab with the card on is untested.
- So: question 4 answers **no** for the tab switch, **yes** for the interface recovery with no resize.

## 5. Fallback

- `ensure_native` returning `false` (simulated: `VIGIE_SPIKE_NONATIVE` skips the call; it never returned `false` for real; the product builds no shape and never calls `ensure_native` (ADR-0016 §7), so this branch only shows what a square card with the margin looks like): the square card with its 12 px margin shows
  (corner `#FFFFFF`, margin `#CCD6EB`), no shape is applied, no panic, a resize to 1000x700 keeps the margin.
- Shape unavailable: **not reproducible here.** `Xvfb -extension SHAPE` is accepted but SHAPE is not in the list of run-time disableable extensions (`Xvfb -help`),
  and `XQueryExtension("SHAPE")` still returns true with or without the flag (shape applied, `supports_shapes=true`; `supports_shapes()==false` never ran). If a later story tries a shape again, its test must use the check the
  spike made: `gdk::Display::supports_shapes()` (`gdk-0.19.0/src/auto/display.rs` l. 287), taken before `ensure_native`, the same fallback branch as above.
  A real X server without Shape: not verified.
- `ensure_native` returns `bool` (`gdk-0.19.0/src/auto/window.rs` l. 213); it was `true` in every run with the card on.

## 6. Cost (`tools/engine/measure-scenarios.sh`, same machine, prototype built from the same `main`)

| | `main` | prototype, card + tint |
|---|---|---|
| `startup` median of 10 | 277 ms (min 271, max 382) | 272 ms (min 271, max 383) |
| `memory --tabs 1` RSS | 711,848 KiB (about 695 MiB) | 708,624 KiB (about 692 MiB) |

No measurable cost on startup or RSS. The per-resize cost (a region of one rectangle per row, `h` rectangles, 15 after merging) was not measured.

## Not verified

Cause of the stale corners; the GTK/GDK source (not read); Wayland; a real X server without Shape; a compositor; the corner anti-aliasing (the Shape edge is 1-bit);
fullscreen with a window manager; a transparent chrome view over the gradient; the card on a page that is not the first view built.
