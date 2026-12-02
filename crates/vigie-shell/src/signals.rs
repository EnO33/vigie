//! Termination signals: turns SIGTERM, SIGINT and SIGHUP into a clean shutdown (exit 0).
//!
//! Without a handler the default action ends the process with 128 + signal (143 for SIGTERM)
//! and, on SIGHUP, leaves a window whose renderers are gone (#229).

use std::thread::Builder;

use signal_hook::consts::{SIGHUP, SIGINT, SIGTERM};
use signal_hook::iterator::Signals;
use signal_hook::low_level::emulate_default_handler;

/// Why the signal watcher could not start.
#[derive(Debug, thiserror::Error)]
pub(crate) enum SignalsError {
    /// The OS refused to register the handlers or the thread.
    #[error("signal watcher: {0}")]
    Start(#[from] std::io::Error),
}

/// Starts a thread that calls `notify` on the first termination signal. Every later one gets
/// the default action, so a stuck event loop can still be killed.
///
/// # Errors
///
/// [`SignalsError::Start`] if the handlers or the thread cannot be set up.
pub(crate) fn spawn_signal_watcher(
    notify: impl FnOnce() + Send + 'static,
) -> Result<(), SignalsError> {
    watch(&[SIGTERM, SIGINT, SIGHUP], notify, |signal| {
        // Nothing to report to: the process is about to die of this signal anyway.
        emulate_default_handler(signal).ok();
    })
}

/// Calls `notify` on the first of `signals`, then `repeat` with each later one. `Signals` lives
/// as long as the thread: dropping it would leave the signals ignored, not default. The thread is
/// detached: it ends with the process.
fn watch(
    signals: &[i32],
    notify: impl FnOnce() + Send + 'static,
    mut repeat: impl FnMut(i32) + Send + 'static,
) -> Result<(), SignalsError> {
    let mut signals = Signals::new(signals)?;
    Builder::new().name("vigie-signals".into()).spawn(move || {
        let mut notify = Some(notify);
        for signal in signals.forever() {
            match notify.take() {
                Some(notify) => notify(),
                None => repeat(signal),
            }
        }
    })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;
    use std::time::Duration;

    use signal_hook::consts::SIGUSR1;
    use signal_hook::low_level::raise;

    use super::*;

    #[test]
    fn the_first_signal_notifies_and_later_ones_repeat() {
        let (tx, rx) = mpsc::channel();
        let repeat_tx = tx.clone();
        watch(
            &[SIGUSR1],
            move || tx.send("notify").unwrap(),
            move |_| repeat_tx.send("repeat").unwrap(),
        )
        .unwrap();
        raise(SIGUSR1).unwrap();
        assert_eq!(rx.recv_timeout(Duration::from_secs(5)), Ok("notify"));
        raise(SIGUSR1).unwrap();
        assert_eq!(rx.recv_timeout(Duration::from_secs(5)), Ok("repeat"));
    }

    #[test]
    fn the_watcher_listens_for_sighup() {
        let (tx, rx) = mpsc::channel();
        spawn_signal_watcher(move || tx.send(()).unwrap()).unwrap();
        raise(SIGHUP).unwrap();
        assert!(rx.recv_timeout(Duration::from_secs(5)).is_ok());
    }
}
