//! Guarded read shared by every file this adapter reads (ADR-0007 §3).

use std::fs::{self, OpenOptions};
use std::io::{self, Read};
use std::ops::BitOr;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

/// Why a guarded read gave up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ReadError {
    Unreadable,
    TooLarge,
}

/// Content of the file, `None` if it does not exist.
pub(crate) fn read(path: &Path, max: u64) -> Result<Option<Vec<u8>>, ReadError> {
    // `stat` first: it never calls a driver's `open`, so a device is refused unopened when
    // nothing races. A swap between this check and the open is only caught by the `fstat`
    // in `read_open`: the driver's `open` has already run by then (ADR-0007 §3).
    match fs::metadata(path) {
        Ok(meta) if meta.is_file() => {
            // Refuse an oversized file without opening it; the `fstat` below still checks.
            if meta.len() > max {
                return Err(ReadError::TooLarge);
            }
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        _ => return Err(ReadError::Unreadable),
    }
    read_open(path, max)
}

/// Open, `fstat` and bounded read: the part that survives a swap after the `stat`.
fn read_open(path: &Path, max: u64) -> Result<Option<Vec<u8>>, ReadError> {
    // Single, non-blocking open: a FIFO swapped in for the file does not block `open`,
    // and the checks below act on the descriptor (no race). `O_NOCTTY`: a tty swapped in
    // for the file never becomes the controlling terminal.
    // `bitor` as a method: the `|` operator mutant (`^`) is equivalent on disjoint bits.
    let flags = libc::O_NONBLOCK.bitor(libc::O_NOCTTY);
    let file = match OpenOptions::new().read(true).custom_flags(flags).open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(ReadError::Unreadable),
    };
    let meta = file.metadata().map_err(|_| ReadError::Unreadable)?;
    if !meta.is_file() {
        return Err(ReadError::Unreadable);
    }
    if meta.len() > max {
        return Err(ReadError::TooLarge);
    }
    // The file may grow after the fstat: the read stays bounded.
    let mut bytes = Vec::new();
    file.take(max.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|_| ReadError::Unreadable)?;
    if !u64::try_from(bytes.len()).is_ok_and(|n| n <= max) {
        return Err(ReadError::TooLarge);
    }
    Ok(Some(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::OpenOptions;
    use std::path::PathBuf;

    const MAX_BYTES: u64 = 64 * 1024;

    #[test]
    fn a_file_missing_at_open_is_none() {
        static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let missing = std::env::temp_dir().join(format!(
            "vigie-guard-missing-{}-{}",
            std::process::id(),
            N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        assert_eq!(read_open(&missing, 16), Ok(None));
    }

    #[test]
    fn read_open_refuses_an_oversized_regular_file() {
        let p = std::env::temp_dir().join(format!("vigie-cfg-unit-{}-big", std::process::id()));
        let len = usize::try_from(MAX_BYTES + 1).expect("fits usize");
        fs::write(&p, vec![b' '; len]).expect("write big file");
        let got = read_open(&p, MAX_BYTES);
        drop(fs::remove_file(&p));
        assert_eq!(got, Err(ReadError::TooLarge));
    }

    /// `/proc/<pid>/cmdline` reports `st_size` 0 but yields more than `MAX_BYTES`: only the
    /// bounded read can refuse it (a file growing after the `fstat`).
    #[cfg(target_os = "linux")]
    #[test]
    fn read_open_refuses_a_file_that_grows_after_the_fstat() {
        let len = usize::try_from(MAX_BYTES + 1).expect("fits usize");
        // A zero-padded interval is valid, so the child stays alive (a zombie reads 0 bytes).
        let mut child = std::process::Command::new("sleep")
            .arg(format!("{}5", "0".repeat(len)))
            .spawn()
            .expect("spawn sleep");
        let p = PathBuf::from(format!("/proc/{}/cmdline", child.id()));
        // `spawn` returns after `exec`, but wait until the cmdline is really that long.
        let ready = (0..500).any(|_| {
            let long = fs::read(&p).is_ok_and(|c| c.len() > len);
            if !long {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            long
        });
        let got = read_open(&p, MAX_BYTES);
        drop(child.kill());
        drop(child.wait());
        assert!(ready, "child cmdline never exceeded MAX_BYTES");
        assert_eq!(got, Err(ReadError::TooLarge));
    }

    #[cfg(target_os = "linux")]
    fn fifo(name: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("vigie-cfg-unit-{}-{name}", std::process::id()));
        drop(fs::remove_file(&p));
        rustix::fs::mknodat(
            rustix::fs::CWD,
            &p,
            rustix::fs::FileType::Fifo,
            rustix::fs::Mode::RUSR | rustix::fs::Mode::WUSR,
            0,
        )
        .expect("mkfifo");
        p
    }

    /// A FIFO without a writer blocks a plain `open`: `O_NONBLOCK` lets it through to the
    /// `fstat`, which refuses it. A thread and a timeout turn a regression into a failure.
    #[cfg(target_os = "linux")]
    #[test]
    fn read_open_does_not_block_on_a_fifo() {
        let p = fifo("nonblock");
        let (tx, rx) = std::sync::mpsc::channel();
        let path = p.clone();
        // Detached on purpose: a blocked thread must not hang the run.
        std::thread::spawn(move || drop(tx.send(read_open(&path, MAX_BYTES))));
        let got = rx.recv_timeout(std::time::Duration::from_secs(5));
        drop(fs::remove_file(&p));
        assert_eq!(
            got.expect("read_open blocked on a FIFO"),
            Err(ReadError::Unreadable)
        );
    }

    #[cfg(target_os = "linux")]
    const SLAVE_VAR: &str = "VIGIE_TEST_UNIT_PTY_SLAVE";

    /// A tty swapped in after the `stat` must never become the controlling terminal.
    #[cfg(target_os = "linux")]
    #[test]
    fn read_open_does_not_acquire_a_controlling_terminal() {
        use rustix::pty::{OpenptFlags, grantpt, openpt, ptsname, unlockpt};
        let master = openpt(OpenptFlags::RDWR | OpenptFlags::NOCTTY | OpenptFlags::CLOEXEC)
            .expect("cannot open /dev/ptmx: this test needs devpts and must not be skipped");
        grantpt(&master).expect("grantpt");
        unlockpt(&master).expect("unlockpt");
        let slave = ptsname(&master, Vec::new()).expect("ptsname");
        let output = std::process::Command::new(std::env::current_exe().expect("test binary"))
            .args([
                "--exact",
                "guard::tests::child_read_open_pty_slave",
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
            "child test did not run (renamed or filtered out?)\nstdout:\n{stdout}\nstderr:\n{stderr}"
        );
        drop(master);
    }

    /// Runs only as the child of the test above: it becomes a session leader of its own.
    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "re-executed by read_open_does_not_acquire_a_controlling_terminal"]
    fn child_read_open_pty_slave() {
        use std::os::unix::fs::FileTypeExt;
        let Some(slave) = std::env::var_os(SLAVE_VAR) else {
            return;
        };
        let slave = PathBuf::from(slave);
        assert!(
            fs::metadata(&slave)
                .expect("stat slave")
                .file_type()
                .is_char_device(),
            "slave path is not a character device"
        );
        // Positive control: the slave opens with O_NOCTTY, so a later failure is not an open error.
        OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOCTTY)
            .open(&slave)
            .expect("pty slave must open with O_NOCTTY");
        rustix::process::setsid().expect("setsid");
        assert_eq!(read_open(&slave, MAX_BYTES), Err(ReadError::Unreadable));
        let err = OpenOptions::new()
            .read(true)
            .open("/dev/tty")
            .expect_err("the pty slave became the controlling terminal");
        assert_eq!(
            err.raw_os_error(),
            Some(rustix::io::Errno::NXIO.raw_os_error()),
            "/dev/tty must fail with ENXIO, got {err}"
        );
    }
}
