//! Protocole fermé des demandes de l'interface au navigateur.

use vigie_domain::{AddressInput, TabId};

/// Ce que la barre d'onglets peut demander ; liste fermée, sans sérialisation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UiCommand {
    /// Rendre l'onglet actif.
    Activate(TabId),
    /// Fermer l'onglet.
    Close(TabId),
    /// Recharger l'onglet.
    Reload(TabId),
    /// Ouvrir un onglet vide.
    NewTab,
    /// Valider la barre d'URL.
    Go(AddressInput),
}
