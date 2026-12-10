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
pub(crate) fn watch(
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
