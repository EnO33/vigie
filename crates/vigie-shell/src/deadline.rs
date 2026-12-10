//! Reload deadline timer (ADR-0012 §2).
//!
//! tao's `ControlFlow::WaitUntil` is only compared with the clock when the loop wakes up, and
//! the Linux loop arms no timer, so an idle window would never see it. A detached thread sleeps
//! and then wakes the loop through a proxy, like the signal watcher.

use std::thread::{Builder, sleep};
use std::time::Duration;

/// Runs `notify` once on a detached thread after `delay`.
///
/// # Errors
///
/// The OS error if the thread cannot start.
pub(crate) fn spawn_after(
    delay: Duration,
    notify: impl FnOnce() + Send + 'static,
) -> Result<(), std::io::Error> {
    Builder::new()
        .name("vigie-reload-deadline".to_owned())
        .spawn(move || {
            sleep(delay);
            notify();
        })
        .map(drop)
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::channel;

    use super::*;

    #[test]
    fn notify_runs_once_after_the_delay() {
        let (tx, rx) = channel();
        spawn_after(Duration::from_millis(5), move || tx.send(()).unwrap()).unwrap();
        rx.recv_timeout(Duration::from_secs(5)).unwrap();
        // The sender is gone with the closure: a second notification is impossible.
        assert!(rx.recv_timeout(Duration::from_millis(20)).is_err());
    }
}
