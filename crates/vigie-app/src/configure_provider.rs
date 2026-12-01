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

/// Possible failures of [`remove_provider_key`].
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RemoveKeyError {
    /// The (local) provider uses no key.
    #[error("{0:?} does not use an API key")]
    KeyNotRequired(ProviderKind),
    /// The secret vault failed.
    #[error(transparent)]
    Store(#[from] SecretStoreError),
}

/// Removes a provider's key from the vault. Idempotent: no key is `Ok(())`.
///
/// # Errors
///
/// See [`RemoveKeyError`].
pub fn remove_provider_key<S: SecretStore>(
    store: &mut S,
    provider: ProviderKind,
) -> Result<(), RemoveKeyError> {
    if !provider.requires_api_key() {
        return Err(RemoveKeyError::KeyNotRequired(provider));
    }
    store.delete(provider)?;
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

    #[test]
    fn set_replace_remove_cycle() {
        let mut store = FakeSecretStore::default();
        let p = ProviderKind::Anthropic;
        configure_provider(&mut store, p, "sk-1").unwrap();
        configure_provider(&mut store, p, "sk-2").unwrap();
        assert_eq!(store.load(p).unwrap().unwrap().expose(), "sk-2");
        remove_provider_key(&mut store, p).unwrap();
        assert_eq!(store.load(p).unwrap(), None);
    }

    #[test]
    fn remove_is_idempotent_and_refuses_local() {
        let mut store = FakeSecretStore::default();
        assert_eq!(
            remove_provider_key(&mut store, ProviderKind::Mistral),
            Ok(())
        );
        assert_eq!(
            remove_provider_key(&mut store, ProviderKind::Ollama),
            Err(RemoveKeyError::KeyNotRequired(ProviderKind::Ollama))
        );
    }

    #[test]
    fn remove_propagates_store_failure() {
        let mut store = FakeSecretStore::default();
        store.fail_next(SecretStoreError::Failed);
        assert_eq!(
            remove_provider_key(&mut store, ProviderKind::OpenAi),
            Err(RemoveKeyError::Store(SecretStoreError::Failed))
        );
    }
}
