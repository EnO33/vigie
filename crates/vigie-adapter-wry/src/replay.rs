//! Gives a key press that `WebKit` replays back to the view that sent it.
//!
//! `WebKitGTK` sends every key press to the web process. When the process does not handle it, the
//! view sets a "forward the next key" flag on itself and re-dispatches the press through the
//! toplevel, which hands it to whichever widget has the focus *then*. If the focus moved in
//! between (the reveal chord moves it from the page to the chrome while the modifier presses are
//! still in flight), the replay lands on the other view and the flag stays set on the sender: the
//! first key typed there later goes to the GTK parent class and is lost (#1183).
//!
//! The toplevel sees each press twice: first pass, then replay. [`ReplayLog`] remembers where
//! each first pass went and names the widget a replay must be redirected to.

use std::cell::RefCell;
use std::collections::VecDeque;

use gtk::glib::{Propagation, SignalHandlerId, WeakRef};
use gtk::prelude::{Cast, GtkWindowExt, IsA, ObjectExt, WidgetExt};

/// `WebKit` replies in order, so a few entries cover the presses in flight.
const CAPACITY: usize = 8;

/// A key press as the toplevel sees it: the same press carries the same identity on replay, while
/// an autorepeat of the same key has a new time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct KeyId {
    time: u32,
    code: u16,
}

impl KeyId {
    pub(crate) const fn new(time: u32, code: u16) -> Self {
        Self { time, code }
    }
}

/// Where the first pass of each recent press went; `T` identifies a view.
pub(crate) struct ReplayLog<T> {
    seen: VecDeque<(KeyId, T)>,
}

impl<T> Default for ReplayLog<T> {
    fn default() -> Self {
        Self {
            seen: VecDeque::new(),
        }
    }
}

impl<T: PartialEq> ReplayLog<T> {
    /// Notes a press about to go to `target`. Returns the view it must go to instead when it is a
    /// replay whose first pass went to another view.
    ///
    /// A press with `time == 0` is treated as synthetic (`XSendEvent`) and never matched: it could
    /// pair with an unrelated entry.
    pub(crate) fn press(&mut self, key: KeyId, target: T) -> Option<T> {
        if key.time == 0 {
            return None;
        }
        if let Some(at) = self.seen.iter().position(|(seen, _)| *seen == key) {
            let (_, first) = self.seen.remove(at)?;
            return (first != target).then_some(first);
        }
        if self.seen.len() == CAPACITY {
            self.seen.pop_front();
        }
        self.seen.push_back((key, target));
        None
    }
}

/// Redirects each replayed key press of `window` to the view that sent it (see the module docs).
/// Connect it on the toplevel, before the window's default handler forwards the key.
///
/// The log holds weak references, so it never keeps a closed view alive. A sender that is gone or
/// not realized gets no redirect. `Propagation::Stop` on a redirected press also skips the
/// `GtkWindow` default key bindings for that press.
///
/// A press while the window has no focus widget is not logged, so its replay is not redirected:
/// speculative, and no worse than before #1183.
///
/// Returns the handler, for a caller that must disconnect it.
#[must_use]
pub fn on_replay(window: &impl IsA<gtk::Window>) -> SignalHandlerId {
    let log = RefCell::new(ReplayLog::<WeakRef<gtk::Widget>>::default());
    let window: &gtk::Window = window.upcast_ref();
    window.connect_key_press_event(move |top, event| {
        let Some(focus) = top.focused_widget() else {
            return Propagation::Proceed;
        };
        let key = KeyId::new(event.time(), event.hardware_keycode());
        let redirect = log.borrow_mut().press(key, focus.downgrade());
        let sender = redirect
            .and_then(|sender| sender.upgrade())
            .filter(WidgetExt::is_realized);
        if let Some(sender) = sender {
            sender.event(event);
            Propagation::Stop
        } else {
            Propagation::Proceed
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const CTRL: KeyId = KeyId::new(10, 37);

    #[test]
    fn a_synthetic_press_with_time_zero_is_never_matched() {
        let mut log = ReplayLog::default();
        let synthetic = KeyId::new(0, 37);
        log.press(synthetic, 1);
        assert_eq!(log.press(synthetic, 2), None);
    }

    #[test]
    fn a_first_pass_goes_where_it_was_headed() {
        assert_eq!(ReplayLog::default().press(CTRL, 1), None);
    }

    #[test]
    fn a_replay_on_the_same_view_goes_on() {
        let mut log = ReplayLog::default();
        log.press(CTRL, 1);
        assert_eq!(log.press(CTRL, 1), None);
    }

    #[test]
    fn a_replay_on_another_view_goes_back_to_the_sender() {
        let mut log = ReplayLog::default();
        log.press(CTRL, 1);
        assert_eq!(log.press(CTRL, 2), Some(1));
    }

    #[test]
    fn a_replay_is_matched_once() {
        let mut log = ReplayLog::default();
        log.press(CTRL, 1);
        log.press(CTRL, 2);
        assert_eq!(log.press(CTRL, 2), None);
    }

    #[test]
    fn an_autorepeat_with_a_new_time_is_a_first_pass() {
        let mut log = ReplayLog::default();
        log.press(CTRL, 1);
        assert_eq!(log.press(KeyId::new(11, 37), 2), None);
    }

    #[test]
    fn another_key_at_the_same_time_is_a_first_pass() {
        let mut log = ReplayLog::default();
        log.press(CTRL, 1);
        assert_eq!(log.press(KeyId::new(10, 50), 2), None);
    }

    #[test]
    fn the_oldest_entry_is_dropped_when_the_log_is_full() {
        let mut log = ReplayLog::default();
        for time in 1..=u32::try_from(CAPACITY + 1).unwrap_or(0) {
            log.press(KeyId::new(time, 1), 1);
        }
        assert_eq!(log.press(KeyId::new(2, 1), 2), Some(1));
        assert_eq!(log.press(KeyId::new(1, 1), 2), None);
    }
}
