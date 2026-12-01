//! Port `Settings` : lecture de la configuration locale. Le format du fichier reste côté adaptateur.

use vigie_domain::{SearchEngine, SearchEngineError};

/// Configuration locale de l'utilisateur, en lecture seule.
pub trait Settings {
    /// Moteur de recherche configuré, `None` si l'utilisateur n'en a pas choisi.
    ///
    /// # Errors
    ///
    /// [`SettingsError`] si la configuration est illisible, trop grande, mal formée
    /// ou contient un modèle de moteur invalide.
    fn search_engine(&self) -> Result<Option<SearchEngine>, SettingsError>;

    /// Historique activé ? `true` par défaut (pas de fichier, de section ou de clé).
    ///
    /// # Errors
    ///
    /// [`SettingsError`] si la configuration est illisible, trop grande ou mal formée.
    fn history_enabled(&self) -> Result<bool, SettingsError>;
}

/// Échecs de lecture de la configuration. Aucune variante ne porte de chemin ni de contenu.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum SettingsError {
    /// Le fichier de configuration ne peut pas être lu.
    #[error("configuration illisible")]
    Unreadable,
    /// Le fichier de configuration dépasse la taille autorisée.
    #[error("configuration trop volumineuse")]
    TooLarge,
    /// Le fichier de configuration n'a pas le format attendu.
    #[error("configuration mal formée")]
    Malformed,
    /// Le modèle de moteur de recherche est rejeté.
    #[error("moteur de recherche invalide : {0}")]
    InvalidSearchEngine(#[from] SearchEngineError),
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ports::fake_settings::FakeSettings;

    fn engine() -> SearchEngine {
        SearchEngine::parse("https://example.org/?q={query}").unwrap()
    }

    #[test]
    fn fake_renders_programmed_value() {
        let cases = [
            Ok(None),
            Ok(Some(engine())),
            Err(SettingsError::Unreadable),
            Err(SettingsError::TooLarge),
            Err(SettingsError::Malformed),
            Err(SettingsError::InvalidSearchEngine(
                SearchEngineError::NotHttps,
            )),
        ];
        for expected in cases {
            let fake = FakeSettings::new(expected.clone());
            let settings: &dyn Settings = &fake;
            assert_eq!(settings.search_engine(), expected);
        }
    }

    #[test]
    fn fake_history_defaults_to_enabled_and_is_programmable() {
        let fake = FakeSettings::new(Ok(None));
        assert_eq!(fake.history_enabled(), Ok(true));
        let fake = fake.with_history(Ok(false));
        assert_eq!(fake.history_enabled(), Ok(false));
        let fake = fake.with_history(Err(SettingsError::Malformed));
        assert_eq!(fake.history_enabled(), Err(SettingsError::Malformed));
    }

    #[test]
    fn display_is_french_without_file_content() {
        assert_eq!(
            SettingsError::Unreadable.to_string(),
            "configuration illisible"
        );
        assert_eq!(
            SettingsError::TooLarge.to_string(),
            "configuration trop volumineuse"
        );
        assert_eq!(
            SettingsError::Malformed.to_string(),
            "configuration mal formée"
        );
        assert_eq!(
            SettingsError::InvalidSearchEngine(SearchEngineError::NotHttps).to_string(),
            format!(
                "moteur de recherche invalide : {}",
                SearchEngineError::NotHttps
            ),
        );
    }
}
