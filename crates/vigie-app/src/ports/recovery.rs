//! Port `HistoryRecovery`: set a damaged history file aside and start a new one (ADR-0008 §11).

use vigie_domain::VisitTime;

use super::{History, HistoryError};

/// Sets the damaged history file aside, then opens a new one.
///
/// Contract (ADR-0008 §11):
/// - the current file is moved to a free name derived from `at`, never deleted or overwritten;
/// - on success the returned history is empty and ready to record;
/// - on [`RecoveryError::SetAside`] and [`RecoveryError::NamesExhausted`] nothing was moved;
/// - on [`RecoveryError::Reopen`] the old file is set aside but the new one failed to open;
/// - the caller drops its own `History` on the old file **before** calling.
pub trait HistoryRecovery {
    /// Sets the current file aside under a free name, then opens a new, empty history.
    ///
    /// # Errors
    ///
    /// [`RecoveryError`] as described on the trait.
    fn set_aside_and_open(&mut self, at: VisitTime) -> Result<Box<dyn History>, RecoveryError>;
}

/// Recovery failures. Unit-like and `Copy`: no path, no file name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum RecoveryError {
    /// The file could not be set aside; nothing was moved.
    #[error("history file could not be set aside")]
    SetAside,
    /// Every free name for the set-aside file is taken.
    #[error("too many set-aside history files")]
    NamesExhausted,
    /// The old file is set aside, but the new history could not be opened.
    #[error("new history could not be opened: {0}")]
    Reopen(HistoryError),
}

#[cfg(test)]
mod tests {
    use super::RecoveryError::{self, *};
    use crate::ports::HistoryError;

    #[test]
    fn display_leaks_nothing() {
        for error in [
            SetAside,
            NamesExhausted,
            Reopen(HistoryError::DiskFull),
            Reopen(HistoryError::Corrupt),
        ] {
            let shown = RecoveryError::to_string(&error);
            assert!(!shown.is_empty() && !shown.contains('/'), "{shown}");
        }
        assert_eq!(SetAside.to_string(), "history file could not be set aside");
    }
}
