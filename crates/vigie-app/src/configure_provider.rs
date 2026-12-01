//! Use case: the user enters a provider's API key.

use crate::ai::{ApiKey, ApiKeyError, ProviderKind};
use crate::ports::{SecretStore, SecretStoreError};

/// Possible failures of [`configure_provider`].
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ConfigureProviderError {
    /// The (local) provider uses no key.
    #[error("{0:?} does not use an API key")]
    KeyNotRequired(ProviderKind),
    /// The input is not a valid key.
    #[error(transparent)]
    InvalidKey(#[from] ApiKeyError),
    /// The secret vault failed.
    #[error(transparent)]
    Store(#[from] SecretStoreError),
}

/// Validates the entered key then stores it in the vault.
///
/// # Errors
///
/// See [`ConfigureProviderError`].
pub fn configure_provider<S: SecretStore>(
    store: &mut S,
    provider: ProviderKind,
    raw_key: &str,
) -> Result<(), ConfigureProviderError> {
    if !provider.requires_api_key() {
        return Err(ConfigureProviderError::KeyNotRequired(provider));
    }
    let key = ApiKey::parse(raw_key)?;
    store.store(provider, key)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ports::fake_secret_store::FakeSecretStore;

    #[test]
    fn stores_valid_key() {
        let mut store = FakeSecretStore::default();
        configure_provider(&mut store, ProviderKind::Anthropic, " sk-ant ").unwrap();
        let saved = store.load(ProviderKind::Anthropic).unwrap().unwrap();
        assert_eq!(saved.expose(), "sk-ant");
    }

    #[test]
    fn local_provider_refuses_a_key() {
        let mut store = FakeSecretStore::default();
        assert_eq!(
            configure_provider(&mut store, ProviderKind::Ollama, "sk"),
            Err(ConfigureProviderError::KeyNotRequired(ProviderKind::Ollama))
        );
        assert_eq!(store.load(ProviderKind::Ollama).unwrap(), None);
    }

    #[test]
    fn invalid_key_is_not_stored() {
        let mut store = FakeSecretStore::default();
        assert_eq!(
            configure_provider(&mut store, ProviderKind::OpenAi, ""),
            Err(ConfigureProviderError::InvalidKey(ApiKeyError::Empty))
        );
        assert_eq!(store.load(ProviderKind::OpenAi).unwrap(), None);
    }

    #[test]
    fn too_long_key_is_not_stored() {
        let mut store = FakeSecretStore::default();
        assert_eq!(
            configure_provider(&mut store, ProviderKind::OpenAi, &"a".repeat(1_025)),
            Err(ConfigureProviderError::InvalidKey(ApiKeyError::TooLong {
                max: 1_024
            }))
        );
        assert_eq!(store.load(ProviderKind::OpenAi).unwrap(), None);
    }

    #[test]
    fn store_failure_is_propagated() {
        let mut store = FakeSecretStore::default();
        store.fail_next(SecretStoreError::AccessDenied);
        assert_eq!(
            configure_provider(&mut store, ProviderKind::Mistral, "sk"),
            Err(ConfigureProviderError::Store(
                SecretStoreError::AccessDenied
            ))
        );
        assert_eq!(store.load(ProviderKind::Mistral).unwrap(), None);
    }
}
