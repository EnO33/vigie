# ADR-0008 — Local history: `History` port, SQLite adapter, real deletion

- Status: proposed (accepted by the board on merge)
- Date: 2026-12-01; amended 2026-12-02 (#189, decision 10); amended 2026-12-03 (#294, H11b); amended 2026-12-05 (#170, decision 11; #400, decision 11 follow-up); amended 2026-12-06 (#323, H11; #477, H11b; #270, H11c and H11b citation)
- Epic: #155. Prerequisites: ADR-0001 (hexagon), ADR-0002 (typed errors), ADR-0005 (`PageEngine`
  port), ADR-0006 (interface ↔ core protocol), ADR-0007 (local configuration, message limit).

## Context

Epic #155 delivers the first persistent storage of browsing data: the local history. It sets the
location, the permissions, the deletion, and the behaviour towards a damaged file that skills (M4)
and spaces (M5) will reuse. The PO left the architect nine points: SQLite crate, real deletion,
credentials in `WebUrl`, location, concurrent instances, write thread, visit/title merging, command
limit, clock. Order from VISION.md: privacy > hostile web > secrets > robustness > performance >
replaceability.

## Facts verified at the source (2026-12-01)

Sources read in `/usr/local/cargo/registry/src/index.crates.io-1949cf8c6b5b557f/`. Probes:
`docs/knowledge/historique/` (Docker container on WSL2, the container's ext4, `umask 022`, non-root
uid; the timings hold for this environment only).

| # | Fact | Proof |
|---|---|---|
| H1 | `rusqlite` 0.43.0 published on 2026-11-15 (16 days), MIT, MSRV 1.89. It depends on `libsqlite3-sys` 0.40.0 (2026-11-11, MIT, MSRV 1.88), which embeds **SQLite 3.54.1** with the `bundled` feature. | `cargo info rusqlite`, `cargo info libsqlite3-sys`, crates.io API `created_at`; `libsqlite3-sys-0.40.0/sqlite3/sqlite3.h` l. 149 |
| H2 | The default feature `ffi-sqlite-wasm-rs` only enables `sqlite-wasm-rs` on `cfg(all(target_family = "wasm", target_os = "unknown"))`: on Linux, the compiled tree is `rusqlite → bitflags, fallible-iterator, fallible-streaming-iterator, hashlink (hashbrown, foldhash), libsqlite3-sys, smallvec`. | `rusqlite-0.43.0/Cargo.toml` l. 110-116 and 335-343; `cargo tree -e normal` of a throwaway crate |
| H3 | Licences of the tree: MIT, `MIT OR Apache-2.0`, Zlib (`foldhash`), all in `deny.toml`. No new duplicate version: `bitflags` 2.13.2, `hashbrown` 0.17.2, `smallvec` 1.16.6, `cc` 1.12.0, `pkg-config` 0.3.34 are already those of `Cargo.lock`. | `cargo metadata` of the throwaway crate; `Cargo.lock` |
| H4 | Without `PRAGMA secure_delete`, after `DELETE` (one row or all of them) and closing, the marker URL remains readable in the file (1 and 2 occurrences with `grep -c`). With `secure_delete = ON`: **0** in both cases, without `VACUUM`. | `sonde-effacement.rs.txt`, 10,001 rows |
| H5 | Costs measured on 10,001 rows: `LIKE … ESCAPE` search on address and title 1.5 to 2.4 ms; deleting one row 4.3 ms (7.5 ms with `secure_delete`); "clear all" 7.8 ms (15.3 ms with it); insert or update 4 to 8 ms (synchronous, `DELETE` journal). | same, one run per case |
| H6 | SQLite creates its files with `SQLITE_DEFAULT_FILE_PERMISSIONS` = `0644` (minus the umask), **but** the journal and the WAL take the permissions of the database file. A file created empty with `0600` by `OpenOptions::mode(0o600).create_new(true)` and then opened without `SQLITE_OPEN_CREATE` is a valid database that stays `0600`; `DirBuilder::mode(0o700)` gives a `0700` directory. | `sqlite3.c` l. 40821 and the comment of `findCreateFileMode`; probe |
| H7 | In the default journal mode (`DELETE`), no side file remains after closing: the directory only contains `history.sqlite`. | probe (`read_dir` after closing) |
| H8 | On opening without creation: random file → `ErrorCode::NotADatabase`; truncated database → `DatabaseCorrupt`; `0400` database → `ReadOnly` on the first write; missing file → `CannotOpen`. The damaged files are **unchanged** (`sha256sum -c`). The `Display` of `CannotOpen` **contains the path**: it must never be propagated. | `sonde-erreurs.rs.txt`; `libsqlite3-sys-0.40.0/src/error.rs` l. 17-92 |
| H9 | `url` 2.5.9 keeps `user:pass@` in `as_str()`; `set_username("")` and `set_password(None)` remove them and only fail without a host, a case excluded for `http`/`https`. `WebUrl` exposes no removal today. | `url-2.5.9/src/lib.rs` l. 1053-1095, 2205-2215, 2299-2305; `crates/vigie-domain/src/web_url.rs` |
| H10 | XDG Base Directory: `$XDG_DATA_HOME`, otherwise `$HOME/.local/share`; a relative path is invalid and ignored; a missing destination directory is created as `0700`. `$XDG_STATE_HOME` lists "history" among its examples, for data that is "not important or portable enough" for `$XDG_DATA_HOME`. | https://specifications.freedesktop.org/basedir/latest/ (read on 2026-12-01) |
| H11 | `UrlChanged` is only emitted for page views, from `WebView::uri()` (main frame) filtered by `policy::page_url` (hence `http`/`https`), and emitted on every main-frame commit (so it can repeat the current address on reload), deduplicated only for same-document changes (`UrlTracker::observe`). A main-frame commit of a non-`WebUrl` address (`about:blank`) emits `UrlCleared` instead (ADR-0005 §4): the tab goes blank and nothing is recorded. The interface view emits no `PageEvent`. | `crates/vigie-adapter-wry/src/engine.rs` (`UrlTracker::observe`, the `connect_load_changed` / `connect_uri_notify` / `connect_is_loading_notify` handlers in `build_view`); measured raw signal order for reload, same-address load and link click to the current page: `tests/x11.rs`, #184 |
| H11b | Known limits of the same-address visit (#184, #293), by design: WebKitGTK notifies an empty title at each load start, which becomes `TitleCleared` before `UrlChanged` (#293). A reload or a same-address commit therefore clears the **tab** title; the tab shows the host until the page sets a title again, and a document without a `<title>` (form POST to itself) leaves it on the host. The **history** keeps the last non-empty title (`TitleCleared` makes no `History` call). A fragment address (`/p#s`) entered again is a same-document change, hence not a visit. The tab keeps its title on a same-origin address change (fragment, `pushState`) and clears it on a cross-origin one (#477). Accepted limits, not measured (#477): a main-frame commit whose URI is not a `WebUrl` blanks the tab (fail-closed); a title notified before the commit of a back/forward-cache restore after a blank tab is dropped and the tab shows the host. | `crates/vigie-app/src/browse.rs` (`TitleCleared` arm), `crates/vigie-adapter-wry/src/engine.rs` (`UrlTracker::observe`), `crates/vigie-adapter-wry/src/policy.rs` (`title_event`), `crates/vigie-adapter-wry/tests/x11.rs` (empty title at load start) |
| H11c | **A failed load or reload records a visit** (accepted limit, #270; pinned, not changed). With the server stopped, WebKitGTK emits `load-failed`, then `Finished`, then commits its error page under the failing URI, so the adapter emits `UrlChanged` for that address: once for a reload (`LoadStarted, LoadFinished, LoadStarted, TitleCleared, UrlChanged, LoadFinished`), twice for a new address on a closed port (`LoadStarted, LoadFinished, UrlChanged, LoadStarted, UrlChanged, LoadFinished`). `Browser` then refreshes `last_visit` of that address. The row stays local (VISION.md principle 1), one address stays one row (§4). Filtering failed loads needs a new engine signal (`load-failed` to a new `PageEvent`), an architect decision. | `crates/vigie-adapter-wry/tests/x11.rs` (`failed_loads`, raw `load-changed` / `load-failed` log), #270 |
| H12 | `PageTitle` already removes control, bidi and invisible characters and caps at 512 `char`. | `crates/vigie-domain/src/page_title.rs` l. 5-60 |

Not verified: getting `SQLITE_FULL` through `PRAGMA max_page_count` (a lead for testing a full
disk); blocking between two processes (`DatabaseBusy`); startup cost with SQLite statically
linked. Each is established by the story that needs it.

## Decision

### 1. Crate: `rusqlite` 0.43.0, `bundled` feature, without the default features

- `rusqlite = { version = "0.43.0", default-features = false, features = ["bundled"] }` as a
  workspace dependency, used **only** by `vigie-adapter-sqlite`. Without `cache` (prepared
  statement cache, useless at this volume) nor `ffi-sqlite-wasm-rs` (H2). The allowlists of
  `vigie-domain` and `vigie-app` do not change: `cargo xtask arch` already checks it.
- `bundled` rather than the system library (3.46.1 in the image): the same SQLite everywhere
  (3.54.1), no `-dev` package at runtime, `secure_delete` behaviour proven on the shipped version
  (H4). Cost: compiling `sqlite3.c`, a bigger binary.
- Rejected alternatives: `sqlx` (asynchronous, a server driver, nothing to gain here); a JSON or
  TOML file (full rewrite on every visit, real deletion not guaranteed, linear search in Rust);
  `redb`/`sled` (no text search, real deletion not proven).

### 2. Domain: a history address never has credentials

- `vigie_domain::HistoryUrl`: a newtype built by `HistoryUrl::from_web_url(&WebUrl)`, which
  removes `user:pass@` (H9) and refuses an address longer than `AddressInput::MAX_LEN` bytes
  (`HistoryUrlError::TooLong`). `as_web_url()` returns it for reopening.
- `vigie_domain::VisitUrl`: a newtype wrapping a `HistoryUrl` without its fragment. The port
  accepts `VisitUrl` for writes (`record_visit`, `set_title`) and `HistoryUrl` for `remove`;
  both strip credentials, so an address with credentials cannot reach the disk (PO decision 3).
- Other domain types: `HistoryEntryId` (`from_raw(u64)`/`get()`, like `TabId`), `VisitTime`
  (milliseconds since the Unix epoch, `u64`), `HistoryQuery` (search text, at most
  `HistoryQuery::MAX_LEN` = 512 bytes, `Debug` without content, empty = "most recent"),
  `HistoryEntry { id, url: HistoryUrl, title: Option<PageTitle>, last_visit: VisitTime }`.
- A recorded visit has no fragment (PO decision, #172): `VisitUrl::new` removes it before
  the bound is measured; `HistoryUrl::from_web_url` keeps it so
  stored rows stay readable and removable.
- `Debug` of `HistoryUrl`: length only (rule of #130 applied from the start).

### 3. `History` port and `Clock` port in `vigie-app`

```rust
pub trait History {
    fn record_visit(&mut self, url: &VisitUrl, at: VisitTime) -> Result<(), HistoryError>;
    fn set_title(&mut self, url: &VisitUrl, title: &PageTitle) -> Result<(), HistoryError>;
    fn search(&self, query: &HistoryQuery, limit: usize) -> Result<Vec<HistoryEntry>, HistoryError>;
    fn remove(&mut self, id: HistoryEntryId, url: &HistoryUrl) -> Result<(), HistoryError>;
    fn clear(&mut self) -> Result<(), HistoryError>;
}
pub trait Clock { fn now(&self) -> VisitTime; }
```

`HistoryError { Unavailable, Corrupt, Incompatible, ReadOnly, Busy, DiskFull, NotFound }`:
`Copy`, no variant carries a path, an address or a query (H8). In-memory fakes
(`FakeHistory`, `FakeClock`) in `vigie-app` for tests.

### 4. One entry per address; the title follows

- **One row per `HistoryUrl`** (`UNIQUE` constraint), with the date of the last visit.
  `record_visit` inserts or updates the date; `set_title` updates the title of that address's row
  (no effect if it does not exist). Deleting "an entry" therefore erases every trace of the
  address, which is what the user expects (PO decision 5). The number of visits and their list are
  not kept (decision 2: the useful minimum).
- `Browser::on_page_event`: `UrlChanged(url)` → `record_visit(VisitUrl::new(url),
  clock.now())`; `TitleChanged(title)` → `set_title` on the tab's current address. A `pushState`
  is a `UrlChanged` like any other (same origin, H11); a late `pushState` (#70, #137) only
  refreshes a row. An address that is too long is not recorded, with no visible error.
- Clock going backwards: the given date is recorded as is; the order of the list may then be
  wrong, with no loss. A `SystemTime` earlier than the epoch gives `VisitTime(0)`.
  The system clock (`SystemClock`, ten lines) lives in `vigie-shell`, the composition root.

### 5. `vigie-adapter-sqlite` adapter

- **Location**: `$XDG_DATA_HOME/vigie/history.sqlite` if `XDG_DATA_HOME` is absolute, otherwise
  `$HOME/.local/share/vigie/history.sqlite`, otherwise no history. Pure function
  `data_path(xdg, home) -> Option<PathBuf>`, same shape as `config_path` (ADR-0007 §3).
  `XDG_STATE_HOME` is rejected despite its "history" example (H10): history is user data, which
  the user looks at and does not want to lose (PO decision 6), and skills and spaces (M4, M5) will
  go to the same place; a single data directory makes the deletion measurement simpler.
- **Permissions without a race**: directory created by `DirBuilder::new().recursive(true).mode(0o700)`;
  file created by `OpenOptions::new().write(true).create_new(true).mode(0o600)`, then opened by
  SQLite **without** `SQLITE_OPEN_CREATE` or `SQLITE_OPEN_URI` (`SQLITE_OPEN_READ_WRITE |
  SQLITE_OPEN_NO_MUTEX`). The journal inherits `0600` (H6). An existing directory or file is not
  modified (no `chmod` on user data); permissions that are too wide are reported as a warning in
  the log, without the path.
  **Amendment (#486).** SQLite cannot pass `O_NOCTTY` or `O_NONBLOCK` (`unixOpen` builds its flags
  from `O_RDONLY`/`O_RDWR`/`O_CREAT`/`O_EXCL` plus `O_LARGEFILE|O_NOFOLLOW`, and `robust_open` adds
  `O_CLOEXEC`; checked in the bundled SQLite 3.54.1), and it follows symlinks itself. `open` therefore
  calls `std::fs::metadata` (`stat`, which does not call a driver's `open`) after the `create_new`
  step and before SQLite opens the file, and refuses a non-regular path with `Unavailable`. A path
  swapped between the `stat` and the open can still be opened once; accepted, since the attacker
  must write to the `0700` data directory (same uid or root). A race-free variant (`O_PATH` plus
  `/proc/self/fd`, or a custom VFS) was rejected: it needs `/proc` or `unsafe`.
  "The attacker must write to the `0700` data directory" holds only for a directory Vigie
  created. An existing directory with broader permissions is only reported (`BroadPermissions`),
  never `chmod`ed, so for that user the threat model widens to whoever can write to that directory.
  **Hot journal (#495).** The journal `<db>-journal` gets no type check. A symlink is refused by
  SQLite (`O_NOFOLLOW` on every `unixOpen`). A FIFO or device is opened without `O_NONBLOCK` on any
  later transaction (`hasHotJournal` runs on every shared lock), so the history can hang or a device
  can be opened. Accepted under the same threat model; a check at open time would not hold for the
  whole session, and closing the gap needs a custom VFS (`unsafe`), already rejected.
- **Settings on every open**: `secure_delete = ON` (H4), `journal_mode` left at `DELETE`
  (H7; WAL would keep deleted pages in `-wal` until the checkpoint), `busy_timeout` of 100 ms,
  `foreign_keys` not applicable.
- **Schema**: `entry(id INTEGER PRIMARY KEY, url TEXT NOT NULL UNIQUE, title TEXT, last_visit
  INTEGER NOT NULL)`, index on `last_visit`, a Vigie-specific `PRAGMA application_id`,
  `PRAGMA user_version = 1`. Empty database (new file): schema created in a transaction. A
  database with another `application_id` or an unknown `user_version`: `Incompatible`, nothing is
  written.
- **Search**: `WHERE url LIKE ?1 ESCAPE '\' OR title LIKE ?1 ESCAPE '\' ORDER BY last_visit
  DESC, id DESC LIMIT ?2`, pattern `%<escaped query>%` where `\`, `%` and `_` are preceded by `\`.
  Always bound parameters, never SQL built with data. Case-insensitive for ASCII only (the `LIKE`
  rule), accepted.
- **Errors**: mapping by `ErrorCode` only (`NotADatabase`, `DatabaseCorrupt` → `Corrupt`;
  `ReadOnly`; `DatabaseBusy`, `DatabaseLocked` → `Busy`; `DiskFull`; the rest → `Unavailable`).
  The `rusqlite` message is never propagated or logged (H8).
- **Damaged file** (PO decision 6): never automatically recreated, renamed, truncated or deleted. Vigie starts
  without history and the interface shows « Historique indisponible : fichier endommagé ».
  The guided procedure (rename, start from scratch) is **not** delivered in this epic: the user
  moves the file themselves. It is decided in §11 (#170).
- **Concurrent instances**: no single-instance lock. SQLite's locking and `busy_timeout` are
  enough; beyond that, `Busy`, the visit is lost, browsing continues.

### 6. Synchronous writes in the event loop

Use cases call the port in the event loop, like the engine. A write costs 4 to 8 ms (H5), below
one frame at 60 Hz; a dedicated thread would add a channel, a clean shutdown and write ordering
for an unproven gain (rank 5 after rank 4). The measurement story sets the threshold:
**p95 of a record < 16 ms**; beyond it, an issue opens the move to a write thread.
The database is opened at startup; the list is only read when the history view is opened.

### 7. History failure: never fatal

`Browser` owns an `Option<Box<dyn History>>` and a `HistoryStatus { Enabled, Disabled,
Unavailable(HistoryError) }`. A port error during browsing does **not** make `on_page_event` fail:
it moves the status to `Unavailable` and is logged (without the address); the next successful
operation puts it back to `Enabled`. Setting `[history] enabled = false` (`Settings` port,
ADR-0007 §3): the shell does not open the adapter, so it creates neither directory nor file.

### 8. History view and protocol (amends ADR-0006 §2 and §3)

- The history view is a **panel of the existing interface view** (a « Historique » button that
  toggles the tab list), not a new view: a view costs ≈ +216 MB (ADR-0004).
- New `UiCommand`s: `HistorySearch(HistoryQuery)` (opens or refreshes the panel; empty query =
  most recent), `HistoryOpen(HistoryEntryId)`, `HistoryRemove(HistoryEntryId)`,
  `HistoryClear`, `HistoryClose`. Wire format: `{"cmd":"history_search","query":"…"}`,
  `{"cmd":"history_open","entry":"3"}`, etc., same rules (`deny_unknown_fields`, `MAX_MESSAGE_LEN`
  limit before parsing, a query longer than 512 bytes → `UiMessageError::QueryTooLong`, without
  the content).
- `HistoryOpen` and `HistoryRemove` only target **displayed** entries (the last result kept by
  `Browser`): a forged identifier gives `BrowseError::History(NotFound)` without calling the port
  or the engine. Opening happens in the active tab (PO decision 8), in a new tab if there is none,
  like `submit_address`.
- "Clear all" asks for a confirmation **in the interface** (a second click on a
  « Confirmer l'effacement » button); the core receives `HistoryClear` only after that.
- Projection: `Browser::history_view() -> Option<HistoryView>` with `HistoryView { status, rows, searched, query, recovery }` (`query`: the cleaned query, which `chrome.html` puts back in `#history-query` after a rebuild only while the user has not typed in the page, the `queryTouched` rule; `searched`: the query is non-empty after cleaning; the panel says « Aucun résultat. » when it is set, « Aucun historique. » otherwise, for an enabled panel with no rows),
  `HistoryRow { id, url: AddressText (at most 1,024 bytes), label }` where `label` is the title,
  otherwise the host. At most **200** rows (a `vigie-app` constant). The address is that of `url`
  (punycode host, non-ASCII percent-encoded); the title is already cleaned (H12). Rendered by
  `vigie.renderHistory(<json>)`, text set through `textContent` only (ADR-0006 §3).

**Amended (#100):** ids are decimal strings on the wire (`"entry":"3"`); a JSON number is refused (`UiMessageError::Malformed`). Non-canonical decimal strings (`"+3"`, `"007"`) stay accepted and decode to the same id as `"3"` / `"7"` (PO decision of #525); this holds for tab ids too.

### 9. Logging

No address, no title, no search query, no path in a log, a `Debug` or an error `Display`. The
shell logs the `Display` of `HistoryError`, which contains none of these.

### 10. A removal is conditioned on the address (amendment, #189)

Context: `id INTEGER PRIMARY KEY` without `AUTOINCREMENT` reuses the id of a deleted row when it
was the highest, and every id after a `clear` (H13). With concurrent instances (decision 5), a
panel can show an id that another instance deleted and then gave to another address; a
`HistoryRemove` would then delete an entry the user never selected.

Rule (PO, VISION.md principle 4): an id shown to the user never designates another entry, and a
removal never deletes an entry the user did not select, across `clear` and across instances.

- **Port**: `remove(id, url)` deletes the row only if **both** match:
  `DELETE FROM entry WHERE id = ?1 AND url = ?2`. Zero rows → `NotFound`. The `History` trait docs
  state the rule; `FakeHistory` follows it (it is the executable reference of the contract).
- **Core**: `Browser::remove_history_entry` takes the `url` of the **displayed** entry it already
  keeps (decision 8). No change to `UiCommand`, to the wire format or to the interface: the address
  never travels back from the web view.
- **Schema unchanged**, `user_version` stays `1`: no migration, and no file that an older Vigie
  would refuse as `Incompatible`.
- Why this is enough: one row per address (decision 4), so `(id, url)` is the entry the user saw.
  If the id was reused, the address differs → `NotFound`. If the same address came back under
  the same id, deleting it is what the user asked for ("every trace of the address").
- Rejected: `AUTOINCREMENT` + `user_version` 2. SQLite cannot add `AUTOINCREMENT` with
  `ALTER TABLE`: the table must be rebuilt (12-step procedure, H14); a v2 file opened by an older
  Vigie gives `Incompatible`, so history is lost on a downgrade; SQLite itself advises against
  `AUTOINCREMENT` when not strictly needed (H13). It protects the id, while the condition on the
  address protects the removal, which is what the PO rule asks for.

Related behaviour of the same use cases (same issue):

- `clear_history` without a port returns `Err(BrowseError::History(e))` with `e` the error of
  `Unavailable(e)`, and `HistoryError::Unavailable` when the status is `Disabled`: a file from an
  earlier session may exist, and the core never reports an erase that did not happen.
- `NotFound` on remove refreshes the panel (same query), then returns `Err(NotFound)`: the stale
  row disappears.
- A remove that succeeds and whose refresh then fails returns `Ok(())`: the removal happened; the
  refresh failure is shown by the status `Unavailable(e)` of the panel (decision 7).

Additional facts (read on 2026-12-02):

| # | Fact | Proof |
|---|---|---|
| H13 | Without `AUTOINCREMENT`, "ROWIDs from previously deleted rows might be reused". `AUTOINCREMENT` prevents it through `sqlite_sequence` and "should be avoided if not strictly needed". | https://www.sqlite.org/autoinc.html; reuse reproduced on SQLite 3.46.1 in #189 |
| H14 | `ALTER TABLE` supports rename, add/drop column and (3.53.0) `SET/DROP NOT NULL`; changing a `PRIMARY KEY` needs the 12-step table rebuild. | https://www.sqlite.org/lang_altertable.html |

Not verified: reuse on the bundled SQLite 3.54.1; the adapter test of the story establishes it.

### 11. Guided recovery from a damaged file (amendment, #170)

Context: §5 never touches a damaged file, and leaves the user to move it by hand. The PO decided
on 2026-12-04 (#170): when history is unavailable because the file is damaged, from another
application or of an unknown version, the panel offers « Repartir d'un historique vide ». After an
explicit confirmation, Vigie renames the file to `history.sqlite.damaged-<UTC date>` (a counter
if that name exists), then creates a new database. Vigie never deletes or overwrites the old
file, and nothing happens without the confirmation.

Additional facts (checked on 2026-12-05):

| # | Fact | Proof |
|---|---|---|
| H15 | On Linux, `std::fs::rename` **replaces** an existing destination; `std::fs::hard_link` onto an existing name fails with `ErrorKind::AlreadyExists` and leaves the destination unchanged. | probe with rustc 1.100.1 on overlayfs (not ext4): `hard_link onto existing: Err(AlreadyExists)`, `rename onto existing: Ok(())` and the destination's content replaced |
| H16 | The rollback journal is `<database name>-journal` in the same directory. A hot journal is rolled back into the database file before any read. Renaming a database without its journal is listed as a cause of corruption. | https://www.sqlite.org/lockingv3.html §4.1 and §6.0 (read on 2026-12-05) |
| H17 | `std::fs::hard_link` calls `linkat(AT_FDCWD, src, AT_FDCWD, dst, 0)`: without `AT_SYMLINK_FOLLOW`, a symlink source is linked **as a symlink**, its target untouched. A missing source fails with `ErrorKind::NotFound` (`ENOENT`). | probe with rustc 1.100.1 under `strace` on overlayfs, kernel 6.6 (#400): `linkat(…, 0) = 0`, `aside is_symlink=true`; `linkat(…missing…) = -1 ENOENT`, `kind=NotFound` |
| H18 | SQLite resolves symlinks in the database path before building the journal path, unless `SQLITE_OPEN_NOFOLLOW` is set; the adapter does not set it (`lib.rs:141`). The journal of a symlinked `history.sqlite` is `<target>-journal`, next to the target. | `libsqlite3-sys-0.40.0/sqlite3/sqlite3.c:47604-47633` (`appendOnePathElement`, `osReadlink`) and `:63807-63812` (`SQLITE_OK_SYMLINK`, `NOFOLLOW`) |
| H19 | `renameat2(RENAME_NOREPLACE)` renames one name atomically and fails if the destination exists; it fails with `EINVAL` when "the filesystem does not support one of the flags". `rustix` 1.1.6 (in `Cargo.lock`, transitive through `async-io`/`zbus`) exposes it as `fs::renameat_with` + `RenameFlags::NOREPLACE`. | https://man7.org/linux/man-pages/man2/renameat2.2.html (read on 2026-12-05); `rustix-1.1.6/src/fs/at.rs:302`, `src/backend/linux_raw/fs/types.rs:316`; `cargo tree -i rustix@1.1.6` |

Not verified: `hard_link` on file systems without hard links (FAT, some FUSE mounts); the error
kind there. The adapter maps every failure to `SetAside`, so the outcome is safe either way.

Decision:

- **Where.** The file operation belongs to the SQLite adapter: only it knows the path, the file
  name and the side files. The **decision** (when to offer, when to call, what to show) is an
  app use case. New port in `vigie-app`, next to `History`:

  ```rust
  pub trait HistoryRecovery {
      /// Sets the current file aside under a free name, then opens a new, empty history.
      fn set_aside_and_open(&mut self, at: VisitTime) -> Result<Recovered, RecoveryError>;
  }

  /// What recovery did with the old database file (`history.sqlite`).
  pub enum OldDatabase { SetAside, Missing }

  /// Successful recovery: the new, empty history and what happened to the old database.
  pub struct Recovered { pub history: Box<dyn History>, pub old_database: OldDatabase }

  // RecoveryError::Reopen { reason: HistoryError, old_database: OldDatabase }
  ```

  `OldDatabase::SetAside` if and only if the adapter made the database hard link (step 2). The
  `NotFound` arm, and a zero-length database (step 2), give `Missing`. On `SetAside` and `NamesExhausted` no original name was removed; on
  `Reopen`, `old_database` says whether the old file was set aside (#417). `Browser` uses it
  to keep the notes true: `Missing` never claims a kept file (#417).

  It is not a `History` method: when opening failed there is no `History` object to call. The
  shell builds the recovery object whenever history is enabled and `data_path` gives a path, and
  hands it to `Browser` (`Browser::with_history_recovery`). `Browser` stores its `Clock` as its
  own field, no longer inside the `history` tuple (`browse.rs:62`): the one clock serves both
  recording and recovery, and dropping the `History` does not drop it. `at` comes from that
  clock, so the date in the name is testable.

- **When it is offered.** Only while `HistoryStatus` is `Unavailable(Corrupt)` or
  `Unavailable(Incompatible)`, a recovery object exists and `RecoveryOffer` is not
  `Failed(Reopen { old_database: SetAside, .. })` (that state takes precedence: the new file is
  the one that failed, see the table). **Exception (#417, #425):** after
  `Failed(Reopen { old_database: Missing, .. })` nothing was set aside, so a retry puts no user
  data at risk and is offered whatever the status (for example `ReadOnly`). This stays true
  through later `Failed(SetAside)` and `Failed(NamesExhausted)`, which remove no original name,
  until a recovery succeeds or a reopen fails after setting the old file aside. The button's
  visibility (`RecoveryOffer::button_shown`) and the acceptance of `HistoryRecover` come from
  the same predicate (PO rule R2). Otherwise never for
  `Busy`, `ReadOnly`, `DiskFull` or `Unavailable` (setting the file aside would not fix them),
  never when history is disabled. This holds whether the error came at startup or during browsing.

- **Running session.** The recovery opens the new database **in the running session**: on
  success, `Browser` installs the returned `History`, the status becomes `Enabled` and the open
  panel is refreshed (empty). §5's "no history until the next start" applies to automatic
  behaviour; an explicit, confirmed user action is not a retry loop. Before calling the port,
  `Browser` drops its current `History`, if any, so no connection of this process stays on the
  old file. The consequence is accepted and written down: on `SetAside` or `NamesExhausted` that
  `History` is already gone, so if the `Corrupt` came from a single query while the file was
  still usable, recording stops for the rest of the session (the retry button stays, and the next
  start reopens the file).

- **No overwrite, by construction (H15).** `std::fs::rename` is not used. The adapter:
  1. computes `history.sqlite.damaged-YYYY-MM-DD` from `at` (UTC, proleptic Gregorian, pure
     function in the adapter, no new crate), then `….damaged-YYYY-MM-DD.2` up to `.99`;
  2. claims a name with `hard_link(current, candidate)`. A candidate is **free** only if none of
     `<candidate>`, `<candidate>-journal`, `<candidate>-wal`, `<candidate>-shm` exists
     (symlinks, dangling or not, count as existing), **whatever side files the source has**
     (PO decision, #405): a leftover `-journal` next to a set-aside copy would be rolled into it
     at its next open (H16). A taken candidate, or `AlreadyExists` from `hard_link` → next
     candidate; after `.99` → `NamesExhausted`. `NotFound` for the database (H17: the user
     already moved `history.sqlite` away, as §5 told them) → **nothing to set aside**: the
     candidate is kept for the side files only, no database link is made, `OldDatabase::Missing`
     is reported, and the procedure continues at step 3 (PO position, #400). A **zero-length
     regular file** under the database name (#443) holds no history (`sqlite3.c`
     `hasHotJournal`, `nPage==0`; `pagerOpenWalIfPresent` deletes a WAL next to a 0-page
     database), typically the empty file a failed `SqliteHistory::open` left behind. One
     `symlink_metadata` call decides: a regular file (a symlink never qualifies, H17) of length 0,
     whatever its mode or link count. It is not linked, it uses no `.damaged` name, the result is
     `OldDatabase::Missing`, and step 4 removes it. Privacy: such a file is never reused in
     place, so the new history is always a new inode, `0600` (umask aside), with one name; another
     hard link to the empty inode keeps it, nothing is lost. This also covers filesystems without
     Unix modes (vfat, drvfs) and a umask-reduced leftover (it is removed, no name is used). A
     symlink, a directory or a FIFO is set aside as before. Side files are still set aside under
     a candidate (step 3). Accepted limits: a non-empty file owned by another user
     (`protected_hardlinks`) or immutable cannot be linked, so the result is `SetAside`; and a
     race between the stat and the removal with another instance's first initialisation (its
     visits go to an unlinked inode for that session; the "Concurrent instances" class, no
     visit of a previous session is lost). Rejected: removing the file in `SqliteHistory::open`
     after a failed open, because that is automatic and frequent, and a second instance may have
     initialised the file meanwhile. When no database and no side file exist, the result is
     `Missing` without searching for a name. Any other error →
     `SetAside`;
  3. links each side file that exists (`-journal`, `-wal`, `-shm`) to `<candidate>-journal`
     etc., so the set-aside database keeps its journal (H16). When the database was missing,
     this still preserves an orphan journal of the moved file: without it, the new, empty
     database would delete it (step 4, `hasHotJournal`), and the user may need it to put the
     moved file back. A name that appears after the freeness check (including a
     `<candidate>-journal` created by someone else) → the adapter removes **this candidate's**
     links and tries the next candidate (#410, #430). Any other link failure → the adapter
     removes the links **it created**, `SetAside`: no original name is removed. Both rollbacks are
     subject to the **rollback guard** below;
  4. only then removes the original names, **the database first**, then the side files. A
     failure removing the database (other than `NotFound`) → remove the links it created,
     under the rollback guard, `Err(SetAside)`. `NotFound` here counts as success (#430): every
     present name is already linked under the candidate, so step 4 goes on and the result is
     `Ok(OldDatabase::SetAside)`. When the database was missing (step 2),
     there is nothing to remove for it. A zero-length database (step 2) is removed here, before
     the side files; a failure other than `NotFound` → remove the side links made here (not
     guarded: nothing links the database), `Err(SetAside)`, and the originals stay in place. After
     the database is gone, a failure removing a side file is ignored: the content is already
     linked under the candidate name, and SQLite treats an orphan journal of an empty
     (0-page) database as not hot and deletes it (`sqlite3.c`, `hasHotJournal`: `nPage==0 &&
     !jrnlOpen`). Not verified for `-wal` and `-shm`, which the default journal mode does not
     create. A crash between the two removals therefore never leaves `history.sqlite` as a
     second name of the set-aside inode. A crash **between step 2 and the database removal of
     step 4** does: `history.sqlite` and `….damaged-<date>` are then two names of one inode
     (the H16 case). The next start opens `history.sqlite`, finds it damaged and offers the
     recovery again; that recovery links the same inode to the next free name (`.2`) and
     removes `history.sqlite`. The procedure then ends with **two** set-aside names for one
     inode, and the same for its side files. Accepted: both are set-aside copies that Vigie
     never opens, nothing is lost, the user may delete either. A dev/ino comparison against
     existing `.damaged-*` files is not built (rare crash window, extra code for no data
     gain);
  5. calls `SqliteHistory::open(path)`, which creates the new `0600` file with a single name (§5).
  The set-aside file keeps its inode, content and mode; it ends with a single name, so the
  "do not link SQLite files" advice (H16) holds once the procedure ends. Without a concurrent
  instance or a crash inside the procedure (step 4), that is.

  **Rollback guard (#444; PO position in #444).** When "nothing has moved" and "never destroy
  user data" conflict, the second wins: a rollback never removes the last name of the old
  database. Before any rollback that would remove the database link (steps 3 and 4), the
  adapter compares `(dev, ino)` from `symlink_metadata` of `history.sqlite` and of the
  database link (a symlink is compared as a symlink, H17):
  1. **Same inode**: `history.sqlite` is still a name of the old database. The rollback runs
     as described (all links of this candidate removed; next candidate on a late name, or
     `SetAside`).
  2. **Different inode, `history.sqlite` missing, or any stat error**: someone else removed or
     replaced `history.sqlite`, and the database link may be the only name of the old inode.
     The adapter **removes no original name and no link of this candidate**: it keeps the
     database link **and** the side links already made on it (they belong to that database,
     H16), does not link the remaining side files, does not try the next candidate (the
     database is already on this one) and returns `Err(SetAside)`. `reopen` is not called, so
     no new 0-page database is created by this call. The `Failed(SetAside)` message
     (« rien n'a été modifié ») stays: Vigie removed no original name; the extra `.damaged`
     name is the leftover the PO accepts (#444).

  Consequences of case 2, accepted (nothing is deleted by the rollback itself):
  - **Retry, `history.sqlite` missing.** The retry finds no database and links the remaining
    side files under the next candidate (step 2, `Missing`), then opens a new history. The side
    files of one database may end on two candidate names; the user can put the unit together
    by hand.
  - **Retry, `history.sqlite` replaced** by another file B. The retry takes B as the database
    and `link_all` pairs it with the old database's remaining side files (for example the
    original `-journal`) under the next candidate, then step 4 removes the originals. Opening
    that copy rolls the old journal into B (H16): a corrupt copy. If B is a zero-length
    file, step 2 removes it (`Missing`) and the old journal is linked under the candidate. This is the "Concurrent instances" class; the guard protects the old database,
    not the units around it.
  - **Restart instead of retry** (not verified end to end; the deletion rule is read in
    SQLite). With `history.sqlite` missing, an original `history.sqlite-journal` stays under
    its name. `SqliteHistory::open` then creates a 0-page database (`create_new`,
    `lib.rs:132-140`), and SQLite deletes a journal found next to a 0-page database
    (`hasHotJournal`, `sqlite3.c`: `nPage==0 && !jrnlOpen` → `sqlite3OsDelete`). The guard's
    protection of that journal lasts only for the session; after a restart it is lost, and
    the kept `.damaged` copy lacks it.
  - A `<candidate>-journal` created by someone else (AlreadyExists case) may sit next to the
    kept database link. Step 2 refuses exactly that case, because a foreign journal is rolled
    into the copy at its next open (#405): the copy can be corrupted when the user opens it.
  - The `Missing` rollback (no database link) is not guarded: an orphan `-journal` link can be
    the last name if another actor removed the original. Same concurrent class.

  A side link is not guarded on its own. When `history.sqlite` is still the old inode, an
  original side file that vanished was most likely removed by SQLite (commit or rollback; not
  verified: `Browser` drops its connection before recovery, so only another process could
  otherwise remove it), so its copy is not needed. The guard only applies when the database
  link was made (`OldDatabase::SetAside`). Accepted window: the comparison and the removal are
  two system calls, so a removal of `history.sqlite` between them still loses the old inode;
  this falls under "Concurrent instances" below (no lock, §5). Rejected: guarding on
  `name_taken(history.sqlite)` alone, because a file renamed over `history.sqlite` makes the
  name taken while the database link is the last name of the old inode.

  **`history.sqlite` is a symlink.** Step 2 links the symlink itself (H17): the set-aside name
  is a symlink to the same target, step 4 removes the symlink `history.sqlite`, step 5 creates
  a regular `0600` file in its place. The target and its journal (next to the target, H18) are
  neither moved nor modified; the set-aside symlink still resolves to them, and SQLite pairs
  them again on open. Nothing is lost, nothing is overwritten. Accepted as is; no
  `SQLITE_OPEN_NOFOLLOW` (it would turn a user's deliberate symlink into a startup failure).

- **Errors** (in `vigie-app`, `Copy`, no path, no name):

  ```rust
  pub enum RecoveryError {
      /// The file could not be set aside; no original name was removed.
      SetAside,
      /// `.damaged-<date>` up to `.99` all exist.
      NamesExhausted,
      /// The new database could not be opened; `old_database` says whether the old file was
      /// set aside (#417).
      Reopen { reason: HistoryError, old_database: OldDatabase },
  }

  pub enum OldDatabase { SetAside, Missing }
  ```

  `set_aside_and_open` returns `Recovered { history, old_database }` on success.

  `BrowseError` gains `Recovery(#[from] RecoveryError)` and `RecoveryNotOffered` (command
  received while not offered: no port call, nothing changes).

- **Interface and protocol** (amends §8). New `UiCommand::HistoryRecover`, wire
  `{"cmd":"history_recover"}`, no field (`deny_unknown_fields`). The confirmation is in the
  interface, like "clear all": a first click on « Repartir d'un historique vide » shows
  « Confirmer : mettre l'ancien fichier de côté » (or « Confirmer : ouvrir un nouvel historique » in
  the `reopen_new` state, PO decision #424) with a short explanation (the old file stays
  next to the new one, nothing is deleted); the core receives `HistoryRecover` only after the
  second click. `HistoryView` gains `recovery: RecoveryOffer` with
  `RecoveryOffer { Hidden, Offered, Failed(RecoveryError), Recovered(OldDatabase) }` (one enum for the
  button, the failure and the one-time success message; no separate marker). Clearing
  (amended by #400):
  - `Failed(SetAside)` and `Failed(NamesExhausted)` are cleared by the next command that
    reaches the history (visit, search, title update, removal, clear) or by a new
    `HistoryRecover`;
  - `Recovered` is cleared only by a visit that reaches the history, a removal or a clear,
    never by a search or a title update (PO decision, #402): the note that an old copy stays on disk must stay until
    the user does something with the new history;
  - `Failed(Reopen { old_database: SetAside, .. })` is **never** cleared by those commands: it
    lasts until the status changes (next start), because it is what keeps the button hidden;
    `HistoryRecover` is refused (`RecoveryNotOffered`) while it holds;
  - `Failed(Reopen { old_database: Missing, .. })` also survives a search (the panel sends one
    per keystroke) so the retry stays offered; `HistoryRecover` calls the port again.

  What the panel shows:

  | State | Message | Button |
  |---|---|---|
  | `Offered` | the existing unavailable message | « Repartir d'un historique vide » |
  | `Failed(SetAside)` | « Impossible de mettre l'ancien historique de côté ; rien n'a été modifié. » | shown (retry) |
  | `Failed(NamesExhausted)` | « Trop d'anciens historiques mis de côté : déplacez-en puis réessayez. » | shown (retry) |
  | `Failed(Reopen { SetAside, e })` (wire `reopen`) | « Ancien historique mis de côté ; nouvel historique indisponible : » + `Display` of `e` | hidden |
  | `Failed(Reopen { Missing, e })` (wire `reopen_new`) | « Nouvel historique indisponible : » + `Display` of `e` | shown (retry) |
  | `Recovered(Missing)` (wire `recovered_new`) | « Nouvel historique créé. » (says nothing about a kept file) | hidden |
  | `Recovered(SetAside)` (wire `recovered`) | status `Enabled`, empty list, « Nouvel historique créé ; l'ancien fichier est conservé à côté (il contient encore vos anciennes adresses : supprimez-le vous-même si vous n'en avez plus besoin). » once | hidden |

  After `Reopen { reason, .. }` the status is `Unavailable(reason)`; after `SetAside` the button is hidden: the old data is
  already safe, a retry would only show « Nouvel historique créé. » without the note about the
  kept file, and the next start opens the new file normally (accepted limit, #443).

- **Logging.** The shell logs one line per attempt: `history recovery: ok`, or the `Display` of
  `RecoveryError`; never the path or the chosen name. After a successful recovery, the shell
  also logs the `BroadPermissions::check` warning, as after the startup open (§5): the
  directory may still be too broad (#400).

- **Parent directory renamed during recovery** (#443): `NotFound` on the database removal counts as
  success; the renamed directory holds both `history.sqlite` and the `.damaged` link (two names of
  one inode), nothing is lost, `SqliteHistory::open` recreates the directory. The note « conservé
  à côté » is wrong only in place. Accepted.
- **Concurrent instances (§5): accepted, with a real risk.** SQLite builds the journal path once,
  at open time, from the path it opened (`libsqlite3-sys-0.40.0/sqlite3/sqlite3.c:63924-63928`,
  `pPager->zJournal` = path + `-journal`, the version in `Cargo.lock`). Another instance that had
  the old file open therefore keeps using `history.sqlite-journal`, which after recovery is the
  journal path of the **new** database. Consequences:
  - if that instance crashes mid-transaction, its hot journal sits next to the new database and
    is rolled back into it once it has pages: the new database is corrupted;
  - a commit by either instance can delete the other's live journal (POSIX locks are on
    different inodes and protect nothing);
  - step 3 may link a live (not hot) journal of the other instance; after its commit, the
    set-aside copy looks hot and a later open rolls stale pages over committed ones;
  - two instances recovering at once: both can claim a name, and the second step 4 removes the
    **first** one's new `history.sqlite`, losing that session's visits.
  A mitigation (compare dev/ino before each `remove`, refuse while a non-hot `-journal` exists)
  is built only for the rollback (#444, rollback guard); the forward removal in step 4 is not: it follows the §5 choice of **no single-instance lock**. The recovery is an
  explicit user action on an already damaged file, with a second Vigie running at the same
  time; the worst outcome is a lost or corrupt history, never the browsing itself. Revisit if
  §5 gains a lock.

Rejected:
- `rename` after an existence check: a race between the check and the rename can overwrite
  (H15).
- Renaming the database alone: a hot journal would be rolled back into the **new** database or
  lost for the old one (H16).
- Recovering only at the next start: the user would confirm, see nothing happen, and have to
  restart; the gain (no reopen code) is small, since `SqliteHistory::open` is reused as is.
- A method on `History`: no object exists when opening failed.
- `renameat2(RENAME_NOREPLACE)` through `rustix` (H19, #400). It is atomic for **one** name,
  but the procedure moves up to four (database and side files): a crash between two renames
  leaves the database moved and its journal under the old name, where the new, empty database
  deletes it (step 4), which hard links avoid by creating every copy before removing any
  original. It also fails with `EINVAL` on file systems without the flag, so a `hard_link`
  fallback would be needed anyway (two code paths), and it would make `rustix` a direct
  dependency for no gain in safety.

## Consequences

- New crate `vigie-adapter-sqlite` (depends on `vigie-app` and `vigie-domain`, allowed for an
  adapter); new workspace dependency `rusqlite`. Longer compilation time (`sqlite3.c`).
- The domain gains a `history` module; `WebUrl` keeps its public API.
- `Settings` gains `history_enabled()`; `config.toml` gains a `[history]` section.
- Real deletion costs about twice the deletion time (H5), accepted (decision 5).
- Accepted limitations: `grep` applies to the files; blocks freed by the file system (a deleted
  journal) may keep data on the physical disk, out of reach of an application (the OS disk
  encryption covers them, decision 7). The list has no pagination: beyond 200 results, the user
  refines the search.
- Privacy: the `history.sqlite.damaged-*` files keep the full URLs and titles, and « Effacer
  tout » (§8) does not touch them. The success message says so; deleting them stays the user's
  action.
- Follow-ups outside the epic: a guided procedure to recover a damaged file (decided in §11,
  #170); a write thread if the measurement exceeds 16 ms.
