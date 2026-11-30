# ADR-0007 — Barre d'URL : classification de la saisie, moteur de recherche, configuration locale

- Statut : proposé (accepté au merge par le board)
- Date : 2026-11-30
- Epic : #116. Prérequis : ADR-0001 (hexagone), ADR-0002 (erreurs typées), ADR-0005 (port
  `PageEngine`), ADR-0006 (vue d'interface et protocole interface ↔ cœur).
- Amende : ADR-0006 §2 (borne des messages, champ inconnu).

## Contexte

L'epic #116 ajoute la première saisie de texte libre de Vigie. Cette saisie peut partir vers un
tiers, le moteur de recherche. Le PO a tranché les règles de produit (décisions 1 à 6 de #116) et
laissé à l'architecte six points techniques : la borne de taille, le focus clavier, la règle de
classification, la configuration, l'encodage de la requête et l'arbitrage entre la saisie en cours
et `UrlChanged`. Ordre de VISION.md : confidentialité > web hostile > robustesse > performance >
remplaçabilité.

## Faits vérifiés à la source (2026-11-30)

Sources lues dans `/usr/local/cargo/registry/src/index.crates.io-1949cf8c6b5b557f/`. Les
comportements de `url` ont été observés en exécutant `url = "=2.5.9"` (programme jetable hors du
dépôt). Les sorties sont recopiées ci-dessous.

| # | Fait | Preuve |
|---|---|---|
| U1 | `Url::parse("localhost:8080")` et `Url::parse("example.com:443")` réussissent, avec pour **schéma** `localhost` et `example.com`. `WebUrl::parse` les refuserait donc en `ForbiddenScheme`. | exécution : `"localhost:8080" => Ok(("localhost", "localhost:8080"))` |
| U2 | `example.com`, `example.com/chemin`, `[::1]:8080`, `127.0.0.1`, `127.0.0.1:8080/x`, `intranet`, `localhost`, `Bücher.example`, `user@host.com`, `//example.com` et toute saisie qui contient une espace donnent `Err(RelativeUrlWithoutBase)`. | exécution |
| U3 | `http:example.com` et `https:/example.com` sont acceptés et normalisés en `http://example.com/` et `https://example.com/`. `C:\x` est lu comme le schéma `c`. `about:blank`, `mailto:…` et `vigie:` sont des schémas valides. `https://exa mple.com` donne `IdnaError`, et `https://` donne `EmptyHost`. | exécution |
| U4 | `Url::as_str()` est toujours en ASCII. Un hôte IDN sort en punycode (`https://аpple.com/` donne `https://xn--pple-43d.com/`). U+202E, `<`, `>` et `"` dans le chemin, la requête ou le fragment sont encodés en pourcent. | exécution |
| U5 | Dans un modèle, `{query}` est conservé tel quel dans la **requête** (`https://ex.org/s?q={query}&x=1`). Dans le **chemin**, il est encodé (`/%7Bquery%7D`). | exécution |
| U6 | `url` réexporte `form_urlencoded` (`pub use form_urlencoded;`). `byte_serialize("rust thiserror & é/#?+")` donne `rust+thiserror+%26+%C3%A9%2F%23%3F%2B`. `{`, `}` et U+202E sont encodés. Le domaine l'utilise donc sans nouvelle dépendance. | `url-2.5.9/src/lib.rs` l. 151 ; exécution |
| W1 | `webkit2gtk::WebView` expose `uri()` et `connect_uri_notify` (notification de la propriété `uri`). Elle est candidate pour suivre `pushState`, les fragments et l'historique dans le même document (#70, point 1). Son déclenchement réel n'est **pas vérifié**. | `webkit2gtk-2.0.2/src/auto/web_view.rs` l. 1219, 3229 |
| W2 | wry expose `WebView::focus()` (`grab_focus`) et `focus_parent()`. Il reste **non vérifié** si un clic dans la vue d'interface lui donne le focus clavier sous X11, et si un clic dans une vue de page le lui reprend. | `wry-0.57.3/src/webkitgtk/mod.rs` l. 1044-1051 |
| C1 | toml : dernière version 1.2.3 (2026-11-25, moins de 7 jours, donc inéligible). Version éligible : **1.2.2+spec-1.1.0** (2026-11-21, non retirée), `MIT OR Apache-2.0`, MSRV 1.85. Le workspace déclare `toml = "1.2.1"`, et `Cargo.lock` résout 1.2.2. | `cargo info toml` ; `GET https://crates.io/api/v1/crates/toml/versions` |
| C2 | proptest 1.12.0 (2026-10-10, non retirée), `MIT OR Apache-2.0`, MSRV 1.88 (≤ rustc 1.100.0). Elle sert en **dev-dependency** uniquement, donc hors liste blanche (`xtask/src/rules.rs` n'examine que `normal` et `build`). | `cargo info proptest` ; API crates.io |
| C3 | Aucun stockage de configuration n'existe dans le dépôt. `vigie-app` n'admet que `thiserror`, `vigie-domain` admet `thiserror` et `url`. | `xtask/src/rules.rs` l. 40-44 |

## Décision

### 1. Classification pure, dans le domaine

Le module `vigie_domain::address` porte trois types :

- `AddressInput` : texte saisi, **8 192 octets au plus** après retrait des espaces de bord.
  Au-delà, `AddressInput::new` renvoie `AddressInputError::TooLong { len }`. Son `Debug` ne montre
  que la longueur, jamais le contenu (rang 3 : une URL collée peut contenir un jeton).
- `SearchQuery` : requête de recherche non vide. Même règle pour `Debug`.
- `classify(&AddressInput) -> Result<Destination, AddressError>`, avec
  `Destination { Page(WebUrl), Search(SearchQuery) }`.

Règles appliquées dans l'ordre, sur la saisie sans ses espaces de bord. La première qui s'applique
l'emporte :

1. Saisie vide : `Err(AddressError::Empty)`.
2. La saisie commence par `http://` ou `https://` (casse ignorée) : `WebUrl::parse`. Un échec donne
   `Err(AddressError::Malformed)` et n'est jamais converti en recherche, puisque l'utilisateur a
   écrit une adresse.
3. `Url::parse` réussit avec un schéma `http`/`https` (`http:example.com`, U3) : `Page`.
4. `Url::parse` réussit avec un autre schéma :
   - si la saisie est de la forme `hôte:port[/…|?…|#…]`, avec un port fait de 1 à 5 chiffres
     décimaux (U1 : `localhost:8080`, `example.com:443`), elle est traitée comme une adresse sans
     schéma (règle 6) ;
   - sinon `Err(AddressError::ForbiddenScheme)` (décision 4 de #116). La variante ne porte **pas**
     le schéma : il fait partie de la saisie.
5. La saisie contient un blanc (`char::is_whitespace`) : `Search`.
6. Adresse sans schéma : on préfixe `https://` (décision 3, jamais `http://`) et on applique
   `WebUrl::parse`. Le résultat est `Page` si l'analyse réussit, si la saisie ne contient pas de
   `@` avant le premier `/`, `?` ou `#`, et si l'hôte est `localhost`, une IPv4, une IPv6 entre
   crochets, ou contient un point qui n'est ni le premier ni le dernier caractère. Sinon `Search`.
   Le mot isolé (`intranet`) part donc en recherche, comme l'accepte la décision 1. `user@host.com`
   part aussi en recherche : un `@` sans schéma est l'arme classique `banque.test@evil.test`
   (rang 2).

Une saisie de la forme `scheme:` que la règle 4 refuse ne part **jamais** au moteur de recherche
(décision 4). Aucune règle n'interroge le réseau (décision 1).

### 2. Moteur de recherche : modèle d'URL `https` validé dans le domaine

`vigie_domain::SearchEngine::parse(template: &str) -> Result<SearchEngine, SearchEngineError>`.

Le modèle doit satisfaire quatre conditions :

- c'est une URL `https` (une URL `http` donne `NotHttps`, toute autre erreur `Malformed`) ;
- il ne contient ni identifiant ni mot de passe (`Credentials`) ;
- `{query}` y figure **exactement une fois**, et dans la **requête** (U5). Sinon `Placeholder` ;
- la requête est donc présente, par construction.

`SearchEngine::url_for(&SearchQuery) -> WebUrl` remplace `{query}` par
`form_urlencoded::byte_serialize` (U6 ; espace → `+`). L'hôte et le schéma viennent du modèle
validé, et la requête est encodée : le résultat est donc une `WebUrl` `https` du même hôte. Un test
de propriété le vérifie. La fonction ne peut pas échouer. Si l'analyse finale échouait malgré tout,
l'erreur remonterait en `SearchEngineError`, sans panique.

Vigie ne fournit aucun moteur par défaut (décision 2). La documentation donne un exemple avec
`example.org`, jamais un vrai moteur.

### 3. Configuration : port dans `vigie-app`, TOML dans un nouvel adaptateur

- Port `vigie_app::ports::Settings` :
  `fn search_engine(&self) -> Result<Option<SearchEngine>, SettingsError>`. `Ok(None)` couvre deux
  cas : pas de fichier, ou fichier sans section `[search]`.
  `SettingsError { Unreadable, TooLarge, Malformed, InvalidSearchEngine(SearchEngineError) }`.
  Aucune variante ne transporte le contenu du fichier : le `Display` d'une erreur `toml` cite la
  ligne fautive, il n'est donc jamais propagé.
- Nouvel adaptateur `crates/vigie-adapter-config` (préfixe `vigie-adapter-`, donc couche adaptateur
  pour `cargo xtask arch`). Dépendances : `serde` (workspace) et `toml` (workspace, que l'on remonte
  à `1.2.2` selon C1).
- Fichier : `$XDG_CONFIG_HOME/vigie/config.toml` si `XDG_CONFIG_HOME` est un chemin absolu. Sinon
  `$HOME/.config/vigie/config.toml`. Sans aucun des deux : `Ok(None)`. La spécification XDG Base
  Directory demande d'ignorer un chemin relatif ; la règle est lue dans la spécification par la
  story qui l'implémente (non vérifié ici). La résolution est une fonction pure
  `config_path(xdg: Option<&OsStr>, home: Option<&OsStr>) -> Option<PathBuf>`, testée sans I/O.
- Le fichier pèse **64 Kio au plus**. La taille est lue avant tout, puis un fichier plus gros est
  refusé sans être lu en entier (`TooLarge`). Format :

  ```toml
  [search]
  template = "https://example.org/search?q={query}"
  ```

  `deny_unknown_fields`. Une clé inconnue donne `Malformed` : on refuse plutôt que d'ignorer
  silencieusement une faute de frappe.
- Le shell lit la configuration **une fois** au démarrage. En cas d'erreur, il journalise la
  variante (sans contenu), démarre sans moteur et la barre accepte les adresses (critère de #116).
  Le rechargement à chaud est hors périmètre.
- Alternative écartée : lire la configuration dans le shell. Le format fuirait vers la racine de
  composition, et le critère `cargo xtask arch` de l'epic exige un port. Alternative écartée :
  `dirs`. Deux variables d'environnement ne justifient pas une dépendance (ponytail).

### 4. Cas d'usage : `Browser::submit_address`

- `Browser` garde `search: Option<SearchEngine>`, fixé par `Browser::with_search_engine`.
- `submit_address(engine, &AddressInput)` :
  - `Page(url)` : `load` dans l'onglet actif. S'il n'y a aucun onglet, `open_page` (décision 6) ;
  - `Search(q)` avec un moteur : même chose, avec `url_for(q)` ;
  - `Search(_)` sans moteur, ou toute `AddressError` : **aucun appel moteur**. On enregistre un
    `AddressNotice` (`Empty`, `ForbiddenScheme`, `Malformed`, `NoSearchEngine`).
  - Un refus de saisie n'est pas une `BrowseError`. C'est une issue normale, affichée à
    l'utilisateur et jamais journalisée comme une erreur. Seul un échec du moteur donne
    `BrowseError::Engine`.
- La notice s'efface à la saisie suivante qui aboutit, et au changement d'onglet actif.
- Projection `Browser::address_bar() -> AddressBar { text: Option<AddressText>, notice:
  Option<AddressNotice> }`. `text` vaut `WebUrl::as_str()` de l'onglet actif (U4 : ASCII, punycode,
  bidi encodé), tronqué à 8 192 octets avec `…`. La raison est le rang 4 : une page peut pousser
  une URL de plusieurs Mio par `pushState`, et elle serait renvoyée à l'interface à chaque rendu.

### 5. Protocole interface ↔ cœur (amende ADR-0006 §2)

- Nouvelle commande `UiCommand::Go(AddressInput)`. Format filaire : `{"cmd":"go","text":"…"}`.
  `UiCommand` perd `Copy`, et garde `Clone`, `PartialEq` et `Eq`.
- `MAX_MESSAGE_LEN` passe de 256 octets à **65 536 octets**, borne unique pour tous les messages. En
  JSON, une saisie de 8 192 octets peut grossir jusqu'à environ 6 fois (`\uXXXX`), soit environ
  49 Kio. La borne reste vérifiée **avant** l'analyse. Alternative écartée : une borne par
  commande. Elle obligerait à lire `cmd` avant de connaître la borne, donc à analyser avant de
  borner.
- Au-delà de 8 192 octets de texte décodé : nouvelle variante `UiMessageError::InputTooLong`.
- Un champ inconnu donne `Malformed`, pas `Unknown` : on aligne l'ADR sur le code et sur serde
  (#109, point 1).
- Le rendu devient `vigie.render({"tabs":[…],"address":"…"|null,"notice":"…"|null})`. `notice` est
  un code fermé (`empty`, `forbidden_scheme`, `malformed`, `no_search_engine`). Le texte en
  français vit dans `chrome.html` : aucun texte libre ne passe par le pont.

### 6. Saisie en cours face à `UrlChanged` : l'interface garde le brouillon, le cœur fait foi pour l'adresse

- Le brouillon ne quitte jamais la vue d'interface avant Entrée (rang 1). Le cœur n'en connaît rien.
- À chaque rendu, le champ prend la valeur `address`, **sauf** s'il a le focus et que son contenu
  diffère de la dernière adresse rendue (brouillon « sale »). Changer d'onglet suppose un clic
  ailleurs, donc la perte du focus : l'adresse du nouvel onglet s'affiche alors.
- Après Entrée, le brouillon redevient « propre », et le rendu suivant affiche l'adresse réelle.
- Le champ est un `<input>` placé **hors** de la liste reconstruite par `replaceChildren()` (#111).
  Il est rempli par `.value` (texte, jamais HTML) et porte `maxlength="8192"` en défense
  supplémentaire (en caractères, la borne en octets reste au cœur).
- La vue d'interface reçoit `set_enable_dns_prefetching(false)`, comme les vues de page (#111) :
  le « 0 requête pendant la frappe » ne repose pas sur un défaut de WebKit.

### 7. Adresse après `pushState`

L'adaptateur `WryPageEngine` émet `UrlChanged` aussi sur la notification `uri` (W1), dédoublonnée
avec `LoadEvent::Committed`, à condition que la story de recherche confirme le déclenchement. Une
URI qui n'est pas une `WebUrl` (`about:blank`) n'émet toujours rien : #70 point 2 reste suivi à
part.

## Conséquences

- Nouveau crate `vigie-adapter-config`, et `toml` remonté à `1.2.2` dans `[workspace.dependencies]`.
  `proptest = "1.12.0"` devient dev-dependency de `vigie-domain`. Les listes blanches de
  `vigie-domain` et `vigie-app` ne changent pas.
- Les faits W1 (notification `uri` sur `pushState`) et W2 (focus clavier entre vues) sont établis
  par une story de recherche, avant l'interface et l'adaptateur moteur.
- Limite connue : un nom d'hôte sans point autre que `localhost` (`intranet`, `nas`) part en
  recherche s'il est saisi sans schéma ni port. L'utilisateur tape `https://nas` ou `nas:443`.
  Cette limite est assumée (décision 1).
- Sans moteur configuré, la première recherche affiche une explication et non un résultat. C'est
  assumé (décision 2).
- Non vérifié : W1, W2, et la règle XDG sur les chemins relatifs, lue par la story de configuration.
