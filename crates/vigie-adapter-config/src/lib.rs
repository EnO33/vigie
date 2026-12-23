//! Adaptateur de configuration : lit `config.toml` pour le port [`Settings`].
//! Le format TOML ne vit qu'ici.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use vigie_app::ai::{ModelName, ProviderKind};
use vigie_app::ports::{Settings, SettingsError};
use vigie_domain::{OllamaEndpoint, SearchEngine};

mod appearance;
mod guard;

pub use appearance::{TomlAppearanceStore, appearance_path};
use guard::ReadError;

impl From<ReadError> for SettingsError {
    fn from(e: ReadError) -> Self {
        match e {
            ReadError::Unreadable => Self::Unreadable,
            ReadError::TooLarge => Self::TooLarge,
        }
    }
}

/// Taille maximale du fichier : 64 Kio.
const MAX_BYTES: u64 = 64 * 1024;

/// Chemin de `config.toml` selon la spécification XDG Base Directory :
/// `$XDG_CONFIG_HOME` s'il est absolu (un chemin relatif ou vide est ignoré),
/// sinon `$HOME/.config` si `HOME` est absolu, sinon `None`.
#[must_use]
pub fn config_path(xdg: Option<&OsStr>, home: Option<&OsStr>) -> Option<PathBuf> {
    vigie_file(xdg, home, "config.toml")
}

/// `<XDG config base>/vigie/<name>`, same base rule as [`config_path`].
fn vigie_file(xdg: Option<&OsStr>, home: Option<&OsStr>, name: &str) -> Option<PathBuf> {
    let base = xdg
        .map(Path::new)
        .filter(|p| p.is_absolute())
        .map(Path::to_path_buf)
        .or_else(|| {
            home.map(Path::new)
                .filter(|h| h.is_absolute())
                .map(|h| h.join(".config"))
        })?;
    Some(base.join("vigie").join(name))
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
    default_provider: Option<String>,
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
        let Some(bytes) = guard::read(path, MAX_BYTES)? else {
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

    fn ai_default_provider(&self) -> Result<Option<ProviderKind>, SettingsError> {
        let raw = self
            .document()?
            .and_then(|d| d.ai)
            .and_then(|a| a.default_provider);
        raw.map(|n| ProviderKind::from_name(&n).ok_or(SettingsError::InvalidProvider))
            .transpose()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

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
        assert_eq!(s.ai_default_provider(), Ok(None));
    }

    #[test]
    fn every_provider_name_is_an_ai_table() {
        for kind in ProviderKind::ALL {
            let p = std::env::temp_dir().join(format!(
                "vigie-cfg-unit-{}-ai-{}",
                std::process::id(),
                kind.name()
            ));
            fs::write(&p, format!("[ai.{}]\nmodel = \"m\"\n", kind.name())).expect("write");
            let got = TomlSettings {
                path: Some(p.clone()),
            }
            .ai_model(kind);
            drop(fs::remove_file(&p));
            let model = got.expect("table parses").expect("model set");
            assert_eq!(model.as_str(), "m");
        }
    }
}
