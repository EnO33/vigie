//! Adaptateur de configuration : lit `config.toml` pour le port [`Settings`].
//! Le format TOML ne vit qu'ici.

use std::ffi::OsStr;
use std::fs::{self, OpenOptions};
use std::io::{self, Read};
use std::ops::BitOr;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use vigie_app::ai::{ModelName, ProviderKind};
use vigie_app::ports::{Settings, SettingsError};
use vigie_domain::{OllamaEndpoint, SearchEngine};

/// Taille maximale du fichier : 64 Kio.
const MAX_BYTES: u64 = 64 * 1024;

/// Chemin de `config.toml` selon la spécification XDG Base Directory :
/// `$XDG_CONFIG_HOME` s'il est absolu (un chemin relatif ou vide est ignoré),
/// sinon `$HOME/.config` si `HOME` est absolu, sinon `None`.
#[must_use]
pub fn config_path(xdg: Option<&OsStr>, home: Option<&OsStr>) -> Option<PathBuf> {
    let base = xdg
        .map(Path::new)
        .filter(|p| p.is_absolute())
        .map(Path::to_path_buf)
        .or_else(|| {
            home.map(Path::new)
                .filter(|h| h.is_absolute())
                .map(|h| h.join(".config"))
        })?;
    Some(base.join("vigie").join("config.toml"))
}

/// Lit la configuration dans un fichier TOML.
#[derive(Debug)]
pub struct TomlSettings {
    path: Option<PathBuf>,
}

impl TomlSettings {
    /// Fichier déduit de `XDG_CONFIG_HOME` et `HOME`.
    #[must_use]
    pub fn from_env() -> Self {
        let path = config_path(
            std::env::var_os("XDG_CONFIG_HOME").as_deref(),
            std::env::var_os("HOME").as_deref(),
        );
        Self { path }
    }

    /// Fichier à un chemin donné.
    #[must_use]
    pub fn at(path: impl Into<PathBuf>) -> Self {
        Self {
            path: Some(path.into()),
        }
    }

    /// Contenu du fichier, `None` s'il n'existe pas.
    fn read(path: &Path) -> Result<Option<Vec<u8>>, SettingsError> {
        // `stat` first: it never calls a driver's `open`, so a device is refused unopened when
        // nothing races. A swap between this check and the open is only caught by the `fstat`
        // below: the driver's `open` has already run by then (ADR-0007 §3).
        match fs::metadata(path) {
            Ok(meta) if meta.is_file() => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            _ => return Err(SettingsError::Unreadable),
        }
        // Single, non-blocking open: a FIFO swapped in for the file does not block `open`,
        // and the checks below act on the descriptor (no race). `O_NOCTTY`: a tty swapped in
        // for the file never becomes the controlling terminal.
        // `bitor` as a method: the `|` operator mutant (`^`) is equivalent on disjoint bits.
        let flags = libc::O_NONBLOCK.bitor(libc::O_NOCTTY);
        let file = match OpenOptions::new().read(true).custom_flags(flags).open(path) {
            Ok(file) => file,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(_) => return Err(SettingsError::Unreadable),
        };
        let meta = file.metadata().map_err(|_| SettingsError::Unreadable)?;
        if !meta.is_file() {
            return Err(SettingsError::Unreadable);
        }
        if meta.len() > MAX_BYTES {
            return Err(SettingsError::TooLarge);
        }
        // The file may grow after the fstat: the read stays bounded.
        let mut bytes = Vec::new();
        file.take(MAX_BYTES.saturating_add(1))
            .read_to_end(&mut bytes)
            .map_err(|_| SettingsError::Unreadable)?;
        if !u64::try_from(bytes.len()).is_ok_and(|n| n <= MAX_BYTES) {
            return Err(SettingsError::TooLarge);
        }
        Ok(Some(bytes))
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Document {
    search: Option<Search>,
    history: Option<History>,
    ai: Option<Ai>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Ai {
    anthropic: Option<Provider>,
    openai: Option<Provider>,
    mistral: Option<Provider>,
    ollama: Option<OllamaTable>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Provider {
    model: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OllamaTable {
    model: Option<String>,
    endpoint: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Search {
    template: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct History {
    enabled: Option<bool>,
}

impl TomlSettings {
    /// Document parsé, `None` sans chemin ni fichier. Une lecture par appel.
    fn document(&self) -> Result<Option<Document>, SettingsError> {
        let Some(path) = &self.path else {
            return Ok(None);
        };
        let Some(bytes) = Self::read(path)? else {
            return Ok(None);
        };
        // L'erreur de `toml` cite la ligne fautive : on ne la propage jamais.
        toml::from_slice(&bytes)
            .map(Some)
            .map_err(|_| SettingsError::Malformed)
    }
}

impl Settings for TomlSettings {
    fn history_enabled(&self) -> Result<bool, SettingsError> {
        Ok(self
            .document()?
            .and_then(|d| d.history)
            .and_then(|h| h.enabled)
            .unwrap_or(true))
    }

    fn search_engine(&self) -> Result<Option<SearchEngine>, SettingsError> {
        let Some(doc) = self.document()? else {
            return Ok(None);
        };
        let Some(template) = doc.search.and_then(|s| s.template) else {
            return Ok(None);
        };
        Ok(Some(SearchEngine::parse(&template)?))
    }

    fn ai_model(&self, provider: ProviderKind) -> Result<Option<ModelName>, SettingsError> {
        let Some(ai) = self.document()?.and_then(|d| d.ai) else {
            return Ok(None);
        };
        let raw = match provider {
            ProviderKind::Anthropic => ai.anthropic.and_then(|p| p.model),
            ProviderKind::OpenAi => ai.openai.and_then(|p| p.model),
            ProviderKind::Mistral => ai.mistral.and_then(|p| p.model),
            ProviderKind::Ollama => ai.ollama.and_then(|p| p.model),
        };
        raw.map(|m| ModelName::parse_for(provider, &m))
            .transpose()
            .map_err(SettingsError::from)
    }

    fn ollama_endpoint(&self) -> Result<Option<OllamaEndpoint>, SettingsError> {
        let raw = self
            .document()?
            .and_then(|d| d.ai)
            .and_then(|a| a.ollama)
            .and_then(|o| o.endpoint);
        raw.map(|e| OllamaEndpoint::parse(&e))
            .transpose()
            .map_err(SettingsError::from)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn os(s: &str) -> &OsStr {
        OsStr::new(s)
    }

    #[test]
    fn path_rules() {
        let p = |s: &str| Some(PathBuf::from(s));
        assert_eq!(config_path(Some(os("/x")), None), p("/x/vigie/config.toml"));
        assert_eq!(
            config_path(Some(os("rel")), Some(os("/h"))),
            p("/h/.config/vigie/config.toml")
        );
        assert_eq!(
            config_path(Some(os("")), Some(os("/h"))),
            p("/h/.config/vigie/config.toml")
        );
        assert_eq!(
            config_path(None, Some(os("/h"))),
            p("/h/.config/vigie/config.toml")
        );
        assert_eq!(config_path(None, None), None);
        assert_eq!(config_path(Some(os("rel")), None), None);
        assert_eq!(config_path(None, Some(os("foo"))), None);
    }

    #[test]
    fn no_path_means_defaults() {
        let s = TomlSettings { path: None };
        assert_eq!(s.search_engine(), Ok(None));
        assert_eq!(s.history_enabled(), Ok(true));
        for p in [
            ProviderKind::Anthropic,
            ProviderKind::OpenAi,
            ProviderKind::Mistral,
            ProviderKind::Ollama,
        ] {
            assert_eq!(s.ai_model(p), Ok(None));
        }
        assert_eq!(s.ollama_endpoint(), Ok(None));
    }
}
