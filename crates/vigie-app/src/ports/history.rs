//! Port `History` : mémoire des pages visitées. En production : SQLite (ADR-0008).

use vigie_domain::{HistoryEntry, HistoryEntryId, HistoryQuery, HistoryUrl, PageTitle, VisitTime};

/// Historique de navigation.
///
/// Contrat (le fake en est la référence exécutable, l'adaptateur SQLite le reprend) :
/// - une seule entrée par adresse ;
/// - `record_visit` insère, ou met à jour `last_visit` en gardant le titre ;
/// - `set_title` sur une adresse absente est `Ok(())` sans effet ;
/// - `search` cherche une sous-chaîne de l'adresse **ou** du titre, insensible à la casse ASCII,
///   en **texte littéral** (`%`, `_`, `\`, `'`, `"` n'ont aucun sens spécial) ; tri par
///   `last_visit` décroissant puis `id` décroissant ; au plus `limit` entrées ;
///   une requête vide rend les plus récentes ;
/// - `remove` supprime l'entrée seulement si l'id **et** l'adresse correspondent, sinon
///   [`HistoryError::NotFound`] : le stockage peut réutiliser un id (après suppression ou `clear`) ;
/// - `clear` sur une base vide est `Ok(())`.
pub trait History {
    /// Note une visite.
    ///
    /// # Errors
    ///
    /// [`HistoryError`] si le stockage échoue.
    fn record_visit(&mut self, url: &HistoryUrl, at: VisitTime) -> Result<(), HistoryError>;

    /// Fixe le titre de l'entrée d'une adresse.
    ///
    /// # Errors
    ///
    /// [`HistoryError`] si le stockage échoue.
    fn set_title(&mut self, url: &HistoryUrl, title: &PageTitle) -> Result<(), HistoryError>;

    /// Cherche des entrées, les plus récentes d'abord.
    ///
    /// # Errors
    ///
    /// [`HistoryError`] si le stockage échoue.
    fn search(&self, query: &HistoryQuery, limit: usize)
    -> Result<Vec<HistoryEntry>, HistoryError>;

    /// Supprime l'entrée `id` si elle porte l'adresse `url`.
    ///
    /// # Errors
    ///
    /// [`HistoryError::NotFound`] si aucune entrée ne porte à la fois cet id et cette adresse,
    /// [`HistoryError`] si le stockage échoue.
    fn remove(&mut self, id: HistoryEntryId, url: &HistoryUrl) -> Result<(), HistoryError>;

    /// Efface tout l'historique.
    ///
    /// # Errors
    ///
    /// [`HistoryError`] si le stockage échoue.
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
