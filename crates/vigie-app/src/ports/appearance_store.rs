//! Port `AppearanceStore`: the user's appearance choice, kept in a file Vigie owns.
//! The file format stays on the adapter side.

use crate::appearance::{Appearance, AppearanceParseError};

/// Reads and writes the appearance choice.
pub trait AppearanceStore {
    /// The saved appearance, `None` if nothing was saved yet.
    ///
    /// # Errors
    ///
    /// [`AppearanceStoreError`] if the stored value is unreadable, too large or malformed.
    fn load(&self) -> Result<Option<Appearance>, AppearanceStoreError>;

    /// Replaces the saved appearance. On failure the stored value is the old one or the new one, never a partial one.
    ///
    /// # Errors
    ///
    /// [`AppearanceStoreError::Unwritable`] if the value cannot be stored.
    fn save(&self, appearance: &Appearance) -> Result<(), AppearanceStoreError>;
}

/// Appearance store failures. No variant carries a path or any content.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum AppearanceStoreError {
    /// The stored value cannot be read.
    #[error("appearance unreadable")]
    Unreadable,
    /// The stored value exceeds the allowed size.
    #[error("appearance too large")]
    TooLarge,
    /// The stored value does not have the expected format.
    #[error("appearance malformed")]
    Malformed,
    /// The value cannot be written.
    #[error("appearance unwritable")]
    Unwritable,
}

impl From<AppearanceParseError> for AppearanceStoreError {
    fn from(_: AppearanceParseError) -> Self {
        Self::Malformed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ports::fake_appearance_store::FakeAppearanceStore;

    #[test]
    fn fake_starts_empty_and_returns_what_was_saved() {
        let fake = FakeAppearanceStore::default();
        let store: &dyn AppearanceStore = &fake;
        assert_eq!(store.load(), Ok(None));
        let a = Appearance {
            card: false,
            ..Appearance::default()
        };
        assert_eq!(store.save(&a), Ok(()));
        assert_eq!(store.load(), Ok(Some(a)));
    }

    #[test]
    fn fake_failure_is_programmable_and_keeps_the_old_value() {
        let fake = FakeAppearanceStore::default();
        let a = Appearance::default();
        fake.save(&a).unwrap();
        fake.fail_with(Some(AppearanceStoreError::Unwritable));
        assert_eq!(
            fake.save(&Appearance { card: false, ..a }),
            Err(AppearanceStoreError::Unwritable)
        );
        assert_eq!(fake.load(), Err(AppearanceStoreError::Unwritable));
        fake.fail_with(None);
        assert_eq!(fake.load(), Ok(Some(a)));
    }

    #[test]
    fn parse_error_maps_to_malformed() {
        let e: AppearanceStoreError = AppearanceParseError::UnknownAccent.into();
        assert_eq!(e, AppearanceStoreError::Malformed);
    }

    #[test]
    fn display_carries_no_content() {
        assert_eq!(
            AppearanceStoreError::Malformed.to_string(),
            "appearance malformed"
        );
    }
}
