//! Projection de l'état des onglets pour la barre (lecture seule).

use std::fmt;

use vigie_domain::{PageTitle, Tab, TabId, WebUrl};

/// Libellé « Nouvel onglet » d'un onglet sans titre ni adresse.
const NEW_TAB_LABEL: &str = "Nouvel onglet";

/// Texte affiché pour un onglet. Brut : l'échappement relève de l'interface.
#[derive(Clone, PartialEq, Eq)]
pub struct TabLabel(String);

/// Length only: a label is a title or a host, and `Debug` ends up in logs.
impl fmt::Debug for TabLabel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "TabLabel(<{} bytes>)", self.0.len())
    }
}

impl TabLabel {
    /// Any text, unnormalised. Test support only.
    #[cfg(any(test, feature = "testing"))]
    #[must_use]
    pub fn from_raw(text: &str) -> Self {
        Self(text.to_owned())
    }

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

#[cfg(test)]
mod tests {
    use vigie_domain::TabStrip;

    use super::*;

    #[test]
    fn from_raw_keeps_text_uncut() {
        let text = "a\u{2028}b\u{2029}c";
        assert_eq!(TabLabel::from_raw(text).as_str(), text);
    }

    #[test]
    fn debug_hides_title_and_host() {
        for with_title in [true, false] {
            let mut strip = TabStrip::new();
            let url = WebUrl::parse("https://bank.test/").unwrap();
            let id = strip.open(url.clone()).unwrap();
            if with_title {
                strip
                    .set_title(id, PageTitle::parse("SECRETWITNESS").unwrap())
                    .unwrap();
            }
            let tab = strip.tabs().first().unwrap();
            let label = TabLabel::from(tab);
            let row = TabRow {
                id,
                label: label.clone(),
                active: true,
                renderer_lost: false,
            };
            for out in [
                format!("{label:?}"),
                format!("{label:#?}"),
                format!("{row:?}"),
                format!("{row:#?}"),
            ] {
                for witness in ["SECRETWITNESS", "bank", "test"] {
                    assert!(!out.contains(witness), "{witness} in {out}");
                }
                assert!(
                    out.contains(if with_title { "13 bytes" } else { "9 bytes" }),
                    "{out}"
                );
            }
        }
    }
}
