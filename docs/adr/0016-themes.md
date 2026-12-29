# ADR-0016 — Themes: appearance model, switching without restart, storage, window surface

- Status: proposed (accepted by the board on merge)
- Date: 2026-12-17
- Epic: #927 (roadmap item 11, themes). Prerequisites: ADR-0001 (hexagon), ADR-0002 (typed errors),
  ADR-0006 (chrome through `with_html`, CSP), ADR-0011 (one `gtk::Layout`), ADR-0012 (interface view
  recovery), ADR-0014 (C1 card, C2 tint/gradient), ADR-0015 (tokens, contrast check, amendments
  #895 and #921).
  Amends: ADR-0015 §1 and §3 (`CONTRAST_PAIRS` becomes `contrast_pairs(theme, accent)`, `focus`
  becomes `accent`, the §3 user-agent button exception goes with `control`) and ADR-0015 amendment
  #921 point 6 (gradient classification, §5).
  Amended: §2, §3 and §4 by the #947 amendment (review of PR #946); §6 by the #929 research amendment and the #949 and
  #963 amendments (reviews of PR #948 and #961), consolidated by #1005 (review of PR #975), with follow-ups by #1015
  (review of PR #1014) and wording fixes by #1022 (review of PR #1021); §6 step 1, the point 5 table, point 11
  and the "Not verified" paragraph by #1030 (follow-up of PR #1025); points 10.1 and 10.2 by #1030 (points 6-7);
  point 7 of the #947 amendment by #1022 and #1030; §6 points 1, 6, 7, 10.2 and 11 by #1192 (owner watch); the `<select>` popup bullet of the #947 amendment by #989.

## Context

Epic #927 asks for a theme choice (System, Light, Dark, High contrast, one tinted theme), a curated
accent, a floating page card, a tinted or gradient window background, a 3:1 active-tab indicator,
all stored locally and applied without a restart. WCAG 2.2 AA must hold in every theme × accent,
and the high-contrast theme reaches AAA text (7:1). The PO left six facts to the architect. This ADR
settles the four that can be decided from the code and the sources; the two that need a
measurement (OS colour scheme, card shrink) go to research stories that amend this ADR.

Order from `VISION.md`: privacy > hostile web > secrets > robustness > performance > replaceability.

## Facts verified at the source (2026-12-17)

| # | Fact | Proof |
|---|---|---|
| G1 | The `Settings` port is read-only by contract ("Vigie never writes it"); `config.toml` is the user's file. | `crates/vigie-app/src/ports/settings.rs`, trait docs |
| G2 | `toml 1.2.3` is built with its default features `parse`, `display` and `serde`, so `toml::to_string` is available to `vigie-adapter-config` with no new dependency or feature. | `cargo tree -e features -i toml` |
| G3 | The chrome document paints an opaque `background: var(--sidebar-bg)` on `body`, and the chrome view covers the chrome area only (`layout::layout`). Chrome text is therefore never drawn over the window background. | `crates/vigie-adapter-wry/assets/chrome.html` (`body` rule); `crates/vigie-app/src/layout.rs` |
| G4 | The product's host is a `gtk::Layout` (`ViewHost`), which calls `set_size_request` on each view itself in `place`. The C1/C2 spike measured a `gtk::Fixed`. | `crates/vigie-adapter-wry/src/view_host.rs`; ADR-0014 "Interaction with ADR-0011" |
| G5 | `gdk 0.19.0` has `Window::ensure_native` and `Window::shape_combine_region`; `gtk 0.19.0` `Settings` has `gtk_theme_name()` and `connect_gtk_theme_name_notify`, and `is_gtk_application_prefer_dark_theme()`. | `gdk-0.19.0/src/auto/window.rs`; `gtk-0.19.0/src/auto/settings.rs` |
| G6 | `zbus 5.19.0` is already in `Cargo.lock`, pulled by `secret-service 5.2.0` and `zbus-secret-service-keyring-store 1.0.1`; it has a `blocking-api` feature. The newest `zbus` is 6.7.0, published 2026-12-17 (under 7 days); the newest eligible is 6.6.0 (2026-11-30), MIT, MSRV 1.89. | `cargo tree -i zbus`; `zbus-5.19.0/Cargo.toml`; `cargo info zbus`; crates.io API |
| G7 | `ashpd 0.14.3` (MIT, MSRV 1.89, published 2026-11-21) depends on `zbus ^6.0.0`: adopting it puts a second `zbus` major in the tree while the keyring stays on `secret-service` 5 (#509). | `ashpd-0.14.3/Cargo.toml`; `cargo info ashpd` |
| G8 | The derived contrast test of ADR-0015 #895 already builds every foreground × background pair of the stylesheet; it reads the colours from `TOKENS`. | `crates/vigie-adapter-wry/src/tokens_css.rs` tests |

**Not verified** (research stories below): how the OS light/dark preference is read on X11 and
whether a change is seen while running (#927 fact 2); why the card cannot shrink and whether it does
on a `gtk::Layout` (fact 4; answered by the §7 amendment: it shrinks on the `Layout`); whether a
`draw` handler on a `gtk::Layout` paints under its children as on a `Fixed` (measured in the §7
amendment: the `Layout` shrinks and its `draw` handler paints under
the children; still open: whether the `Fixed` caused the shrink failure (not verified) and why the
corners are lost (not established)).

## Decision

### 1. Appearance model: closed enums in `vigie-app`

New module `vigie_app::appearance`, pure, no dependency:

- `Theme` = `Light | Dark | HighContrast | Sage` (the tinted theme: a light, green-grey palette of
  our own; no value or name from Zen Browser).
- `ColorScheme` = `Light | Dark` (what the OS prefers). `ThemeChoice` = `System | Fixed(Theme)`;
  `ThemeChoice::resolve(ColorScheme) -> Theme` maps `System` to `Light` or `Dark`.
- `Accent` = a closed list of five: `Blue` (today's `#0b57d0`), `Teal`, `Violet`, `Magenta`,
  `Orange`. Each accent has **one colour per theme**, so it can reach 3:1 on dark and light
  surfaces alike.
- `BackdropStyle` = `Tint | Gradient`. `Appearance { theme: ThemeChoice, accent: Accent, backdrop:
  BackdropStyle, card: bool }`, default `System`, `Blue`, `Tint`, `card: true`.
- Each enum has a stable lowercase `name()` and a `parse(&str)` that fails with
  `AppearanceParseError` (`UnknownTheme`, `UnknownAccent`, `UnknownBackdrop`), carrying no part of
  the input. These names are the storage format and the chrome protocol tokens.

A free colour picker is rejected by PO decision 2: only a closed set can be proved by a test.

### 2. Tokens per theme × accent; the contrast check runs over the cross product

- `pub const fn tokens(theme: Theme, accent: Accent) -> Tokens`. `TOKENS` stays, equal to
  `tokens(Light, Blue)`, so today's colour values do not change (controls do: see #947 point 5).
- `Tokens` gains `accent` (replaces `focus`: focus ring, active-tab indicator), `control`
  (the face of buttons, inputs, selects and textareas, so no control is left to the user agent:
  in Dark, a user-agent face would be light under light text), and `indicator_width`, `card_margin`,
  `card_radius` (`Px`; superseded, see §7 amendment: added in #953 and removed in #958 (closes
  #954)).
- `Requirement` gains `EnhancedText` (7:1, SC 1.4.6). `pub fn contrast_pairs(theme, accent) ->
  Vec<ContrastPair>` declares the pairs for one combination; in `HighContrast` every `NormalText`
  pair is `EnhancedText`. The pair `accent on sidebar-bg` (`NonText`) is the declared active-tab indicator pair. The
  indicator itself is drawn on the `li.active` `surface` background (#937, `box-shadow: inset var(--indicator-width) 0
  0 var(--accent)`, `chrome.html:14`); `accent on sidebar-bg` and `accent on surface` are both declared at 3:1
  (`design.rs:500-501`), so both cover it. The §3 exception for user-agent button faces disappears with `control`.
- The derived test of ADR-0015 #895 (G8) runs for **every** `Theme × Accent` (4 × 5 = 20
  combinations, a few thousand ratio computations: well under a second). A deliberately failing
  `Tokens` value proves once that the check can fail.

### 3. Switching without a restart: class blocks in the composed document

- The adapter renders the non-colour tokens in `:root { … }` (unchanged) and the colour tokens of
  **every** combination in `:root.theme-<theme>.accent-<accent> { … }` blocks, plus today's colours
  in the plain `:root` so the first frame is Light + Blue until the first message. About 20 blocks of
  10 declarations: a few KB in a document that already holds the font. (Superseded by the #947
  amendment, points 1 and 10: 4 theme blocks plus 20 accent blocks, and the first frame carries the
  resolved classes.)
- The script gains `window.vigie.setAppearance({theme, accent})`, which replaces the
  `theme-*`/`accent-*` classes on `document.documentElement`, after checking each name against a
  fixed list in the script (an unknown name is ignored). Appearance changes by toggling classes
  only (ADR-0015 §4, #921 point 4). The script's `sha256` in the CSP is updated, as for any script
  change; the CSP directives are unchanged (#947 point 12).
- The shell sends `setAppearance` with the resolved theme in the same batch as the first render, and
  again after each reload (ADR-0012 recovery) and each change.

Rejected:

- **Recompose and reload the document** (`load_html`) on each change: loses the chrome's live state
  (typed address, open panels) and relies on the recovery replay for a user action; slower and
  visible as a flash. The class switch keeps one document and one CSP.
- **CSS `prefers-color-scheme`**: covers only light/dark, not four themes and an accent, and how
  WebKitGTK maps it from GTK is not verified.

### 4. Storage: a separate file owned by Vigie

- `$XDG_CONFIG_HOME/vigie/appearance.toml` (same base rule as `config_path`), written only by Vigie,
  only when the user changes a setting in the interface. `config.toml` stays read-only (G1) and
  holds no appearance key: one source per value.
- Port `AppearanceStore` in `vigie-app` (`load() -> Result<Option<Appearance>,
  AppearanceStoreError>`, `save(&Appearance) -> Result<(), AppearanceStoreError>`), adapter
  `TomlAppearanceStore` in `vigie-adapter-config` (G2: no new dependency).
- Read with the guards of `TomlSettings` (regular file, bounded size, `fstat`); 4 KiB limit.
  Unknown key or unknown value: the **whole** file is `Malformed` and the default `Appearance` is
  used. The file is not rewritten on load; it is overwritten only by the user's next choice.
- Write: a temporary file in the same directory, created exclusively with mode `0600`, written,
  `fsync`ed, then `rename`d over the target. A crash leaves the old file or the new one, never half.
  (Unique temporary name, leftover skipped, directory created: #947 point 2. Malformed reported
  once, next save drops old fields: #947 point 3.)
- `AppearanceStoreError` = `Unreadable | TooLarge | Malformed | Unwritable`, no path, no content.

Rejected: writing `config.toml` (it is the user's file; keeping comments needs `toml_edit`, a new
dependency, and a bug there destroys the user's text); the history database (history can be disabled,
and its recovery rules, ADR-0008, are not a preference's); the keychain (not a secret).

### 5. Window surface: values through a port; gradient never under chrome text

- Port `WindowSurface` in `vigie-app`: `paint(WindowBackground)` only (`set_card(Card)` superseded, see §7 amendment).
  `WindowBackground { start: Rgb, end: Option<Rgb> }`, from `window_background(theme, accent,
  backdrop)`; `Card = Square | Rounded(Px)` (superseded, see §7 amendment: no `Card` type). Implemented by `ViewHost` in `vigie-adapter-wry`: a
  `draw` handler on the host for the background (the "native window + X11 Shape for the corners" clause is superseded, see §7 amendment).
  No GTK type crosses the port (ADR-0014 C2).
- The card **margin** is layout: `layout::layout` takes the margin and insets the page area; the
  window background shows through it. Card off = margin 0, square.
- (Superseded, see §7 amendment and the decision on #951: no shape is built, `WindowSurfaceError`
  and its only variant `ShapeUnavailable` were never built, and `paint` returns no `Result`.) If the
  Shape step fails (no X11 Shape, `ensure_native` returns `false`), the adapter shows a
  square card with the same margin and reports a typed `WindowSurfaceError::ShapeUnavailable` once;
  nothing panics (PO decision 5).
- **Gradient classification** (ADR-0015 #921 point 6): the gradient is painted by GTK, outside the
  chrome CSS. The chrome document is opaque over its whole area (G3), so no chrome text is drawn on
  the window background and the background has no contrast pair. The chrome CSS keeps **no**
  gradient: the #921 rule (an image in `background` fails) stays as it is, and the CSP is not widened.
  Grain stays out (epic "Out of scope").

### 6. Following the OS colour scheme: XDG portal, unique-name subscription

Consolidated text (#1005). It replaces the base text and the #949 and #963 amendments,
which it merges and partly reverses (point 1: the subscription now targets the portal's unique name; review of PR #975);
it keeps the mechanism chosen by the #929 research amendment, summarised under *Mechanism
(story #929)* below.
History: the #929 research amendment chose the mechanism (measured in `docs/knowledge/design-system/color-scheme.md`);
#949 set the adapter design (review of PR #948); #963 followed up (review of PR #961); #1005 consolidated it (review of
PR #975); #1015 settled the follow-ups of the review of PR #1014 (points 1, 6 and 10); #1022 corrected the wording of
points 1, 6 and 10 and of Z9 (review of PR #1021); #1030 aligned step 1 and point 11 with PR #1025 and settled
points 10.1 and 10.2. Earlier wordings are in the git history of this file.

#### Mechanism (story #929)

The XDG portal `org.freedesktop.portal.Settings`: `ReadOne("org.freedesktop.appearance", "color-scheme")` (`0` no
preference, `1` dark, `2` light) for the first value, the `SettingChanged` signal for changes, through `zbus 6.9.0` (async API; see the amendment at the end of §6).
Chosen against these criteria, in this order: no network (local D-Bus only, 0 `AF_INET`/`AF_INET6` under `strace`);
does not block startup (bounded wait); sees a change while running; testable without a desktop (private bus); no
second `zbus` major (G6, G7). Rejected: GTK `Settings` (under Xvfb it reports `Adwaita`, `prefer-dark = false`, never
the OS preference; change notification not verified); `ashpd` (G7, not needed). Measured by #929 for a single read:
failure in 0.7 ms with no bus, 2.3 ms with a bus and no portal, about 10 ms with a portal.

#### Facts read in the registry source

| # | Fact | Proof |
|---|---|---|
| Z1 | `connection::Builder::method_timeout(Duration)` bounds `Connection::call_method`, which wraps the reply in `timeout(..)`; on expiry it returns `zbus::Error::InputOutput` of kind `TimedOut`. Bounded: `Connection::call_method`, `Proxy::call_method`, `Proxy::call`, and the `AddMatch` of a subscription. Not bounded (`Connection::call_method_raw`): `Proxy::call_with_flags` and the `GetNameOwner` that a subscription on a **well-known** name sends. With no call to `method_timeout`, the bound is `None`. | `zbus-5.19.0` (not re-read on 6.9.0 except as the amendment says): `src/blocking/connection/builder.rs` l. 295-301; `src/connection/mod.rs` l. 81, 262-272, 286, 998-1006; `src/proxy/mod.rs` l. 818-834, 842-851, 862-890; `src/message_stream.rs` l. 134 |
| Z2 | `Proxy::receive_signal_with_args` (async since #1159) adds the match rule on the bus before it returns; string-argument filters run on the bus side. | `zbus-5.19.0` `src/blocking/proxy/mod.rs` l. 300-312, `src/proxy/mod.rs` l. 1133-1160; 6.9.0: `src/proxy/mod.rs` l. 938-958 (`SignalStream::new` is awaited inside `receive_signal_with_args`) |
| Z3 | `SignalStream::new` has two branches. **Well-known** destination: it subscribes to `NameOwnerChanged` from `org.freedesktop.DBus`, sends an unbounded `GetNameOwner`, waits in a join loop that also breaks on a `NameOwnerChanged` for the name, and calls `.expect("`NameOwnerChanged` signal has no args")` on it; later it adopts any `new_owner` of a `NameOwnerChanged` that passes the filter. **Unique** destination: one `MessageStream::for_match_rule` on the signal rule, no `NameOwnerChanged` stream, no `GetNameOwner`, no `.expect`, and the stream keeps that unique name for its life. | `zbus-5.19.0` (6.9.0: `.expect` at l. 1240, A4) `src/proxy/mod.rs` l. 1153-1159 (unique), 1160-1260 (well-known: `call_method_raw` at l. 1179-1189, join loop l. 1191-1231, `.expect` l. 1203), l. 1268-1281 (`filter`) |
| Z4 | (zbus 5.19.0; zbus 6 differs, see A3 of the #1161 amendment) An error reply message, whatever its name, becomes `zbus::Error::MethodError(name, detail, message)`. `zbus::Error::FDO(..)` comes only from a typed proxy method returning `fdo::Result`, so a plain `call_method` yields `MethodError("org.freedesktop.DBus.Error.UnknownMethod", ..)`, never `FDO(UnknownMethod)`. `zbus::Error` is `#[non_exhaustive]`. | `zbus-5.19.0` `src/error.rs` l. 12-15, 22, 40, 48, 253-259, 269-287; `src/connection/socket_reader.rs` l. 135 |
| Z5 | `method_timeout` reaches the connection only after `connect()` returns; SASL and the `Hello` reply are read inside `connect()`. Opening the connection is **not bounded**. | `zbus-5.19.0` (not re-read on 6.9.0) `src/connection/builder.rs` l. 595, 603; `src/connection/handshake/client.rs` l. 202-205 |
| Z6 | zbus has no public timeout helper (`runtime::timeout` is `pub(crate)`). Since 6.9.0 `zbus::block_on` is public and documented: the calling thread also runs zruntime's scheduler and I/O reactor for every connection built in it. | `zbus-6.9.0` `src/runtime/timeout.rs` l. 25; `src/utils.rs` l. 67-95 (5.19.0: `src/abstractions/timeout.rs` l. 36, `block_on` `#[doc(hidden)]`) |
| Z7 | A match rule's `sender` is checked on the client side only when it is a **unique** name ("We can't match against a well-known name"). The socket reader applies `MatchRule::matches` to every message before it reaches a stream. A message's sender field is set by the bus, so a unique-name sender cannot be forged by another client. | `zbus-5.19.0` `src/match_rule/mod.rs` l. 205-228; `src/connection/socket_reader.rs` l. 78-90; D-Bus specification, "Message Bus Specification" (sender set by the bus): not re-read for this text |
| Z8 | zbus 6 has no separate `zvariant` crate in `Cargo.lock`: the wire format is `zbus::wire`, re-exported at the crate root (`zbus::OwnedVariant`, `zbus::Variant`). `OwnedVariant` has `TryFrom<OwnedVariant> for u32`. (5.19.0 used `zvariant 5.15.1` and `OwnedValue`.) | `zbus-6.9.0` `src/lib.rs` l. 70-75; `src/wire/owned_variant.rs` l. 41-52, 70; `Cargo.lock` (no `zvariant` entry) |
| Z9 | A proxy's default `CacheProperties` is `Lazily`: the cache starts on the first property read **or** the first property stream (`receive_property_changed`, which calls `get_property_cache`; `PropertyStream::poll_next`); `cache_properties(CacheProperties::No)` disables it. | `zbus-5.19.0` `src/proxy/builder.rs` l. 11-20, 126-136; `src/proxy/mod.rs` l. 225, 689-703, 788, 967-971; 6.9.0 re-read only for the default: `src/proxy/builder.rs` l. 13-21 (`#[default] Lazily`) |

Not verified: whether a real `xdg-desktop-portal` sends `NotFound` or `UnknownMethod` in the cases of point 5 (no portal
in the image; the names come from the review of #948); whether it nests a second variant in the `ReadOne` reply; its
cold-start time; the dbus-broker reply to `StartServiceByName` for a name that is owned but has no service file.

#### Decision

1. **Unique-name subscription, every bus step but the open bounded** (#1005, review of PR #975, design point 1). The worker
   thread opens **one** session-bus connection (`Builder::session().method_timeout(call_bound)`), then, in this order, each
   through `Connection::call_method` (bounded, Z1) unless stated:
   1. `StartServiceByName("org.freedesktop.portal.Desktop", 0)` on `org.freedesktop.DBus`: activates a D-Bus-activated
      portal that is not running yet; a `MethodError` or `FDO` error reply (`ServiceUnknown` is `FDO(ServiceUnknown)` in zbus 6) is
      ignored unless it maps to `Timeout` (point 5, #1165), and step 2 decides (PR #1025): `dbus-daemon` 1.16.6 answers `ServiceUnknown` for a name that is owned but
      has no service file (probe: `dbus-send … StartServiceByName` while a client owns the name, dbus-daemon 1.16.6 →
      `ServiceUnknown`; full command and output in the [architect comment on
      #1041](https://github.com/EnO33/vigie/issues/1041#issuecomment-7985275225); adapter test
      `running_portal_without_service_file_is_read` pins that the value is read, not the reply; dbus-broker: not
      verified). Other errors (timeout, connection lost) map by point 5. With no owner, step 2 fails with
      `NameHasNoOwner` → `Unavailable`: the outcome is unchanged.
   1b. **Owner watch** (#1192): before step 2, a fourth subscription, `MessageStream::for_match_rule(rule, &connection, None)`,
      with `MatchRule` `Type::Signal`, sender `org.freedesktop.DBus`, path `/org/freedesktop/DBus`, interface
      `org.freedesktop.DBus`, member `NameOwnerChanged`, `arg0 = "org.freedesktop.portal.Desktop"`. Opened before step 2, so no
      owner change after step 2 can be missed; its `AddMatch` is bounded by `method_timeout` like the other steps.
      `zbus::fdo::DBusProxy::receive_name_owner_changed*` is **not** used: its destination `org.freedesktop.DBus` is
      treated as a well-known name by `SignalStream::new`, which takes the branch with the `.expect` (Z3, A4;
      `zbus-6.9.0` `src/proxy/mod.rs` l. 1170-1200). Forgery: `org.freedesktop.DBus` parses as a unique name
      (`zbus_utils-6.2.0` `src/names.rs` l. 37-45, 74-85), so `MatchRule::matches` compares the rule's sender with the
      header sender on the client side (`zbus-6.9.0` `src/match_rule/mod.rs` l. 243-251, applied in
      `src/connection/socket_reader.rs` l. 116). The header sender is set by the bus daemon (D-Bus specification; daemon source
      not re-read: not verified), so another client cannot fake a portal crash. The `MessageStream` implements
      `futures_core::Stream` (`src/message_stream.rs` l. 234): no new dependency.
   2. `GetNameOwner("org.freedesktop.portal.Desktop")`: the portal's unique name.
   3. Subscribe: a `Proxy` built with that **unique** name as destination, `/org/freedesktop/portal/desktop`,
      `org.freedesktop.portal.Settings` and `CacheProperties::No` (Z9; #1015: no effect today, since the adapter reads no
      property and opens no property stream; kept as an explicit choice so that a later property read or stream cannot
      start a background cache task), then `receive_signal_with_args("SettingChanged",
      &[(0, "org.freedesktop.appearance"), (1, "color-scheme")])` (Z2). Unique destination: Z3 unique branch (its only bus
      call, `AddMatch`, is bounded).
   4. `ReadOne` sent to the same unique name.

   The `ReadOne` result is delivered first, then the queued and later signals in arrival order: a change between subscribe
   and read is never lost; a stale value may show for an instant, but the last value delivered is the current one.
   Every step after the open is bounded; the zbus `.expect` of the well-known branch (Z3) is never reached, so no message
   from another client can make zbus panic (`panic = "abort"` in release would end the whole browser; VISION "0 `panic` in
   production"); only the portal's own connection can send a signal the stream accepts (Z7).
   **Cost, accepted**: the stream is tied to the owner found at step 2. A portal started after step 1 failed, or a portal
   that exits and restarts while Vigie runs, is **not** followed: the app keeps the last value delivered (or Light after a
   startup error) until Vigie restarts, with no new notice. A portal is normally running for the whole session or
   activated by step 1. The same cost covers a portal that exits **between step 2 and step 4** (#1015). If it exits while
   `ReadOne` is pending, the bus answers `NoReply`: `ReadOne` fails `Disconnected`, delivered, and the worker ends (#1191).
   If it exits after step 2 and before `ReadOne` is sent, the destination (its unique name) has no owner and the bus
   answers `NameHasNoOwner` (dbus 1.14.4 `bus/dispatch.c` l. 458-471; zbus 6.9.0 `src/fdo/error.rs` l. 26), which `map_error`
   gives as `Unavailable`: delivered, and the worker still waits until Vigie exits (cost kept, accepted; not verified in
   dbus-daemon 1.16.6). A portal that restarts later is still not followed (re-subscription rejected, #1187). Revisit if a user report shows it.
   **Owner watch** (#1192): once following, the worker polls the `SettingChanged` stream first, then the owner stream. A
   `NameOwnerChanged` whose body is `(String, String, String)` with `old_owner` equal to the owner found at step 2 means the
   portal lost the name: `Disconnected` is delivered and the worker ends (`portal_lost` in `lib.rs`). Any other
   `NameOwnerChanged` (another old owner, the portal appearing between the watch and step 2, a body of another type) is
   ignored. If the owner stream ends (connection lost) it is handled like the signal stream ending: `Unavailable`, the worker ends.
   **Rejected**: (a) the well-known `Proxy` subscription (the #949 and #963 design): it follows a later portal (Z3), but it
   keeps an unbounded `GetNameOwner` (Z1, Z3), and zbus does not check a well-known sender on the client side (Z7), so a
   `NameOwnerChanged` forged by a same-user client would pass the stream's filter and reach the zbus `.expect` (Z3). Not
   verified: whether `dbus-daemon` delivers such a unicast signal to the subscriber. The decision rests on the verified
   facts (the unbounded `GetNameOwner` and the unique-sender check), not on that delivery; (b) a single `MessageStream::for_match_rule` with the well-known name as sender:
   the sender is not checked on the client side (Z7), so any client can send the signal.
2. **Port** `vigie_app::ports::color_scheme` (in code since #1002):

   ```rust
   pub type SchemeSink =
       Box<dyn FnMut(Result<ColorScheme, ColorSchemeError>) -> ControlFlow<()> + Send>;

   pub trait ColorSchemeSource {
       /// Starts following. Returns the first result if it is known within the startup bound,
       /// `None` otherwise. Every result, the first included, is also given to `sink`, except a
       /// spawn failure, which is only returned; following stops when `sink` returns `Break`.
       fn follow(self: Box<Self>, sink: SchemeSink) -> Option<Result<ColorScheme, ColorSchemeError>>;
   }
   ```

   `ControlFlow` is `std::ops::ControlFlow`. `vigie-shell` already imports `tao::event_loop::ControlFlow`, so the shell
   writes the port's type as `std::ops::ControlFlow` (full path), no alias. The first result goes to both the startup wait
   and the sink, so a reply that misses the wait is never lost and there is no handoff race; the shell may apply the same
   scheme twice (idempotent `setAppearance`) and "report once" (point 6) removes the duplicate notice. A
   `FakeColorSchemeSource` sits beside the port. `ColorScheme` stays in `vigie_app::appearance` (§1); the error and the
   port live in `vigie_app::ports::color_scheme`; nothing goes to `vigie-domain`.
3. **Startup bound and late reply.** `STARTUP_BOUND = 50 ms` in the adapter: `follow` waits on an `mpsc` channel with
   `recv_timeout(STARTUP_BOUND)`. `None` means "no answer yet", not an error: the shell shows Light with no notice and the
   late value arrives through the sink as an ordinary event. The steps of point 1 (including the `AddMatch` of the owner watch, #1192) add round trips that were not
   measured (the 50 ms rests on #929's single-read timings), and a D-Bus-activated portal's cold start is not measured
   either: both end as **Light, then an event**. After `follow` returns `None` its `Receiver` is dropped; the worker
   matches the result of the startup-channel send explicitly (no `?`, no `let _ =`, which the workspace denies), still
   gives the value to the sink, and never ends because of that `SendError`.
4. **Call bound.** `CALL_BOUND = 10 s` through `method_timeout`; it bounds steps 1 to 4 of point 1 (Z1). A portal or bus
   that never answers one of them ends as `Timeout` (point 6), not as a blocked worker. 10 s leaves room for D-Bus
   activation; it is a bound, not a measurement. The adapter takes the bound as a constructor argument
   (`PortalColorScheme::new(call_bound)`) so tests can use a short one; the shell passes `CALL_BOUND`.
   **Opening the connection stays unbounded** (Z5): a bus that accepts the socket and stops answering during SASL or
   `Hello` blocks the worker before any value: with theme System the app stays on **Light, with no notice, for the life of
   the process** (an explicit Light or Dark ignores the scheme). First paint is not blocked (point 3). A slow bus still
   delivers later. Not bounded because the case is a broken local daemon reachable only by a process of the same user,
   which can already do worse, with no privacy or security effect, and bounding it needs one of: a new direct timer
   dependency (no new crate in the tree, but a new edge, Z6); a watchdog thread that shares the sink across threads; a
   helper thread that opens the connection while the worker waits with `mpsc::recv_timeout` (no new edge, no shared sink;
   a stuck helper would never be joined, as the worker already is not, point 7, so that is not a reason against it). None
   is worth it for this case. Revisit if a user report shows it.
5. **Errors.** `ColorSchemeError` in `vigie_app::ports::color_scheme` (in code since #1002), fixed sentences, no bus text:

   | Variant | Cause (explicit `match` arm in the adapter) |
   |---|---|
   | `Unavailable` | the session bus cannot be reached or the connection is lost; no portal (`NameHasNoOwner` at step 2; at step 1 a `MethodError` or `FDO` error is ignored unless it maps to `Timeout`, point 1); any other error (see below) |
   | `Disconnected` | the portal disconnected without replying (`FDO(NoReply)`, any step; a crash during `ReadOne` is the case that matters, #1178) |
   | `SettingNotFound` | `MethodError` named `org.freedesktop.portal.Error.NotFound` (portal without an appearance backend) |
   | `Unsupported` | `FDO(UnknownMethod)` or `FDO(UnknownInterface)` (zbus 6 turns every error name defined by `fdo::Error` into `Error::FDO`; portal without `Settings.ReadOne`; no fallback to the older `Read`) |
   | `Timeout` | `InputOutput` of kind `TimedOut` (Z1), or `FDO(TimedOut \| Timeout)` (bus activation timeout at step 1, B4), at any of steps 1 to 4 |
   | `UnknownValue` | in the `ReadOne` reply or in a `SettingChanged` signal: a value that is not a `u32`, a `u32` above `2`, or a body of the wrong D-Bus type (reply body not `v`, signal body not `(ssv)`) |

   One private `map_error(&zbus::Error) -> ColorSchemeError`. It matches `MethodError` by its error **name** (only `org.freedesktop.portal.Error.NotFound` is told apart), a string
   comparison, and `FDO` by its `fdo::Error` variant (Z4, A3); the inner `fdo::Error` match keeps a wildcard too. `zbus::Error` is `#[non_exhaustive]`, so the match needs one `_ => Unavailable` arm; the workspace denies
   `clippy::wildcard_enum_match_arm`, so that arm carries `#[expect(clippy::wildcard_enum_match_arm, reason = "zbus::Error
   is non_exhaustive; ...")]` (reason text as in `lib.rs` l. 218; whether the lint fires on a foreign non-exhaustive enum: not verified). Every
   other `zbus::Error` variant, including a lost connection, falls under `_ => Unavailable`. No `Other` variant carrying a source.
   **Values**: one private `scheme_from(OwnedVariant) -> Result<ColorScheme, ColorSchemeError>` for the reply and the signal:
   the reply body and the signal's value argument are deserialized to `zbus::OwnedVariant` (no direct `zvariant`
   dependency; zbus 6 has none), then `u32::try_from` (Z8): `0 | 2 → Light`, `1 → Dark`, anything else `UnknownValue`. Never deserialized
   directly to `u32`. **Wrong body type** (PO decision, #1005 point 5): a body that fails to deserialize (zbus 6.9.0 has no `Error::Variant`; which `Error` variant a failed deserialize gives: not verified) is mapped to `UnknownValue` by the `ReadOne` reply code (`lib.rs` l. 204) and the signal code (l. 120) themselves, before `map_error`, because the bus works
   and the notice must say what happened. Any other deserialize error, such as the `GetNameOwner` reply (l. 170-172), goes through `map_error` and gives `Unavailable`.
6. **After an error.** A `ReadOne` error (after step 3; except `Disconnected`, below) is delivered to the sink and the worker keeps its subscription:
   a later `SettingChanged` from the same portal is followed. An `UnknownValue` in a signal is delivered and following goes
   on. The worker **ends**, after delivering the error mapped by point 5, when: the connection cannot be opened; step 1, 2
   or 3 fails (no subscription exists yet: no portal at start is `Unavailable` and the worker ends, point 1 cost); the first `ReadOne` fails with `Disconnected` (#1191); the owner watch sees the portal lose its name (`Disconnected`, #1192; if the portal dies between step 2 and `ReadOne`, the first read may give a non-final `Unavailable` and the buffered owner change then `Disconnected`: two errors for one event, one `scheme_error` flag); or the
   signal stream or the owner stream ends (`None` from `poll_next`; connection closed: `Unavailable`). **Report once** (PO decision, #1015): the app keeps **one**
   flag, `scheme_error: bool`, and **one** notice, `AppearanceNotice::SystemSchemeUnavailable`, for every variant
   (`crates/vigie-app/src/appearance.rs`, `on_scheme`). An error sets the flag, a value clears it. The notice is a state, not an
   event (`AppearanceSession::notice()`): it shows while the flag is set **and** the theme is System **and** neither
   `ChoiceNotSaved` nor `StoredChoiceUnreadable` is shown. So it also appears when the user picks System while the flag is
   already set, and when a higher-priority notice clears. A second error, of the same variant or another, while the flag
   is set changes nothing. A later error after a working period is shown again. No notice per variant in this epic:
   the user's remedy is the same for every variant (pick a fixed theme), a single fixed notice leaks nothing, and new
   strings wait for the board's internationalisation decision. The variant may be logged, without path or bus text, as the
   appearance store errors are (#1010). This applies to every "reported once" in this ADR. **Spawn failure**: `thread::Builder::spawn` takes the
   closure by value, so on `Err` the sink is already dropped (std source not read, rust-src not installed: not verified);
   `follow` returns `Some(Err(Unavailable))` and does not give it to the sink; the shell shows the notice from the return
   value.
7. **Stopping.** The worker exits when the sink returns `Break` (the shell's sink returns it when
   `EventLoopProxy::send_event` fails: the loop is gone), when the first `ReadOne` fails with `Disconnected` (#1191), when the owner watch reports the portal's exit (#1192), or when a stream ends. Blocked waiting on the stream, it sees a closed
   sink only at the next signal; it is not joined at exit and holds the `AF_UNIX` socket and the worker thread itself. Since #1159 the worker's `zbus::block_on` runs zruntime's scheduler and reactor on that thread (Z6), and a helper thread starts only after `block_on` returns with a live connection (`zbus-6.9.0` `src/utils.rs` l. 74-78); the worker never returns while it follows, so there is no other thread. Closing the connection from
   another thread to wake it is not used (not verified that it ends a pending `SignalStream`).
8. **Crate.** New adapter crate **`vigie-adapter-portal`**, the only crate that names `zbus`; no D-Bus type in a public
   signature. Dependencies today (`crates/vigie-adapter-portal/Cargo.toml`): `vigie-app` and `zbus = { version = "=6.9.0", default-features = false, features
   = ["default-rt", "proxy"] }` in `[workspace.dependencies]` (root `Cargo.toml`; originally `=5.19.0` with `blocking-api`
   and `async-io`); `futures-core` (workspace dependency) for the `Stream` trait, added by #1166 (PR #1169, merge commit 87656e7; see the amendment). It does not depend on `vigie-adapter-keyring`; only the shell wires it.
   `cargo xtask arch` needs no change. Rejected: a module in `vigie-adapter-keyring` (two external systems in one crate);
   a module in `vigie-adapter-wry` (a second runtime next to GTK in the largest adapter).
9. **zbus 6, in the same PR as the keyring** (#1159). The original reason for zbus 5 was G7: no second `zbus` major beside
   `secret-service` 5 (#509). #1159 moved the keyring (`secret-service` 6.0.0, store 2.0.0) and this crate to zbus 6.9.0
   together, so one major remains. `Cargo.lock` has no `zvariant` nor `zbus_names` entry, only `zbus` 6.9.0, so the `deny.toml` ignores for RUSTSEC-2026-0370/0371/0372/0724 look stale; protected file; chore issue #1168 for the board (overlaps #1150, same `deny.toml` zbus 5 exceptions).
10. **Accepted limits** (PO condition, #963; narrowed by point 1).
    1. *Portal owner.* The process that owns `org.freedesktop.portal.Desktop` at step 2 can switch the theme between Light
       and Dark repeatedly, and can show and clear the single notice repeatedly with `UnknownValue` (a bad value or body,
       then a good one: "report once" resets on each value). Nothing bounds that flicker. `SettingNotFound`, `Unsupported`
       and `Timeout` come only from the single startup `ReadOne` (or steps 1 to 3), so the portal owner cannot cause them
       more than once per process (point 6). That bound applies to what the portal owner can cause, not to how often the
       notice is displayed: the notice derived from that state comes back in every case point 6 lists (the user picks
       System while the flag is set, or a higher-priority notice clears). `Unavailable` after startup is delivered once,
       then the worker ends. It cannot carry text to the UI (fixed sentences) and cannot change the stored appearance
       (the portal value is never written to `appearance.toml`); it reaches only `ColorScheme`.
    2. *Squatter.* What matters is who owns the name at step 2 (`GetNameOwner`). When no portal runs, any same-user client
       can own the name by then (whether or not a portal is activatable) and is then the owner of limit 1. It may also take
       the name from a running portal before step 2 if that portal requested it with `AllowReplacement` (the portal's
       flags: not verified). A takeover after step 2 does not redirect the stream: it stays on the old unique name (Z3, Z7). But the owner watch (point 1, #1192) sees `NameOwnerChanged(PORTAL, <step-2 owner>, <squatter>)`: the worker delivers `Disconnected` and ends at the takeover, while the old portal is still alive (test `name_takeover_is_disconnected_and_the_worker_ends`). The new owner can therefore end following and show the notice, nothing more. Accepted: the same user can already `kill` the process.
    3. *Other clients.* Any other client is ignored (Z7, point 1): it cannot change the theme, show a notice or reach the
       zbus `.expect` of the well-known branch.
    Any later change that lets a portal value do more (a string, a stored setting, an accent) must revisit this point first.
11. **Tests the adapter stories must have**, on a private `dbus-daemon --session` (`/usr/bin/dbus-daemon`, in the image)
    with a fake `org.freedesktop.portal.Desktop` served by `zbus`, no desktop, no Xvfb, never the real session bus:
    reply `1` then signal `2` → `Dark`, `Light`; a signal emitted between subscribe and read is delivered after the read
    value; reply delayed past 50 ms → `follow` returns `None` and the value reaches the sink; no reply with a 100 ms call
    bound → `Timeout`, following goes on; `NotFound` → `SettingNotFound`; `UnknownMethod` and `UnknownInterface` →
    `Unsupported`; reply `3` and a signal `3` → `UnknownValue` and following goes on; a non-`u32` reply, a non-`v` reply
    body and a non-`(ssv)` signal → `UnknownValue`, following goes on; a signal with the right path, interface, member and
    arguments sent by a **second client** (not the owner) → not delivered; no portal at start → `Unavailable` and the worker
    ends (sink dropped); the fake portal already running without a service file → `StartServiceByName` answers
    `ServiceUnknown` (not asserted by the test), which is ignored, and the value is read; no bus →
    `Unavailable` and the worker ends; the private bus killed while following → `Unavailable` and the worker ends; sink
    returns `Break`, one more signal → the worker ends (sink dropped); the portal process exits while `ReadOne` is pending → `Disconnected` and the worker ends (sink dropped; #1191); the portal's connection closes while the worker waits for signals → `Disconnected`, then the worker ends (#1192); a `NameOwnerChanged` sent by a second client (not the bus) with the portal as old owner → not delivered, a later `SettingChanged` still is (whether `dbus-daemon` routes that unicast: not verified; the test passes either way); an unrelated name changing owner → not delivered; `TimedOut` at a subscribe step → `Timeout` (unit test
    of `map_error` if no fake can delay `AddMatch`, which `dbus-daemon` answers). Every row of the point 5 table has at
    least one test. Plus the `strace` run (0 `AF_INET`/`AF_INET6`).

### 7. Card shrink: measured before the card ships rounded

The card ships rounded only if the research story shows, on the product's `gtk::Layout` (G4), that the
window grows **and shrinks** with the corners kept, that a hostile page (`z-index: 2147483647`,
fullscreen request) cannot paint the corners, margin or chrome with the card on, and that the shape
survives an interface view recovery (ADR-0012) and a tab switch. Otherwise the card ships
square with the margin (PO decision 5), and the board sees it in the weekly report.

**Amendment (2026-12-28, #1161): §6 on zbus 6.9.0, and the `Stream` path.** #1159 (`5117523`) moved the adapter from the
blocking API of zbus 5.19.0 to the async API of zbus 6.9.0; the text above is updated in place. Facts read on `main` 23ea7bf:

| # | Fact | Proof |
|---|---|---|
| A1 | The workspace pins `zbus = "=6.9.0"` with `default-rt` and `proxy`; the adapter drives one `zbus::block_on` on its worker thread. | root `Cargo.toml` `[workspace.dependencies]`; `crates/vigie-adapter-portal/src/lib.rs` l. 100-101 |
| A2 | The connection is `zbus::connection::Builder` (`session()`, `address()`, `method_timeout`, async `build`); a call waits for its reply under `method_timeout` and fails with `Error::InputOutput` of kind `TimedOut`. Subscription is `Proxy::receive_signal_with_args(..).await`, giving a `SignalStream`, read with `poll_next`. | `zbus-6.9.0` `src/connection/builder.rs` l. 139, 234, 735, 770; `src/connection/mod.rs` l. 682-688; `src/runtime/timeout.rs` l. 25-40; `src/proxy/mod.rs` l. 938-958 |
| A3 | zbus 6 reports an error reply whose name is defined by `fdo::Error` as `Error::FDO`, whoever sent it; other names stay `MethodError`. This replaces Z4's "never `FDO(UnknownMethod)`": `map_error` now matches `Error::FDO(UnknownMethod \| UnknownInterface)` as `Unsupported` and `TimedOut \| Timeout` as `Timeout` (`NoReply` as `Disconnected`, logged once: #1178 amendment, which supersedes #1165 here), besides the `MethodError` name match; step 1 ignores both, except those that map to `Timeout` (#1165). | `zbus-6.9.0` `src/error.rs` l. 70-87, 391, 414-419; `crates/vigie-adapter-portal/src/lib.rs` l. 153-157, 187-192, 218-240 |
| A4 | `SignalStream::new` still has a unique-name branch (one `MessageStream::for_match_rule`) and a well-known branch (`NameOwnerChanged` stream, `call_method_raw`, `.expect(..)` at l. 1226, 1234, 1240). The design (unique-name subscription, Z3) stands. | `zbus-6.9.0` `src/proxy/mod.rs` l. 1170-1290 |
| A5 | `zbus::export` is `#[doc(hidden)]`, "Macro support module, not part of the public API", and re-exports `futures_core`. `SignalStream` implements `futures_core::stream::Stream`. | `zbus-6.9.0` `src/lib.rs` l. 192-200; `src/proxy/mod.rs` l. 13, 1320 |
| A6 | `futures-core 0.3.34` is already in `Cargo.lock` (`MIT OR Apache-2.0`); `Stream` is not feature-gated. | `Cargo.lock`; `futures-core-0.3.34/src/lib.rs` l. 22-24, `src/stream.rs` l. 37 (architect's comment on #1161) |

**Decision (architect, #1161): the adapter depends on `futures-core` directly** (`futures-core = { version = "0.3.34",
default-features = false }`) and imports `futures_core::Stream`, not `zbus::export::futures_core::Stream`. Reasons: A5 (a
private module, free to change in any zbus minor; the exact pin hides this today and it returns at every bump); the trait
is the same; no new crate in the graph (A6); `futures-lite` and `futures-util` rejected (more than one trait, a new crate in
the normal graph). ADR-0001 layering is unchanged: `futures-core` stays inside the adapter and no `Stream` type is in its
public API. The code change is story #1166, merged in PR #1169 (commit 87656e7): `lib.rs` now has `use futures_core::Stream;`
(l. 9), and no `zbus::export` import remains in `crates/`.

**Amendment (2026-12-28, #1165): step 1 forwards bus activation timeouts; `NoReply` is `Unavailable`.** Facts read at the source
by the architect (dbus `main` 02ed952, dbus-broker `main` 2956b5d; not read on the dbus 1.16.6 tag, B4 is pinned by a test):

| # | Fact | Proof |
|---|---|---|
| B1 | dbus-daemon sends `org.freedesktop.DBus.Error.NoReply` in two cases: the recipient disconnected without replying, or the bus-side reply timeout expired. | `bus/connection.c` l. 1806-1836 |
| B2 | The bus-side reply timeout is off by default (`reply_timeout = -1`): on a default bus, `NoReply` means that the recipient disconnected. | `bus/config-parser.c` l. 551 |
| B3 | dbus-broker sends `NoReply` in one case only: "Remote peer disconnected". | `src/bus/driver.c` l. 2579 |
| B4 | dbus-daemon answers a `StartServiceByName` whose activation times out with `org.freedesktop.DBus.Error.TimedOut`; `service_start_timeout` defaults to 25 s and the bus config can change it. Pinned on the installed daemon by `bus_activation_timeout_is_reported_and_the_worker_ends` (`tests/errors.rs`). | `bus/activation.c` l. 1601-1605; `bus/config-parser.c` l. 507, 2126 |
| B6 | `CALL_BOUND` is 10 s. With the default 25 s activation timeout, the client bound fires first, as `InputOutput(TimedOut)`, which step 1 already forwards. `FDO(TimedOut)` reaches step 1 only when the bus config sets `service_start_timeout` below 10 s. | `crates/vigie-adapter-portal/src/lib.rs` l. 18, 139 |

Decision: `FDO(NoReply)` maps to `Unavailable` at every step (a portal crash; a bus-side reply timeout on a non-default config is an accepted misreport as `Unavailable` instead of `Timeout`). `Unavailable` is logged once, unless nothing has worked yet (at start, or after another `Unavailable`) (#1175). Consequences (superseded for `NoReply` by the #1178 amendment below, which maps it to `Disconnected`; the text is kept as the history of the decision): a `NoReply` at step 4 (the first reading, e.g. a crash during `ReadOne`) matches the starting state and writes no log line; after an `Ok`, `Unavailable` can only be the signal stream ending, which means the session bus connection was lost (the zbus 6.9.0 `SignalStream` does not track the portal's owner), and that is logged once. Telling a real portal crash from "no portal" needed a port or adapter change: done by `Disconnected` (#1178). Step 1 ignores a `MethodError` or `FDO` reply unless `map_error` gives `Timeout`, so `FDO(TimedOut | Timeout)` is delivered and the worker ends (point 6). `ServiceUnknown` for an owned name with no service file stays ignored.

**Amendment (2026-12-18, #930): measured, the card ships square with the margin.** Prototype `spike/927-card-layout`
(`14b2b08ba0fcc5e1495fab5a4029316c3371035b`), notes in `docs/knowledge/design-spike/c1-layout.md`, on Xvfb and WebKitGTK 2.54.3:

- The window grows and shrinks on the `Layout` and the page view follows: the "cannot shrink" doubt of ADR-0014 most likely came from the `Fixed` (not verified: the spike did not re-run the `Fixed` as a control).
- Rounded corners are **not** kept: after a window resize or a tab switch the measured corners show the page's pixels again, although the X11 shape read back
  with `XShapeGetRectangles` is correct (`shrink` scenario; the `tabs` scenario's shape output is not quoted). Cause not established; seven repaint variants failed.
- Held: a hostile page leaves the margin and chrome pixels unchanged; the corner held in the `hostile` run but is not deterministic at start (1 of 2 `tabs` runs read red) and is lost after a resize or tab switch; a chrome click reaches the chrome, the interface view recovery keeps
  the shape (without a resize), the `Layout` `draw` handler paints tint and gradient, startup and RSS are unchanged (272 vs 277 ms, 708,624 vs 711,848 KiB, about 692 vs 695 MiB).
- Mechanism the product story uses: the margin stays in `layout::layout` (§5, app layer); the spike inset the view in `ViewHost::place` only to measure, and the
  finding that matters is that the `Layout` does not block a shrink. The background is a `draw` handler on the `Layout`. **No shape**: `Card::Rounded` (superseded),
  `card_radius` (§2) was added in #953 and removed in #958 (closes #954);
  `WindowSurfaceError::ShapeUnavailable` (§5) was never built. There is no `Card` type:
  `Appearance.card: bool` selects the margin (§5); `WindowSurface` has `paint` only. If a later
  story wants rounded corners it must first find a mechanism that survives a resize and a tab
  switch, on this same test (`card-layout.sh`, scenarios `shrink` and `tabs`).
- Not verified: Wayland, a real X server without Shape (Xvfb cannot disable SHAPE), a compositor, a window manager.

## Amendment (2026-12-18, #947): follow-ups from the review of PR #946

Decisions of the architect on the points the review left open. Facts checked on `main` 5054a47:

| # | Fact | Proof |
|---|---|---|
| H1 | `chrome_document()` is a `LazyLock<String>` composed once; the asset opens with `<html lang="fr">`, no class. | `crates/vigie-adapter-wry/src/chrome.rs` l. 76-78; `assets/chrome.html` l. 2 |
| H2 | `Palette` has 9 colours: `sidebar_bg`, `surface`, `text`, `text_muted`, `danger`, `border`, `focus`, `user_turn`, `control`. | `crates/vigie-app/src/design.rs`, `struct Palette` |
| H3 | The derived test's `pair_failures` requires `NormalText` for every `color` declaration, whatever the theme. | `crates/vigie-adapter-wry/src/tokens_css.rs`, `pair_failures` |
| H4 | `Window::inner_size` returns `PhysicalSize<u32>`; `engine::bounds` wraps a `PageArea` as `PhysicalPosition`/`PhysicalSize`; `ViewHost::place` converts it to logical with the widget's scale factor. `Px` is documented as CSS pixels and `--sidebar-width` is `CHROME_WIDTH`, so the layout mixes units at a scale other than 1. | `tao-0.38.0/src/window.rs` l. 762; `engine.rs` `bounds`; `view_host.rs` l. 31-37; `design.rs` `Px`, `sidebar_width` |
| H5 | `TomlAppearanceStore` (merged with #938) names its temporary file `<name>.<pid>.<n>.tmp` with `create_new`, skips a leftover (16 attempts), and creates the parent directory with mode `0700` if it is missing. | `crates/vigie-adapter-config/src/appearance.rs`, `create_temp`, `write_atomic` |
| H6 | `chrome.html` has one `<select>` (`#ai-provider`) and no `placeholder=` attribute. | `grep` on the asset |
| H7 | `dpi 0.1.2` rounds when it converts a float to an integer pixel type, and `to_logical` on a value that is already logical is a cast. | `dpi-0.1.2/src/lib.rs` l. 98-99, 352-361 |

Not verified: how WebKitGTK 2.54 draws the `<select>` popup, scrollbars and `::selection` under
`color-scheme: dark`. No run was made here; #936 measures it with screenshots (point 4).

1. **First frame and recovery reload carry the resolved theme** (§3). `WryChrome` takes the resolved
   `(Theme, Accent)` when it is built and on each `reload`. It loads the composed document with
   `<html lang="fr">` replaced once by `<html lang="fr" class="theme-<theme> accent-<accent>">`. The
   names come from `Theme::name` and `Accent::name` (closed enums, `[a-z-]+`). Only an attribute
   changes, so the script bytes and the CSP hash do not move. The `LazyLock` keeps the class-free
   document; the replacement costs one copy of the document per load, at start and on recovery. The
   shell still sends `setAppearance` in the first batch; it is idempotent. With `System` and no OS
   answer within the startup bound, the first frame is Light, as §6 point 3 already
   accepts. Stories: #935 (adapter), #943 (passes the resolved appearance).
2. **Atomic write** (§4). Already settled in code by #938 (H5). The §4 "Write" bullet reads: the
   temporary file has a unique name per attempt (process id and a counter), is created exclusively
   with mode `0600`, and a leftover from a crash is skipped, never reused. The directory is created
   with mode `0700` if it is missing. A leftover is not deleted later: at most 4 KiB per crash during
   a save. Accepted.
3. **Malformed file** (§4). `load` returns `Malformed` (or `Unreadable`, `TooLarge`) once, at start.
   The shell turns it into the `StoredChoiceUnreadable` notice under the "report once" rule of §6
   point 6; nothing repeats it on later renders. Trade-off, accepted: the file is not
   rewritten on load, but the next save writes the four fields of the current `Appearance` and
   nothing else. Fields the old file still held (a valid field beside a bad one, or a key from a later
   version) are lost. Merging would need format-preserving editing for a file Vigie alone writes; not
   worth it for four fields.
4. **Parts the user agent draws** (§2).
   - **`color-scheme` per theme.** `Palette` gains `scheme: ColorScheme` (the §1 enum): `Light` for
     Light and Sage, `Dark` for Dark and High contrast. The adapter renders `color-scheme: light|dark`
     in the plain `:root` (light) and in each theme block (point 10). It is a generated keyword, not
     a literal in `chrome.html`. It asks the engine to draw scrollbars, the `<select>` popup and
     default form parts for the theme.
   - **Placeholders.** `chrome.html` gains `::placeholder { color: var(--text-muted) }` now, although
     no field has a placeholder yet (H6). A later placeholder is then covered, and the derived test
     checks `text-muted on control` (already declared).
   - **Caret.** No rule: `caret-color` defaults to `currentColor`, which is `--text` on `--control`,
     an existing pair.
   - **`::selection`, scrollbars, the `<select>` popup.** No author styling: no `::selection` rule,
     no `::-webkit-scrollbar`, no pair declared. They stay user-agent appearance (SC 1.4.11 exception,
     ADR-0015 F5). #936 links Xvfb screenshots of each theme with the `#ai-provider` popup open, a
     scrolled list and a selected text. If a theme shows an unreadable popup, scrollbar or selection,
     #936 opens a follow-up story instead of styling it in passing. Superseded for the `<select>` popup by the
     update (#989) below; scrollbars and selection are unchanged.
   - **Update (#989): the `<select>` popup is themed.** Measured on WebKitGTK 2.54.3 under Xvfb: `option`
     colours, `color-scheme` and a GTK `CssProvider` leave the popup white, but `appearance: base-select`
     (with `::picker(select)`) makes the engine draw it from CSS. `chrome.html` uses it for `#ai-provider`
     with declared pairs only: `text on control`, and `text on user-turn` for the hovered or checked option.
5. **`control` in Light** (§2). "Today's look does not change" means the Light + Blue colour values.
   The controls do change: #936 replaces the user-agent faces of buttons and selects with
   `--control`. #936's PR links before/after screenshots of Light + Blue.
6. **High contrast enforcement** (§2). `design.rs` gains `pub const fn text_requirement(theme) ->
   Requirement` (`EnhancedText` for `HighContrast`, `NormalText` otherwise). `contrast_pairs` uses it,
   and so does the derived test: `pair_failures` takes the requirement for `color` as an argument
   instead of the fixed `NormalText` (H3). The derived test runs for every theme × accent with
   `text_requirement(theme)`. Adversarial test: High contrast pairs declared as `NormalText` fail with
   `needs EnhancedText`. Story: #934.
7. **Script allow-list** (§3). It stays a literal list in the script, tied by a test. The script holds
   two `Array.of(...)` lists, `THEMES` and `ACCENTS` (`crates/vigie-adapter-wry/assets/chrome.html`, constants `THEMES`
   and `ACCENTS`). A Rust test in `chrome.rs` extracts them from the asset
   and asserts they equal the names of `Theme::ALL` and `Accent::ALL`, in order. Rejected: generating
   the list into the script, which mixes generated text into the hashed script for no added safety.
   Story: #935.
8. **`WindowSurface` signatures** (§5). Moot: decided on #951, `paint` only, no `WindowSurfaceError`.
9. **Header cross-references.** Done: "Amends" above, and "Amended" in ADR-0015.
10. **Class blocks** (§3). There are **4 theme blocks** `:root.theme-<theme> { … }`, each with
    `color-scheme` (point 4) and the 8 non-accent colours. There are **20 accent blocks**
    `:root.theme-<theme>.accent-<accent> { --accent: … }`. The accent keeps both classes because it
    has one colour per theme (§1). The plain `:root` keeps every colour of Light + Blue and
    `color-scheme: light`. H2 counts 9 colours per palette, `accent` (today `focus`) included, so the
    "10 declarations" of §3 should have read 9. #935's acceptance criterion "exactly 20 class blocks,
    each with every colour token once" becomes: 4 theme blocks with each non-accent colour token once,
    and 20 accent blocks with `--accent` only. Their values equal `tokens(theme, accent)`.
11. **Contrast test time** (§2). #934's PR reports the measured wall time of the derived test over
    the 20 combinations, in debug, as `cargo test` prints it. Above 1 s, the story asks the architect
    before going further. "Well under a second" stays an estimate until then.
12. **CSP wording.** "Unchanged" in §3 and in Consequences means the **directives**. The `script-src`
    hash changes with every script change. The test that asserts the full CSP string
    (`asset_csp_is_closed` in `chrome.rs`), hash included, is updated in the same PR.
13. **Logical pixels** (§5, from #954 point 2). `layout::layout`, `PageArea` and every `Px` are
    **logical (CSS) pixels**, the unit of the tokens and of the chrome CSS. Physical pixels exist only
    at the tao boundary. The shell converts `inner_size()` with `to_logical::<u32>(scale_factor())`
    (H7: rounded, no `as`), and `engine::bounds` builds `LogicalPosition`/`LogicalSize`.
    `ViewHost::place` is unchanged (H7). Story: #964; #943 is blocked by it, so the margin arrives in
    logical pixels. Rejected: passing the scale factor into `layout` (puts a float and its rounding in
    `vigie-app`), and converting only the margin (leaves `CHROME_WIDTH` and `--sidebar-width` apart).
    Not verified: a real display at scale 2 (Xvfb runs at scale 1).

## Consequences

- `vigie-app` gains `appearance.rs`, three ports (`AppearanceStore`, `WindowSurface`,
  `ColorSchemeSource`) with fakes, and per-theme tokens; `cargo xtask arch` unchanged.
- `vigie-adapter-config` gains a writer, its first; the read guards are shared, not copied.
- `vigie-adapter-wry` gains the class blocks, `setAppearance`, the token-faced controls, the
  appearance section of the chrome and the window surface on `ViewHost`.
- The CSP directives are unchanged; only the `script-src` hash moves (#947 point 12). No new crate is decided here; the
  OS-scheme research may add one, through an amendment with `cargo info` proof. (Decided in §6 point 8:
  `vigie-adapter-portal`, `zbus` already in the tree; now 6.9.0, see the §6 amendment of #1161.)
- Each PR that changes the look links Xvfb screenshots of each theme (ADR-0014 "Screenshots").

**Amendment (2026-12-28, #1178): `NoReply` is `Disconnected`.** Steps 2 and 3 talk to the bus daemon, so a `NoReply` that matters is a portal crash at step 4 (facts B1 to B3). `map_error` now maps `FDO(NoReply)` to the new `ColorSchemeError::Disconnected` instead of `Unavailable`; this supersedes the #1165 decision above for `NoReply`. "No portal" still fails at step 2 as `Unavailable` and stays quiet. The shell is unchanged: `Disconnected` differs from the starting `Unavailable`, so a crash during the first read is logged once. Step 1 still ignores `FDO(NoReply)` (it does not map to `Timeout`). Accepted limit: on a bus with a bus-side reply timeout, `NoReply` is reported as `Disconnected` instead of `Timeout` (since #1191 the worker also ends on a live portal in that case; the default `reply_timeout` is never, 1.14.4 `bus/config-parser.c` l. 549).

**Amendment (2026-12-29, #1191): the worker ends after `Disconnected`.** `Disconnected` (`NoReply`) means the portal's connection to the bus is gone, so the signal stream, tied to that unique name (point 1), can never deliver again. `follow_portal` delivers a first reading that is `Err(Disconnected)` with `deliver_last` and returns, instead of waiting on a dead stream until Vigie exits. Other `ReadOne` errors (`Timeout`, `SettingNotFound`, `Unsupported`, `UnknownValue`) come from a portal that is still connected: they are delivered and following goes on. Points 1 (cost, accepted), 6, 7 and 11 are updated above. Basis: fact B1 and the dbus-daemon 1.14.4 source read in #1187 (`bus/connection.c`: `bus_connection_drop_pending_replies`, `bus_pending_reply_send_no_reply`); the integration test `portal_exit_during_read_one_is_disconnected_and_the_worker_ends` (dbus-daemon 1.16.6, a fake portal process that exits on `ReadOne`) shows the caller gets `Disconnected`.
