//! `ViewHost`: the one `gtk::Layout` that holds the interface view and every page view (ADR-0011).

use gtk::prelude::{BoxExt, LayoutExt, WidgetExt};
use wry::{Rect, WebView, WebViewExtUnix};

use crate::environment::X11Environment;

/// The `gtk::Layout` packed in the tao window; all views share its toplevel, so GTK routes focus.
///
/// A `Layout` (not a `Fixed`) so that the views' size requests do not raise the window's
/// minimum size (ADR-0011, amendment 1).
#[derive(Debug, Clone)]
pub struct ViewHost(gtk::Layout);

impl ViewHost {
    /// Packs a new `Layout` in `window_box` (tao's `default_vbox`). The [`X11Environment`] token
    /// proves GTK is initialised.
    #[must_use]
    pub fn new(_env: X11Environment, window_box: &gtk::Box) -> Self {
        let layout = gtk::Layout::new(gtk::Adjustment::NONE, gtk::Adjustment::NONE);
        window_box.pack_start(&layout, true, true, 0);
        layout.show();
        // SPIKE #930: background paint on the Layout (tint, two-stop gradient).
        if let Ok(mode) = std::env::var("VIGIE_SPIKE_BG") {
            layout.connect_draw(move |l, cr| {
                use gtk::prelude::WidgetExt as _;
                let h = f64::from(l.allocated_height());
                if mode == "gradient" {
                    let g = gtk::cairo::LinearGradient::new(0.0, 0.0, 0.0, h);
                    g.add_color_stop_rgb(0.0, 1.0, 179.0 / 255.0, 71.0 / 255.0);
                    g.add_color_stop_rgb(1.0, 71.0 / 255.0, 118.0 / 255.0, 230.0 / 255.0);
                    let _ = cr.set_source(&g);
                } else {
                    cr.set_source_rgb(204.0 / 255.0, 214.0 / 255.0, 235.0 / 255.0);
                }
                let _ = cr.paint();
                gtk::glib::Propagation::Proceed
            });
        }
        Self(layout)
    }

    pub(crate) fn layout(&self) -> &gtk::Layout {
        &self.0
    }

    /// Places `view` at `rect`. wry leaves the bounds of a non-`Fixed` container to the adapter.
    pub(crate) fn place(&self, view: &WebView, rect: Rect) {
        let widget = view.webview();
        let scale = f64::from(widget.scale_factor());
        let (width, height): (i32, i32) = rect.size.to_logical::<i32>(scale).into();
        let (x, y): (i32, i32) = rect.position.to_logical::<i32>(scale).into();
        widget.set_size_request(width, height);
        self.0.move_(&widget, x, y);
    }
}

// SPIKE #930: card on a page view (margin, native window, X11 Shape re-applied after each allocation).
const MARGIN: i32 = 12;
const RADIUS: f64 = 12.0;

fn card_shape(w: i32, h: i32) -> gtk::cairo::Region {
    let region = gtk::cairo::Region::create();
    for y in 0..h {
        let edge = f64::from(y.min(h - 1 - y));
        let inset = if edge < RADIUS {
            let dy = RADIUS - edge - 0.5;
            (RADIUS - (RADIUS * RADIUS - dy * dy).max(0.0).sqrt()).round()
        } else {
            0.0
        };
        let x = inset as i32;
        let _ = region.union_rectangle(&gtk::cairo::RectangleInt::new(x, y, (w - 2 * x).max(0), 1));
    }
    region
}

impl ViewHost {
    pub(crate) fn card_on() -> bool {
        std::env::var_os("VIGIE_SPIKE_CARD").is_some()
    }

    /// Like `place`, with the card margin when the spike is on.
    pub(crate) fn place_page(&self, view: &WebView, rect: Rect) {
        if !Self::card_on() {
            return self.place(view, rect);
        }
        let widget = view.webview();
        let scale = f64::from(widget.scale_factor());
        let (w, h): (i32, i32) = rect.size.to_logical::<i32>(scale).into();
        let (x, y): (i32, i32) = rect.position.to_logical::<i32>(scale).into();
        let min = std::env::var_os("VIGIE_SPIKE_MIN1").is_some();
        widget.set_size_request(if min { 1 } else { (w - 2 * MARGIN).max(1) }, if min { 1 } else { (h - 2 * MARGIN).max(1) });
        self.0.move_(&widget, x + MARGIN, y + MARGIN);
        // Size follows through size_allocate when min=1: ask for the size explicitly.
        if min {
            widget.size_allocate(&gtk::Allocation::new(x + MARGIN, y + MARGIN, (w - 2 * MARGIN).max(1), (h - 2 * MARGIN).max(1)));
        }
    }

    /// Makes the page view native and keeps the shape on it. Returns whether the native window exists.
    pub(crate) fn enable_card(view: &WebView) -> bool {
        use gtk::prelude::WidgetExt as _;
        let widget = view.webview();
        let shapes = widget.display().supports_shapes();
        eprintln!("spike-930: supports_shapes={shapes}");
        let native = if !shapes || std::env::var_os("VIGIE_SPIKE_NONATIVE").is_some() {
            false
        } else {
            widget.window().is_some_and(|w| {
                w.ensure_native()
            })
        };
        eprintln!("spike-930: native={native}");
        if !native {
            return false;
        }
        let variant = std::env::var("VIGIE_SPIKE_VARIANT").unwrap_or_default();
        widget.connect_size_allocate(move |v, a| {
            let (v, w, h) = (v.clone(), a.width(), a.height());
            let variant = variant.clone();
            let delayed = variant.contains('A');
            if variant.contains('G') {
                let v2 = v.clone();
                v2.hide();
                let v3 = v.clone();
                gtk::glib::timeout_add_local_once(std::time::Duration::from_millis(80), move || {
                    v3.shape_combine_region(Some(&card_shape(w, h)));
                    v3.show();
                    eprintln!("spike-930: shape {w}x{h} variant=G");
                });
                return;
            }
            let apply = move || {
                let hide = variant.contains('F') && v.is_visible();
                if hide {
                    v.hide();
                }
                if variant.contains('E') {
                    v.shape_combine_region(None);
                }
                v.shape_combine_region(Some(&card_shape(w, h)));
                if hide {
                    v.show();
                }
                if variant.contains('D') {
                    if let Some(win) = v.window() {
                        win.hide();
                        win.show();
                    }
                }
                eprintln!("spike-930: shape {w}x{h} variant={variant}");
                if let Some(p) = v.parent() {
                    p.queue_draw();
                    if variant.contains('B') {
                        if let Some(win) = p.window() {
                            win.invalidate_rect(None, true);
                        }
                    }
                    if variant.contains('C') {
                        if let Some(top) = v.toplevel() {
                            top.queue_draw();
                        }
                    }
                }
            };
            if delayed {
                gtk::glib::timeout_add_local_once(std::time::Duration::from_millis(50), apply);
            } else {
                gtk::glib::idle_add_local_once(apply);
            }
        });
        true
    }
}
