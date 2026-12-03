//! Adaptateur de configuration : lit `config.toml` pour le port [`Settings`].
//! Le format TOML ne vit qu'ici.

use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{self, Read};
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
#[derive(Debug, Clone, PartialEq, Eq)]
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
        let meta = match fs::metadata(path) {
            Ok(meta) => meta,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(_) => return Err(SettingsError::Unreadable),
        };
        // Un FIFO bloquerait `open` : seuls les fichiers réguliers sont lus.
        if !meta.is_file() {
            return Err(SettingsError::Unreadable);
        }
        if meta.len() > MAX_BYTES {
            return Err(SettingsError::TooLarge);
        }
        let file = File::open(path).map_err(|_| SettingsError::Unreadable)?;
        let mut bytes = Vec::new();
        file.take(MAX_BYTES.saturating_add(1))
            .read_to_end(&mut bytes)
            .map_err(|_| SettingsError::Unreadable)?;
        if u64::try_from(bytes.len()).map_or(true, |n| n > MAX_BYTES) {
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
        let text = std::str::from_utf8(&bytes).map_err(|_| SettingsError::Malformed)?;
        toml::from_str(text)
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
    use vigie_app::ai::ModelNameError;
    use vigie_domain::{OllamaEndpointError, SearchEngineError};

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
    }

    struct Dir(PathBuf);
    impl Dir {
        fn new(name: &str) -> Self {
            let d = std::env::temp_dir().join(format!("vigie-cfg-{}-{name}", std::process::id()));
            fs::create_dir_all(&d).unwrap();
            Self(d)
        }
        fn file(&self, content: &[u8]) -> TomlSettings {
            let p = self.0.join("config.toml");
            fs::write(&p, content).unwrap();
            TomlSettings::at(p)
        }
    }
    impl Drop for Dir {
        fn drop(&mut self) {
            drop(fs::remove_dir_all(&self.0));
        }
    }

    #[test]
    fn missing_or_empty_is_none() {
        let d = Dir::new("none");
        assert_eq!(TomlSettings::at(d.0.join("nope")).search_engine(), Ok(None));
        assert_eq!(d.file(b"").search_engine(), Ok(None));
        assert_eq!(d.file(b"[search]\n").search_engine(), Ok(None));
        assert_eq!(TomlSettings { path: None }.search_engine(), Ok(None));
    }

    #[test]
    fn valid_template() {
        let d = Dir::new("ok");
        let s = d.file(b"[search]\ntemplate = \"https://example.org/s?q={query}\"\n");
        let expected = SearchEngine::parse("https://example.org/s?q={query}").unwrap();
        assert_eq!(s.search_engine(), Ok(Some(expected)));
    }

    #[test]
    fn invalid_templates() {
        let d = Dir::new("tpl");
        assert_eq!(
            d.file(b"[search]\ntemplate = \"http://e.org/?q={query}\"")
                .search_engine(),
            Err(SettingsError::InvalidSearchEngine(
                SearchEngineError::NotHttps
            ))
        );
        assert_eq!(
            d.file(b"[search]\ntemplate = \"https://e.org/\"")
                .search_engine(),
            Err(SettingsError::InvalidSearchEngine(
                SearchEngineError::Placeholder
            ))
        );
    }

    #[test]
    fn malformed() {
        let d = Dir::new("bad");
        for content in [
            &b"[search"[..],
            b"[search]\ntemplat = \"x\"",
            b"[search]\ntemplate = 3",
            b"other = 1",
            b"\xff\xfe",
        ] {
            assert_eq!(
                d.file(content).search_engine(),
                Err(SettingsError::Malformed)
            );
        }
    }

    #[test]
    fn history_enabled_rules() {
        let d = Dir::new("hist");
        assert_eq!(
            TomlSettings::at(d.0.join("nope")).history_enabled(),
            Ok(true)
        );
        assert_eq!(TomlSettings { path: None }.history_enabled(), Ok(true));
        for (content, want) in [
            (&b""[..], true),
            (b"[history]\n", true),
            (b"[history]\nenabled = true", true),
            (b"[history]\nenabled = false", false),
            (b"[search]\ntemplate = \"https://e.org/?q={query}\"", true),
        ] {
            assert_eq!(d.file(content).history_enabled(), Ok(want));
        }
    }

    #[test]
    fn history_malformed_without_leak() {
        let d = Dir::new("histbad");
        for content in [
            &b"[history]\nenabled = \"SECRET-TOKEN\""[..],
            b"[history]\nretention = 3",
        ] {
            let err = d.file(content).history_enabled().unwrap_err();
            assert_eq!(err, SettingsError::Malformed);
            assert!(!format!("{err} {err:?}").contains("SECRET-TOKEN"));
        }
    }

    #[test]
    fn history_search_unchanged_and_same_file_errors() {
        let d = Dir::new("histsame");
        let s = d.file(b"[history]\nenabled = false\n");
        assert_eq!(s.search_engine(), Ok(None));
        assert_eq!(
            TomlSettings::at(&d.0).history_enabled(),
            Err(SettingsError::Unreadable)
        );
        let big = d.file(&b"#".repeat(65_537));
        assert_eq!(big.history_enabled(), Err(SettingsError::TooLarge));
    }

    #[test]
    fn size_limit() {
        let d = Dir::new("big");
        let limit = 65_536;
        let mut ok = b"#".repeat(limit);
        assert_eq!(d.file(&ok).search_engine(), Ok(None));
        ok.push(b'#');
        assert_eq!(d.file(&ok).search_engine(), Err(SettingsError::TooLarge));
    }

    #[test]
    fn directory_is_unreadable() {
        let d = Dir::new("dir");
        assert_eq!(
            TomlSettings::at(&d.0).search_engine(),
            Err(SettingsError::Unreadable)
        );
    }

    #[test]
    fn metadata_error_other_than_not_found_is_unreadable() {
        let d = Dir::new("notdir");
        let s = d.file(b"");
        // `config.toml` est un fichier : `config.toml/x` donne ENOTDIR.
        let under_file = TomlSettings::at(d.0.join("config.toml").join("x"));
        assert_eq!(under_file.search_engine(), Err(SettingsError::Unreadable));
        drop(s);
    }

    #[test]
    fn fifo_is_unreadable_without_blocking() {
        let d = Dir::new("fifo");
        let p = d.0.join("config.toml");
        let made = std::process::Command::new("mkfifo")
            .arg(&p)
            .status()
            .unwrap();
        assert!(made.success());
        let (tx, rx) = std::sync::mpsc::channel();
        // Si le correctif manque, ce thread reste bloqué dans open(2) : on le laisse.
        std::thread::spawn(move || drop(tx.send(TomlSettings::at(p).search_engine())));
        let got = rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
        assert_eq!(got, Err(SettingsError::Unreadable));
    }

    #[test]
    fn relative_home_is_ignored() {
        assert_eq!(config_path(None, Some(os("foo"))), None);
    }

    #[test]
    fn no_read_permission_is_unreadable() {
        use std::os::unix::fs::PermissionsExt;
        let d = Dir::new("perm");
        let s = d.file(b"");
        let p = d.0.join("config.toml");
        fs::set_permissions(&p, fs::Permissions::from_mode(0o000)).unwrap();
        if File::open(&p).is_ok() {
            // root ignore les droits : le cas n'est pas testable.
            return;
        }
        assert_eq!(s.search_engine(), Err(SettingsError::Unreadable));
    }

    #[test]
    fn errors_do_not_leak_content() {
        let d = Dir::new("leak");
        let err = d
            .file(b"SECRET-TOKEN = 1\n[search")
            .search_engine()
            .unwrap_err();
        assert!(!format!("{err} {err:?}").contains("SECRET-TOKEN"));
    }

    fn model(s: &TomlSettings, p: ProviderKind) -> Result<Option<String>, SettingsError> {
        s.ai_model(p).map(|m| m.map(|m| m.as_str().to_owned()))
    }

    const ALL: [ProviderKind; 4] = [
        ProviderKind::Anthropic,
        ProviderKind::OpenAi,
        ProviderKind::Mistral,
        ProviderKind::Ollama,
    ];

    #[test]
    fn ai_model_absent_is_none() {
        let d = Dir::new("aimissing");
        // `Dir::file` reuses one path and reads are lazy: assert right after each write.
        let contents: [&[u8]; 3] = [
            b"",
            b"[ai]\n",
            b"[ai.openai]\n[ai.ollama]\nendpoint = \"http://127.0.0.1\"",
        ];
        for s in [
            TomlSettings::at(d.0.join("nope")),
            TomlSettings { path: None },
        ] {
            for p in ALL {
                assert_eq!(model(&s, p), Ok(None));
            }
        }
        for content in contents {
            let s = d.file(content);
            for p in ALL {
                assert_eq!(model(&s, p), Ok(None), "{content:?}");
            }
        }
    }

    #[test]
    fn ai_model_is_per_provider() {
        let d = Dir::new("aiprov");
        let s = d.file(b"[ai.openai]\nmodel = \"gpt-x\"\n[ai.ollama]\nmodel = \"llama3.2:3b\"");
        assert_eq!(model(&s, ProviderKind::OpenAi), Ok(Some("gpt-x".into())));
        assert_eq!(
            model(&s, ProviderKind::Ollama),
            Ok(Some("llama3.2:3b".into()))
        );
        assert_eq!(model(&s, ProviderKind::Mistral), Ok(None));
        assert_eq!(model(&s, ProviderKind::Anthropic), Ok(None));
    }

    #[test]
    fn ai_model_errors() {
        let d = Dir::new("aibad");
        let s = d.file(b"[ai.openai]\nmodel = \"bad model\"");
        assert_eq!(
            s.ai_model(ProviderKind::OpenAi),
            Err(SettingsError::InvalidModel(
                ModelNameError::InvalidCharacter
            ))
        );
        assert_eq!(model(&s, ProviderKind::Mistral), Ok(None));
        let empty = d.file(b"[ai.mistral]\nmodel = \"\"");
        assert_eq!(
            empty.ai_model(ProviderKind::Mistral),
            Err(SettingsError::InvalidModel(ModelNameError::Empty))
        );
        for content in [
            &b"[ai.openai]\nmodel = 3"[..],
            b"[ai.openai]\nbase_url = \"https://e.org\"",
            b"[ai.groq]\nmodel = \"x\"",
            b"[ai]\nmodel = \"x\"",
        ] {
            let bad = d.file(content);
            for p in ALL {
                assert_eq!(bad.ai_model(p), Err(SettingsError::Malformed));
            }
            assert_eq!(bad.ollama_endpoint(), Err(SettingsError::Malformed));
        }
    }

    #[test]
    fn ollama_cloud_model_rejected_only_for_ollama() {
        let d = Dir::new("aicloud");
        for name in ["gpt-oss:20b:cloud", "gpt-oss:120b-cloud"] {
            let s = d.file(
                format!("[ai.ollama]\nmodel = \"{name}\"\n[ai.openai]\nmodel = \"{name}\"")
                    .as_bytes(),
            );
            assert_eq!(
                s.ai_model(ProviderKind::Ollama),
                Err(SettingsError::InvalidModel(ModelNameError::CloudModel))
            );
            assert_eq!(model(&s, ProviderKind::OpenAi), Ok(Some(name.into())));
        }
    }

    #[test]
    fn ollama_endpoint_rules() {
        let d = Dir::new("aiep");
        assert_eq!(d.file(b"").ollama_endpoint(), Ok(None));
        assert_eq!(
            d.file(b"[ai.ollama]\nmodel = \"m\"").ollama_endpoint(),
            Ok(None)
        );
        let ok = d.file(b"[ai.ollama]\nendpoint = \"http://localhost:11434\"");
        assert_eq!(
            ok.ollama_endpoint().unwrap().unwrap().as_str(),
            "http://127.0.0.1:11434/"
        );
        let remote = d.file(b"[ai.ollama]\nendpoint = \"http://192.168.1.10:11434\"");
        assert_eq!(
            remote.ollama_endpoint(),
            Err(SettingsError::InvalidOllamaEndpoint(
                OllamaEndpointError::NotLoopback
            ))
        );
    }

    #[test]
    fn invalid_endpoint_does_not_leak() {
        let d = Dir::new("aileak");
        let s = d.file(b"[ai.ollama]\nendpoint = \"http://sk-vigie-witness-x@127.0.0.1\"");
        let err = s.ollama_endpoint().unwrap_err();
        assert!(!format!("{err} {err:?}").contains("sk-vigie-witness-x"));
    }

    #[test]
    fn bad_ai_table_never_switches_history_back_on() {
        let d = Dir::new("aihist");
        // Structural error in [ai]: history is an error, not the default `true`.
        let s = d.file(b"[history]\nenabled = false\n[ai.openai]\nbase_url = \"x\"");
        assert_eq!(s.history_enabled(), Err(SettingsError::Malformed));
        assert_eq!(s.search_engine(), Err(SettingsError::Malformed));
        // Semantic error in [ai]: other settings are unaffected and keep their values.
        let semantic = d.file(b"[history]\nenabled = false\n[ai.openai]\nmodel = \"bad model\"");
        assert_eq!(semantic.history_enabled(), Ok(false));
        assert_eq!(semantic.search_engine(), Ok(None));
    }
}
