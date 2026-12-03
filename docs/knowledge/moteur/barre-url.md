# URL bar: `uri` notification and keyboard focus (epic #116, story #119)

Environment: Docker container on WSL2 (`Linux 6.6.87.2-microsoft-standard-WSL2`), Debian 13, Xvfb via `xvfb-run -a`,
WebKitGTK **2.54.3**, wry **0.57.3**, tao **0.37.3**, base commit `be760f4`, on 2026-11-30. This is not a desktop
machine. Views always use `with_incognito(true)`. tao window 1000×600 at (0, 0) without decorations, **without a window
manager** (Xvfb only).

**Probe**: `docs/knowledge/moteur/barre-url-sonde.rs.txt` (`.txt`: not repository code). XTest driver:
`tools/engine/xtest_input.py` (`click X Y`, `type TEXT`, `type-for SECONDS`). To replay it, from the repository root:

```
mkdir -p crates/vigie-adapter-wry/examples
cp docs/knowledge/moteur/barre-url-sonde.rs.txt crates/vigie-adapter-wry/examples/probe.rs   # not committed
cargo build -p vigie-adapter-wry --example probe --offline
xvfb-run -a target/debug/examples/probe <w1|w1slow|w2|w2focus>
xvfb-run -a tools/engine/measure-shell.sh network --duration 60 --timeout 30 -- target/debug/examples/probe <w3|w3dnsoff>
```

Each scenario is a single run, except W1 "normal load" (4 runs, same order every time).

## W1. `connect_uri_notify` (`webkit2gtk-2.0.2/src/auto/web_view.rs` l. 3229)

Page served by a local server (`http://127.0.0.1:<port>/`, a non-opaque origin: `pushState` is allowed there, unlike
the interface view on `about:blank`, see `interface.md` §2). `evaluate_script` triggers each step. Full log
(`uri()` read in the callback; durations in ms since construction, inflated by the 800 ms wait between steps):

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

Answers:

- **Yes**, the notification fires, **exactly once**, on `pushState`, `replaceState`, a `#fragment` change, and
  Back/Forward within the same document. `uri()` **already holds the new URL** in the callback (fragment included).
- **Yes**, it also fires on a normal load, but **the timing depends on who starts the navigation**.
  Over 4 runs of `location.href` (page) with an instant local response: `Started` (where `uri()` still holds the
  **old** URL), then `uri-notify` (new URL), then `Committed`, `Finished`, in that order every time
  (`notify`/`Committed` gap 0 to 1 ms). This case tells nothing apart: the response is too fast.
- **Slow server (2.5 s), scenario `w1slow`** (a single run here, replayed identically by the review):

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

- **Navigation started by the page** (`location.href`): the notification arrives **with** `Committed` (2983 ms, after
  the 2.5 s wait); the old URL stays displayed until then.
- **Navigation started by the host** (`WebView::load_url`, which is what the URL bar will do): the notification fires
  **during the call, before `Started`**, i.e. **2.5 s before `Committed`**. The old page stays displayed the whole time.
  A bar that follows only the notification therefore displays a URL not yet validated by a commit, which may never be,
  above different content.
- **Failure** (refused port): the notification carries the new URL as soon as the call is made (before `Started`), then
  the log is out of order (notifications of the old URL, `Finished` of the previous page, then
  `Started`/`Committed`/`Finished` of the error page). A single run: draw no fine-grained rule from it.
- **Conclusion**: do **not** follow loads through the notification alone. A rule compatible with these measurements:
  the notification for **same-document** changes (`pushState`, `replaceState`, `#fragment`, Back/Forward);
  `Committed` for **loads** (which is what production publishes, `engine.rs:130`). Both carry the same URL during a
  load started by the page: deduplicate a URL equal to the last one displayed. Telling a same-document change from a
  load when the notification arrives was **not** measured: to be proven before #126.
- **Not verified**: HTTP redirects; a `title`-only change; `replaceState` with the same URL (no extra event observed,
  not tested); load failure; `with_url`.
- **Measured by #126** (appendix of the issue, then the X11 scenario `url_changes` through `WryPageEngine`): host
  Back/Forward between documents and the very first `load_url` are measured. `uri` notification during a host call:
  `is_loading() == true`; change started by the page: `false`. Rule adopted: emit on the notification if
  `is_loading()` is false, on `notify::is-loading` turning false and on `Committed`, deduplicated against the last URI.
  WebKit skips `pushState` entries without a user gesture during a host Back: the scenario creates its history entries
  through `load()`.

- **Measured by #137** (X11 scenario `push_state_while_loading` through `WryPageEngine`, page `/spa` = `<img src=/slow>`
  answered after 2 s + `history.pushState('/route2')` at 300 ms; one run, ms since the host `load()`):

```
  309ms pushState shown: [LoadStarted, UrlChanged(/spa), TitleChanged, UrlChanged(/route2)]      (no LoadFinished yet)
 1200ms host load same origin at 1,2 s:  no UrlChanged(/slow)
 2008ms host load same origin committed: ..., UrlChanged(/slow), LoadFinished
 1200ms host load other origin at 1,2 s: no UrlChanged(localhost/slow)
 2009ms host load other origin committed: ..., UrlChanged(localhost/slow), LoadFinished
   10ms host Back during sub-resource load: [LoadFinished, UrlChanged, LoadStarted, UrlChanged]
```

  A same-origin `pushState` shows ~300 ms after the load starts, 1.7 s before `LoadFinished`. A host `load()` (same or
  other origin) shows only at `Committed`. **Residual limit**: a host same-document Back/Forward during a sub-resource
  load stays hidden (`HostNavigation` marks the document unvalidated) until `is-loading` turns false. In the logged run
  a `LoadFinished` of the previous load preceded the Back, so the limit was **not observed** in the loading state
  (not verified). A page-initiated link click or form submit during a sub-resource load was not measured.

## W2. Keyboard focus between the interface view and the page view

Two X11 child views of the same tao window: interface at (0, 0, 300×600), page at (300, 0, 700×600), each with an
`<input id=i>` 10 px from the top-left corner. Clicks and keystrokes through XTest (`xtest_input.py`), state read
through `evaluate_script`: `[document.activeElement.id, document.hasFocus(), input.value]`.

```
xvfb-run -a target/debug/examples/probe w2          # clicks only
xvfb-run -a target/debug/examples/probe w2focus     # + the host's WebView::focus() on the target view before each click
```
```
initial :            ui ["",false,""]            page ["",false,""]
clic ui + « abc » :  ui ["i",false,"abc"]        page ["",false,""]
clic page + « xyz » :ui ["i",false,"abc"]        page ["i",false,"xyz"]
clic ui + « def » :  ui ["i",false,"abcdef"]     page ["i",false,"xyz"]
```
The output of `w2focus` is **identical** to that of `w2` (same values at all three steps).

Answers:

- **Yes**: an XTest click in the interface view's `<input>` gives it keyboard focus; keystrokes land there (`abc`)
  and not in the page view (`""`).
- **Yes**: a click in the page view takes the focus back (`xyz` in the page, the interface keeps `abc`), and a new
  click in the interface gives it back (`abcdef`).
- **The host's `WebView::focus()` is not needed with a click**: `w2focus` calls `focus()` on the view it clicks anyway,
  so it only proves that `focus()` is useless **when a click follows**. Focus **without a click** (keyboard shortcut,
  then typing in the URL bar) is **not** measured.
- Trap: `document.hasFocus()` is `false` everywhere, even in the view receiving the keystrokes, and `activeElement` of
  the view left behind stays on `i`. Do **not** use it to know which view has the focus: there is no window manager
  under Xvfb, hence no "active" window. Under openbox `document.hasFocus()` is `true` in the page view that has the
  focus. Not verified: focus without a click (Tab), the window losing focus.
- Under a window manager (`tools/engine/wm_focus_scenario.sh`, #259, openbox 3.6.1 only; Mutter, KWin, i3 and WSLg
  are **not verified**): with the single shared `gtk::Layout` (#258) keys follow the last click, bar to page and page
  to bar, including two quick clicks in a row, and an AI-keys field receives its keys. Typing after a click outside
  any field changes nothing. A page script that calls `window.focus()` and `input.focus()` every 50 ms does not take
  the focus from the bar or from an AI-keys field. Before #258 (`33b07a6`) the same scenario fails: keys sent after
  a click in the bar, in an AI-keys field or in the page `<input>` do not arrive. Limits: the bar and the keys fields
  are read as pixel digests (no IPC), so the scenario proves that a field changed, not what it holds.

## W3. Typing without network

60 s of XTest typing (`a` every 100 ms, never Enter) in the interface view's `<input>` (`with_html`):

```
xvfb-run -a tools/engine/measure-shell.sh network --duration 60 --timeout 30 -- target/debug/examples/probe w3
xvfb-run -a tools/engine/measure-shell.sh network --duration 60 --timeout 30 -- target/debug/examples/probe w3dnsoff
```

| Variant | `network_calls` (`connect`/`sendto`/`sendmsg`/`sendmmsg` `AF_INET*`) |
|---|---|
| no setting (WebKitGTK default) | **0** |
| `set_enable_dns_prefetching(false)` | **0** |

Output copied verbatim (replayed on 2026-11-30):

No setting (`w3`):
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
With `set_enable_dns_prefetching(false)` (`w3dnsoff`):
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
(`env_commit` is the PR's commit, probe included; `env_command` shows the script's old name, `measure.sh`.)

Without strace, the same scenario (`probe w3`) prints `valeur.len = Some("598")`: the typing did happen
(~10 keys per second). **No difference** measured between the two variants: typing triggers no network traffic, with or
without the setting. Limits: the page is `about:blank` with an `<input>` and no link; DNS prefetching only kicks in for
links anyway, and this scenario has none, so it **does not prove** the setting is useful (we keep it as a defence,
like `engine.rs`). In the probe, the setting is applied **after** `build_as_child` (the content is already loaded),
whereas production applies it before any load. A limit of `measure.sh`: a `send()` without an address on an already
connected socket is not traced.
