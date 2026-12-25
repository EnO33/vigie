//! Host-side pointer watch for the compact-mode hover reveal (ADR-0017 §4).
//!
//! The toplevel polls the pointer position itself, so no page script can hide or swallow the
//! left-edge hover: a page that calls `preventDefault` or covers itself with a huge `z-index`
//! changes nothing here.

use std::cell::Cell;
use std::time::Duration;

use gtk::gdk::{self, prelude::SeatExt};
use gtk::glib::{ControlFlow, SourceId, timeout_add_local};
use gtk::prelude::{IsA, WidgetExt};
use vigie_app::reveal::{PointerZone, pointer_zone};

/// Delay between two pointer reads.
pub const POLL_INTERVAL: Duration = Duration::from_millis(16);

/// The pointer position cannot be read.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum HoverError {
    /// No display, seat, pointer, or realised window.
    #[error("pointer position unavailable")]
    Unavailable,
}

/// A running pointer watch. Dropping it removes the poll source.
#[derive(Debug)]
pub struct PointerWatch(Option<SourceId>);

impl Drop for PointerWatch {
    fn drop(&mut self) {
        if let Some(id) = self.0.take() {
            id.remove();
        }
    }
}

/// The window abscissa, or `None` when the pointer is outside the `width` x `height` window
/// (negative or past the far edge, on either axis).
fn inside(x: i32, y: i32, width: i32, height: i32) -> Option<u32> {
    if y < 0 || y >= height || x >= width {
        return None;
    }
    u32::try_from(x).ok()
}

/// Reads the pointer position in the toplevel's window coordinates.
/// `device_position` reports GDK application coordinates, which are already logical px.
fn read_pointer(window: &gtk::Window) -> Result<Option<u32>, HoverError> {
    let gdk_window = window.window().ok_or(HoverError::Unavailable)?;
    let pointer = gdk::Display::default()
        .and_then(|display| display.default_seat())
        .and_then(|seat| seat.pointer())
        .ok_or(HoverError::Unavailable)?;
    let (_, x, y, _) = gdk_window.device_position(&pointer);
    Ok(inside(x, y, gdk_window.width(), gdk_window.height()))
}

/// Calls `sink` with the zone of the pointer, only when it differs from the last one reported.
/// `widths` gives the current `(chrome, window)` widths in logical px.
///
/// The first read only seeds the state and is not sent to `sink`: the caller must start from the
/// current zone itself (a pointer already resting on the edge reports nothing until it moves).
///
/// # Errors
/// [`HoverError::Unavailable`] when there is no display, seat, pointer or realised window.
pub fn watch_pointer(
    window: &impl IsA<gtk::Window>,
    widths: impl Fn() -> (u32, u32) + 'static,
    sink: impl Fn(PointerZone) + 'static,
) -> Result<PointerWatch, HoverError> {
    let window: gtk::Window = window.as_ref().clone();
    watch_with(move || read_pointer(&window), widths, sink)
}

/// [`watch_pointer`] with the pointer lookup injected; the first read fails early and seeds the last zone.
fn watch_with(
    lookup: impl Fn() -> Result<Option<u32>, HoverError> + 'static,
    widths: impl Fn() -> (u32, u32) + 'static,
    sink: impl Fn(PointerZone) + 'static,
) -> Result<PointerWatch, HoverError> {
    // The first read fails early and seeds `last`, so a quiet start emits nothing.
    let (c0, w0) = widths();
    let last = Cell::new(Some(pointer_zone(lookup()?, c0, w0)));
    let id = timeout_add_local(POLL_INTERVAL, move || {
        // A failed read (transient unrealize) keeps the last zone instead of hiding the chrome.
        if let Ok(x) = lookup() {
            let (chrome, window) = widths();
            report(&last, pointer_zone(x, chrome, window), &sink);
        }
        ControlFlow::Continue
    });
    Ok(PointerWatch(Some(id)))
}

/// Calls `sink` when `zone` differs from `last`, then remembers it.
fn report(last: &Cell<Option<PointerZone>>, zone: PointerZone, sink: &impl Fn(PointerZone)) {
    if last.replace(Some(zone)) != Some(zone) {
        sink(zone);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn negative_coordinates_are_outside() {
        assert_eq!(inside(-1, 5, 800, 600), None);
        assert_eq!(inside(5, -1, 800, 600), None);
        assert_eq!(inside(i32::MIN, 0, 800, 600), None);
    }

    #[test]
    fn past_the_far_edges_is_outside() {
        assert_eq!(inside(800, 5, 800, 600), None);
        assert_eq!(inside(5, 600, 800, 600), None);
        assert_eq!(inside(i32::MAX, 0, 800, 600), None);
    }

    #[test]
    fn inside_keeps_the_abscissa() {
        assert_eq!(inside(0, 0, 800, 600), Some(0));
        assert_eq!(inside(799, 599, 800, 600), Some(799));
    }

    #[test]
    fn only_zone_changes_are_reported() {
        let last = Cell::new(None);
        let seen = std::cell::RefCell::new(Vec::new());
        let sink = |z| seen.borrow_mut().push(z);
        for z in [
            PointerZone::Edge,
            PointerZone::Edge,
            PointerZone::Chrome,
            PointerZone::Chrome,
            PointerZone::Edge,
            PointerZone::Outside,
        ] {
            report(&last, z, &sink);
        }
        assert_eq!(
            *seen.borrow(),
            [
                PointerZone::Edge,
                PointerZone::Chrome,
                PointerZone::Edge,
                PointerZone::Outside
            ]
        );
    }

    #[test]
    fn an_unavailable_pointer_is_an_error_not_a_panic() {
        let r = watch_with(|| Err(HoverError::Unavailable), || (0, 0), |_| {});
        assert_eq!(r.err(), Some(HoverError::Unavailable));
    }
}
