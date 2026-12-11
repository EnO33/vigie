//! A tty swapped in for the history file must never become the controlling terminal.
#![cfg(target_os = "linux")]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    missing_docs,
    reason = "tests"
)]

use std::fs::OpenOptions;
use std::process::Command;

use rustix::io::Errno;
use rustix::pty::{OpenptFlags, grantpt, openpt, ptsname, unlockpt};
use vigie_adapter_sqlite::SqliteHistory;
use vigie_app::ports::HistoryError;

const SLAVE_VAR: &str = "VIGIE_TEST_PTY_SLAVE";

#[test]
fn pty_slave_does_not_become_controlling_terminal() {
    let master = openpt(OpenptFlags::RDWR | OpenptFlags::NOCTTY).unwrap();
    grantpt(&master).unwrap();
    unlockpt(&master).unwrap();
    let slave = ptsname(&master, Vec::new()).unwrap();
    let status = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "child_opens_pty_slave",
            "--ignored",
            "--nocapture",
        ])
        .env(SLAVE_VAR, slave.to_str().unwrap())
        .status()
        .unwrap();
    assert!(status.success());
    drop(master);
}

/// Runs only as the child of the test above: it becomes a session leader of its own.
#[test]
#[ignore = "re-executed by pty_slave_does_not_become_controlling_terminal"]
fn child_opens_pty_slave() {
    let Some(slave) = std::env::var_os(SLAVE_VAR) else {
        return;
    };
    rustix::process::setsid().unwrap();
    let result = SqliteHistory::open(std::path::Path::new(&slave));
    assert_eq!(result.err(), Some(HistoryError::Unavailable));
    let err = OpenOptions::new().read(true).open("/dev/tty").unwrap_err();
    assert_eq!(err.raw_os_error(), Some(Errno::NXIO.raw_os_error()));
}
