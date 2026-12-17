# Design spike (epic #856) — C3 compact mode: the chrome slides over the page

Story #861. Throwaway prototype, never merged: branch `spike/m3-compact`, SHA **`b9e9ce8a9a2514b314f21c65d108cf7901876c41`**
(`spike/m3/`, built on the #858 prototype `822cdf51756c5b1265b298ca4f11a6e7187cfdf7`, `Cargo.lock` unchanged,
`cargo build --release --locked`). The branch history also holds one commit that added `spike/m3/target/` by mistake and the next one that
removes it (no force-push on this repository); the tree at the SHA above is clean.
Scripts: `tools/design-spike/compact.sh`, `compact_test.sh`, `xdrive.py`, `fixtures/compact.html`, `fixtures/hostile-compact.html`.
Same machine and conditions as `baseline.md` (WebKitGTK 2.54.3, `wry =0.58.2`, `gtk =0.19.0`, `tao =0.38.0`, Xvfb 1600x1000, no compositor).
Run: `tools/design-spike/compact.sh /workspace/target/m3compact/release/spike-m3 /tmp/c3shots` (about 3 min).

## Verdict

**C3 is feasible, with mechanism (a): chrome and page views in one `gtk::Fixed`, the chrome raised by removing and re-adding it to the
container on each show, then `set_bounds`.** All criteria pass with it, including 0 keystrokes lost under openbox.

| | (a) `Fixed` + re-add (chosen) | (b) `Overlay`, `pass_through = true` | (b') `Overlay`, `pass_through = false` |
|---|---|---|---|
| Pixel at 150,400 follows hover / shortcut | ok | ok | ok |
| Click in the overlap goes to | the chrome | the chrome | the chrome |
| Click on the page next to the chrome (x=800) | the page | the page | **lost** (the overlay child's input area was 1280 px wide; `compact.sh` fails "page click count: 0") |
| Focus under openbox, 24 keystrokes | 24/24 | 24/24 | **page field got 0 of 12** (page keys went to the chrome field, and chrome keys were lost too: `'abcxyzbcxyzbcbcxyz'` after round 4, not `abc`×4) |
| Hostile page (z-index 2147483647 + fullscreen) | chrome stays on top, also under openbox after the fullscreen request | same (Xvfb only) | same (Xvfb only) |
| Resize while shown | ok | ok | ok |
| Verdict | **chosen** | works, not chosen | **not acceptable** (PO decision 4) |

Why (a) over (b): (a) adds no widget and no GTK semantics to learn, and it never showed such a variation in the runs here (the allocation was not set through `get-child-position`: see below); (b) passes only with `pass_through = true`, and the
width GTK gives the overlay child was **not stable between runs of the same binary** (below), which I could not explain. (b) also needs the page as the
overlay's *main* child, which changes how page views are created (an `Overlay` has one main child; a second `build_gtk(&overlay)` was not tried).
Not verified: the product host is a `gtk::Layout` (ADR-0011 amendment 1), not a `Fixed`. `Layout` has `put`, `move_` and `remove` too, but the re-add was not run on it.

## Facts established

### Stacking: with the chrome below the page, `set_visible(true)` alone did not raise it on wry 0.58.2

`moteur/interface.md` §5 measured (wry 0.57.3): "a view shown again comes to the front". Replayed on 0.58.2 / gtk 0.19.0 with the chrome built **before** the page
(so it starts below), `build_gtk(&fixed)` for both, `--chrome-first 1`, with the page visible. `compact.sh` (`raise_on_show`) counts the prototype's `VIGIE_SPIKE_CHROME shown` lines,
so a lost chord cannot be read as "did not raise":

```
--raise show   (hide at creation, then set_visible(true) + set_bounds)
ok   first show: transition reported
info first show of a view hidden at creation, set_visible(true) only: 150,400 #22AA44 (chrome #336699, page #22AA44)
ok   second show: transition reported                       (sequence: show, hide, show again, as §5)
info show, hide, show again, set_visible(true) only: 150,400 #22AA44
--raise readd  (fixed.remove(&webview); fixed.put(&webview, 0, 0), then set_visible(true) + set_bounds)
ok   remove + put raises the chrome: #336699 after 111 ms
ok   hide + show again: still on top: #336699 after 104 ms
```

So on this setup `set_visible(true)` alone did not raise a view that sits below, neither on its first show nor on a second show after a hide (the chord arrived each time).
This differs from §5; cause not established (other wry version, other construction order: not isolated). Re-adding raises it (`Fixed` keeps its children in order; the last one is on top).
This matters for the product: page views are created after the chrome, so they start above it.
**Every (a) run of this document uses the chosen setup**: chrome built first, `--raise readd` (hover, shortcut, rapid, hostile, resize, focus). Cost of the re-add: not measured separately; the whole show (hover to chrome pixel) is below.

### Which view receives a click (hostile page and plain page)

`fixtures/hostile-compact.html`: a `position:fixed; inset:0; z-index:2147483647` element, a second full-height `pointer-events:none` layer,
`requestFullscreen()` on load and on every click. Chrome shown with the shortcut, then a click on the page (user gesture, fullscreen request), then a click at 150,400:

```
ok   chrome shown over the z-index 2147483647 page: #336699 after 111 ms (pixel read included)
ok   after the page's fullscreen request (click on the page): 150,400 #336699 (want #336699)
ok   click at 150,400 reached the chrome (IPC line)
ok   the page saw only its own click (800,400)
```

The chrome is a sibling GTK widget above the page widget: a page cannot cover it (z-index is inside the page's own view), and the chrome gets the click.

**Fullscreen**, under openbox (`hostile_wm` in `compact.sh`, chosen mechanism): after the click on the page the client area origin went from `160 107` to `0 0` (the toplevel is resized by the page's request),
the chrome stayed on top (`150,400 #336699`) and covered `150,900` (`#336699`): its bounds were updated. An earlier hand run (script not kept) had shown the chrome keeping its 300x800 size
(`150,900 #AA2222`); that was **not reproduced** by the kept script (2 s wait after the click instead of 1 s, readd on every show): cause of the difference not established, treat the chrome size
after a fullscreen request as not verified. Under Xvfb **without** a window manager the request has no visible effect, so the Xvfb-only `hostile` check proves only stacking and clicks. The request on load (no user gesture) was not
observed separately: not verified.

### `Overlay` details

- Main child = page, `build_gtk(&overlay)` → wry `container.add` (`wry-0.58.2/src/webkitgtk/mod.rs` l. 696-723: a `gtk::Box` is packed, a `gtk::Fixed` gets `put`,
  anything else gets `add`). The chrome is not built with `build_gtk(&overlay)` too (not tried): it is built into a holder (`Fixed` or `Box`) that is the overlay child.
- The overlay child is sized from its **natural** size with `halign = Start` (the prototype only sets `set_halign`; it does not connect `OverlaySignals::connect_get_child_position`, `gtk-0.19.0/src/signal.rs` l. 312-348, the GTK way to set the child allocation).
  Measured allocation of the `Fixed` holder (300 px asked for through the chrome view's bounds), printed by the prototype after each show:
  `w=300` in the run where the chrome was shown by hover with `pass_through=false`, `w=1280` shown by the shortcut, and `w=1280` by hover with `pass_through=true`
  (`compact.sh` prints these as `info overlay child allocation`; two further runs of a hand script gave 300 for hover, 1280 for the shortcut, 3/3 each). Cause not established. Allocating the child through `get-child-position` was **not tried**: not verified whether it removes the 300/1280 variation, so the rejection of (b') (and the "not stable" argument against (b)) rests on the default allocation only.
  With `pass_through = false` the overlay child's input area is that allocation: with 1280 px the page cannot be clicked.
- `set_overlay_pass_through(holder, true)` (`gtk-0.19.0/src/auto/overlay.rs` l. 312): the chrome still got its clicks and keys in every test here, the page got the clicks outside the chrome.
  The GTK semantics were not read at the source (C code not in the image): **not verified**, only observed.
- Holder = `gtk::Box` with the chrome view packed in it (`overlay-box`): after a resize to 1500x900 the chrome covered `400,880` (`#336699`, want page colour). Not pursued.

### Focus under openbox (ADR-0011 single toplevel model, #247)

Re-run after fixing the input wait (`wait_input` polls the last report; it used to compare a string expanded once). Show with `Ctrl+Shift+S`, click the chrome `<input>`, type `abc`, click the page `<input>`, type `xyz`; then 3 times hide, show, again. 24 keystrokes (12 + 12).
The window starts focused by a click on the page. The shortcut is caught with `connect_key_press_event` on the tao toplevel (`window.gtk_window()`), before GTK forwards to the focused view,
as `vigie-adapter-wry/src/shortcut.rs` does for `Ctrl+Shift+A` (no autorepeat guard here: XTest sends distinct presses).

```
[fixed pt=0]   ok   all 24 keystrokes reached the clicked view, 0 lost (chrome 'abcabcabcabc', page 'xyzxyzxyzxyz')
[overlay pt=1] ok   all 24 keystrokes reached the clicked view, 0 lost (chrome 'abcabcabcabc', page 'xyzxyzxyzxyz')
[overlay pt=0] FAIL round 1: page field should hold 'xyz', last report ''  … last chrome report 'abcxyzbcxyzbcbcxyz' after round 4
```

With `pass_through = false` the page keystrokes landed in the chrome (the click on the page hit the wide overlay child). Not acceptable; not worked around.
Deviation from the story: the page and the chrome report their field through an IPC line on stdout (`PAGE in=…`, `CHROME in=…`), not the window title (a child view's title is not the toplevel's);
the focus helpers `wm_probe.py wm`, `xtest_input.py` are reused, `wm_probe.py` title/origin are not (they look for a title starting with `in=`), `xdrive.py origin` replaces origin.

### Pointer hover

The prototype polls the pointer with `gdk::Window::device_position` every 16 ms (`glib::timeout_add_local`), instead of a hot-zone widget (a WebKit view may eat the motion events;
a thin `EventBox` was **not tried**). Shown when the pointer enters x < 4 (edge-triggered: a hide by the shortcut is not undone while the pointer stays there);
hidden when a hover-shown chrome loses the pointer (x ≥ 300 or outside the window).

## Measurements (conditions of `baseline.md`; each delay includes one `import` read, about 50 ms)

```
compact.sh (fixed, pt=0)
ok   pointer at x=1 shows the chrome: #336699 after 164 ms
ok   pointer leaves hides the chrome: #22AA44 after 104 ms
ok   shortcut shows: #336699 after 52 ms
ok   shortcut again hides: #22AA44 after 52 ms
ok   10 shown + 10 hidden transitions reported       (20 shortcut presses, final state hidden, 21st press shows)
ok   page right of the chrome: 400,880 #22AA44        (window grown to 1500x900 while shown; chrome follows the height, page follows the width)
```

Overlay runs: hover 157-166 ms, leave 104-105 ms, shortcut 51-54 ms. Delays are upper bounds (the first sample after the action).

Cost against the #858 baseline (`tools/spike-moteur/measure.sh startup --runs 10` and `memory --settle 3`, same Xvfb session, `/tmp/cost.sh` not kept, same page file):

| | startup median / min / max (ms) | RSS (MB) |
|---|---|---|
| #858 prototype, `--effects ""` | 293 / 282 / 383 | 671 |
| compact, `fixed` (chrome hidden at start) | 271 / 260 / 283 | 656 |
| compact, `overlay`, pass-through | 271 / 260 / 284 | 657 |

No cost: the differences are within the run-to-run noise noted in `baseline.md` (tens of ms). The chrome view exists and is loaded while hidden.

## Where it would live

`vigie-adapter-wry`: `ViewHost` gets "show the chrome over the page" (re-add to the container, then place), next to the existing `on_panel_toggle` for the shortcut
(`Ctrl+Shift+S` there would be a second chord of that module); the hover trigger belongs to the adapter too (GTK pointer), exposed to the app as an event.
`vigie-app`: a chrome-visibility state (hidden / shown, by hover or by shortcut) and its port; no GTK type crosses it.

## Not verified

- Wayland (`GDK_BACKEND=wayland`): not run, X11 only (ADR-0011). Overlay and stacking on Wayland: unknown.
- A compositing manager (none in the image). Opacity of the slid-in chrome (no animation here, that is C4).
- The re-add on a `gtk::Layout` host; the re-add during a page load or while a page view is being created.
- Why a re-show did not raise, why the overlay child width depended on how it was shown, why the fullscreen resize left the chrome at its old height.
- A request for fullscreen without user gesture (on load); other window managers than openbox.
- Real keyboard layouts (XTest, QWERTY only); IME.

## Checks

- `tools/design-spike/compact_test.sh` → ok (colour parsing and tolerance, `last_input` and `count_lines` on a recorded stdout, usage exit 2).
- `compact.sh` exit 1 on the last run (2 min): the checks of the rejected variants (`overlay` with `pass_through=false`: page click and focus; `overlay-box`: resize) fail by design; every check of (a) and (b) passes. A regression of (a) is therefore only visible in the (a) lines, not in the exit code.
