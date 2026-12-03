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
        // A hidden view keeps its old allocation when shown, unless a relayout is requested.
        widget.queue_resize();
    }
}
