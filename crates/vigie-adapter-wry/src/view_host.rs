//! `ViewHost`: the one `gtk::Fixed` that holds the interface view and every page view (ADR-0011).

use gtk::prelude::{BoxExt, FixedExt, WidgetExt};
use wry::{Rect, WebView, WebViewExtUnix};

use crate::environment::X11Environment;

/// The `gtk::Fixed` packed in the tao window; all views share its toplevel, so GTK routes focus.
#[derive(Debug, Clone)]
pub struct ViewHost(gtk::Fixed);

impl ViewHost {
    /// Packs a new `Fixed` in `window_box` (tao's `default_vbox`). The [`X11Environment`] token
    /// proves GTK is initialised.
    #[must_use]
    pub fn new(_env: X11Environment, window_box: &gtk::Box) -> Self {
        let fixed = gtk::Fixed::new();
        window_box.pack_start(&fixed, true, true, 0);
        fixed.show_all();
        Self(fixed)
    }

    pub(crate) fn fixed(&self) -> &gtk::Fixed {
        &self.0
    }

    /// Places `view` at `rect`, and keeps it there across relayouts.
    ///
    /// shortcut: wry 0.57.3 loses Fixed bounds on relayout, remove with wry >= 0.58.0 (#1930):
    /// its `set_bounds` only calls `size_allocate`, so a window resize puts the view back.
    pub(crate) fn place(&self, view: &WebView, rect: Rect) -> Result<(), wry::Error> {
        view.set_bounds(rect)?;
        let widget = view.webview();
        let scale = f64::from(widget.scale_factor());
        let (width, height): (i32, i32) = rect.size.to_logical::<i32>(scale).into();
        let (x, y): (i32, i32) = rect.position.to_logical::<i32>(scale).into();
        widget.set_size_request(width, height);
        self.0.move_(&widget, x, y);
        // A hidden view keeps its old allocation when shown, unless a relayout is requested.
        widget.queue_resize();
        Ok(())
    }
}
