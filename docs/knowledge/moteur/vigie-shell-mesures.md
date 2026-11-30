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

## Synthèse

Aucun critère rouge : aucune issue `type:bug` ni `prio:p0` ouverte par cette story.
