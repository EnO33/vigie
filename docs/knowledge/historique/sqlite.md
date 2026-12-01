# Historique local : sondes SQLite (epic #155, ADR-0008)

Environnement : conteneur Docker sur WSL2 (`Linux 6.6.87.2-microsoft-standard-WSL2`), Debian, ext4 du conteneur,
`umask 022`, uid 1000, le 2026-12-01. `rusqlite` 0.43.0, `libsqlite3-sys` 0.40.0, feature `bundled` (SQLite 3.54.1).
Un essai par cas : les durées sont des ordres de grandeur pour cet environnement, pas des mesures.

Sondes (`.txt` : pas du code du dépôt) : `sonde-effacement.rs.txt`, `sonde-erreurs.rs.txt`. Pour les rejouer, dans un
répertoire jetable hors du dépôt : `cargo new probe`, dépendance
`rusqlite = { version = "0.43.0", features = ["bundled"] }`, copier la sonde dans `src/main.rs`, `cargo build --release`.

## Effacement (H4, H5, H6, H7)

`probe <répertoire vide>` : base de 10 001 lignes dont une URL témoin, suppression, fermeture, puis
`grep -rac witness-7f3a <cas>`.

| Cas | `grep -c` témoin | Recherche `LIKE` | Suppression | Upsert | Fichiers après fermeture |
|---|---|---|---|---|---|
| sans `secure_delete`, une ligne | 1 | 1,6 ms | 4,3 ms | 4,2 ms | `history.sqlite` 600 |
| `secure_delete`, une ligne | **0** | 1,9 ms | 7,5 ms | 5,7 ms | `history.sqlite` 600 |
| `secure_delete`, tout | **0** | 2,4 ms | 15,3 ms | 5,6 ms | `history.sqlite` 600 |
| sans `secure_delete`, tout | 2 | 1,6 ms | 7,8 ms | 7,8 ms | `history.sqlite` 600 |

Répertoire `0700` (`DirBuilder::mode`), fichier `0600` créé vide (`OpenOptions::mode`, `create_new`) puis ouvert par
SQLite sans `SQLITE_OPEN_CREATE`.

## Fichiers abîmés (H8)

`probe garbage.sqlite ro.sqlite trunc.sqlite missing.sqlite` : ouverture `READ_WRITE | NO_MUTEX`, `secure_delete`,
lecture de `user_version`, `CREATE TABLE IF NOT EXISTS`.

| Fichier | `sqlite_error_code()` | Fichier modifié |
|---|---|---|
| 8 Kio aléatoires | `NotADatabase` | non (`sha256sum -c` OK) |
| base valide en `0400` | `ReadOnly` (à l'écriture) | — |
| base tronquée à 3 000 octets | `DatabaseCorrupt` | non |
| absent | `CannotOpen` ; le message contient le chemin | non créé |
