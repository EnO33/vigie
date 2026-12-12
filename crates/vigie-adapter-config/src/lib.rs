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
        // in `read_open`: the driver's `open` has already run by then (ADR-0007 §3).
        match fs::metadata(path) {
            Ok(meta) if meta.is_file() => {
                // Refuse an oversized file without opening it; the `fstat` below still checks.
                if meta.len() > MAX_BYTES {
                    return Err(SettingsError::TooLarge);
                }
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            _ => return Err(SettingsError::Unreadable),
        }
        Self::read_open(path)
    }

    /// Open, `fstat` and bounded read: the part that survives a swap after the `stat`.
    fn read_open(path: &Path) -> Result<Option<Vec<u8>>, SettingsError> {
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

    #[test]
    fn read_open_refuses_an_oversized_regular_file() {
        let p = std::env::temp_dir().join(format!("vigie-cfg-unit-{}-big", std::process::id()));
        let len = usize::try_from(MAX_BYTES + 1).expect("fits usize");
        fs::write(&p, vec![b' '; len]).expect("write big file");
        let got = TomlSettings::read_open(&p);
        drop(fs::remove_file(&p));
        assert_eq!(got, Err(SettingsError::TooLarge));
    }

    /// `/proc/<pid>/cmdline` reports `st_size` 0 but yields more than `MAX_BYTES`: only the
    /// bounded read can refuse it (a file growing after the `fstat`).
    #[cfg(target_os = "linux")]
    #[test]
    fn read_open_refuses_a_file_that_grows_after_the_fstat() {
        let len = usize::try_from(MAX_BYTES + 1).expect("fits usize");
        // A zero-padded interval is valid, so the child stays alive (a zombie reads 0 bytes).
        let mut child = std::process::Command::new("sleep")
            .arg(format!("{}5", "0".repeat(len)))
            .spawn()
            .expect("spawn sleep");
        let p = PathBuf::from(format!("/proc/{}/cmdline", child.id()));
        // `spawn` returns after `exec`, but wait until the cmdline is really that long.
        let ready = (0..500).any(|_| {
            let long = fs::read(&p).is_ok_and(|c| c.len() > len);
            if !long {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            long
        });
        let got = TomlSettings::read_open(&p);
        drop(child.kill());
        drop(child.wait());
        assert!(ready, "child cmdline never exceeded MAX_BYTES");
        assert_eq!(got, Err(SettingsError::TooLarge));
    }

    #[cfg(target_os = "linux")]
    fn fifo(name: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("vigie-cfg-unit-{}-{name}", std::process::id()));
        drop(fs::remove_file(&p));
        rustix::fs::mknodat(
            rustix::fs::CWD,
            &p,
            rustix::fs::FileType::Fifo,
            rustix::fs::Mode::RUSR | rustix::fs::Mode::WUSR,
            0,
        )
        .expect("mkfifo");
        p
    }

    /// A FIFO without a writer blocks a plain `open`: `O_NONBLOCK` lets it through to the
    /// `fstat`, which refuses it. A thread and a timeout turn a regression into a failure.
    #[cfg(target_os = "linux")]
    #[test]
    fn read_open_does_not_block_on_a_fifo() {
        let p = fifo("nonblock");
        let (tx, rx) = std::sync::mpsc::channel();
        let path = p.clone();
        // Detached on purpose: a blocked thread must not hang the run.
        std::thread::spawn(move || drop(tx.send(TomlSettings::read_open(&path))));
        let got = rx.recv_timeout(std::time::Duration::from_secs(5));
        drop(fs::remove_file(&p));
        assert_eq!(
            got.expect("read_open blocked on a FIFO"),
            Err(SettingsError::Unreadable)
        );
    }

    #[cfg(target_os = "linux")]
    const SLAVE_VAR: &str = "VIGIE_TEST_UNIT_PTY_SLAVE";

    /// A tty swapped in after the `stat` must never become the controlling terminal.
    #[cfg(target_os = "linux")]
    #[test]
    fn read_open_does_not_acquire_a_controlling_terminal() {
        use rustix::pty::{OpenptFlags, grantpt, openpt, ptsname, unlockpt};
        let master = openpt(OpenptFlags::RDWR | OpenptFlags::NOCTTY | OpenptFlags::CLOEXEC)
            .expect("cannot open /dev/ptmx: this test needs devpts and must not be skipped");
        grantpt(&master).expect("grantpt");
        unlockpt(&master).expect("unlockpt");
        let slave = ptsname(&master, Vec::new()).expect("ptsname");
        let output = std::process::Command::new(std::env::current_exe().expect("test binary"))
            .args([
                "--exact",
                "tests::child_read_open_pty_slave",
                "--ignored",
                "--nocapture",
            ])
            .env(SLAVE_VAR, slave.to_str().expect("slave path is utf-8"))
            .output()
            .expect("spawn child test");
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            output.status.success(),
            "child failed: {:?}\nstdout:\n{stdout}\nstderr:\n{stderr}",
            output.status
        );
        assert!(
            stdout.contains("test result: ok. 1 passed;"),
            "child test did not run (renamed or filtered out?)\nstdout:\n{stdout}\nstderr:\n{stderr}"
        );
        drop(master);
    }

    /// Runs only as the child of the test above: it becomes a session leader of its own.
    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "re-executed by read_open_does_not_acquire_a_controlling_terminal"]
    fn child_read_open_pty_slave() {
        use std::os::unix::fs::FileTypeExt;
        let Some(slave) = std::env::var_os(SLAVE_VAR) else {
            return;
        };
        let slave = PathBuf::from(slave);
        assert!(
            fs::metadata(&slave)
                .expect("stat slave")
                .file_type()
                .is_char_device(),
            "slave path is not a character device"
        );
        // Positive control: the slave opens with O_NOCTTY, so a later failure is not an open error.
        OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOCTTY)
            .open(&slave)
            .expect("pty slave must open with O_NOCTTY");
        rustix::process::setsid().expect("setsid");
        assert_eq!(
            TomlSettings::read_open(&slave),
            Err(SettingsError::Unreadable)
        );
        let err = OpenOptions::new()
            .read(true)
            .open("/dev/tty")
            .expect_err("the pty slave became the controlling terminal");
        assert_eq!(
            err.raw_os_error(),
            Some(rustix::io::Errno::NXIO.raw_os_error()),
            "/dev/tty must fail with ENXIO, got {err}"
        );
    }
}
