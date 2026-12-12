//! Fake en mémoire de [`Settings`] : rend la valeur programmée.

use vigie_domain::{OllamaEndpoint, SearchEngine};

use crate::ai::{ModelName, ProviderKind};

use super::{Settings, SettingsError};

pub(crate) struct FakeSettings {
    engine: Result<Option<SearchEngine>, SettingsError>,
    history: Result<bool, SettingsError>,
    models: Vec<(ProviderKind, Result<Option<ModelName>, SettingsError>)>,
    endpoint: Result<Option<OllamaEndpoint>, SettingsError>,
    default_provider: Result<Option<ProviderKind>, SettingsError>,
}

impl FakeSettings {
    pub(crate) fn new(value: Result<Option<SearchEngine>, SettingsError>) -> Self {
        Self {
            engine: value,
            history: Ok(true),
            models: Vec::new(),
            endpoint: Ok(None),
            default_provider: Ok(None),
        }
    }

    pub(crate) fn with_history(mut self, value: Result<bool, SettingsError>) -> Self {
        self.history = value;
        self
    }

    pub(crate) fn with_model(
        mut self,
        provider: ProviderKind,
        value: Result<Option<ModelName>, SettingsError>,
    ) -> Self {
        self.models.push((provider, value));
        self
    }

    pub(crate) fn with_endpoint(
        mut self,
        value: Result<Option<OllamaEndpoint>, SettingsError>,
    ) -> Self {
        self.endpoint = value;
        self
    }

    pub(crate) fn with_default_provider(
        mut self,
        value: Result<Option<ProviderKind>, SettingsError>,
    ) -> Self {
        self.default_provider = value;
        self
    }
}

impl Settings for FakeSettings {
    fn search_engine(&self) -> Result<Option<SearchEngine>, SettingsError> {
        self.engine.clone()
    }

    fn history_enabled(&self) -> Result<bool, SettingsError> {
        self.history
    }

    fn ai_model(&self, provider: ProviderKind) -> Result<Option<ModelName>, SettingsError> {
        self.models
            .iter()
            .rev()
            .find(|(p, _)| *p == provider)
            .map_or(Ok(None), |(_, v)| v.clone())
    }

    fn ollama_endpoint(&self) -> Result<Option<OllamaEndpoint>, SettingsError> {
        self.endpoint.clone()
    }

    fn ai_default_provider(&self) -> Result<Option<ProviderKind>, SettingsError> {
        self.default_provider
    }
}
