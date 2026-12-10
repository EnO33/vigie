//! Domaine de Vigie : types métier purs.
//!
//! Aucune I/O, aucun async, aucune horloge : tout se teste en mémoire, en millisecondes.
//! Voir `docs/adr/0001-architecture-hexagonale.md`.

pub mod address;
pub mod history;
mod invisible;
pub mod ollama_endpoint;
pub mod page_title;
pub mod search_engine;
pub mod tab;
pub mod web_url;

pub use address::{
    AddressError, AddressInput, AddressInputError, Destination, SearchQuery, classify,
};
pub use history::{
    HistoryEntry, HistoryEntryId, HistoryQuery, HistoryQueryError, HistoryUrl, HistoryUrlError,
    VisitTime, VisitUrl,
};
pub use ollama_endpoint::{OllamaEndpoint, OllamaEndpointError};
pub use page_title::{PageTitle, PageTitleError};
pub use search_engine::{SearchEngine, SearchEngineError};
pub use tab::{Tab, TabId, TabStrip, TabStripError};
pub use web_url::{WebUrl, WebUrlError};
