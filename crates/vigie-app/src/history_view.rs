//! History panel projection for the interface (ADR-0008 §8).

use std::fmt;

use vigie_domain::{HistoryEntry, HistoryEntryId, PageTitle};

use crate::address_bar::AddressText;
use crate::browse::HistoryStatus;
use crate::ports::RecoveryError;

/// Maximum rows requested from the history port.
pub(crate) const HISTORY_ROWS: usize = 200;

/// Maximum bytes of a displayed address.
const URL_MAX_BYTES: usize = 1_024;

/// Text shown for an entry: its title, else the host. Raw: escaping is the interface's job.
#[derive(Clone, PartialEq, Eq)]
pub struct HistoryLabel(String);

// A page title comes from a site: it never reaches a log (ADR-0008 §9).
impl fmt::Debug for HistoryLabel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("HistoryLabel(..)")
    }
}

impl HistoryLabel {
    /// The label text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// One row of the history panel.
#[derive(Clone, PartialEq, Eq)]
pub struct HistoryRow {
    /// Entry identifier.
    pub id: HistoryEntryId,
    /// Address, cut to 1 024 bytes.
    pub url: AddressText,
    /// Title, else host.
    pub label: HistoryLabel,
}

impl fmt::Debug for HistoryRow {
    // The address and the title are history content: never written to a log (ADR-0008 §9).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HistoryRow")
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}

impl From<&HistoryEntry> for HistoryRow {
    fn from(entry: &HistoryEntry) -> Self {
        let url = AddressText::from_url(entry.url.as_str(), URL_MAX_BYTES).0;
        // A host always exists for http(s); the bounded address text is the never-empty fallback.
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
    /// The last attempt failed; the button is still offered unless it is `Reopen`.
    Failed(RecoveryError),
    /// The recovery just succeeded; shown until the next change of the history.
    Recovered,
}

/// What the interface shows when the history panel is open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryView {
    /// State of the history.
    pub status: HistoryStatus,
    /// Matches, most recent first.
    pub rows: Vec<HistoryRow>,
    /// Recovery button and message.
    pub recovery: RecoveryOffer,
}
