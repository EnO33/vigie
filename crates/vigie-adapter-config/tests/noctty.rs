//! A tty swapped in for `config.toml` must never become the controlling terminal.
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
use vigie_adapter_config::TomlSettings;
use vigie_app::ports::{Settings, SettingsError};

const SLAVE_VAR: &str = "VIGIE_TEST_PTY_SLAVE";

#[test]
fn pty_slave_does_not_become_controlling_terminal() {
    let master = openpt(OpenptFlags::RDWR | OpenptFlags::NOCTTY | OpenptFlags::CLOEXEC)
        .expect("cannot open /dev/ptmx: this test needs devpts and must not be skipped");
    grantpt(&master).unwrap();
    unlockpt(&master).unwrap();
    let slave = ptsname(&master, Vec::new()).unwrap();
    let output = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "child_reads_pty_slave",
            "--ignored",
            "--nocapture",
        ])
        .env(SLAVE_VAR, slave.to_str().unwrap())
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "child failed: {:?}\nstdout:\n{stdout}\nstderr:\n{stderr}",
        output.status
    );
    assert!(
        stdout.contains("1 passed"),
        "child test did not run (renamed or filtered out?)\nstdout:\n{stdout}"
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
    let file_type = std::fs::metadata(&slave).unwrap().file_type();
    assert!(
        file_type.is_char_device(),
        "slave path is not a character device"
    );
    rustix::process::setsid().unwrap();
    let result = TomlSettings::at(slave).history_enabled();
    assert_eq!(
        result,
        Err(SettingsError::Unreadable),
        "opening a pty slave must be rejected without a controlling tty"
    );
    let err = OpenOptions::new().read(true).open("/dev/tty").unwrap_err();
    assert_eq!(
        err.raw_os_error(),
        Some(Errno::NXIO.raw_os_error()),
        "the pty slave became the controlling terminal"
    );
}
