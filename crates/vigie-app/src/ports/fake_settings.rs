//! Fake en mémoire de [`Settings`] : rend la valeur programmée.

use vigie_domain::SearchEngine;

use super::{Settings, SettingsError};

pub(crate) struct FakeSettings(Result<Option<SearchEngine>, SettingsError>);

impl FakeSettings {
    pub(crate) fn new(value: Result<Option<SearchEngine>, SettingsError>) -> Self {
        Self(value)
    }
}

impl Settings for FakeSettings {
    fn search_engine(&self) -> Result<Option<SearchEngine>, SettingsError> {
        self.0.clone()
    }
}
