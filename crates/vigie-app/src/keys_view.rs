//! "AI keys" status projection for the interface (ADR-0009 §2, §6).

use crate::ai::ProviderKind;
use crate::ports::{SecretStore, SecretStoreError};

/// Whether a provider has a key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyState {
    /// A key is stored (possibly unreadable: the user can replace or remove it).
    Configured,
    /// No key is stored, or the vault could not be read.
    NotConfigured,
    /// The provider uses no key (local).
    NoKeyNeeded,
}

/// Whether the vault answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeychainState {
    /// The vault answered.
    Available,
    /// The vault does not answer.
    Unavailable,
    /// The vault is locked or refused access.
    AccessDenied,
}

/// One provider's line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyRow {
    /// The provider.
    pub provider: ProviderKind,
    /// Its key state.
    pub state: KeyState,
}

/// The "AI keys" projection. Holds no key.
// The notice field comes with the interface commands story.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeysView {
    /// Vault state.
    pub keychain: KeychainState,
    /// One row per provider, in a fixed order.
    pub rows: Vec<KeyRow>,
}

const ORDER: [ProviderKind; 4] = [
    ProviderKind::Anthropic,
    ProviderKind::OpenAi,
    ProviderKind::Mistral,
    ProviderKind::Ollama,
];

/// Reads each keyed provider once. After the first vault failure it stops querying,
/// so the user sees at most one unlock prompt. Loaded keys are dropped here.
#[must_use]
pub fn key_statuses<S: SecretStore>(store: &S) -> KeysView {
    let mut keychain = KeychainState::Available;
    let mut rows = Vec::with_capacity(ORDER.len());
    for provider in ORDER {
        let state = if !provider.requires_api_key() {
            KeyState::NoKeyNeeded
        } else if keychain != KeychainState::Available {
            KeyState::NotConfigured
        } else {
            match store.load(provider) {
                Ok(Some(_)) | Err(SecretStoreError::Malformed) => KeyState::Configured,
                Ok(None) => KeyState::NotConfigured,
                Err(SecretStoreError::AccessDenied) => {
                    keychain = KeychainState::AccessDenied;
                    KeyState::NotConfigured
                }
                Err(SecretStoreError::Unavailable | SecretStoreError::Failed) => {
                    keychain = KeychainState::Unavailable;
                    KeyState::NotConfigured
                }
            }
        };
        rows.push(KeyRow { provider, state });
    }
    // A failing vault cannot vouch for keys read before the failure.
    if keychain != KeychainState::Available {
        for row in &mut rows {
            if row.state == KeyState::Configured {
                row.state = KeyState::NotConfigured;
            }
        }
    }
    KeysView { keychain, rows }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::ApiKey;
    use crate::ports::fake_secret_store::FakeSecretStore;

    fn states(view: &KeysView) -> Vec<KeyState> {
        view.rows.iter().map(|r| r.state).collect()
    }

    #[test]
    fn rows_in_fixed_order() {
        let mut store = FakeSecretStore::default();
        store
            .store(ProviderKind::OpenAi, ApiKey::parse("sk").unwrap())
            .unwrap();
        let view = key_statuses(&store);
        assert_eq!(view.keychain, KeychainState::Available);
        assert_eq!(
            view.rows.iter().map(|r| r.provider).collect::<Vec<_>>(),
            ORDER
        );
        assert_eq!(
            states(&view),
            [
                KeyState::NotConfigured,
                KeyState::Configured,
                KeyState::NotConfigured,
                KeyState::NoKeyNeeded
            ]
        );
        assert_eq!(store.loads(), 3);
    }

    #[test]
    fn vault_failures_stop_after_one_query() {
        for (err, keychain) in [
            (SecretStoreError::Unavailable, KeychainState::Unavailable),
            (SecretStoreError::Failed, KeychainState::Unavailable),
            (SecretStoreError::AccessDenied, KeychainState::AccessDenied),
        ] {
            let store = FakeSecretStore::default();
            store.fail_next(err);
            let view = key_statuses(&store);
            assert_eq!(view.keychain, keychain);
            assert_eq!(store.loads(), 1);
            assert_eq!(
                states(&view),
                [
                    KeyState::NotConfigured,
                    KeyState::NotConfigured,
                    KeyState::NotConfigured,
                    KeyState::NoKeyNeeded
                ]
            );
        }
    }

    #[test]
    fn late_vault_failure_downgrades_earlier_rows() {
        for (err, keychain) in [
            (SecretStoreError::Unavailable, KeychainState::Unavailable),
            (SecretStoreError::Failed, KeychainState::Unavailable),
            (SecretStoreError::AccessDenied, KeychainState::AccessDenied),
        ] {
            let mut store = FakeSecretStore::default();
            store
                .store(ProviderKind::Anthropic, ApiKey::parse("sk").unwrap())
                .unwrap();
            store.fail_on_load(2, err);
            let view = key_statuses(&store);
            assert_eq!(view.keychain, keychain);
            assert_eq!(store.loads(), 2);
            assert_eq!(
                states(&view),
                [
                    KeyState::NotConfigured,
                    KeyState::NotConfigured,
                    KeyState::NotConfigured,
                    KeyState::NoKeyNeeded
                ]
            );
        }
    }

    #[test]
    fn malformed_entry_is_configured_and_others_still_read() {
        let mut store = FakeSecretStore::default();
        store
            .store(ProviderKind::Mistral, ApiKey::parse("sk").unwrap())
            .unwrap();
        store.fail_next(SecretStoreError::Malformed);
        let view = key_statuses(&store);
        assert_eq!(view.keychain, KeychainState::Available);
        assert_eq!(store.loads(), 3);
        assert_eq!(
            states(&view),
            [
                KeyState::Configured,
                KeyState::NotConfigured,
                KeyState::Configured,
                KeyState::NoKeyNeeded
            ]
        );
    }

    #[test]
    fn debug_output_hides_the_key() {
        let mut store = FakeSecretStore::default();
        store
            .store(
                ProviderKind::Anthropic,
                ApiKey::parse("witness-key-123").unwrap(),
            )
            .unwrap();
        assert!(!format!("{:?}", key_statuses(&store)).contains("witness"));
    }
}
