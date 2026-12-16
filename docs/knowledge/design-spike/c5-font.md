# Design spike (epic #856) — C5 bundled font in the chrome view, no network request

Story #862. Throwaway prototype, never merged: branch `spike/m3-font`, SHA **`10b49b95e72da050f9e8b3563175283330e32ceb`**
(`spike/m3/`, built on the #858 prototype `822cdf51756c5b1265b298ca4f11a6e7187cfdf7`, `Cargo.lock` unchanged,
`cargo build --release --locked`). Scripts: `tools/design-spike/font.sh`, `font_test.sh`, `fixtures/font-page.html`, `fixtures/net-control.html`.
Same machine and conditions as `baseline.md` (WebKitGTK 2.54.3, `wry =0.58.2`, `gtk =0.19.0`, `tao =0.38.0`, Xvfb, no compositor).
Run: `tools/design-spike/font.sh /workspace/target/m3font/release/spike-m3 <Inter-Regular.ttf> /tmp/c5shots` (about 4 min; 45 checks, 0 failed, exit 0).

## Verdict

**C5 is feasible with mechanism 1: `@font-face` with a base64 `data:` URL inlined in the chrome HTML, loaded through `with_html`.** It is the only
one of the three that keeps ADR-0006's rules (chrome through `with_html`, "never `with_custom_protocol`, never `with_url`"). The font
renders, the pixels equal a reference render of the same font, 0 `AF_INET`/`AF_INET6` connects in 30 s, and a missing or corrupt file
falls back to a system font with text still drawn.

| | 1. `data:` URL in the HTML (**chosen**) | 2. custom protocol `vigie://font/inter.ttf` | 2'. custom protocol and chrome loaded with `with_url("vigie://chrome/index.html")` | 3. `file://` URL |
|---|---|---|---|---|
| Font loaded (`document.fonts.check` true, face `loaded`) | yes | yes | yes | **no**: `load-error NetworkError` |
| Pixels = reference render of the font | yes | yes | yes | no (= default font) |
| 0 `AF_INET`/`AF_INET6` in 30 s | yes | yes | yes | not run (does not load) |
| ADR-0006 (`with_html` only, never `with_custom_protocol`, never `with_url`) | kept | **broken** | **broken** (both) | kept |
| Page view can reach the font | no (nothing to reach) | no (see below) | no (see below) | no |
| Cost | HTML grows by the base64 of the font | a handler, a 404 path, a new scheme registered "as secure" by wry | same, and the chrome's origin becomes `vigie://chrome` (G1's null origin and ADR-0012's reload by `load_html` change) | none |

Why not 2 or 2': they work, but they need ADR-0006 and ADR-0005 §5 amended (a custom protocol is a new request-handling surface on the
interface view) and 2' also changes the origin of the chrome, for a font that mechanism 1 delivers without any of that. They stay options if the
chrome HTML later outgrows what is reasonable to inline (not measured).
Why not 3: with `with_html` the content has no `file://` access (WebKit's own answer, above). Making it work would mean `with_url("file://…")` or a
WebKit setting: both outside ADR-0006. Not tried.

## Font: licence and provenance

- **Inter Regular**, family `Inter`, 310,252 bytes, sha256 `3127f0b873387ee37e2040135a06e9e9c05030f509eb63689529becf28b50384`,
  `fc-scan` fontversion 197853 (16.16 fixed point, so 3.019; not cross-checked against upstream's release notes).
- **Licence**: SIL Open Font License 1.1, read in the file `Inter-LICENSE` next to it ("Copyright 2020 The Inter Project Authors (https://github.com/rsms/inter) … licensed under the SIL Open Font License, Version 1.1"). OFL allows redistribution with software; it forbids selling the font alone and reusing the reserved name on modified versions. Not Zen Browser's.
- **Provenance**: no network download was made. The file is the copy vendored in the `cosmic-text 0.15.0` crate already in the cargo registry of the
  image: `~/.cargo/registry/src/*/cosmic-text-0.15.0/fonts/Inter-Regular.ttf`. **Not verified**: that it is byte-identical to upstream's release (`rsms/inter`).
  Before shipping, the story that adds the font must take it from upstream's release (fresh empty directory, untrusted data), record the URL, version and SHA-256, and ship the licence file with it.
- **Not installed system-wide**: `font.sh` refuses to run if `fc-list : family` lists a family starting with `Inter` or `VigieBundled` (it does not, in this image: only DejaVu, Nimbus, URW, C059, P052, Z003, D050000L, Standard Symbols PS).

## Prototype

`--effects font --font-mechanism data|proto|proto-origin|file --font-file <file> [--font-family <name>]`. The chrome (300×800, white) draws
`Vigie Hamburgefonstiv 0123 gjy` at 28 px at `(0,100)` in family `VigieBundled` (declared by `@font-face`, fallback `serif`) and sends through IPC
`font check=<document.fonts.check> faces=<family:status,…>` once `document.fonts.load()` settles, or `font load-error …`. The prototype prints it as
`CHROME font …`. An unreadable font file is not an error: the prototype says so on stderr and goes on (the fallback is what is being measured).
Mechanism 2: a custom protocol handler answers `/inter.ttf`; anything else, or an unreadable font, gets a 404 with `ProtoError::Handler` printed (no panic).
The page view also gets an IPC handler (`PAGE …` lines) so the adversarial page can report.

## Proof that the bundled font is used (pixels from the X server)

Digest = `import -window root -crop 300x50+0+100 rgb:- | sha256sum`, the area of the test string.

```
default font (font file missing, falls back to serif)   8aabf76af02bc9ee4cdd27dd7e246bf1688467bd948902a2c2728d1762203be8   231 colours
reference (Inter in a private fontconfig dir, family Inter, no @font-face source)
                                                          72574c06a917c0aee4d881bc1285aa4aa8ff49cfbc5f6ced3952d3faef999f87
data / proto / proto-origin (bundled)                     72574c06a917c0aee4d881bc1285aa4aa8ff49cfbc5f6ced3952d3faef999f87   report: check=true faces=VigieBundled:loaded
file                                                      8aabf76af02bc9ee4cdd27dd7e246bf1688467bd948902a2c2728d1762203be8   report: load-error NetworkError:  A network error occurred.
```

The bundled renders differ from the default and equal the reference, byte for byte. The digests were the same in every run (one by hand, three scripted).
Screenshots: `font.sh` writes `default.png`, `reference.png`, `data.png`, … to its output directory.

## Missing or corrupt font

For `data` and `proto`, with a missing file, 4096 random bytes, an empty file and the first 20,000 bytes of the font (truncated):
the prototype stays alive, the area has 231 colours (text drawn, not blank), and the digest equals the default font's
(`8aabf76a…`) in all 8 cases. WebKit reports `load-error NetworkError` for each. So the fallback is the CSS fallback, `serif` (here Nimbus Roman or DejaVu Serif: not identified).

## Network: 0 connections in 30 s from start

Method of #243 (`moteur/vigie-shell-mesures.md` §11): `strace -f -qq -e trace=connect,sendto,sendmsg,sendmmsg` on the whole process tree, 30 s from start, chrome font loaded in each run.

```
data          358 traced calls, 13 AF_UNIX, 0 AF_INET, 0 AF_INET6
proto         406 traced calls, 13 AF_UNIX, 0 AF_INET, 0 AF_INET6
proto-origin  427 traced calls, 13 AF_UNIX, 0 AF_INET, 0 AF_INET6
```

Positive control, so that "0" means something: a page with an `<iframe src="http://127.0.0.1:18765/a.txt">` served by `python3 -m http.server`,
same strace: 1 `AF_INET` connect seen, and the server logged the request. (A first control against port 9 showed nothing: WebKit does not
connect to that restricted port. It is why the control uses 18765.)
Not measured: DNS or traffic over a longer time; the 30 s is the criterion.

## A page view cannot reach the chrome's protocol

`fixtures/font-page.html` (a page view) does `fetch('vigie://font/inter.ttf')` and an `@font-face` on the same URL. With mechanisms 2 and 2':

```
PAGE fetch=error TypeError: Load failed
PAGE fontface=error NetworkError:  A network error occurred.
```

Both fail, as required. Cause, from `wry-0.58.2/src/webkitgtk/mod.rs` l. 264-280: when no `WebContext` is given, each `WebView` builds its own default one, so the scheme is registered in the chrome's context only.
**Not verified**: what happens if the host shares one `WebContext` between the views (the product might; check it before choosing mechanism 2).

## Startup and memory against the #858 baseline

Same binary, `tools/spike-moteur/measure.sh startup --runs 10` and `memory --settle 3`, two rounds, white page, empty XDG profile:

```
                startup ms (median/min/max), round 1    round 2            RSS MB (round 1, round 2)
--effects ""    288 / 281 / 294                         288 / 282 / 294    664, 659
data            287 / 282 / 294                         293 / 282 / 294    681, 677
proto           287 / 271 / 295                         293 / 282 / 306    677, 678
```

(`baseline.md` for the same prototype: median 294 ms, RSS 663 MB.) Startup: no difference beyond the run-to-run variation (±6 ms) — the marker is the page's
load, not the font's. Memory: **about +15 to +19 MB** with a font, for both mechanisms (the font is decoded by WebKit, and in `data` the HTML copy is held too). Not isolated: how much is the 310 KB font itself.

## Size

- Font file: 310,252 bytes. As a `data:` URL: 413,672 base64 characters plus the CSS around, so the chrome HTML (a few KB today) would become about 414 KB.
- Binary: not measured with `include_bytes!` (the prototype reads the file at run time; `spike-m3` is 1,628,720 bytes). By construction `include_bytes!`/`include_str!` adds the file's size (310 KB), or 414 KB if the base64 is pre-built into the HTML. A subset of the font (Latin only) would be far smaller: not measured.

## What the story that ships it must do

- Embed the font (`include_bytes!` + base64 at start, or a pre-built asset) and build the `@font-face` into the chrome HTML; no ADR change.
- Take the font from upstream with a recorded URL/version/SHA-256, ship `Inter-LICENSE` with the binary.
- Decide what the chrome does when the face fails: the fallback list in the CSS (`serif` in this prototype) must be the product's own.
- Not verified: HiDPI scaling, hinting differences between machines (the digest equality is on this machine only), bold/italic faces, Wayland.
