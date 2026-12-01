# Local history: SQLite probes (epic #155, ADR-0008)

Environment: Docker container on WSL2 (`Linux 6.6.87.2-microsoft-standard-WSL2`), Debian, the container's ext4,
`umask 022`, uid 1000, on 2026-12-01. `rusqlite` 0.43.0, `libsqlite3-sys` 0.40.0, `bundled` feature (SQLite 3.54.1).
One run per case: durations are orders of magnitude for this environment, not measurements.

Probes (`.txt`: not repository code): `sonde-effacement.rs.txt`, `sonde-erreurs.rs.txt`. To replay them, in a
throwaway directory outside the repository: `cargo new probe`, dependency
`rusqlite = { version = "0.43.0", features = ["bundled"] }`, copy the probe into `src/main.rs`, `cargo build --release`.

## Erasure (H4, H5, H6, H7)

`probe <empty directory>`: a database of 10,001 rows including one witness URL, deletion, closing, then
`grep -rac witness-7f3a <case>`.

| Case | Witness `grep -c` | `LIKE` search | Deletion | Upsert | Files after closing |
|---|---|---|---|---|---|
| without `secure_delete`, one row | 1 | 1.6 ms | 4.3 ms | 4.2 ms | `history.sqlite` 600 |
| `secure_delete`, one row | **0** | 1.9 ms | 7.5 ms | 5.7 ms | `history.sqlite` 600 |
| `secure_delete`, everything | **0** | 2.4 ms | 15.3 ms | 5.6 ms | `history.sqlite` 600 |
| without `secure_delete`, everything | 2 | 1.6 ms | 7.8 ms | 7.8 ms | `history.sqlite` 600 |

Directory `0700` (`DirBuilder::mode`), file `0600` created empty (`OpenOptions::mode`, `create_new`) then opened by
SQLite without `SQLITE_OPEN_CREATE`.

## Damaged files (H8)

`probe garbage.sqlite ro.sqlite trunc.sqlite missing.sqlite`: open with `READ_WRITE | NO_MUTEX`, `secure_delete`,
read `user_version`, `CREATE TABLE IF NOT EXISTS`.

| File | `sqlite_error_code()` | File modified |
|---|---|---|
| 8 KiB of random bytes | `NotADatabase` | no (`sha256sum -c` OK) |
| valid database in `0400` | `ReadOnly` (on write) | — |
| database truncated to 3,000 bytes | `DatabaseCorrupt` | no |
| missing | `CannotOpen`; the message contains the path | not created |
