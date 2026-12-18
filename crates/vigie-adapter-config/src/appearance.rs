//! `appearance.toml`: the appearance choice, a file owned by Vigie (ADR-0016 §4).
//! Read with the shared guards, written atomically. `config.toml` is never touched.

use std::ffi::OsStr;
use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde::Deserialize;
use vigie_app::appearance::{Accent, Appearance, BackdropStyle, ThemeChoice};
use vigie_app::ports::{AppearanceStore, AppearanceStoreError};

use crate::guard::{self, ReadError};

/// Maximum file size: 4 KiB.
const MAX_BYTES: u64 = 4 * 1024;

/// Process-wide counter that makes temporary names unique.
static COUNTER: AtomicU64 = AtomicU64::new(0);

/// Attempts at a fresh temporary name before giving up.
const TEMP_ATTEMPTS: u32 = 16;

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
}

impl Document {
    fn into_appearance(self) -> Result<Appearance, AppearanceStoreError> {
        Ok(Appearance {
            theme: ThemeChoice::parse(&self.theme)?,
            accent: Accent::parse(&self.accent)?,
            backdrop: BackdropStyle::parse(&self.backdrop)?,
            card: self.card,
        })
    }
}

fn render(a: Appearance) -> String {
    format!(
        "theme = \"{}\"\naccent = \"{}\"\nbackdrop = \"{}\"\ncard = {}\n",
        a.theme.name(),
        a.accent.name(),
        a.backdrop.name(),
        a.card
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

fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let dir = path
        .parent()
        .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
    let name = path
        .file_name()
        .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
    DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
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
    use proptest::prelude::*;
    use std::os::unix::fs::PermissionsExt;
    use vigie_app::appearance::Theme;

    struct Dir(PathBuf);

    impl Dir {
        fn new(tag: &str) -> Self {
            static N: AtomicU64 = AtomicU64::new(0);
            let p = std::env::temp_dir().join(format!(
                "vigie-app-unit-{}-{tag}-{}",
                std::process::id(),
                N.fetch_add(1, Ordering::Relaxed)
            ));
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
        assert_eq!(
            got,
            Ok(Some(Appearance {
                theme: ThemeChoice::Fixed(Theme::Dark),
                accent: Accent::Teal,
                backdrop: BackdropStyle::Gradient,
                card: false,
            }))
        );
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
        let got = rx.recv_timeout(std::time::Duration::from_secs(5));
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
    fn file_just_under_the_limit_still_loads() {
        let d = Dir::new("limit");
        let mut bytes = VALID.as_bytes().to_vec();
        bytes.extend(b"#".repeat(usize::try_from(MAX_BYTES).expect("fits") - bytes.len()));
        assert_eq!(u64::try_from(bytes.len()).expect("fits"), MAX_BYTES);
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

    fn any_appearance() -> impl Strategy<Value = Appearance> {
        (
            0..ThemeChoice::ALL.len(),
            0..Accent::ALL.len(),
            0..BackdropStyle::ALL.len(),
            any::<bool>(),
        )
            .prop_map(|(t, a, b, card)| Appearance {
                theme: ThemeChoice::ALL
                    .get(t)
                    .copied()
                    .unwrap_or(ThemeChoice::System),
                accent: Accent::ALL.get(a).copied().unwrap_or(Accent::Blue),
                backdrop: BackdropStyle::ALL
                    .get(b)
                    .copied()
                    .unwrap_or(BackdropStyle::Tint),
                card,
            })
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(64))]
        #[test]
        fn save_then_load_round_trips(a in any_appearance()) {
            let d = Dir::new("rt");
            let store = TomlAppearanceStore::at(d.file());
            prop_assert_eq!(store.save(&a), Ok(()));
            prop_assert_eq!(store.load(), Ok(Some(a)));
        }
    }
}
