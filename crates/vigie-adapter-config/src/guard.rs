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

/// Contenu du fichier, `None` s'il n'existe pas.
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
pub(crate) fn read_open(path: &Path, max: u64) -> Result<Option<Vec<u8>>, ReadError> {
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

    #[test]
    fn a_file_missing_at_open_is_none() {
        let missing = std::env::temp_dir().join("vigie-guard-absent-file");
        assert_eq!(read_open(&missing, 16), Ok(None));
    }
}
