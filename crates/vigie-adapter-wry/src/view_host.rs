//! `ViewHost`: the one `gtk::Layout` that holds the interface view and every page view (ADR-0011).

use std::cell::Cell;
use std::rc::Rc;

use gtk::cairo::{Context, LinearGradient};
use gtk::glib::Propagation;
use gtk::prelude::{BoxExt, Cast, ContainerExt, LayoutExt, WidgetExt};
use vigie_app::appearance::WindowBackground;
use vigie_app::design::Rgb;
use vigie_app::ports::WindowSurface;
use wry::{Rect, WebView, WebViewExtUnix};

use crate::chrome::ChromeError;
use crate::environment::X11Environment;

/// The `gtk::Layout` packed in the tao window; all views share its toplevel, so GTK routes focus.
///
/// A `Layout` (not a `Fixed`) so that the views' size requests do not raise the window's
/// minimum size (ADR-0011, amendment 1).
#[derive(Debug, Clone)]
pub struct ViewHost {
    layout: gtk::Layout,
    background: Rc<Cell<Option<WindowBackground>>>,
}

impl ViewHost {
    /// Packs a new `Layout` in `window_box` (tao's `default_vbox`). The [`X11Environment`] token
    /// proves GTK is initialised.
    #[must_use]
    pub fn new(_env: X11Environment, window_box: &gtk::Box) -> Self {
        let layout = gtk::Layout::new(gtk::Adjustment::NONE, gtk::Adjustment::NONE);
        window_box.pack_start(&layout, true, true, 0);
        layout.show();
        let background = Rc::new(Cell::new(None));
        let current = Rc::clone(&background);
        layout.connect_draw(move |widget, cr| {
            if let Some(shown) = current.get() {
                fill(cr, shown, f64::from(widget.allocated_height()));
            }
            Propagation::Proceed
        });
        Self { layout, background }
    }

    pub(crate) fn layout(&self) -> &gtk::Layout {
        &self.layout
    }

    /// Places `view` at `rect`. wry leaves the bounds of a non-`Fixed` container to the adapter.
    pub(crate) fn place(&self, view: &WebView, rect: Rect) {
        let widget = view.webview();
        let scale = f64::from(widget.scale_factor());
        let (width, height): (i32, i32) = rect.size.to_logical::<i32>(scale).into();
        let (x, y): (i32, i32) = rect.position.to_logical::<i32>(scale).into();
        widget.set_size_request(width, height);
        self.layout.move_(&widget, x, y);
    }

    /// Moves `view` to the top of the stacking order, then places it at `rect`. A `Layout` stacks
    /// children in insertion order: remove and re-put is the only way up. The `GdkWindow` is raised on
    /// every call, since mapping another view can change what is drawn on top. A view that held
    /// the keyboard keeps it: unparenting drops the widget focus.
    pub(crate) fn raise(&self, view: &WebView, rect: Rect) -> Result<(), ChromeError> {
        // `widget` holds a reference, so `remove` does not destroy the view.
        let widget = view.webview();
        if widget
            .parent()
            .is_none_or(|p| p != *AsRef::<gtk::Widget>::as_ref(&self.layout))
        {
            return Err(ChromeError::Detached);
        }
        let on_top = self
            .layout
            .children()
            .last()
            .is_some_and(|top| top == widget.upcast_ref::<gtk::Widget>());
        if !on_top {
            let focused = widget.is_focus();
            self.layout.remove(&widget);
            self.layout.put(&widget, 0, 0);
            if focused {
                widget.grab_focus();
            }
        }
        if let Some(window) = widget.window() {
            window.raise();
        }
        self.place(view, rect);
        Ok(())
    }

    /// Gives the keyboard to the topmost visible view other than `chrome`. With no visible page the
    /// focus goes nowhere. A hidden widget keeps the focus and keys would go nowhere.
    pub(crate) fn hand_focus_to_page(&self, chrome: &WebView) {
        let widget = chrome.webview();
        let chrome_widget: &gtk::Widget = widget.upcast_ref();
        if let Some(page) = self
            .layout
            .children()
            .iter()
            .rev()
            .find(|w| *w != chrome_widget && w.is_visible())
        {
            page.grab_focus();
        }
    }
}

impl WindowSurface for ViewHost {
    fn paint(&self, background: WindowBackground) {
        self.background.set(Some(background));
        self.layout.queue_draw();
    }
}

fn channels(colour: Rgb) -> (f64, f64, f64) {
    let unit = |c: u8| f64::from(c) / 255.0;
    (unit(colour.r()), unit(colour.g()), unit(colour.b()))
}

/// Fills the clip with the tint, or with a top-to-bottom gradient of `height`.
fn fill(cr: &Context, background: WindowBackground, height: f64) {
    // The context is shared with the other draw handlers: leave its source as found.
    if cr.save().is_err() {
        return;
    }
    paint_source(cr, background, height);
    // `restore` on a context already in error is a no-op (cairo-rs `Context::restore`): nothing to handle.
    cr.restore().ok();
}

fn paint_source(cr: &Context, background: WindowBackground, height: f64) {
    let (r, g, b) = channels(background.start);
    match background.end {
        None => cr.set_source_rgb(r, g, b),
        Some(end) => {
            let gradient = LinearGradient::new(0.0, 0.0, 0.0, height);
            gradient.add_color_stop_rgb(0.0, r, g, b);
            let (er, eg, eb) = channels(end);
            gradient.add_color_stop_rgb(1.0, er, eg, eb);
            if cr.set_source(&gradient).is_err() {
                return;
            }
        }
    }
    // A cairo error leaves the window unpainted this frame; the next draw retries.
    cr.paint().ok();
}
