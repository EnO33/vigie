//! `appearance.toml`: the appearance choice, a file owned by Vigie (ADR-0016 §4).
//! Read with the shared guards, written atomically. `config.toml` is never touched.

use std::ffi::OsStr;
use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime};

use serde::Deserialize;
use vigie_app::appearance::{Accent, Appearance, BackdropStyle, Density, ThemeChoice};
use vigie_app::ports::{AppearanceStore, AppearanceStoreError};

use crate::guard::{self, ReadError};

/// Maximum file size: 4 KiB.
const MAX_BYTES: u64 = 4 * 1024;

/// Process-wide counter that makes temporary names unique.
static COUNTER: AtomicU64 = AtomicU64::new(0);

/// Attempts at a fresh temporary name before giving up.
const TEMP_ATTEMPTS: u32 = 16;

/// A temporary file older than this is a leftover of a crashed save.
const STALE_AFTER: Duration = Duration::from_mins(10);

/// Path of `appearance.toml`: same base as [`crate::config_path`], file `vigie/appearance.toml`.
#[must_use]
pub fn appearance_path(xdg: Option<&OsStr>, home: Option<&OsStr>) -> Option<PathBuf> {
    crate::vigie_file(xdg, home, "appearance.toml")
}

impl From<ReadError> for AppearanceStoreError {
    fn from(e: ReadError) -> Self {
        match e {
            ReadError::Unreadable => Self::Unreadable,
            ReadError::TooLarge => Self::TooLarge,
        }
    }
}

/// Stores the appearance in a TOML file.
#[derive(Debug)]
pub struct TomlAppearanceStore {
    path: Option<PathBuf>,
}

impl TomlAppearanceStore {
    /// File deduced from `XDG_CONFIG_HOME` and `HOME`.
    #[must_use]
    pub fn from_env() -> Self {
        let path = appearance_path(
            std::env::var_os("XDG_CONFIG_HOME").as_deref(),
            std::env::var_os("HOME").as_deref(),
        );
        Self { path }
    }

    /// File at a given path.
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
    theme: String,
    accent: String,
    backdrop: String,
    card: bool,
    #[serde(default)]
    compact: bool,
    #[serde(default = "default_density")]
    density: String,
}

fn default_density() -> String {
    Appearance::default().density.name().to_owned()
}

impl Document {
    fn into_appearance(self) -> Result<Appearance, AppearanceStoreError> {
        Ok(Appearance {
            theme: ThemeChoice::parse(&self.theme)?,
            accent: Accent::parse(&self.accent)?,
            backdrop: BackdropStyle::parse(&self.backdrop)?,
            card: self.card,
            compact: self.compact,
            density: Density::parse(&self.density)?,
        })
    }
}

fn render(a: Appearance) -> String {
    format!(
        "theme = \"{}\"\naccent = \"{}\"\nbackdrop = \"{}\"\ncard = {}\ncompact = {}\ndensity = \"{}\"\n",
        a.theme.name(),
        a.accent.name(),
        a.backdrop.name(),
        a.card,
        a.compact,
        a.density.name()
    )
}

impl AppearanceStore for TomlAppearanceStore {
    fn load(&self) -> Result<Option<Appearance>, AppearanceStoreError> {
        let Some(path) = &self.path else {
            return Ok(None);
        };
        let Some(bytes) = guard::read(path, MAX_BYTES)? else {
            return Ok(None);
        };
        // The `toml` error quotes the faulty line: never propagated.
        let doc: Document =
            toml::from_slice(&bytes).map_err(|_| AppearanceStoreError::Malformed)?;
        doc.into_appearance().map(Some)
    }

    fn save(&self, appearance: &Appearance) -> Result<(), AppearanceStoreError> {
        let path = self
            .path
            .as_deref()
            .ok_or(AppearanceStoreError::Unwritable)?;
        write_atomic(path, render(*appearance).as_bytes())
            .map_err(|_| AppearanceStoreError::Unwritable)
    }
}

/// Creates the temporary file next to `path`. The name is unique per attempt (pid and a process
/// counter); a leftover from a crashed save is skipped, never reused, so it cannot fail a save.
fn create_temp(dir: &Path, name: &OsStr, counter: &AtomicU64) -> io::Result<(File, PathBuf)> {
    let mut last = io::Error::from(io::ErrorKind::AlreadyExists);
    for _ in 0..TEMP_ATTEMPTS {
        let n = counter.fetch_add(1, Ordering::Relaxed);
        let mut tmp_name = name.to_os_string();
        tmp_name.push(format!(".{}.{n}.tmp", std::process::id()));
        let tmp = dir.join(tmp_name);
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&tmp)
        {
            Ok(file) => return Ok((file, tmp)),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => last = e,
            Err(e) => return Err(e),
        }
    }
    Err(last)
}

fn is_stale(age: Duration) -> bool {
    age > STALE_AFTER
}

/// Removes the `<name>.*.tmp` regular files in `dir` last modified more than [`STALE_AFTER`]
/// ago. Best effort: every error is ignored, the cleanup must never fail a save.
fn remove_stale_temps(dir: &Path, name: &OsStr) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut prefix = name.to_os_string();
    prefix.push(".");
    let prefix = prefix.as_encoded_bytes();
    for entry in entries.flatten() {
        let file_name = entry.file_name();
        let bytes = file_name.as_encoded_bytes();
        // Stripping the prefix first keeps `<name>.tmp` out: prefix and suffix would share the dot.
        let middle = bytes
            .strip_prefix(prefix)
            .and_then(|rest| rest.strip_suffix(b".tmp".as_slice()));
        if middle.is_none_or(<[u8]>::is_empty) {
            continue;
        }
        let stale = entry.metadata().is_ok_and(|m| {
            m.is_file()
                && m.modified()
                    .ok()
                    .and_then(|t| SystemTime::now().duration_since(t).ok())
                    .is_some_and(is_stale)
        });
        if stale {
            drop(fs::remove_file(entry.path()));
        }
    }
}

fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let dir = path
        .parent()
        .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
    // A bare relative path has an empty parent: `.` is the current directory.
    let dir = if dir.as_os_str().is_empty() {
        Path::new(".")
    } else {
        dir
    };
    let name = path
        .file_name()
        .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
    DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
    remove_stale_temps(dir, name);
    let (mut file, tmp) = create_temp(dir, name, &COUNTER)?;
    let result = (|| {
        file.write_all(bytes)?;
        file.sync_all()?;
        fs::rename(&tmp, path)?;
        File::open(dir)?.sync_all()
    })();
    if result.is_err() {
        // Best effort: after a successful rename the temporary name is already gone.
        drop(fs::remove_file(&tmp));
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    use vigie_app::appearance::Theme;

    struct Dir(PathBuf);

    impl Dir {
        fn new(tag: &str) -> Self {
            static N: AtomicU64 = AtomicU64::new(0);
            let p = std::env::temp_dir().join(format!(
                "vigie-adapter-config-unit-{}-{tag}-{}",
                std::process::id(),
                N.fetch_add(1, Ordering::Relaxed)
            ));
            // A killed run may have left a (read-only) directory behind.
            drop(fs::set_permissions(&p, fs::Permissions::from_mode(0o700)));
            drop(fs::remove_dir_all(&p));
            fs::create_dir_all(&p).expect("mkdir");
            Self(p)
        }
        fn file(&self) -> PathBuf {
            self.0.join("appearance.toml")
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            drop(fs::set_permissions(
                &self.0,
                fs::Permissions::from_mode(0o700),
            ));
            drop(fs::remove_dir_all(&self.0));
        }
    }

    const VALID: &str =
        "theme = \"dark\"\naccent = \"teal\"\nbackdrop = \"gradient\"\ncard = false\n";

    fn expected_valid() -> Appearance {
        Appearance {
            theme: ThemeChoice::Fixed(Theme::Dark),
            accent: Accent::Teal,
            backdrop: BackdropStyle::Gradient,
            card: false,
            ..Appearance::default()
        }
    }

    #[test]
    fn default_density_follows_the_appearance_default() {
        assert_eq!(default_density(), Appearance::default().density.name());
    }

    fn store_with(d: &Dir, bytes: &[u8]) -> TomlAppearanceStore {
        fs::write(d.file(), bytes).expect("write");
        TomlAppearanceStore::at(d.file())
    }

    #[test]
    fn path_rule_shares_the_config_base() {
        let os = OsStr::new;
        assert_eq!(
            appearance_path(Some(os("/x")), None),
            Some(PathBuf::from("/x/vigie/appearance.toml"))
        );
        assert_eq!(
            appearance_path(None, Some(os("/h"))),
            Some(PathBuf::from("/h/.config/vigie/appearance.toml"))
        );
        assert_eq!(appearance_path(Some(os("rel")), None), None);
    }

    #[test]
    fn no_file_or_no_path_is_none() {
        let d = Dir::new("none");
        assert_eq!(TomlAppearanceStore::at(d.file()).load(), Ok(None));
        assert_eq!(TomlAppearanceStore { path: None }.load(), Ok(None));
    }

    #[test]
    fn valid_file_loads() {
        let d = Dir::new("valid");
        let got = store_with(&d, VALID.as_bytes()).load();
        assert_eq!(got, Ok(Some(expected_valid())));
    }

    #[test]
    fn malformed_files_are_refused_and_left_untouched() {
        let cases: &[&[u8]] = &[
            b"theme = \"purple\"\naccent = \"teal\"\nbackdrop = \"tint\"\ncard = true\n",
            b"theme = \"dark\"\naccent = \"teal\"\nbackdrop = \"tint\"\n",
            b"theme = \"dark\"\naccent = \"teal\"\nbackdrop = \"tint\"\ncard = true\nx = 1\n",
            b"theme = \"dark\"\naccent = \"teal\"\nbackdrop = \"tint\"\ncard = \"yes\"\n",
            b"theme = \"dark\"\naccent = \"teal\"\nbackdrop = \"tint\"\ncard = 1\n",
            b"this is [ not toml",
            b"theme = \"\xff\xfe\"\n",
        ];
        for bytes in cases {
            let d = Dir::new("bad");
            let store = store_with(&d, bytes);
            assert_eq!(store.load(), Err(AppearanceStoreError::Malformed));
            assert_eq!(fs::read(d.file()).expect("read"), *bytes);
        }
    }

    #[test]
    fn old_file_loads_with_defaults_and_is_not_rewritten() {
        let d = Dir::new("old");
        let store = store_with(&d, VALID.as_bytes());
        let before = fs::metadata(d.file())
            .expect("stat")
            .modified()
            .expect("mtime");
        let got = store.load().expect("load").expect("some");
        assert!(!got.compact);
        assert_eq!(got.density, Density::Standard);
        assert_eq!(fs::read(d.file()).expect("read"), VALID.as_bytes());
        assert_eq!(
            fs::metadata(d.file())
                .expect("stat")
                .modified()
                .expect("mtime"),
            before
        );
    }

    #[test]
    fn save_writes_exactly_six_keys_and_new_fields_round_trip() {
        let d = Dir::new("six");
        let store = TomlAppearanceStore::at(d.file());
        let a = Appearance {
            compact: true,
            density: Density::Dense,
            ..Appearance::default()
        };
        assert_eq!(store.save(&a), Ok(()));
        let text = fs::read_to_string(d.file()).expect("read");
        assert_eq!(text.lines().count(), 6);
        assert!(text.contains("compact = true\ndensity = \"dense\"\n"));
        assert_eq!(store.load(), Ok(Some(a)));
    }

    #[test]
    fn one_new_key_alone_leaves_the_other_at_its_default() {
        let d = Dir::new("half");
        let only_compact = format!("{VALID}compact = true\n");
        let got = store_with(&d, only_compact.as_bytes())
            .load()
            .expect("l")
            .expect("s");
        assert!(got.compact);
        assert_eq!(got.density, Density::Standard);
        let only_density = format!("{VALID}density = \"dense\"\n");
        let got2 = store_with(&d, only_density.as_bytes())
            .load()
            .expect("l")
            .expect("s");
        assert!(!got2.compact);
        assert_eq!(got2.density, Density::Dense);
    }

    #[test]
    fn bad_new_keys_and_adversarial_inputs_are_malformed_and_untouched() {
        let bad = [
            "density = \"tiny\"\n",
            "density = 3\n",
            "compact = \"yes\"\n",
            "motion = true\n",
            "density = \"dense\"\ndensity = \"dense\"\n",
            "density = { a = 1 }\n",
            "[density]\na = 1\n",
        ];
        for extra in bad {
            let d = Dir::new("bad2");
            let bytes = format!("{VALID}{extra}").into_bytes();
            let store = store_with(&d, &bytes);
            assert_eq!(
                store.load(),
                Err(AppearanceStoreError::Malformed),
                "{extra}"
            );
            assert_eq!(fs::read(d.file()).expect("read"), bytes);
        }
        // CRLF and BOM never panic, never rewrite.
        for bytes in [
            VALID.replace('\n', "\r\n").into_bytes(),
            [b"\xef\xbb\xbf".as_slice(), VALID.as_bytes()].concat(),
        ] {
            let d = Dir::new("crlf");
            let store = store_with(&d, &bytes);
            assert_eq!(store.load(), Ok(Some(expected_valid())));
            assert_eq!(fs::read(d.file()).expect("read"), bytes);
        }
    }

    #[test]
    fn oversized_file_is_too_large() {
        let d = Dir::new("big");
        let store = store_with(&d, &vec![b' '; 5 * 1024]);
        assert_eq!(store.load(), Err(AppearanceStoreError::TooLarge));
    }

    #[test]
    fn directory_and_dev_zero_symlink_are_unreadable() {
        let d = Dir::new("kinds");
        fs::create_dir(d.file()).expect("mkdir");
        assert_eq!(
            TomlAppearanceStore::at(d.file()).load(),
            Err(AppearanceStoreError::Unreadable)
        );
        let z = Dir::new("zero");
        std::os::unix::fs::symlink("/dev/zero", z.file()).expect("symlink");
        assert_eq!(
            TomlAppearanceStore::at(z.file()).load(),
            Err(AppearanceStoreError::Unreadable)
        );
    }

    #[test]
    fn fifo_is_unreadable_without_blocking() {
        let d = Dir::new("fifo");
        rustix::fs::mknodat(
            rustix::fs::CWD,
            d.file(),
            rustix::fs::FileType::Fifo,
            rustix::fs::Mode::RUSR | rustix::fs::Mode::WUSR,
            0,
        )
        .expect("mkfifo");
        let path = d.file();
        let (tx, rx) = std::sync::mpsc::channel();
        // Detached on purpose: a blocked thread must not hang the run.
        std::thread::spawn(move || {
            tx.send(TomlAppearanceStore::at(path).load()).ok();
        });
        let got = rx.recv_timeout(Duration::from_secs(5));
        assert_eq!(
            got.expect("load blocked on a FIFO"),
            Err(AppearanceStoreError::Unreadable)
        );
    }

    #[test]
    fn save_creates_missing_directories_with_mode_0700_and_file_0600() {
        let d = Dir::new("mkdir");
        let path = d.0.join("vigie").join("appearance.toml");
        let store = TomlAppearanceStore::at(&path);
        let a = Appearance::default();
        assert_eq!(store.save(&a), Ok(()));
        let mode = |p: &Path| fs::metadata(p).expect("stat").permissions().mode() & 0o777;
        assert_eq!(mode(&d.0.join("vigie")), 0o700);
        assert_eq!(mode(&path), 0o600);
        assert_eq!(store.load(), Ok(Some(a)));
    }

    #[test]
    fn save_leaves_no_temporary_file() {
        let d = Dir::new("tmp");
        let store = TomlAppearanceStore::at(d.file());
        store.save(&Appearance::default()).expect("save");
        let names: Vec<_> = fs::read_dir(&d.0)
            .expect("ls")
            .map(|e| e.expect("entry").file_name())
            .collect();
        assert_eq!(names, vec![OsStr::new("appearance.toml")]);
    }

    #[test]
    fn file_at_the_limit_still_loads() {
        let d = Dir::new("limit");
        let mut bytes = VALID.as_bytes().to_vec();
        bytes.resize(4096, b'#');
        assert!(store_with(&d, &bytes).load().expect("load").is_some());
    }

    #[test]
    fn a_non_collision_error_is_not_retried() {
        let d = Dir::new("noretry");
        let counter = AtomicU64::new(0);
        let missing = d.0.join("absent");
        assert!(create_temp(&missing, OsStr::new("appearance.toml"), &counter).is_err());
        assert_eq!(counter.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn temporary_names_skip_files_left_by_a_crashed_save() {
        let d = Dir::new("stale");
        let pid = std::process::id();
        for n in 0..5 {
            fs::write(d.0.join(format!("appearance.toml.{pid}.{n}.tmp")), b"x").expect("stale");
        }
        let (_file, tmp) =
            create_temp(&d.0, OsStr::new("appearance.toml"), &AtomicU64::new(0)).expect("temp");
        assert_eq!(tmp, d.0.join(format!("appearance.toml.{pid}.5.tmp")));
        assert_eq!(
            fs::read(d.0.join(format!("appearance.toml.{pid}.0.tmp"))).expect("kept"),
            b"x"
        );
    }

    #[test]
    fn save_in_a_read_only_directory_is_unwritable_and_keeps_the_old_file() {
        let d = Dir::new("ro");
        let store = store_with(&d, VALID.as_bytes());
        fs::set_permissions(&d.0, fs::Permissions::from_mode(0o500)).expect("chmod");
        // root ignores directory permissions: the test would prove nothing.
        if OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(d.0.join("probe"))
            .is_ok()
        {
            return;
        }
        assert_eq!(
            store.save(&Appearance::default()),
            Err(AppearanceStoreError::Unwritable)
        );
        assert_eq!(fs::read(d.file()).expect("read"), VALID.as_bytes());
    }

    #[test]
    fn save_without_a_path_is_unwritable() {
        assert_eq!(
            TomlAppearanceStore { path: None }.save(&Appearance::default()),
            Err(AppearanceStoreError::Unwritable)
        );
    }

    #[test]
    fn load_never_sees_a_partial_file_during_saves() {
        let d = Dir::new("race");
        let a = Appearance::default();
        let b = Appearance { card: false, ..a };
        let store = std::sync::Arc::new(TomlAppearanceStore::at(d.file()));
        store.save(&a).expect("seed");
        let writer = {
            let store = std::sync::Arc::clone(&store);
            std::thread::spawn(move || {
                for i in 0..300 {
                    store.save(if i % 2 == 0 { &a } else { &b }).expect("save");
                }
            })
        };
        for _ in 0..300 {
            assert!(matches!(store.load(), Ok(Some(_))));
        }
        writer.join().expect("writer");
    }

    #[test]
    fn save_then_load_round_trips_every_value() {
        let d = Dir::new("rt");
        let store = TomlAppearanceStore::at(d.file());
        let check = |a: Appearance| {
            assert_eq!(store.save(&a), Ok(()));
            assert_eq!(store.load(), Ok(Some(a)));
        };
        for &theme in ThemeChoice::ALL {
            for &accent in Accent::ALL {
                for &backdrop in BackdropStyle::ALL {
                    for card in [true, false] {
                        check(Appearance {
                            theme,
                            accent,
                            backdrop,
                            card,
                            ..Appearance::default()
                        });
                    }
                }
            }
        }
        // Compact and density are independent of the other fields.
        for compact in [true, false] {
            for &density in Density::ALL {
                check(Appearance {
                    compact,
                    density,
                    ..Appearance::default()
                });
            }
        }
    }

    fn age(path: &Path, by: Duration) {
        let mtime = SystemTime::now().checked_sub(by).expect("mtime in range");
        File::options()
            .write(true)
            .open(path)
            .expect("open")
            .set_modified(mtime)
            .expect("set mtime");
    }

    fn names(d: &Dir) -> Vec<String> {
        let mut v: Vec<_> = fs::read_dir(&d.0)
            .expect("ls")
            .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
            .collect();
        v.sort();
        v
    }

    #[test]
    fn save_removes_old_temporary_files_and_keeps_the_rest() {
        let d = Dir::new("gc");
        let old = d.0.join("appearance.toml.1.0.tmp");
        let young = d.0.join("appearance.toml.1.1.tmp");
        let bak = d.0.join("appearance.toml.bak");
        let other = d.0.join("other.tmp");
        let bare = d.0.join("appearance.toml.tmp");
        for p in [&old, &young, &bak, &other, &bare] {
            fs::write(p, b"x").expect("write");
        }
        let hour = Duration::from_hours(1);
        for p in [&old, &bak, &other, &bare] {
            age(p, hour);
        }
        age(&young, Duration::from_mins(1));
        let store = TomlAppearanceStore::at(d.file());
        assert_eq!(store.save(&Appearance::default()), Ok(()));
        assert_eq!(
            names(&d),
            [
                "appearance.toml",
                "appearance.toml.1.1.tmp",
                "appearance.toml.bak",
                "appearance.toml.tmp",
                "other.tmp"
            ]
        );
    }

    #[test]
    fn staleness_boundary_is_exclusive() {
        assert!(!is_stale(STALE_AFTER));
        assert!(is_stale(STALE_AFTER + Duration::from_nanos(1)));
    }

    struct RestoreCwd(PathBuf);

    impl Drop for RestoreCwd {
        fn drop(&mut self) {
            drop(std::env::set_current_dir(&self.0));
        }
    }

    #[test]
    fn a_bare_relative_path_round_trips() {
        let d = Dir::new("rel");
        let _restore = RestoreCwd(std::env::current_dir().expect("cwd"));
        // Test-only: the current directory is process-wide, so this is the only test touching it.
        std::env::set_current_dir(&d.0).expect("chdir");
        let store = TomlAppearanceStore::at("appearance.toml");
        let a = Appearance {
            card: false,
            ..Appearance::default()
        };
        assert_eq!(store.save(&a), Ok(()));
        assert_eq!(store.load(), Ok(Some(a)));
    }

    #[test]
    fn a_failed_rename_leaves_no_temporary_file() {
        let d = Dir::new("rename");
        fs::create_dir(d.file()).expect("mkdir");
        fs::write(d.file().join("child"), b"x").expect("child");
        assert_eq!(
            TomlAppearanceStore::at(d.file()).save(&Appearance::default()),
            Err(AppearanceStoreError::Unwritable)
        );
        assert_eq!(names(&d), ["appearance.toml"]);
    }
}
