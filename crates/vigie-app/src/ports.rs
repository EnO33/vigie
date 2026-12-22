//! Ports: what the application needs, without knowing how it is done.
//!
//! Each port has a production adapter (`vigie-adapter-*`) and an in-memory fake for tests.

use crate::ai::{ApiKey, ProviderKind};

/// Secret vault. In production: the OS keychain.
pub trait SecretStore {
    /// Stores (or replaces) a provider's key.
    ///
    /// # Errors
    ///
    /// [`SecretStoreError`] if the vault fails.
    fn store(&mut self, provider: ProviderKind, key: ApiKey) -> Result<(), SecretStoreError>;

    /// Reads a provider's key, if any.
    ///
    /// # Errors
    ///
    /// [`SecretStoreError`] if the vault fails.
    fn load(&self, provider: ProviderKind) -> Result<Option<ApiKey>, SecretStoreError>;

    /// Deletes a provider's key. Idempotent: a missing key is `Ok(())`.
    ///
    /// # Errors
    ///
    /// [`SecretStoreError`] if the vault fails.
    fn delete(&mut self, provider: ProviderKind) -> Result<(), SecretStoreError>;
}

/// Secret vault failures. Unit variants only: nothing secret can leak.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum SecretStoreError {
    /// The vault does not answer (no service, no session bus...) or has no default collection.
    #[error("keychain unavailable")]
    Unavailable,
    /// The vault is locked or refused access.
    #[error("keychain locked or access refused")]
    AccessDenied,
    /// The stored value is not a valid key.
    #[error("stored key is malformed")]
    Malformed,
    /// Any other vault failure.
    #[error("keychain failure")]
    Failed,
}

pub mod appearance_store;
pub mod clock;
pub mod color_scheme;
#[cfg(test)]
pub(crate) mod fake_appearance_store;
#[cfg(test)]
pub(crate) mod fake_clock;
#[cfg(test)]
pub(crate) mod fake_color_scheme;
#[cfg(test)]
pub(crate) mod fake_history;
#[cfg(test)]
pub(crate) mod fake_history_recovery;
#[cfg(test)]
pub(crate) mod fake_llm;
#[cfg(test)]
pub(crate) mod fake_page_engine;
#[cfg(test)]
pub(crate) mod fake_secret_store;
#[cfg(test)]
pub(crate) mod fake_settings;
#[cfg(test)]
pub(crate) mod fake_window_surface;
pub mod history;
pub mod llm;
pub mod page_engine;
pub mod recovery;
pub mod settings;
pub mod window_surface;

pub use appearance_store::{AppearanceStore, AppearanceStoreError};
pub use clock::Clock;
pub use color_scheme::{ColorSchemeError, ColorSchemeSource, SchemeSink};
pub use history::{History, HistoryError};
pub use llm::{LlmError, LlmProvider, LlmRequest, StreamEnd};
pub use page_engine::{
    HistoryStep, PageArea, PageAreaError, PageEngine, PageEngineError, PageEvent, PageEventKind,
};
pub use recovery::{HistoryRecovery, OldDatabase, Recovered, RecoveryError};
pub use settings::{Settings, SettingsError};
pub use window_surface::WindowSurface;
