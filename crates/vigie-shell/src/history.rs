//! Composition of the navigation history: setting, file location, opening (ADR-0008 §4, §6).

use std::ffi::OsStr;
use std::fmt::Display;

use vigie_adapter_sqlite::{BroadPermissions, SqliteHistory, data_path};
use vigie_app::browse::Browser;
use vigie_app::ports::{HistoryError, Settings};

use crate::clock::SystemClock;

/// Gives `browser` its history. Disabled: nothing is opened, no directory or file is created.
/// A failure never stops the shell: the browser is told, and `log` gets one line with no path
/// and no address.
pub(crate) fn compose_history(
    browser: Browser,
    settings: &dyn Settings,
    xdg: Option<&OsStr>,
    home: Option<&OsStr>,
    mut log: impl FnMut(&dyn Display),
) -> Browser {
    // Fail closed: an unreadable configuration never turns recording on.
    let enabled = settings.history_enabled().unwrap_or_else(|e| {
        log(&e);
        false
    });
    if !enabled {
        return browser;
    }
    let opened = data_path(xdg, home)
        .ok_or(HistoryError::Unavailable)
        .and_then(|path| {
            let history = SqliteHistory::open(&path)?;
            if let Some(broad) = BroadPermissions::check(&path) {
                log(&format!("history warning: {broad}"));
            }
            Ok(history)
        });
    match opened {
        Ok(history) => browser.with_history(Box::new(history), Box::new(SystemClock)),
        Err(error) => {
            log(&format!("historique indisponible : {error}"));
            browser.with_history_unavailable(error)
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU32, Ordering};

    use vigie_adapter_config::TomlSettings;
    use vigie_app::browse::HistoryStatus;

    use super::*;

    /// Temporary directory removed on drop.
    struct Dir(PathBuf);

    impl Dir {
        fn new() -> Self {
            static N: AtomicU32 = AtomicU32::new(0);
            let path = std::env::temp_dir().join(format!(
                "vigie-shell-history-{}-{}",
                std::process::id(),
                N.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).ok();
        }
    }

    fn run(settings: &TomlSettings, data: &Dir) -> (HistoryStatus, Vec<String>) {
        let mut lines = Vec::new();
        let browser = compose_history(
            Browser::new(),
            settings,
            Some(data.0.as_os_str()),
            None,
            |m| lines.push(m.to_string()),
        );
        (browser.history_status(), lines)
    }

    fn settings(dir: &Dir, content: &str) -> TomlSettings {
        let path = dir.0.join("config.toml");
        fs::write(&path, content).unwrap();
        TomlSettings::at(path)
    }

    fn mode(p: &PathBuf) -> u32 {
        fs::metadata(p).unwrap().permissions().mode() & 0o777
    }

    #[test]
    fn disabled_ignores_an_existing_broad_file() {
        let (cfg, data) = (Dir::new(), Dir::new());
        let file = data.0.join("vigie").join("history.sqlite");
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, "").unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).unwrap();
        let (status, lines) = run(&settings(&cfg, "[history]\nenabled = false\n"), &data);
        assert_eq!(status, HistoryStatus::Disabled);
        assert_eq!(lines.len(), 0);
    }

    #[test]
    fn disabled_creates_nothing() {
        let (cfg, data) = (Dir::new(), Dir::new());
        let (status, lines) = run(&settings(&cfg, "[history]\nenabled = false\n"), &data);
        assert_eq!(status, HistoryStatus::Disabled);
        assert_eq!(lines.len(), 0);
        assert_eq!(fs::read_dir(&data.0).unwrap().count(), 0);
    }

    #[test]
    fn absent_setting_opens_a_private_database() {
        let data = Dir::new();
        let (status, lines) = run(&TomlSettings::at(data.0.join("none.toml")), &data);
        assert_eq!(status, HistoryStatus::Enabled);
        assert_eq!(lines.len(), 0);
        assert_eq!(mode(&data.0.join("vigie")), 0o700);
        assert_eq!(mode(&data.0.join("vigie").join("history.sqlite")), 0o600);
    }

    #[test]
    fn corrupt_file_is_unavailable_untouched_and_logged_without_path() {
        let data = Dir::new();
        let file = data.0.join("vigie").join("history.sqlite");
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        let junk = "https://secret.example/ not a database ".repeat(20);
        fs::write(&file, &junk).unwrap();
        let (status, lines) = run(&TomlSettings::at(data.0.join("none.toml")), &data);
        assert_eq!(status, HistoryStatus::Unavailable(HistoryError::Corrupt));
        assert_eq!(fs::read_to_string(&file).unwrap(), junk);
        assert_eq!(lines.len(), 1);
        let line = lines.join("\n");
        assert!(line.contains("historique indisponible"));
        assert!(!line.contains(data.0.to_str().unwrap()) && !line.contains("secret"));
    }

    #[test]
    fn broad_permissions_log_one_line_without_path_and_change_nothing() {
        let data = Dir::new();
        let dir = data.0.join("vigie");
        let file = dir.join("history.sqlite");
        let none = TomlSettings::at(data.0.join("none.toml"));
        run(&none, &data);
        fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).unwrap();
        let (status, lines) = run(&none, &data);
        assert_eq!(status, HistoryStatus::Enabled);
        assert_eq!(lines.len(), 1);
        assert_eq!(
            lines[0],
            format!("history warning: {}", BroadPermissions::File)
        );
        assert!(!lines[0].contains(data.0.to_str().unwrap()));
        assert_eq!((mode(&file), mode(&dir)), (0o644, 0o700));
    }

    #[test]
    fn unreadable_setting_is_logged_and_history_stays_disabled() {
        let (cfg, data) = (Dir::new(), Dir::new());
        let (status, lines) = run(&settings(&cfg, "[history\n"), &data);
        assert_eq!(status, HistoryStatus::Disabled);
        assert_eq!(lines.len(), 1);
        assert_eq!(fs::read_dir(&data.0).unwrap().count(), 0);
    }

    #[test]
    fn error_outside_history_never_reenables_a_disabled_history() {
        let (cfg, data) = (Dir::new(), Dir::new());
        let content = "[history]\nenabled = false\n[search]\ntemplat = \"x\"\n";
        let (status, _) = run(&settings(&cfg, content), &data);
        assert_eq!(status, HistoryStatus::Disabled);
        assert_eq!(fs::read_dir(&data.0).unwrap().count(), 0);
    }

    #[test]
    fn no_data_location_is_unavailable() {
        let browser = compose_history(
            Browser::new(),
            &TomlSettings::at("/nonexistent/config.toml"),
            None,
            None,
            |_| {},
        );
        assert_eq!(
            browser.history_status(),
            HistoryStatus::Unavailable(HistoryError::Unavailable)
        );
    }
}
