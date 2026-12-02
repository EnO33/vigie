//! Termination signals: turns SIGTERM, SIGINT and SIGHUP into a clean shutdown (exit 0).
//!
//! Without a handler the default action ends the process with 128 + signal (143 for SIGTERM)
//! and, on SIGHUP, leaves a window whose renderers are gone (#229).

use std::thread::Builder;

use signal_hook::consts::{SIGHUP, SIGINT, SIGTERM};
use signal_hook::iterator::Signals;
use tao::event_loop::EventLoopProxy;

use crate::events::ShellEvent;

/// Why the signal watcher could not start.
#[derive(Debug, thiserror::Error)]
pub(crate) enum SignalsError {
    /// The OS refused to register the handlers or the thread.
    #[error("signal watcher: {0}")]
    Start(#[from] std::io::Error),
}

/// Starts a thread that sends [`ShellEvent::Shutdown`] on the first termination signal.
///
/// # Errors
///
/// [`SignalsError::Start`] if the handlers or the thread cannot be set up.
pub(crate) fn spawn_signal_watcher(proxy: EventLoopProxy<ShellEvent>) -> Result<(), SignalsError> {
    watch(&[SIGTERM, SIGINT, SIGHUP], move || {
        proxy.send_event(ShellEvent::Shutdown).is_ok()
    })
}

/// Calls `notify` once, on the first of `signals`. The thread is detached: it ends with the
/// process.
fn watch(
    signals: &[i32],
    notify: impl FnOnce() -> bool + Send + 'static,
) -> Result<(), SignalsError> {
    let mut signals = Signals::new(signals)?;
    Builder::new().name("vigie-signals".into()).spawn(move || {
        if signals.forever().next().is_some() && !notify() {
            crate::report(&"event loop closed before the shutdown signal");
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
    fn a_registered_signal_triggers_the_notification() {
        let (tx, rx) = mpsc::channel();
        watch(&[SIGUSR1], move || tx.send(()).is_ok()).unwrap();
        raise(SIGUSR1).unwrap();
        assert!(rx.recv_timeout(Duration::from_secs(5)).is_ok());
    }
}
