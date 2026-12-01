# ADR-0008 — Historique local : port `History`, adaptateur SQLite, effacement réel

- Statut : proposé (accepté au merge par le board)
- Date : 2026-12-01
- Epic : #155. Prérequis : ADR-0001 (hexagone), ADR-0002 (erreurs typées), ADR-0005 (port
  `PageEngine`), ADR-0006 (protocole interface ↔ cœur), ADR-0007 (configuration locale, borne des
  messages).

## Contexte

L'epic #155 livre le premier stockage persistant de données de navigation : l'historique local.
Il fixe l'emplacement, les droits, l'effacement et la conduite face à un fichier abîmé que
reprendront les skills (M4) et les espaces (M5). Le PO a laissé à l'architecte neuf points :
crate SQLite, effacement réel, identifiants dans `WebUrl`, emplacement, instances concurrentes,
fil d'écriture, fusion visite/titre, borne des commandes, horloge. Ordre de VISION.md :
confidentialité > web hostile > secrets > robustesse > performance > remplaçabilité.

## Faits vérifiés à la source (2026-12-01)

Sources lues dans `/usr/local/cargo/registry/src/index.crates.io-1949cf8c6b5b557f/`. Sondes :
`docs/knowledge/historique/` (conteneur Docker sur WSL2, ext4 du conteneur, `umask 022`, uid non
root ; les durées valent pour cet environnement seulement).

| # | Fait | Preuve |
|---|---|---|
| H1 | `rusqlite` 0.43.0 publié le 2026-11-15 (16 jours), MIT, MSRV 1.89. Il dépend de `libsqlite3-sys` 0.40.0 (2026-11-11, MIT, MSRV 1.88), qui embarque **SQLite 3.54.1** avec la feature `bundled`. | `cargo info rusqlite`, `cargo info libsqlite3-sys`, API crates.io `created_at` ; `libsqlite3-sys-0.40.0/sqlite3/sqlite3.h` l. 149 |
| H2 | La feature par défaut `ffi-sqlite-wasm-rs` n'active `sqlite-wasm-rs` que sur `cfg(all(target_family = "wasm", target_os = "unknown"))` : sur Linux, l'arbre compilé est `rusqlite → bitflags, fallible-iterator, fallible-streaming-iterator, hashlink (hashbrown, foldhash), libsqlite3-sys, smallvec`. | `rusqlite-0.43.0/Cargo.toml` l. 110-116 et 335-343 ; `cargo tree -e normal` d'une crate jetable |
| H3 | Licences de l'arbre : MIT, `MIT OR Apache-2.0`, Zlib (`foldhash`), toutes dans `deny.toml`. Aucune nouvelle version en double : `bitflags` 2.13.2, `hashbrown` 0.17.2, `smallvec` 1.16.6, `cc` 1.12.0, `pkg-config` 0.3.34 sont déjà ceux de `Cargo.lock`. | `cargo metadata` de la crate jetable ; `Cargo.lock` |
| H4 | Sans `PRAGMA secure_delete`, après `DELETE` (une ligne ou toutes) et fermeture, l'URL témoin reste lisible dans le fichier (1 et 2 occurrences `grep -c`). Avec `secure_delete = ON` : **0** dans les deux cas, sans `VACUUM`. | `sonde-effacement.rs.txt`, 10 001 lignes |
| H5 | Coûts mesurés sur 10 001 lignes : recherche `LIKE … ESCAPE` sur adresse et titre 1,5 à 2,4 ms ; suppression d'une ligne 4,3 ms (7,5 ms avec `secure_delete`) ; « tout effacer » 7,8 ms (15,3 ms avec) ; insertion ou mise à jour 4 à 8 ms (synchrone, journal `DELETE`). | idem, un essai par cas |
| H6 | SQLite crée ses fichiers en `SQLITE_DEFAULT_FILE_PERMISSIONS` = `0644` (moins l'umask), **mais** le journal et le WAL reprennent les droits du fichier de base. Un fichier créé vide en `0600` par `OpenOptions::mode(0o600).create_new(true)` puis ouvert sans `SQLITE_OPEN_CREATE` est une base valide, restée `0600` ; `DirBuilder::mode(0o700)` donne un répertoire `0700`. | `sqlite3.c` l. 40821 et commentaire de `findCreateFileMode` ; sonde |
| H7 | En mode de journal par défaut (`DELETE`), aucun fichier annexe ne subsiste après fermeture : le répertoire ne contient que `history.sqlite`. | sonde (`read_dir` après fermeture) |
| H8 | À l'ouverture sans création : fichier aléatoire → `ErrorCode::NotADatabase` ; base tronquée → `DatabaseCorrupt` ; base `0400` → `ReadOnly` à la première écriture ; fichier absent → `CannotOpen`. Les fichiers abîmés sont **inchangés** (`sha256sum -c`). Le `Display` de `CannotOpen` **contient le chemin** : il ne doit jamais être propagé. | `sonde-erreurs.rs.txt` ; `libsqlite3-sys-0.40.0/src/error.rs` l. 17-92 |
| H9 | `url` 2.5.9 conserve `user:pass@` dans `as_str()` ; `set_username("")` et `set_password(None)` les retirent et n'échouent que sans hôte, cas exclu pour `http`/`https`. `WebUrl` n'expose aucun retrait aujourd'hui. | `url-2.5.9/src/lib.rs` l. 1053-1095, 2205-2215, 2299-2305 ; `crates/vigie-domain/src/web_url.rs` |
| H10 | XDG Base Directory : `$XDG_DATA_HOME`, à défaut `$HOME/.local/share` ; un chemin relatif est invalide et ignoré ; un répertoire de destination absent est créé en `0700`. `$XDG_STATE_HOME` cite « history » parmi ses exemples, pour des données « pas assez importantes ou portables » pour `$XDG_DATA_HOME`. | https://specifications.freedesktop.org/basedir/latest/ (lu le 2026-12-01) |
| H11 | `UrlChanged` n'est émis que pour les vues de page, à partir de `WebView::uri()` (cadre principal) filtré par `policy::page_url` (donc `http`/`https`), et dédoublonné (`UrlTracker::observe`). La vue d'interface n'émet aucun `PageEvent`. | `crates/vigie-adapter-wry/src/engine.rs` l. 47-66 et 160-205 |
| H12 | `PageTitle` retire déjà contrôles, bidi et invisibles et borne à 512 `char`. | `crates/vigie-domain/src/page_title.rs` l. 5-60 |

Non vérifié : obtenir `SQLITE_FULL` par `PRAGMA max_page_count` (piste de test du disque plein) ;
blocage à deux processus (`DatabaseBusy`) ; coût du démarrage avec SQLite lié statiquement. Chacun
est établi par la story qui en a besoin.

## Décision

### 1. Crate : `rusqlite` 0.43.0, feature `bundled`, sans les features par défaut

- `rusqlite = { version = "0.43.0", default-features = false, features = ["bundled"] }` en
  dépendance de workspace, utilisée **seulement** par `vigie-adapter-sqlite`. Sans `cache` (cache
  d'instructions préparées, inutile à ce volume) ni `ffi-sqlite-wasm-rs` (H2). Les listes blanches
  de `vigie-domain` et `vigie-app` ne changent pas : `cargo xtask arch` le vérifie déjà.
- `bundled` plutôt que la bibliothèque système (3.46.1 dans l'image) : même SQLite partout
  (3.54.1), aucun paquet `-dev` à l'exécution, comportement de `secure_delete` prouvé sur la
  version livrée (H4). Coût : compilation de `sqlite3.c`, binaire plus gros.
- Alternatives écartées : `sqlx` (asynchrone, pilote d'un serveur, rien à gagner ici) ; fichier
  JSON ou TOML (réécriture complète à chaque visite, effacement réel non garanti, recherche
  linéaire en Rust) ; `redb`/`sled` (pas de recherche textuelle, effacement réel non prouvé).

### 2. Domaine : l'adresse d'historique n'a jamais d'identifiants

- `vigie_domain::HistoryUrl` : newtype construit par `HistoryUrl::from_web_url(&WebUrl)`, qui
  retire `user:pass@` (H9) et refuse une adresse de plus de `AddressInput::MAX_LEN` octets
  (`HistoryUrlError::TooLong`). C'est le seul type d'adresse accepté par le port : une adresse avec
  identifiants ne peut pas atteindre le disque (décision 3 du PO). `as_web_url()` la rend pour la
  réouverture.
- Autres types du domaine : `HistoryEntryId` (`from_raw(u64)`/`get()`, comme `TabId`), `VisitTime`
  (millisecondes depuis l'époque Unix, `u64`), `HistoryQuery` (texte de recherche, au plus
  `HistoryQuery::MAX_LEN` = 512 octets, `Debug` sans contenu, vide = « les plus récentes »),
  `HistoryEntry { id, url: HistoryUrl, title: Option<PageTitle>, last_visit: VisitTime }`.
- `Debug` de `HistoryUrl` : longueur seulement (règle de #130 appliquée d'emblée).

### 3. Port `History` et port `Clock` dans `vigie-app`

```rust
pub trait History {
    fn record_visit(&mut self, url: &HistoryUrl, at: VisitTime) -> Result<(), HistoryError>;
    fn set_title(&mut self, url: &HistoryUrl, title: &PageTitle) -> Result<(), HistoryError>;
    fn search(&self, query: &HistoryQuery, limit: usize) -> Result<Vec<HistoryEntry>, HistoryError>;
    fn remove(&mut self, id: HistoryEntryId) -> Result<(), HistoryError>;
    fn clear(&mut self) -> Result<(), HistoryError>;
}
pub trait Clock { fn now(&self) -> VisitTime; }
```

`HistoryError { Unavailable, Corrupt, Incompatible, ReadOnly, Busy, DiskFull, NotFound }` :
`Copy`, aucune variante ne porte de chemin, d'adresse ni de requête (H8). Fakes en mémoire
(`FakeHistory`, `FakeClock`) dans `vigie-app` pour les tests.

### 4. Une entrée par adresse ; le titre suit

- **Une ligne par `HistoryUrl`** (contrainte `UNIQUE`), avec la date de la dernière visite.
  `record_visit` insère ou met à jour la date ; `set_title` met à jour le titre de la ligne de
  cette adresse (sans effet si elle n'existe pas). Supprimer « une entrée » efface donc toute trace
  de l'adresse, ce que l'utilisateur attend (décision 5 du PO). Le nombre de visites et leur liste
  ne sont pas gardés (décision 2 : le minimum utile).
- `Browser::on_page_event` : `UrlChanged(url)` → `record_visit(HistoryUrl::from_web_url(url),
  clock.now())` ; `TitleChanged(title)` → `set_title` sur l'adresse courante de l'onglet. Un
  `pushState` est une `UrlChanged` comme une autre (même origine, H11) ; un `pushState` tardif
  (#70, #137) ne fait que rafraîchir une ligne. Une adresse trop longue n'est pas enregistrée, sans
  erreur visible.
- Horloge qui recule : la date fournie est enregistrée telle quelle ; l'ordre de la liste peut
  alors être faux, sans perte. Une `SystemTime` antérieure à l'époque donne `VisitTime(0)`.
  L'horloge système (`SystemClock`, dix lignes) vit dans `vigie-shell`, racine de composition.

### 5. Adaptateur `vigie-adapter-sqlite`

- **Emplacement** : `$XDG_DATA_HOME/vigie/history.sqlite` si `XDG_DATA_HOME` est absolu, sinon
  `$HOME/.local/share/vigie/history.sqlite`, sinon pas d'historique. Fonction pure
  `data_path(xdg, home) -> Option<PathBuf>`, même forme que `config_path` (ADR-0007 §3).
  `XDG_STATE_HOME` est écarté malgré son exemple « history » (H10) : l'historique est une donnée de
  l'utilisateur, qu'il consulte et ne veut pas perdre (décision 6 du PO), et les skills et espaces
  (M4, M5) iront au même endroit ; un seul répertoire de données simplifie la mesure d'effacement.
- **Droits sans course** : répertoire créé par `DirBuilder::new().recursive(true).mode(0o700)` ;
  fichier créé par `OpenOptions::new().write(true).create_new(true).mode(0o600)`, puis ouvert par
  SQLite **sans** `SQLITE_OPEN_CREATE` ni `SQLITE_OPEN_URI` (`SQLITE_OPEN_READ_WRITE |
  SQLITE_OPEN_NO_MUTEX`). Journal hérité en `0600` (H6). Un répertoire ou un fichier existant n'est
  pas modifié (pas de `chmod` sur une donnée de l'utilisateur) ; ses droits trop larges sont
  signalés comme avertissement dans le journal, sans chemin.
- **Réglages à chaque ouverture** : `secure_delete = ON` (H4), `journal_mode` laissé à `DELETE`
  (H7 ; le WAL garderait des pages effacées dans `-wal` jusqu'au point de contrôle), `busy_timeout`
  de 100 ms, `foreign_keys` sans objet.
- **Schéma** : `entry(id INTEGER PRIMARY KEY, url TEXT NOT NULL UNIQUE, title TEXT, last_visit
  INTEGER NOT NULL)`, index sur `last_visit`, `PRAGMA application_id` propre à Vigie,
  `PRAGMA user_version = 1`. Base vide (fichier neuf) : schéma créé dans une transaction. Base
  d'un autre `application_id` ou d'une `user_version` inconnue : `Incompatible`, rien n'est écrit.
- **Recherche** : `WHERE url LIKE ?1 ESCAPE '\' OR title LIKE ?1 ESCAPE '\' ORDER BY last_visit
  DESC, id DESC LIMIT ?2`, motif `%<requête échappée>%` où `\`, `%` et `_` sont précédés de `\`.
  Toujours des paramètres liés, jamais de SQL construit avec une donnée. Insensible à la casse pour
  l'ASCII seulement (règle de `LIKE`), accepté.
- **Erreurs** : correspondance par `ErrorCode` uniquement (`NotADatabase`, `DatabaseCorrupt` →
  `Corrupt` ; `ReadOnly` ; `DatabaseBusy`, `DatabaseLocked` → `Busy` ; `DiskFull` ; le reste →
  `Unavailable`). Le message de `rusqlite` n'est jamais propagé ni journalisé (H8).
- **Fichier abîmé** (décision 6 du PO) : jamais recréé, renommé, tronqué ni supprimé. Vigie démarre
  sans historique et l'interface affiche « Historique indisponible : fichier endommagé ».
  La procédure guidée (renommer, repartir à zéro) n'est **pas** livrée dans cet epic : l'utilisateur
  déplace le fichier lui-même. Une issue de suivi la portera.
- **Instances concurrentes** : pas de verrou d'instance unique. Le verrouillage de SQLite et le
  `busy_timeout` suffisent ; au-delà, `Busy`, la visite est perdue, la navigation continue.

### 6. Écriture synchrone dans la boucle d'événements

Les cas d'usage appellent le port dans la boucle d'événements, comme le moteur. Une écriture coûte
4 à 8 ms (H5), sous une image à 60 Hz ; un fil dédié ajouterait canal, arrêt propre et ordre des
écritures pour un gain non démontré (rang 5 après rang 4). La story de mesure fixe le seuil :
**p95 d'un enregistrement < 16 ms** ; au-delà, une issue ouvre le passage à un fil d'écriture.
La base est ouverte au démarrage ; la liste n'est lue qu'à l'ouverture de la vue d'historique.

### 7. Échec de l'historique : jamais fatal

`Browser` possède `Option<Box<dyn History>>` et un `HistoryStatus { Enabled, Disabled,
Unavailable(HistoryError) }`. Une erreur du port pendant la navigation ne fait **pas** échouer
`on_page_event` : elle passe le statut à `Unavailable` et est journalisée (sans adresse) ; la
prochaine opération réussie le remet à `Enabled`. Réglage `[history] enabled = false` (port
`Settings`, ADR-0007 §3) : le shell n'ouvre pas l'adaptateur, donc ne crée ni répertoire ni
fichier.

### 8. Vue d'historique et protocole (amende ADR-0006 §2 et §3)

- La vue d'historique est un **panneau de la vue d'interface** existante (bouton « Historique »
  qui bascule la liste des onglets), pas une nouvelle vue : une vue coûte ≈ +216 Mo (ADR-0004).
- Nouvelles `UiCommand` : `HistorySearch(HistoryQuery)` (ouvre ou rafraîchit le panneau ; requête
  vide = plus récentes), `HistoryOpen(HistoryEntryId)`, `HistoryRemove(HistoryEntryId)`,
  `HistoryClear`, `HistoryClose`. Filaire : `{"cmd":"history_search","query":"…"}`,
  `{"cmd":"history_open","entry":3}`, etc., mêmes règles (`deny_unknown_fields`, borne de
  `MAX_MESSAGE_LEN` avant analyse, requête de plus de 512 octets → `UiMessageError::QueryTooLong`,
  sans le contenu).
- `HistoryOpen` et `HistoryRemove` ne visent que les entrées **affichées** (dernier résultat gardé
  par `Browser`) : un identifiant forgé donne `BrowseError::History(NotFound)` sans appel au port ni au
  moteur. L'ouverture se fait dans l'onglet actif (décision 8 du PO), dans un nouvel
  onglet s'il n'y en a aucun, comme `submit_address`.
- « Tout effacer » demande une confirmation **dans l'interface** (deuxième clic sur un bouton
  « Confirmer l'effacement ») ; le cœur reçoit `HistoryClear` seulement après.
- Projection : `Browser::history_view() -> Option<HistoryView>` avec `HistoryView { status, rows }`,
  `HistoryRow { id, url: AddressText (au plus 1 024 octets), label }` où `label` est le titre, à
  défaut l'hôte. Au plus **200** lignes (constante de `vigie-app`). L'adresse est celle de `url`
  (hôte en punycode, non-ASCII percent-encodé) ; le titre est déjà nettoyé (H12). Rendu par
  `vigie.renderHistory(<json>)`, texte posé par `textContent` uniquement (ADR-0006 §3).

### 9. Journalisation

Aucune adresse, aucun titre, aucune requête de recherche, aucun chemin dans un journal, un `Debug`
ou un `Display` d'erreur. Le shell journalise le `Display` de `HistoryError`, qui n'en contient pas.

## Conséquences

- Nouveau crate `vigie-adapter-sqlite` (dépend de `vigie-app` et `vigie-domain`, autorisé pour un
  adaptateur) ; nouvelle dépendance de workspace `rusqlite`. Temps de compilation en hausse
  (`sqlite3.c`).
- Le domaine gagne un module `history` ; `WebUrl` ne change pas d'API publique.
- `Settings` gagne `history_enabled()` ; `config.toml` gagne une section `[history]`.
- L'effacement réel coûte environ le double du temps de suppression (H5), accepté (décision 5).
- Limites assumées : `grep` porte sur les fichiers ; des blocs libérés par le système de fichiers
  (journal supprimé) peuvent garder des données sur le disque physique, hors de portée d'une
  application (le chiffrement du disque de l'OS les couvre, décision 7). La liste n'a pas de
  pagination : au-delà de 200 résultats, l'utilisateur affine sa recherche.
- Suivi hors epic : procédure guidée de récupération d'un fichier abîmé ; fil d'écriture si la
  mesure dépasse 16 ms.
