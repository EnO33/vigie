//! Test fakes shared by the shell's unit tests.

use vigie_app::ai::{ModelName, ProviderKind};
use vigie_app::ports::{Settings, SettingsError};
use vigie_domain::{OllamaEndpoint, SearchEngine};

/// A `Settings` with nothing configured and history on.
pub(crate) struct NoSettings;

impl Settings for NoSettings {
    fn search_engine(&self) -> Result<Option<SearchEngine>, SettingsError> {
        Ok(None)
    }
    fn history_enabled(&self) -> Result<bool, SettingsError> {
        Ok(true)
    }
    fn ai_model(&self, _: ProviderKind) -> Result<Option<ModelName>, SettingsError> {
        Ok(None)
    }
    fn ollama_endpoint(&self) -> Result<Option<OllamaEndpoint>, SettingsError> {
        Ok(None)
    }
    fn ai_default_provider(&self) -> Result<Option<ProviderKind>, SettingsError> {
        Ok(None)
    }
}
