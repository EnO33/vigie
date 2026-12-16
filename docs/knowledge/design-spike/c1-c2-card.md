# Design spike (epic #856) — C1 page as a rounded card, C2 tinted / gradient background

Story #860. Throwaway prototype, never merged: branch `spike/m3-card`, SHA **`c6b96a37ce4541d53f8d1a34b0d8de44be2b0f7b`**
(`spike/m3/`, built on the #858 prototype `822cdf51756c5b1265b298ca4f11a6e7187cfdf7`, `Cargo.lock` committed,
`cargo build --release --locked`). Scripts: `tools/design-spike/card.sh`, `card_test.sh`, `resize_toplevel.py`, `fixtures/`.
Same machine and conditions as `baseline.md` (Xvfb, no window manager, no compositor, WebKitGTK 2.54.3).

## Verdicts

| | Verdict | Mechanism | Lives in |
|---|---|---|---|
| **C1** rounded card, 12 px margin, 12 px radius | **feasible at a cost** | page view's GdkWindow made native (`ensure_native`), then cut with the X11 Shape extension (`shape_combine_region`) to a rounded rectangle; margin = the page view's bounds | `vigie-adapter-wry` (`ViewHost`: bounds and shape on every resize) |
| **C2** tint, gradient | **feasible** | the parent `gtk::Fixed`'s `draw` handler paints a solid colour or a cairo linear gradient before its children draw | `vigie-adapter-wry` (the window background); colours would come from the chrome through a port |

Costs of C1: X11 only (the Shape extension; Wayland and `GDK_BACKEND=wayland`: not verified), a hard 1-bit edge (a Shape mask has
no partial coverage; the corner anti-aliasing is not measured), and the shape must be re-applied after each size allocation
(done here with `glib::idle_add_local_once`, because applying it inside `size-allocate` is too early). The mask is on the
view, not in the page: a hostile page cannot paint its own corners.

## Mechanisms tried, in the order of the story (corner pixel `312,12`, `--effects card,tint`, white page; want `#CCD6EB`)

| # | Mechanism | Result |
|---|---|---|
| 1 | GTK CSS `border-radius` (+ `overflow:hidden` on the `Fixed`) on `webview` and its parent | `#FFFFFF`: **no clip** (temporary edit of the prototype, not kept) |
| 2 | `cairo` clip (chrome strip + rounded card) in the parent's `draw` handler | `#FFFFFF`: **no clip** |
| 3 | `Widget::shape_combine_region` on the page view | `#FFFFFF`: **no effect** (also after `queue_draw` on the parent and after deferring to idle) |
| 4 | same shape, after `gdk::Window::ensure_native()` on the page view's window | `#CCD6EB`: **works**, kept |
| 5 | `gtk::Overlay` with corner pieces | not tried (4 passes) |

Why 1–3 fail was not established at the source: the observation is that the page view paints outside the parent's clip and CSS;
a plausible cause is that its GdkWindow is client-side until made native. Not verified (the `has_native` value before
`ensure_native` was not printed).

Source pointers (checked 2026-12-16 in `/usr/local/cargo/registry/src/`): `gdk-0.19.0/src/auto/window.rs` l. 213 `ensure_native`,
l. 644 `has_native`, l. 1182 `shape_combine_region`; `gtk-0.19.0/src/auto/widget.rs` l. 1813 `shape_combine_region`;
`wry-0.58.2/src/webkitgtk/mod.rs` l. 997 `set_bounds` (calls `set_size_request`, l. 1015).
`with_transparent` / `with_background_color` / `set_background_color` / `set_app_paintable` / `set_visual` were **not used**: no mechanism needs them.

## Needs an RGBA visual or a compositor?

No. The prototype logs `spike-m3: composited=false rgba_visual=true` at start (`gdk::Screen::is_composited`, `rgba_visual`):
the image has no compositor, and the mechanism works anyway. So the "missing RGBA visual / compositor" fallback is **never triggered**
and `ProtoError` got no `NoRgbaVisual` variant. A real transparent window (`with_transparent`) was not tried: not verified.

## Pixel proofs (`tools/design-spike/card.sh`, Xvfb 1600×1000, window 1280×800 at 0,0, exit 0)

```
tools/design-spike/card.sh /workspace/target/m3/release/spike-m3 /tmp/cardshots
== card,tint on a white page
ok   outer corner = tint: 312,12 #CCD6EB (want #CCD6EB, tol 0)
ok   1 px inside the straight edge = white: 313,400 #FFFFFF (want #FFFFFF, tol 0)
ok   card centre = white: 790,400 #FFFFFF (want #FFFFFF, tol 0)
ok   margin pixel = tint: 306,400 #CCD6EB (want #CCD6EB, tol 0)
== card,gradient on a white page
ok   top margin pixel = gradient start: 306,2 #FEB347 (want #FFB347, tol 8)
ok   bottom margin pixel = gradient end: 306,797 #4876E6 (want #4776E6, tol 8)
ok   top and bottom margin pixels differ: #FEB347 != #4876E6
ok   outer corner = gradient: 312,12 #FCB249 (want #FFB347, tol 8)
ok   card centre = white: 790,400 #FFFFFF (want #FFFFFF, tol 0)
== card,tint on a hostile page (transparent html, red fixed layer to the corner)
ok   page cannot fill its corner: 312,12 #CCD6EB (want #CCD6EB, tol 0)
ok   card centre = page red: 790,400 #FF0000 (want #FF0000, tol 0)
== grow to 1500x900 (card follows)
ok   top-right outer corner = tint: 1487,12 #CCD6EB (want #CCD6EB, tol 0)
ok   bottom-right outer corner = tint: 1487,887 #CCD6EB (want #CCD6EB, tol 0)
ok   last card pixel on the right edge = white: 1487,450 #FFFFFF (want #FFFFFF, tol 0)
ok   right margin = tint: 1493,450 #CCD6EB (want #CCD6EB, tol 0)
ok   bottom margin = tint: 800,894 #CCD6EB (want #CCD6EB, tol 0)
```

The gradient tolerance is 8 per channel (the margin pixels are 2 px from the ends of an 800 px gradient). The hostile page
(`fixtures/hostile.html`: `html{background:transparent}` and a `position:fixed; inset:0` red layer) cannot fill the corner.
Without `tint`/`gradient` the corner shows the GTK theme background (`#F6F5F4` here, one run), still not the page.

### Limits found

- **Shrinking the window**: asked for 1000×700 with `XResizeWindow`, the window stayed 1268 px wide and the corners came back
  square (screenshot of that run, not kept). Cause not established; the page view's `set_size_request` (`wry` l. 1015) is the
  suspect for the width. The prototype's `Fixed` also asks for its children's extent, hence `set_size_request(1, 1)` on it.
  The check in `card.sh` therefore grows the window. The product's `gtk::Layout` (ADR-0011) was not tried.
- `tools/engine/resize_window.py` resizes the first window titled `spike-m3`, which is GTK's 10×10 leader window: the new
  `resize_toplevel.py` takes the largest one.
- With `tint` and `gradient` together, `gradient` wins (by construction in `paint`; not checked by `card.sh`).

## Startup and memory delta (10 runs, `measure.sh startup --runs 10`, `memory --settle 3`; Xvfb 1280×800)

```
for e in "" card card,tint card,gradient card,tint,gradient; do
  tools/spike-moteur/measure.sh startup --runs 10 -- spike-m3 --page tools/design-spike/fixtures/white.html --effects "$e"
  tools/spike-moteur/measure.sh memory --settle 3 -- spike-m3 --page tools/design-spike/fixtures/white.html --effects "$e"
done
effects              median_ms  min  max  rss_mb
(none)                  293     282  317   659
card                    293     283  305   653
card,tint               293     283  295   656
card,gradient           288     282  295   654
card,tint,gradient      293     283  295   656
```

Delta against the same-run "none": 0 to −5 ms median, −3 to −6 MB RSS: inside the run-to-run noise of `baseline.md`
(tens of ms). No measurable cost. Not measured: redraw cost during a resize or a scroll, GPU/accelerated compositing paths.

## Screenshots

`card-tint.png`, `card-gradient.png`, `hostile-card-tint.png`, `resized.png`: see the PR body (`design-spike/screenshots.md`).

## Not verified

Wayland; a compositing manager; a transparent window; anti-aliased corners; why mechanisms 1–3 fail; the `gtk::Layout` of the product;
shrinking the window with the card on.
