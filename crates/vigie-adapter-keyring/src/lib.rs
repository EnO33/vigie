//! Keychain adapter: the production [`SecretStore`] on the OS keychain.
//!
//! On Linux the keychain is the Secret Service. Elsewhere every call returns
//! [`SecretStoreError::Unavailable`]. A `keyring_core::Error` is never formatted, logged or
//! kept: its payloads can hold the stored secret (ADR-0009, K5).

use std::fmt;
use std::sync::{Arc, Mutex, PoisonError};

use keyring_core::api::CredentialStore;
use keyring_core::{Entry, Error};
use vigie_app::ai::{ApiKey, ProviderKind};
use vigie_app::ports::{SecretStore, SecretStoreError};

const SERVICE: &str = "vigie";

type Connect = dyn Fn() -> Result<Arc<CredentialStore>, SecretStoreError> + Send + Sync;

/// [`SecretStore`] on the OS keychain. The connection opens on first use and is dropped after
/// `Unavailable` or `Failed`; a stale cached one is reconnected and retried once.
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

    /// Runs `op` on the entry of `provider`. After `Unavailable`/`Failed` the connection is
    /// dropped; if it was a cached one (possibly stale), reconnects and retries once.
    fn with_entry<T>(
        &self,
        provider: ProviderKind,
        op: impl Fn(&Entry) -> Result<T, Error>,
    ) -> Result<T, SecretStoreError> {
        let id = provider_id(provider)?;
        // The slot only caches a connection: a poisoned lock holds nothing inconsistent.
        let mut slot = self.store.lock().unwrap_or_else(PoisonError::into_inner);
        let mut retried = false;
        loop {
            let cached = slot.is_some();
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
                if cached && !retried {
                    retried = true;
                    continue;
                }
            }
            return result;
        }
    }
}

/// Deletes the entries an `Ambiguous` error carries; they are used for nothing else.
fn delete_all(entries: &[Entry]) -> Result<(), Error> {
    for entry in entries {
        match entry.delete_credential() {
            Ok(()) | Err(Error::NoEntry) => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

impl SecretStore for KeyringStore {
    fn store(&mut self, provider: ProviderKind, key: ApiKey) -> Result<(), SecretStoreError> {
        self.with_entry(provider, |entry| match entry.set_password(key.expose()) {
            // Replacing is an explicit user action: clear the duplicates, then write.
            Err(Error::Ambiguous(entries)) => {
                delete_all(&entries)?;
                entry.set_password(key.expose())
            }
            other => other,
        })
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
            Err(Error::Ambiguous(entries)) => delete_all(&entries),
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

/// `NoResult` is an alias lookup resolving to `/`: no `default` collection exists, so there is
/// nowhere to store a key (ADR-0009 K4). Any other refusal means locked or denied.
fn no_access(source: &(dyn std::error::Error + 'static)) -> SecretStoreError {
    #[cfg(target_os = "linux")]
    {
        match source.downcast_ref::<secret_service::Error>() {
            Some(secret_service::Error::NoResult) => SecretStoreError::Unavailable,
            _ => SecretStoreError::AccessDenied,
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = source;
        SecretStoreError::AccessDenied
    }
}

/// Pure mapping; reads only the error variant and, for `NoStorageAccess`, the `secret_service::Error` tag.
fn map_error(err: &Error) -> SecretStoreError {
    match *err {
        Error::NoStorageAccess(ref source) => no_access(source.as_ref()),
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

    /// Input built by the store's own decoder: a `secret-service` version mismatch fails to compile.
    #[cfg(target_os = "linux")]
    #[test]
    fn no_default_collection_is_unavailable_other_refusals_are_denied() {
        use secret_service::Error as Ss;
        use zbus_secret_service_keyring_store::errors::decode_error;
        assert_eq!(
            map_error(&decode_error(Ss::NoResult)),
            SecretStoreError::Unavailable
        );
        for denied in [Ss::Locked, Ss::Prompt] {
            assert_eq!(
                map_error(&decode_error(denied)),
                SecretStoreError::AccessDenied
            );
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

    /// A store whose first connection is `first`, then `second`; counts connects.
    fn two_stores(
        first: &Arc<CredentialStore>,
        second: &Arc<CredentialStore>,
    ) -> (KeyringStore, Arc<AtomicUsize>) {
        let calls = Arc::new(AtomicUsize::new(0));
        let seen = Arc::clone(&calls);
        let (a, b) = (Arc::clone(first), Arc::clone(second));
        let s = KeyringStore::with_connect(Box::new(move || {
            Ok(Arc::clone(if seen.fetch_add(1, Ordering::SeqCst) == 0 {
                &a
            } else {
                &b
            }))
        }));
        (s, calls)
    }

    #[test]
    fn stale_cached_connection_is_retried_once() {
        let (a, b) = (mock_store(), mock_store());
        let (s, calls) = two_stores(&a, &b);
        assert_eq!(s.load(ProviderKind::OpenAi), Ok(None));
        inject(&a, "openai", Error::PlatformFailure(platform_err()));
        assert_eq!(s.load(ProviderKind::OpenAi), Ok(None));
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn second_failure_is_returned_without_a_loop() {
        let (a, b) = (mock_store(), mock_store());
        let (s, calls) = two_stores(&a, &b);
        assert_eq!(s.load(ProviderKind::OpenAi), Ok(None));
        inject(&a, "openai", Error::NoDefaultStore);
        inject(&b, "openai", Error::PlatformFailure(platform_err()));
        assert_eq!(s.load(ProviderKind::OpenAi), Err(SecretStoreError::Failed));
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn poisoned_lock_is_survived() {
        let s = Arc::new(KeyringStore::with_store(mock_store()));
        let held = Arc::clone(&s);
        let joined = std::thread::spawn(move || {
            let _guard = held.store.lock().unwrap();
            panic!("poison");
        })
        .join();
        assert!(joined.is_err());
        assert!(s.store.is_poisoned());
        assert_eq!(s.load(ProviderKind::OpenAi), Ok(None));
    }

    /// Two extra entries holding a key, as an `Ambiguous` error would carry them.
    fn duplicates(store: &Arc<CredentialStore>) -> Vec<Entry> {
        ["dup1", "dup2"]
            .map(|id| {
                let e = entry(store, id);
                e.set_password("sk-old").unwrap();
                e
            })
            .into()
    }

    fn all_gone(store: &Arc<CredentialStore>) -> bool {
        ["dup1", "dup2"]
            .iter()
            .all(|id| matches!(entry(store, id).get_password(), Err(Error::NoEntry)))
    }

    #[test]
    fn delete_clears_every_ambiguous_entry() {
        let store = mock_store();
        let mut s = KeyringStore::with_store(Arc::clone(&store));
        inject(&store, "openai", Error::Ambiguous(duplicates(&store)));
        assert_eq!(s.delete(ProviderKind::OpenAi), Ok(()));
        assert!(all_gone(&store));
    }

    #[test]
    fn delete_returns_the_failure_of_an_ambiguous_entry() {
        let store = mock_store();
        let mut s = KeyringStore::with_store(Arc::clone(&store));
        let dups = duplicates(&store);
        inject(&store, "dup1", Error::NoStorageAccess(platform_err()));
        inject(&store, "openai", Error::Ambiguous(dups));
        assert_eq!(
            s.delete(ProviderKind::OpenAi),
            Err(SecretStoreError::AccessDenied)
        );
    }

    #[test]
    fn store_replaces_ambiguous_entries() {
        let store = mock_store();
        let mut s = KeyringStore::with_store(Arc::clone(&store));
        inject(&store, "openai", Error::Ambiguous(duplicates(&store)));
        assert_eq!(s.store(ProviderKind::OpenAi, key("sk-new")), Ok(()));
        assert!(all_gone(&store));
        assert_eq!(s.load(ProviderKind::OpenAi), Ok(Some(key("sk-new"))));
    }

    #[test]
    fn load_on_ambiguous_stays_malformed_and_deletes_nothing() {
        let store = mock_store();
        let s = KeyringStore::with_store(Arc::clone(&store));
        inject(&store, "openai", Error::Ambiguous(duplicates(&store)));
        assert_eq!(
            s.load(ProviderKind::OpenAi),
            Err(SecretStoreError::Malformed)
        );
        assert_eq!(entry(&store, "dup1").get_password().unwrap(), "sk-old");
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
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "tests::dead_bus_child", "--ignored"])
            .env(
                "DBUS_SESSION_BUS_ADDRESS",
                "unix:path=/nonexistent/vigie-bus",
            )
            .output()
            .unwrap();
        assert!(out.status.success());
        // Guards against a filter that matches no test (which also exits 0).
        assert!(String::from_utf8_lossy(&out.stdout).contains("1 passed"));
    }
}
