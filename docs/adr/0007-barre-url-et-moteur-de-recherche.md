# ADR-0007 — URL bar: input classification, search engine, local configuration

- Status: proposed (accepted by the board on merge)
- Date: 2026-11-30; amended 2026-12-06 (#323: `url_for` is infallible, `AddressText` carries truncation, `about:blank` emits `UrlCleared`)
- Epic: #116. Prerequisites: ADR-0001 (hexagon), ADR-0002 (typed errors), ADR-0005 (`PageEngine`
  port), ADR-0006 (interface view and interface ↔ core protocol).
- Amends: ADR-0006 §2 (message limit, unknown field).

## Context

Epic #116 adds Vigie's first free-text input. This input can go out to a third party, the search
engine. The PO settled the product rules (decisions 1 to 6 of #116) and left the architect six
technical points: the size limit, keyboard focus, the classification rule, the configuration, the
encoding of the query, and the arbitration between the input being typed and `UrlChanged`. Order
from VISION.md: privacy > hostile web > robustness > performance > replaceability.

## Facts verified at the source (2026-11-30)

Sources read in `/usr/local/cargo/registry/src/index.crates.io-1949cf8c6b5b557f/`. The behaviours
of `url` were observed by running `url = "=2.5.9"` (throwaway program outside the repository).
The outputs are copied below.

| # | Fact | Proof |
|---|---|---|
| U1 | `Url::parse("localhost:8080")` and `Url::parse("example.com:443")` succeed, with **scheme** `localhost` and `example.com`. `WebUrl::parse` would therefore reject them as `ForbiddenScheme`. | run: `"localhost:8080" => Ok(("localhost", "localhost:8080"))` |
| U2 | `example.com`, `example.com/chemin`, `[::1]:8080`, `127.0.0.1`, `127.0.0.1:8080/x`, `intranet`, `localhost`, `Bücher.example`, `user@host.com`, `//example.com` give `Err(RelativeUrlWithoutBase)`. An input with a space is not always in this case: `error: cannot borrow` gives `Ok`, scheme `error` (replayed). | run |
| U7 | Replayed with `url = "=2.5.9"`: `https:/banque.test@evil.test`, `http:/\banque.test@evil.test` and `https:////banque.test@evil.test` give the host `evil.test` and the username `banque.test`: `url` skips the extra `/` and `\` after the scheme. `https://10:30` gives the host `0.0.0.10`, `https://3:16` `0.0.0.3`, `https://1.5:80` `1.0.0.5`, `https://0127.0.0.1` `87.0.0.1` (octal). `https://evil.test\banque.test:443` gives the host `evil.test` with no port. `std::vec` gives the scheme `std`. | run |
| U3 | `http:example.com` and `https:/example.com` are accepted and normalised to `http://example.com/` and `https://example.com/`. `C:\x` is read as the scheme `c`. `about:blank`, `mailto:…` and `vigie:` are valid schemes. `https://exa mple.com` gives `IdnaError`, and `https://` gives `EmptyHost`. | run |
| U4 | `Url::as_str()` is always ASCII. An IDN host comes out as punycode (`https://аpple.com/` gives `https://xn--pple-43d.com/`). U+202E, `<`, `>` and `"` in the path, query or fragment are percent-encoded. | run |
| U5 | In a template, `{query}` is kept as is in the **query** (`https://ex.org/s?q={query}&x=1`). In the **path**, it is encoded (`/%7Bquery%7D`). | run |
| U6 | `url` re-exports `form_urlencoded` (`pub use form_urlencoded;`). `byte_serialize("rust thiserror & é/#?+")` gives `rust+thiserror+%26+%C3%A9%2F%23%3F%2B`. `{`, `}` and U+202E are encoded. The domain therefore uses it without a new dependency. | `url-2.5.9/src/lib.rs` l. 151; run |
| W1 | `webkit2gtk::WebView` exposes `uri()` and `connect_uri_notify` (notification of the `uri` property). It is a candidate for following `pushState`, fragments and same-document history (#70, point 1). Whether it actually fires is **not verified**. | `webkit2gtk-2.0.2/src/auto/web_view.rs` l. 1219, 3229 |
| W2 | wry exposes `WebView::focus()` (`grab_focus`) and `focus_parent()`. Measured by the X11 scenario `abandoned_draft` (`tests/x11.rs`), under plain Xvfb with no window manager and again under Xvfb + openbox: a click in the interface view gives it keyboard focus, and a click in a page view takes it back (`document.hasFocus()` becomes `false`). Under openbox, when another toplevel takes the input focus, `gtk_widget_is_focus` on the interface view stays `true` (scenario `deactivated_window_keeps_draft`). | `wry-0.57.3/src/webkitgtk/mod.rs` l. 1044-1051 |
| C1 | toml: latest version 1.2.3 (2026-11-25, less than 7 days, therefore not eligible). Eligible version: **1.2.2+spec-1.1.0** (2026-11-21, not yanked), `MIT OR Apache-2.0`, MSRV 1.85. The workspace declares `toml = "1.2.1"`, and `Cargo.lock` resolves 1.2.2. | `cargo info toml`; `GET https://crates.io/api/v1/crates/toml/versions` |
| C2 | proptest 1.12.0 (2026-10-10, not yanked), `MIT OR Apache-2.0`, MSRV 1.88 (≤ rustc 1.100.0). It is used as a **dev-dependency** only, so outside the allowlist (`xtask/src/rules.rs` only looks at `normal` and `build`). | `cargo info proptest`; crates.io API |
| C3 | No configuration storage exists in the repository. `vigie-app` only allows `thiserror`, `vigie-domain` allows `thiserror` and `url`. | `xtask/src/rules.rs` l. 40-44 |

## Decision

### 1. Pure classification, in the domain

The `vigie_domain::address` module carries three types:

- `AddressInput`: the typed text, **`AddressInput::MAX_LEN` = 8,192 bytes at most** (a single domain constant, reused by `ui_protocol`), measured on the received text **before** any
  trimming of spaces. The protocol limit (§5) applies to the same decoded text: one measurement,
  two places that check it. Beyond it, `AddressInput::new` returns `AddressInputError::TooLong { len }`. Its `Debug` only shows
  the length, never the content (rank 3: a pasted URL may contain a token).
- `SearchQuery`: a non-empty search query. Same rule for `Debug`.
- `classify(&AddressInput) -> Result<Destination, AddressError>`, with
  `Destination { Page(WebUrl), Search(SearchQuery) }`.

Rules applied in order, on the input without its leading and trailing whitespace and invisible characters (`AddressInput::new` trims the start of both kinds, so a pasted BOM or zero-width space cannot hide a credential URL from rules 2 to 7; it keeps trailing invisible characters only so a `Search` can carry an emoji variation selector or tag characters, see Amendment (#466)). The first one that
applies wins:

1. Empty or invisible input: `Err(AddressError::Empty)`. It applies when every character of the
   trimmed input is `char::is_whitespace` or invisible (after the edge trim above, it is then empty). Invisible is one shared domain helper
   (`invisible.rs`, also used by `PageTitle`): `char::is_control`, a `Default_Ignorable_Code_Point`
   (ranges copied from Unicode `DerivedCoreProperties-18.0.0.txt`) or `U+FFF9..=U+FFFB`.
   `\u{200B} \u{200B}`, `\u{200B}\u{A0}\u{200B}`, `\u{1} \u{1}` and `\u{FFF9}` are `Empty`. Visible text mixed
   with such characters is unchanged (`a\u{200B} b` is a `Search`).
2. The input starts with `http://` or `https://` (case-insensitive): `WebUrl::parse`. A failure
   gives `Err(AddressError::Malformed)` and is never turned into a search, since the user wrote an
   address. If the **parsed** `Url` has a non-empty `username()` or `password()`:
   `Err(Malformed)`; a `Url` with `port() == Some(0)` is also `Err(Malformed)` (rule 2, 3, 4 and 7:
   an address that cannot be reached is never a search). No host check: a typed `http`/`https` scheme counts as intent (`https://10:30` → `https://0.0.0.10:30/`); the bar shows the normalised host. `http:10:30` and `https:0127.0.0.1` fall under rule 4 and get no host check either. The extra `/` and `\` that `url` skips (`https:////banque.test@evil.test`, U7)
   therefore bypass nothing, and no password is displayed or sent to the interface.
3. **`host:port` form, tested on the raw text before `Url::parse`.** The text is first stripped of its leading `/` characters (as rule 7 does for the raw host; a `\` is not stripped), so `//nas:8080` and `/nas:8080` give `Page https://nas:8080/`, and `//1.2.3.4:99999`, `//example.com:99999`, `//[::1]:99999`, `//nas:0` and `////1.2.3.4:99999` give `Malformed`, like their unslashed forms. It does not apply if the input
   contains whitespace or a `\` anywhere: `example.com:443?q=a b` and `localhost:3000/ ne marche pas`
   go on to rules 4 to 7 and give `ForbiddenScheme` (rule 5, the known limitation below), and
   `[::1]:80 x` gives `Search` (rule 6). Otherwise the input has the form
   `host:port[/…|?…|#…]` if `host` is non-empty, without whitespace or `:`, `@`, `\`, `/`, `?`, `#`
   (or a bracketed IPv6), and if `port` is 1 to 5 decimal digits. It is then an address without a
   scheme, in the sense of rule 7, **with an explicit port**: we prefix `https://`, parse, and the
   host goes through the **same host check as rule 7** (see below), except that the requirement
   for a dot is lifted: `nas:443` and `localhost:8080` (U1) are `Page`. A numeric host that does
   not have four decimal numbers is never `Page`: `10:30`, `3:16` and `1.5:80` (U7) give `Search`,
   with no risk since a scheme does not start with a digit. The host check comes first, then port 0: `10:00` (`url` reads port 0) is a time, so `Search`,
   while `nas:0`, `1.2.3.4:0` and `[::1]:0` are `Err(Malformed)`. If parsing fails, or the host passes
   and the parsed `Url` has port 0: `Err(Malformed)`, never `Search`. `javascript:1`, `tel:112` and `vigie:1` have this form: they give
   `https://javascript:1/`, `https://tel:112/`…, that is, an `https` connection to a host of that
   name, never an executed scheme nor a search.
   **Amendment (#338).** `/word:digits` is accepted as `Page` (`/tmp:1` → `https://tmp:1/`, `/a:1` → `https://a:1/`): nothing goes to a third party and the user sees the error page. No host check for single-label hosts. When the host check fails and the raw host `reads_as_host` (defined in rule 7), the result is `Malformed` (amendment #552 in §1 widens this to any host with a raw label that is not empty and not all ASCII digits): `example.com.:80`, `1.2.3.4.:80`, `localhost.:80`; `10:00` and `//10:00` stay `Search`. Rule 3 stays strict on IPv6: a zoned address falls through to rule 7.

   **Amendment (#355).** (1) The raw host text is read with U+3002, U+FF0E and U+FF61 mapped to `.` (as `url` does) before `reads_as_host`, `is_ip_literal` and the `Ipv4` arm of `host_acceptable`: `//example。com:abc`, `example。com:abc`, `1。2。3。4:abc` are `Malformed`; `1．2．3．4:80` is `Page https://1.2.3.4:80/`, `1｡2｡3｡4/x` is `Page https://1.2.3.4/x`, `1。2。3。4` is `Page https://1.2.3.4/`. (2) In rule 7, an input starting with `/` whose text after the host starts with `:` is `Malformed` when the raw host (one trailing `.` removed) is one label starting with an alphabetic character and made of alphanumerics and `-`: `//nas:abc`, `//nas:123456`, `/nas:abc`, `//nas:8080x`, `//nas.:abc`, `/tmp:abc`, `//a-b:abc`, `//a:000000`. `//10:30am`, `//10:00`, `//1nas:abc` and `//u@nas:abc` stay `Search`; `nas:abc` stays `ForbiddenScheme`. (3) An IPv4 literal with one trailing dot and no port is `Malformed` (`1.2.3.4.`, `1.2.3.4./x`), after the username check; `1.2.3.4..`, `300.1.1.1.` stay `Search`. (4) A bracketed IPv6 with an empty zone is an IP literal too: `[::1%]:80`, `[::1%]:abc`, `[fe80::1%]` are `Malformed`.

   **Amendment (#380).** Replaces the hand list of #355 (1) and the "alphanumerics and `-`" wording of #355 (2): the raw host is read as `url` maps it (`Host::parse`: percent-decoding and IDNA/UTS 46), once, right after the host is split off, and every raw-host check (`reads_as_host`, `is_ip_literal`, `is_single_label` (removed by #563), the `Ipv4` arm of `host_acceptable`) works on that text. A bracketed host is not mapped. A host `url` refuses reads as no host. A single label is the mapped host, one trailing `.` removed, non-empty, with no `.`, starting with an ASCII letter. Rows: `//nas。:abc`, `//nas．:abc`, `１.２.３.４:abc`, `１.２.３.４.`, `//my_nas:abc`, `//a_b:abc`, `//1%2E2%2E3%2E4:abc`, `1%2E2%2E3%2E4:abc` → `Malformed`; `１.２.３.４` → `Page https://1.2.3.4/`; `１.２.３.４:80` → `Page https://1.2.3.4:80/`; `//_nas:abc`, `//１０:００`, `１０:００` → `Search`.

   **Amendment (#389).** The "starts with a letter" test of #380 (single label, last label of `reads_as_host`) runs on the Unicode form of the mapped label: an `xn--` label is decoded with `url::quirks::domain_to_unicode`, and the first char must be `char::is_alphabetic`. Punycode made every non-ASCII label start with `x`, so emoji and non-ASCII digits read as hosts. Rows: `//😀:abc`, `foo.😀:abc`, `//१०:००`, `१०.१:x` → `Search`; `//é:abc`, `//bücher:abc`, `//例え:abc`, `例え.jp:abc` → `Malformed`. Confirmed unchanged: `example.com%:abc`, `example.com^:abc`, `//xn--nas:abc` (`url` refuses the host) and `u@example.com:abc`, `//u@example.com:abc`, `admin@router.local:8080x` (username only, rule 7) → `Search`; `//a!:abc`, `/a=b:c`, `//c++:abc` → `Malformed`; `1%2E2%2E3%2E4:80` → `Page https://1.2.3.4:80/`, `1%2E2%2E3%2E4` → `Page https://1.2.3.4/`. Rule 7 wording: a typed IP literal, or a host `url` accepts followed by `:`, that fails to parse is a bad address.

   **Amendment (#559).** Rules 3 and 7 share one predicate: the mapped host (`host_text`, as #380 requires) reads as a host or has a label that is not all ASCII digits. (1) Rule 3: an all-numeric host followed by a port and a `/`, `?` or `#` tail is `Malformed`, so a private address and its path never reach the search engine over a typo: `192.168.1:8080/admin/secret`, `192.168.001.010:8080/private/path`, `1.5:80/x`, `10:00?x`, `3.14:80#a`. Without a tail, `10:00`, `1.5:80`, `3.14:80`, `0127.0.0.1:80` stay `Search`; the label check now runs on the mapped host, so `１０:00` and `1%2E5:80` are `Search` too. (2) Rule 7, input starting with `/` and a `:` after the host: the same predicate applies. **Amends the #380 and #389 rows**: `//_nas:abc`, `//1nas:abc`, `/1nas:abc`, `//😀:abc`, `//१०:००` are `Malformed` (they were `Search`). Unchanged: `//10:30am`, `//10:00`, `//１０:００`, `//xn--nas:abc`, `//u@nas:abc` and, without a leading `/`, `10am:standup`, `1nas:abc` → `Search`.

   **Amendment (#564).** Rule 3, privacy: an all-numeric mapped host with three or more dotted labels and an explicit port is `Malformed` even without a tail, since it shows a private address and port (VISION principle 1). `192.168.1:8080`, `10.0.0:22`, `192.168.001.010:8080`, `0127.0.0.1:80`, `1.2.3.4.5:80` → `Malformed` (**amends the #559 row** `0127.0.0.1:80`). Two labels or fewer stay `Search`: `10:00`, `1.5:80`, `3.14:80`, `１０:00`.
   **Amendment (#573).** Rule 7 shares the #564 predicate (privacy, VISION principle 1): a mapped host (U+3002, U+FF0E, U+FF61 read as `.`) whose labels are all empty or ASCII digits, with three or more labels, followed by `:`, `/`, `?` or `#`, is `Malformed`, never a search. `192.168.1/admin/secret`, `10.0.0/admin`, `192.168.1?x`, `192.168.1#x`, `192.168.1:8080x`, `//192.168.1:8080x`, `192.168.1:123456`, `//192.168.1:abc` → `Malformed` (they were `Search`). Unchanged: `1.2.3`, `10.0.1` (no `:`, `/`, `?`, `#`: version numbers), `1.2/x`, `v1.2.3/notes`, `12.03.2026 14:00` (blank) → `Search`; `1.2.3.4:8080x` → `Malformed`. Empty labels count: `1.2.:80`, `1..:80` → `Malformed`. Dotted dates and versions with a port stay `Malformed`, the user can search them by adding a space: `12.03.2026:1400`, `1.2.3:4`, `1。2。3:80`. Exception: a host of exactly four non-empty numeric labels with no leading zero (the browser reads those as octal) and an octet above 255, followed by `:`, is a version string and stays `Search` (`300.1.1.1:abc`, #559 row unchanged). Every other numeric host of three or more labels with a tail is `Malformed`, zero-padded quads included: `192.168.001.010/private/path`, `0127.0.0.1/admin`, `010.0.0.1:abc`, `192.168.1.256/admin`, `300.1.1.1/x`, `0300.0250.1.1:abc` (octal, = 192.168.1.1), `192.168.1.0377:abc/admin/secret`.
   **Amendment (#791, 2026-12-14).** Raw credentials are refused before rule 3 returns a search: `u:p@10:00`, `lunch:x@10:30`, `a:b@3.14:80`, `x:@1:1`, `//u:p@10:00` → `Malformed` (rule 6 reads them). Without a password, `lunch@10:00`, `rdv@10:30`, `@10:00`, `10:00`, `u@9`, `python@3.12` stay `Search`.

   **Amendment (#466).** `AddressInput::new` trims whitespace and invisible characters at the start only; at the end it trims whitespace only. A search query keeps a trailing emoji variation selector or tag characters (`I ❤\u{FE0F}`, the Scotland flag). Rules 1 to 7 still apply to the text without leading and trailing whitespace and invisible characters, so a trailing invisible character (`example.com\u{200B}`, `\u{FEFF}`, `\u{FE0F}`, `\u{E007F}`, `\u{200E}`, `\u{202E}`) cannot change the decision: the `url` crate refuses some of them in a host, which would otherwise read as `Search`. Only a `Search` carries the kept trailing invisibles, so `I ❤\u{FE0F}` and tag-sequence flags reach the engine as typed.
4. `Url::parse` succeeds with an `http`/`https` scheme (`http:example.com`, U3): if the **parsed**
   `Url` has a non-empty `username()` or `password()`, `Err(Malformed)`: we do not follow
   `http:banque.test@evil.test`, nor `https:/banque.test@evil.test` (U7), whose real host is
   `evil.test`. Otherwise `Page`, with no host check (same intent rule as rule 2). The check is on the `Url`, not on the text, so the extra `/` and
   `\` do not bypass it.
5. `Url::parse` succeeds with another scheme: `Err(AddressError::ForbiddenScheme)` (decision 4 of
   #116). The variant does **not** carry the scheme: it is part of the input.
6. **Raw credentials first.** Take the *raw authority*: the input with its leading `/` and `\`
   removed (`url` skips both, U7), up to the first `/`, `\`, `?`, `#` or whitespace (exclusive). The
   authority is read twice: as written, and after an optional leading `scheme:` (ASCII letter, then
   letters, digits, `+`, `-`, `.`), so that a scheme does not hide it (`http:/u:p@x foo`). If either
   contains a `:` before its **last** `@`: `Err(Malformed)`. This is text only (no `Url::parse`) and
   runs on every input that reaches rule 6, including those whose rule 7 parse fails: `//u:p@x.test\a`,
   `//u:p@x.test foo`, `http:/admin:hunter2@bank.test foo`, `ftp://u:p@x.test foo`, `https:\u:p@x foo`,
   `//u:p@`, `//admin:hunter2@ex<ample.com`, `\\u:p@x.test` and
   `10:30@office` are `Malformed`; `user@host.com`, `see me 10:30@office` and `rdv@10:30` stay
   `Search`; `//x.test/u:p@q` and `x.test/a?u=user:pw@h` stay `Page` (the `@` is not in the
   authority). Otherwise, if the input contains whitespace (`char::is_whitespace`) or a `\`: `Search`.
   A `\` without a scheme is not an address: `url` would read it as a `/` and would make
   `evil.test\banque.test:443` a `Page` on `evil.test` (U7).
7. Address without a scheme: we prefix `https://` (decision 3, never `http://`) and apply
   `WebUrl::parse`. Checks run in this order: a `password()` gives `Err(Malformed)` (a password
   is never sent to a third party: `//user:secret@evil.test` and `//:secret@evil.test`); a non-empty `username()`
   gives `Search`; a failed host check gives `Search`; port 0 gives `Err(Malformed)`; otherwise `Page`. The host check
   comes before port 0, as in rule 3: `lunch@10:00`, `@10:00`, `//10:00` and `10:000000` are `Search`,
   `1.2.3.4:000000` is `Malformed`. When `WebUrl::parse` fails and the raw host is an IP literal (four decimal numbers **from 0 to 255** without a leading zero, the shape test of the `Ipv4` arm of `host_acceptable` plus a range check, since no parse has checked the octets yet; or a bracketed `Ipv6Addr`), the result is `Malformed`, never `Search`: `1.2.3.4:abc`, `//1.2.3.4:abc`, `/1.2.3.4:abc`, `[::1]:abc`, `1.2.3.255:abc` and `1.2.3.4:8080x`. Other hosts stay `Search` (`10:30am`, `//10:30am`, `3:16pm`), including out-of-range octets, which are version strings rather than IPs (`120.0.6099.109`, `10.0.19041.1234`, `1.2.3.400`, `300.1.1.1:abc`). Accepted limit: `@1.2.3.4` and `//@1.2.3.4` stay `Search` (empty userinfo, no secret leaves the device, and the input reads like a handle). A `username()` gives `Search` (`user@host.com` and `//banque.test@evil.test`, which gives the host `evil.test` (U7), are the classic weapon, rank 2, but no secret leaves the device). The host check is a single function `host_acceptable(url, raw host text, explicit port)`, shared
   with rule 3, on `Url::host()`. The raw host text is taken after any leading `/` (which `url` skips, U7), up to the first `:`, `/`, `?` or `#`, or the bracketed IPv6 including its brackets (a `\` never reaches it, rule 6). Rule 3's explicit port is read from the text, not from `Url::port()`:
   - `Domain("localhost")`;
   - a `Domain` without an empty label (`example..com` fails, as do a leading or trailing dot) that
     contains a dot, or, with an explicit port, any such `Domain`;
   - an `Ipv6` (typed between brackets);
   - an `Ipv4` **only if** the raw host text has four decimal numbers separated by dots, **with no
     leading zero** (`url` reads `0127.0.0.1` as octal, U7). `Url` indeed completes `3.14` into
     `3.0.0.14`: `3.14` and `1.5` are numbers, hence `Search`.
   Amendment (#338): the raw host is read from `https://` + the text without leading `/`. An IP literal also covers a bracketed IPv6 with a zone (`[fe80::1%eth0]`, any zone, empty included): `url` cannot navigate to it, so it is `Malformed` (`[fe80::1%eth0]:80`, `[fe80::1%eth0]:abc`, `//[fe80::1%eth0]:80`, `[fe80::1%eth0]`). A failed parse is also `Malformed` when the raw host `reads_as_host` and the text after it starts with `:`: `//example.com:123456`, `//example.com:abc`, `//localhost:abc`, `/localhost:abc`, `Bücher.example:abc`, `1.2.3.4.:abc`. `reads_as_host` is true, after removing at most one trailing `.`, for an IP literal, `localhost` (ASCII case-insensitive), or a domain of at least two non-empty labels whose last label starts with an alphabetic character (versions and times end in a number and stay `Search`). `example.com:abc` stays `ForbiddenScheme` (rule 5). Accepted limit: when the parse succeeds, `e.g.` and `example.com.` without a port stay `Search` (domains only; an IP literal with a trailing dot is `Malformed`).

   Otherwise `Search`. A lone word (`intranet`) therefore goes to search, as decision 1 accepts.

An input of the form `scheme:` never reaches the search engine as long as it contains no
whitespace (decision 4): it is either `host:port` (rule 3) or `ForbiddenScheme` (rule 5).
Rule 3 refuses, rather than searches, any `host:port` whose host fails the host check. Amendment (#547, #552): such an input is `Search` **only if every label of the raw host is empty or made only of ASCII digits** (times and versions: `10:00`, `10:30`, `3:16`, `1.5:80`, `3.14:80`, `0127.0.0.1:80`); any other label makes it `Malformed`, so an intranet host name and its path never reach a third party over a typo. Dots are U+002E, U+3002, U+FF0E and U+FF61, raw or mapped. Examples → `Malformed`: `nas.:8080/private/path`, `a.:0`, `a.:0/x`, `javascript.:1`, `a.1b.:80`, `a.-.:80`, `xn--ls8h.:8080/private/path`, `écran.:8080/private/path`, `ñas.:80`, `💩.:8080/private/path`, `1nas.:80`, `_nas.:80`, `nas..:8080/x`, `.nas:80`, `example..com:443`, `nas..com:80`, `nas。。com:80`, `१०.:80`. `nas:8080`, `javascript:1`, `nas:443` stay `Page`. No whitespace-free scheme-shaped input with a non-numeric host stays `Search`.

The story's test table (in addition to U1 to U3): `javascript:1`, `tel:112`, `sms:12345`, `vigie:1`
→ `Page` on a host of the same name; `nas:443` → `Page`; `10:30`, `3:16`, `1.5:80` → `Search`;
`evil.test\banque.test:443` → `Search`; `0127.0.0.1` → `Search`; `//1.2.3.4` → `Page`; `//0127.0.0.1` → `Search`; `https://10:30` → `Page` on `https://0.0.0.10:30/`; `http:10:30` → `Page` on `http://0.0.0.10:30/`; `https:0127.0.0.1` → `Page` on `https://87.0.0.1/`; `javascript:alert(1)`, `mailto:a@b.c`,
`about:blank` → `ForbiddenScheme`; `3.14`, `1.5` → `Search`; `1.2.3.4`, `127.0.0.1:8080` → `Page`;
`http:banque.test@evil.test`, `https:/banque.test@evil.test`, `http:/\banque.test@evil.test`,
`https:////banque.test@evil.test`, `https://user:mdp@h.test/`, `//user:secret@evil.test`, `//:secret@evil.test`, `example.com:0`,
`[::1]:0` → `Malformed`; `user@host.com`, `//banque.test@evil.test`, `//user@evil.test`,
`example..com`, `[::1]:80 x` → `Search`; #547, #552: `example..com:443`, `nas.:8080/private/path`, `a.:0`, `a.1b.:80`, `my.2nas.:8080/private/path`, `a.-.:80` → `Malformed`; `example.com:443?q=a b` →
`ForbiddenScheme`; `\u{1}`, `\u{200B}`, `\u{FEFF}\u{202E}`, `\u{200B} \u{200B}`, `\u{FFF9}` → `Empty`; `//u:p@x.test\a`, `//u:p@`, `10:30@office` → `Malformed`; `lunch@10:00`, `//10:00`, `10:000000`, `rdv@10:30`, `\u{2800}`, `10:30am`, `//10:30am`, `3:16pm`, `@1.2.3.4`, `//@1.2.3.4`, `1.2.3.4:abc def`, `120.0.6099.109`, `10.0.19041.1234`, `1.2.3.400`, `1.2.3.256`, `300.1.1.1:abc` → `Search`; `1.2.3.255:abc`, `//1.2.3.4:99999`, `//example.com:99999`, `//[::1]:99999`, `//nas:0`, `1.2.3.4:abc`, `//1.2.3.4:abc`, `[::1]:abc`, `1.2.3.4:8080x`, `//:@1.2.3.4` → `Malformed`; `//nas:8080` → `Page`; #338: `//example.com:123456`, `//example.com:abc`, `//localhost:abc`, `/localhost:abc`, `Bücher.example:abc`, `1.2.3.4.:abc`, `1.2.3.4.:80`, `example.com.:80`, `[fe80::1%eth0]:80`, `[fe80::1%eth0]:abc`, `//[fe80::1%eth0]:80`, `[fe80::1%eth0]`, `[fe80::1%]` → `Malformed`; `example.com:abc`, `v1.2:abc` → `ForbiddenScheme`; `/tmp:1`, `/a:1` → `Page`; `e.g.`, `example.com.` → `Search`; #355: `//example。com:abc`, `example。com:abc`, `1。2。3。4:abc`, `//nas:abc`, `//nas:123456`, `/nas:abc`, `//nas:8080x`, `//nas.:abc`, `/tmp:abc`, `//a-b:abc`, `[::1%]:80`, `[::1%]:abc`, `1.2.3.4.`, `1.2.3.4./x` → `Malformed`; `1．2．3．4:80`, `1｡2｡3｡4/x`, `1。2。3。4` → `Page`; `//10:30am`, `//10:00`, `//1nas:abc`, `//u@nas:abc`, `1.2.3.4..`, `300.1.1.1.` → `Search`; `nas:abc` → `ForbiddenScheme`.

Known limitation: `error: cannot borrow` and `c++: templates` give a scheme (`error`, `c++`) and
not a search: `ForbiddenScheme`, with a notice. That is the price of decision 4. A developer who
pastes a compiler error must put it in quotes or precede it with a word. Same case for `std::vec`.
Conversely, `main.rs` and `node.js` give a `Page` (DNS towards a real top-level domain): accepted
by decision 1. If this gets in the way, a rule "scheme followed by a space → search" is an
amendment of #116, not of this ADR.

Credentials are refused everywhere (rules 2, 3, 4, 6 and 7): a `user@host` is the weapon of display
hijacking (rank 2), and a password has no business being displayed in the bar nor crossing the
bridge to the interface (rank 3), nor going to a third-party search engine (rank 1). A password in
a **parsed** `Url`, or in the raw authority (rule 6), is always `Malformed`; a `user@host` without a
password is `Malformed` in rules 2 and 4 and `Search` in rule 7. Accepted limits: a password that is
not in the authority position (`my password is u:p@x`) is not recognised, we do not parse prose; a
passphrase that contains whitespace other than ASCII tab, LF and CR (space, NBSP, U+3000, VT, FF…:
`//admin:correct horse@bank.test`, `//u:\u{A0}p@x.test`) ends the authority at the blank and stays a
`Search`; and
`U+2800` (Braille blank) stays a `Search`, since Unicode classifies it as neither whitespace nor
ignorable and stripping it would damage page titles (an invisible query holds no secret).
Limitation: a page URL that changes by itself (`UrlChanged`) is
not filtered by this rule; that is the subject of #130.

**Amendment (#805, 2026-12-15):** tab, LF and CR are removed before every rule (#796, PR #799), as WHATWG and `url` do, so `//u:\tp@x.test`, `//u:\np@x.test` and `//u:\rp@x.test` read as `//u:p@x.test` and are `Malformed`: the password never goes to the search engine. Examples → `Malformed`: `//u:\tp@x.test`, `//u:\np@x.test`, `//u:\rp@x.test`, `//u:p@x.test`; → `Search`: `//admin:correct horse@bank.test`, `//u:\u{A0}p@x.test`, `//u:\u{3000}p@x.test`, `//u:\u{B}p@x.test`, `//u:\u{C}p@x.test`.

### 2. Search engine: an `https` URL template validated in the domain

`vigie_domain::SearchEngine::parse(template: &str) -> Result<SearchEngine, SearchEngineError>`.

The template must meet five conditions (**Amendment (#489, 2026-12-07):** the length condition is listed first; it was already enforced by #327):

- it is at most `SearchEngine::MAX_TEMPLATE_LEN` bytes (equal to `AddressInput::MAX_LEN`), otherwise `TooLong`; the error carries nothing of the template;
- it is an `https` URL (an `http` URL gives `NotHttps`, any other error `Malformed`);
- it contains neither a username nor a password (`Credentials`);
- `{query}` appears in it **exactly once** in the whole serialised string **and** that occurrence
  is in `Url::query()` (U5). `url` keeps `{query}` as is in the fragment:
  `https://ex.org/s?q={query}#{query}` gives two occurrences, hence `Placeholder`. Otherwise `Placeholder`;
- the query is therefore present, by construction.

`SearchEngine::url_for(&SearchQuery) -> WebUrl` replaces `{query}` with
`form_urlencoded::byte_serialize` (U6; space → `+`). The host and the scheme come from the
validated template, and the query is encoded: the expected result is therefore an `https` `WebUrl`
on the same host. A property test checks it. **Amendment (#323).** The function is infallible
(`SearchEngine::url_for` in `crates/vigie-domain/src/search_engine.rs`): the validated base `WebUrl` takes the query through
`with_query`, so there is no failure path and no `AddressNotice::Malformed` for it.

Vigie ships no default engine (decision 2). The documentation gives an example with
`example.org`, never a real engine.

### 3. Configuration: port in `vigie-app`, TOML in a new adapter

- Port `vigie_app::ports::Settings`:
  `fn search_engine(&self) -> Result<Option<SearchEngine>, SettingsError>`. `Ok(None)` covers two
  cases: no file, or a file without a `[search]` section.
  `SettingsError { Unreadable, TooLarge, Malformed, InvalidSearchEngine(SearchEngineError) }`.
  No variant carries the file content: the `Display` of a `toml` error quotes the faulty line, so
  it is never propagated.
- New adapter `crates/vigie-adapter-config` (`vigie-adapter-` prefix, hence the adapter layer for
  `cargo xtask arch`). Dependencies: `serde` (workspace) and `toml` (workspace, raised to `1.2.2`
  according to C1).
- File: `$XDG_CONFIG_HOME/vigie/config.toml` if `XDG_CONFIG_HOME` is an absolute path. Otherwise
  `$HOME/.config/vigie/config.toml`. With neither: `Ok(None)`. The XDG Base Directory specification
  says to ignore a relative path; the rule is read in the specification by the story that
  implements it (not verified here). Resolution is a pure function
  `config_path(xdg: Option<&OsStr>, home: Option<&OsStr>) -> Option<PathBuf>`, tested without I/O.
- The file weighs **64 KiB at most** and must be a **regular file**. The adapter applies
  `fs::metadata` (which follows links) before opening: a directory, a FIFO or a device
  (`/dev/zero`) gives `Unreadable`, without opening. After opening, `File::metadata` checks
  `is_file()` again (#486: the `stat` check is in the code, so a device is refused unopened; the open
  uses `O_NONBLOCK|O_NOCTTY`, so a FIFO swapped in after the `stat` does not block). The **read itself is bounded** by `Read::take(MAX + 1)`: if more than `MAX`
  bytes are read, `TooLarge`. The metadata size is only a fast refusal, not the bound, since a file
  can grow between the check and the read. Residual limitation: a file replaced by a device
  between `metadata` and `open` has its driver's `open` run; only the `fstat` after it refuses the
  file. It assumes an attacker who can already write to
  `$XDG_CONFIG_HOME`; we accept it and it is noted in the story.
  The settings adapter follows symlinks (the `stat` and the open both do), whereas history recovery
  treats a symlink as not regular (ADR-0008 H17): the two differ on purpose, since each protects a
  different operation (reading a user-owned file vs. moving a database aside).
  Format:

  ```toml
  [search]
  template = "https://example.org/search?q={query}"
  ```

  `deny_unknown_fields`. An unknown key gives `Malformed`: we refuse rather than silently ignore a
  typo.
- The shell reads the configuration **once** at startup. On error, it logs the variant (without
  content), starts without an engine, and the bar accepts addresses (criterion of #116).
  Hot reloading is out of scope.
- Rejected alternative: reading the configuration in the shell. The format would leak into the
  composition root, and the epic's `cargo xtask arch` criterion requires a port. Rejected
  alternative: `dirs`. Two environment variables do not justify a dependency (ponytail).

### 4. Use case: `Browser::submit_address`

- `Browser` keeps `search: Option<SearchEngine>`, set by `Browser::with_search_engine`.
- `submit_address(engine, &AddressInput)`:
  - `Page(url)`: `load` in the active tab. If there is no tab, `open_page` (decision 6);
  - `Search(q)` with an engine: the same, with `url_for(q)`;
  - `Search(_)` without an engine, or any `AddressError`: **no engine call**. An `AddressNotice` is
    recorded (`Empty`, `ForbiddenScheme`, `Malformed`, `NoSearchEngine`, `InputTooLong`).
  - `UiMessageError::InputTooLong` (§5) has no valid `AddressInput`: `Browser` will need a method
    that records a notice without going through `submit_address` (to plan in #123/#128).
  - A refused input is not a `BrowseError`. It is a normal outcome, shown to the user and never
    logged as an error. Only an engine failure gives `BrowseError::Engine`.
- The notice is cleared on the next successful input, and when the active tab changes. It is **not** cleared by `UrlChanged`: it describes the input, not the page, and a URL change by the page (`pushState`, redirect) must not erase it (or the draft kept by §6). Closing the active tab, including through `window.close()` (`ViewClosed` → `remove()`), changes the active tab and therefore clears it.
- Projection `Browser::address_bar() -> AddressBar { text: Option<AddressText>,
  notice: Option<AddressNotice> }`. `text` is the active tab's `WebUrl::as_str()` (U4: ASCII, punycode,
  encoded bidi), truncated to `AddressInput::MAX_LEN` bytes with `…`. **Amendment (#323, #446):** `AddressText` carries the truncation (`AddressText::is_truncated`, `crates/vigie-app/src/address_bar.rs`); `AddressBar` has no `truncated` field. An unchanged truncated address is never sent (§6). An edited one is sent as typed, even if it is a prefix of the real address: the host is in the shown prefix, and the edit is the user's choice. The reason is rank 4: a page can push
  a URL of several MiB through `pushState`, and it would be sent back to the interface on every render.

### 5. Interface ↔ core protocol (amends ADR-0006 §2)

- New command `UiCommand::Go(AddressInput)`. Wire format: `{"cmd":"go","text":"…"}`.
  `UiCommand` loses `Copy`, and keeps `Clone`, `PartialEq` and `Eq`.
- `MAX_MESSAGE_LEN` goes from 256 bytes to **65,536 bytes**, a single limit for all messages. In
  JSON, an 8,192-byte input can grow up to about 6 times (`\uXXXX`), i.e. about 49 KiB. The limit
  is still checked **before** parsing. Rejected alternative: a limit per command. It would require
  reading `cmd` before knowing the limit, hence parsing before bounding.
- Beyond `AddressInput::MAX_LEN` bytes of decoded text (same measurement as `AddressInput`, §1): a new variant
  `UiMessageError::InputTooLong`. The shell translates it into `AddressNotice::InputTooLong`: the
  user sees a message, and the input is not silently lost. `maxlength="8194"` (`MAX_LEN` + 2, UTF-16 code units) lets an over-long paste through so that the core
  answers `InputTooLong` instead of the field silently cutting it. The margin of 2 is needed because
  WebKitGTK 2.54.3, on text inserted through the editing path (`execCommand('insertText')`), drops a
  whole surrogate pair that does not fit instead of splitting it: with `MAX_LEN + 1`, 8,192 ASCII
  characters followed by an emoji would leave exactly 8,192 bytes, accepted with no notice. With a
  margin of 2 a cut drops at most one unit, so the field keeps at least `MAX_LEN + 1` bytes. It is not
  removed: a huge paste would exceed `MAX_MESSAGE_LEN` and be logged with no notice. Any value the
  field holds encodes to at most about 49.2 KB of JSON. 4,097 `é` (8,194 bytes) pass the HTML and are
  refused by the core with this notice. The `go` message also sends `value.toWellFormed()`: a script
  can set a lone surrogate (`maxlength` does not apply to `.value`), which `serde_json` would refuse as
  `Malformed` with no notice; it becomes U+FFFD instead. Measured in `tests/x11.rs`: the `insertText`
  case above, and a scripted lone surrogate. A real Ctrl+V paste is not verified.
- An unknown field gives `Malformed`, not `Unknown`: the ADR is aligned with the code and with
  serde (#109, point 1).
- The render becomes `vigie.render({"tabs":[…],"address":"…"|null,"truncated":bool,"notice":"…"|null,"focused":bool})` (the `truncated` key is derived from `AddressText::is_truncated` by the `ui_protocol.rs` render encoder).
  `focused` is adapter-to-interface data, not part of `AddressBar`: `WryChrome::render` sets it to
  `gtk_widget_is_focus` of the interface view (§6). `notice` is a closed code (`empty`, `forbidden_scheme`, `malformed`, `no_search_engine`,
  `input_too_long`). The French text lives in `chrome.html`: no free text crosses the bridge.

### 6. Input being typed versus `UrlChanged`: the interface keeps the draft, the core is authoritative for the address

- The draft never leaves the interface view before Enter (rank 1). The core knows nothing of it.
- "Focus in a page view" is told apart from "window inactive" (alt-tab): `gtk_widget_is_focus` stays
  `true` on the interface view while the whole window is deactivated (measured under openbox only), and becomes `false` once a page
  view takes focus. `document.hasFocus()` is `false` in both cases, so it is not used. A render queued
  before the page has loaded carries the value read when it was encoded; harmless, no draft exists yet.
  `focused` is read when the render is encoded and `dirty` is judged when its script runs: a click in
  that tiny gap sees a stale value.
- On each render, the field takes the `address` value, **unless** the interface view is the focus
  widget of its toplevel (`focused` in the render, `gtk_widget_is_focus`), the `<input>` is its active element and its content differs from
  the last rendered address ("dirty" draft). When the active tab id of the render
  differs from the previous render's, the field takes `address` whatever the focus ("New tab",
  "Close" on the active tab, any future path). No protocol change: the render already carries
  `tabs[].id` and `tabs[].active`. `#notice` is written only when its text changes, so the
  `role=status` live region does not re-announce an identical notice.
- If `truncated` is true and the draft is not "dirty", Enter sends nothing: the field contains an
  address cut by `…`, which would not be the page's address.
- After Enter, the draft becomes "clean" again, and the next render shows the real address,
  **unless** a refusal notice is set (`NoSearchEngine`, `InputTooLong`, `Malformed`…): the draft is
  then kept, so that the user corrects it instead of retyping it.
- The field is an `<input>` placed **outside** the list rebuilt by `replaceChildren()` (#111).
  It is filled through `.value` (text, never HTML) and carries `maxlength="8194"` as extra defence
  (in UTF-16 code units; the byte limit stays in the core).
- The interface view gets `set_enable_dns_prefetching(false)`, like page views (#111): the
  "0 requests while typing" does not rely on a WebKit default.

### 7. Address after `pushState`

The `WryPageEngine` adapter also emits `UrlChanged` on the `uri` notification (W1), provided the
research story confirms that it fires. That notification is deduplicated for same-document changes;
every main-frame `LoadEvent::Committed`, however, emits even for the address already shown (reload,
#184; measured in `tests/x11.rs`). **Amendment (#323, #322):** a main-frame commit of a URI that is not a `WebUrl` (`about:blank`) emits `UrlCleared` (ADR-0005 §4), and the tab becomes blank. Other non-`WebUrl` notifications (same-document, loading) emit nothing.

## Consequences

- New crate `vigie-adapter-config`, and `toml` raised to `1.2.2` in `[workspace.dependencies]`.
  `proptest = "1.12.0"` becomes a dev-dependency of `vigie-domain`. The allowlists of
  `vigie-domain` and `vigie-app` do not change.
- Fact W1 (`uri` notification on `pushState`) is established by a research story, before the
  interface and the engine adapter. Fact W2 (keyboard focus between views) is measured by the X11
  scenarios `abandoned_draft` and `deactivated_window_keeps_draft`, under Xvfb with no window manager
  and under Xvfb + openbox (#301).
- Known limitation: a host name without a dot other than `localhost` (`intranet`, `nas`) goes to
  search if typed without a scheme or port. The user types `https://nas` or `nas:443`.
  This limitation is accepted (decision 1).
- Follow-up (#130): `WebUrl` derives `Debug` (`web_url.rs:11`), so `Destination::Page`
  prints the whole URL, token included. The masked `Debug` of `AddressInput` protects nothing as
  long as `WebUrl` is not masked too, or `Destination` is not.
- The "dirty" draft (§6) depends on the focus of the interface view, not only of the `<input>`:
  the interface document keeps its `activeElement` when a click goes into a page view, so the rule
  also requires `focused`, the render field read from `gtk_widget_is_focus`. Not
  `document.hasFocus()`, which is also `false` when the whole window is deactivated and would drop the
  draft on alt-tab. Verified by `abandoned_draft` (a click in the page view, then a render through `WryChrome::render`, replaces
  the draft: #279) and `deactivated_window_keeps_draft` (another toplevel takes the focus, a render
  keeps the draft, and the field keeps focus on reactivation: #301), both under openbox.
- With no engine configured, the first search shows an explanation and not a result. This is
  accepted (decision 2).
- Not verified: W1, the XDG rule on relative paths (read by the configuration story), and window managers other than openbox.
- **Amendment (#579, after #573):** rule 7 refuses more numeric addresses that carry a tail. Each of
  these is `Malformed`: a `\` after a numeric host, read as `/` (`192.168.1\admin`,
  `192.168.1:8080\admin`, also a valid IPv4: `1.2.3.4\admin`); userinfo before a numeric host with a tail
  (`u@192.168.1/admin`, the host is read after the last `@`; `user@host.com` stays a search); a host of three
  or more labels that `url::Host::parse` reads as IPv4 (`0xC0.0xA8.1/admin`); and a four-label host with an
  octet above 255 unless the tail is `:` with no `/`, `\`, `?` or `#` (`300.1.1.1:abc` stays a search,
  `300.1.1.1:abc/secret` and `192.168.0.300:22x/home` are refused). Accepted limits, still searches: hosts of
  one or two labels (`3232235777/admin`, `192.168/admin`, `10.1/secret`: fractions, dates and versions
  would become errors), and full-width `／`, `：` and `%2F` after a numeric host (browser behaviour not verified).
- **Amendment (#584, after #579):** three more inputs without whitespace are `Malformed`, never searched
  (VISION principle 1). (1) A bracketed IPv6 literal after `user@`, followed by `/`, `:`, `?`, `#` or `\`
  (`u@[fd00::1]/admin`, `u@[::1]:8080/x`). (2) A `\` anywhere in the tail of an IPv4 or bracketed IPv6
  literal (`[::1]\x`, `1.2.3.4:80/a\b`, `1.2.3.4?a\b`); this widens #579 point 1. (3) A `\` after any `host:port` (`nas:8080\admin`, `example.com:443\x`, `10.1:8080\secret`, `1nas.:80\x`, `10:00\x`), or after a `/`, `?` or `#`
  tail that holds a `\` (`nas:8080/a\b`): same result as the `/` form of a refused host. The check runs before
  rules 4 and 5. Moved rows, all never a page or a search before or after except where noted: `javascript:1\x`,
  `file:80\x`, `nas:8080\admin` were `ForbiddenScheme` and are now `Malformed`; `10.1:8080\secret`, `1nas.:80\x`,
  `10:00\x` were searches. Rows left out of that list: `nas:8080/a\b`, `example.com:443\x`, `nas:8080?a\b`,
  `localhost:3000\api` (`ForbiddenScheme` → `Malformed`); `_nas:80/a\b`, `1:2\3`, `//nas:8080\admin`, `[::1]:80\x`,
  `[::1]/a\b`, `//u@[::1]/x` (`Search` → `Malformed`). `http:80\x`, `https:443\x` and `HTTP:8080\x` keep their rule 4 result (a page).
  The userinfo is now stripped before the host is split.
  Accepted limits: a named host without a port followed by
  `\` (`example.com\x`, file-like text), `user@host.com`, any text with whitespace, and `C:\Users\me` (`ForbiddenScheme`, as before).
- **Amendment (#591, after #584):** four decisions, all from VISION principle 1, which ranks above the
  convenience of searching these strings. (1) A text without whitespace that starts with `\` (after any `/`)
  and whose first segment, read after `user@`, is a named or numeric host or a bracketed IPv6 literal is
  `Malformed` (UNC-like: `\\192.168.1.10\share\secret`, `\nas:8080\admin`, `\\u@[::1]/x`, `/\u@[::1]/x`); a numeric first segment of any length counts (`\\127.1\c$`, `\\10.1\share`,
  `\\2130706433\x`), a `[` that is not an IPv6 literal does not (`\[TODO]` stays a search). (2) Rule 3, the `\`
  check of #584 and the `host:` check of rule 7 read the host after `user@`: `u@nas:8080/admin`,
  `u@10.1:8080\secret`, `u@10:00\x`, `u@example.com:abc`, `u@nas:abc`, `u@nas:8080x` are `Malformed`; an empty user name before `host:port` (`@1.2.3.4:80`) stays `Malformed`. (3) The `http`/`https` exemption of the
  `\` check holds only where rule 4 runs, that is without a leading `/` or `\` nor a user name (`u@http:80\x`, `u@HTTP:8080\x`): `//http:80\x`,
  `/https:443\secret`, `//https:443/a\b` are `Malformed`, `http:80\x` stays a page. (4) A bracketed IPv6 literal
  is never a search, whatever follows it or nothing (`u@[::1]`): `[::1]x\y`, `u@[::1]x`. Moved rows (`Search` → `Malformed`):
  the inputs above, `//u@nas:8080`, `user@example.com:80`, `//u@nas:abc`, `u@example.com:abc`,
  `//u@example.com:abc`, `admin@router.local:8080x`, `u@[::1]`, `u@[fd00::1]`, `u@http:80\x`, `u@nas:abc`, `\\127.1\c$`, `\\[fe80::1%eth0]\share`; also `git@github.com:owner/repo.git`, `@alice:matrix.org`, `me@work:late`, `a@b:c`, `@[::1]` (`Search` or `Page` → `Malformed`), `javascript:x@nas:80`, `u:p@nas:80` (`ForbiddenScheme` → `Malformed`); also `\frac`, `\alpha`, `\n`, `\textbf` (LaTeX and escape queries: any `\word` reads as a host, `\nas` looks the same). The two accepted limits of #584 for a user name before
  `host:port` and for `u@[::1]x` are closed.
- **Amendment (#620, after #591):** four decisions, from VISION principle 1. (1) A user name before an IP literal or
  `localhost` is never a search: `u@192.168.1.10`, `@192.168.1.1`, `//@1.2.3.4`, `admin@127.0.0.1`, `u@localhost`,
  `u@localhost/x`, `u@localhost\x` are `Malformed` (`Search` → `Malformed`); a text with whitespace (`u@localhost x`) stays a search. Cost: none known, no email address ends in an IP literal or in
  `localhost`. A user name before a named domain with no port stays a search (`john@example.com`), the known limit of this ADR.
  (2) A UNC-like text whose host is empty once the user name is stripped is `Malformed` (`\\nas@\share`, `\\nas@`); only an empty host is covered (`\\nas@%\share` stays a search). Cost: `\@` is `Malformed` too.
  (3) A leading `\\host\` is an address even when whitespace follows, if the host segment has no whitespace and
  is host-shaped: `\\nas\My Documents\x.pdf`, `\\192.168.1.10\share\Q3 report.xlsx` are `Malformed`. Cost, accepted: a search
  that starts with `\\word\` and has spaces later is refused; the user can rephrase it. (4) Rows of #591 decision 1 missing from
  the list above, `Search` → `Malformed`: `\.`, `\*`, `\$`, `\d`, `\d+`, `\1` (regex and escape queries; any `\word` reads as a
  host). Cost: such queries are refused.
- **Amendment (#640, after #620):** two decisions, from VISION principle 1. (1) A user name before a host that a browser
  reads as IPv4 is never a search: `u@10.0.1`, `u@0x7f.0.0.1`, `u@0177.1`, `u@2130706433`, `u@0x7f.1` are `Malformed`
  (`Search` → `Malformed`), extending #620 decision 1 beyond the full dotted quad. Exception: one or two plain decimal labels
  (no leading zero) whose last label is below 16777216 stay a search: `standup@9`, `node@18`, `@2024`, `python@3.12`. Cost,
  accepted: `u@127.1`, `u@10.1` and the whole 0.0.0.0/8 range (`u@0:80`, `u@1`, `u@65535`) also stay a search and leak a user name and a loopback or short private address, because they cannot
  be told apart from `python@3.12`; breaking two-part `package@version` and `meeting@time` queries costs more. The same rule
  also moves `Search` → `Malformed` three-label or larger texts: `lodash@4.17.21`, `react@18.2.0`, `python@3.12.1`,
  `meeting@10.12.2024` (three decimal labels), and `release@20241210`, `order@123456789` (one label of 16777216 or more).
  Cost: three-part semver `package@x.y.z` and dotted dates are refused, because they are IPv4 to a browser. Accepted
  (architect decision on #640): they cannot be told apart from `u@10.0.1`, and the user can rephrase without `@`. A port does not turn a refused host into a search (`u@2130706433:80`, `u@0177.1:80` → `Malformed`). A host ending in two dots followed by a port is `Malformed` under #573 (three or more labels, empty ones included): `u@9..:80`, `u@2130706433..:80`, while `u@9..` stays `Search`. The host is read as the browser reads it, with one trailing dot dropped and no more: `u@1.2.3.4.` is `Malformed`, `a@1.` and `u@3.12.` stay a search (version shape once the dot is off), and `@0..`, `u@9..`, `u@3.12..` stay a search because a host ending in two dots is a domain, not an IPv4 (url 2.5.9 `ends_in_a_number`). Cost, accepted (board decision on #642): IPv4-shaped hosts ending in two dots stay a search too, because url reads them as domains: `u@2130706433..`, `u@10.0.1..`, `u@1.2.3.4..`. The leading-zero rows `meeting@10.05`, `pay@1.05`, `call@0700` moved to `Malformed`. (2) A UNC-like prefix is an
  address even when whitespace comes later, extending #620 decision 3: a run of two or more `/` or `\` with at least one `\`, then
  a host segment with no whitespace ending at `/` or `\`, judged as for a text without whitespace. `\\nas/My Documents/x.pdf`,
  `\\192.168.1.10/share/Q3 report.xlsx`, `\\\nas\My Documents\x.pdf`, `/\nas\My Documents\x`, `\/nas\My Documents` are `Malformed`
  (`Search` → `Malformed`). Cost, accepted: a search that starts with such a run and a host-shaped word is refused. A single leading `\`
  before whitespace (`\ foo bar`) and `//nas/My Documents/x.pdf` (no `\`, not UNC-shaped; separate decision) stay a search.
  **Amendment (#783, 2026-12-14).** The host segment after the leading run also ends at `?` or `#` (url 2.5.9 reads `\\nas?a b` as host `nas`; WebKitGTK not verified). `\\nas?a b`, `\\nas#x y`, `\\[::1]?a b`, `\\nas@?a b`, `\/nas?q x` → `Malformed`; `\nas?a b`, `\ foo?`, `//nas?a b` stay a search. Cost, accepted: a query starting with `\\word?` and containing spaces later is refused.
