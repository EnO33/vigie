//! Port `Settings` : lecture de la configuration locale. Le format du fichier reste côté adaptateur.

use vigie_domain::{OllamaEndpoint, OllamaEndpointError, SearchEngine, SearchEngineError};

use crate::ai::{ModelName, ModelNameError, ProviderKind};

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

    /// Model chosen for a provider, `None` if the user chose none (use
    /// [`ModelName::default_for`]).
    ///
    /// # Errors
    ///
    /// [`SettingsError`] if the configuration is unreadable, too large, malformed or the
    /// model is rejected. An invalid value is never replaced by the default.
    fn ai_model(&self, provider: ProviderKind) -> Result<Option<ModelName>, SettingsError>;

    /// Ollama endpoint chosen by the user, `None` if none (use [`OllamaEndpoint::DEFAULT`]).
    ///
    /// # Errors
    ///
    /// [`SettingsError`] if the configuration is unreadable, too large, malformed or the
    /// endpoint is rejected (for example not loopback). Never replaced by the default.
    fn ollama_endpoint(&self) -> Result<Option<OllamaEndpoint>, SettingsError>;

    /// Provider the AI panel preselects (`[ai] default_provider`), `None` if the user chose
    /// none. Read-only: Vigie never writes it.
    ///
    /// # Errors
    ///
    /// [`SettingsError`] if the configuration is unreadable, too large, malformed or the name
    /// is not one of [`ProviderKind::name`] (exact match).
    fn ai_default_provider(&self) -> Result<Option<ProviderKind>, SettingsError>;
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
    /// The AI model name is rejected.
    #[error("invalid AI model : {0}")]
    InvalidModel(#[from] ModelNameError),
    /// The Ollama endpoint is rejected.
    #[error("invalid Ollama endpoint : {0}")]
    InvalidOllamaEndpoint(#[from] OllamaEndpointError),
    /// The default AI provider name is unknown. Carries no part of the value.
    #[error("invalid default AI provider")]
    InvalidProvider,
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
    fn fake_ai_settings_default_to_none_and_are_programmable() {
        let fake = FakeSettings::new(Ok(None));
        assert_eq!(fake.ai_model(ProviderKind::OpenAi), Ok(None));
        assert_eq!(fake.ollama_endpoint(), Ok(None));
        let model = ModelName::parse("m").unwrap();
        let fake = fake
            .with_model(ProviderKind::OpenAi, Ok(Some(model.clone())))
            .with_endpoint(Err(SettingsError::InvalidOllamaEndpoint(
                OllamaEndpointError::NotLoopback,
            )));
        assert_eq!(fake.ai_model(ProviderKind::OpenAi), Ok(Some(model)));
        assert_eq!(fake.ai_model(ProviderKind::Mistral), Ok(None));
        assert_eq!(
            fake.ollama_endpoint(),
            Err(SettingsError::InvalidOllamaEndpoint(
                OllamaEndpointError::NotLoopback
            ))
        );
    }

    #[test]
    fn fake_default_provider_defaults_to_none_and_is_programmable() {
        let fake = FakeSettings::new(Ok(None));
        assert_eq!(fake.ai_default_provider(), Ok(None));
        let fake = fake.with_default_provider(Ok(Some(ProviderKind::Mistral)));
        assert_eq!(fake.ai_default_provider(), Ok(Some(ProviderKind::Mistral)));
        let fake = fake.with_default_provider(Err(SettingsError::InvalidProvider));
        assert_eq!(
            fake.ai_default_provider(),
            Err(SettingsError::InvalidProvider)
        );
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
