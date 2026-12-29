//! Test fakes shared by the shell's unit tests.

use std::cell::Cell;

use vigie_app::ai::{ModelName, ProviderKind};
use vigie_app::ports::{Settings, SettingsError};
use vigie_domain::{OllamaEndpoint, SearchEngine};

/// A `Settings` with nothing configured and history on, except for
/// `ai_default_provider`, which is programmable and whose reads are counted.
pub(crate) struct FakeSettings {
    provider: Result<Option<ProviderKind>, SettingsError>,
    reads: Cell<u32>,
}

impl FakeSettings {
    pub(crate) fn new() -> Self {
        Self::with_default_provider(Ok(None))
    }

    pub(crate) fn with_default_provider(
        provider: Result<Option<ProviderKind>, SettingsError>,
    ) -> Self {
        Self {
            provider,
            reads: Cell::new(0),
        }
    }

    /// How many times `ai_default_provider` was read.
    pub(crate) fn reads(&self) -> u32 {
        self.reads.get()
    }
}

impl Settings for FakeSettings {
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
        self.reads.set(self.reads.get().saturating_add(1));
        self.provider
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unprogrammed_it_has_nothing_configured_and_no_reads() {
        let s = FakeSettings::new();
        assert_eq!(s.reads(), 0);
        assert_eq!(s.ai_default_provider(), Ok(None));
        assert_eq!(s.search_engine(), Ok(None));
        assert_eq!(s.history_enabled(), Ok(true));
    }

    #[test]
    fn the_programmed_provider_is_returned_and_each_read_is_counted() {
        let s = FakeSettings::with_default_provider(Ok(Some(ProviderKind::Ollama)));
        assert_eq!(s.ai_default_provider(), Ok(Some(ProviderKind::Ollama)));
        assert_eq!(s.reads(), 1);
        let e = FakeSettings::with_default_provider(Err(SettingsError::Malformed));
        assert_eq!(e.ai_default_provider(), Err(SettingsError::Malformed));
        assert_eq!(e.reads(), 1);
    }
}
