//! SQLite adapter for the [`History`] port (ADR-0008 §5). The SQLite format lives only here.
//!
//! No `rusqlite` error leaves this crate: its `Display` can contain the path.

mod recovery;
pub use recovery::{SqliteRecovery, set_aside_name};

use std::ffi::OsStr;
use std::fmt;
use std::fs::{self, DirBuilder, OpenOptions};
use std::io::ErrorKind;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::time::Duration;

use rusqlite::{Connection, ErrorCode, OpenFlags, TransactionBehavior, params, params_from_iter};
use vigie_app::ports::{History, HistoryError};
use vigie_domain::{
    HistoryEntry, HistoryEntryId, HistoryQuery, HistoryUrl, PageTitle, VisitTime, VisitUrl, WebUrl,
};

/// Vigie's `application_id`: "VIG1" in ASCII (`0x5649_4731`).
const APPLICATION_ID: i64 = 1_447_642_929;
/// Schema version.
const USER_VERSION: i64 = 1;
/// Mode of the database file at creation; the umask can reduce it (a umask clearing owner bits leaves a leftover that the next recovery removes).
const DB_MODE: u32 = 0o600;

const SCHEMA: &str = "\
    CREATE TABLE entry (\
        id INTEGER PRIMARY KEY, \
        url TEXT NOT NULL UNIQUE, \
        title TEXT, \
        last_visit INTEGER NOT NULL);\
    CREATE INDEX entry_last_visit ON entry(last_visit);";

/// Path of `history.sqlite` per the XDG Base Directory spec: `$XDG_DATA_HOME/vigie/` if absolute
/// (relative or empty: ignored), else `$HOME/.local/share/vigie/` if `HOME` is absolute, else `None`.
#[must_use]
pub fn data_path(xdg: Option<&OsStr>, home: Option<&OsStr>) -> Option<PathBuf> {
    let base = xdg
        .map(Path::new)
        .filter(|p| p.is_absolute())
        .map(Path::to_path_buf)
        .or_else(|| {
            home.map(Path::new)
                .filter(|h| h.is_absolute())
                .map(|h| h.join(".local").join("share"))
        })?;
    Some(base.join("vigie").join("history.sqlite"))
}

/// Which of the history file and its directory grant permissions to group or others.
/// `Display` is a fixed sentence: it never contains a path (ADR-0008 §5).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BroadPermissions {
    /// The history file only.
    File,
    /// The parent directory only.
    Directory,
    /// Both.
    Both,
}

impl BroadPermissions {
    /// Reads the modes of an existing history file and its directory; changes nothing.
    /// `None` if both are private, or if a mode cannot be read (best-effort warning).
    #[must_use]
    pub fn check(path: &Path) -> Option<Self> {
        let broad = |p: &Path| fs::metadata(p).is_ok_and(|m| m.mode() & 0o077 != 0);
        let dir = path.parent().is_some_and(broad);
        match (broad(path), dir) {
            (true, true) => Some(Self::Both),
            (true, false) => Some(Self::File),
            (false, true) => Some(Self::Directory),
            (false, false) => None,
        }
    }
}

impl fmt::Display for BroadPermissions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::File => "history file is accessible to other users",
            Self::Directory => "history directory is accessible to other users",
            Self::Both => "history file and directory are accessible to other users",
        })
    }
}

/// History stored in a SQLite file.
pub struct SqliteHistory {
    conn: Connection,
}

impl fmt::Debug for SqliteHistory {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SqliteHistory").finish_non_exhaustive()
    }
}

/// Maps by SQLite code only: the `rusqlite` message is never kept.
fn map_error(error: &rusqlite::Error) -> HistoryError {
    match error.sqlite_error_code() {
        Some(ErrorCode::NotADatabase | ErrorCode::DatabaseCorrupt) => HistoryError::Corrupt,
        Some(ErrorCode::ReadOnly) => HistoryError::ReadOnly,
        Some(ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked) => HistoryError::Busy,
        Some(ErrorCode::DiskFull) => HistoryError::DiskFull,
        _ => HistoryError::Unavailable,
    }
}

impl SqliteHistory {
    /// Opens the database, creating it as `0600` (directory `0700`) if the file is absent.
    /// An existing file or directory is never modified, except an empty file, which gets the schema.
    ///
    /// # Errors
    ///
    /// [`HistoryError::Corrupt`] if the file is not a database, [`HistoryError::Incompatible`]
    /// if it is not Vigie's or is another version, else the storage error.
    pub fn open(path: &Path) -> Result<Self, HistoryError> {
        if let Some(parent) = path.parent() {
            DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(parent)
                .map_err(|_| HistoryError::Unavailable)?;
        }
        // Exclusive create sets the mode; "already exists" is the normal case. Any other failure
        // leaves no file, so the open below fails with `Unavailable`.
        if let Err(e) = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(DB_MODE)
            .open(path)
            && e.kind() != ErrorKind::AlreadyExists
        {
            return Err(HistoryError::Unavailable);
        }
        // `stat` does not call a driver's `open`; SQLite cannot pass `O_NOCTTY` (ADR-0008 §5).
        // Following symlinks matches SQLite. A swap after this check is an accepted race.
        if !fs::metadata(path).is_ok_and(|m| m.is_file()) {
            return Err(HistoryError::Unavailable);
        }
        // Neither CREATE nor URI: the file already exists, with the right mode.
        let mut conn = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_WRITE.union(OpenFlags::SQLITE_OPEN_NO_MUTEX),
        )
        .map_err(|e| map_error(&e))?;
        Self::configure(&conn).map_err(|e| map_error(&e))?;
        Self::check_schema(&mut conn)?;
        Ok(Self { conn })
    }

    fn configure(conn: &Connection) -> rusqlite::Result<()> {
        conn.busy_timeout(Duration::from_millis(100))?;
        conn.pragma_update(None, "secure_delete", true)
    }

    fn check_schema(conn: &mut Connection) -> Result<(), HistoryError> {
        match Self::identity(conn)? {
            (0, 0) => Self::init_if_empty(conn),
            (APPLICATION_ID, USER_VERSION) => Ok(()),
            _ => Err(HistoryError::Incompatible),
        }
    }

    fn identity(conn: &Connection) -> Result<(i64, i64), HistoryError> {
        let read = |name: &str| {
            conn.pragma_query_value(None, name, |row| row.get::<_, i64>(0))
                .map_err(|e| map_error(&e))
        };
        Ok((read("application_id")?, read("user_version")?))
    }

    /// Writes the schema only into a truly empty database; anything else is foreign, except a
    /// Vigie database another instance just initialised. Re-checked under a write lock so two
    /// first launches cannot both initialise.
    fn init_if_empty(conn: &mut Connection) -> Result<(), HistoryError> {
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|e| map_error(&e))?;
        let objects: i64 = tx
            .query_row("SELECT count(*) FROM sqlite_schema", [], |row| row.get(0))
            .map_err(|e| map_error(&e))?;
        match Self::identity(&tx)? {
            // Another instance initialised it between our first read and the lock.
            (APPLICATION_ID, USER_VERSION) => return Ok(()),
            (0, 0) if objects == 0 => {}
            _ => return Err(HistoryError::Incompatible),
        }
        tx.execute_batch(SCHEMA).map_err(|e| map_error(&e))?;
        tx.pragma_update(None, "application_id", APPLICATION_ID)
            .map_err(|e| map_error(&e))?;
        tx.pragma_update(None, "user_version", USER_VERSION)
            .map_err(|e| map_error(&e))?;
        tx.commit().map_err(|e| map_error(&e))
    }
}

impl History for SqliteHistory {
    fn record_visit(&mut self, url: &VisitUrl, at: VisitTime) -> Result<(), HistoryError> {
        let at = i64::try_from(at.as_millis()).map_err(|_| HistoryError::Unavailable)?;
        self.conn
            .execute(
                "INSERT INTO entry (url, last_visit) VALUES (?1, ?2) \
                 ON CONFLICT(url) DO UPDATE SET last_visit = excluded.last_visit",
                params![url.as_str(), at],
            )
            .map(drop)
            .map_err(|e| map_error(&e))
    }

    fn set_title(&mut self, url: &VisitUrl, title: &PageTitle) -> Result<(), HistoryError> {
        self.conn
            .execute(
                "UPDATE entry SET title = ?1 WHERE url = ?2",
                params![title.as_str(), url.as_str()],
            )
            .map(drop)
            .map_err(|e| map_error(&e))
    }

    fn search(
        &self,
        query: &HistoryQuery,
        limit: usize,
    ) -> Result<Vec<HistoryEntry>, HistoryError> {
        // No SQL LIMIT: it would count unreadable rows too. Rows are stepped lazily and
        // iteration stops once `limit` readable entries are collected.
        if limit == 0 {
            return Ok(Vec::new());
        }
        let (sql, pattern) = if query.is_empty() {
            (format!("{SELECT} ORDER BY last_visit DESC, id DESC"), None)
        } else {
            (
                format!(
                    "{SELECT} WHERE url LIKE ?1 ESCAPE '\\' OR title LIKE ?1 ESCAPE '\\' \
                     ORDER BY last_visit DESC, id DESC"
                ),
                Some(like_pattern(query.as_str())),
            )
        };
        let mut statement = self.conn.prepare(&sql).map_err(|e| map_error(&e))?;
        let rows = statement
            .query_map(params_from_iter(pattern), read_row)
            .map_err(|e| map_error(&e))?;
        let mut entries = Vec::new();
        for row in rows {
            // A row edited by hand that no longer reads back is skipped, not fatal.
            if let Some(entry) = row.map_err(|e| map_error(&e))? {
                entries.push(entry);
                if entries.len() >= limit {
                    break;
                }
            }
        }
        Ok(entries)
    }

    fn remove(&mut self, id: HistoryEntryId, url: &HistoryUrl) -> Result<(), HistoryError> {
        let Ok(id) = i64::try_from(id.get()) else {
            return Err(HistoryError::NotFound); // no row can have such an id
        };
        match self
            .conn
            .execute(
                "DELETE FROM entry WHERE id = ?1 AND url = ?2",
                params![id, url.as_str()],
            )
            .map_err(|e| map_error(&e))?
        {
            0 => Err(HistoryError::NotFound),
            _ => Ok(()),
        }
    }

    // No VACUUM: `secure_delete` already zeroes freed content (ADR-0008 H4).
    fn clear(&mut self) -> Result<(), HistoryError> {
        self.conn
            .execute("DELETE FROM entry", [])
            .map(drop)
            .map_err(|e| map_error(&e))
    }
}

const SELECT: &str = "SELECT id, url, title, last_visit FROM entry";

/// `%text%` with `\`, `%` and `_` escaped, for `LIKE ... ESCAPE '\'`.
fn like_pattern(text: &str) -> String {
    let mut pattern = String::new();
    pattern.push('%');
    for c in text.chars() {
        if matches!(c, '\\' | '%' | '_') {
            pattern.push('\\');
        }
        pattern.push(c);
    }
    pattern.push('%');
    pattern
}

/// `None` when the stored row is not a valid entry, including a wrong storage type in
/// id, url or `last_visit` (the schema is not STRICT, so a hand edit can store any type in any column).
/// A title of the wrong type or invalid UTF-8 only drops the title, not the row.
fn read_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Option<HistoryEntry>> {
    let (id, url, title, last_visit) = (
        row.get_ref(0)?.as_i64(),
        row.get_ref(1)?.as_str(),
        row.get_ref(2)?.as_str_or_null().unwrap_or(None),
        row.get_ref(3)?.as_i64(),
    );
    let (Ok(id), Ok(url), Ok(last_visit)) = (id, url, last_visit) else {
        return Ok(None);
    };
    Ok(build_entry(id, url, title, last_visit))
}

fn build_entry(id: i64, url: &str, title: Option<&str>, last_visit: i64) -> Option<HistoryEntry> {
    // A title that no longer parses must not hide the visit: keep the row, drop the title.
    let title = title.and_then(|t| PageTitle::parse(t).ok());
    Some(HistoryEntry {
        id: HistoryEntryId::from_raw(u64::try_from(id).ok()?),
        url: HistoryUrl::from_web_url(&WebUrl::parse(url).ok()?).ok()?,
        title,
        last_visit: VisitTime::from_millis(u64::try_from(last_visit).ok()?),
    })
}

#[cfg(test)]
mod tests {
    use std::fs;

    use rusqlite::ffi;

    use super::*;

    fn sqlite_failure(code: i32) -> rusqlite::Error {
        rusqlite::Error::SqliteFailure(ffi::Error::new(code), None)
    }

    #[test]
    fn map_error_covers_every_arm() {
        let cases = [
            (ffi::SQLITE_NOTADB, HistoryError::Corrupt),
            (ffi::SQLITE_CORRUPT, HistoryError::Corrupt),
            (ffi::SQLITE_READONLY, HistoryError::ReadOnly),
            (ffi::SQLITE_BUSY, HistoryError::Busy),
            (ffi::SQLITE_LOCKED, HistoryError::Busy),
            (ffi::SQLITE_FULL, HistoryError::DiskFull),
            (ffi::SQLITE_IOERR, HistoryError::Unavailable),
        ];
        for (code, expected) in cases {
            assert_eq!(map_error(&sqlite_failure(code)), expected, "code {code}");
        }
        assert_eq!(
            map_error(&rusqlite::Error::QueryReturnedNoRows),
            HistoryError::Unavailable
        );
    }

    #[test]
    fn init_if_empty_accepts_a_database_another_instance_initialised() {
        let dir = std::env::temp_dir().join(format!("vigie-sqlite-race-{}", std::process::id()));
        drop(fs::remove_dir_all(&dir));
        let path = dir.join("history.sqlite");
        drop(SqliteHistory::open(&path).unwrap());
        // Second first-launch: it read (0, 0) before the winner committed, then takes the lock.
        let mut loser = Connection::open(&path).unwrap();
        assert_eq!(SqliteHistory::init_if_empty(&mut loser), Ok(()));
        drop(loser);
        drop(fs::remove_dir_all(&dir));
    }

    #[test]
    fn open_configures_secure_delete_and_busy_timeout() {
        let dir = std::env::temp_dir().join(format!("vigie-sqlite-unit-{}", std::process::id()));
        drop(fs::remove_dir_all(&dir));
        let history = SqliteHistory::open(&dir.join("history.sqlite")).unwrap();
        let pragma = |name: &str| -> i64 {
            history
                .conn
                .pragma_query_value(None, name, |row| row.get(0))
                .unwrap()
        };
        assert_eq!(pragma("secure_delete"), 1);
        assert_eq!(pragma("busy_timeout"), 100);
        drop(history);
        drop(fs::remove_dir_all(&dir));
    }
}
