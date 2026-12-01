//! Fake en mémoire de [`Settings`] : rend la valeur programmée.

use vigie_domain::SearchEngine;

use super::{Settings, SettingsError};

pub(crate) struct FakeSettings {
    engine: Result<Option<SearchEngine>, SettingsError>,
    history: Result<bool, SettingsError>,
}

impl FakeSettings {
    pub(crate) fn new(value: Result<Option<SearchEngine>, SettingsError>) -> Self {
        Self {
            engine: value,
            history: Ok(true),
        }
    }

    pub(crate) fn with_history(mut self, value: Result<bool, SettingsError>) -> Self {
        self.history = value;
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
}
