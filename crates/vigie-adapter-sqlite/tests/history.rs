//! Integration tests of the SQLite adapter (ADR-0008 §5).
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::print_stdout,
    missing_docs,
    reason = "tests"
)]

use std::ffi::OsStr;
use std::fs::{self, OpenOptions, Permissions};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use rusqlite::Connection;
use vigie_adapter_sqlite::{BroadPermissions, SqliteHistory, data_path};
use vigie_app::ports::{History, HistoryError};
use vigie_domain::{HistoryEntryId, HistoryQuery, PageTitle, VisitTime, VisitUrl, WebUrl};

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

fn url(s: &str) -> VisitUrl {
    VisitUrl::new(&WebUrl::parse(s).unwrap()).unwrap()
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
    assert_eq!(modes(&path), 0o600);
    assert_eq!(modes(path.parent().unwrap()), 0o700);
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

fn query(text: &str) -> HistoryQuery {
    HistoryQuery::new(text).unwrap()
}

fn urls(entries: &[vigie_domain::HistoryEntry]) -> Vec<String> {
    entries.iter().map(|e| e.url.as_str().to_owned()).collect()
}

/// Every byte of every file under `dir` (like `grep -rac`): does any contain `needle`?
fn any_file_contains(dir: &Path, needle: &str) -> bool {
    fs::read_dir(dir).unwrap().any(|e| {
        let bytes = fs::read(e.unwrap().path()).unwrap();
        bytes.windows(needle.len()).any(|w| w == needle.as_bytes())
    })
}

/// Seeds `n` rows with a raw connection in one transaction (the port fsyncs per call).
/// The database must already exist (`SqliteHistory::open` first).
fn seed_filler(path: &Path, n: u64) {
    let mut raw = Connection::open(path).unwrap();
    let tx = raw.transaction().unwrap();
    for i in 0..n {
        tx.execute(
            "INSERT INTO entry (url, title, last_visit) VALUES (?1, ?2, ?3)",
            rusqlite::params![
                format!("https://filler{i}.test/page"),
                format!("filler {i}"),
                i64::try_from(i).unwrap()
            ],
        )
        .unwrap();
    }
    tx.commit().unwrap();
}

fn filler(h: &mut SqliteHistory, n: u64) {
    for i in 0..n {
        h.record_visit(
            &url(&format!("https://filler{i}.test/page")),
            VisitTime::from_millis(i),
        )
        .unwrap();
        h.set_title(
            &url(&format!("https://filler{i}.test/page")),
            &PageTitle::parse(&format!("filler {i}")).unwrap(),
        )
        .unwrap();
    }
}

#[test]
fn search_matches_url_or_title_ignoring_ascii_case_newest_first() {
    let tmp = Tmp::new();
    let mut h = SqliteHistory::open(&tmp.db()).unwrap();
    let a = url("https://example.com/a");
    let b = url("https://other.test/b");
    let c = url("https://third.test/c");
    h.record_visit(&a, VisitTime::from_millis(1)).unwrap();
    h.record_visit(&b, VisitTime::from_millis(2)).unwrap();
    h.record_visit(&c, VisitTime::from_millis(3)).unwrap();
    h.set_title(&b, &PageTitle::parse("An EXAMPLE page").unwrap())
        .unwrap();
    let found = h.search(&query("example"), 10).unwrap();
    assert_eq!(urls(&found), vec![b.as_str(), a.as_str()]);
    assert_eq!(
        found[0].title.as_ref().map(PageTitle::as_str),
        Some("An EXAMPLE page")
    );
    assert_eq!(found[1].title, None);
    assert_eq!(found[1].last_visit, VisitTime::from_millis(1));
    assert_eq!(h.search(&query("EXAMPLE"), 10).unwrap().len(), 2);
}

#[test]
fn search_ties_break_on_newest_id_and_limit_applies() {
    let tmp = Tmp::new();
    let mut h = SqliteHistory::open(&tmp.db()).unwrap();
    for p in ["a", "b", "c"] {
        h.record_visit(
            &url(&format!("https://x.test/{p}")),
            VisitTime::from_millis(5),
        )
        .unwrap();
    }
    let found = h.search(&query(""), 2).unwrap();
    assert_eq!(urls(&found), vec!["https://x.test/c", "https://x.test/b"]);
    assert_eq!(h.search(&query(""), 0).unwrap(), vec![]);
    assert_eq!(h.search(&query(""), usize::MAX).unwrap().len(), 3);
}

#[test]
fn search_treats_special_characters_literally() {
    let tmp = Tmp::new();
    let mut h = SqliteHistory::open(&tmp.db()).unwrap();
    let plain = url("https://plain.test/abc");
    h.record_visit(&plain, VisitTime::from_millis(1)).unwrap();
    let texts = ["%", "_", "\\", "'", "\"", "' OR 1=1 --"];
    let mut stored = Vec::new();
    for (i, t) in texts.iter().enumerate() {
        let u = url(&format!("https://t{i}.test/p"));
        h.record_visit(&u, VisitTime::from_millis(10 + u64::try_from(i).unwrap()))
            .unwrap();
        h.set_title(&u, &PageTitle::parse(&format!("x{t}y")).unwrap())
            .unwrap();
        stored.push(u);
    }
    for t in texts {
        // Expected: exactly the entries whose text literally contains the query, newest first.
        let mut want: Vec<&str> = texts
            .iter()
            .zip(&stored)
            .filter(|(text, _)| text.contains(t))
            .map(|(_, u)| u.as_str())
            .collect();
        want.reverse();
        let found = h.search(&query(t), 10).unwrap();
        assert_eq!(urls(&found), want, "query {t:?}");
    }
}

#[test]
fn search_returns_the_newest_200_of_250() {
    let tmp = Tmp::new();
    let mut h = SqliteHistory::open(&tmp.db()).unwrap();
    filler(&mut h, 250);
    let found = h.search(&query(""), 200).unwrap();
    assert_eq!(found.len(), 200);
    assert_eq!(found[0].last_visit, VisitTime::from_millis(249));
    assert_eq!(found[199].last_visit, VisitTime::from_millis(50));
}

#[test]
fn rows_that_do_not_read_back_are_skipped() {
    let tmp = Tmp::new();
    let path = tmp.db();
    let mut h = SqliteHistory::open(&path).unwrap();
    h.record_visit(&url("https://good.test/"), VisitTime::from_millis(1))
        .unwrap();
    let raw = Connection::open(&path).unwrap();
    for (u, title, at) in [
        ("javascript:x", None::<&str>, 5_i64),
        ("https://neg.test/", None, -1),
    ] {
        raw.execute(
            "INSERT INTO entry (url, title, last_visit) VALUES (?1, ?2, ?3)",
            rusqlite::params![u, title, at],
        )
        .unwrap();
    }
    raw.execute(
        "INSERT INTO entry (id, url, last_visit) VALUES (-3, 'https://negid.test/', 9)",
        [],
    )
    .unwrap();
    // Wrong storage types (the schema is not STRICT): all skipped, none fatal.
    for sql in [
        "INSERT INTO entry (url, last_visit) VALUES ('https://text.test/', 'abc')",
        "INSERT INTO entry (url, last_visit) VALUES (x'68747470733a2f2f622e746573742f', 3)",
    ] {
        raw.execute(sql, []).unwrap();
    }
    let found = h.search(&query(""), 10).unwrap();
    assert_eq!(urls(&found), vec!["https://good.test/"]);
}

/// 2 valid old rows under 3 newer rows whose url `WebUrl::parse` refuses.
fn db_with_unreadable_newest() -> (Tmp, SqliteHistory) {
    let tmp = Tmp::new();
    let path = tmp.db();
    let mut h = SqliteHistory::open(&path).unwrap();
    h.record_visit(&url("https://old-a.test/"), VisitTime::from_millis(1))
        .unwrap();
    h.record_visit(&url("https://old-b.test/"), VisitTime::from_millis(2))
        .unwrap();
    let raw = Connection::open(&path).unwrap();
    for (i, at) in [(0, 10_i64), (1, 11), (2, 12)] {
        raw.execute(
            "INSERT INTO entry (url, title, last_visit) VALUES (?1, 'old-b', ?2)",
            rusqlite::params![format!("javascript:{i}"), at],
        )
        .unwrap();
    }
    (tmp, h)
}

#[test]
fn limit_counts_readable_rows_not_raw_rows() {
    let (_tmp, h) = db_with_unreadable_newest();
    let two = h.search(&query(""), 2).unwrap();
    assert_eq!(
        urls(&two),
        vec!["https://old-b.test/", "https://old-a.test/"]
    );
    let one = h.search(&query(""), 1).unwrap();
    assert_eq!(urls(&one), vec!["https://old-b.test/"]);
}

#[test]
fn limit_counts_readable_rows_with_a_query_too() {
    let (_tmp, h) = db_with_unreadable_newest();
    // "old-b" matches the 3 unreadable rows (title) and the valid old-b row (url).
    let found = h.search(&query("old-b"), 1).unwrap();
    assert_eq!(urls(&found), vec!["https://old-b.test/"]);
}

#[test]
fn revisit_keeps_title() {
    let tmp = Tmp::new();
    let mut h = SqliteHistory::open(&tmp.db()).unwrap();
    let a = url("https://a.test/");
    h.record_visit(&a, VisitTime::from_millis(1)).unwrap();
    h.set_title(&a, &PageTitle::parse("Rust Book").unwrap())
        .unwrap();
    h.record_visit(&a, VisitTime::from_millis(2)).unwrap();
    let found = h.search(&query(""), 10).unwrap();
    assert_eq!(found[0].title, Some(PageTitle::parse("Rust Book").unwrap()));
}

#[test]
fn set_title_on_absent_url_is_a_noop() {
    let tmp = Tmp::new();
    let mut h = SqliteHistory::open(&tmp.db()).unwrap();
    h.set_title(&url("https://a.test/"), &PageTitle::parse("T").unwrap())
        .unwrap();
    assert_eq!(h.search(&query(""), 10).unwrap(), vec![]);
}

#[test]
fn title_with_wrong_storage_type_reads_back_as_none_and_can_be_removed() {
    let tmp = Tmp::new();
    let path = tmp.db();
    let mut h = SqliteHistory::open(&path).unwrap();
    let raw = Connection::open(&path).unwrap();
    for sql in [
        "INSERT INTO entry (url, title, last_visit) VALUES ('https://blobtitle.test/', x'6162', 4)",
        "INSERT INTO entry (url, title, last_visit) \
         VALUES ('https://badutf8.test/', CAST(x'ff80' AS TEXT), 6)",
    ] {
        raw.execute(sql, []).unwrap();
    }
    for term in ["", "blobtitle.test", "badutf8.test"] {
        let found = h.search(&query(term), 10).unwrap();
        assert!(found.iter().all(|e| e.title.is_none()), "term {term:?}");
        assert!(
            found.iter().any(|e| e.url.as_str().contains(term)),
            "term {term:?}"
        );
    }
    let found = h.search(&query(""), 10).unwrap();
    assert_eq!(found.len(), 2);
    h.remove(found[0].id, &found[0].url).unwrap();
    h.remove(found[1].id, &found[1].url).unwrap();
    assert_eq!(h.search(&query(""), 10).unwrap().len(), 0);
}

#[test]
fn unparsable_stored_title_reads_back_as_none_and_can_be_removed() {
    let tmp = Tmp::new();
    let path = tmp.db();
    let mut h = SqliteHistory::open(&path).unwrap();
    let raw = Connection::open(&path).unwrap();
    for (u, title) in [
        ("https://hangul.test/", "\u{3164}"),
        ("https://empty.test/", ""),
    ] {
        raw.execute(
            "INSERT INTO entry (url, title, last_visit) VALUES (?1, ?2, 7)",
            rusqlite::params![u, title],
        )
        .unwrap();
    }
    for term in ["", "hangul.test"] {
        let found = h.search(&query(term), 10).unwrap();
        let e = found
            .iter()
            .find(|e| e.url.as_str().contains("hangul"))
            .unwrap();
        assert_eq!(e.title, None);
    }
    let found = h.search(&query(""), 10).unwrap();
    assert_eq!(found.len(), 2);
    h.remove(found[0].id, &found[0].url).unwrap();
    assert_eq!(h.search(&query(""), 10).unwrap().len(), 1);
    // Not rewritten on read.
    let stored: String = raw
        .query_row(
            "SELECT title FROM entry WHERE url LIKE '%hangul%'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(stored, "\u{3164}");
}

#[test]
fn remove_deletes_one_entry_and_unknown_id_is_not_found() {
    let tmp = Tmp::new();
    let mut h = SqliteHistory::open(&tmp.db()).unwrap();
    h.record_visit(&url("https://a.test/"), VisitTime::from_millis(1))
        .unwrap();
    h.record_visit(&url("https://b.test/"), VisitTime::from_millis(2))
        .unwrap();
    let all = h.search(&query(""), 10).unwrap();
    h.remove(all[0].id, &all[0].url).unwrap();
    assert_eq!(
        urls(&h.search(&query(""), 10).unwrap()),
        vec!["https://a.test/"]
    );
    assert_eq!(
        h.remove(all[0].id, &all[0].url).unwrap_err(),
        HistoryError::NotFound
    );
    assert_eq!(
        h.remove(HistoryEntryId::from_raw(u64::MAX), &all[0].url)
            .unwrap_err(),
        HistoryError::NotFound
    );
}

#[test]
fn remove_after_id_reuse_is_not_found_and_spares_the_new_entry() {
    let tmp = Tmp::new();
    let mut h = SqliteHistory::open(&tmp.db()).unwrap();
    let (a, b, c) = (
        url("https://a.test/"),
        url("https://b.test/"),
        url("https://c.test/"),
    );
    h.record_visit(&a, VisitTime::from_millis(1)).unwrap();
    h.record_visit(&b, VisitTime::from_millis(2)).unwrap();
    let id_b = h.search(&query("b.test"), 1).unwrap()[0].id;
    h.remove(id_b, b.as_history_url()).unwrap();
    h.record_visit(&c, VisitTime::from_millis(3)).unwrap();
    let id_c = h.search(&query("c.test"), 1).unwrap()[0].id;
    // Records the observed behaviour: rowid without AUTOINCREMENT reuses the freed id.
    assert_eq!(id_c, id_b);
    assert_eq!(
        h.remove(id_b, b.as_history_url()).unwrap_err(),
        HistoryError::NotFound
    );
    assert_eq!(
        urls(&h.search(&query("c.test"), 10).unwrap()),
        vec!["https://c.test/"]
    );
}

#[test]
fn remove_across_clear_is_not_found_and_spares_the_new_entry() {
    let tmp = Tmp::new();
    let mut h = SqliteHistory::open(&tmp.db()).unwrap();
    let (a, b) = (url("https://a.test/"), url("https://b.test/"));
    h.record_visit(&a, VisitTime::from_millis(1)).unwrap();
    let id_a = h.search(&query(""), 1).unwrap()[0].id;
    h.clear().unwrap();
    h.record_visit(&b, VisitTime::from_millis(2)).unwrap();
    assert_eq!(
        h.remove(id_a, a.as_history_url()).unwrap_err(),
        HistoryError::NotFound
    );
    assert_eq!(
        urls(&h.search(&query(""), 10).unwrap()),
        vec!["https://b.test/"]
    );
}

#[test]
fn remove_treats_percent_and_underscore_in_the_address_literally() {
    let tmp = Tmp::new();
    let mut h = SqliteHistory::open(&tmp.db()).unwrap();
    let (plain, wild) = (url("https://a.test/abc"), url("https://a.test/a_%"));
    h.record_visit(&plain, VisitTime::from_millis(1)).unwrap();
    let id = h.search(&query(""), 1).unwrap()[0].id;
    assert_eq!(
        h.remove(id, wild.as_history_url()).unwrap_err(),
        HistoryError::NotFound
    );
    h.remove(id, plain.as_history_url()).unwrap();
}

#[test]
fn clear_empties_and_is_ok_when_already_empty() {
    let tmp = Tmp::new();
    let mut h = SqliteHistory::open(&tmp.db()).unwrap();
    h.clear().unwrap();
    filler(&mut h, 5);
    h.clear().unwrap();
    assert_eq!(h.search(&query(""), 10).unwrap(), vec![]);
}

#[test]
fn erased_address_and_title_leave_no_trace_on_disk() {
    for erase_all in [false, true] {
        for in_title in [false, true] {
            let tmp = Tmp::new();
            let dir = tmp.0.join("vigie");
            let witness = format!("witness-{}-{erase_all}-{in_title}", std::process::id());
            let mut h = SqliteHistory::open(&tmp.db()).unwrap();
            seed_filler(&tmp.db(), 1000);
            let w = url(&format!("https://{witness}.test/secret"));
            h.record_visit(&w, VisitTime::from_millis(5_000)).unwrap();
            if in_title {
                h.set_title(&w, &PageTitle::parse(&format!("t {witness}")).unwrap())
                    .unwrap();
            }
            if erase_all {
                h.clear().unwrap();
            } else {
                let found = h.search(&query(&witness), 1).unwrap();
                h.remove(found[0].id, &found[0].url).unwrap();
            }
            drop(h);
            // The directory held the witness before erasing only if it was ever written.
            assert!(
                !any_file_contains(&dir, &witness),
                "erase_all={erase_all} title={in_title}"
            );
            let names: Vec<_> = fs::read_dir(&dir)
                .unwrap()
                .map(|e| e.unwrap().file_name())
                .collect();
            assert_eq!(names, vec![OsStr::new("history.sqlite")]);
        }
    }
}

#[test]
fn witness_is_found_on_disk_before_erasing() {
    // Guards the scan above against passing vacuously, for the address and the title.
    for in_title in [false, true] {
        let tmp = Tmp::new();
        let mut h = SqliteHistory::open(&tmp.db()).unwrap();
        let w = url("https://witness-control.test/secret");
        h.record_visit(&w, VisitTime::from_millis(1)).unwrap();
        if in_title {
            h.set_title(&w, &PageTitle::parse("t title-witness-control").unwrap())
                .unwrap();
        }
        drop(h);
        let needle = if in_title {
            "title-witness-control"
        } else {
            "witness-control.test"
        };
        assert!(any_file_contains(&tmp.0.join("vigie"), needle), "{needle}");
    }
}

#[test]
#[ignore = "measurement for the benchmark story: cargo test --release -- --ignored --nocapture"]
fn search_timing_on_10000_entries() {
    let tmp = Tmp::new();
    let mut h = SqliteHistory::open(&tmp.db()).unwrap();
    filler(&mut h, 10_000);
    let mut millis: Vec<u128> = (0..10)
        .map(|_| {
            let start = std::time::Instant::now();
            h.search(&query("filler 99"), 200).unwrap();
            start.elapsed().as_micros()
        })
        .collect();
    millis.sort_unstable();
    println!(
        "search over 10000 entries, 10 runs: median_us={} min_us={} max_us={}",
        millis[4].midpoint(millis[5]),
        millis[0],
        millis[9]
    );
}

#[test]
fn visit_fragment_never_reaches_the_disk_and_old_row_is_removable() {
    let tmp = Tmp::new();
    let mut h = SqliteHistory::open(&tmp.db()).unwrap();
    let visit = WebUrl::parse("https://app.test/cb?x=1#access_token=SECRETWITNESS").unwrap();
    h.record_visit(&VisitUrl::new(&visit).unwrap(), VisitTime::from_millis(1))
        .unwrap();
    // A row recorded before the fragment rule: read path is unchanged.
    Connection::open(tmp.db())
        .unwrap()
        .execute(
            "INSERT INTO entry (url, last_visit) VALUES ('https://old.test/#tok', 2)",
            [],
        )
        .unwrap();
    let all = h.search(&query(""), 10).unwrap();
    assert_eq!(
        urls(&all),
        ["https://old.test/#tok", "https://app.test/cb?x=1"]
    );
    h.remove(all[0].id, &all[0].url).unwrap();
    drop(h);
    assert!(!any_file_contains(
        tmp.db().parent().unwrap(),
        "SECRETWITNESS"
    ));
}

fn modes(path: &Path) -> u32 {
    fs::metadata(path).unwrap().permissions().mode() & 0o777
}

#[test]
fn broad_permissions_are_reported_and_left_untouched() {
    let cases = [
        (0o600, 0o700, None),
        (0o644, 0o700, Some(BroadPermissions::File)),
        (0o600, 0o755, Some(BroadPermissions::Directory)),
        (0o640, 0o750, Some(BroadPermissions::Both)),
    ];
    for (file_mode, dir_mode, expected) in cases {
        let tmp = Tmp::new();
        drop(SqliteHistory::open(&tmp.db()).unwrap());
        let dir = tmp.db().parent().unwrap().to_path_buf();
        fs::set_permissions(tmp.db(), Permissions::from_mode(file_mode)).unwrap();
        fs::set_permissions(&dir, Permissions::from_mode(dir_mode)).unwrap();
        assert_eq!(BroadPermissions::check(&tmp.db()), expected);
        drop(SqliteHistory::open(&tmp.db()).unwrap());
        assert_eq!(modes(&tmp.db()), file_mode);
        assert_eq!(modes(&dir), dir_mode);
        fs::set_permissions(&dir, Permissions::from_mode(0o700)).unwrap();
    }
}

#[test]
fn new_history_has_no_broad_permissions() {
    let tmp = Tmp::new();
    drop(SqliteHistory::open(&tmp.db()).unwrap());
    assert_eq!(BroadPermissions::check(&tmp.db()), None);
}

#[test]
fn broad_permissions_message_says_what_is_exposed_without_path() {
    let cases = [
        (
            BroadPermissions::File,
            "history file is accessible to other users",
        ),
        (
            BroadPermissions::Directory,
            "history directory is accessible to other users",
        ),
        (
            BroadPermissions::Both,
            "history file and directory are accessible to other users",
        ),
    ];
    for (p, text) in cases {
        assert_eq!(p.to_string(), text);
    }
}

#[test]
fn symlink_to_a_device_is_refused() {
    let t = Tmp::new();
    let db = t.db();
    fs::create_dir_all(db.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink("/dev/null", &db).unwrap();
    assert_eq!(
        SqliteHistory::open(&db).err(),
        Some(HistoryError::Unavailable)
    );
}

#[test]
fn unix_socket_is_refused() {
    let t = Tmp::new();
    let db = t.db();
    fs::create_dir_all(db.parent().unwrap()).unwrap();
    let _listener = std::os::unix::net::UnixListener::bind(&db).unwrap();
    assert_eq!(
        SqliteHistory::open(&db).err(),
        Some(HistoryError::Unavailable)
    );
}

#[test]
fn regular_file_behind_a_symlink_opens() {
    let t = Tmp::new();
    let real = t.0.join("real.sqlite");
    drop(SqliteHistory::open(&real).unwrap());
    let db = t.db();
    fs::create_dir_all(db.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(&real, &db).unwrap();
    assert!(SqliteHistory::open(&db).is_ok());
}

#[test]
fn search_with_nul_and_double_space_finds_the_clean_title() {
    let tmp = Tmp::new();
    let mut h = SqliteHistory::open(&tmp.db()).unwrap();
    let a = url("https://example.com/a");
    h.record_visit(&a, VisitTime::from_millis(1)).unwrap();
    h.set_title(&a, &PageTitle::parse("Rust book").unwrap())
        .unwrap();
    let found = h.search(&query("Rust\u{0}  book"), 10).unwrap();
    assert_eq!(urls(&found), vec![a.as_str()]);
}
