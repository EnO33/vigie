//! The watcher installs process-wide handlers: these tests run in their own process, so the
//! unit-test binary installs none and Ctrl-C keeps working during `cargo test`.

#[path = "../src/signals.rs"]
mod signals;

use std::sync::mpsc;
use std::time::Duration;

use signal_hook::consts::{SIGHUP, SIGUSR1};
use signal_hook::low_level::raise;

#[test]
fn the_first_signal_notifies_and_later_ones_repeat() {
    let (tx, rx) = mpsc::channel();
    let repeat_tx = tx.clone();
    signals::watch(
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
    signals::spawn_signal_watcher(move || tx.send(()).unwrap()).unwrap();
    raise(SIGHUP).unwrap();
    assert!(rx.recv_timeout(Duration::from_secs(5)).is_ok());
}
