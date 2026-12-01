//! In-memory fake of [`SecretStore`]: executable reference of the contract.

use std::cell::Cell;
use std::collections::HashMap;

use super::{SecretStore, SecretStoreError};
use crate::ai::{ApiKey, ProviderKind};

#[derive(Default)]
pub(crate) struct FakeSecretStore {
    keys: HashMap<ProviderKind, ApiKey>,
    failure: Cell<Option<SecretStoreError>>,
    loads: Cell<usize>,
    fail_on_load: Cell<Option<(usize, SecretStoreError)>>,
}

impl FakeSecretStore {
    /// The next call, whichever it is, fails with `error` and changes nothing.
    pub(crate) fn fail_next(&self, error: SecretStoreError) {
        self.failure.set(Some(error));
    }

    /// The `n`th `load` call (1-based) fails with `error`.
    pub(crate) fn fail_on_load(&self, n: usize, error: SecretStoreError) {
        self.fail_on_load.set(Some((n, error)));
    }

    /// How many times `load` was called.
    pub(crate) fn loads(&self) -> usize {
        self.loads.get()
    }

    fn enter(&self) -> Result<(), SecretStoreError> {
        self.failure.take().map_or(Ok(()), Err)
    }
}

impl SecretStore for FakeSecretStore {
    fn store(&mut self, provider: ProviderKind, key: ApiKey) -> Result<(), SecretStoreError> {
        self.enter()?;
        self.keys.insert(provider, key);
        Ok(())
    }

    fn load(&self, provider: ProviderKind) -> Result<Option<ApiKey>, SecretStoreError> {
        let count = self.loads.get().saturating_add(1);
        self.loads.set(count);
        if let Some((n, error)) = self.fail_on_load.get()
            && n == count
        {
            self.failure.set(Some(error));
        }
        self.enter()?;
        Ok(self.keys.get(&provider).cloned())
    }

    fn delete(&mut self, provider: ProviderKind) -> Result<(), SecretStoreError> {
        self.enter()?;
        self.keys.remove(&provider);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key() -> ApiKey {
        ApiKey::parse("sk-a").unwrap()
    }

    #[test]
    fn delete_removes_and_is_idempotent() {
        let mut s = FakeSecretStore::default();
        s.store(ProviderKind::Anthropic, key()).unwrap();
        s.delete(ProviderKind::Anthropic).unwrap();
        assert_eq!(s.load(ProviderKind::Anthropic), Ok(None));
        assert_eq!(s.delete(ProviderKind::Anthropic), Ok(()));
    }

    #[test]
    fn injected_failure_fires_once_and_changes_nothing() {
        let mut s = FakeSecretStore::default();
        s.store(ProviderKind::Anthropic, key()).unwrap();
        let denied = SecretStoreError::AccessDenied;

        s.fail_next(denied);
        assert_eq!(s.store(ProviderKind::OpenAi, key()), Err(denied));
        s.fail_next(denied);
        assert_eq!(s.load(ProviderKind::Anthropic), Err(denied));
        s.fail_next(denied);
        assert_eq!(s.delete(ProviderKind::Anthropic), Err(denied));

        assert_eq!(s.load(ProviderKind::OpenAi), Ok(None));
        assert_eq!(s.load(ProviderKind::Anthropic), Ok(Some(key())));
    }
}
