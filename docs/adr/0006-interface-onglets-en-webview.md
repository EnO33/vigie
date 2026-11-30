# ADR-0006 — Vue d'interface (barre d'onglets) et protocole interface ↔ cœur

- Statut : proposé (accepté au merge par le board)
- Date : 2026-11-30
- Epic : #84. Prérequis : ADR-0001 (hexagone), ADR-0002 (erreurs typées), ADR-0004 (chrome en
  webview, option A), ADR-0005 (port `PageEngine`).

## Contexte

L'epic #84 ajoute la première interface de Vigie : une barre d'onglets verticale de 300 px, servie
par une vue wry munie d'un pont IPC (ADR-0004, décision 2). C'est la seule vue qui parle à l'hôte :
elle fixe la frontière de confiance entre interface et pages. Il faut aussi compléter le port
`PageEngine` (ADR-0005, Conséquences : « n'affiche, ne masque ni ne redimensionne une vue »).
Ordre de VISION.md : confidentialité > web hostile > robustesse > performance > remplaçabilité.

## Faits vérifiés à la source (2026-11-30)

Sources lues dans `/usr/local/cargo/registry/src/index.crates.io-1949cf8c6b5b557f/`. WebKitGTK
installé : 2.54.3 (`pkg-config --modversion webkit2gtk-4.1`).

| # | Fait | Preuve |
|---|---|---|
| G1 | `with_html` charge la page par `load_html(&html, None)` (aucune URI de base) ; la doc wry annonce une origine `null`. L'URI effective (`about:blank` ?) et ce que voit `with_navigation_handler` au chargement initial sont **non vérifiés**. | `wry-0.57.3/src/lib.rs` l. 1255-1263 ; `src/webkitgtk/mod.rs` l. 385-389 |
| G2 | Chaque vue reçoit son propre `UserContentManager::new()` ; le handler `ipc` et `window.ipc` ne sont posés que sur la vue qui a un `ipc_handler`. Une vue de page n'a donc aucun accès au handler de la vue d'interface (prouvé à l'exécution dans `ui.md`, critère 2). | `webkitgtk/mod.rs` l. 408, 350-353, 731-760 ; `docs/knowledge/spike-moteur/ui.md` l. 40-48 |
| G3 | Le handler IPC reçoit `Request<String>` dont l'URI est celle du **cadre principal**, quel que soit le cadre émetteur. L'URI ne prouve donc pas l'origine du message. | `lib.rs` l. 1165-1183 ; `webkitgtk/mod.rs` l. 746-748 |
| G4 | `with_incognito(true)` donne à la vue un `WebContext::new_ephemeral()` propre : la vue d'interface ne partage ni contexte, ni processus réseau, ni stockage avec les pages. | `webkitgtk/mod.rs` l. 259-261 ; ADR-0005 F5 |
| G5 | `WebView::set_visible(bool)` : pour une vue enfant X11, `XMapWindow`/`XUnmapWindow` de sa fenêtre, puis `show_all`/`hide` du widget. `set_bounds(Rect)` : `move_` + `resize` de la fenêtre GTK enfant, puis `size_allocate`. Effet visuel, ordre d'empilement et coût de bascule **non mesurés**. | `webkitgtk/mod.rs` l. 978-1037 |
| G6 | `evaluate_script` passe par `eval` : avant le premier `LoadEvent::Committed`, le script est mis en file et exécuté au commit. L'effet d'une CSP `script-src 'none'` sur ces scripts (`run_javascript`) est **non vérifié**. | `lib.rs` l. 2103-2108 ; `webkitgtk/mod.rs` l. 360-377, 791-800 |
| G7 | `with_navigation_handler` ne traite que `PolicyDecisionType::NavigationAction` (pas `NewWindowAction`, pas `Response`). | `webkitgtk/mod.rs` l. 562-580 |
| G8 | `with_new_window_req_handler` ne reçoit que l'URL et `NewWindowFeatures` (opener) : l'action de navigation n'est pas transmise. `webkit2gtk::NavigationAction::is_user_gesture()` existe, mais il faut un `connect_create` posé directement sur `webview()` pour la lire. Son comportement pour un `window.open` lancé par script est **non vérifié** (décision 2 du PO : hors epic). | `webkitgtk/mod.rs` l. 503-507 ; `webkit2gtk-2.0.2/src/auto/navigation_action.rs` l. 76 |
| G9 | `TabId` n'a aucun constructeur public (`TabId(u64)` privé) : l'interface ne peut pas désigner un onglet sans une conversion fournie par le domaine. | `crates/vigie-domain/src/tab.rs` l. 7 |
| G10 | `vigie-app` n'admet que `thiserror` (`xtask/src/rules.rs` l. 42) ; les adaptateurs et le shell n'ont pas de liste blanche (l. 43). | `xtask/src/rules.rs` |
| G11 | serde_json 1.0.154 (2026-10-11, non retirée, `MIT OR Apache-2.0`, MSRV 1.71) est la dernière version ; elle est déjà dans `Cargo.lock` (via `cargo_metadata`). serde 1.0.229 est déjà une dépendance de workspace. | `cargo info serde_json` ; `GET https://crates.io/api/v1/crates/serde_json/versions` ; `Cargo.lock` |

## Décision

### 1. Port `PageEngine` : afficher, masquer, dimensionner

Trois méthodes s'ajoutent au port de `vigie-app` (aucun type wry/tao/gtk) :

```rust
fn show_view(&mut self, tab: TabId) -> Result<(), PageEngineError>;
fn hide_view(&mut self, tab: TabId) -> Result<(), PageEngineError>;
fn set_page_area(&mut self, area: PageArea) -> Result<(), PageEngineError>;
```

- `PageArea { x, y, width, height }` (pixels physiques, `u32`) est un type de `vigie-app` ;
  `PageArea::new` refuse une largeur ou une hauteur nulle (`PageAreaError::Empty`) : la vérification
  `checked_size` de l'adaptateur (Xlib `BadValue`) remonte au type.
- `set_page_area` vaut pour **toutes** les vues, présentes et futures ; il ne fait rien si la zone
  n'a pas changé (#81). Il remplace `WryPageEngine::resize`.
- Une vue naît **masquée** : c'est le cas d'usage qui décide laquelle afficher. Le cas d'usage
  masque l'ancienne vue active **avant** d'afficher la nouvelle (critère de l'epic).
- La géométrie de la fenêtre se calcule dans `vigie-app` par une fonction pure
  `layout(window: (u32, u32)) -> Result<Layout, PageAreaError>` : barre de `CHROME_WIDTH = 300`
  px à gauche, pages sur le reste. Une fenêtre trop étroite (≤ 300 px) est une erreur typée, pas
  une panique ; l'écart x = 313 et la vue noire à 150 px (ADR-0004) sont établis par la story de
  recherche avant que la mise en page ne les compense.

### 2. Protocole interface → cœur : type fermé dans `vigie-app`, format filaire dans l'adaptateur

- `vigie-app` définit `UiCommand { Activate(TabId), Close(TabId), Reload(TabId), NewTab }` et
  `Browser::handle(engine, UiCommand) -> Result<(), BrowseError>`. Aucune sérialisation dans `app`
  (G10 inchangé).
- Le domaine expose `TabId::from_raw(u64)` et `TabId::get(self) -> u64`. Forger un identifiant ne
  donne rien : chaque cas d'usage vérifie l'existence (`TabStripError::NotFound`).
- Le format filaire est **JSON**, décodé et encodé dans `vigie-adapter-wry` par serde (G11) sur des
  structures privées de l'adaptateur (`#[serde(tag = "cmd", deny_unknown_fields)]`), jamais sur les
  types de `app`. Le décodeur est une fonction pure `decode(&str) -> Result<UiCommand, UiMessageError>` :
  message de plus de 256 octets refusé **avant** l'analyse (`TooLong`), JSON invalide (`Malformed`),
  commande ou champ inconnu (`Unknown`). Le `TabId` absent de la barre est une erreur du cas d'usage
  (`BrowseError::Tabs(NotFound)`), pas du décodeur. Les erreurs sont journalisées sans le contenu du
  message.
- Alternative écartée : un format texte maison (`activate 3`). Il évite serde au décodage mais pas à
  l'encodage (§3), où l'échappement à la main d'un titre hostile dans un littéral JavaScript est le
  risque principal (rang 2).

### 3. Cœur → interface : données non fiables rendues en texte

- `vigie-app` projette l'état : `Browser::tab_bar() -> Vec<TabRow>` avec `TabRow { id, label,
  active, renderer_lost }`. `label` suit la règle du titre de fenêtre : titre, à défaut hôte, à
  défaut « Nouvel onglet ».
- L'adaptateur encode la liste en JSON (serde_json) et appelle `evaluate_script("vigie.render(<json>)")`.
  JSON est un sous-ensemble d'ECMAScript depuis ES2019 (U+2028/U+2029 admis) : un test X11 adverse
  le confirme sous WebKitGTK 2.54.3 avec un titre qui contient U+2028, `</script>`, `"` et `\`.
- Le script de l'interface ne crée le texte que par `textContent` (jamais `innerHTML`,
  `insertAdjacentHTML`, `document.write`, attribut construit par concaténation). Un test adverse
  vérifie qu'un titre `<img src=x onerror=…>` ne crée aucun élément.

### 4. Vue d'interface : embarquée, sans réseau, sans navigation

- HTML, CSS et JS dans un seul fichier `crates/vigie-adapter-wry/assets/chrome.html`, intégré par
  `include_str!` et chargé par `with_html` (G1). Jamais `with_custom_protocol` (ADR-0005 §5),
  jamais `with_url`.
- Même durcissement que les vues de page (`incognito`, `devtools(false)`, téléchargements refusés,
  nouvelles fenêtres `Deny`), plus `with_ipc_handler`. Son `with_navigation_handler` refuse toute
  navigation après le chargement initial (règle exacte selon G1, établie par la story de recherche).
- CSP en `<meta>` : `default-src 'none'` ; `style-src 'unsafe-inline'` ; scripts : `script-src 'none'`
  si `evaluate_script` reste permis sous cette CSP (G6), sinon empreinte `sha256` du seul script
  inline, vérifiée par un test. Le choix suit la story de recherche.
- Aucun `<iframe>` dans l'interface : seul le cadre principal parle à l'hôte (G3).

### 5. Événements de l'interface : même chemin que ceux du moteur

Le shell passe d'`EventLoop<PageEvent>` à `EventLoop<ShellEvent>` avec
`ShellEvent { Page(PageEvent), Ui(Result<UiCommand, UiMessageError>) }` ; le handler IPC envoie au
proxy comme le puits du moteur (ADR-0005 §2). Aucun cas d'usage ne tourne dans un rappel GTK.

### 6. Dernier onglet fermé

La fenêtre reste ouverte avec une barre vide et le bouton « Nouvel onglet » ; le titre de fenêtre
retombe sur « Vigie » (`Browser::window_title`). Fermer la fenêtre sur un clic de barre surprendrait
l'utilisateur sans rien protéger (rang 4).

## Conséquences

- `vigie-adapter-wry` gagne `serde` (workspace) et `serde_json = "1.0.154"` (nouvelle dépendance de
  workspace). `vigie-app` et `vigie-domain` ne changent pas de liste blanche.
- `ViewClosed` (page qui appelle `window.close()`) change désormais l'onglet actif : le cas d'usage a
  besoin du moteur pour afficher le voisin, donc `on_page_event` prend `&mut dyn PageEngine`. Le
  signalement par l'adaptateur reste #78.
- Rien ne change pour `NewWindowRequested` : toujours `Deny` (décision 2 du PO). G8 donne la piste
  (`connect_create` + `is_user_gesture`) pour l'epic qui ouvrira ces demandes en onglet.
- Mémoire : une vue (donc un contexte éphémère) de plus que le nombre d'onglets ; RSS à 1 et 10
  onglets mesurée et consignée (décision 3 du PO).
- Non vérifié, à établir par la story de recherche : URI et origine effectives sous `with_html`,
  décision de navigation au chargement initial, CSP et `evaluate_script`, effet et coût de
  `set_visible`/`set_bounds`, cause de l'écart x = 313 et de la vue noire à 150 px.
