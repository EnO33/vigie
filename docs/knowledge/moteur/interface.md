# Interface view under WebKitGTK: measured facts (epic #84, story #87)

Environment: Docker container on WSL2 (`Linux 6.6.87.2-microsoft-standard-WSL2`), Xvfb via `xvfb-run -a`,
WebKitGTK **2.54.3** (`pkg-config --modversion webkit2gtk-4.1`), wry **0.57.3**, tao **0.37.3** (`Cargo.lock`),
serde_json **1.0.154**, ImageMagick 7.1.1-43 (`import`, pixel reading), strace 6.13. Base commit `711e6dc`.
This is not a desktop machine: the durations hold for this environment.

**Probe**: `docs/knowledge/moteur/interface-sonde.rs.txt` (`.txt` extension: it is not repository code).
To replay it: copy it to `crates/vigie-adapter-wry/examples/probe.rs`, add `serde_json = "1.0.154"` to the crate's
`[dependencies]` (not committed), then `cargo build -p vigie-adapter-wry --example probe --offline`.
Each scenario runs with `xvfb-run -a target/debug/examples/probe <qN>`. Views always use
`with_incognito(true)`, like production views (ADR-0005 §5). tao window of 1000×600 at (0, 0), scale 1.

Each scenario from 1 to 4 is a **single run** (deterministic results: a yes/no answer or string equality);
the figures in 5 are over 20 switches; 6 is one run per case.

## 1. `with_html`: URI, origin, initial navigation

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

- Effective URI: **`about:blank`**. `location.origin` as seen by the script: **`null`** (opaque origin).
- `with_navigation_handler` receives **a single** URI during the initial load: `about:blank`, before `Started`.
- **Rule**: a navigation is admitted only if the gate is armed **and** the URI is exactly `about:blank`; every
  call disarms the gate (see the amendment in ADR-0006 §4, `docs/adr/0006-interface-onglets-en-webview.md`).
  `about:blank#frag` also reaches the handler, hence the exact match. Limit: if the engine called the handler more
  than once during the initial load, the interface view would stay empty; the test of the story that builds it
  detects this.
- Reproduced on wry 0.58.2 / WebKitGTK 2.54.3 for `with_html` **and** `load_html` (reload): one call, `about:blank` (#686).

## 2. Navigation from the interface, with the rule from 1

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

Answer: **yes, everything is refused without breaking the view** (the URI stays `about:blank`, the DOM stays readable
and modifiable). `location=`, an `<a href>` clicked by script, `location.replace` and `form.submit` go through the
handler (refused). `history.pushState` never reaches the handler: it throws `SecurityError` (opaque origin), for a
relative URL as well as an absolute one. Not verified: a real mouse click (the click is triggered by `a.click()`), and
`<a target=_blank>` / `window.open` (new window: `with_new_window_req_handler`, G7/G8 of ADR-0006, outside the story).

## 3. CSP and `evaluate_script`

CSP tested: `default-src 'none'; style-src 'unsafe-inline'; script-src 'none'` in a `<meta http-equiv>`.
The scenario sets an inline script (`inline`), an `evaluate_script` sent right after `build_as_child`, hence before
`Committed` (`pre`), then another after `Finished` (`post`); each one appends its name to `document.title`, runs
`fetch("http://127.0.0.1:<port>/…")`, `fetch("https://a.test/…")` and adds an `<img src=http://127.0.0.1:<port>/…>`.
(The story asked for `<img src=https://…>`; the probe loads it from `http://127.0.0.1`. The conclusion is a deduction from the CSP spec, `default-src 'none'` blocking by source, not by scheme; an https `<img>` was not tested.)
A local server counts the requests; `strace -f -e trace=connect` counts the `AF_INET*` `connect` calls.

```
xvfb-run -a strace -f -e trace=connect -o /tmp/q3-<v>.strace target/debug/examples/probe q3 <v>   # v = none | csp | sha
grep AF_INET /tmp/q3-<v>.strace | sed 's/^[0-9]* //' | sort | uniq -c
```

| Variant | Final title | Requests received by the local server | `AF_INET*` `connect` |
|---|---|---|---|
| `none` (control, no CSP) | `t;inline;pre;post;` | 6 (`/inline-fetch`, `/pre-fetch`, `/pre-img`, `/inline-img`, `/post-fetch`, `/post-img`) | 3 to `127.0.0.11:53` (DNS for `a.test`) + 6 to `127.0.0.1:<port>` |
| `csp` (`script-src 'none'`) | `t;pre;post;` | **0** | **0** |
| `sha` (`script-src 'sha256-…'` of the inline script) | `t;inline;pre;post;` | **0** | **0** |

(the initial title `t;` comes from the `<title>`. A single run per variant; the exact moment `pre` runs is not
established under `csp`: the title log shows it after `Finished`; the only certainty is that it runs.)

- **`evaluate_script` runs under `script-src 'none'`**, whether called before `Committed` (queued by wry, G6) or
  after `Finished`: `pre` and `post` are in the title, and the `post` callback returns its value
  (`callback post = Some("\"ret\"")`). So WebKit does not apply `script-src` to `run_javascript`. Only `script-src` is bypassed: `default-src 'none'` still blocks the injected script's `fetch` and `<img>` (see below).
- The **inline** script is blocked by `script-src 'none'` (missing from the title) and runs with the `sha256`
  hash (hash computed by `hashlib.sha256` over the exact text between `<script>` and `</script>`).
- Under the CSP, `fetch`/`<img>` created **by an `evaluate_script` script** are blocked: 0 requests, 0 `AF_INET*`
  `connect` (not even a DNS lookup for `a.test`). Without the CSP, the same calls open 6 local connections and 3 DNS ones.
- **ADR-0006 §4 CSP variant that applies: `script-src 'none'`** (the first one). The `sha256` hash is not needed as
  long as the interface has no inline script; it works if one is wanted (the interface script is inline in
  `chrome.html`: see "Consequence for the ADR" at the end of this document). Not verified: an event handler
  (`addEventListener`) and `window.ipc.postMessage` set by a script injected through `evaluate_script` or
  `with_initialization_script` under this CSP.

## 4. `serde_json` JSON in `evaluate_script`

```
xvfb-run -a target/debug/examples/probe q4
```
Page under the CSP from 3. For each string, the probe builds `serde_json::to_string(&[{"label": s}])`, evaluates
`var v = <literal>; JSON.stringify(v[0].label)` and compares the returned string with `s`.
(Reformatted, not copied verbatim from the probe output: the labels are still the probe's French, and the per-string `input=` lines are dropped.)
```
a\u{2028}b\u{2029}c                         littéral_brut_dangereux=true  identique=true
x</script>y                                  littéral_brut_dangereux=true  identique=true
q"r\s                                        littéral_brut_dangereux=false identique=true
\u{2028}</script>"\\u{2029}                  littéral_brut_dangereux=true  identique=true
<img src=x onerror=alert(1)> \n\t\0\u{1f}\u{7f}\u{202e} é 😀    identique=true
tous identiques = true
title via evaluate_script = Some("a\u{2028}</script>\"\\")
```
`littéral_brut_dangereux=true` ("raw literal dangerous"): `serde_json` 1.0.154 leaves U+2028, U+2029 and `</script>`
**as is** in the literal (it only escapes `"`, `\` and controls `< U+0020`). It runs without error and returns the
exact string, including U+202E, U+007F, emoji and `<img … onerror=…>` (data, never executed). The `</script>` has no
effect: `evaluate_script` does not inject into a `<script>` element of the HTML.

## 5. `set_visible` / `set_bounds` on two overlapping views

```
xvfb-run -a target/debug/examples/probe q5
```
Two child views A (red) and B (blue), same bounds `(300, 0, 400, 300)` set by `set_bounds` after creation,
pixel read by `import -window root -crop 1x1+500+150 txt:-` (the X server, not the GTK buffer: a GDK capture of the
root through cairo returned a stale state and was discarded).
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
- A hidden view **disappears** (B hidden → A is visible). A view that is **shown again comes to the front**: A shown
  again while B is visible → A on top. Otherwise the order is the creation order (B above A).
- Measurement method (the one used by the measurement story): `Instant` before `hide(A)`, `Instant` after `show(B)`,
  then `Instant` at the first GTK `draw` signal of the shown view (`connect_draw` on `webview()`, rendered after
  resetting the flag before each switch); 20 alternating switches A→B, B→A, ~1 ms granularity
  (`gtk::main_iteration_do` + `sleep(1 ms)`). Calls: median **0.48 ms** (0.47–0.57). Until the first `draw`: median
  **11.40 ms** (11.06–11.68), n = 20. After each switch, 150 ms later, the expected view is the only one visible:
  **0 wrong out of 20**.
- Not measured: the delay until the actual pixel on screen (the `import` capture takes longer than the switch),
  so "first `draw`" is a lower bound, not the perceived latency. Xvfb without a compositor, without a mouse or WM.

## 6. Layout: x = 313, black view at 150 px

```
xvfb-run -a target/debug/examples/probe q6
```
Red view placed by `with_bounds(rect(x, 0, w, 500))`; reading of the `WebView`'s GTK allocation, of the origin of its
GDK window, and of pixels (`import`) on the line y = 250; then `set_bounds` with the same bounds.
(Reformatted, not copied verbatim from the probe output: lines are condensed and translated, and the pixel ranges ("314..455 = black") are inferred from a few sampled points.)
```
-- x=300 w=150  after with_bounds : alloc=(x -1, y -1, 1×1)    origin x=312   pixels 314..455 = noir (0,0,0)
                after set_bounds : alloc=(0, 0, 150×500)       origin x=300   pixels 302..448 = rouge, 455 = fond (F6F5F4)
-- x=300 w=300  after with_bounds : alloc=(0, 0, 313×521)      origin x=313   pixels 302..310 = fond, 314..605 = rouge
                after set_bounds : alloc=(0, 0, 300×500)       origin x=300   pixels 302..598 = rouge, 605 = fond
-- x=0   w=150  after with_bounds : alloc=(x -1, y -1, 1×1)    origin x=-1    pixels 2..155 = noir
                after set_bounds : alloc=(0, 0, 150×500)       origin x=0     pixels 2..148 = rouge, 155 = fond
```
(`noir` = black, `rouge` = red, `fond` = background.)
- **Cause**: on X11, wry creates the child view in an X window (`XCreateSimpleWindow`) at the position and size of
  `with_bounds`, wrapped in a foreign `gtk::Window` (`wry-0.57.3/src/webkitgtk/mod.rs` l. 143-262).
  `new_x11` never calls `size_allocate`: GTK allocates the `WebView` according to its own natural size.
  Only `set_bounds` (l. 978-996: `move_`, `resize`, `size_allocate(0, 0, w, h)`) gives the intended allocation.
  Observed: without `set_bounds`, the 300 px view receives **313 × 521** and its GDK origin is at **x = 313** (the gap
  from ADR-0004); the 150 px one receives an allocation of **1 × 1** at (-1, -1): it stays black (the black view of
  ADR-0004). After `set_bounds` with the same bounds: exact allocation, origin at 300, red pixels from 302 to 598.
- **A view placed at x = 300 is displayed at 300** (probed pixels: background at 295, red from 302 to 598, background
  at 605). The last q6 scenario (`set_bounds(300,0,300,500)` afterwards, `interface-sonde.rs.txt` l. 309) measured the edge: `first red=300 last=599`, as replayed in the review of PR #97; that line is not in the output block above. This holds provided `set_bounds` is called after `build_as_child`.
- Not established: why 313 × 521 rather than another size (GTK natural values, not read); why, at w = 150, the view is black at every sampled point up to x = 455 (the last one sampled, not a measured edge), beyond the requested bounds (300..450): the 1×1 allocation does not explain it.

## 7. View born hidden (outside the six questions, but contradicts ADR-0006 §1)

```
xvfb-run -a target/debug/examples/probe q7      # with_visible(false)
xvfb-run -a target/debug/examples/probe q8      # created visible, then set_visible(false)
```
(Reformatted, not copied verbatim from the probe output: the labels are the probe's French here, whereas the probe prints English for q7 (`-- born hidden, set_bounds before show=…`); the `set_before=true` run is not shown.)
```
née masquée (with_visible(false)) : x=450 -> #000000000000   (le fond est #F6F6F5F5F4F4 : un rectangle noir est visible)
créée visible puis set_visible(false) aussitôt : x=450 -> #F6F6F5F5F4F4 (fond : rien d'affiché)
puis set_visible(true) : x=450 -> #FFFF00000000 (rouge)
```
`with_visible(false)` does **not** hide the containing X window: in `new_x11`, `w.set_visible(false)` is called
before `w.x11.replace(…)` (l. 175-190), so `set_visible_x11` does not find `x11` and does nothing. A view "born
hidden" leaves a black rectangle. `set_visible(false)` called after the build does hide it.

## Consequence for ADR-0006 (reported on #84, no ADR change here)

1. §1 "a view is born hidden": `with_visible(false)` leaves a black rectangle (7). Create it visible, then
   `set_visible(false)` immediately.
2. §1 `set_page_area`: a `set_bounds` right after `build_as_child` is also needed (6). All three measured `with_bounds`-only cases are wrong; whether `with_bounds` alone could ever be enough is **not verified**.
3. §4 CSP: variant `script-src 'none'` (3). The interface script then cannot be inline: it would have to be injected
   by `evaluate_script` (or `with_initialization_script`, not tested), or the `sha256` variant is used with the inline
   script. For the architect to decide.
4. §4 navigation rule: "the handler's first call is allowed" (1, 2).
5. When shown again, a view comes to the front (5): the ADR's hide-then-show order is correct, and showing a view
   without hiding the previous one covers it without hiding it.
