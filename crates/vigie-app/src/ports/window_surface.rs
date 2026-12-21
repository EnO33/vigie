//! Port `WindowSurface`: what is painted behind the views. Numbers only, no toolkit type
//! (ADR-0016 §5, ADR-0014 C2).

use crate::appearance::WindowBackground;

/// The window background, behind the chrome and the page views.
///
/// Main thread only.
pub trait WindowSurface {
    /// Shows `background` from now on and queues a redraw. No view is re-created.
    fn paint(&self, background: WindowBackground);
}
