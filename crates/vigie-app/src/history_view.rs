//! History panel projection for the interface (ADR-0008 §8).

use std::fmt;

use vigie_domain::{HistoryEntry, HistoryEntryId, HistoryQuery, PageTitle};

use crate::address_bar::AddressText;
use crate::browse::HistoryStatus;
use crate::ports::{OldDatabase, RecoveryError};

/// Maximum rows requested from the history port.
pub(crate) const HISTORY_ROWS: usize = 200;

/// Maximum bytes of a displayed address.
const URL_MAX_BYTES: usize = 1_024;

/// Text shown for an entry: its title, else the host, else the address. Raw: escaping is the interface's job.
#[derive(Clone, PartialEq, Eq)]
pub struct HistoryLabel(String);

// A page title comes from a site: it never reaches a log (ADR-0008 §9).
impl fmt::Debug for HistoryLabel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "HistoryLabel(<{} bytes>)", self.0.len())
    }
}

impl HistoryLabel {
    /// Any text, unnormalised. Test support only.
    #[cfg(any(test, feature = "testing"))]
    #[must_use]
    pub fn from_raw(text: &str) -> Self {
        Self(text.to_owned())
    }

    /// The label text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// One row of the history panel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryRow {
    /// Entry identifier.
    pub id: HistoryEntryId,
    /// Address, cut to 1 024 bytes.
    pub url: AddressText,
    /// Title, else host, else the bounded address text.
    pub label: HistoryLabel,
}

impl From<&HistoryEntry> for HistoryRow {
    fn from(entry: &HistoryEntry) -> Self {
        let url = AddressText::from_url(entry.url.as_str(), URL_MAX_BYTES);
        // A host always exists for http(s); the bounded address text is the never-empty fallback.
        // No marker shows when the host was cut to its bound (PO decision, #507).
        let label = entry
            .title
            .as_ref()
            .map(PageTitle::as_str)
            .or_else(|| entry.url.host())
            .unwrap_or_else(|| url.as_str());
        Self {
            id: entry.id,
            label: HistoryLabel(label.to_owned()),
            url,
        }
    }
}

/// Recovery button and message of the history panel (ADR-0008 §11).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecoveryOffer {
    /// No recovery button.
    Hidden,
    /// Offer « start from an empty history ».
    Offered,
    /// The last attempt failed; the button is still offered unless it is a `Reopen` that
    /// followed a set-aside old database.
    Failed(RecoveryError),
    /// The recovery just succeeded; shown until the next change of the history. The note tells
    /// whether an old database was kept.
    Recovered(OldDatabase),
}

impl RecoveryOffer {
    /// Whether the panel shows the recovery button (ADR-0008 §11). Mirrors the acceptance of
    /// `HistoryRecover`: the panel never offers an action the command refuses.
    #[must_use]
    pub const fn button_shown(self) -> bool {
        matches!(
            self,
            Self::Offered
                | Self::Failed(
                    RecoveryError::SetAside
                        | RecoveryError::NamesExhausted
                        | RecoveryError::Reopen {
                            old_database: OldDatabase::Missing,
                            ..
                        }
                )
        )
    }
}

/// What the interface shows when the history panel is open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryView {
    /// State of the history.
    pub status: HistoryStatus,
    /// Matches, most recent first.
    pub rows: Vec<HistoryRow>,
    /// `true` when the rows answer a non-empty query, `false` for the latest entries.
    pub searched: bool,
    /// The query the rows answer; the interface shows it again after a rebuild.
    pub query: HistoryQuery,
    /// Recovery button and message.
    pub recovery: RecoveryOffer,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn from_raw_keeps_text_uncut() {
        let text = "a\u{2028}b\u{2029}c";
        assert_eq!(HistoryLabel::from_raw(text).as_str(), text);
    }

    #[test]
    fn button_shown_follows_the_adr_table() {
        let reopen = |old_database| {
            RecoveryOffer::Failed(RecoveryError::Reopen {
                reason: crate::ports::HistoryError::DiskFull,
                old_database,
            })
        };
        assert!(RecoveryOffer::Offered.button_shown());
        assert!(RecoveryOffer::Failed(RecoveryError::SetAside).button_shown());
        assert!(RecoveryOffer::Failed(RecoveryError::NamesExhausted).button_shown());
        assert!(reopen(OldDatabase::Missing).button_shown());
        assert!(!reopen(OldDatabase::SetAside).button_shown());
        assert!(!RecoveryOffer::Hidden.button_shown());
        assert!(!RecoveryOffer::Recovered(OldDatabase::SetAside).button_shown());
        assert!(!RecoveryOffer::Recovered(OldDatabase::Missing).button_shown());
    }

    #[test]
    fn label_debug_is_length_only() {
        assert_eq!(
            format!("{:?}", HistoryLabel("hello".into())),
            "HistoryLabel(<5 bytes>)"
        );
    }

    #[test]
    fn row_debug_hides_address_and_title() {
        let row = HistoryRow {
            id: HistoryEntryId::from_raw(1),
            url: AddressText::from_url("https://witness-host.example/x", 1_024),
            label: HistoryLabel("witness-title".into()),
        };
        let out = format!("{row:?}");
        assert!(!out.contains("witness"));
    }
}
