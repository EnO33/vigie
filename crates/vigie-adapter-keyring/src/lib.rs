//! Keychain adapter: the production [`SecretStore`] on the OS keychain.
//!
//! On Linux the keychain is the Secret Service. Elsewhere every call returns
//! [`SecretStoreError::Unavailable`]. A `keyring_core::Error` is never formatted, logged or
//! kept: its payloads can hold the stored secret (ADR-0009, K5).

use std::fmt;
use std::sync::{Arc, Mutex};

use keyring_core::api::CredentialStore;
use keyring_core::{Entry, Error};
use vigie_app::ai::{ApiKey, ProviderKind};
use vigie_app::ports::{SecretStore, SecretStoreError};

const SERVICE: &str = "vigie";

type Connect = dyn Fn() -> Result<Arc<CredentialStore>, SecretStoreError> + Send + Sync;

/// [`SecretStore`] on the OS keychain. The connection opens on first use and is dropped after
/// `Unavailable` or `Failed`, so the next call reconnects.
pub struct KeyringStore {
    connect: Box<Connect>,
    store: Mutex<Option<Arc<CredentialStore>>>,
}

impl fmt::Debug for KeyringStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("KeyringStore").finish_non_exhaustive()
    }
}

impl Default for KeyringStore {
    fn default() -> Self {
        Self::new()
    }
}

impl KeyringStore {
    /// A store on the platform keychain, connected lazily.
    #[must_use]
    pub fn new() -> Self {
        Self::with_connect(Box::new(connect_platform))
    }

    /// A store on any credential store (tests use `keyring_core::mock`).
    #[must_use]
    pub fn with_store(store: Arc<CredentialStore>) -> Self {
        Self::with_connect(Box::new(move || Ok(Arc::clone(&store))))
    }

    fn with_connect(connect: Box<Connect>) -> Self {
        Self {
            connect,
            store: Mutex::new(None),
        }
    }

    /// Runs `op` on the entry of `provider`; drops the connection after `Unavailable`/`Failed`.
    fn with_entry<T>(
        &self,
        provider: ProviderKind,
        op: impl FnOnce(&Entry) -> Result<T, Error>,
    ) -> Result<T, SecretStoreError> {
        let id = provider_id(provider)?;
        let mut slot = self.store.lock().map_err(|_| SecretStoreError::Failed)?;
        let store = if let Some(store) = slot.as_ref() {
            Arc::clone(store)
        } else {
            let store = (self.connect)()?;
            *slot = Some(Arc::clone(&store));
            store
        };
        let result = Entry::new_in_store(&store, SERVICE, id)
            .and_then(|entry| op(&entry))
            .map_err(|e| map_error(&e));
        if matches!(
            result,
            Err(SecretStoreError::Unavailable | SecretStoreError::Failed)
        ) {
            *slot = None;
        }
        result
    }
}

impl SecretStore for KeyringStore {
    fn store(&mut self, provider: ProviderKind, key: ApiKey) -> Result<(), SecretStoreError> {
        self.with_entry(provider, |entry| entry.set_password(key.expose()))
    }

    fn load(&self, provider: ProviderKind) -> Result<Option<ApiKey>, SecretStoreError> {
        let Some(text) = self.with_entry(provider, |entry| match entry.get_password() {
            Err(Error::NoEntry) => Ok(None),
            other => other.map(Some),
        })?
        else {
            return Ok(None);
        };
        ApiKey::parse(&text)
            .map(Some)
            .map_err(|_| SecretStoreError::Malformed)
    }

    fn delete(&mut self, provider: ProviderKind) -> Result<(), SecretStoreError> {
        self.with_entry(provider, |entry| match entry.delete_credential() {
            Err(Error::NoEntry) => Ok(()),
            other => other,
        })
    }
}

/// Keychain user name. `Ollama` has no key: the use case refuses it, so reaching here is a bug.
const fn provider_id(provider: ProviderKind) -> Result<&'static str, SecretStoreError> {
    match provider {
        ProviderKind::Anthropic => Ok("anthropic"),
        ProviderKind::OpenAi => Ok("openai"),
        ProviderKind::Mistral => Ok("mistral"),
        ProviderKind::Ollama => Err(SecretStoreError::Failed),
    }
}

fn connect_platform() -> Result<Arc<CredentialStore>, SecretStoreError> {
    #[cfg(target_os = "linux")]
    {
        let store = zbus_secret_service_keyring_store::Store::new()
            .map_err(|_| SecretStoreError::Unavailable)?;
        Ok(store)
    }
    #[cfg(not(target_os = "linux"))]
    {
        Err(SecretStoreError::Unavailable)
    }
}

/// Pure mapping; the input (which may carry secret bytes) is consumed and not inspected.
fn map_error(err: &Error) -> SecretStoreError {
    match *err {
        Error::NoStorageAccess(_) => SecretStoreError::AccessDenied,
        Error::BadEncoding(_)
        | Error::BadDataFormat(..)
        | Error::Ambiguous(_)
        | Error::BadStoreFormat(_) => SecretStoreError::Malformed,
        Error::NoDefaultStore => SecretStoreError::Unavailable,
        // `Error` is non-exhaustive: new variants are generic failures until mapped.
        Error::PlatformFailure(_)
        | Error::NoEntry
        | Error::TooLong(..)
        | Error::Invalid(..)
        | Error::NotSupportedByStore(_)
        | _ => SecretStoreError::Failed,
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use keyring_core::mock;

    use super::*;

    fn key(raw: &str) -> ApiKey {
        ApiKey::parse(raw).unwrap()
    }

    fn mock_store() -> Arc<CredentialStore> {
        mock::Store::new().unwrap()
    }

    fn entry(store: &Arc<CredentialStore>, id: &str) -> Entry {
        Entry::new_in_store(store, SERVICE, id).unwrap()
    }

    fn inject(store: &Arc<CredentialStore>, id: &str, err: Error) {
        let e = entry(store, id);
        let cred: &mock::Cred = e.as_any().downcast_ref().unwrap();
        cred.set_error(err);
    }

    #[test]
    fn debug_shows_no_entry_content() {
        let s = KeyringStore::with_store(mock_store());
        assert_eq!(format!("{s:?}"), "KeyringStore { .. }");
    }

    #[test]
    fn store_load_delete_round_trip() {
        let mut s = KeyringStore::with_store(mock_store());
        s.store(ProviderKind::OpenAi, key("sk-k")).unwrap();
        assert_eq!(s.load(ProviderKind::OpenAi), Ok(Some(key("sk-k"))));
        assert_eq!(s.load(ProviderKind::Mistral), Ok(None));
        assert_eq!(s.delete(ProviderKind::OpenAi), Ok(()));
        assert_eq!(s.delete(ProviderKind::OpenAi), Ok(()));
        assert_eq!(s.load(ProviderKind::OpenAi), Ok(None));
    }

    #[test]
    fn ollama_is_refused() {
        let mut s = KeyringStore::with_store(mock_store());
        assert_eq!(
            s.store(ProviderKind::Ollama, key("sk-k")),
            Err(SecretStoreError::Failed)
        );
        assert_eq!(s.load(ProviderKind::Ollama), Err(SecretStoreError::Failed));
    }

    #[test]
    fn malformed_stored_values_are_rejected_and_left_alone() {
        let store = mock_store();
        let s = KeyringStore::with_store(Arc::clone(&store));
        let long = "a".repeat(2_000);
        for bad in ["sk a", long.as_str()] {
            entry(&store, "anthropic").set_password(bad).unwrap();
            assert_eq!(
                s.load(ProviderKind::Anthropic),
                Err(SecretStoreError::Malformed)
            );
            assert_eq!(entry(&store, "anthropic").get_password().unwrap(), bad);
        }
    }

    fn platform_err() -> keyring_core::error::PlatformError {
        "witness-secret".into()
    }

    #[test]
    fn map_error_table() {
        use SecretStoreError as E;
        let cases = [
            (Error::PlatformFailure(platform_err()), E::Failed),
            (Error::NoStorageAccess(platform_err()), E::AccessDenied),
            (Error::BadEncoding(b"witness-secret".to_vec()), E::Malformed),
            (
                Error::BadDataFormat(b"witness-secret".to_vec(), platform_err()),
                E::Malformed,
            ),
            (Error::BadStoreFormat("witness-secret".into()), E::Malformed),
            (Error::TooLong("witness-secret".into(), 1), E::Failed),
            (
                Error::Invalid("witness-secret".into(), "witness-secret".into()),
                E::Failed,
            ),
            (Error::Ambiguous(Vec::new()), E::Malformed),
            (Error::NoDefaultStore, E::Unavailable),
            (
                Error::NotSupportedByStore("witness-secret".into()),
                E::Failed,
            ),
        ];
        for (err, expected) in cases {
            assert_eq!(map_error(&err), expected);
            assert!(!format!("{expected} {expected:?}").contains("witness"));
        }
    }

    #[test]
    fn injected_errors_surface_mapped_without_the_witness() {
        let store = mock_store();
        let s = KeyringStore::with_store(Arc::clone(&store));
        inject(
            &store,
            "mistral",
            Error::BadEncoding(b"witness-secret".to_vec()),
        );
        let err = s.load(ProviderKind::Mistral).unwrap_err();
        assert_eq!(err, SecretStoreError::Malformed);
        assert!(!format!("{err} {err:?} {s:?}").contains("witness"));
    }

    #[test]
    fn failed_connection_is_not_cached() {
        let calls = Arc::new(AtomicUsize::new(0));
        let seen = Arc::clone(&calls);
        let store = mock_store();
        let s = KeyringStore::with_connect(Box::new(move || {
            if seen.fetch_add(1, Ordering::SeqCst) == 0 {
                Err(SecretStoreError::Unavailable)
            } else {
                Ok(Arc::clone(&store))
            }
        }));
        assert_eq!(
            s.load(ProviderKind::Anthropic),
            Err(SecretStoreError::Unavailable)
        );
        assert_eq!(s.load(ProviderKind::Anthropic), Ok(None));
        assert_eq!(s.load(ProviderKind::Anthropic), Ok(None));
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn failure_drops_the_connection() {
        let calls = Arc::new(AtomicUsize::new(0));
        let seen = Arc::clone(&calls);
        let store = mock_store();
        let inner = Arc::clone(&store);
        let s = KeyringStore::with_connect(Box::new(move || {
            seen.fetch_add(1, Ordering::SeqCst);
            Ok(Arc::clone(&inner))
        }));
        inject(&store, "openai", Error::PlatformFailure(platform_err()));
        assert_eq!(s.load(ProviderKind::OpenAi), Err(SecretStoreError::Failed));
        assert_eq!(s.load(ProviderKind::OpenAi), Ok(None));
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    }

    /// Body run in a child process with a dead session bus (see the test below).
    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "child body of no_session_bus_is_unavailable_and_retried"]
    fn dead_bus_child() {
        let s = KeyringStore::new();
        for _ in 0..2 {
            assert_eq!(
                s.load(ProviderKind::Anthropic),
                Err(SecretStoreError::Unavailable)
            );
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn no_session_bus_is_unavailable_and_retried() {
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "tests::dead_bus_child", "--ignored"])
            .env(
                "DBUS_SESSION_BUS_ADDRESS",
                "unix:path=/nonexistent/vigie-bus",
            )
            .status()
            .unwrap();
        assert!(status.success());
    }
}
