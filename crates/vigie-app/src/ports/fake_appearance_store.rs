//! In-memory fake of [`AppearanceStore`].

use std::cell::Cell;

use crate::appearance::Appearance;

use super::{AppearanceStore, AppearanceStoreError};

#[derive(Default)]
pub(crate) struct FakeAppearanceStore {
    value: Cell<Option<Appearance>>,
    failure: Cell<Option<AppearanceStoreError>>,
}

impl FakeAppearanceStore {
    /// Every call fails with `error` until reset with `None`; a failed save changes nothing.
    pub(crate) fn fail_with(&self, error: Option<AppearanceStoreError>) {
        self.failure.set(error);
    }
}

impl AppearanceStore for FakeAppearanceStore {
    fn load(&self) -> Result<Option<Appearance>, AppearanceStoreError> {
        self.failure.get().map_or(Ok(self.value.get()), Err)
    }

    fn save(&self, appearance: &Appearance) -> Result<(), AppearanceStoreError> {
        if let Some(e) = self.failure.get() {
            return Err(e);
        }
        self.value.set(Some(*appearance));
        Ok(())
    }
}
