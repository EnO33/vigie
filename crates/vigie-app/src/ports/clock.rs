//! Port `Clock` : l'heure vient d'ailleurs, pour que les tests la maîtrisent.

use vigie_domain::VisitTime;

/// Source de l'heure courante.
pub trait Clock {
    /// Instant présent, en millisecondes depuis l'epoch Unix.
    fn now(&self) -> VisitTime;
}
