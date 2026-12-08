//! Composition of the navigation history: setting, file location, opening (ADR-0008 §4, §6).

use std::ffi::OsStr;
use std::fmt::Display;
use std::path::Path;

use vigie_adapter_sqlite::{BroadPermissions, SqliteHistory, SqliteRecovery, data_path};
use vigie_app::browse::Browser;
use vigie_app::ports::{HistoryError, Settings};

use crate::clock::SystemClock;

/// The log line for a history file or directory open to other users; `None` if both are
/// private. Never carries a path.
pub(crate) fn permissions_warning(path: &Path) -> Option<String> {
    BroadPermissions::check(path).map(|broad| format!("history warning: {broad}"))
}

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
    let path = data_path(xdg, home);
    let opened = path
        .as_deref()
        .ok_or(HistoryError::Unavailable)
        .and_then(|path| {
            let history = SqliteHistory::open(path)?;
            if let Some(warning) = permissions_warning(path) {
                log(&warning);
            }
            Ok(history)
        });
    // Offered whether opening succeeded or failed: the browser decides from the status.
    let browser = match path {
        Some(path) => browser
            .with_history_recovery(Box::new(SqliteRecovery::new(path)), Box::new(SystemClock)),
        None => browser,
    };
    match opened {
        Ok(history) => browser.with_history(Box::new(history), Box::new(SystemClock)),
        Err(error) => {
            log(&unavailable_line(error));
            browser.with_history_unavailable(error)
        }
    }
}

/// The log line for a history that cannot be used; `Unavailable` already says so.
pub(crate) fn unavailable_line(error: HistoryError) -> String {
    match error {
        HistoryError::Unavailable => error.to_string(),
        HistoryError::Corrupt
        | HistoryError::Incompatible
        | HistoryError::ReadOnly
        | HistoryError::Busy
        | HistoryError::DiskFull
        | HistoryError::NotFound => format!("historique indisponible : {error}"),
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU32, Ordering};

    use super::unavailable_line;
    use vigie_adapter_config::TomlSettings;
    use vigie_app::browse::HistoryStatus;
    use vigie_app::history_view::RecoveryOffer;
    use vigie_app::ports::{HistoryStep, PageArea, PageEngine, PageEngineError};
    use vigie_app::ui_command::UiCommand;
    use vigie_domain::{HistoryQuery, TabId, WebUrl};

    use vigie_adapter_sqlite::set_aside_name;
    use vigie_app::browse::BrowseError;
    use vigie_app::ports::Clock;

    use crate::events::{
        EventError, ShellEvent, applied_lines, apply, recovery_line, recovery_lines,
    };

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

    fn garbage(data: &Dir) -> PathBuf {
        let file = data.0.join("vigie").join("history.sqlite");
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, "https://secret.example/ not a database ".repeat(20)).unwrap();
        file
    }

    fn compose(settings: &TomlSettings, data: &Dir, log: &mut Vec<String>) -> Browser {
        compose_history(
            Browser::new(),
            settings,
            Some(data.0.as_os_str()),
            None,
            |m| log.push(m.to_string()),
        )
    }

    struct NoEngine;

    impl PageEngine for NoEngine {
        fn create_view(&mut self, _: TabId) -> Result<(), PageEngineError> {
            Ok(())
        }
        fn load(&mut self, _: TabId, _: &WebUrl) -> Result<(), PageEngineError> {
            Ok(())
        }
        fn history(&mut self, _: TabId, _: HistoryStep) -> Result<(), PageEngineError> {
            Ok(())
        }
        fn reload(&mut self, _: TabId) -> Result<(), PageEngineError> {
            Ok(())
        }
        fn close_view(&mut self, _: TabId) -> Result<(), PageEngineError> {
            Ok(())
        }
        fn show_view(&mut self, _: TabId) -> Result<(), PageEngineError> {
            Ok(())
        }
        fn hide_view(&mut self, _: TabId) -> Result<(), PageEngineError> {
            Ok(())
        }
        fn set_page_area(&mut self, _: PageArea) -> Result<(), PageEngineError> {
            Ok(())
        }
    }

    /// Opens the panel, then reads what the recovery button shows.
    fn offer(browser: &mut Browser) -> RecoveryOffer {
        let search = UiCommand::HistorySearch(HistoryQuery::new("").unwrap());
        browser.handle(&mut NoEngine, search).unwrap();
        browser.history_view().unwrap().recovery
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
        let mut log = Vec::new();
        let mut browser = compose(
            &settings(&cfg, "[history]\nenabled = false\n"),
            &data,
            &mut log,
        );
        let recover = ShellEvent::Ui(Ok(UiCommand::HistoryRecover));
        assert!(matches!(
            apply(&mut browser, &mut NoEngine, recover),
            Err(EventError::Browse(BrowseError::RecoveryNotOffered))
        ));
        assert_eq!(offer(&mut browser), RecoveryOffer::Hidden);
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

    #[test]
    fn corrupt_file_offers_recovery() {
        let data = Dir::new();
        garbage(&data);
        let mut log = Vec::new();
        let mut browser = compose(&TomlSettings::at(data.0.join("none.toml")), &data, &mut log);
        assert_eq!(
            browser.history_status(),
            HistoryStatus::Unavailable(HistoryError::Corrupt)
        );
        assert_eq!(offer(&mut browser), RecoveryOffer::Offered);
    }

    #[test]
    fn valid_database_hides_recovery() {
        let data = Dir::new();
        let mut log = Vec::new();
        let mut browser = compose(&TomlSettings::at(data.0.join("none.toml")), &data, &mut log);
        assert_eq!(offer(&mut browser), RecoveryOffer::Hidden);
    }

    #[test]
    fn recovering_a_corrupt_file_keeps_the_bytes_and_logs_one_clean_line() {
        let data = Dir::new();
        let file = garbage(&data);
        let original = fs::read(&file).unwrap();
        let mut log = Vec::new();
        let mut browser = compose(&TomlSettings::at(data.0.join("none.toml")), &data, &mut log);
        let before = SystemClock.now();
        let result = apply(
            &mut browser,
            &mut NoEngine,
            ShellEvent::Ui(Ok(UiCommand::HistoryRecover)),
        );
        let after = SystemClock.now();
        let line = recovery_line(&result).unwrap();
        assert_eq!(line, "history recovery: ok");
        assert_eq!(browser.history_status(), HistoryStatus::Enabled);
        let aside = fs::read_dir(file.parent().unwrap())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|n| n.starts_with("history.sqlite.damaged-"))
            .collect::<Vec<_>>();
        // Either name, in case UTC midnight passed during the call.
        assert_eq!(aside.len(), 1);
        assert!(aside[0] == set_aside_name(before, 1) || aside[0] == set_aside_name(after, 1));
        assert_eq!(fs::read(file.with_file_name(&aside[0])).unwrap(), original);
        assert!(!line.contains('/') && !line.contains(&aside[0]));
    }

    /// True if the process ignores modes (root): the permission assertions would mean nothing.
    fn ignores_modes() -> bool {
        let data = Dir::new();
        fs::set_permissions(&data.0, fs::Permissions::from_mode(0o500)).unwrap();
        let ignored = fs::write(data.0.join("probe"), "").is_ok();
        fs::set_permissions(&data.0, fs::Permissions::from_mode(0o700)).unwrap();
        ignored
    }

    /// Runs the recovery of a corrupt file in a data directory of mode `mode`; the log lines.
    fn recovery_log(mode: u32, broken: bool) -> Vec<String> {
        let data = Dir::new();
        let file = garbage(&data);
        let dir = file.parent().unwrap();
        fs::set_permissions(dir, fs::Permissions::from_mode(mode)).unwrap();
        let mut log = Vec::new();
        let mut browser = compose(&TomlSettings::at(data.0.join("none.toml")), &data, &mut log);
        if broken {
            // No write access to the directory: the set-aside fails.
            fs::set_permissions(dir, fs::Permissions::from_mode(0o500)).unwrap();
        }
        let result = apply(
            &mut browser,
            &mut NoEngine,
            ShellEvent::Ui(Ok(UiCommand::HistoryRecover)),
        );
        let path = data_path(Some(data.0.as_os_str()), None);
        let lines = recovery_lines(&result, path.as_deref());
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700)).unwrap();
        lines
    }

    #[test]
    fn successful_recovery_in_a_broad_directory_logs_the_warning() {
        if ignores_modes() {
            return;
        }
        let lines = recovery_log(0o755, false);
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0], "history recovery: ok");
        assert!(lines[1].starts_with("history warning: "));
        assert!(!lines.concat().contains('/') && !lines.concat().contains("damaged"));
    }

    #[test]
    fn successful_recovery_in_a_private_directory_logs_only_ok() {
        if ignores_modes() {
            return;
        }
        let lines = recovery_log(0o700, false);
        assert_eq!(lines, ["history recovery: ok"]);
    }

    #[test]
    fn failed_recovery_logs_no_permissions_warning() {
        if ignores_modes() {
            return;
        }
        let lines = recovery_log(0o755, true);
        assert_eq!(lines.len(), 1);
        assert!(lines[0].starts_with("history recovery: ") && lines[0] != "history recovery: ok");
    }

    #[test]
    fn applied_lines_for_a_rejected_non_recovery_event_is_the_error() {
        let mut browser = Browser::new();
        let recover = ShellEvent::Ui(Ok(UiCommand::HistoryRecover));
        let result = apply(&mut browser, &mut NoEngine, recover);
        let expected = result.as_ref().err().map(ToString::to_string).unwrap();
        // Same event, not flagged as a recovery: logged like any rejected command.
        assert_eq!(applied_lines(false, result, None), [expected]);
    }

    #[test]
    fn applied_lines_for_a_recovery_with_no_own_line_falls_back_to_the_error() {
        let mut browser = Browser::new();
        let recover = ShellEvent::Ui(Ok(UiCommand::HistoryRecover));
        let result = apply(&mut browser, &mut NoEngine, recover);
        let expected = result.as_ref().err().map(ToString::to_string).unwrap();
        assert_eq!(applied_lines(true, result, None), [expected]);
    }

    #[test]
    fn applied_lines_for_a_successful_non_recovery_event_is_empty() {
        assert_eq!(applied_lines(false, Ok(()), None), Vec::<String>::new());
    }

    #[test]
    fn applied_lines_for_a_recovery_is_the_recovery_lines() {
        assert_eq!(applied_lines(true, Ok(()), None), ["history recovery: ok"]);
    }

    #[test]
    fn relative_home_and_no_xdg_offer_no_recovery() {
        let mut browser = compose_history(
            Browser::new(),
            &TomlSettings::at("/nonexistent/config.toml"),
            None,
            Some(OsStr::new("relative")),
            |_| {},
        );
        let recover = ShellEvent::Ui(Ok(UiCommand::HistoryRecover));
        let result = apply(&mut browser, &mut NoEngine, recover);
        assert_eq!(recovery_line(&result), None);
        assert_eq!(offer(&mut browser), RecoveryOffer::Hidden);
    }

    #[test]
    fn unavailable_line_does_not_stutter() {
        assert_eq!(
            unavailable_line(HistoryError::Unavailable),
            "historique indisponible"
        );
        for error in [
            HistoryError::Corrupt,
            HistoryError::Incompatible,
            HistoryError::ReadOnly,
            HistoryError::Busy,
            HistoryError::DiskFull,
            HistoryError::NotFound,
        ] {
            assert_eq!(
                unavailable_line(error),
                format!("historique indisponible : {error}")
            );
        }
    }
}
