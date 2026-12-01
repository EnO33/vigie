//! Adaptateur SQLite du port [`History`] (ADR-0008 §5). Le format SQLite ne vit qu'ici.
//!
//! Aucune erreur de `rusqlite` ne sort de ce crate : son `Display` peut contenir le chemin.

use std::ffi::OsStr;
use std::fmt;
use std::fs::{DirBuilder, OpenOptions};
use std::io;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::time::Duration;

use rusqlite::{Connection, ErrorCode, OpenFlags, params};
use vigie_app::ports::{History, HistoryError};
use vigie_domain::{HistoryEntry, HistoryEntryId, HistoryQuery, HistoryUrl, PageTitle, VisitTime};

/// `application_id` de Vigie : « VIG1 » en ASCII.
const APPLICATION_ID: i64 = 1_447_642_929; // = 0x5649_4731, à garder égal à SCHEMA
/// Version du schéma.
const USER_VERSION: i64 = 1;

const SCHEMA: &str = "\
    CREATE TABLE entry (\
        id INTEGER PRIMARY KEY, \
        url TEXT NOT NULL UNIQUE, \
        title TEXT, \
        last_visit INTEGER NOT NULL);\
    CREATE INDEX entry_last_visit ON entry(last_visit);\
    PRAGMA application_id = 1447642929;\
    PRAGMA user_version = 1;";

/// Chemin de `history.sqlite` selon XDG Base Directory : `$XDG_DATA_HOME/vigie/` s'il est absolu
/// (relatif ou vide : ignoré), sinon `$HOME/.local/share/vigie/` si `HOME` est absolu, sinon `None`.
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

/// Historique stocké dans un fichier SQLite.
pub struct SqliteHistory {
    conn: Connection,
}

impl fmt::Debug for SqliteHistory {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SqliteHistory").finish_non_exhaustive()
    }
}

/// Correspondance par code SQLite seulement : le message de `rusqlite` n'est jamais gardé.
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
    /// Ouvre la base, la crée en `0600` (répertoire en `0700`) si le fichier est absent.
    /// Un fichier ou répertoire existant n'est jamais modifié.
    ///
    /// # Errors
    ///
    /// [`HistoryError::Corrupt`] si le fichier n'est pas une base, [`HistoryError::Incompatible`]
    /// si elle n'est pas celle de Vigie ou d'une autre version, sinon l'erreur du stockage.
    pub fn open(path: &Path) -> Result<Self, HistoryError> {
        if let Some(parent) = path.parent() {
            DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(parent)
                .map_err(|_| HistoryError::Unavailable)?;
        }
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(path)
        {
            Ok(_) => {}
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(_) => return Err(HistoryError::Unavailable),
        }
        // Ni CREATE ni URI : le fichier existe déjà, avec les bons droits.
        let mut conn = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .map_err(|e| map_error(&e))?;
        Self::configure(&mut conn).map_err(|e| map_error(&e))?;
        Self::check_schema(&mut conn)?;
        Ok(Self { conn })
    }

    fn configure(conn: &mut Connection) -> rusqlite::Result<()> {
        conn.busy_timeout(Duration::from_millis(100))?;
        conn.execute_batch("PRAGMA secure_delete = ON;")
    }

    fn check_schema(conn: &mut Connection) -> Result<(), HistoryError> {
        let read = |name: &str| {
            conn.pragma_query_value(None, name, |row| row.get::<_, i64>(0))
                .map_err(|e| map_error(&e))
        };
        let found = (read("application_id")?, read("user_version")?);
        match found {
            (0, 0) => {
                let tx = conn.transaction().map_err(|e| map_error(&e))?;
                tx.execute_batch(SCHEMA).map_err(|e| map_error(&e))?;
                tx.commit().map_err(|e| map_error(&e))
            }
            (APPLICATION_ID, USER_VERSION) => Ok(()),
            _ => Err(HistoryError::Incompatible),
        }
    }
}

impl History for SqliteHistory {
    fn record_visit(&mut self, url: &HistoryUrl, at: VisitTime) -> Result<(), HistoryError> {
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

    fn set_title(&mut self, url: &HistoryUrl, title: &PageTitle) -> Result<(), HistoryError> {
        self.conn
            .execute(
                "UPDATE entry SET title = ?1 WHERE url = ?2",
                params![title.as_str(), url.as_str()],
            )
            .map(drop)
            .map_err(|e| map_error(&e))
    }

    // Livrés par la story suivante (lecture et effacement).
    fn search(
        &self,
        _query: &HistoryQuery,
        _limit: usize,
    ) -> Result<Vec<HistoryEntry>, HistoryError> {
        Err(HistoryError::Unavailable)
    }

    fn remove(&mut self, _id: HistoryEntryId) -> Result<(), HistoryError> {
        Err(HistoryError::Unavailable)
    }

    fn clear(&mut self) -> Result<(), HistoryError> {
        Err(HistoryError::Unavailable)
    }
}
