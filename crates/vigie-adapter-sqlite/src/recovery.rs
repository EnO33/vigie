//! `HistoryRecovery` for SQLite (ADR-0008 §11): set the damaged file aside by hard link, never
//! `std::fs::rename` (which silently replaces an existing target).

use std::ffi::OsString;
use std::fmt;
use std::fs;
use std::io::ErrorKind;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use vigie_app::ports::{HistoryRecovery, OldDatabase, Recovered, RecoveryError};
use vigie_domain::VisitTime;

use crate::SqliteHistory;

const MS_PER_DAY: u64 = 86_400_000;
/// The database (`""`) and its side files: the four names of one set-aside unit.
const NAME_SUFFIXES: [&str; 4] = ["", "-journal", "-wal", "-shm"];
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
/// With no database (or a fresh empty one) and no side file there is nothing to protect: no name
/// is searched and the result is `OldDatabase::Missing`. Otherwise any failure up to and including the database
/// removal leaves the originals in place and removes every link made here, unless `history.sqlite`
/// no longer is the linked inode: then every link is kept so the old history keeps a name.
/// `OldDatabase::SetAside` only if this call linked the database.
fn set_aside(path: &Path, at: VisitTime) -> Result<OldDatabase, RecoveryError> {
    set_aside_with(
        path,
        at,
        name_taken,
        reusable_empty_file,
        |from, to| fs::hard_link(from, to),
        |p| fs::remove_file(p),
    )
}

fn set_aside_with(
    path: &Path,
    at: VisitTime,
    taken: impl Fn(&Path) -> Result<bool, RecoveryError>,
    reusable_empty_file: impl Fn(&Path) -> Result<bool, RecoveryError>,
    link: impl Fn(&Path, &Path) -> std::io::Result<()>,
    remove: impl Fn(&Path) -> std::io::Result<()>,
) -> Result<OldDatabase, RecoveryError> {
    let dir = path.parent().ok_or(RecoveryError::SetAside)?;
    let mut present = Vec::new();
    for suffix in NAME_SUFFIXES {
        let name = with_suffix(path, suffix);
        // A fresh empty database holds no history (ADR-0008 §11 step 2, #425, #433): not set aside.
        if taken(&name)? && !(suffix.is_empty() && reusable_empty_file(&name)?) {
            present.push(suffix);
        }
    }
    if present.is_empty() {
        return Ok(OldDatabase::Missing);
    }
    let linked = link_all(path, dir, at, &present, taken, link)?;
    // Database first (ADR-0008 §11 step 4): a crash after this point leaves the journal under
    // its original name, never a live database sharing an inode with the set-aside copy.
    // NotFound counts as success: someone else freed the name, and the set-aside link is now the
    // only name of the old inode, so it must not be rolled back (VISION principle 4, #430).
    if linked.old_database == OldDatabase::SetAside
        && remove(path).is_err_and(|e| e.kind() != ErrorKind::NotFound)
    {
        rollback(path, &linked);
        return Err(RecoveryError::SetAside);
    }
    for suffix in linked.sides {
        // The copy exists; a leftover original side file is harmless.
        drop(remove(&with_suffix(path, suffix)));
    }
    Ok(linked.old_database)
}

/// Removes this candidate's links, unless that would remove the last name of the old database:
/// if `path` no longer names the inode of the database link (removed, replaced or unreadable),
/// every link is kept (ADR-0008 §11 rollback guard, #444). Returns whether the links were removed.
fn rollback(path: &Path, linked: &Linked) -> bool {
    if linked.old_database == OldDatabase::SetAside
        && !linked.created.first().is_some_and(|l| same_inode(path, l))
    {
        return false;
    }
    unlink_all(&linked.created);
    true
}

/// Whether both names exist (not followed if symlinks) and share `(dev, ino)`; `false` on any
/// stat error.
fn same_inode(a: &Path, b: &Path) -> bool {
    match (a.symlink_metadata(), b.symlink_metadata()) {
        (Ok(a), Ok(b)) => a.dev() == b.dev() && a.ino() == b.ino(),
        _ => false,
    }
}

fn unlink_all(links: &[PathBuf]) {
    for link in links {
        drop(fs::remove_file(link));
    }
}

/// Whether `p` is taken, symlinks (dangling included) counting as taken: unlike `Path::exists`,
/// this does not follow them. A stat error other than `NotFound` aborts: the name may be free or
/// not, and Vigie cannot tell.
fn name_taken(p: &Path) -> Result<bool, RecoveryError> {
    match p.symlink_metadata() {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
        Err(_) => Err(RecoveryError::SetAside),
    }
}

/// Whether `p` is a fresh empty database that can be reused in place: a regular file (a symlink
/// is not, H17) of length 0, with a single name (`nlink == 1`, so the new history is never
/// visible under a second name) and mode exactly 0600, what `SqliteHistory::open` creates (so
/// no broad or read-only file is reused, and there is no chmod on user data). Anything else is
/// set aside like a non-empty database (#433). A stat error other than `NotFound` aborts, as in
/// `name_taken`.
fn reusable_empty_file(p: &Path) -> Result<bool, RecoveryError> {
    match p.symlink_metadata() {
        Ok(m) => {
            Ok(m.is_file() && m.len() == 0 && m.nlink() == 1 && m.mode() & 0o777 == crate::DB_MODE)
        }
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
        Err(_) => Err(RecoveryError::SetAside),
    }
}

/// What `link_all` linked, and what it created (to roll back if removing the database fails).
struct Linked {
    old_database: OldDatabase,
    /// Side suffixes actually linked: only these originals may be removed.
    sides: Vec<&'static str>,
    created: Vec<PathBuf>,
}

/// Links the `present` names (`""` is the database) under the first free candidate. A candidate
/// is free only if none of its four names exists (ADR-0008 §11 step 2). A name that appears
/// after that check makes this candidate's links be removed and the next one tried.
/// Best effort: on error the links made here are removed (removal errors are ignored), except
/// when `path` no longer names the old database: see `rollback`.
fn link_all(
    path: &Path,
    dir: &Path,
    at: VisitTime,
    present: &[&'static str],
    taken: impl Fn(&Path) -> Result<bool, RecoveryError>,
    link: impl Fn(&Path, &Path) -> std::io::Result<()>,
) -> Result<Linked, RecoveryError> {
    'names: for n in 1..=MAX_NAMES {
        let target = dir.join(set_aside_name(at, n));
        for suffix in NAME_SUFFIXES {
            if taken(&with_suffix(&target, suffix))? {
                continue 'names;
            }
        }
        let mut linked = Linked {
            old_database: OldDatabase::Missing,
            sides: Vec::new(),
            created: Vec::new(),
        };
        for &suffix in present {
            let to = with_suffix(&target, suffix);
            match link(&with_suffix(path, suffix), &to) {
                Ok(()) => {
                    linked.created.push(to);
                    if suffix.is_empty() {
                        linked.old_database = OldDatabase::SetAside;
                    } else {
                        linked.sides.push(suffix);
                    }
                }
                // The file vanished since the check: nothing left to set aside for it.
                Err(e) if e.kind() == ErrorKind::NotFound => {}
                Err(e) => {
                    // Guard kept the links: stop here, do not try another name.
                    if rollback(path, &linked) && e.kind() == ErrorKind::AlreadyExists {
                        continue 'names;
                    }
                    return Err(RecoveryError::SetAside);
                }
            }
        }
        return Ok(linked);
    }
    Err(RecoveryError::NamesExhausted)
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

    /// SQLite side files that belong to a database.
    fn side_suffixes() -> impl Iterator<Item = &'static str> {
        NAME_SUFFIXES.into_iter().filter(|s| !s.is_empty())
    }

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

    fn record_a_visit(history: &mut dyn vigie_app::ports::History) {
        let url =
            HistoryUrl::from_web_url(&WebUrl::parse("https://example.com/").unwrap()).unwrap();
        history.record_visit(&url, DAY).unwrap();
    }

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
        record_a_visit(&mut *history);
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
        for n in 1..=MAX_NAMES {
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
        for suffix in side_suffixes() {
            let tmp = Tmp::new();
            fs::write(tmp.db(), b"db").unwrap();
            let left = tmp.0.join(format!("{DAMAGED}{suffix}"));
            fs::write(&left, b"stale").unwrap();
            set_aside(&tmp.db(), DAY).unwrap();
            assert_eq!(fs::read(&left).unwrap(), b"stale");
            assert_eq!(
                tmp.listing(),
                BTreeSet::from([format!("{DAMAGED}{suffix}"), format!("{DAMAGED}.2"),])
            );
            assert_eq!(fs::read(tmp.0.join(format!("{DAMAGED}.2"))).unwrap(), b"db");
        }
    }

    #[test]
    fn side_names_exhaust_candidates_without_leftover_links() {
        let tmp = Tmp::new();
        fs::write(tmp.db(), b"db").unwrap();
        for n in 1..=MAX_NAMES {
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
        set_aside_with(
            &tmp.db(),
            DAY,
            name_taken,
            reusable_empty_file,
            |f, t| fs::hard_link(f, t),
            |p| {
                order.borrow_mut().push(p.to_path_buf());
                fs::remove_file(p)
            },
        )
        .unwrap();
        assert_eq!(
            *order.borrow(),
            vec![tmp.db(), with_suffix(&tmp.db(), "-journal")]
        );
    }

    #[test]
    fn database_already_gone_at_removal_keeps_the_set_aside_copy() {
        let tmp = Tmp::new();
        let db = tmp.db();
        fs::write(&db, b"db").unwrap();
        fs::write(with_suffix(&db, "-journal"), b"jr").unwrap();
        let result = set_aside_with(
            &db,
            DAY,
            name_taken,
            reusable_empty_file,
            |f, t| fs::hard_link(f, t),
            |p| {
                if p == db.as_path() {
                    Err(std::io::Error::from(ErrorKind::NotFound))
                } else {
                    fs::remove_file(p)
                }
            },
        );
        assert_eq!(result, Ok(OldDatabase::SetAside));
        let aside = tmp.0.join(set_aside_name(DAY, 1));
        assert_eq!(fs::read(&aside).unwrap(), b"db");
        assert_eq!(fs::read(with_suffix(&aside, "-journal")).unwrap(), b"jr");
        assert!(!with_suffix(&db, "-journal").exists());
    }

    /// How someone else takes `history.sqlite` away from under the recovery.
    enum Steal {
        Remove,
        RenameOver,
    }

    /// Links normally; right after the database link, `steal` takes `history.sqlite` away, then
    /// the `-journal` link fails with `kind`.
    fn run_stolen(steal: &Steal, kind: ErrorKind) -> (Tmp, Result<OldDatabase, RecoveryError>) {
        let tmp = Tmp::new();
        let db = tmp.db();
        fs::write(&db, b"db").unwrap();
        fs::write(with_suffix(&db, "-journal"), b"jr").unwrap();
        let other = tmp.0.join("other");
        fs::write(&other, b"other").unwrap();
        let link = |from: &Path, to: &Path| {
            if to.to_string_lossy().ends_with("-journal") {
                return Err(std::io::Error::from(kind));
            }
            fs::hard_link(from, to)?;
            match steal {
                Steal::Remove => fs::remove_file(&db),
                Steal::RenameOver => fs::rename(&other, &db),
            }
        };
        let result = set_aside_with(&db, DAY, name_taken, reusable_empty_file, link, |p| {
            fs::remove_file(p)
        });
        (tmp, result)
    }

    #[test]
    fn side_link_failure_after_the_database_vanished_keeps_the_last_name() {
        for steal in [Steal::Remove, Steal::RenameOver] {
            for kind in [ErrorKind::AlreadyExists, ErrorKind::PermissionDenied] {
                let (tmp, result) = run_stolen(&steal, kind);
                assert_eq!(result, Err(RecoveryError::SetAside));
                assert_eq!(fs::read(tmp.0.join(DAMAGED)).unwrap(), b"db");
                assert_eq!(fs::read(with_suffix(&tmp.db(), "-journal")).unwrap(), b"jr");
                assert!(!tmp.0.join(format!("{DAMAGED}.2")).exists());
            }
        }
    }

    #[test]
    fn failed_database_removal_after_it_vanished_keeps_the_last_name() {
        let tmp = Tmp::new();
        let db = tmp.db();
        fs::write(&db, b"db").unwrap();
        let result = set_aside_with(
            &db,
            DAY,
            name_taken,
            reusable_empty_file,
            |f, t| fs::hard_link(f, t),
            |p| {
                fs::remove_file(p)?;
                Err(std::io::Error::from(ErrorKind::PermissionDenied))
            },
        );
        assert_eq!(result, Err(RecoveryError::SetAside));
        assert_eq!(fs::read(tmp.0.join(DAMAGED)).unwrap(), b"db");
    }

    #[test]
    fn side_link_already_exists_with_the_database_in_place_tries_the_next_name() {
        let tmp = Tmp::new();
        let db = tmp.db();
        fs::write(&db, b"db").unwrap();
        fs::write(with_suffix(&db, "-journal"), b"jr").unwrap();
        let first = std::cell::Cell::new(true);
        let link = |from: &Path, to: &Path| {
            if to.to_string_lossy().ends_with("-journal") && first.replace(false) {
                return Err(std::io::Error::from(ErrorKind::AlreadyExists));
            }
            fs::hard_link(from, to)
        };
        let result = set_aside_with(&db, DAY, name_taken, reusable_empty_file, link, |p| {
            fs::remove_file(p)
        });
        assert_eq!(result, Ok(OldDatabase::SetAside));
        assert_eq!(fs::read(tmp.0.join(format!("{DAMAGED}.2"))).unwrap(), b"db");
        assert!(!tmp.0.join(DAMAGED).exists());
    }

    #[test]
    fn failed_database_removal_rolls_back() {
        let tmp = Tmp::new();
        fs::write(tmp.db(), b"db").unwrap();
        fs::write(with_suffix(&tmp.db(), "-journal"), b"jr").unwrap();
        let before = tmp.listing();
        let result = set_aside_with(
            &tmp.db(),
            DAY,
            name_taken,
            reusable_empty_file,
            |f, t| fs::hard_link(f, t),
            |_| Err(std::io::Error::from(ErrorKind::PermissionDenied)),
        );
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
        record_a_visit(&mut *history);
    }

    #[test]
    fn orphan_side_file_is_preserved_without_database() {
        for suffix in side_suffixes() {
            let tmp = Tmp::new();
            fs::write(with_suffix(&tmp.db(), suffix), b"orphan").unwrap();
            let mut rec = SqliteRecovery::new(tmp.db());
            let Recovered {
                mut history,
                old_database,
            } = rec.set_aside_and_open(DAY).unwrap();
            assert_eq!(old_database, OldDatabase::Missing);
            assert_eq!(
                fs::read(tmp.0.join(format!("{DAMAGED}{suffix}"))).unwrap(),
                b"orphan"
            );
            assert!(!tmp.0.join(DAMAGED).exists());
            assert!(!with_suffix(&tmp.db(), suffix).exists());
            record_a_visit(&mut *history);
        }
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

    #[test]
    fn side_name_appearing_after_the_check_moves_to_next_candidate() {
        let tmp = Tmp::new();
        fs::write(tmp.db(), b"db").unwrap();
        fs::write(with_suffix(&tmp.db(), "-journal"), b"jr").unwrap();
        fs::write(with_suffix(&tmp.db(), "-wal"), b"wl").unwrap();
        let racer = tmp.0.join(format!("{DAMAGED}-wal"));
        // The name appears between the freeness check and the side link.
        let link = |from: &Path, to: &Path| {
            if to == racer {
                fs::write(&racer, b"racer")?;
            }
            fs::hard_link(from, to)
        };
        set_aside_with(&tmp.db(), DAY, name_taken, reusable_empty_file, link, |p| {
            fs::remove_file(p)
        })
        .unwrap();
        assert_eq!(fs::read(&racer).unwrap(), b"racer");
        assert_eq!(fs::read(tmp.0.join(format!("{DAMAGED}.2"))).unwrap(), b"db");
        assert_eq!(
            fs::read(tmp.0.join(format!("{DAMAGED}.2-wal"))).unwrap(),
            b"wl"
        );
        assert_eq!(
            tmp.listing(),
            BTreeSet::from([
                format!("{DAMAGED}-wal"),
                format!("{DAMAGED}.2"),
                format!("{DAMAGED}.2-journal"),
                format!("{DAMAGED}.2-wal"),
            ])
        );
    }

    #[test]
    fn failed_side_link_keeps_real_source_files() {
        let tmp = Tmp::new();
        fs::write(tmp.db(), b"db").unwrap();
        fs::write(with_suffix(&tmp.db(), "-journal"), b"jr").unwrap();
        fs::write(with_suffix(&tmp.db(), "-wal"), b"wl").unwrap();
        let before = tmp.listing();
        let link = |from: &Path, to: &Path| {
            if to.to_string_lossy().ends_with("-wal") {
                return Err(std::io::Error::from(ErrorKind::PermissionDenied));
            }
            fs::hard_link(from, to)
        };
        let result = set_aside_with(&tmp.db(), DAY, name_taken, reusable_empty_file, link, |p| {
            fs::remove_file(p)
        });
        assert_eq!(result, Err(RecoveryError::SetAside));
        assert_eq!(tmp.listing(), before);
        assert_eq!(fs::read(tmp.db()).unwrap(), b"db");
        assert_eq!(fs::read(with_suffix(&tmp.db(), "-journal")).unwrap(), b"jr");
        assert_eq!(fs::read(with_suffix(&tmp.db(), "-wal")).unwrap(), b"wl");
    }

    #[test]
    fn symlink_at_a_side_name_makes_the_candidate_taken() {
        for suffix in side_suffixes() {
            for dest in ["/nonexistent", "target"] {
                let tmp = Tmp::new();
                fs::write(tmp.0.join("target"), b"t").unwrap();
                fs::write(tmp.db(), b"db").unwrap();
                let taken = tmp.0.join(format!("{DAMAGED}{suffix}"));
                symlink(dest, &taken).unwrap();
                set_aside(&tmp.db(), DAY).unwrap();
                assert_eq!(fs::read_link(&taken).unwrap(), PathBuf::from(dest));
                assert_eq!(fs::read(tmp.0.join(format!("{DAMAGED}.2"))).unwrap(), b"db");
            }
        }
    }

    #[test]
    fn set_aside_files_are_the_original_inodes() {
        let tmp = Tmp::new();
        fs::write(tmp.db(), b"db").unwrap();
        for suffix in side_suffixes() {
            fs::write(with_suffix(&tmp.db(), suffix), b"s").unwrap();
        }
        let inodes: Vec<u64> = NAME_SUFFIXES
            .iter()
            .map(|s| fs::metadata(with_suffix(&tmp.db(), s)).unwrap().ino())
            .collect();
        set_aside(&tmp.db(), DAY).unwrap();
        for (suffix, ino) in NAME_SUFFIXES.into_iter().zip(inodes) {
            let aside = tmp.0.join(format!("{DAMAGED}{suffix}"));
            assert_eq!(fs::metadata(aside).unwrap().ino(), ino, "{suffix:?}");
        }
    }

    #[test]
    fn nothing_to_set_aside_needs_no_free_name() {
        let tmp = Tmp::new();
        for n in 1..=MAX_NAMES {
            fs::write(tmp.0.join(set_aside_name(DAY, n)), format!("f{n}")).unwrap();
        }
        let before = tmp.listing();
        let mut rec = SqliteRecovery::new(tmp.db());
        let Recovered {
            mut history,
            old_database,
        } = rec.set_aside_and_open(DAY).unwrap();
        assert_eq!(old_database, OldDatabase::Missing);
        assert_eq!(fs::metadata(tmp.db()).unwrap().mode() & 0o777, 0o600);
        let mut expected = before;
        expected.insert("history.sqlite".to_owned());
        assert_eq!(tmp.listing(), expected);
        assert_eq!(fs::read(tmp.0.join(DAMAGED)).unwrap(), b"f1");
        record_a_visit(&mut *history);
    }

    #[test]
    fn candidate_stat_error_is_set_aside_error() {
        let tmp = Tmp::new();
        fs::write(tmp.db(), b"db").unwrap();
        let before = tmp.listing();
        // Sources stat fine; only a candidate name fails to stat.
        let taken = |p: &Path| {
            if p.to_string_lossy().contains(".damaged-") {
                return Err(RecoveryError::SetAside);
            }
            name_taken(p)
        };
        let result = set_aside_with(
            &tmp.db(),
            DAY,
            taken,
            reusable_empty_file,
            |f, t| fs::hard_link(f, t),
            |p| fs::remove_file(p),
        );
        assert_eq!(result, Err(RecoveryError::SetAside));
        assert_eq!(tmp.listing(), before);
    }

    #[test]
    fn database_vanishing_before_link_sets_side_files_aside() {
        let tmp = Tmp::new();
        fs::write(tmp.db(), b"db").unwrap();
        fs::write(with_suffix(&tmp.db(), "-journal"), b"jr").unwrap();
        let db = tmp.db();
        let link = |from: &Path, to: &Path| {
            if from == db {
                fs::remove_file(from)?;
            }
            fs::hard_link(from, to)
        };
        let result = set_aside_with(&tmp.db(), DAY, name_taken, reusable_empty_file, link, |p| {
            fs::remove_file(p)
        });
        assert_eq!(result, Ok(OldDatabase::Missing));
        assert_eq!(
            tmp.listing(),
            BTreeSet::from([format!("{DAMAGED}-journal")])
        );
    }

    #[test]
    fn side_file_vanishing_before_link_is_skipped() {
        let tmp = Tmp::new();
        fs::write(tmp.db(), b"db").unwrap();
        fs::write(with_suffix(&tmp.db(), "-wal"), b"wl").unwrap();
        let wal = with_suffix(&tmp.db(), "-wal");
        let link = |from: &Path, to: &Path| {
            if from == wal {
                fs::remove_file(from)?;
            }
            fs::hard_link(from, to)
        };
        let result = set_aside_with(&tmp.db(), DAY, name_taken, reusable_empty_file, link, |p| {
            fs::remove_file(p)
        });
        assert_eq!(result, Ok(OldDatabase::SetAside));
        assert_eq!(tmp.listing(), BTreeSet::from([DAMAGED.to_owned()]));
    }

    #[test]
    fn side_file_recreated_after_a_failed_link_survives() {
        let tmp = Tmp::new();
        fs::write(tmp.db(), b"db").unwrap();
        let wal = with_suffix(&tmp.db(), "-wal");
        fs::write(&wal, b"old").unwrap();
        let link = |from: &Path, to: &Path| {
            if from == wal {
                fs::remove_file(from)?;
                let err = fs::hard_link(from, to);
                fs::write(from, b"new")?;
                return err;
            }
            fs::hard_link(from, to)
        };
        let result = set_aside_with(&tmp.db(), DAY, name_taken, reusable_empty_file, link, |p| {
            fs::remove_file(p)
        });
        assert_eq!(result, Ok(OldDatabase::SetAside));
        assert_eq!(fs::read(&wal).unwrap(), b"new");
    }

    /// A zero-length database as a failed first open leaves it: mode 0600, one name.
    fn fresh_empty(tmp: &Tmp) {
        fs::write(tmp.db(), b"").unwrap();
        fs::set_permissions(tmp.db(), fs::Permissions::from_mode(0o600)).unwrap();
    }

    fn no_damaged_name(tmp: &Tmp) -> bool {
        tmp.listing().iter().all(|n| !n.contains(".damaged-"))
    }

    #[test]
    fn zero_length_database_is_not_set_aside() {
        let tmp = Tmp::new();
        fresh_empty(&tmp);
        let mut rec = SqliteRecovery::new(tmp.db());
        let Recovered {
            mut history,
            old_database,
        } = rec.set_aside_and_open(DAY).unwrap();
        assert_eq!(old_database, OldDatabase::Missing);
        assert!(no_damaged_name(&tmp));
        record_a_visit(&mut *history);
        let query = vigie_domain::HistoryQuery::new("example").unwrap();
        assert_eq!(history.search(&query, 10).unwrap().len(), 1);
    }

    #[test]
    fn reusable_empty_file_is_true_only_for_a_fresh_empty_regular_file() {
        let tmp = Tmp::new();
        fresh_empty(&tmp);
        assert_eq!(reusable_empty_file(&tmp.db()), Ok(true));
        fs::write(tmp.db(), b"x").unwrap();
        assert_eq!(reusable_empty_file(&tmp.db()), Ok(false));
    }

    #[test]
    fn reusable_empty_file_is_false_for_each_broken_condition() {
        let tmp = Tmp::new();
        for mode in [0o644, 0o444, 0o640, 0o700] {
            drop(fs::remove_file(tmp.db()));
            fresh_empty(&tmp);
            fs::set_permissions(tmp.db(), fs::Permissions::from_mode(mode)).unwrap();
            assert_eq!(reusable_empty_file(&tmp.db()), Ok(false), "mode {mode:o}");
        }
        drop(fs::remove_file(tmp.db()));
        fresh_empty(&tmp);
        fs::hard_link(tmp.db(), tmp.0.join("other")).unwrap();
        assert_eq!(reusable_empty_file(&tmp.db()), Ok(false));
    }

    #[test]
    fn reusable_empty_file_is_false_for_a_symlink_to_a_fresh_file() {
        let tmp = Tmp::new();
        let target = tmp.0.join("target");
        fs::write(&target, b"").unwrap();
        fs::set_permissions(&target, fs::Permissions::from_mode(0o600)).unwrap();
        symlink("target", tmp.db()).unwrap();
        assert_eq!(reusable_empty_file(&tmp.db()), Ok(false));
    }

    #[test]
    fn empty_database_with_broad_mode_is_set_aside() {
        for mode in [0o644, 0o444] {
            let tmp = Tmp::new();
            fresh_empty(&tmp);
            fs::set_permissions(tmp.db(), fs::Permissions::from_mode(mode)).unwrap();
            let ino = fs::metadata(tmp.db()).unwrap().ino();
            let mut rec = SqliteRecovery::new(tmp.db());
            let recovered = rec.set_aside_and_open(DAY).unwrap();
            assert_eq!(recovered.old_database, OldDatabase::SetAside);
            drop(recovered);
            let aside = fs::metadata(tmp.0.join(DAMAGED)).unwrap();
            assert_eq!(aside.ino(), ino);
            assert_eq!(aside.mode() & 0o777, mode);
            let new = fs::metadata(tmp.db()).unwrap();
            assert_ne!(new.ino(), ino);
            assert_eq!(new.mode() & 0o777, 0o600);
        }
    }

    #[test]
    fn empty_database_with_a_second_name_is_set_aside() {
        let tmp = Tmp::new();
        fresh_empty(&tmp);
        let other = tmp.0.join("other");
        fs::hard_link(tmp.db(), &other).unwrap();
        let ino = fs::metadata(tmp.db()).unwrap().ino();
        let mut rec = SqliteRecovery::new(tmp.db());
        let recovered = rec.set_aside_and_open(DAY).unwrap();
        assert_eq!(recovered.old_database, OldDatabase::SetAside);
        drop(recovered);
        assert_eq!(fs::metadata(tmp.0.join(DAMAGED)).unwrap().ino(), ino);
        assert_eq!(fs::metadata(&other).unwrap().ino(), ino);
        assert_ne!(fs::metadata(tmp.db()).unwrap().ino(), ino);
    }

    #[test]
    fn reusable_empty_file_missing_path_is_false() {
        let tmp = Tmp::new();
        assert_eq!(reusable_empty_file(&tmp.db()), Ok(false));
    }

    #[test]
    fn reusable_empty_file_stat_error_is_set_aside_error() {
        let tmp = Tmp::new();
        fs::write(tmp.db(), b"").unwrap();
        // A path below a regular file gives ENOTDIR, not NotFound.
        assert_eq!(
            reusable_empty_file(&tmp.db().join("x")),
            Err(RecoveryError::SetAside)
        );
    }

    #[test]
    fn zero_length_database_still_sets_side_files_aside() {
        let tmp = Tmp::new();
        fresh_empty(&tmp);
        let sides: Vec<_> = side_suffixes().collect();
        for suffix in &sides {
            fs::write(with_suffix(&tmp.db(), suffix), suffix.as_bytes()).unwrap();
        }
        let result = set_aside(&tmp.db(), DAY);
        assert_eq!(result, Ok(OldDatabase::Missing));
        assert!(!tmp.0.join(DAMAGED).exists());
        let meta = fs::metadata(tmp.db()).unwrap();
        assert_eq!(meta.len(), 0);
        assert_eq!(meta.permissions().mode() & 0o777, 0o600);
        for suffix in &sides {
            assert!(!with_suffix(&tmp.db(), suffix).exists());
        }
        for suffix in sides {
            let aside = with_suffix(&tmp.0.join(DAMAGED), suffix);
            assert_eq!(fs::read(aside).unwrap(), suffix.as_bytes());
        }
    }

    #[test]
    fn zero_length_database_with_journal_links_only_the_journal() {
        let tmp = Tmp::new();
        fresh_empty(&tmp);
        let journal = with_suffix(&tmp.db(), "-journal");
        fs::write(&journal, b"jr").unwrap();
        let ino = fs::metadata(&journal).unwrap().ino();
        let mut rec = SqliteRecovery::new(tmp.db());
        let recovered = rec.set_aside_and_open(DAY).unwrap();
        assert_eq!(recovered.old_database, OldDatabase::Missing);
        let aside = tmp.0.join(format!("{DAMAGED}-journal"));
        assert_eq!(fs::read(&aside).unwrap(), b"jr");
        assert_eq!(fs::metadata(&aside).unwrap().ino(), ino);
        assert!(!tmp.0.join(DAMAGED).exists());
    }

    #[test]
    fn one_byte_database_is_set_aside() {
        let tmp = Tmp::new();
        fs::write(tmp.db(), b"x").unwrap();
        let ino = fs::metadata(tmp.db()).unwrap().ino();
        let mut rec = SqliteRecovery::new(tmp.db());
        rec.set_aside_and_open(DAY).unwrap();
        assert_eq!(fs::metadata(tmp.0.join(DAMAGED)).unwrap().ino(), ino);
    }

    #[test]
    fn symlink_to_zero_length_file_is_set_aside_as_a_symlink() {
        let tmp = Tmp::new();
        let target = tmp.0.join("target");
        fs::write(&target, b"").unwrap();
        symlink("target", tmp.db()).unwrap();
        let mut rec = SqliteRecovery::new(tmp.db());
        let recovered = rec.set_aside_and_open(DAY).unwrap();
        assert_eq!(recovered.old_database, OldDatabase::SetAside);
        assert_eq!(
            fs::read_link(tmp.0.join(DAMAGED)).unwrap(),
            PathBuf::from("target")
        );
        assert_eq!(fs::read(&target).unwrap(), b"");
    }

    #[test]
    fn repeated_recovery_of_an_empty_file_uses_no_name() {
        let tmp = Tmp::new();
        let mut rec = SqliteRecovery::new(tmp.db());
        // Re-empty the file between calls, as a failed first open would leave it.
        for _ in 0..2 {
            fresh_empty(&tmp);
            let recovered = rec.set_aside_and_open(DAY).unwrap();
            assert_eq!(recovered.old_database, OldDatabase::Missing);
            drop(recovered);
            assert!(no_damaged_name(&tmp));
        }
    }

    #[test]
    fn database_stat_error_is_set_aside_error() {
        let tmp = Tmp::new();
        fs::write(tmp.db(), b"").unwrap();
        let before = tmp.listing();
        let result = set_aside_with(
            &tmp.db(),
            DAY,
            name_taken,
            |_: &Path| Err(RecoveryError::SetAside),
            |f, t| fs::hard_link(f, t),
            |p| fs::remove_file(p),
        );
        assert_eq!(result, Err(RecoveryError::SetAside));
        assert_eq!(tmp.listing(), before);
    }
}
