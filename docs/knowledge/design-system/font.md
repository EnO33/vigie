# Design system — bundled font facts (story #889, epic #886, ADR-0015)

Research, no product code. Throwaway prototype: branch `spike/886-font`, SHA **`76e52983c22a51104768d51638007da3ad6b2b2a`** (never merged;
`spike/m3/src/main.rs` from the #862 prototype `10b49b95…` plus two environment variables, `SPIKE_CSP` and `SPIKE_FONT_MIME`; driver
`spike/m3/font886.sh`). Machine and conditions of `design-spike/baseline.md`: WebKitGTK **2.54.3** (`pkg-config --modversion webkit2gtk-4.1`),
`wry =0.58.2`, `tao =0.38.0`, `gtk =0.19.0`, Xvfb 1280x800x24, no compositor, GDK X11 backend.
Run: `spike/m3/font886.sh /workspace/target/m3font886/release/spike-m3 <work-dir> <out-dir>`, built with `cargo build --release --locked --offline`.

## Verdict

| Question | Answer |
|---|---|
| 1. `data:` font under the product CSP | **Blocked** without `font-src`; **loaded** with `font-src data:`. |
| 2. WOFF2 from a `data:` URL | **Loads** (`font/woff2`), pixels identical to TTF and to the reference render. Use WOFF2. |
| 3. Sizes (range (a), WOFF2) | Regular 27,924 B = **37,232** base64 chars; Bold 28,632 B = **38,176** base64 chars. Both faces: 75,408 chars. |
| 4. Coverage | Everything the UI draws is inside range (a) **except** `⚠` U+26A0 in `chrome.html` (lost-tab mark). |

Recommendation for the font story: **WOFF2, subset (a) + `font-src data:`** in the chrome CSP (one directive, `data:` only, no network scheme).
Decided: U+26A0 is included in the range (ADR-0015 §2, PR #904); it cost about +336 base64 chars on Regular and +152 on Bold, measured below.

## Source and tools

- Inter 4.1: `https://github.com/rsms/inter/releases/download/v4.1/Inter-4.1.zip`, downloaded with `curl` into a fresh empty directory, extracted with
  `python3 -I -c "import zipfile; zipfile.ZipFile('../Inter-4.1.zip').extractall('.')"`. `sha256sum Inter-4.1.zip` =
  `9883fdd4a49d4fb66bd8177ba6625ef9a64aa45899767dde3d36aa425756b11e` (equals the issue's value).
- Faces used: `extras/ttf/Inter-Regular.ttf` (411,640 B, sha256 `40d692fce188e4471e2b3cba937be967878f631ad3ebbbdcd587687c7ebe0c82`),
  `extras/ttf/Inter-Bold.ttf` (420,428 B, sha256 `288316099b1e0a47a4716d159098005eef7c0066921f34e3200393dbdb01947f`). Licence `LICENSE.txt`
  (SIL OFL 1.1), sha256 `262481e844521b326f5ecd053e59b98c8b2da78c8ee1bdbb6e8174305e54935a`. This resolves #862's "not verified" on provenance for these two files.
- fonttools **4.69.1**, brotli **1.2.1** (`brotli.__version__`). The image has no `pip` (`python3 -m pip` → "No module named pip"; `python3 -m venv` fails
  for lack of `ensurepip`), so the wheels were fetched from PyPI and unpacked with `zipfile`, after comparing their SHA-256 with PyPI's JSON API
  (`https://pypi.org/pypi/<name>/<version>/json`): `fonttools-4.69.1-py3-none-any.whl` `20e9dfac71694d9eeae48bb53c877bdf43b914794d69a769940728a1929cc835`,
  `brotli-1.2.1-cp313-cp313-manylinux2014_x86_64….whl` `264fd5b200f6f6170cb551a4b9fcaabf8aa846ddaefe72db4d5f49f9d3743df9` (published 2026-10-22).
  Python 3.13.5. `pyftsubset` below means `python3 -I -c 'import sys; sys.path[:0]=["/tmp/pylib/ft","/tmp/pylib/br"]; from fontTools.subset import main; main()'`
  (the entry point of the `pyftsubset` script).
- **WOFF2 output needs brotli**: without it, `pyftsubset … --flavor=woff2` ends with `ImportError: No module named brotli`
  (`fontTools/ttLib/woff2.py` l. 280). TTF output does not need it. Brotli is a build-time tool only, nothing of it reaches the product.

## 3. Subset sizes

These headline sizes were measured with `--name-IDs=0,13,14` (research configuration). The shipped configuration is `tools/font/subset.sh` (`--name-IDs=0,1,2,3,4,5,6,13,14`, plus U+26A0); see `crates/vigie-adapter-wry/assets/fonts/PROVENANCE.md` for its options and output hashes.

Commands (`$SRC` = `…/extras/ttf`, `W` = `Regular` or `Bold`, `U` = `U+0000-007F,U+0080-00FF,U+0100-017F,U+2000-206F,U+20AC,U+2122`):

```
(a) TTF    pyftsubset $SRC/Inter-$W.ttf --unicodes="$U" --name-IDs=0,13,14 --output-file=sub-$W.ttf
(a) WOFF2  pyftsubset $SRC/Inter-$W.ttf --unicodes="$U" --name-IDs=0,13,14 --flavor=woff2 --output-file=sub-$W.woff2
(b) TTF    cp $SRC/Inter-$W.ttf full-$W.ttf
(b) WOFF2  python3 -I -c '… from fontTools.ttLib import TTFont; f=TTFont(sys.argv[1], recalcTimestamp=False); f.flavor="woff2"; f.save(sys.argv[2])' $SRC/Inter-$W.ttf full-$W.woff2
size       stat -c %s <file>        base64   base64 -w0 <file> | wc -c
```

| File | Bytes | Base64 chars | sha256 (first 16) |
|---|---:|---:|---|
| (a) Regular WOFF2 | **27,924** | **37,232** | `af134c4103a8d1c5` |
| (a) Bold WOFF2 | **28,632** | **38,176** | `22671ec2da90d0e3` |
| (a) Regular TTF | 76,448 | 101,932 | `9b20c917078b4834` |
| (a) Bold TTF | 77,744 | 103,660 | `c5f1bc4fdc42aabe` |
| (b) Regular WOFF2 | 140,944 | 187,928 | `338239f6b590b8ce` |
| (b) Bold WOFF2 | 144,636 | 192,848 | `98c66e49c299c567` |
| (b) Regular TTF | 411,640 | 548,856 | `40d692fce188e447` |
| (b) Bold TTF | 420,428 | 560,572 | `288316099b1e0a47` |

The (a) subsets keep 517 glyphs and only name IDs 0, 13, 14 (read back with `fontTools.ttLib`: `sorted(n.nameID for n in t['name'].names)` = `[0, 13, 14]`;
name 0 = "Copyright 2016 The Inter Project Authors…"). Dropping name ID 1 and 4 means the subset has no family name: fine for `@font-face`, but `fc-scan` shows
no family, so the reference render below uses the full face.

**Reproducibility.** The script ran twice, into `run1/` and `run2/`; `diff <(cd run1 && sha256sum *) <(cd run2 && sha256sum *)` is empty: all eight outputs are byte-identical.
Caveat found on the way: converting a full face with `TTFont.save()` and the default `recalcTimestamp=True` **is not** reproducible (the `head.modified` stamp changes: two runs gave
`e991f393…` and `e0e98f8c…` for full Bold WOFF2, and 144,520 bytes before the fix vs 144,636 bytes after it; the (b) Bold WOFF2 row above is the after value); `recalcTimestamp=False` fixes it. `pyftsubset` itself did not need a flag.
Not verified: the SHA-256 of the (b) WOFF2 files against upstream `extras/woff-hinted/` (not compared). Not compared: the upstream `web/Inter-Regular.woff2` (111,268 B, built by Inter's own pipeline, not by this command).

Adding U+26A0 to the range (`--unicodes="$U,U+26A0"`, same other flags): Regular WOFF2 28,176 B / 37,568 base64 chars, Bold 28,744 B / 38,328.

## 1 and 2. CSP and `data:` fonts (product chrome view)

The prototype's chrome document is the #862 test page (one `@font-face` with a base64 `data:` URL, the test string `Vigie Hamburgefonstiv 0123 gjy` at 28 px at `(0,100)`,
a probe that sends `document.fonts.check` and the face status through IPC), loaded with `with_html`, with the product CSP of `chrome.html` l. 5 in a `<meta>`:

```
default-src 'none'; style-src 'unsafe-inline'; script-src 'sha256-<hash of the probe>'                     (CSP_NO, as the product)
default-src 'none'; style-src 'unsafe-inline'; script-src 'sha256-<hash of the probe>'; font-src data:     (CSP_FS)
```

Only the script hash differs from the product (the probe replaces the product's one script, hash `openssl dgst -sha256 -binary | base64`). If the hash were wrong the probe would not run and
there would be no report: it ran in every row. **Not verified**: the same behaviour inside the real `chrome.html` document (the CSP is document-level and the directive is the same,
but the real file was not loaded).

Digest = `import -window root -crop 300x50+0+100 rgb:- | sha256sum` (method of `design-spike/c5-font.md`). Report = the IPC line.

| Case (font in a `data:` URL) | Report | Digest (first 16) | Colours |
|---|---|---|---:|
| default: no usable font, falls back to `serif` | `load-error NetworkError` | `8aabf76af02bc9ee` | 231 |
| **reference**: full Regular TTF installed in a private fontconfig dir, family `Inter`, no `@font-face` source | (n/a, no source) | `888f07d5158d0bd7` | 252 |
| **CSP_NO** (no `font-src`), (a) Regular WOFF2 | `load-error NetworkError:  A network error occurred.` | `8aabf76af02bc9ee` (= default) | 231 |
| CSP_NO, (a) Regular TTF / (a) Bold WOFF2 / (b) Regular WOFF2 / (b) Regular TTF | same `load-error` | `8aabf76af02bc9ee` | 231 |
| **CSP_FS** (`font-src data:`), (a) Regular WOFF2 | `check=true faces=VigieBundled:loaded` | `888f07d5158d0bd7` (= reference) | 252 |
| CSP_FS, (a) Regular TTF | `check=true faces=VigieBundled:loaded` | `888f07d5158d0bd7` (= reference) | 252 |
| CSP_FS, (b) Regular WOFF2 / (b) Regular TTF | `check=true faces=VigieBundled:loaded` | `888f07d5158d0bd7` (= reference) | 252 |
| CSP_FS, (a) Bold WOFF2 | `check=true faces=VigieBundled:loaded` | `9fd7a7ca366be928` (differs from Regular, as expected; no Bold reference render was made) | 250 |

Findings:
1. **Blocked without `font-src`**: the status is a `load-error NetworkError`, the render is the default font's, byte for byte. **Loaded with `font-src data:`**: `check=true`, `loaded`,
   and a digest equal to the reference render. The only difference between the two runs is the `font-src data:` directive, so it is the directive that decides.
   The CSP violation itself was not observed (no `securitypolicyviolation` listener): the cause is inferred from that one-directive difference.
2. **WOFF2 from a `data:` URL loads** (`data:font/woff2;base64,…`), with the same pixels as TTF and as the reference. TTF is not needed.
3. The (a) subset renders the test string identically to the full face (digests equal): the string only uses glyphs inside range (a).
4. The reference render and the bundled ones agree on this machine only (same caveat as #862: hinting, HiDPI, Wayland not covered).

## Adversarial: truncated and corrupt `data:` font under CSP_FS

(a) Regular WOFF2 and TTF, first 10,000 bytes (`head -c 10000`), and 4,096 random bytes (`head -c 4096 /dev/urandom`):

```
bad-trunc-woff2   load-error NetworkError   digest 8aabf76af02bc9ee (= default)   231 colours   process alive
bad-corrupt-woff2 load-error NetworkError   digest 8aabf76af02bc9ee               231 colours   process alive
bad-trunc-ttf     load-error NetworkError   digest 8aabf76af02bc9ee               231 colours   process alive
bad-corrupt-ttf   load-error NetworkError   digest 8aabf76af02bc9ee               231 colours   process alive
```

The chrome falls back to the CSS fallback family with the text drawn (231 colours, not blank), no crash. The fallback is whatever the product's CSS lists after the bundled family.

## Network: 0 connections in 30 s

Method of #243 / `c5-font.md` "Network": `strace -f -qq -e trace=connect,sendto,sendmsg,sendmmsg`, whole process tree, 30 s from start, chrome with CSP_FS and the (a) Regular WOFF2 loaded (only the Regular face was loaded in this trace, not Bold)
(report `check=true faces=VigieBundled:loaded`, process alive after 30 s).

```
font (WOFF2, CSP_FS)   361 traced calls, 13 AF_UNIX, 0 AF_INET, 0 AF_INET6
positive control       a page with <iframe src="http://127.0.0.1:18765/a.txt"> (python3 -I -m http.server): 1 AF_INET connect, 1 GET in the server log
```

Not measured: DNS or traffic after 30 s.

## 4. Coverage of range (a)

Range (a): `U+0000-007F`, `U+0080-00FF`, `U+0100-017F`, `U+2000-206F`, `U+20AC`, `U+2122`.
Method: a Python 3.13 script (`python3 -I`) reads `chrome.html` and every `crates/*/src/**/*.rs`, lists the characters above U+007F, and tests each against the ranges.
For the `.rs` files it keeps only the code before the first `#[cfg(test)]` and drops `//` comment lines, so that doc comments and tests do not count.

| Where | Non-ASCII characters (count) | In (a)? |
|---|---|---|
| `crates/vigie-adapter-wry/assets/chrome.html` (everything: text, JS strings, comments) | à U+00E0 (2), è U+00E8 (3), é U+00E9 (53), ê U+00EA (2), ô U+00F4 (5), … U+2026 (1) | yes |
| same file | **⚠ U+26A0 (1)**, `mark.textContent = "⚠"` l. 169, the lost-tab mark (`aria-label="Onglet perdu"`) | **no** |
| `crates/vigie-app/src/tab_bar.rs` (whole file) | « U+00AB, » U+00BB, à U+00E0, è U+00E8, é U+00E9 (9), ô U+00F4 | yes |
| all `crates/*/src/**/*.rs`, non-test, non-comment | à U+00E0, è U+00E8, é U+00E9, ê U+00EA, … U+2026 (`address_bar.rs` l. 67, the cut-address mark) | yes; no character outside (a) |

Outside (a) in the repository, and not user-visible UI text of the chrome: tests and comments (`→` U+2192 in `shell/src/events.rs` comments, `↔` U+2194 in an
`ui_protocol.rs` doc comment, Hindi digits, CJK, emoji in domain and shell tests). Other `.rs` files hold only accents, `§` U+00A7, `×` U+00D7, `«»`, `…`, all in (a).
**Not covered by any subset, by nature**: text that comes from the user or the web (page titles, URLs, model replies) shown in the chrome (tab labels, history rows, AI turns):
any script outside (a) falls back to the system font. Whether that fallback is acceptable is a product decision, not measured here.
Inter 4.1 itself has a glyph for U+26A0 (`0x26a0 in TTFont(...).getBestCmap()` is `True`), so the face could carry it.
**Not verified**: the U+26A0 mark's rendering today (it falls back to a system symbol font: not looked at); other places that hold UI text outside `crates/` (none searched).
