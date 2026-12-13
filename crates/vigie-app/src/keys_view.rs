//! "AI keys" status projection for the interface (ADR-0009 §2, §6).

use crate::ai::{ApiKeyError, ProviderKind};
use crate::configure_provider::{
    ConfigureProviderError, RemoveKeyError, configure_provider, remove_provider_key,
};
use crate::ports::{SecretStore, SecretStoreError};
use crate::ui_command::KeyCommand;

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

/// Outcome of the last key action. Never carries a key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyNotice {
    /// The key was stored.
    Saved(ProviderKind),
    /// The key was removed (or there was none).
    Removed(ProviderKind),
    /// The entered text is not a valid key.
    Rejected(ProviderKind, ApiKeyError),
    /// The provider uses no key.
    KeyNotRequired(ProviderKind),
    /// The vault failed.
    Store(SecretStoreError),
}

/// The "AI keys" projection. Holds no key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeysView {
    /// Vault state.
    pub keychain: KeychainState,
    /// One row per provider, in a fixed order.
    pub rows: Vec<KeyRow>,
    /// Outcome of the last action; `None` when just opened.
    pub notice: Option<KeyNotice>,
}

impl KeysView {
    /// The state of `provider`'s row, if it has one.
    #[must_use]
    pub fn state(&self, provider: ProviderKind) -> Option<KeyState> {
        self.rows
            .iter()
            .find(|r| r.provider == provider)
            .map(|r| r.state)
    }
}

/// Reads each keyed provider once. After the first vault failure it stops querying,
/// so the user sees at most one unlock prompt. Loaded keys are dropped here.
#[must_use]
pub fn key_statuses<S: SecretStore>(store: &S) -> KeysView {
    let mut keychain = KeychainState::Available;
    let mut rows = Vec::with_capacity(ProviderKind::ALL.len());
    for provider in ProviderKind::ALL {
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
    KeysView {
        keychain,
        rows,
        notice: None,
    }
}

/// Runs one key command and returns the refreshed view; `Close` has nothing to show.
/// Runs on the keychain worker: it never touches the browser. The typed key is dropped here.
#[must_use]
pub fn run_key_command<S: SecretStore>(store: &mut S, command: KeyCommand) -> Option<KeysView> {
    let notice = match command {
        KeyCommand::Close => return None,
        KeyCommand::Open => None,
        KeyCommand::Set(provider, input) => {
            Some(match configure_provider(store, provider, input.as_str()) {
                Ok(()) => KeyNotice::Saved(provider),
                Err(ConfigureProviderError::KeyNotRequired(p)) => KeyNotice::KeyNotRequired(p),
                Err(ConfigureProviderError::InvalidKey(e)) => KeyNotice::Rejected(provider, e),
                Err(ConfigureProviderError::Store(e)) => KeyNotice::Store(e),
            })
        }
        KeyCommand::Remove(provider) => Some(match remove_provider_key(store, provider) {
            Ok(()) => KeyNotice::Removed(provider),
            Err(RemoveKeyError::KeyNotRequired(p)) => KeyNotice::KeyNotRequired(p),
            Err(RemoveKeyError::Store(e)) => KeyNotice::Store(e),
        }),
    };
    Some(KeysView {
        notice,
        ..key_statuses(store)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::ApiKey;
    use crate::ports::fake_secret_store::FakeSecretStore;
    use crate::ui_command::ApiKeyInput;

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
            ProviderKind::ALL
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

    fn set(provider: ProviderKind, raw: &str) -> KeyCommand {
        KeyCommand::Set(provider, ApiKeyInput::new(raw.to_owned()))
    }

    fn run(store: &mut FakeSecretStore, command: KeyCommand) -> KeysView {
        run_key_command(store, command).unwrap()
    }

    #[test]
    fn open_shows_statuses_without_notice_and_close_shows_nothing() {
        let mut store = FakeSecretStore::default();
        let view = run(&mut store, KeyCommand::Open);
        assert_eq!(view.notice, None);
        assert_eq!(store.loads(), 3);
        assert_eq!(run_key_command(&mut store, KeyCommand::Close), None);
        assert_eq!(store.loads(), 3);
    }

    #[test]
    fn set_saves_trimmed_key() {
        let mut store = FakeSecretStore::default();
        let view = run(&mut store, set(ProviderKind::OpenAi, " sk-x "));
        assert_eq!(view.notice, Some(KeyNotice::Saved(ProviderKind::OpenAi)));
        assert_eq!(view.rows[1].state, KeyState::Configured);
        let saved = store.load(ProviderKind::OpenAi).unwrap().unwrap();
        assert_eq!(saved.expose(), "sk-x");
    }

    #[test]
    fn set_rejects_invalid_input_and_writes_nothing() {
        let long = "a".repeat(1_025);
        for (raw, error) in [
            ("", ApiKeyError::Empty),
            ("sk a", ApiKeyError::ContainsWhitespace),
            (long.as_str(), ApiKeyError::TooLong { max: 1_024 }),
        ] {
            let mut store = FakeSecretStore::default();
            let view = run(&mut store, set(ProviderKind::Anthropic, raw));
            assert_eq!(
                view.notice,
                Some(KeyNotice::Rejected(ProviderKind::Anthropic, error))
            );
            assert_eq!(view.rows[0].state, KeyState::NotConfigured);
            assert_eq!(store.load(ProviderKind::Anthropic).unwrap(), None);
        }
    }

    #[test]
    fn local_provider_needs_no_key() {
        let mut store = FakeSecretStore::default();
        for command in [
            set(ProviderKind::Ollama, "sk"),
            KeyCommand::Remove(ProviderKind::Ollama),
        ] {
            let view = run(&mut store, command);
            assert_eq!(
                view.notice,
                Some(KeyNotice::KeyNotRequired(ProviderKind::Ollama))
            );
        }
        assert_eq!(store.load(ProviderKind::Ollama).unwrap(), None);
    }

    #[test]
    fn locked_keychain_reports_store_error_and_access_denied() {
        let mut store = FakeSecretStore::default();
        store.fail_next(SecretStoreError::AccessDenied);
        store.fail_on_load(1, SecretStoreError::AccessDenied);
        let view = run(&mut store, set(ProviderKind::Mistral, "sk"));
        assert_eq!(
            view.notice,
            Some(KeyNotice::Store(SecretStoreError::AccessDenied))
        );
        assert_eq!(view.keychain, KeychainState::AccessDenied);
    }

    #[test]
    fn remove_is_idempotent() {
        let mut store = FakeSecretStore::default();
        run(&mut store, set(ProviderKind::Mistral, "sk"));
        for _ in 0..2 {
            let view = run(&mut store, KeyCommand::Remove(ProviderKind::Mistral));
            assert_eq!(view.notice, Some(KeyNotice::Removed(ProviderKind::Mistral)));
            assert_eq!(view.rows[2].state, KeyState::NotConfigured);
        }
    }

    #[test]
    fn remove_store_failure_is_reported() {
        let mut store = FakeSecretStore::default();
        store.fail_next(SecretStoreError::Failed);
        let view = run(&mut store, KeyCommand::Remove(ProviderKind::OpenAi));
        assert_eq!(
            view.notice,
            Some(KeyNotice::Store(SecretStoreError::Failed))
        );
    }

    #[test]
    fn debug_hides_the_typed_key() {
        let mut store = FakeSecretStore::default();
        let command = set(ProviderKind::Anthropic, "witness-key-123");
        let shown = format!("{command:?}");
        assert!(shown.contains("ApiKeyInput(***)"));
        assert!(!shown.contains("witness"));
        let view = run(&mut store, command);
        assert!(!format!("{view:?}").contains("witness"));
        let rejected = run(&mut store, set(ProviderKind::Anthropic, "witness key"));
        assert!(!format!("{rejected:?}").contains("witness"));
    }
}
