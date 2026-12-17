# ADR-0011 — All web views in one `gtk::Fixed` inside the tao window (`build_gtk`)

- Status: proposed (accepted by the board on merge)
- Amended by: ADR-0014
- Date: 2026-12-02
- Issue: #247. Amends ADR-0004, section "Capabilities", bullet "Several views per window", and
  "Known limits", bullet "`build_as_child`: X11 only on Linux".

## Context

Under a real window manager no text field in Vigie receives keystrokes (#247, measured by the
board under WSLg/Weston). Both `WryChrome` (`crates/vigie-adapter-wry/src/chrome.rs` l. 145) and
`WryPageEngine` (`engine.rs` l. 148) build their views with `build_as_child`. In wry 0.57.3 this
creates, per view, a plain X child window of the tao window plus a **separate GTK toplevel**
that hosts the WebKit widget (`wry-0.57.3/src/webkitgtk/mod.rs` l. 143-195, `new_x11`,
`create_container_x11_window`, `create_gtk_window`). The window manager gives X input focus to
the tao toplevel; a click in a view does not move it, so key events never reach the view.
Under Xvfb without a window manager focus follows the pointer, which is why the gates are green.

ADR-0004 recorded "keyboard focus … **not tested**" for this layout. It is now tested, and it fails.

Two options were on the table (#247): (1) `build_gtk` into a `gtk::Fixed` of the tao window,
(2) keep `build_as_child` and move X focus by hand on every button press
(`gdk_window_focus`/`XSetInputFocus`).

## Facts verified at the source (2026-12-02)

Sources read in `/usr/local/cargo/registry/src/index.crates.io-1949cf8c6b5b557f/`.

| # | Fact | Proof |
|---|---|---|
| F1 | wry recommends `build_gtk` with a `gtk::Fixed` for several webviews on Linux, and shows it packed in tao's default `gtk::Box`. | `wry-0.57.3/src/lib.rs` l. 113-145 |
| F2 | `build_gtk` → `InnerWebView::new_gtk(container, …)`: no X11 window, no extra toplevel, no `X11Display` `unwrap`. For a container of type `GtkFixed`, `add_to_container` calls `set_size_request(w, h)` and `Fixed::put(webview, x, y)` from `with_bounds`. | `wry-0.57.3/src/lib.rs` l. 2061-2069; `webkitgtk/mod.rs` l. 249, 326, 691-728 |
| F3 | **wry 0.57.3 bug**: for a view in a `gtk::Fixed`, `set_bounds` only calls `size_allocate` (l. 993-997). It neither updates the size request nor calls `Fixed::move_`, so the next layout pass of the `Fixed` (a window resize) puts the view back at its first position and size. | `wry-0.57.3/src/webkitgtk/mod.rs` l. 978-1000 |
| F4 | Fixed upstream in wry **0.58.0** (#1930): `set_bounds` calls `set_size_request` and `fixed.move_`. | `wry-0.58.2/CHANGELOG.md` l. 16-23; `wry-0.58.2/src/webkitgtk/mod.rs` l. 990-1017 |
| F5 | wry 0.58.x moves to `gtk` 0.19, `gdkx11` 0.19 and `webkit2gtk` 3 (this workspace: 0.18 / 2). wry 0.58.0 was published 2026-11-25T12:06Z, 0.58.2 on 2026-11-26T11:07Z (0.58.1 yanked), MSRV 1.92. | `wry-0.58.2/Cargo.toml` l. 200-222; crates.io API `GET /api/v1/crates/wry/versions` |
| F6 | tao exposes the window's default `gtk::Box` with `WindowExtUnix::default_vbox() -> Option<&gtk::Box>` (`None` only if disabled by the builder). | `tao-0.37.3/src/platform/unix.rs` l. 80-98 |
| F7 | `WebView::focus()` is `grab_focus()` on the WebKit widget: it moves GTK focus inside a toplevel, not X focus between toplevels. | `wry-0.57.3/src/webkitgtk/mod.rs` l. 1044-1047 |
| F8 | Debian trixie ships `openbox` 3.6.1-12. | `https://sources.debian.org/api/src/openbox/` |

## Decision

### 1. Option (1): every view is a widget of one `gtk::Fixed` in the tao window

- The shell takes tao's `default_vbox()`, the adapter packs **one** `gtk::Fixed` in it (expand,
  fill) and builds the interface view and every page view with `build_gtk(&fixed)`.
  `build_as_child` is no longer used on Linux.
- All views share the tao toplevel, so the window manager focuses one window and GTK routes
  keystrokes to the widget that has GTK focus. **Not verified yet**: that a click on a WebKit
  widget gives it GTK focus by itself. The fix story proves it with the regression test; if it
  does not, the adapter calls `WebView::focus()` (F7) on button press, which is enough inside
  one toplevel.
- Option (2) is rejected: it keeps one GTK toplevel per view, so it fights GTK on every click,
  keyboard shortcut and window re-activation (focus moved with `gdk::Window::focus`, which wry's
  `focus_parent` already calls, `webkitgtk/mod.rs` l. 1049-1054), depends on the window manager
  honouring those requests (not verified for any WM), and stays X11-only.

### 2. Stay on wry 0.57.3; the adapter works around F3

The adapter keeps its own `set_bounds` wrapper: after `WebView::set_bounds`, it calls
`set_size_request(w, h)` on the WebKit widget (`WebViewExtUnix::webview()`) and
`Fixed::move_(widget, x, y)` on the shared `Fixed`. Marked
`shortcut: wry 0.57.3 loses Fixed bounds on relayout (F3), remove with wry >= 0.58.0 (F4)`.

Not upgrading here: wry 0.58 changes the whole gtk-rs stack (F5), which ADR-0004 requires to be
measured again (network capture, isolation). That upgrade is its own story; this fix must not
wait for it.

### 3. Regression test with a window manager

The factory image gets a window manager (`openbox`, F8; `docker/` is protected, so the board
adds it). A scenario runs Vigie under Xvfb **with openbox**, clicks a field, types, and checks
where the text lands, in both directions (page → URL bar, URL bar → page).

## Consequences

- ADR-0004 "Several views per window: `build_as_child` …" now reads `build_gtk` into one
  `gtk::Fixed`. Its known limit "`build_as_child` panics without an X11 display" no longer applies
  to the views; `X11Environment` stays (GDK backend still forced to X11; Wayland is not opened by
  this ADR and is **not tested**).
- Views are no longer X windows. Every check that reads view geometry from the X window tree
  (`tools/engine/window_tree.py` and its callers, e.g. `shell_scenario.sh` `has_layout`) must read
  it another way. Stacking: hidden page views are `hide()`n, so overlapping views in the `Fixed`
  are not drawn; **not tested** beyond that.
- ADR-0004 limits "150 px view stays black" and "page views start at x = 313" were measured with
  `build_as_child`; they are **not verified** under `build_gtk`.
- Stories: #257 (board: openbox in the image), #258 (switch to `build_gtk`; red test: the WebKit
  widget's toplevel is the tao window), #259 (window-manager regression scenario, blocked by #257
  and #258).

## Amendment 1 (2026-12-03): `gtk::Layout` instead of `gtk::Fixed`

Issue: #258, review B2 of PR #267.

### Context

With the decision above, every view is a child of a `gtk::Fixed` with `set_size_request(w, h)`
(by wry at creation, F2, and by the adapter's F3 workaround). A `Fixed` requests the extent of its
children, and through tao's default box that request becomes the tao window's minimum size. The
review measured `WM_NORMAL_HINTS` under Xvfb: `PMinSize 0 0` on `main`, `800 600` at start with
PR #267, `1280 800` after a resize. Under a real window manager the window can no longer shrink.

### Facts verified (2026-12-03)

Sources in `/usr/local/cargo/registry/src/index.crates.io-1949cf8c6b5b557f/`; the workspace
now resolves wry **0.57.4** (`Cargo.lock`).

| # | Fact | Proof |
|---|---|---|
| F9 | wry 0.57.4 `add_to_container` matches the container by exact type name: `"GtkBox"` → `pack_start`, `"GtkFixed"` → `set_size_request` + `put` and `is_in_fixed_parent = true`, anything else → `container.add(webview)`. | `wry-0.57.4/src/webkitgtk/mod.rs` l. 691-728 |
| F10 | wry 0.57.4 `set_bounds` without an X11 child window only acts when `is_in_fixed_parent` (`size_allocate`); for any other container it does nothing. `bounds()` then returns position (0, 0) and the allocated size. F3 is unchanged in 0.57.4 (its CHANGELOG lists no Linux bounds fix). | `wry-0.57.4/src/webkitgtk/mod.rs` l. 949-1000; `wry-0.57.4/CHANGELOG.md` l. 3-8 |
| F11 | gtk-rs 0.18.2 exposes `gtk::Layout` with `put`, `move_` (`LayoutExt`) and `PolicyType::External`. | `gtk-0.18.2/src/auto/layout.rs` l. 366-378; `gtk-0.18.2/src/auto/enums.rs` l. 5422-5423 |
| F12 | Measured with gtk 0.18.2 on GTK 3.24.49 under Xvfb: a child with `set_size_request(1280, 800)` placed at (313, 40) in a container packed (expand, fill) in a vertical `gtk::Box` of a toplevel. `Fixed`: toplevel minimum 1593x840, the window cannot be made smaller. `Layout`: minimum 0x0, window resized to 300x200, child allocation still (313, 40, 1280x800). `Fixed` in a `ScrolledWindow` with `PolicyType::External` on both axes: same as `Layout`. | throwaway probe (`gtk::Widget::preferred_size`, `allocation`), output quoted in #258 |

### Decision

1. **The view host is one `gtk::Layout`** (not a `Fixed`), packed (expand, fill) in tao's
   `default_vbox()`. Views are still built with `build_gtk(&layout)`; per F9 wry adds them with
   `container.add` (position (0, 0)) and leaves their bounds to the adapter.
2. **The adapter owns all placement.** One helper places a view at a `Rect`:
   `widget.set_size_request(w, h)` then `layout.move_(widget, x, y)` (no `queue_resize`: #581 removed it;
   wry 0.58.2 `set_visible(true)` does it, `wry-0.58.2/src/webkitgtk/mod.rs` l. 1052-1055, re-check on each wry upgrade). It is used at creation, by `set_page_area` (engine) and
   `set_area` (chrome). `WebView::set_bounds` is no longer relied on (F10, it is a no-op here),
   so the F3 `shortcut:` comment goes away: this is not a workaround of a wry bug any more, it
   is the design. Nothing reads `WebView::bounds()` for placement (F10, position would be 0, 0).
3. The `ScrolledWindow` + `External` variant is rejected: it works (F12) but adds two widgets
   (`ScrolledWindow` and the implicit `Viewport`) for the same result.
4. `ViewHost` keeps its name and API; only the wrapped widget changes.

### Regression check (story #258, PR #267)

In `crates/vigie-adapter-wry/tests/x11.rs`: build the host and views in a tao window, call
`set_page_area` with an area larger than the window, resize the window larger then smaller and
wait for the new size. **Then** the toplevel's minimum request
(`gtk_window().preferred_size().0`, the source of the `PMinSize` hint) is **strictly below** the
current window size on both axes, and the page view's allocation is still the requested area.
This test is red with a `gtk::Fixed` host (F12) and green with `gtk::Layout`.

### Consequences

- Section "Decision" 1 and 2 above read `gtk::Layout` wherever they say `gtk::Fixed`; F2 and F3
  describe wry's `Fixed` path, which Vigie no longer takes.
- The future wry 0.58 upgrade (F4) has nothing to remove here: placement never depended on it.
- **Not verified**: that a click in a WebKit widget inside a `Layout` gives it GTK focus (same
  open point as before, proven by #259); `PMinSize` read under a real window manager.
