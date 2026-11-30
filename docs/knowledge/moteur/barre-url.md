# Barre d'URL : notification `uri` et focus clavier (epic #116, story #119)

Environnement : conteneur Docker sur WSL2 (`Linux 6.6.87.2-microsoft-standard-WSL2`), Debian 13, Xvfb via `xvfb-run -a`,
WebKitGTK **2.54.3**, wry **0.57.3**, tao **0.37.3**, commit de base `be760f4`, le 2026-11-30. Ce n'est pas une machine
de bureau. Vues toujours en `with_incognito(true)`. Fenêtre tao 1000×600 à (0, 0) sans décoration, **sans gestionnaire de
fenêtres** (Xvfb seul).

**Sonde** : `docs/knowledge/moteur/barre-url-sonde.rs.txt` (`.txt` : pas du code du dépôt). Pilote XTest :
`tools/engine/xtest_input.py` (`click X Y`, `type TEXTE`, `type-for SECONDES`). Pour la rejouer, depuis la racine du dépôt :

```
mkdir -p crates/vigie-adapter-wry/examples
cp docs/knowledge/moteur/barre-url-sonde.rs.txt crates/vigie-adapter-wry/examples/probe.rs   # hors commit
cargo build -p vigie-adapter-wry --example probe --offline
xvfb-run -a target/debug/examples/probe <w1|w1slow|w2|w2focus>
xvfb-run -a tools/engine/measure-shell.sh network --duration 60 --timeout 30 -- target/debug/examples/probe <w3|w3dnsoff>
```

Chaque scénario est un seul essai, sauf W1 « chargement normal » (4 exécutions, même ordre à chaque fois).

## W1. `connect_uri_notify` (`webkit2gtk-2.0.2/src/auto/web_view.rs` l. 3229)

Page servie par un serveur local (`http://127.0.0.1:<port>/`, origine non opaque : `pushState` y est permis, contrairement à
la vue d'interface sur `about:blank`, voir `interface.md` §2). `evaluate_script` lance chaque étape. Journal complet
(`uri()` lu dans le callback ; durées en ms depuis la construction, gonflées par l'attente de 800 ms entre étapes) :

```
xvfb-run -a target/debug/examples/probe w1
```
```
  162ms load Started uri()=Some("http://127.0.0.1:42513/")
  168ms load Committed uri()=Some("http://127.0.0.1:42513/")
  168ms load Finished uri()=Some("http://127.0.0.1:42513/")
------ pushState
  479ms uri-notify uri()=Some("http://127.0.0.1:42513/p1")
------ replaceState
 1288ms uri-notify uri()=Some("http://127.0.0.1:42513/p2")
------ location.hash = '#h'
 2096ms uri-notify uri()=Some("http://127.0.0.1:42513/p2#h")
------ back (vers /p2, même document)
 2910ms uri-notify uri()=Some("http://127.0.0.1:42513/p2")
------ back (vers /, même document)
 3714ms uri-notify uri()=Some("http://127.0.0.1:42513/")
------ forward (vers /p2)
 4518ms uri-notify uri()=Some("http://127.0.0.1:42513/p2")
------ chargement normal vers /b
 5316ms load Started uri()=Some("http://127.0.0.1:42513/p2")
 5322ms uri-notify uri()=Some("http://127.0.0.1:42513/b")
 5322ms load Committed uri()=Some("http://127.0.0.1:42513/b")
 5322ms load Finished uri()=Some("http://127.0.0.1:42513/b")
```

Réponses :

- **Oui**, la notification se déclenche, **une seule fois**, sur `pushState`, `replaceState`, un changement de `#fragment`,
  et Précédent/Suivant dans le même document. `uri()` vaut **déjà la nouvelle URL** dans le callback (fragment compris).
- **Oui**, elle se déclenche aussi sur un chargement normal, mais **le moment dépend de qui lance la navigation**.
  Sur 4 exécutions de `location.href` (page) avec réponse locale instantanée : `Started` (où `uri()` vaut encore
  l'**ancienne** URL), puis `uri-notify` (nouvelle URL), puis `Committed`, `Finished`, dans cet ordre à chaque fois
  (écart `notify`/`Committed` 0 à 1 ms). Ce cas ne distingue rien : la réponse est trop rapide.
- **Serveur lent (2,5 s), scénario `w1slow`** (un essai ici, rejoué à l'identique par la revue) :

```
xvfb-run -a target/debug/examples/probe w1slow
```
```
------ location.href lent (page) vers /slow1
  477ms load Started uri()=Some("http://127.0.0.1:40475/")
 2983ms uri-notify uri()=Some("http://127.0.0.1:40475/slow1")
 2983ms load Committed uri()=Some("http://127.0.0.1:40475/slow1")
 2983ms load Finished uri()=Some("http://127.0.0.1:40475/slow1")
------ load_url lent (hôte) vers /slow2
 4976ms uri-notify uri()=Some("http://127.0.0.1:40475/slow2")
 4976ms (retour de load_url)
 4978ms load Started uri()=Some("http://127.0.0.1:40475/slow2")
 7483ms load Committed uri()=Some("http://127.0.0.1:40475/slow2")
 7483ms load Finished uri()=Some("http://127.0.0.1:40475/slow2")
------ load_url vers un port refusé
 9476ms uri-notify uri()=Some("http://127.0.0.1:1/x")
 9479ms load Started uri()=Some("http://127.0.0.1:1/x")
 9479ms uri-notify uri()=Some("http://127.0.0.1:40475/slow2")
 9479ms load Finished uri()=Some("http://127.0.0.1:40475/slow2")
 9479ms uri-notify uri()=Some("http://127.0.0.1:1/x")
 9484ms load Started uri()=Some("http://127.0.0.1:1/x")
 9484ms load Committed uri()=Some("http://127.0.0.1:1/x")
 9484ms load Finished uri()=Some("http://127.0.0.1:1/x")
```

- **Navigation initiée par la page** (`location.href`) : la notification arrive **avec** `Committed` (2983 ms, après les
  2,5 s d'attente), l'ancienne URL reste affichée jusque-là.
- **Navigation initiée par l'hôte** (`WebView::load_url`, ce que fera la barre d'URL) : la notification part **pendant
  l'appel, avant `Started`**, soit **2,5 s avant `Committed`**. L'ancienne page reste affichée pendant tout ce temps.
  Une barre qui suit la seule notification affiche donc une URL non validée par un commit, qui ne le sera peut-être
  jamais, au-dessus d'un autre contenu.
- **Échec** (port refusé) : la notification porte la nouvelle URL dès l'appel (avant `Started`), puis le journal est
  désordonné (notifications de l'ancienne URL, `Finished` de la page précédente, puis `Started`/`Committed`/`Finished`
  de la page d'erreur). Un seul essai : n'en tirer aucune règle fine.
- **Conclusion** : **ne pas** suivre les chargements par la seule notification. Règle compatible avec ces mesures :
  notification pour les changements de **même document** (`pushState`, `replaceState`, `#fragment`, Précédent/Suivant) ;
  `Committed` pour les **chargements** (c'est ce que publie la production, `engine.rs:130`). Les deux portent la même URL
  lors d'un chargement initié par la page : dédoublonner une URL égale à la dernière affichée. Distinguer un changement de
  même document d'un chargement à la réception de la notification n'a **pas** été mesuré : à prouver avant #126.
- **Non vérifié** : la notification du **tout premier** chargement (le rappel est branché après `build_as_child`, il
  manque ce cas) ; les redirections HTTP ; Précédent/Suivant **entre documents** ; un changement de `title` seul.
  Pas d'événement de notification supplémentaire observé pour `replaceState` avec la même URL (non testé).
- **Mesuré par #126** (annexe de l'issue, puis scénario X11 `url_changes` à travers `WryPageEngine`) : Précédent/Suivant
  hôte entre documents et tout premier `load_url` sont mesurés. Notification `uri` pendant un appel hôte :
  `is_loading() == true` ; changement lancé par la page : `false`. Règle retenue : émettre sur notification si
  `is_loading()` est faux, sur `notify::is-loading` passant à faux et sur `Committed`, dédoublonné contre la dernière URI.
  WebKit saute les entrées `pushState` sans geste utilisateur lors d'un Précédent hôte : le scénario crée ses entrées
  d'historique par `load()`.

## W2. Focus clavier entre la vue d'interface et la vue de page

Deux vues enfants X11 de la même fenêtre tao : interface en (0, 0, 300×600), page en (300, 0, 700×600), chacune avec un
`<input id=i>` à 10 px du coin haut-gauche. Clics et frappes par XTest (`xtest_input.py`), état lu par `evaluate_script` :
`[document.activeElement.id, document.hasFocus(), input.value]`.

```
xvfb-run -a target/debug/examples/probe w2          # clics seuls
xvfb-run -a target/debug/examples/probe w2focus     # + WebView::focus() de l'hôte sur la vue cible avant chaque clic
```
```
initial :            ui ["",false,""]            page ["",false,""]
clic ui + « abc » :  ui ["i",false,"abc"]        page ["",false,""]
clic page + « xyz » :ui ["i",false,"abc"]        page ["i",false,"xyz"]
clic ui + « def » :  ui ["i",false,"abcdef"]     page ["i",false,"xyz"]
```
La sortie de `w2focus` est **identique** à celle de `w2` (mêmes valeurs aux trois étapes).

Réponses :

- **Oui** : un clic XTest dans l'`<input>` de la vue d'interface lui donne le focus clavier, les frappes y arrivent
  (`abc`) et pas dans la vue de page (`""`).
- **Oui** : un clic dans la vue de page reprend le focus (`xyz` dans la page, l'interface garde `abc`), et un nouveau clic
  dans l'interface le lui rend (`abcdef`).
- **`WebView::focus()` côté hôte n'est pas nécessaire avec un clic** : `w2focus` appelle `focus()` sur la vue qu'il clique de
  toute façon, donc il prouve seulement que `focus()` est inutile **quand un clic suit**. Le focus **sans clic** (raccourci
  clavier, puis frappe dans la barre d'URL) n'est **pas** mesuré.
- Piège : `document.hasFocus()` vaut `false` partout, même dans la vue qui reçoit les frappes, et `activeElement` de la vue
  quittée reste sur `i`. **Ne pas** s'en servir pour savoir quelle vue a le focus : il n'y a pas de gestionnaire de fenêtres
  sous Xvfb, donc pas de fenêtre « active ». Non vérifié sous un vrai gestionnaire de fenêtres, ni le focus sans clic
  (Tab), ni la perte de focus de la fenêtre.

## W3. Frappe sans réseau

60 s de frappe XTest (`a` toutes les 100 ms, jamais Entrée) dans l'`<input>` de la vue d'interface (`with_html`) :

```
xvfb-run -a tools/engine/measure-shell.sh network --duration 60 --timeout 30 -- target/debug/examples/probe w3
xvfb-run -a tools/engine/measure-shell.sh network --duration 60 --timeout 30 -- target/debug/examples/probe w3dnsoff
```

| Variante | `network_calls` (`connect`/`sendto`/`sendmsg`/`sendmmsg` `AF_INET*`) |
|---|---|
| sans réglage (défaut WebKitGTK) | **0** |
| `set_enable_dns_prefetching(false)` | **0** |

Sortie recopiée (rejouée le 2026-11-30) :

Sans réglage (`w3`) :
```
env_machine=10d998d1a576
env_os=Debian GNU/Linux 13 (trixie)
env_webkit2gtk=2.54.3
env_wry=0.57.3
env_tao=0.37.3
env_commit=747a45c924262cf85be91b8faa07941519c14158
env_command=tools/spike-moteur/measure.sh network --duration 60 --timeout 30 -- target/debug/examples/probe w3
network_calls=0
env_uname=Linux 6.6.87.2-microsoft-standard-WSL2 x86_64
env_nproc=16
env_memtotal_kb=16335032
```
Avec `set_enable_dns_prefetching(false)` (`w3dnsoff`) :
```
env_machine=10d998d1a576
env_os=Debian GNU/Linux 13 (trixie)
env_webkit2gtk=2.54.3
env_wry=0.57.3
env_tao=0.37.3
env_commit=747a45c924262cf85be91b8faa07941519c14158
env_command=tools/spike-moteur/measure.sh network --duration 60 --timeout 30 -- target/debug/examples/probe w3dnsoff
network_calls=0
env_uname=Linux 6.6.87.2-microsoft-standard-WSL2 x86_64
env_nproc=16
env_memtotal_kb=16335032
```
(`env_commit` est le commit de la PR, sonde comprise ; `env_command` affiche l'ancien nom du script, `measure.sh`.)

Sans strace, le même scénario (`probe w3`) affiche `valeur.len = Some("598")` : la frappe a
bien eu lieu (~10 touches par seconde). **Aucune différence** mesurée entre les deux variantes : la frappe ne déclenche pas de
réseau, avec ou sans le réglage. Limites : la page est `about:blank` avec un `<input>` sans lien ; la prélecture DNS ne
s'amorce de toute façon que pour des liens, et ce scénario n'en contient pas, donc il **ne prouve pas** l'utilité du réglage
(on le garde par défense, comme `engine.rs`). Dans la sonde, le réglage est posé **après** `build_as_child` (le contenu est
déjà chargé), alors que la production le pose avant tout chargement. Limite de `measure.sh` : un `send()` sans adresse sur
socket déjà connectée n'est pas tracé.
