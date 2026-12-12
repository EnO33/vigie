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

Most scenarios are a single run. W1 "normal load" ran 4 times (same order every time); `w1slow` was replayed by the review of PR #132, and W3 was replayed on 2026-11-30.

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
  the log is out of order (notifications of the old URL, a `Finished` whose `uri()` is `/slow2`, then
  `Started`/`Committed`/`Finished` of the error page). A single run: draw no fine-grained rule from it.
  Which load that `Finished` ends is **not verified** for a refused port: `uri()` is the view's current URI, not the
  URI of the load that ended. The GIR doc of `load-failed` (`/usr/share/gir-1.0/WebKit2-4.1.gir` l. 34473-34479) says
  `load-changed` is always emitted with `Finished` right after `load-failed`, and the `measure_282` section below
  shows it (case 1 bis: `load-failed Started uri=/hang`, then `load-changed Finished uri()=/nocontent`). So the
  `/slow2` `Finished` probably ends the failed load. W1 did not log `load-failed`: only a replay settles it.
- **Conclusion**: do **not** follow loads through the notification alone. A rule compatible with these measurements:
  the notification for **same-document** changes (`pushState`, `replaceState`, `#fragment`, Back/Forward);
  `Committed` for **loads** (which is what production publishes, `engine.rs:130`). Both carry the same URL during a
  load started by the page: deduplicate a URL equal to the last one displayed. Telling a same-document change from a
  load when the notification arrives was not measured in W1; it was measured later by #126 (next bullet).
- **Not verified**: HTTP redirects; a `title`-only change; `replaceState` with the same URL (not tested); load failure; `with_url`.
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
- Guarantee (#537): GTK routes keys in the UI process, and a click gives GTK focus to the clicked view without any
  `WebView::focus()` call. `click_moves_gtk_focus` (`tests/x11.rs`, openbox) reads `is_focus()` of each view in
  `connect_event_after` on its real XTest button press: it is true for the clicked view at the end of the press
  dispatch (3 bar/page rounds), and the other view receives no press. Not verified: under load, and that the
  isolated press is what a key queued right after it sees (no key is sent in this test).
  `document.hasFocus()` is the web process's asynchronous echo of that focus, not the proof of routing.
- Under a window manager (`tools/engine/wm_focus_scenario.sh`, #259, openbox 3.6.1 only; Mutter, KWin, i3 and WSLg
  are **not verified**): with the single shared `gtk::Layout` (#258) keys follow the last click, bar to page and page
  to bar, with a focus poll between the two clicks, and an AI-keys field receives its keys. Typing after a click
  outside any field leaves the URL bar pixels and the page `<input>` unchanged (nothing else is checked). A page script that calls `window.focus()` and `input.focus()` every 50 ms does not take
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
(`env_commit` is the PR's commit, probe included; `env_command` records `tools/spike-moteur/measure.sh`, the script that `tools/engine/measure-shell.sh` always delegates to.)

Without strace, the same scenario (`probe w3`) prints `valeur.len = Some("598")`: the typing did happen
(~10 keys per second). **No difference** measured between the two variants: typing triggers no network traffic, with or
without the setting. Limits: the page is `about:blank` with an `<input>` and no link; this scenario has no link, and whether DNS prefetching only applies to links is **not verified** (no WebKit source cited), so it **does not prove** the setting is useful (we keep it as a defence,
like `engine.rs`). In the probe, the setting is applied **after** `build_as_child` (the content is already loaded),
whereas production applies it before any load. A limit of `measure.sh`: a `send()` without an address on an already
connected socket is not traced.

## Measured by #282 (cases 1 to 3 of the `UrlTracker` rule of #137)

Environment: Docker container on WSL2 (`Linux 6.6.87.2-microsoft-standard-WSL2`), Debian 13, Xvfb via `xvfb-run -a`, no
window manager, WebKitGTK **2.54.3** (`pkg-config --modversion webkit2gtk-4.1`), wry **0.57.4**, tao **0.37.3**
(`Cargo.lock`), base commit `0038738`, on 2026-12-03. Views use `with_incognito(true)`. Production code unchanged.

Scenario `measure_282` of `crates/vigie-adapter-wry/tests/x11.rs`, **log only**, enabled by `VIGIE_MEASURE_282=1`. It
connects raw handlers to the page view (`uri` notify with `is_loading()`, `load-changed`, `is-loading` notify,
`load-failed`) next to `WryPageEngine`, and prints the `PageEvent`s (`engine` lines) in the same timeline. Replay, from the
repository root:

```
VIGIE_REQUIRE_X11=1 VIGIE_MEASURE_282=1 xvfb-run -a cargo test -p vigie-adapter-wry --test x11 2>&1 | grep -E '^(------| *[0-9]+ms )'
```

Server responses added to the test server: `/nocontent` (204), `/attach` (200 + `Content-Disposition: attachment`,
refused by the download handler), `/hang` (answers after `TIMEOUT` + 2 s). Pages: `/p-nocontent`, `/p-attach`, `/stopper`
(`<img src=/slow>`, a navigation at +300 ms, `pushState('/route2')` at +600 ms), `/hang-page` (`<img src=/hang>`,
`pushState('/route3')` at 1500 ms). The whole scenario ran **twice**: the sequences of `raw` and `engine` lines are
identical (only the ms and the port differ). The log below is run 1, verbatim, ms since the scenario start; `P` is the
port 44515. `WebUrl(<N bytes>)` hides the URL (26 = `/spa`, 29 = `/route2`).

```
------ case 1: /spa loading /slow, host load /nocontent
     (setup: host load(/spa), see replay; lines before the first host load below omitted)
    0ms host   load(/spa)
    0ms raw    uri-notify uri()=Some("http://127.0.0.1:40501/spa") is_loading=true
    2ms raw    load-failed Committed uri=http://127.0.0.1:40501/route2 error=Error { domain: WebKitNetworkError, code: 302, message: "Load request cancelled" }
    2ms raw    load-changed Finished uri()=Some("http://127.0.0.1:40501/spa")
    3ms engine TitleChanged(PageTitle("s"))
    3ms engine LoadFinished
    5ms raw    load-changed Started uri()=Some("http://127.0.0.1:40501/spa")
    6ms engine LoadStarted
    7ms raw    load-changed Committed uri()=Some("http://127.0.0.1:40501/spa")
    9ms engine TitleCleared
    9ms engine UrlChanged(WebUrl(<26 bytes>))
    9ms engine TitleChanged(PageTitle("s"))
  310ms raw    uri-notify uri()=Some("http://127.0.0.1:40501/route2") is_loading=true
  312ms engine UrlChanged(WebUrl(<29 bytes>))
  801ms host   load(/nocontent)
  801ms raw    uri-notify uri()=Some("http://127.0.0.1:40501/nocontent") is_loading=true
  804ms raw    load-failed Committed uri=http://127.0.0.1:40501/route2 error=Error { domain: WebKitNetworkError, code: 302, message: "Load request cancelled" }
  804ms raw    load-changed Finished uri()=Some("http://127.0.0.1:40501/nocontent")
  804ms raw    load-changed Started uri()=Some("http://127.0.0.1:40501/nocontent")
  805ms engine LoadFinished
  805ms engine LoadStarted
  806ms raw    is-loading -> false
  806ms raw    uri-notify uri()=Some("http://127.0.0.1:40501/route2") is_loading=false
  806ms raw    load-failed Started uri=http://127.0.0.1:40501/nocontent error=Error { domain: WebKitPolicyError, code: 102, message: "Frame load interrupted" }
  806ms raw    load-changed Finished uri()=Some("http://127.0.0.1:40501/route2")
  807ms engine LoadFinished
------ case 1: /spa loading /slow, host load /attach
     (setup: host load(/spa), see replay; lines before the first host load below omitted)
    0ms host   load(/spa)
    0ms raw    is-loading -> true
    0ms raw    uri-notify uri()=Some("http://127.0.0.1:40501/spa") is_loading=true
    2ms raw    load-changed Started uri()=Some("http://127.0.0.1:40501/spa")
    4ms engine LoadStarted
    5ms raw    load-changed Committed uri()=Some("http://127.0.0.1:40501/spa")
    6ms engine TitleCleared
    6ms engine UrlChanged(WebUrl(<26 bytes>))
    9ms engine TitleChanged(PageTitle("s"))
  308ms raw    uri-notify uri()=Some("http://127.0.0.1:40501/route2") is_loading=true
  309ms engine UrlChanged(WebUrl(<29 bytes>))
  801ms host   load(/attach)
  801ms raw    uri-notify uri()=Some("http://127.0.0.1:40501/attach") is_loading=true
  804ms raw    load-failed Committed uri=http://127.0.0.1:40501/route2 error=Error { domain: WebKitNetworkError, code: 302, message: "Load request cancelled" }
  804ms raw    load-changed Finished uri()=Some("http://127.0.0.1:40501/attach")
  804ms raw    load-changed Started uri()=Some("http://127.0.0.1:40501/attach")
  805ms engine LoadFinished
  805ms engine LoadStarted
  809ms raw    is-loading -> false
  809ms raw    uri-notify uri()=Some("http://127.0.0.1:40501/route2") is_loading=false
  809ms raw    load-failed Started uri=http://127.0.0.1:40501/attach error=Error { domain: WebKitPolicyError, code: 102, message: "Frame load interrupted" }
  809ms raw    load-changed Finished uri()=Some("http://127.0.0.1:40501/route2")
  810ms engine LoadFinished
------ case 1 bis: /hang load replaced by host load /nocontent
     (setup: host load(/spa), see replay; lines before the first host load below omitted)
    0ms host   load(/spa)
    0ms raw    is-loading -> true
    0ms raw    uri-notify uri()=Some("http://127.0.0.1:40501/spa") is_loading=true
    2ms raw    load-changed Started uri()=Some("http://127.0.0.1:40501/spa")
    4ms engine LoadStarted
    8ms raw    load-changed Committed uri()=Some("http://127.0.0.1:40501/spa")
   10ms engine TitleCleared
   10ms engine UrlChanged(WebUrl(<26 bytes>))
   10ms engine TitleChanged(PageTitle("s"))
  311ms raw    uri-notify uri()=Some("http://127.0.0.1:40501/route2") is_loading=true
  312ms engine UrlChanged(WebUrl(<29 bytes>))
  801ms host   load(/hang)
  801ms raw    uri-notify uri()=Some("http://127.0.0.1:40501/hang") is_loading=true
  804ms raw    load-failed Committed uri=http://127.0.0.1:40501/route2 error=Error { domain: WebKitNetworkError, code: 302, message: "Load request cancelled" }
  804ms raw    load-changed Finished uri()=Some("http://127.0.0.1:40501/hang")
  804ms raw    load-changed Started uri()=Some("http://127.0.0.1:40501/hang")
  805ms engine LoadFinished
  805ms engine LoadStarted
 1303ms host   load(/nocontent)
 1303ms raw    uri-notify uri()=Some("http://127.0.0.1:40501/nocontent") is_loading=true
 1304ms raw    load-failed Started uri=http://127.0.0.1:40501/hang error=Error { domain: WebKitNetworkError, code: 302, message: "Load request cancelled" }
 1304ms raw    load-changed Finished uri()=Some("http://127.0.0.1:40501/nocontent")
 1305ms engine LoadFinished
 1307ms raw    load-changed Started uri()=Some("http://127.0.0.1:40501/nocontent")
 1308ms engine LoadStarted
 1309ms raw    is-loading -> false
 1309ms raw    uri-notify uri()=Some("http://127.0.0.1:40501/route2") is_loading=false
 1309ms raw    load-failed Started uri=http://127.0.0.1:40501/nocontent error=Error { domain: WebKitPolicyError, code: 102, message: "Frame load interrupted" }
 1309ms raw    load-changed Finished uri()=Some("http://127.0.0.1:40501/route2")
 1310ms engine LoadFinished
------ case 1 bis: /hang load replaced by host load /attach
     (setup: host load(/spa), see replay; lines before the first host load below omitted)
    0ms host   load(/spa)
    0ms raw    is-loading -> true
    0ms raw    uri-notify uri()=Some("http://127.0.0.1:40501/spa") is_loading=true
    2ms raw    load-changed Started uri()=Some("http://127.0.0.1:40501/spa")
    4ms engine LoadStarted
    5ms raw    load-changed Committed uri()=Some("http://127.0.0.1:40501/spa")
    6ms engine TitleCleared
    6ms engine UrlChanged(WebUrl(<26 bytes>))
    9ms engine TitleChanged(PageTitle("s"))
  308ms raw    uri-notify uri()=Some("http://127.0.0.1:40501/route2") is_loading=true
  309ms engine UrlChanged(WebUrl(<29 bytes>))
  800ms host   load(/hang)
  801ms raw    uri-notify uri()=Some("http://127.0.0.1:40501/hang") is_loading=true
  803ms raw    load-failed Committed uri=http://127.0.0.1:40501/route2 error=Error { domain: WebKitNetworkError, code: 302, message: "Load request cancelled" }
  803ms raw    load-changed Finished uri()=Some("http://127.0.0.1:40501/hang")
  803ms raw    load-changed Started uri()=Some("http://127.0.0.1:40501/hang")
  805ms engine LoadFinished
  805ms engine LoadStarted
 1301ms host   load(/attach)
 1301ms raw    uri-notify uri()=Some("http://127.0.0.1:40501/attach") is_loading=true
 1303ms raw    load-failed Started uri=http://127.0.0.1:40501/hang error=Error { domain: WebKitNetworkError, code: 302, message: "Load request cancelled" }
 1303ms raw    load-changed Finished uri()=Some("http://127.0.0.1:40501/attach")
 1304ms engine LoadFinished
 1305ms raw    load-changed Started uri()=Some("http://127.0.0.1:40501/attach")
 1306ms engine LoadStarted
 1309ms raw    is-loading -> false
 1309ms raw    uri-notify uri()=Some("http://127.0.0.1:40501/route2") is_loading=false
 1309ms raw    load-failed Started uri=http://127.0.0.1:40501/attach error=Error { domain: WebKitPolicyError, code: 102, message: "Frame load interrupted" }
 1309ms raw    load-changed Finished uri()=Some("http://127.0.0.1:40501/route2")
 1310ms engine LoadFinished
------ case 2: page /p-nocontent
     (setup: host load(/spa), see replay; lines before the first host load below omitted)
  801ms host   load(/p-nocontent)
  801ms raw    uri-notify uri()=Some("http://127.0.0.1:40501/p-nocontent") is_loading=true
  804ms raw    load-failed Committed uri=http://127.0.0.1:40501/route2 error=Error { domain: WebKitNetworkError, code: 302, message: "Load request cancelled" }
  804ms raw    load-changed Finished uri()=Some("http://127.0.0.1:40501/p-nocontent")
  804ms raw    load-changed Started uri()=Some("http://127.0.0.1:40501/p-nocontent")
  805ms engine LoadFinished
  805ms engine LoadStarted
  810ms raw    load-changed Committed uri()=Some("http://127.0.0.1:40501/p-nocontent")
  811ms engine TitleCleared
  811ms engine UrlChanged(WebUrl(<34 bytes>))
 1112ms raw    load-failed Committed uri=http://127.0.0.1:40501/p-nocontent error=Error { domain: WebKitNetworkError, code: 302, message: "Load request cancelled" }
 1112ms raw    load-changed Finished uri()=Some("http://127.0.0.1:40501/p-nocontent")
 1112ms raw    load-changed Started uri()=Some("http://127.0.0.1:40501/p-nocontent")
 1114ms engine LoadFinished
 1114ms engine LoadStarted
 1116ms raw    is-loading -> false
 1116ms raw    uri-notify uri()=Some("http://127.0.0.1:40501/p-nocontent") is_loading=false
 1116ms raw    load-failed Started uri=http://127.0.0.1:40501/nocontent error=Error { domain: WebKitPolicyError, code: 102, message: "Frame load interrupted" }
 1116ms raw    load-changed Finished uri()=Some("http://127.0.0.1:40501/p-nocontent")
 1118ms engine LoadFinished
 1412ms raw    uri-notify uri()=Some("http://127.0.0.1:40501/route2") is_loading=false
 1413ms engine UrlChanged(WebUrl(<29 bytes>))
------ case 2: page /p-attach
     (setup: host load(/spa), see replay; lines before the first host load below omitted)
  801ms host   load(/p-attach)
  801ms raw    uri-notify uri()=Some("http://127.0.0.1:40501/p-attach") is_loading=true
  804ms raw    load-failed Committed uri=http://127.0.0.1:40501/route2 error=Error { domain: WebKitNetworkError, code: 302, message: "Load request cancelled" }
  804ms raw    load-changed Finished uri()=Some("http://127.0.0.1:40501/p-attach")
  804ms raw    load-changed Started uri()=Some("http://127.0.0.1:40501/p-attach")
  805ms engine LoadFinished
  805ms engine LoadStarted
  806ms raw    load-changed Committed uri()=Some("http://127.0.0.1:40501/p-attach")
  807ms engine TitleCleared
  807ms engine UrlChanged(WebUrl(<31 bytes>))
 1109ms raw    load-failed Committed uri=http://127.0.0.1:40501/p-attach error=Error { domain: WebKitNetworkError, code: 302, message: "Load request cancelled" }
 1109ms raw    load-changed Finished uri()=Some("http://127.0.0.1:40501/p-attach")
 1109ms raw    load-changed Started uri()=Some("http://127.0.0.1:40501/p-attach")
 1110ms engine LoadFinished
 1110ms engine LoadStarted
 1114ms raw    is-loading -> false
 1114ms raw    uri-notify uri()=Some("http://127.0.0.1:40501/p-attach") is_loading=false
 1114ms raw    load-failed Started uri=http://127.0.0.1:40501/attach error=Error { domain: WebKitPolicyError, code: 102, message: "Frame load interrupted" }
 1114ms raw    load-changed Finished uri()=Some("http://127.0.0.1:40501/p-attach")
 1115ms engine LoadFinished
 1409ms raw    uri-notify uri()=Some("http://127.0.0.1:40501/route2") is_loading=false
 1410ms engine UrlChanged(WebUrl(<29 bytes>))
------ case 2: page /stopper
     (setup: host load(/spa), see replay; lines before the first host load below omitted)
  801ms host   load(/stopper)
  801ms raw    uri-notify uri()=Some("http://127.0.0.1:40501/stopper") is_loading=true
  804ms raw    load-failed Committed uri=http://127.0.0.1:40501/route2 error=Error { domain: WebKitNetworkError, code: 302, message: "Load request cancelled" }
  804ms raw    load-changed Finished uri()=Some("http://127.0.0.1:40501/stopper")
  804ms raw    load-changed Started uri()=Some("http://127.0.0.1:40501/stopper")
  805ms engine LoadFinished
  805ms engine LoadStarted
  810ms raw    load-changed Committed uri()=Some("http://127.0.0.1:40501/stopper")
  811ms engine TitleCleared
  811ms engine UrlChanged(WebUrl(<30 bytes>))
  813ms raw    load-failed Committed uri=http://127.0.0.1:40501/stopper error=Error { domain: WebKitNetworkError, code: 302, message: "Load request cancelled" }
  813ms raw    load-changed Finished uri()=Some("http://127.0.0.1:40501/stopper")
  813ms raw    load-changed Started uri()=Some("http://127.0.0.1:40501/stopper")
  814ms engine LoadFinished
  814ms engine LoadStarted
 1110ms raw    is-loading -> false
 1110ms raw    uri-notify uri()=Some("http://127.0.0.1:40501/stopper") is_loading=false
 1110ms raw    load-failed Started uri=http://127.0.0.1:40501/slow error=Error { domain: WebKitNetworkError, code: 302, message: "Load request cancelled" }
 1110ms raw    load-changed Finished uri()=Some("http://127.0.0.1:40501/stopper")
 1111ms engine LoadFinished
 1412ms raw    uri-notify uri()=Some("http://127.0.0.1:40501/route2") is_loading=false
 1413ms engine UrlChanged(WebUrl(<29 bytes>))
------ case 3: /hang-page, host load(#frag), Back, page pushState at 1500 ms
    0ms host   load(/hang-page)
    0ms raw    is-loading -> true
    0ms raw    uri-notify uri()=Some("http://127.0.0.1:40501/hang-page") is_loading=true
    2ms raw    load-changed Started uri()=Some("http://127.0.0.1:40501/hang-page")
    4ms engine LoadStarted
    5ms raw    load-changed Committed uri()=Some("http://127.0.0.1:40501/hang-page")
    6ms engine UrlChanged(WebUrl(<32 bytes>))
  401ms host   load(/hang-page#frag)
  401ms raw    uri-notify uri()=Some("http://127.0.0.1:40501/hang-page#frag") is_loading=true
  702ms host   history(Back)
  702ms raw    uri-notify uri()=Some("http://127.0.0.1:40501/hang-page") is_loading=true
 1509ms raw    uri-notify uri()=Some("http://127.0.0.1:40501/route3") is_loading=true
```

### Answers

**Case 1: same-origin host load that does not commit** (`/nocontent`, `/attach`, and with a cancelled `/hang` load).

- **`is-loading` does turn false before the end of the navigation**, in all four runs: `host load(new)` →
  `uri-notify(new, loading=true)` → `load-failed Committed(old)` (code 302) → `load-changed Finished` →
  `load-changed Started(new)` → `is-loading → false` → `uri-notify(old, loading=false)` →
  `load-failed Started(new)` → `Finished(old)`.
- **`load-failed` fires, phase `Started`**, `failing_uri` = the refused target (`/nocontent`, `/attach`), domain
  `WebKitPolicyError`, code **102** ("Frame load interrupted"), **after** `is-loading → false`.
- **No leak observed**: `UrlChanged(/nocontent | /attach)` is **never** emitted through `WryPageEngine`. The last `uri`
  notification is the **old** URL (`/route2`, `loading=false`), deduplicated against the one already shown. The leak of
  the issue needs a `uri-notify(new)` **after** `is-loading → false`, and here the only `uri-notify(new)` comes
  **before** it.
- A `load-failed` of the **committed** old load always reports phase **`Committed`**, code 302 ("Load request cancelled").
  A cancelled **provisional** old load (`/hang`, never committed, case 1 bis) reports phase **`Started`**, domain
  `WebKitNetworkError`, code 302, with `failing_uri` = the old `/hang`, **before** `Started(new)`. A rule that clears a
  `pending` flag on any `Started` failure would clear it at that point, too early; one that checks `failing_uri` against
  the target, or the policy error code 102, would not.

**Case 2: page navigation that does not commit during a sub-resource load.** Not reproduced for `/nocontent`, `/attach`
and `/stopper`.

- Starting the navigation cancels the sub-resource load of the old document (`load-failed Committed(/p-nocontent) 302`);
  WebKit then reports `Started`, and `is-loading → false` follows within about 4 ms with `load-failed Started` (code
  102 for `/nocontent` and `/attach`, **network error 302 for `/stopper`**, `failing_uri` = `/slow`).
- `pushState` at +300 ms is emitted: `uri-notify(/route2, loading=false)` then `UrlChanged(/route2)` about 300 ms after
  `is-loading → false`, **after** `LoadFinished`, never hidden.
- Limit: the only pending load is the `<img>` of the old document, which a navigation cancels. A load that survives the
  provisional failure (long poll, `EventSource`, a second frame) was **not measured**.

**Case 3: host same-document navigation on a page that never finishes loading.** The host `load(#frag)` and Back
produce **no `load-changed` at all** (neither `Started`, nor `Committed`, nor `Finished`) and no `is-loading` change:
only `uri-notify(…#frag, loading=true)` and `uri-notify(/hang-page, loading=true)`. The page `pushState` at 1500 ms gives
`uri-notify(/route3, loading=true)` and **no `UrlChanged` for the remaining 9.7 s** (up to `TIMEOUT`, `/hang` still
pending). The residual limit of #137 is **confirmed**, and also holds for the `load(#frag)` alone; neither navigation
emitted `UrlChanged` through the engine, even the host ones.

### Input for the follow-up story (criteria of the architect decision)

- (a) `load-failed` in phase `Started` for `/nocontent`, `/attach` and `/stopper`: **holds** (code 102 for the first two,
  302 for `/stopper`).
- (b) a cancelled committed old load never reports phase `Started`: **holds**; but a cancelled **provisional** old load
  does (case 1 bis, `/hang`, `failing_uri` = the old URL).
- Case 1 (a `LoadingStopped` that validates before the new commit): the sequence is present (`is-loading → false`
  during the refused host load) but **no URL leaked** in these runs because the last notification carries the old URL.
- Case 2: not reproduced, no rule needed for these three pages. Case 3: confirmed, and **no `Started`/`Committed`** for a
  host same-document navigation: the `pending` flag of rule R would be set by `HostNavigation` and never cleared.

### Not verified

- Other servers or WebKitGTK versions; a desktop machine; a window manager; the variance beyond two runs.
- Cases 2 and 3 with a sub-resource that survives a navigation (EventSource, XHR, iframe); a download refused after a
  redirect; HTTP redirects.
- That the leak of case 1 cannot happen with another timing (`is-loading → false` followed by `uri-notify(new)`): not
  observed, not excluded.
