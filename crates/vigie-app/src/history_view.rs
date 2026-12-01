//! History panel projection for the interface (ADR-0008 §8).

use vigie_domain::{HistoryEntry, HistoryEntryId};

use crate::address_bar::AddressText;
use crate::browse::HistoryStatus;

/// Maximum rows requested from the history port.
pub(crate) const HISTORY_ROWS: usize = 200;

/// Maximum bytes of a displayed address.
const URL_MAX_BYTES: usize = 1_024;

/// Text shown for an entry: its title, else the host. Raw: escaping is the interface's job.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryLabel(String);

impl HistoryLabel {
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
    /// Title, else host.
    pub label: HistoryLabel,
}

impl From<&HistoryEntry> for HistoryRow {
    fn from(entry: &HistoryEntry) -> Self {
        let label = entry
            .title
            .as_ref()
            .map_or_else(|| entry.url.host(), |title| title.as_str());
        Self {
            id: entry.id,
            url: AddressText::from_url(entry.url.as_str(), URL_MAX_BYTES).0,
            label: HistoryLabel(label.to_owned()),
        }
    }
}

/// What the interface shows when the history panel is open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryView {
    /// State of the history.
    pub status: HistoryStatus,
    /// Matches, most recent first.
    pub rows: Vec<HistoryRow>,
}
