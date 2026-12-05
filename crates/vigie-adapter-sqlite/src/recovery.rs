//! `HistoryRecovery` for SQLite (ADR-0008 §11): set the damaged file aside by hard link, never
//! `std::fs::rename` (which silently replaces an existing target).

use std::ffi::OsString;
use std::fmt;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use vigie_app::ports::{HistoryRecovery, OldDatabase, Recovered, RecoveryError};
use vigie_domain::VisitTime;

use crate::SqliteHistory;

const MS_PER_DAY: u64 = 86_400_000;
/// SQLite side files that belong to a database.
const SIDE_SUFFIXES: [&str; 3] = ["-journal", "-wal", "-shm"];
const MAX_NAMES: u8 = 99;

/// Recovery of the history file at `path`.
pub struct SqliteRecovery {
    path: PathBuf,
}

impl SqliteRecovery {
    /// Recovery for the history file at `path`. Set-aside names always start with
    /// `history.sqlite`, whatever the real file is called.
    #[must_use]
    pub fn new(path: PathBuf) -> Self {
        Self { path }
    }
}

impl fmt::Debug for SqliteRecovery {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SqliteRecovery").finish_non_exhaustive()
    }
}

impl HistoryRecovery for SqliteRecovery {
    fn set_aside_and_open(&mut self, at: VisitTime) -> Result<Recovered, RecoveryError> {
        let old_database = set_aside(&self.path, at)?;
        reopen(&self.path, old_database)
    }
}

/// `history.sqlite.damaged-YYYY-MM-DD` for `n == 1`, with `.<n>` appended otherwise (UTC).
///
/// The name always starts with `history.sqlite`, whatever the real file is called.
#[must_use]
pub fn set_aside_name(at: VisitTime, n: u8) -> String {
    let (y, m, d) = civil_from_days(at.as_millis() / MS_PER_DAY);
    let base = format!("history.sqlite.damaged-{y:04}-{m:02}-{d:02}");
    if n <= 1 { base } else { format!("{base}.{n}") }
}

/// Days since 1970-01-01 to (year, month, day), proleptic Gregorian (Hinnant's algorithm, shifted
/// to an unsigned era origin of 0000-03-01). Subtractions are non-negative by construction.
fn civil_from_days(days: u64) -> (u64, u64, u64) {
    let z = days.saturating_add(719_468);
    let era = z / 146_097;
    let doe = z % 146_097;
    let yoe = doe
        .saturating_sub(doe / 1_460)
        .saturating_add(doe / 36_524)
        .saturating_sub(doe / 146_096)
        / 365;
    let doy = doe.saturating_sub(
        yoe.saturating_mul(365)
            .saturating_add(yoe / 4)
            .saturating_sub(yoe / 100),
    );
    let mp = doy.saturating_mul(5).saturating_add(2) / 153;
    let d = doy
        .saturating_sub(mp.saturating_mul(153).saturating_add(2) / 5)
        .saturating_add(1);
    let m = if mp < 10 {
        mp.saturating_add(3)
    } else {
        mp.saturating_sub(9)
    };
    let y = yoe
        .saturating_add(era.saturating_mul(400))
        .saturating_add(u64::from(m <= 2));
    (y, m, d)
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut s: OsString = path.as_os_str().to_owned();
    s.push(suffix);
    PathBuf::from(s)
}

/// Links the database and its side files under a free name, then removes the originals.
/// Any failure up to and including the database removal leaves the originals in place and
/// removes every link made here. `OldDatabase::SetAside` only if this call linked the database.
fn set_aside(path: &Path, at: VisitTime) -> Result<OldDatabase, RecoveryError> {
    set_aside_with(path, at, |p| fs::remove_file(p))
}

fn set_aside_with(
    path: &Path,
    at: VisitTime,
    remove: impl Fn(&Path) -> std::io::Result<()>,
) -> Result<OldDatabase, RecoveryError> {
    let dir = path.parent().ok_or(RecoveryError::SetAside)?;
    let mut created: Vec<PathBuf> = Vec::new();
    let (db_linked, linked) = match link_all(path, dir, at, &mut created) {
        Ok(linked) => linked,
        Err(e) => {
            unlink_all(&created);
            return Err(e);
        }
    };
    // Database first (ADR-0008 §11 step 4): a crash after this point leaves the journal under
    // its original name, never a live database sharing an inode with the set-aside copy.
    // A missing database (the user already moved it away) has nothing to remove.
    if db_linked && remove(path).is_err() {
        unlink_all(&created);
        return Err(RecoveryError::SetAside);
    }
    for suffix in linked {
        // The copy exists; a leftover original side file is harmless.
        drop(remove(&with_suffix(path, suffix)));
    }
    Ok(if db_linked {
        OldDatabase::SetAside
    } else {
        OldDatabase::Missing
    })
}

fn unlink_all(links: &[PathBuf]) {
    for link in links {
        drop(fs::remove_file(link));
    }
}

/// Whether `p` exists, symlinks (dangling included) counting as existing.
fn exists(p: &Path) -> Result<bool, RecoveryError> {
    match p.symlink_metadata() {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
        Err(_) => Err(RecoveryError::SetAside),
    }
}

/// Returns whether the database was linked, and the side-file suffixes that were linked.
fn link_all(
    path: &Path,
    dir: &Path,
    at: VisitTime,
    created: &mut Vec<PathBuf>,
) -> Result<(bool, Vec<&'static str>), RecoveryError> {
    let mut chosen = None;
    let mut db_linked = false;
    'names: for n in 1..=MAX_NAMES {
        let target = dir.join(set_aside_name(at, n));
        // A candidate is free only if none of its side-file names exists either (ADR-0008 §11).
        for suffix in SIDE_SUFFIXES {
            if exists(&with_suffix(&target, suffix))? {
                continue 'names;
            }
        }
        // `linkat` reports a missing source before an existing target, so check the name first.
        if exists(&target)? {
            continue;
        }
        match fs::hard_link(path, &target) {
            Ok(()) => {
                created.push(target.clone());
                chosen = Some(target);
                db_linked = true;
                break;
            }
            // No database to set aside (ADR-0008 §11 step 2): keep the name for side files only.
            Err(e) if e.kind() == ErrorKind::NotFound => {
                chosen = Some(target);
                break;
            }
            Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
            Err(_) => return Err(RecoveryError::SetAside),
        }
    }
    let chosen = chosen.ok_or(RecoveryError::NamesExhausted)?;
    let mut linked = Vec::new();
    for suffix in SIDE_SUFFIXES {
        let side = with_suffix(path, suffix);
        if !exists(&side)? {
            continue;
        }
        let target = with_suffix(&chosen, suffix);
        fs::hard_link(&side, &target).map_err(|_| RecoveryError::SetAside)?;
        created.push(target);
        linked.push(suffix);
    }
    Ok((db_linked, linked))
}

fn reopen(path: &Path, old_database: OldDatabase) -> Result<Recovered, RecoveryError> {
    let history = SqliteHistory::open(path).map_err(|reason| RecoveryError::Reopen {
        reason,
        old_database,
    })?;
    Ok(Recovered {
        history: Box::new(history),
        old_database,
    })
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
    use std::sync::atomic::{AtomicU32, Ordering};

    use vigie_app::ports::HistoryError;
    use vigie_domain::{HistoryUrl, WebUrl};

    use super::*;

    static COUNTER: AtomicU32 = AtomicU32::new(0);

    struct Tmp(PathBuf);
    impl Tmp {
        fn new() -> Self {
            let n = COUNTER.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!("vigie-rec-{}-{n}", std::process::id()));
            drop(fs::remove_dir_all(&dir));
            fs::create_dir(&dir).unwrap();
            Self(dir)
        }
        fn db(&self) -> PathBuf {
            self.0.join("history.sqlite")
        }
        fn listing(&self) -> BTreeSet<String> {
            fs::read_dir(&self.0)
                .unwrap()
                .map(|e| e.unwrap().file_name().into_string().unwrap())
                .collect()
        }
    }
    impl Drop for Tmp {
        fn drop(&mut self) {
            drop(fs::set_permissions(
                &self.0,
                fs::Permissions::from_mode(0o700),
            ));
            drop(fs::remove_dir_all(&self.0));
        }
    }

    const DAY: VisitTime = VisitTime::from_millis(1_796_428_800_000); // 2026-12-05T00:00Z
    const DAMAGED: &str = "history.sqlite.damaged-2026-12-05";

    fn name(ms: u64, n: u8) -> String {
        set_aside_name(VisitTime::from_millis(ms), n)
    }

    #[test]
    fn names() {
        assert_eq!(name(0, 1), "history.sqlite.damaged-1970-01-01");
        assert_eq!(
            name(951_782_400_000, 1),
            "history.sqlite.damaged-2000-02-29"
        );
        assert_eq!(name(DAY.as_millis(), 1), DAMAGED);
        assert_eq!(
            name(4_107_542_400_000, 1),
            "history.sqlite.damaged-2100-03-01"
        );
        assert_eq!(name(DAY.as_millis() + MS_PER_DAY - 1, 1), DAMAGED);
        assert_eq!(name(0, 2), "history.sqlite.damaged-1970-01-01.2");
        assert_eq!(name(0, 99), "history.sqlite.damaged-1970-01-01.99");
    }

    #[test]
    fn every_day_matches_a_day_counter() {
        let leap =
            |y: u64| (y.is_multiple_of(4) && !y.is_multiple_of(100)) || y.is_multiple_of(400);
        let (mut y, mut m, mut d) = (1970_u64, 1_u64, 1_u64);
        for days in 0..(430 * 366) {
            assert_eq!(civil_from_days(days), (y, m, d), "day {days}");
            let len = match m {
                2 if leap(y) => 29,
                2 => 28,
                4 | 6 | 9 | 11 => 30,
                _ => 31,
            };
            d += 1;
            if d > len {
                d = 1;
                m += 1;
            }
            if m > 12 {
                m = 1;
                y += 1;
            }
        }
    }

    #[test]
    fn sets_garbage_aside_and_opens_new() {
        let tmp = Tmp::new();
        fs::write(tmp.db(), b"garbage garbage garbage").unwrap();
        fs::set_permissions(tmp.db(), fs::Permissions::from_mode(0o640)).unwrap();
        let mut rec = SqliteRecovery::new(tmp.db());
        let Recovered {
            mut history,
            old_database,
        } = rec.set_aside_and_open(DAY).unwrap();
        assert_eq!(old_database, OldDatabase::SetAside);
        let aside = tmp.0.join(DAMAGED);
        assert_eq!(fs::read(&aside).unwrap(), b"garbage garbage garbage");
        assert_eq!(fs::metadata(&aside).unwrap().mode() & 0o777, 0o640);
        assert_eq!(fs::metadata(tmp.db()).unwrap().mode() & 0o777, 0o600);
        let url =
            HistoryUrl::from_web_url(&WebUrl::parse("https://example.com/").unwrap()).unwrap();
        history.record_visit(&url, DAY).unwrap();
    }

    #[test]
    fn taken_names_are_skipped_and_untouched() {
        let tmp = Tmp::new();
        fs::write(tmp.db(), b"new").unwrap();
        fs::write(tmp.0.join(DAMAGED), b"old1").unwrap();
        fs::write(tmp.0.join(format!("{DAMAGED}.2")), b"old2").unwrap();
        symlink("/nonexistent", tmp.0.join(format!("{DAMAGED}.3"))).unwrap();
        fs::write(tmp.0.join(format!("{DAMAGED}.4")), b"old4").unwrap();
        set_aside(&tmp.db(), DAY).unwrap();
        assert_eq!(
            fs::read(tmp.0.join(format!("{DAMAGED}.5"))).unwrap(),
            b"new"
        );
        assert_eq!(fs::read(tmp.0.join(DAMAGED)).unwrap(), b"old1");
        assert_eq!(
            fs::read(tmp.0.join(format!("{DAMAGED}.2"))).unwrap(),
            b"old2"
        );
        assert!(
            tmp.0
                .join(format!("{DAMAGED}.3"))
                .symlink_metadata()
                .unwrap()
                .is_symlink()
        );
        assert!(!tmp.db().exists());
    }

    #[test]
    fn names_exhausted_changes_nothing() {
        let tmp = Tmp::new();
        fs::write(tmp.db(), b"db").unwrap();
        for n in 1..=99 {
            fs::write(tmp.0.join(set_aside_name(DAY, n)), format!("f{n}")).unwrap();
        }
        let before = tmp.listing();
        let mut rec = SqliteRecovery::new(tmp.db());
        assert!(matches!(
            rec.set_aside_and_open(DAY),
            Err(RecoveryError::NamesExhausted)
        ));
        assert_eq!(tmp.listing(), before);
        assert_eq!(fs::read(tmp.db()).unwrap(), b"db");
        assert_eq!(
            fs::read(tmp.0.join(set_aside_name(DAY, 99))).unwrap(),
            b"f99"
        );
    }

    #[test]
    fn side_files_follow_the_database() {
        let tmp = Tmp::new();
        fs::write(tmp.db(), b"db").unwrap();
        fs::write(with_suffix(&tmp.db(), "-journal"), b"jr").unwrap();
        fs::write(with_suffix(&tmp.db(), "-wal"), b"wl").unwrap();
        set_aside(&tmp.db(), DAY).unwrap();
        assert_eq!(
            fs::read(tmp.0.join(format!("{DAMAGED}-journal"))).unwrap(),
            b"jr"
        );
        assert_eq!(
            fs::read(tmp.0.join(format!("{DAMAGED}-wal"))).unwrap(),
            b"wl"
        );
        assert_eq!(
            tmp.listing(),
            BTreeSet::from([
                DAMAGED.to_owned(),
                format!("{DAMAGED}-journal"),
                format!("{DAMAGED}-wal")
            ])
        );
    }

    #[test]
    fn failed_side_link_rolls_back() {
        let tmp = Tmp::new();
        fs::write(tmp.db(), b"db").unwrap();
        // A directory cannot be hard-linked, so linking the side file fails after the database.
        fs::create_dir(with_suffix(&tmp.db(), "-journal")).unwrap();
        let before = tmp.listing();
        assert_eq!(set_aside(&tmp.db(), DAY), Err(RecoveryError::SetAside));
        assert_eq!(tmp.listing(), before);
        assert_eq!(fs::read(tmp.db()).unwrap(), b"db");
    }

    #[test]
    fn leftover_side_file_moves_to_next_candidate() {
        let tmp = Tmp::new();
        fs::write(tmp.db(), b"db").unwrap();
        fs::write(with_suffix(&tmp.db(), "-journal"), b"jr").unwrap();
        let left = tmp.0.join(format!("{DAMAGED}-journal"));
        fs::write(&left, b"stale").unwrap();
        set_aside(&tmp.db(), DAY).unwrap();
        assert_eq!(fs::read(&left).unwrap(), b"stale");
        assert_eq!(fs::read(tmp.0.join(format!("{DAMAGED}.2"))).unwrap(), b"db");
        assert_eq!(
            fs::read(tmp.0.join(format!("{DAMAGED}.2-journal"))).unwrap(),
            b"jr"
        );
        assert!(!tmp.0.join(DAMAGED).exists());
    }

    #[test]
    fn leftover_side_file_without_source_side_file_is_avoided() {
        for suffix in SIDE_SUFFIXES {
            let tmp = Tmp::new();
            fs::write(tmp.db(), b"db").unwrap();
            let left = tmp.0.join(format!("{DAMAGED}{suffix}"));
            fs::write(&left, b"stale").unwrap();
            set_aside(&tmp.db(), DAY).unwrap();
            assert_eq!(fs::read(&left).unwrap(), b"stale");
            assert_eq!(fs::read(tmp.0.join(format!("{DAMAGED}.2"))).unwrap(), b"db");
            assert!(!tmp.0.join(DAMAGED).exists());
        }
    }

    #[test]
    fn side_names_exhaust_candidates_without_leftover_links() {
        let tmp = Tmp::new();
        fs::write(tmp.db(), b"db").unwrap();
        for n in 1..=99 {
            fs::write(tmp.0.join(format!("{}-shm", set_aside_name(DAY, n))), b"x").unwrap();
        }
        let before = tmp.listing();
        assert_eq!(
            set_aside(&tmp.db(), DAY),
            Err(RecoveryError::NamesExhausted)
        );
        assert_eq!(tmp.listing(), before);
    }

    #[test]
    fn gap_in_taken_names_is_filled() {
        let tmp = Tmp::new();
        fs::write(tmp.db(), b"new").unwrap();
        for n in [1, 2, 4] {
            fs::write(tmp.0.join(set_aside_name(DAY, n)), b"old").unwrap();
        }
        set_aside(&tmp.db(), DAY).unwrap();
        assert_eq!(
            fs::read(tmp.0.join(set_aside_name(DAY, 3))).unwrap(),
            b"new"
        );
    }

    #[test]
    fn database_is_removed_before_side_files() {
        let tmp = Tmp::new();
        fs::write(tmp.db(), b"db").unwrap();
        fs::write(with_suffix(&tmp.db(), "-journal"), b"jr").unwrap();
        let order = std::cell::RefCell::new(Vec::new());
        set_aside_with(&tmp.db(), DAY, |p| {
            order.borrow_mut().push(p.to_path_buf());
            fs::remove_file(p)
        })
        .unwrap();
        assert_eq!(
            *order.borrow(),
            vec![tmp.db(), with_suffix(&tmp.db(), "-journal")]
        );
    }

    #[test]
    fn failed_database_removal_rolls_back() {
        let tmp = Tmp::new();
        fs::write(tmp.db(), b"db").unwrap();
        fs::write(with_suffix(&tmp.db(), "-journal"), b"jr").unwrap();
        let before = tmp.listing();
        let result = set_aside_with(&tmp.db(), DAY, |_| {
            Err(std::io::Error::from(ErrorKind::PermissionDenied))
        });
        assert_eq!(result, Err(RecoveryError::SetAside));
        assert_eq!(tmp.listing(), before);
        assert_eq!(fs::read(tmp.db()).unwrap(), b"db");
        assert_eq!(fs::read(with_suffix(&tmp.db(), "-journal")).unwrap(), b"jr");
    }

    #[test]
    fn unreadable_side_file_stat_is_set_aside_error() {
        let tmp = Tmp::new();
        // `<name>-journal` exceeds NAME_MAX, so stat fails with something other than NotFound.
        let db = tmp.0.join("d".repeat(250));
        fs::write(&db, b"db").unwrap();
        let before = tmp.listing();
        assert_eq!(set_aside(&db, DAY), Err(RecoveryError::SetAside));
        assert_eq!(tmp.listing(), before);
    }

    /// Makes the directory read-only; `false` if the process ignores modes (root).
    fn lock(tmp: &Tmp) -> bool {
        fs::set_permissions(&tmp.0, fs::Permissions::from_mode(0o500)).unwrap();
        fs::write(tmp.0.join("probe"), b"").is_err()
    }

    #[test]
    fn read_only_directory_is_set_aside_error() {
        let tmp = Tmp::new();
        fs::write(tmp.db(), b"db").unwrap();
        if !lock(&tmp) {
            return;
        }
        assert_eq!(set_aside(&tmp.db(), DAY), Err(RecoveryError::SetAside));
        assert_eq!(tmp.listing(), BTreeSet::from(["history.sqlite".to_owned()]));
    }

    #[test]
    fn reopen_failure_keeps_set_aside_file() {
        let tmp = Tmp::new();
        fs::write(tmp.db(), b"db").unwrap();
        set_aside(&tmp.db(), DAY).unwrap();
        if !lock(&tmp) {
            return;
        }
        assert!(matches!(
            reopen(&tmp.db(), OldDatabase::SetAside),
            Err(RecoveryError::Reopen {
                reason: HistoryError::Unavailable,
                old_database: OldDatabase::SetAside
            })
        ));
        assert_eq!(fs::read(tmp.0.join(DAMAGED)).unwrap(), b"db");
    }

    #[test]
    fn missing_database_and_side_files_changes_nothing() {
        let tmp = Tmp::new();
        let mut rec = SqliteRecovery::new(tmp.db());
        let Recovered {
            mut history,
            old_database,
        } = rec.set_aside_and_open(DAY).unwrap();
        assert_eq!(old_database, OldDatabase::Missing);
        assert_eq!(tmp.listing(), BTreeSet::from(["history.sqlite".to_owned()]));
        assert_eq!(fs::metadata(tmp.db()).unwrap().mode() & 0o777, 0o600);
        let url =
            HistoryUrl::from_web_url(&WebUrl::parse("https://example.com/").unwrap()).unwrap();
        history.record_visit(&url, DAY).unwrap();
    }

    #[test]
    fn orphan_journal_is_preserved_without_database() {
        let tmp = Tmp::new();
        fs::write(with_suffix(&tmp.db(), "-journal"), b"jr").unwrap();
        let mut rec = SqliteRecovery::new(tmp.db());
        let Recovered {
            mut history,
            old_database,
        } = rec.set_aside_and_open(DAY).unwrap();
        assert_eq!(old_database, OldDatabase::Missing);
        assert_eq!(
            fs::read(tmp.0.join(format!("{DAMAGED}-journal"))).unwrap(),
            b"jr"
        );
        assert!(!tmp.0.join(DAMAGED).exists());
        assert!(!with_suffix(&tmp.db(), "-journal").exists());
        let url =
            HistoryUrl::from_web_url(&WebUrl::parse("https://example.com/").unwrap()).unwrap();
        history.record_visit(&url, DAY).unwrap();
    }

    #[test]
    fn orphan_journal_skips_taken_names() {
        for taken in [
            DAMAGED.to_owned(),
            format!("{DAMAGED}-journal"),
            format!("{DAMAGED}-wal"),
            format!("{DAMAGED}-shm"),
        ] {
            let tmp = Tmp::new();
            fs::write(with_suffix(&tmp.db(), "-journal"), b"jr").unwrap();
            fs::write(tmp.0.join(&taken), b"old").unwrap();
            set_aside(&tmp.db(), DAY).unwrap();
            assert_eq!(fs::read(tmp.0.join(&taken)).unwrap(), b"old");
            assert_eq!(
                fs::read(tmp.0.join(format!("{DAMAGED}.2-journal"))).unwrap(),
                b"jr"
            );
            assert!(!tmp.0.join(format!("{DAMAGED}.2")).exists());
        }
    }

    #[test]
    fn symlinked_database_is_set_aside_as_a_symlink() {
        let tmp = Tmp::new();
        let target = tmp.0.join("target");
        fs::write(&target, b"db").unwrap();
        fs::write(with_suffix(&target, "-journal"), b"jr").unwrap();
        symlink("target", tmp.db()).unwrap();
        let mut rec = SqliteRecovery::new(tmp.db());
        rec.set_aside_and_open(DAY).unwrap();
        let aside = tmp.0.join(DAMAGED);
        assert_eq!(fs::read_link(&aside).unwrap(), PathBuf::from("target"));
        assert_eq!(fs::read(&target).unwrap(), b"db");
        assert_eq!(fs::read(with_suffix(&target, "-journal")).unwrap(), b"jr");
        let meta = tmp.db().symlink_metadata().unwrap();
        assert!(meta.is_file());
        assert_eq!(meta.mode() & 0o777, 0o600);
    }

    #[test]
    fn dangling_symlink_database_is_set_aside_as_a_symlink() {
        let tmp = Tmp::new();
        symlink("/nonexistent", tmp.db()).unwrap();
        let mut rec = SqliteRecovery::new(tmp.db());
        rec.set_aside_and_open(DAY).unwrap();
        assert_eq!(
            fs::read_link(tmp.0.join(DAMAGED)).unwrap(),
            PathBuf::from("/nonexistent")
        );
        assert!(tmp.db().symlink_metadata().unwrap().is_file());
    }

    #[test]
    fn missing_database_in_unwritable_directory_reports_missing_on_reopen() {
        let tmp = Tmp::new();
        if !lock(&tmp) {
            return;
        }
        let mut rec = SqliteRecovery::new(tmp.db());
        assert!(matches!(
            rec.set_aside_and_open(DAY),
            Err(RecoveryError::Reopen {
                old_database: OldDatabase::Missing,
                ..
            })
        ));
    }

    #[test]
    fn debug_hides_path() {
        let shown = format!("{:?}", SqliteRecovery::new(PathBuf::from("/secret/x")));
        assert!(!shown.contains("secret"));
        assert!(shown.contains("SqliteRecovery"));
    }
}
