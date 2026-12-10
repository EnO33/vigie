//! `History` port: memory of visited pages. In production: SQLite (ADR-0008).

use vigie_domain::{
    HistoryEntry, HistoryEntryId, HistoryQuery, HistoryUrl, PageTitle, VisitTime, VisitUrl,
};

/// Browsing history.
///
/// Contract (the fake is its executable reference, the SQLite adapter follows it):
/// - one entry per address;
/// - `record_visit` inserts, or updates `last_visit` and keeps the title;
/// - `set_title` on a missing address is `Ok(())` with no effect;
/// - `search` looks for a substring of the address **or** the title, ASCII case-insensitive,
///   as **literal text** (`%`, `_`, `\`, `'`, `"` have no special meaning); sorted by
///   `last_visit` descending then `id` descending; at most `limit` entries;
///   an empty query returns the most recent ones;
/// - `remove` deletes the entry only if both the id **and** the address match, otherwise
///   [`HistoryError::NotFound`]: storage may reuse an id (after a removal or a `clear`);
/// - `clear` on an empty store is `Ok(())`.
pub trait History {
    /// Records a visit.
    ///
    /// A [`HistoryUrl`] is refused: a visit must go through [`VisitUrl`], which drops the fragment.
    ///
    /// ```compile_fail
    /// use vigie_app::ports::History;
    /// use vigie_domain::{HistoryUrl, VisitTime};
    /// fn f(h: &mut impl History, u: &HistoryUrl) {
    ///     let _ = h.record_visit(u, VisitTime::from_millis(0));
    /// }
    /// ```
    ///
    /// The same call with a [`VisitUrl`] compiles:
    ///
    /// ```
    /// use vigie_app::ports::History;
    /// use vigie_domain::{VisitTime, VisitUrl};
    /// fn f(h: &mut impl History, u: &VisitUrl) {
    ///     let _ = h.record_visit(u, VisitTime::from_millis(0));
    /// }
    /// ```
    ///
    /// # Errors
    ///
    /// [`HistoryError`] if the storage fails.
    fn record_visit(&mut self, url: &VisitUrl, at: VisitTime) -> Result<(), HistoryError>;

    /// Sets the title of an address's entry.
    ///
    /// # Errors
    ///
    /// [`HistoryError`] if the storage fails.
    fn set_title(&mut self, url: &VisitUrl, title: &PageTitle) -> Result<(), HistoryError>;

    /// Searches entries, most recent first.
    ///
    /// # Errors
    ///
    /// [`HistoryError`] if the storage fails.
    fn search(&self, query: &HistoryQuery, limit: usize)
    -> Result<Vec<HistoryEntry>, HistoryError>;

    /// Removes entry `id` if it carries address `url`.
    ///
    /// # Errors
    ///
    /// [`HistoryError::NotFound`] if no entry carries both this id and this address,
    /// [`HistoryError`] if the storage fails.
    fn remove(&mut self, id: HistoryEntryId, url: &HistoryUrl) -> Result<(), HistoryError>;

    /// Clears the whole history.
    ///
    /// # Errors
    ///
    /// [`HistoryError`] if the storage fails.
    fn clear(&mut self) -> Result<(), HistoryError>;
}

/// Échecs de l'historique. Aucune donnée portée : ni chemin ni adresse.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum HistoryError {
    /// Stockage inaccessible.
    #[error("historique indisponible")]
    Unavailable,
    /// Données illisibles.
    #[error("historique corrompu")]
    Corrupt,
    /// Format d'une version incompatible.
    #[error("historique d'une version incompatible")]
    Incompatible,
    /// Stockage en lecture seule.
    #[error("historique en lecture seule")]
    ReadOnly,
    /// Stockage occupé.
    #[error("historique occupé, réessayez")]
    Busy,
    /// Disque plein.
    #[error("disque plein : historique non enregistré")]
    DiskFull,
    /// Entrée inconnue.
    #[error("entrée d'historique introuvable")]
    NotFound,
}

#[cfg(test)]
mod tests {
    use super::HistoryError::{self, *};

    #[test]
    fn display_is_french_and_leaks_nothing() {
        let all = [
            (Unavailable, "historique indisponible"),
            (Corrupt, "historique corrompu"),
            (Incompatible, "historique d'une version incompatible"),
            (ReadOnly, "historique en lecture seule"),
            (Busy, "historique occupé, réessayez"),
            (DiskFull, "disque plein : historique non enregistré"),
            (NotFound, "entrée d'historique introuvable"),
        ];
        for (error, text) in all {
            let shown = HistoryError::to_string(&error);
            assert_eq!(shown, text);
            assert!(!shown.contains('/') && !shown.contains("http"));
        }
    }
}
