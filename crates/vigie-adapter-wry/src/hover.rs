//! Host-side pointer watch for the compact-mode hover reveal (ADR-0017 §4).
//!
//! The toplevel polls the pointer position itself, so no page script can hide or swallow the
//! left-edge hover: a page that calls `preventDefault` or covers itself with a huge `z-index`
//! changes nothing here.

use std::cell::Cell;
use std::marker::PhantomData;
use std::rc::Rc;
use std::time::Duration;

use gtk::gdk::{
    self,
    prelude::{DeviceExt, SeatExt},
};
use gtk::glib::thread_guard::ThreadGuard;
use gtk::glib::{ControlFlow, MainContext, Priority, Source, timeout_source_new};
use gtk::prelude::{IsA, ObjectExt, WidgetExt};
use vigie_app::reveal::{PointerZone, pointer_zone};

/// Delay between two pointer reads.
pub const POLL_INTERVAL: Duration = Duration::from_millis(16);

/// The pointer position cannot be read.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum HoverError {
    /// No display, seat, pointer, or realised window.
    #[error("pointer position unavailable")]
    Unavailable,
    /// The watched window was destroyed: the watch stops.
    #[error("watched window destroyed")]
    WindowGone,
}

/// A running pointer watch. Dropping it removes the poll source.
///
/// It is `!Send`: the source lives in the creating thread's default main context.
///
/// ```compile_fail
/// fn assert_send<T: Send>() {}
/// assert_send::<vigie_adapter_wry::PointerWatch>();
/// ```
#[derive(Debug)]
pub struct PointerWatch {
    source: Source,
    _not_send: PhantomData<Rc<()>>,
}

impl Drop for PointerWatch {
    fn drop(&mut self) {
        // `SourceId::remove` panics when the source is already gone; the held `Source` knows.
        if !self.source.is_destroyed() {
            self.source.destroy();
        }
    }
}

/// The window abscissa, or `None` when the pointer is above, below or left of the window.
/// The right edge is not checked here: `pointer_zone` does it with the width from `widths`.
fn inside(x: i32, y: i32, height: i32) -> Option<u32> {
    if y < 0 || y >= height {
        return None;
    }
    u32::try_from(x).ok()
}

/// Reads the pointer position in the toplevel's window coordinates.
/// When the window under the pointer (`window_at_position`) is not Vigie's toplevel (another
/// client's window, or one of Vigie's own popups), the pointer reads `Outside` (`None`).
/// `device_position` reports GDK application coordinates, which are already logical px.
fn read_pointer(
    window: &gtk::glib::WeakRef<gtk::Window>,
    pointer: &gdk::Device,
) -> Result<Option<u32>, HoverError> {
    let window = window.upgrade().ok_or(HoverError::WindowGone)?;
    let gdk_window = window.window().ok_or(HoverError::Unavailable)?;
    // `device_position` cannot tell: its window is `None` even uncovered. `window_at_position` is
    // `None` over another client's window (GDK does not know that tree): not over Vigie.
    let (under, _, _) = pointer.window_at_position();
    if under.is_none_or(|w| w.toplevel() != gdk_window) {
        return Ok(None);
    }
    let (_, x, y, _) = gdk_window.device_position(pointer);
    Ok(inside(x, y, gdk_window.height()))
}

/// Calls `sink` with the zone of the pointer, only when it differs from the last one reported.
/// `widths` gives the current `(chrome, window)` widths in logical px.
///
/// The first successful read is always sent to `sink`, so a pointer already resting on the edge
/// is reported without moving.
///
/// # Errors
/// [`HoverError::Unavailable`] when there is no display, seat, pointer or realised window.
pub fn watch_pointer(
    window: &impl IsA<gtk::Window>,
    widths: impl Fn() -> (u32, u32) + 'static,
    sink: impl Fn(PointerZone) + 'static,
) -> Result<PointerWatch, HoverError> {
    // Looked up once; the poll holds the window weakly so it cannot outlive it.
    let pointer = gdk::Display::default()
        .and_then(|display| display.default_seat())
        .and_then(|seat| seat.pointer())
        .ok_or(HoverError::Unavailable)?;
    let window = window.as_ref().downgrade();
    watch_with(
        &MainContext::default(),
        move || read_pointer(&window, &pointer),
        widths,
        sink,
    )
}

/// [`watch_pointer`] with the context and the pointer lookup injected.
fn watch_with(
    context: &MainContext,
    lookup: impl Fn() -> Result<Option<u32>, HoverError> + 'static,
    widths: impl Fn() -> (u32, u32) + 'static,
    sink: impl Fn(PointerZone) + 'static,
) -> Result<PointerWatch, HoverError> {
    // The first read fails early; `last` starts empty so the first tick reports the current zone.
    lookup()?;
    let last = Cell::new(None);
    let poll = ThreadGuard::new(move || match lookup() {
        Err(HoverError::WindowGone) => ControlFlow::Break,
        // A failed read (transient unrealize) keeps the last zone instead of hiding the chrome.
        Err(HoverError::Unavailable) => ControlFlow::Continue,
        Ok(x) => {
            let (chrome, window) = widths();
            report(&last, pointer_zone(x, chrome, window), &sink);
            ControlFlow::Continue
        }
    });
    // The source is dispatched by the context's owning thread, the only one that touches `poll`.
    let source = timeout_source_new(POLL_INTERVAL, None, Priority::DEFAULT, move || {
        (poll.get_ref())()
    });
    source.attach(Some(context));
    Ok(PointerWatch {
        source,
        _not_send: PhantomData,
    })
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
        assert_eq!(inside(-1, 5, 600), None);
        assert_eq!(inside(5, -1, 600), None);
        assert_eq!(inside(i32::MIN, 0, 600), None);
    }

    #[test]
    fn below_the_window_is_outside() {
        assert_eq!(inside(5, 600, 600), None);
        assert_eq!(inside(0, i32::MAX, 600), None);
    }

    #[test]
    fn inside_keeps_the_abscissa() {
        assert_eq!(inside(0, 0, 600), Some(0));
        assert_eq!(inside(799, 599, 600), Some(799));
    }

    #[test]
    fn only_zone_changes_are_reported() {
        let last = Cell::new(Some(PointerZone::Outside));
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

    /// Runs every due poll of `ctx` (private to the test, so no other thread can own it).
    fn dispatch(ctx: &MainContext) {
        std::thread::sleep(POLL_INTERVAL.saturating_mul(3));
        while ctx.iteration(false) {}
    }

    #[test]
    fn dropping_a_watch_whose_source_is_gone_does_not_panic() {
        let ctx = MainContext::new();
        let watch = watch_with(&ctx, || Ok(None), || (0, 0), |_| {}).expect("watch");
        watch.source.destroy();
        drop(watch);
    }

    #[test]
    fn dropping_a_watch_removes_its_source() {
        let ctx = MainContext::new();
        let watch = watch_with(&ctx, || Ok(None), || (0, 0), |_| {}).expect("watch");
        let source = watch.source.clone();
        drop(watch);
        assert!(source.is_destroyed());
    }

    #[test]
    fn a_destroyed_window_stops_the_watch_without_reporting() {
        let ctx = MainContext::new();
        let reported = Rc::new(Cell::new(false));
        let flag = Rc::clone(&reported);
        let gone = Rc::new(Cell::new(false));
        let lookup_gone = Rc::clone(&gone);
        // The lookup fails before the first tick reads a position: any report would flip `reported`.
        let watch = watch_with(
            &ctx,
            move || {
                if lookup_gone.get() {
                    Err(HoverError::WindowGone)
                } else {
                    Ok(Some(5))
                }
            },
            || (200, 800),
            move |_| flag.set(true),
        )
        .expect("watch");
        gone.set(true);
        dispatch(&ctx);
        assert!(watch.source.is_destroyed());
        assert!(!reported.get());
    }

    #[test]
    fn a_still_pointer_is_reported_once() {
        let ctx = MainContext::new();
        let seen = Rc::new(std::cell::RefCell::new(Vec::new()));
        let log = Rc::clone(&seen);
        let _watch = watch_with(
            &ctx,
            || Ok(Some(5)),
            || (200, 800),
            move |z| log.borrow_mut().push(z),
        )
        .expect("watch");
        dispatch(&ctx);
        dispatch(&ctx);
        assert_eq!(*seen.borrow(), [PointerZone::Chrome]);
    }

    #[test]
    fn an_unavailable_pointer_is_an_error_not_a_panic() {
        let r = watch_with(
            &MainContext::new(),
            || Err(HoverError::Unavailable),
            || (0, 0),
            |_| {},
        );
        assert_eq!(r.err(), Some(HoverError::Unavailable));
    }
}
