//! Port `HistoryRecovery`: set a damaged history file aside and start a new one (ADR-0008 §11).

use vigie_domain::VisitTime;

use super::{History, HistoryError};

/// Sets the damaged history file aside, then opens a new one.
///
/// Contract (ADR-0008 §11):
/// - the current file, if there is one, is moved to a free name derived from `at`, never deleted
///   or overwritten; [`OldDatabase`] says whether there was a database to move;
/// - on success the returned history is empty and ready to record;
/// - on [`RecoveryError::SetAside`] and [`RecoveryError::NamesExhausted`] nothing was moved;
/// - on [`RecoveryError::Reopen`] the new history failed to open; `old_database` says whether the
///   old file was set aside;
/// - the caller drops its own `History` on the old file **before** calling.
pub trait HistoryRecovery {
    /// Sets the current file aside under a free name, then opens a new, empty history.
    ///
    /// # Errors
    ///
    /// [`RecoveryError`] as described on the trait.
    fn set_aside_and_open(&mut self, at: VisitTime) -> Result<Recovered, RecoveryError>;
}

/// What recovery did with the old database file (`history.sqlite`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OldDatabase {
    /// The old database was set aside under a free name and is still there.
    SetAside,
    /// There was no database to set aside (the user already moved it away). Orphan side files
    /// may still have been set aside (ADR-0008 §11 step 3), but no old database was kept.
    Missing,
}

/// Successful recovery: the new, empty history and what happened to the old database.
pub struct Recovered {
    /// The new, empty history.
    pub history: Box<dyn History>,
    /// What happened to the old database.
    pub old_database: OldDatabase,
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
    /// The new history could not be opened; `old_database` says whether the old one was set aside.
    #[error("new history could not be opened: {reason}")]
    Reopen {
        /// Why the new history failed to open.
        reason: HistoryError,
        /// What happened to the old database before the failure.
        old_database: OldDatabase,
    },
}

#[cfg(test)]
mod tests {
    use super::OldDatabase;
    use super::RecoveryError::{self, *};
    use crate::ports::HistoryError;

    const fn reopen(reason: HistoryError) -> RecoveryError {
        Reopen {
            reason,
            old_database: OldDatabase::SetAside,
        }
    }

    #[test]
    fn display_leaks_nothing() {
        for error in [
            SetAside,
            NamesExhausted,
            reopen(HistoryError::DiskFull),
            reopen(HistoryError::Corrupt),
            Reopen {
                reason: HistoryError::Corrupt,
                old_database: OldDatabase::Missing,
            },
        ] {
            let shown = RecoveryError::to_string(&error);
            assert!(!shown.is_empty() && !shown.contains('/'), "{shown}");
        }
        assert_eq!(SetAside.to_string(), "history file could not be set aside");
        assert_eq!(
            reopen(HistoryError::DiskFull).to_string(),
            format!(
                "new history could not be opened: {}",
                HistoryError::DiskFull
            )
        );
    }
}
