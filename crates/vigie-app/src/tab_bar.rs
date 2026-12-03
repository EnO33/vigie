//! Projection de l'état des onglets pour la barre (lecture seule).

use vigie_domain::{PageTitle, Tab, TabId, WebUrl};

/// Libellé « Nouvel onglet » d'un onglet sans titre ni adresse.
const NEW_TAB_LABEL: &str = "Nouvel onglet";

/// Texte affiché pour un onglet. Brut : l'échappement relève de l'interface.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TabLabel(String);

impl TabLabel {
    /// Le texte du libellé.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl From<&Tab> for TabLabel {
    fn from(tab: &Tab) -> Self {
        Self(page_label(tab).unwrap_or(NEW_TAB_LABEL).to_owned())
    }
}

/// Une ligne de la barre d'onglets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TabRow {
    /// Identifiant de l'onglet.
    pub id: TabId,
    /// Texte affiché.
    pub label: TabLabel,
    /// L'onglet est-il l'actif ?
    pub active: bool,
    /// Le rendu de la page a-t-il été perdu ?
    pub renderer_lost: bool,
}

/// Titre de l'onglet, à défaut l'hôte de son adresse ; chaque appelant choisit son repli.
pub(crate) fn page_label(tab: &Tab) -> Option<&str> {
    tab.title()
        .map(PageTitle::as_str)
        .or_else(|| tab.url().and_then(WebUrl::host))
}
