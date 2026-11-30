# Vue d'interface sous WebKitGTK : faits mesurés (epic #84, story #87)

Environnement : conteneur Docker sur WSL2 (`Linux 6.6.87.2-microsoft-standard-WSL2`), Xvfb via `xvfb-run -a`,
WebKitGTK **2.54.3** (`pkg-config --modversion webkit2gtk-4.1`), wry **0.57.3**, tao **0.37.3** (`Cargo.lock`),
serde_json **1.0.154**, ImageMagick 7.1.1-43 (`import`, lecture de pixels), strace 6.13. Commit de base `711e6dc`.
Ce n'est pas une machine de bureau : les durées valent pour cet environnement.

**Sonde** : `docs/knowledge/moteur/interface-sonde.rs.txt` (extension `.txt` : elle n'est pas du code du dépôt).
Pour la rejouer : la copier en `crates/vigie-adapter-wry/examples/probe.rs`, ajouter `serde_json = "1.0.154"` aux
`[dependencies]` de la caisse (hors commit), puis `cargo build -p vigie-adapter-wry --example probe --offline`.
Chaque scénario se lance par `xvfb-run -a target/debug/examples/probe <qN>`. Les vues sont toujours en
`with_incognito(true)`, comme les vues de production (ADR-0005 §5). Fenêtre tao de 1000×600 à (0, 0), échelle 1.

Chaque scénario de 1 à 4 est un **seul essai** (résultats déterministes : réponse oui/non ou égalité de chaînes) ;
les chiffres du 5 sont sur 20 bascules ; le 6 sur un essai par cas.

## 1. `with_html` : URI, origine, navigation initiale

```
xvfb-run -a target/debug/examples/probe q1
```
```
webview.uri() = Some("about:blank")
title (script) = Some("origin=null href=about:blank")
wry url() = Ok("about:blank")
  nav(about:blank) -> true
  load Started uri=Some("about:blank") +168ms
  load Committed uri=Some("about:blank") +170ms
  load Finished uri=Some("about:blank") +170ms
```

- URI effective : **`about:blank`**. `location.origin` vu par le script : **`null`** (origine opaque).
- `with_navigation_handler` reçoit **une seule** URI pendant le chargement initial : `about:blank`, avant `Started`.
- **Règle** : « le premier appel du handler est admis, tous les suivants sont refusés » (un drapeau atomique mis
  à faux au premier appel). Admettre « tout ce qui vaut `about:blank` » serait plus lâche : voir 2, `about:blank#frag`
  arrive aussi au handler. Limite : si le moteur appelait un jour le handler plus d'une fois au chargement
  initial, la vue d'interface resterait vide ; le test de la story qui la construit le détecte.

## 2. Navigation de l'interface, avec la règle du 1

```
xvfb-run -a target/debug/examples/probe q2
```
```
location=: js=Some("\"ok\"") uri=Some("about:blank")
a.click: js=Some("\"ok\"") uri=Some("about:blank")
a#frag: js=Some("\"ok\"") uri=Some("about:blank")
pushState: js=Some("\"err:SecurityError\"") uri=Some("about:blank")
pushState abs: js=Some("\"err:SecurityError\"") uri=Some("about:blank")
location.replace: js=Some("\"ok\"") uri=Some("about:blank")
form.submit: js=Some("\"ok\"") uri=Some("about:blank")
vue vivante : p.textContent = Some("\"ui\"")
  nav(about:blank) -> true
  nav(https://a.test/) -> false
  nav(https://a.test/l) -> false
  nav(about:blank#frag) -> false
  nav(https://a.test/r) -> false
  nav(https://a.test/f?) -> false
```

Réponse : **oui, tout est refusé sans casser la vue** (l'URI reste `about:blank`, le DOM reste lisible et
modifiable). `location=`, `<a href>` cliqué par script, `location.replace` et `form.submit` passent par le handler
(refusés). `history.pushState` ne parvient pas jusqu'au handler : il lève `SecurityError` (origine opaque), pour une
URL relative comme absolue. Non vérifié : un clic réel de souris (le clic est lancé par `a.click()`), et
`<a target=_blank>` / `window.open` (nouvelle fenêtre : `with_new_window_req_handler`, G7/G8 de l'ADR-0006, hors story).

## 3. CSP et `evaluate_script`

CSP testée : `default-src 'none'; style-src 'unsafe-inline'; script-src 'none'` dans un `<meta http-equiv>`.
Le scénario pose un script inline (`inline`), un `evaluate_script` envoyé juste après `build_as_child` donc avant
`Committed` (`pre`), puis un autre après `Finished` (`post`) ; chacun ajoute son nom à `document.title`, lance
`fetch("http://127.0.0.1:<port>/…")`, `fetch("https://a.test/…")` et ajoute un `<img src=http://127.0.0.1:<port>/…>`.
Un serveur local compte les requêtes ; `strace -f -e trace=connect` compte les `connect` `AF_INET*`.

```
xvfb-run -a strace -f -e trace=connect -o /tmp/q3-<v>.strace target/debug/examples/probe q3 <v>   # v = none | csp | sha
grep AF_INET /tmp/q3-<v>.strace | sed 's/^[0-9]* //' | sort | uniq -c
```

| Variante | Titre final | Requêtes reçues par le serveur local | `connect` `AF_INET*` |
|---|---|---|---|
| `none` (témoin, sans CSP) | `t;inline;pre;post;` | 6 (`/inline-fetch`, `/pre-fetch`, `/pre-img`, `/inline-img`, `/post-fetch`, `/post-img`) | 3 vers `127.0.0.11:53` (DNS de `a.test`) + 6 vers `127.0.0.1:<port>` |
| `csp` (`script-src 'none'`) | `t;pre;post;` | **0** | **0** |
| `sha` (`script-src 'sha256-…'` du script inline) | `t;inline;pre;post;` | **0** | **0** |

(le titre de départ `t;` vient du `<title>`. Un seul essai par variante ; l'instant exact où `pre` s'exécute n'est pas
établi sous `csp` : le journal de titres le montre après `Finished`, la seule certitude est qu'il s'exécute.)

- **`evaluate_script` s'exécute sous `script-src 'none'`**, appelé avant `Committed` (mis en file par wry, G6) comme
  après `Finished` : `pre` et `post` sont dans le titre, et le callback de `post` rend sa valeur
  (`callback post = Some("\"ret\"")`). WebKit n'applique donc pas la CSP de la page à `run_javascript`.
- Le script **inline** est bloqué par `script-src 'none'` (absent du titre) et exécuté avec l'empreinte `sha256`
  (empreinte calculée par `hashlib.sha256` sur le texte exact entre `<script>` et `</script>`).
- Sous la CSP, `fetch`/`<img>` créés **par un script `evaluate_script`** sont bloqués : 0 requête, 0 `connect`
  `AF_INET*` (pas même un DNS pour `a.test`). Sans CSP, les mêmes appels ouvrent 6 connexions locales et 3 de DNS.
- **Variante CSP de l'ADR-0006 §4 qui s'applique : `script-src 'none'`** (la première). L'empreinte `sha256` n'est
  pas nécessaire tant que l'interface n'a pas de script inline ; elle marche si on en veut un (le script de
  l'interface est inline dans `chrome.html` : voir « Conséquence pour l'ADR » en fin de document). Non vérifié :
  un gestionnaire d'événement (`addEventListener`) et `window.ipc.postMessage` posés par un script injecté par
  `evaluate_script` ou `with_initialization_script` sous cette CSP.

## 4. JSON de `serde_json` dans `evaluate_script`

```
xvfb-run -a target/debug/examples/probe q4
```
Page sous la CSP du 3. Pour chaque chaîne, la sonde construit `serde_json::to_string(&[{"label": s}])`, évalue
`var v = <littéral>; JSON.stringify(v[0].label)` et compare la chaîne renvoyée à `s`.
```
a\u{2028}b\u{2029}c                         littéral_brut_dangereux=true  identique=true
x</script>y                                  littéral_brut_dangereux=true  identique=true
q"r\s                                        littéral_brut_dangereux=false identique=true
\u{2028}</script>"\\u{2029}                  littéral_brut_dangereux=true  identique=true
<img src=x onerror=alert(1)> \n\t\0\u{1f}\u{7f}\u{202e} é 😀    identique=true
tous identiques = true
title via evaluate_script = Some("a\u{2028}</script>\"\\")
```
`littéral_brut_dangereux=true` : `serde_json` 1.0.154 laisse U+2028, U+2029 et `</script>` **tels quels** dans le
littéral (il n'échappe que `"`, `\` et les contrôles `< U+0020`). Il s'exécute sans erreur et rend la chaîne exacte,
y compris U+202E, U+007F, les émoji et `<img … onerror=…>` (donnée, jamais exécutée). Le `</script>` est sans effet :
`evaluate_script` n'injecte pas dans un élément `<script>` du HTML.

## 5. `set_visible` / `set_bounds` sur deux vues superposées

```
xvfb-run -a target/debug/examples/probe q5
```
Deux vues enfants A (rouge) et B (bleue), mêmes bornes `(300, 0, 400, 300)` posées par `set_bounds` après création,
pixel lu par `import -window root -crop 1x1+500+150 txt:-` (serveur X, pas le tampon GTK : une capture GDK de la
racine par cairo rendait un état périmé et a été écartée).
```
A et B visibles (B créée en dernier) : BLEU(B)
A masquée : BLEU(B)
A réaffichée, B toujours visible : ROUGE(A)
B masquée : ROUGE(A)
B réaffichée, A toujours visible : BLEU(B)
durée des appels hide+show: n=20 min=0.47ms médiane=0.48ms max=0.57ms
jusqu'au premier draw de la vue affichée: n=20 min=11.06ms médiane=11.40ms max=11.68ms
bascules dont l'état final est faux : 0/20
```
- Une vue masquée **disparaît** (B masquée → on voit A). Une vue **réaffichée passe au premier plan** : A réaffichée
  alors que B est visible → A au-dessus. Sinon l'ordre est celui de la création (B au-dessus de A).
- Méthode de mesure (celle de la story de mesure) : `Instant` avant `hide(A)`, `Instant` après `show(B)`, puis
  `Instant` au premier signal GTK `draw` de la vue affichée (`connect_draw` sur `webview()`, rendu après remise à zéro
  du drapeau avant chaque bascule) ; 20 bascules alternées A→B, B→A, ~1 ms de granularité (`gtk::main_iteration_do` +
  `sleep(1 ms)`). Appels : médiane **0,48 ms** (0,47–0,57). Jusqu'au premier `draw` : médiane **11,40 ms**
  (11,06–11,68), n = 20. Après chaque bascule, 150 ms plus tard, la vue attendue est la seule visible : **0 faux sur 20**.
- Non mesuré : le délai jusqu'au pixel effectif à l'écran (la capture `import` prend plus de temps que la bascule),
  donc « premier `draw` » est une borne basse, pas la latence perçue. Xvfb sans compositeur, sans souris ni WM.

## 6. Mise en page : x = 313, vue noire à 150 px

```
xvfb-run -a target/debug/examples/probe q6
```
Vue rouge posée par `with_bounds(rect(x, 0, w, 500))` ; lecture de l'allocation GTK de la `WebView`, de l'origine de sa
fenêtre GDK, et de pixels (`import`) sur la ligne y = 250 ; puis `set_bounds` avec les mêmes bornes.
```
-- x=300 w=150  after with_bounds : alloc=(x -1, y -1, 1×1)    origin x=312   pixels 314..455 = noir (0,0,0)
                after set_bounds : alloc=(0, 0, 150×500)       origin x=300   pixels 302..448 = rouge, 455 = fond (F6F5F4)
-- x=300 w=300  after with_bounds : alloc=(0, 0, 313×521)      origin x=313   pixels 302..310 = fond, 314..605 = rouge
                after set_bounds : alloc=(0, 0, 300×500)       origin x=300   pixels 302..598 = rouge, 605 = fond
-- x=0   w=150  after with_bounds : alloc=(x -1, y -1, 1×1)    origin x=-1    pixels 2..155 = noir
                after set_bounds : alloc=(0, 0, 150×500)       origin x=0     pixels 2..148 = rouge, 155 = fond
```
- **Cause** : sur X11, wry crée la vue enfant dans une fenêtre X (`XCreateSimpleWindow`) à la position et à la taille
  de `with_bounds`, enveloppée d'une `gtk::Window` étrangère (`wry-0.57.3/src/webkitgtk/mod.rs` l. 143-262).
  `new_x11` n'appelle jamais `size_allocate` : GTK alloue la `WebView` selon sa propre taille naturelle.
  Seul `set_bounds` (l. 978-996 : `move_`, `resize`, `size_allocate(0, 0, w, h)`) donne l'allocation voulue.
  Observé : sans `set_bounds`, la vue de 300 px reçoit **313 × 521** et son origine GDK est à **x = 313** (l'écart
  de l'ADR-0004), celle de 150 px reçoit une allocation de **1 × 1** à (-1, -1) : elle reste noire (la vue noire de
  l'ADR-0004). Après `set_bounds` avec les mêmes bornes : allocation exacte, origine à 300, pixels rouges de 302 à 598.
- **Une vue posée à x = 300 s'affiche à 300** (pixels sondés : fond à 295, rouge de 302 à 598, fond à 605 ; la colonne exacte
  du bord n'est pas sondée) à condition d'appeler `set_bounds` après `build_as_child`.
- Non établi : pourquoi 313 × 521 plutôt qu'une autre taille (valeurs naturelles de GTK, non lues).

## 7. Vue née masquée (hors des six questions, mais contredit l'ADR-0006 §1)

```
xvfb-run -a target/debug/examples/probe q7      # with_visible(false)
xvfb-run -a target/debug/examples/probe q8      # créée visible puis set_visible(false)
```
```
née masquée (with_visible(false)) : x=450 -> #000000000000   (le fond est #F6F6F5F5F4F4 : un rectangle noir est visible)
créée visible puis set_visible(false) aussitôt : x=450 -> #F6F6F5F5F4F4 (fond : rien d'affiché)
puis set_visible(true) : x=450 -> #FFFF00000000 (rouge)
```
`with_visible(false)` ne masque **pas** la fenêtre X conteneur : dans `new_x11`, `w.set_visible(false)` est appelé
avant `w.x11.replace(…)` (l. 175-190), donc `set_visible_x11` ne trouve pas `x11` et ne fait rien. Une vue « née
masquée » laisse un rectangle noir. `set_visible(false)` appelé après le build masque bien.

## Conséquence pour l'ADR-0006 (signalée sur #84, pas de modification d'ADR ici)

1. §1 « une vue naît masquée » : `with_visible(false)` laisse un rectangle noir (7). Créer visible puis
   `set_visible(false)` immédiatement.
2. §1 `set_page_area` : il faut aussi un `set_bounds` juste après `build_as_child` (6). Le `with_bounds` seul de
   `WryPageEngine::build_view` ne suffit que si la zone dépasse la taille naturelle de GTK.
3. §4 CSP : variante `script-src 'none'` (3). Le script de l'interface ne peut alors pas être inline : il
   devrait être injecté par `evaluate_script` (ou `with_initialization_script`, non testé), ou la variante `sha256` est
   utilisée avec le script inline. À trancher par l'architecte.
4. §4 règle de navigation : « le premier appel du handler est admis » (1, 2).
5. Réaffichée, une vue passe au premier plan (5) : l'ordre masquer-puis-afficher de l'ADR est correct, et afficher
   sans masquer la vue précédente la recouvre sans la masquer.
