# Mesures de `vigie-shell` (epic #40, story #51)

Toutes les mesures portent sur `target/release/vigie-shell` (`cargo build --release -p vigie-shell --locked`),
sous Xvfb, au commit `723dc1317f9ff150e8c195e232d13221dd689a46` (`main` après #80). Commandes lancées depuis
la racine du dépôt ; les scripts sont dans `tools/engine/`.

**Environnement** (consigné par `tools/engine/measure-shell.sh`) : conteneur Docker sur WSL2
(`Linux 6.6.87.2-microsoft-standard-WSL2 x86_64`), 16 cœurs, 16 335 032 ko de RAM, Debian 13 (trixie),
WebKitGTK `pkg-config --modversion webkit2gtk-4.1` = **2.54.3**, wry **0.57.3**, tao **0.37.3** (`Cargo.lock`).
Ce n'est pas une machine de bureau : les durées valent pour cet environnement seulement.

Le reviewer relance : `tools/engine/measure-scenarios.sh startup` (10 démarrages, nombre fixe) et `tools/engine/measure-scenarios.sh nonet`.

## 1. Démarrage — vert

Commande (page locale servie sur `127.0.0.1`, port libre) :

```
tools/engine/measure-shell.sh startup --runs 10 -- target/release/vigie-shell --ready-marker http://127.0.0.1:<port>/
```

Résultat : `startup_median_ms=271`, `startup_min_ms=270`, `startup_max_ms=282`. Seuil de l'epic : médiane < 1 s → **tenu**.
Le marqueur est émis au premier `LoadFinished` (page locale, donc sans latence réseau). Il sort aussi sur une URL injoignable (`http://127.0.0.1:1/`) : le scénario vérifie donc le serveur avant.

## 2. Zéro connexion non initiée — vert

```
tools/engine/measure-shell.sh network --duration 60 -- target/release/vigie-shell --ready-marker
```

Résultat : `network_calls=0` (aucun `connect`/`sendto`/`sendmsg`/`sendmmsg` `AF_INET`/`AF_INET6`) pendant 60 s,
WebKitGTK 2.54.3. Limite de `measure.sh` : un `send()` sans adresse sur une socket déjà connectée n'est pas tracé ;
comme aucun `connect` inet n'apparaît, aucune socket inet connectée n'existe.

## 3. Trafic d'une vraie page — vert, rien d'orphelin

```
tools/engine/measure-scenarios.sh real https://example.org/
tools/engine/measure-scenarios.sh real https://www.debian.org/
```

Chacun lance `strace -f -e trace=network -s 512` pendant 60 s (`timeout -s INT 60`), puis
`tools/engine/net_attribution.py` rattache chaque destination (`connect`, `sendto`, `sendmsg`, `sendmmsg`, IPv4 et
IPv6 ; test : `net_attribution_test.sh`) à un nom : les réponses DNS lues dans les tampons
`recvfrom` (port 53) donnent IP → nom demandé. Les `connect` de port 0 (sondage de route de `getaddrinfo`, aucun
paquet) et la boucle locale (résolveur Docker `127.0.0.11:53`) sont écartés. Plusieurs noms sur une même IP (CDN)
sont tous listés. Un résolveur non loopback (`resolv.conf` hors Docker) apparaîtrait `NON-RATTACHEE` sur le port 53.

| Page | Destination | Nom rattaché |
|---|---|---|
| `https://example.org/` | `172.66.157.237:443` | `example.org` |
| `https://www.debian.org/` (page plus riche : CSS, images, même hôte) | `130.89.148.77:443` | `www.debian.org` |

Une exécution précédente d'`example.org` a donné `104.20.26.136:443` (rotation du CDN) : l'IP change, le nom non.
**Aucune destination non rattachable** (ni OCSP, ni prefetch, ni rapport, ni télémétrie) : aucune issue `type:bug`.
Limite : `www.debian.org` n'a servi toutes ses ressources que depuis son propre hôte ; une page à ressources
tierces n'a pas été mesurée.

## 4. Survie au crash du rendu — vert

```
tools/engine/measure-scenarios.sh crash
```

Le script lance le shell sur une page de titre « Vigie crash », envoie `kill -9` au `WebKitWebProcess` (enfant direct),
attend 3 s. Résultat : `web_process_vivant=non`, `shell_state=S (sleeping)` (`/proc/<pid>/status`),
`titre_lisible=oui` (`tools/engine/find_window_title.py`). `vigie-shell` survit et le titre reste lisible.
Non mesuré : ce que l'utilisateur voit à la place de la page (le shell n'affiche pas de message de crash).

## 5. Rien en clair sur disque (fait F5 de l'ADR-0005) — vert

```
tools/engine/measure-scenarios.sh disk
```

`HOME` et `XDG_{CONFIG,DATA,CACHE,STATE}_HOME` pointent vers un répertoire vide ; la page pose un cookie
(`document.cookie`) et une valeur `localStorage` uniques, le titre « Vigie stocke » prouve que le script a tourné ;
fermeture par `SIGTERM` (pas de fermeture de fenêtre par l'utilisateur : non mesuré). `find "$HOME" -type f` :
13 fichiers sur la première exécution, tous des caches système (Mesa : `$HOME/ca/mesa_shader_cache_db/` ; le
reviewer en a compté 108 avec fontconfig et `dconf/user` : le nombre dépend de l'environnement), aucun fichier de WebKit (ni cookies, ni stockage local, ni cache HTTP).
`grep -rF` du cookie et de la valeur `localStorage` : **0** fichier chacun. F5 confirmé sur ce scénario.
Limite : les caches système dépendent du pilote et ne contient pas de données de page ; il n'a pas été analysé plus loin.

## 6. Iframes `file:` et `data:` — couvertes

```
tools/engine/measure-scenarios.sh iframes
```

Page locale (`http://127.0.0.1:<port>/`) avec quatre iframes : `http://127.0.0.1:<port>/child.html` (témoin),
`data:text/html,…`, `file:///etc/passwd`, `file://<sonde>` (fichier créé pour l'occasion). Chaque iframe
exécutable envoie un `postMessage` qui complète le titre de la fenêtre.

- témoin `http` : chargé (titre `iframes:http`), donc la méthode fonctionne ;
- `data:` : **non chargé** (le titre n'est pas `iframes:data,http`) → bloqué, y compris en sous-cadre ;
- `file:` : **aucune ouverture** de la sonde par `openat` (`strace -f -e trace=openat`) → bloqué.

Limite : le blocage de `file:` depuis une page `http` est aussi une règle propre de WebKit ; la mesure ne distingue
pas le gestionnaire de navigation de cette règle pour `file:`. Pour `data:`, WebKit l'autorise normalement dans une
page `http` : le blocage est attribuable au gestionnaire (`policy.rs`), par inférence (non isolé par un test sans gestionnaire).

## 7. Avec l'interface (epic #84, story #96)

Mesures sur `target/release/vigie-shell` au commit `fd87c4f21165739d0258f710b7b03907ff34f180` (`main` après #112, interface
composée), même machine et même WebKitGTK **2.54.3** (wry 0.57.3, tao 0.37.3) que ci-dessus, le 2026-11-30. Commandes
lancées depuis la racine ; l'interface fait partie du binaire mesuré (pas d'option pour la désactiver).

| Critère | Commande | Résultat | Seuil |
|---|---|---|---|
| Démarrage | `tools/engine/measure-scenarios.sh startup` | 10 essais : médiane **277 ms**, min 271, max 293 | médiane < 1 s : **tenu** |
| Réseau | `tools/engine/measure-scenarios.sh nonet` | 60 s sans URL, interface affichée : `network_calls=0` | 0 connexion `AF_INET`/`AF_INET6` : **tenu** |
| Crash du rendu | `tools/engine/measure-scenarios.sh crash` | processus de rendu tué, shell vivant (`S`), titre lisible | inchangé |
| Bascule | `tools/engine/measure-scenarios.sh switch` | voir ci-dessous | < 100 ms : **tenu** |
| Mémoire | `tools/engine/measure-scenarios.sh memory --tabs N` | voir ci-dessous | aucun (décision 3 du PO) |

**Écart de démarrage.** 271 ms médiane sans interface (§1), 277 ms avec : +6 ms, min identique (271 ms), dispersion de 22 ms.
L'écart est dans le bruit de la mesure ; sa cause n'est **pas cherchée**. Le marqueur est émis au premier `LoadFinished`
de la page : que la vue d'interface soit chargée à ce moment n'est **pas vérifié**.

**Réseau et vue d'interface.** Aucune connexion `AF_INET`/`AF_INET6` pendant les 60 s avec l'interface affichée : aucune
ressource n'est donc chargée depuis le réseau, par aucune vue, interface comprise. La capture (`strace -f`) ne rattache pas
les appels à une vue : l'attribution à la vue d'interface vient de ce que le total est nul. La page d'interface porte aussi une CSP
`default-src 'none'` (`crates/vigie-adapter-wry/assets/chrome.html`), non testée ici.

**Bascule d'onglet (`switch`).** 10 onglets (l'onglet 1 sur une page de fond rouge `#f00`, les 9 autres vides), 20 bascules
alternées entre l'onglet 1 et l'onglet 10. La méthode diffère de celle de `interface.md` §5 : l'adaptateur n'expose pas la vue
interne (pas de crochet `draw`), et ajouter un crochet de mesure au code de production sortait de la story. Le script pilote donc
le binaire réel de l'extérieur (`tools/engine/ui_drive.py`, XTest + `XGetImage`) : t0 juste après le clic envoyé (`XFlush`), t1 quand le
pixel au centre de la zone des pages prend la couleur attendue, lu sur le serveur X. Cela mesure
clic → IPC → cœur → `hide`/`show` → pixel : une **borne haute** de la latence perçue, là où §5 (médiane 11,40 ms, sans interface)
donnait une borne basse jusqu'au premier `draw`.

- vers la page rouge (le rouge n'apparaît qu'après `show`) : médiane **3,96 ms**, min 3,52, max 4,37 (10 bascules) ;
- vers l'onglet vide : médiane 2,29 ms, min 2,11, max 2,43 (10 bascules). Un onglet vide s'affiche **en noir** (pixel `000000`
  mesuré), pas en blanc. Le noir apparaît dès le `hide` de l'onglet quitté : cette direction est une borne basse, le seuil s'applique à la direction « page » ;
- 20 bascules : médiane 2,98 ms, min 2,11, max 4,37. Seuil de 100 ms : **non atteint**, pas de commentaire à poster sur #84.

Limite : Xvfb sans gestionnaire de fenêtres ni compositeur, 1 essai de 20 bascules (un seul lancement) ; le pixel lu est celui du serveur X, pas ce qu'un écran afficherait.

**Mémoire (`memory --tabs N`).** RSS = somme des `VmRSS` (`/proc/<pid>/status`) du shell et de tous ses descendants
(`/proc/<pid>/task/*/children`). Stabilisée : deux relevés à 2 s d'intervalle diffèrent de moins de 1 % (30 s au plus). Un seul lancement par N.

| Onglets | RSS totale | Stabilisée | Processus | `WebKitWebProcess` |
|---|---|---|---|---|
| 1 | 678 044 ko (662 Mo) | oui | 5 | 2 |
| 10 | 1 113 448 ko (1 087 Mo) | oui | 14 | 2 |

Une somme de RSS compte plusieurs fois les bibliothèques partagées : c'est une borne haute de la mémoire réellement occupée. Le nombre de
`WebKitWebProcess` (2, quel que soit N) est celui observé ; pourquoi 2 (une vue d'interface et un processus partagé par les pages ?) n'est **pas vérifié**.
Les 9 onglets supplémentaires coûtent 435 404 ko, soit environ 48 Mo par onglet vide ; une page vide n'est pas représentative d'une vraie page.

Calculs (médiane/min/max, somme des RSS, critère de stabilisation) : `tools/engine/measure-calc.sh`, testés par `tools/engine/measure-calc_test.sh`.
Le pilotage X11 reste lancé à la main (ADR-0005 §7).

## 8. Avec la barre d'URL (epic #116, story #129)

Mesures sur `target/release/vigie-shell` au commit `9a52128300afbd02ac5eb0573462db78b48a7f07` (`main` après #128, barre d'URL
composée), même machine (conteneur Docker sur WSL2, 16 cœurs, Debian 13), WebKitGTK **2.54.3**, wry **0.57.3**, tao **0.37.3**,
sous Xvfb, le 2026-12-01. Commandes lancées depuis la racine ; `cargo build --release -p vigie-shell --locked` avant.

| Critère | Commande | Résultat | Seuil |
|---|---|---|---|
| Frappe | `tools/engine/measure-scenarios.sh typing` | 60 s de frappe continue dans le champ, sans Entrée : `network_calls=0` | 0 connexion `AF_INET`/`AF_INET6` : **tenu** |
| Recherche sans moteur | `tools/engine/measure-scenarios.sh search-unconfigured` | `recette pâtes` + Entrée, aucun `config.toml`, 10 s : `network_calls=0` | 0 connexion : **tenu** |
| Démarrage | `tools/engine/measure-scenarios.sh startup` | 10 essais : médiane **283 ms**, min 271, max 294 | médiane < 1 s, barre d'URL comprise : **tenu** |

**Méthode.** `typing` et `search-unconfigured` lancent `tools/engine/shell_drive.sh` sous la mesure `strace -f` de
`measure-shell.sh network` (délègue à `tools/spike-moteur/measure.sh network` ; `connect`, `sendto`, `sendmsg`, `sendmmsg`, familles `AF_INET`/`AF_INET6` seules). Le script démarre le shell, puis `tools/engine/ui_drive.py` attend l'interface (ligne d'onglet dessinée), clique dans le champ d'adresse (150, 24) et tape par XTest : `typing` répète
`example.com`, une URL avec requête, `127.0.0.1:8080/x`, `recette pâtes`, `vigie navigateur`, `a.b.c.d` en vidant le champ entre deux textes (Ctrl+A, BackSpace), pendant 62 s (les 60 s de mesure
démarrent au marqueur) ; `search` tape le texte puis Entrée. Chaque caractère passe par une touche libre remappée (pas de Maj ni de disposition à gérer ; keysym Latin-1 direct, `0x01000000 | point de code` au-delà).
`search-unconfigured` fixe `XDG_CONFIG_HOME` sur un répertoire temporaire vide et **absolu** : `config_path` ignore un chemin relatif ou vide
et lirait alors `$HOME/.config`.

**Contrôle que la saisie atteint le champ.** Un zéro n'a de sens que si la frappe arrive : avec la même chaîne (`shell_drive.sh search 127.0.0.1:PORT/b`)
et un écouteur TCP brut, le premier octet reçu est `0x16` (ClientHello TLS, schéma https par défaut). La frappe, l'accent de `pâtes` compris,
n'a en revanche **pas** été relue dans le champ : seule l'absence de connexion est mesurée pour ces textes.

Limites : Xvfb sans gestionnaire de fenêtres, un lancement par scénario ; un `send()` sans adresse sur une socket déjà connectée n'est pas tracé (limite de `measure.sh`).
Verdict calculé par `drive_verdict` puis `network_verdict` (`tools/engine/measure-calc.sh`, testés sur fixture par `measure-calc_test.sh`). `ui_drive.py` crée le fichier `VIGIE_DRIVE_OK` après une frappe ; `shell_drive.sh` le supprime si le pilote échoue ; sans ce fichier le verdict est « pilote en échec », code 1, jamais « tenu ». Cela ne prouve pas que le clic a atteint le champ : le contrôle ClientHello ci-dessus reste manuel (non scripté).

Aucun seuil non tenu : aucune issue `type:bug` ouverte.

## Synthèse

Aucun critère rouge (§1 à §8) : aucune issue `type:bug` ni `prio:p0` ouverte par cette story.
