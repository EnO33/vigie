//! A tty swapped in for the history file must never become the controlling terminal.
#![cfg(target_os = "linux")]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    missing_docs,
    reason = "tests"
)]

use std::fs::OpenOptions;
use std::os::unix::fs::FileTypeExt;
use std::process::Command;

use rustix::io::Errno;
use rustix::pty::{OpenptFlags, grantpt, openpt, ptsname, unlockpt};
use vigie_adapter_sqlite::SqliteHistory;
use vigie_app::ports::HistoryError;

const SLAVE_VAR: &str = "VIGIE_TEST_PTY_SLAVE";

#[test]
fn pty_slave_does_not_become_controlling_terminal() {
    let master = openpt(OpenptFlags::RDWR | OpenptFlags::NOCTTY | OpenptFlags::CLOEXEC)
        .expect("cannot open /dev/ptmx: this test needs devpts and must not be skipped");
    grantpt(&master).expect("grantpt");
    unlockpt(&master).expect("unlockpt");
    let slave = ptsname(&master, Vec::new()).expect("ptsname");
    let output = Command::new(std::env::current_exe().expect("test binary path"))
        .args([
            "--exact",
            "child_reads_pty_slave",
            "--ignored",
            "--nocapture",
        ])
        .env(SLAVE_VAR, slave.to_str().expect("slave path is utf-8"))
        .output()
        .expect("spawn child test");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "child failed: {:?}\nstdout:\n{stdout}\nstderr:\n{stderr}",
        output.status
    );
    assert!(
        stdout.contains("test result: ok. 1 passed;"),
        "child test did not run (renamed or filtered out?)\nstatus: {:?}\nstdout:\n{stdout}\nstderr:\n{stderr}",
        output.status
    );
    drop(master);
}

/// Runs only as the child of the test above: it becomes a session leader of its own.
#[test]
#[ignore = "re-executed by pty_slave_does_not_become_controlling_terminal"]
fn child_reads_pty_slave() {
    let Some(slave) = std::env::var_os(SLAVE_VAR) else {
        return;
    };
    let file_type = std::fs::metadata(&slave).expect("stat slave").file_type();
    assert!(
        file_type.is_char_device(),
        "slave path is not a character device"
    );
    // Positive control: the slave opens with O_NOCTTY, so a later failure is not an open error.
    rustix::fs::open(
        &slave,
        rustix::fs::OFlags::RDONLY | rustix::fs::OFlags::NOCTTY,
        rustix::fs::Mode::empty(),
    )
    .expect("pty slave must open with O_NOCTTY");
    rustix::process::setsid().expect("setsid");
    let result = SqliteHistory::open(std::path::Path::new(&slave));
    assert_eq!(
        result.err(),
        Some(HistoryError::Unavailable),
        "a pty slave is not a regular file and must be rejected"
    );
    let err = OpenOptions::new()
        .read(true)
        .open("/dev/tty")
        .expect_err("the pty slave became the controlling terminal");
    assert_eq!(
        err.raw_os_error(),
        Some(Errno::NXIO.raw_os_error()),
        "/dev/tty must fail with ENXIO (no controlling terminal), got {err}"
    );
}
