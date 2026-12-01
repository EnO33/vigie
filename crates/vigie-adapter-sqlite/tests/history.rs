//! Integration tests of the SQLite adapter (ADR-0008 §5).
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    missing_docs,
    reason = "tests"
)]

use std::ffi::OsStr;
use std::fs::{self, OpenOptions, Permissions};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use rusqlite::Connection;
use vigie_adapter_sqlite::{SqliteHistory, data_path};
use vigie_app::ports::{History, HistoryError};
use vigie_domain::{HistoryEntryId, HistoryQuery, HistoryUrl, PageTitle, VisitTime, WebUrl};

static COUNTER: AtomicU32 = AtomicU32::new(0);

struct Tmp(PathBuf);

impl Tmp {
    fn new() -> Self {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("vigie-sqlite-{}-{n}", std::process::id()));
        drop(fs::remove_dir_all(&dir)); // a leftover from a crashed run must not leak in
        fs::create_dir(&dir).unwrap();
        Self(dir)
    }
    fn db(&self) -> PathBuf {
        self.0.join("vigie").join("history.sqlite")
    }
}

impl Drop for Tmp {
    fn drop(&mut self) {
        drop(fs::remove_dir_all(&self.0));
    }
}

fn url(s: &str) -> HistoryUrl {
    HistoryUrl::from_web_url(&WebUrl::parse(s).unwrap()).unwrap()
}

fn assert_no_path(error: HistoryError, tmp: &Tmp) {
    assert!(!error.to_string().contains(tmp.0.to_str().unwrap()));
}

/// Creates a file with these bytes, in a test directory.
fn raw_file(tmp: &Tmp, bytes: &[u8]) -> PathBuf {
    let path = tmp.db();
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, bytes).unwrap();
    path
}

fn open_err(path: &Path) -> HistoryError {
    SqliteHistory::open(path).unwrap_err()
}

#[test]
fn data_path_cases() {
    let o = |s: &'static str| Some(OsStr::new(s));
    let xdg = PathBuf::from("/x/vigie/history.sqlite");
    let home = PathBuf::from("/h/.local/share/vigie/history.sqlite");
    assert_eq!(data_path(o("/x"), o("/h")), Some(xdg));
    assert_eq!(data_path(o("rel"), o("/h")), Some(home.clone()));
    assert_eq!(data_path(o(""), o("/h")), Some(home.clone()));
    assert_eq!(data_path(None, o("/h")), Some(home));
    assert_eq!(data_path(None, o("rel")), None);
    assert_eq!(data_path(None, None), None);
}

#[test]
fn open_creates_private_file_and_dir() {
    let tmp = Tmp::new();
    let path = tmp.db();
    drop(SqliteHistory::open(&path).unwrap());
    assert_eq!(fs::metadata(&path).unwrap().mode() & 0o777, 0o600);
    assert_eq!(
        fs::metadata(path.parent().unwrap()).unwrap().mode() & 0o777,
        0o700
    );
    // Reopening a Vigie database works.
    drop(SqliteHistory::open(&path).unwrap());
}

#[test]
fn random_file_is_corrupt_and_untouched() {
    let tmp = Tmp::new();
    let bytes: Vec<u8> = (0..8192_u32)
        .map(|i| u8::try_from(i.wrapping_mul(2_654_435_761) >> 13 & 0xff).unwrap())
        .collect();
    let path = raw_file(&tmp, &bytes);
    let error = open_err(&path);
    assert_eq!(error, HistoryError::Corrupt);
    assert_no_path(error, &tmp);
    assert_eq!(fs::read(&path).unwrap(), bytes);
}

#[test]
fn truncated_db_is_corrupt_and_untouched() {
    let tmp = Tmp::new();
    let path = tmp.db();
    {
        let mut h = SqliteHistory::open(&path).unwrap();
        for i in 0..200 {
            h.record_visit(
                &url(&format!("https://example.com/{i}")),
                VisitTime::from_millis(i),
            )
            .unwrap();
        }
    }
    let full = fs::read(&path).unwrap();
    let cut = full[..full.len() / 2].to_vec();
    fs::write(&path, &cut).unwrap();
    assert_eq!(open_err(&path), HistoryError::Corrupt);
    assert_eq!(fs::read(&path).unwrap(), cut);
}

#[test]
fn foreign_application_id_and_version_are_incompatible() {
    for pragma in ["PRAGMA application_id = 42;", "PRAGMA user_version = 2;"] {
        let tmp = Tmp::new();
        let path = raw_file(&tmp, b"");
        Connection::open(&path)
            .unwrap()
            .execute_batch(&format!("CREATE TABLE t(x); {pragma}"))
            .unwrap();
        let before = fs::read(&path).unwrap();
        let error = open_err(&path);
        assert_eq!(error, HistoryError::Incompatible);
        assert_no_path(error, &tmp);
        assert_eq!(fs::read(&path).unwrap(), before);
    }
}

#[test]
fn read_only_file_gives_read_only() {
    let tmp = Tmp::new();
    let path = tmp.db();
    drop(SqliteHistory::open(&path).unwrap());
    fs::set_permissions(&path, Permissions::from_mode(0o400)).unwrap();
    if OpenOptions::new().write(true).open(&path).is_ok() {
        return; // uid 0: permissions do not apply, test is moot.
    }
    let mut h = SqliteHistory::open(&path).unwrap();
    let error = h
        .record_visit(&url("https://example.com/"), VisitTime::from_millis(1))
        .unwrap_err();
    assert_eq!(error, HistoryError::ReadOnly);
    assert_no_path(error, &tmp);
}

#[test]
fn visit_then_title_updates_one_row() {
    let tmp = Tmp::new();
    let path = tmp.db();
    let a = url("https://example.com/a");
    let mut h = SqliteHistory::open(&path).unwrap();
    h.record_visit(&a, VisitTime::from_millis(1)).unwrap();
    h.record_visit(&a, VisitTime::from_millis(2)).unwrap();
    h.set_title(&a, &PageTitle::parse("A").unwrap()).unwrap();
    let rows: Vec<(String, Option<String>, i64)> = Connection::open(&path)
        .unwrap()
        .prepare("SELECT url, title, last_visit FROM entry")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(rows, vec![(a.as_str().to_owned(), Some("A".to_owned()), 2)]);
}

#[test]
fn hostile_text_is_stored_verbatim() {
    let tmp = Tmp::new();
    let path = tmp.db();
    let hostile = url("https://example.com/?q='\";--");
    let mut h = SqliteHistory::open(&path).unwrap();
    h.record_visit(&hostile, VisitTime::from_millis(1)).unwrap();
    h.set_title(&hostile, &PageTitle::parse("it's \"x\"; --").unwrap())
        .unwrap();
    let stored: (String, String) = Connection::open(&path)
        .unwrap()
        .query_row("SELECT url, title FROM entry", [], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .unwrap();
    assert_eq!(
        stored,
        (hostile.as_str().to_owned(), "it's \"x\"; --".to_owned())
    );
}

#[test]
fn debug_has_no_path() {
    let tmp = Tmp::new();
    let h = SqliteHistory::open(&tmp.db()).unwrap();
    let shown = format!("{h:?}");
    assert!(shown.starts_with("SqliteHistory"));
    assert!(!shown.contains(tmp.0.to_str().unwrap()));
}

#[test]
fn foreign_database_with_default_ids_is_incompatible_and_untouched() {
    for sql in [
        "CREATE TABLE t(x); INSERT INTO t VALUES (1);",
        "CREATE TABLE entry(x); INSERT INTO entry VALUES (1);",
    ] {
        let tmp = Tmp::new();
        let path = raw_file(&tmp, b"");
        Connection::open(&path).unwrap().execute_batch(sql).unwrap();
        let before = fs::read(&path).unwrap();
        let error = open_err(&path);
        assert_eq!(error, HistoryError::Incompatible);
        assert_no_path(error, &tmp);
        assert_eq!(fs::read(&path).unwrap(), before);
    }
}

#[test]
fn empty_existing_file_is_initialised() {
    let tmp = Tmp::new();
    let path = raw_file(&tmp, b"");
    let mut h = SqliteHistory::open(&path).unwrap();
    h.record_visit(&url("https://example.com/"), VisitTime::from_millis(1))
        .unwrap();
}

#[test]
fn unwritable_parent_is_unavailable() {
    let tmp = Tmp::new();
    let parent = tmp.0.join("ro");
    fs::create_dir(&parent).unwrap();
    fs::set_permissions(&parent, Permissions::from_mode(0o500)).unwrap();
    let path = parent.join("history.sqlite");
    let probe = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(parent.join("probe"));
    if probe.is_ok() {
        return; // uid 0: permissions do not apply, test is moot.
    }
    assert_eq!(open_err(&path), HistoryError::Unavailable);
    assert!(!path.exists());
    fs::set_permissions(&parent, Permissions::from_mode(0o700)).unwrap();
}

#[test]
fn parent_that_is_a_file_is_unavailable() {
    let tmp = Tmp::new();
    let blocker = tmp.0.join("file");
    fs::write(&blocker, b"x").unwrap();
    assert_eq!(
        open_err(&blocker.join("history.sqlite")),
        HistoryError::Unavailable
    );
}

#[test]
fn read_and_erase_are_not_delivered_yet() {
    let tmp = Tmp::new();
    let mut h = SqliteHistory::open(&tmp.db()).unwrap();
    let query = HistoryQuery::new("a").unwrap();
    assert_eq!(h.search(&query, 10).unwrap_err(), HistoryError::Unavailable);
    assert_eq!(
        h.remove(HistoryEntryId::from_raw(1)).unwrap_err(),
        HistoryError::Unavailable
    );
    assert_eq!(h.clear().unwrap_err(), HistoryError::Unavailable);
}
