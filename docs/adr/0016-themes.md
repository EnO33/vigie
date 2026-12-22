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
  Amended: §2, §3 and §4 by the #947 amendment (review of PR #946); §6 by the #963 amendment (review of PR #961).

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
  pair is `EnhancedText`. The pair `accent on sidebar-bg` (`NonText`) is the declared active-tab
  indicator pair. The §3 exception for user-agent button faces disappears with `control`.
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

### 6. Following the OS colour scheme: port now, mechanism by measurement

- Port `ColorSchemeSource` in `vigie-app`: `current() -> Result<ColorScheme, ColorSchemeError>`
  (superseded by the #949 amendment: `follow`, no `current`);
  changes reach the shell as an event on its existing loop. On any error the resolved scheme is
  `Light` and the error is reported once (epic acceptance criterion).
- The mechanism is chosen by the research story, against these criteria, in this order: no network
  (local D-Bus or X settings only, 0 `AF_INET`/`AF_INET6` under `strace`); does not block startup
  (bounded wait); sees a change while running; testable without a desktop (Xvfb, private bus);
  no second `zbus` major (G6, G7). Candidates: the XDG portal `org.freedesktop.appearance
  color-scheme` through `zbus` 5 already in the tree; the GTK `Settings` (G5); `ashpd` (G7, last).
  The research story records the choice as an amendment to this section.

**Amendment (story #929, research, 2026-12-17): mechanism chosen.** Measured in `docs/knowledge/design-system/color-scheme.md`.

- **Mechanism**: the XDG portal `org.freedesktop.portal.Settings`, `ReadOne("org.freedesktop.appearance", "color-scheme")`
  (`0` no preference, `1` dark, `2` light) for the first value, and the `SettingChanged` signal for changes, through `zbus 5.19.0`
  (`cargo info zbus`: MIT, MSRV 1.87; zbus 6 is not used because of G7, see the #949 amendment). Features `default-features = false`,
  `["blocking-api", "async-io"]`: the set the keyring already enables, so `cargo tree` gains no crate besides the adapter's own edge.
  `ashpd` (G7) is not needed. GTK `Settings` is the fallback to **not** use: under Xvfb it reports `Adwaita`, `prefer-dark = false`,
  never the OS preference, and its change notification was not verified.
- **Where**: one new adapter crate or module in an adapter (`area:adapter`), the only place that names `zbus`. No D-Bus type crosses the port.
  (Settled by the #949 amendment: crate `vigie-adapter-portal`.)
- **Types** (superseded by the #949 amendment): `vigie-app` / `vigie-domain` `ColorScheme { Light, Dark }` (portal `0` and `2` map to `Light`).
  `ColorSchemeError { Unavailable, Timeout, UnknownValue }`: `Unavailable` = no session bus (`Failed to connect`) or no portal
  (`ServiceUnknown`); `Timeout` = no answer within the bound; `UnknownValue` = a reply that is not a `u32` or is above `2`.
  On any error the scheme is `Light` and the error is reported once.
- **Startup bound** (the read-then-subscribe order and the two connections are superseded by the #949 amendment): the first read runs on a worker thread and the caller waits at most **50 ms** (`mpsc::recv_timeout`). Measured: failure
  in 0.7 ms with no bus, 2.3 ms with a bus and no portal, a read in about 10 ms with a portal. Following changes runs on a worker thread
  that sends an event to the shell loop.
- **Test harness**: `dbus-daemon` is in the factory image (`/usr/bin/dbus-daemon`); an integration test starts a private
  `dbus-daemon --session`, serves a fake `org.freedesktop.portal.Desktop` with `zbus`, and needs no desktop and no Xvfb.

**Amendment (2026-12-18, #949): adapter design, after the review of PR #948.** Supersedes the "Where", "Types" and
"Startup bound" bullets above where they differ. Facts read in `zbus-5.19.0` (registry source, 2026-12-18):

| # | Fact | Proof |
|---|---|---|
| Z1 | `blocking::connection::Builder::method_timeout(Duration)` bounds `Connection::call_method`, which wraps the reply in `timeout(..)`; on expiry it returns `zbus::Error::InputOutput` of kind `TimedOut`. **Bounded**: `Connection::call_method`, `Proxy::call_method` and `Proxy::call` (both call `conn.call_method`), and the `AddMatch` of a subscription (`add_match` calls `call_method`). **Not bounded** (`Connection::call_method_raw`): `Proxy::call_with_flags` and the `GetNameOwner` inside `receive_signal_with_args`. With no call to `method_timeout`, the bound is `None`. | `src/blocking/connection/builder.rs` l. 295-301; `src/connection/mod.rs` l. 81, 262-272 (`call_method`), 286 (`call_method_raw`); `src/proxy/mod.rs` l. 818-834 (`Proxy::call_method`), 842-851 (`Proxy::call`), 862-890 (`call_with_flags`, `call_method_raw` at l. 880), l. 1179 (`GetNameOwner`); `src/connection/mod.rs` l. 998-1006 (`AddMatch` via `call_method`); `src/message_stream.rs` l. 134 |
| Z2 | `blocking::Proxy::receive_signal_with_args` adds the match rule on the bus before it returns (`MessageStream::for_match_rule(..).await?` inside `block_on`); string-argument filters run on the bus side. | `src/blocking/proxy/mod.rs` l. 300-309; `src/proxy/mod.rs` l. 1133-1160 |
| Z3 | For a well-known destination with no owner yet (portal not started), the subscription still succeeds: the failed `GetNameOwner` is logged and the stream follows `NameOwnerChanged` for the name. | `src/proxy/mod.rs` l. 1160-1220 |
| Z4 | An error **reply message**, whatever its name, becomes `zbus::Error::MethodError(name, detail, message)` (`From<Message> for Error`). `zbus::Error::FDO(..)` is built only by `From<fdo::Error>`, i.e. from a typed proxy method that returns `fdo::Result`. So a plain `call_method` for `ReadOne` yields `MethodError("org.freedesktop.DBus.Error.UnknownMethod", ..)`, never `FDO(UnknownMethod)`. `zbus::Error` is `#[non_exhaustive]`. | `src/error.rs` l. 12-15 (`non_exhaustive`), 22, 40, 48, 253-259 (`From<fdo::Error>`), 269-287 (`From<Message>`); `src/connection/socket_reader.rs` l. 135 |

Not verified: whether a real `xdg-desktop-portal` sends `NotFound` or `UnknownMethod` in the cases below (no portal in the
image; the error names come from the review of #948, not from a run or from the portal specification); the real portal's cold-start time.

1. **One connection, one worker, subscribe before read** (review point 1). The worker thread opens **one** session-bus
   connection (`Builder::session()?.method_timeout(CALL_BOUND)`), subscribes to `SettingChanged` filtered on
   `(0, "org.freedesktop.appearance"), (1, "color-scheme")` (Z2), **then** calls `ReadOne` through `Connection::call_method` (bounded, Z1; the `Proxy` exists only for the subscription). The `ReadOne` result is delivered
   first, then the queued and later signals in arrival order. A change between subscribe and read is therefore never lost;
   a stale value may show for an instant, but the last value delivered is always the current one (the portal's messages
   reach one connection in order).
2. **Port** `vigie_app::ports::color_scheme` (replaces `current()`):

   ```rust
   pub trait ColorSchemeSource {
       /// Starts following. Returns the first result if it is known within the startup bound, `None` otherwise.
       /// Every result, the first included, is also given to `sink`, except a spawn failure, which is only returned
       /// (#963 amendment, point 2); following stops when `sink` returns `Break`.
       fn follow(
           self: Box<Self>,
           sink: Box<dyn FnMut(Result<ColorScheme, ColorSchemeError>) -> ControlFlow<()> + Send>,
       ) -> Option<Result<ColorScheme, ColorSchemeError>>;
   }
   ```

   `ControlFlow` is `std::ops::ControlFlow`: no new type. The first result goes to **both** the startup wait and the sink,
   so a reply that misses the wait is never lost and there is no handoff race; the shell applies the same scheme twice
   at worst (idempotent `setAppearance`), and "report once" removes the duplicate notice. A fake `FakeColorSchemeSource`
   sits beside the port, like the other fakes.
3. **Startup bound and late reply** (review points 2 and 3). `STARTUP_BOUND = 50 ms` in the adapter: `follow` waits on an
   `mpsc` channel with `recv_timeout(STARTUP_BOUND)`. `None` means "no answer yet", **not** an error: the shell shows Light with
   no notice, and the late value arrives through the sink as an ordinary event. Cold start of a D-Bus-activated portal is
   accepted as **Light, then an event** (not measured: no portal in the image; the 50 ms rests on read-only timings, and subscribe-first adds round trips, `AddMatch` twice and `GetNameOwner`, that were not measured either); subscribing first (Z3) means a portal started
   by our own `ReadOne` is followed without a second subscription.
4. **Call bound** (review point 5). `CALL_BOUND = 10 s` through `method_timeout`; which steps it bounds is Z1. `ReadOne` is
   bounded, so a portal that never answers ends as `Timeout`, not a blocked worker, and nothing leaks (no thread plus
   `recv_timeout`). `AddMatch` is bounded too: a slow bus can make the subscribe step fail with `Timeout`, which ends the
   worker (point 6). Only `GetNameOwner` is unbounded; a stuck one costs a worker thread and a late theme, never the first
   paint, because the startup wait does not depend on it (point 3). 10 s leaves room for D-Bus activation; it is a bound, not
   a measurement. The adapter takes the bound as a constructor argument so the test can use a short one; the shell passes
   `CALL_BOUND`.
5. **Errors** (review points 4 and 10). `ColorSchemeError` in `vigie_app::ports::color_scheme`, fixed sentences, no bus text:

   | Variant | Cause (explicit `match` arm in the adapter) |
   |---|---|
   | `Unavailable` | the session bus cannot be reached or the connection is lost; `MethodError` named `org.freedesktop.DBus.Error.ServiceUnknown` (no portal); any other error (see below) |
   | `SettingNotFound` | `MethodError` named `org.freedesktop.portal.Error.NotFound` (portal without an appearance backend) |
   | `Unsupported` | `MethodError` named `org.freedesktop.DBus.Error.UnknownMethod` or `...UnknownInterface` (portal without `Settings.ReadOne`; no fallback to the older `Read`) |
   | `Timeout` | `InputOutput` of kind `TimedOut` (Z1) |
   | `UnknownValue` | a value that is not a `u32`, or a `u32` above `2`, in the reply or in a signal |

   The adapter matches `MethodError` by its error **name** (Z4), a string comparison, not an enum arm. `zbus::Error` is
   `#[non_exhaustive]` (Z4), so a match on it outside zbus needs one `_ => Unavailable` arm for the variants of later zbus
   versions; the workspace denies `clippy::wildcard_enum_match_arm`, so that arm carries `#[expect(clippy::wildcard_enum_match_arm,
   reason = "zbus::Error is non_exhaustive")]` (whether the lint fires on a foreign non-exhaustive enum: not verified). The
   current variants that mean "bus unreachable or connection lost" are listed as their own arms before it. Every other
   error maps to `Unavailable`, the safe answer (Light, notice).

   There is no `Other` variant carrying a source. `Timeout` and `UnknownValue` were not exercised by the #929 prototype; the
   adapter story's tests must exercise every variant.
6. **After an error, following goes on** (review point 2). A read error is delivered to the sink and the worker keeps its
   subscription: a portal that appears later and emits `SettingChanged` is followed. An `UnknownValue` in a signal is delivered
   and following goes on. Only a connection that cannot be opened, a `receive_signal_with_args` that fails (before `ReadOne`), or a signal
   iterator that ends (connection closed), ends the worker, after delivering the error mapped by the table of point 5 (a subscribe
   `TimedOut` is `Timeout`; the iterator ending is `Unavailable`). A portal that appears after a
   startup error and changes nothing is **not** followed (`SignalStream` swallows `NameOwnerChanged` for the caller): the
   app stays on Light until the next `SettingChanged`. Accepted; no new `ReadOne` on owner change. "Report once" means a
   notice is shown only when the error differs from the last one shown, and the last-shown error is reset when a value arrives, so a
   later `Unavailable` after a working period is shown again. (Applies to every "reported once" above.) If the worker thread cannot be
   spawned (`thread::Builder::spawn` fails), `follow` returns `Some(Err(Unavailable))` and gives it to the sink.
7. **Stopping** (review point 6). The worker exits when the sink returns `Break` (the shell's sink returns it when
   `EventLoopProxy::send_event` fails: the loop is gone) or when the iterator ends. Blocked in the iterator, it sees a closed
   sink only at the next signal; it is not joined at exit and holds the `AF_UNIX` socket, the connection's executor thread (`internal_executor: true` and the `async-io` backend spawn an OS thread: `src/connection/builder.rs` l. 653, 785-791) and the worker itself. Closing the
   connection from another thread to wake it is not used (not verified that it ends a blocking `SignalIterator`).
8. **Type location** (review point 7). `ColorScheme` stays in `vigie_app::appearance` (§1, already there); the error and the
   port live in `vigie_app::ports::color_scheme`. Nothing goes to `vigie-domain`.
9. **Crate** (review point 8). New adapter crate **`vigie-adapter-portal`** (XDG desktop portal), the only crate that names
   `zbus`. Dependencies: `vigie-app`, `thiserror`, and `zbus = { version = "=5.19.0", default-features = false, features =
   ["blocking-api", "async-io"] }` in `[workspace.dependencies]`, pinned to the version the keyring already resolves. It does
   not depend on `vigie-adapter-keyring` (adapters do not depend on each other) and only the shell wires it. `cargo xtask arch`
   needs no change: `vigie-adapter-*` is an adapter, whose external dependencies are free and checked by `cargo deny`. Rejected:
   a module in `vigie-adapter-keyring` (mixes two external systems in one crate and makes the keyring's D-Bus failure modes and
   the theme's share code for no gain); a module in `vigie-adapter-wry` (puts a second runtime next to GTK in the largest
   adapter).
10. **zbus 5, not 6** (review point 9). The eligible newest is 6.6.0 per G6 (not re-verified here; `cargo info zbus` shows 6.7.0 as latest), but the reason to stay on 5 is G7: no second
    `zbus` major beside `secret-service` 5 (#509). When the keyring moves to zbus 6, this crate moves in the same PR. The
    `deny.toml` exceptions for zbus 5 (RUSTSEC-2026-0370/0371/0372, review by 2027-01-31) name only the keyring path in
    their reasons; this crate adds a second path to the same crates (protected file: board follow-up).
11. **Tests the adapter story must have**, on a private `dbus-daemon --session` with a fake portal served by `zbus`: reply `1`
    then `2` → `Dark`, `Light`; signal emitted between subscribe and read is delivered; reply delayed past 50 ms → `follow`
    returns `None` and the value reaches the sink; no reply with a 100 ms call bound → `Timeout`; `NotFound` →
    `SettingNotFound`; `UnknownMethod` → `Unsupported`; reply `3` and a signal `3` → `UnknownValue` and following goes on;
    no portal, then the portal starts and emits → `Unavailable` then the value; no bus → `Unavailable` and the worker ends;
    sink returns `Break`, one more signal → the worker ends (observed by the sink being dropped). Plus the `strace` run of #944.

**Amendment (2026-12-18, #963): follow-ups from the review of PR #961.** Supersedes points 2, 3, 4, 5, 6, 7 and 11 of the #949
amendment where they differ (point 2: the trait doc comment, spawn failure is not given to the sink; point 5: the
`UnknownValue` row follows point 4 below). Facts read in the registry source (2026-12-18):

| # | Fact | Proof |
|---|---|---|
| Z5 | `method_timeout` reaches the connection only after `connect()` returns; the SASL handshake and the `Hello` reply are read inside `connect()`. Opening the connection is therefore **not bounded** by `method_timeout`. | `zbus-5.19.0/src/connection/builder.rs` l. 595 (`connect`), 603 (`Connection::new(.., self.method_timeout)`); `src/connection/handshake/client.rs` l. 202-205 (`receive_hello_response`) |
| Z6 | zbus has no public timeout helper: `timeout` is `pub(crate)`; only `block_on` is public. Bounding the open step would need a timer as a direct dependency (`async-io`/`futures-lite` are already in `Cargo.lock` through zbus, so no new crate, but a new direct edge), or a watchdog thread. `block_on` is `#[doc(hidden)]`. | `src/abstractions/timeout.rs` l. 36; `src/utils.rs` l. 33, 39 |
| Z7 | A match rule's `sender` that is a well-known name is **ignored on the client side** ("We can't match against a well-known name"); only a unique-name sender is checked. The sender filter of `Proxy::receive_signal_with_args` works because it resolves the unique name first (`GetNameOwner`). | `src/match_rule/mod.rs` l. 205-228 |
| Z8 | `zvariant 5.15.1` (resolved in `Cargo.lock`) has `TryFrom<OwnedValue> for u32`. | `zvariant-5.15.1/src/owned_value.rs` l. 67, `ov_try_from!(u32)` (macro at l. 38-46) |

1. **Opening the connection stays unbounded; wording fixed** (review point 1). Unbounded steps: connect, SASL, `Hello` (Z5) and the
   `GetNameOwner` of the subscription (Z1). A bus that accepts the socket and then stops answering, or a stuck `GetNameOwner`,
   blocks the worker before `ReadOne`: the app stays on **Light, with no notice, for the life of the process** (with theme System; an explicit Light or Dark ignores the scheme). This covers a *stuck* bus; a slow bus still delivers later. This replaces
   "a late theme" in point 4 of the #949 amendment. First paint is not blocked (the 50 ms wait is bounded independently of the worker).
   Not bounded because: the case is a broken local daemon, reachable only by a process of the same user, which can already do
   worse; bounding needs a new direct timer dependency (no new crate in the tree, Z6), a watchdog that shares the sink across threads, or a
   helper thread that opens the connection while the worker waits with std `mpsc::recv_timeout` (the pattern of the 50 ms wait: no new
   edge, no shared sink, but a stuck helper thread leaks), for a case with no
   privacy or security effect. Revisit if a user report shows it.
2. **Spawn failure** (review point 2). `thread::Builder::spawn` takes the closure by value, so on `Err` the sink inside it is
   already dropped (std source not read: rust-src is not installed; not verified). `follow` returns `Some(Err(Unavailable))` and does **not** give it to the sink; the shell shows the notice
   from the return value. ("and gives it to the sink" in point 6 of the #949 amendment is withdrawn.)
3. **Late reply and the startup channel** (review point 3). After `follow` returns `None` its `Receiver` is dropped. The worker
   treats a failed send on the startup channel as normal: it matches the `Result` explicitly (no `?`, no `let _ =`, which the
   workspace denies), and still gives the value to the sink. A `SendError` there never ends the worker.
4. **Reply body** (review point 4). `ReadOne` returns a variant. The adapter deserializes the reply body, and the value argument of
   `SettingChanged`, to `zbus::zvariant::OwnedValue` (no direct `zvariant` dependency, #949 point 9), then converts with `u32::try_from` (Z8) and checks `<= 2`. A failed conversion or a
   value above `2` is `UnknownValue`, by the same function for the reply and the signal. A reply body whose signature is not `v`
   fails the `OwnedValue` deserialization itself (`SignatureMismatch`, wrapped as `zbus::Error::Variant`) and is `Unavailable`:
   it needs a portal that breaks the spec, and the outcome is still safe (Light and a notice). It never deserializes directly to `u32`
   (that error would be `zbus::Error::Variant`, caught by `_ => Unavailable`). Not verified: whether a real portal nests a second
   variant; the adapter tests of point 5 (non-`u32` reply, non-`v` reply body) pin the behaviour of the fake. A `SettingChanged` whose body is not
   `(ssv)` (the bus filter checks arg0 and arg1 as strings only) is `Unavailable`, and following goes on.
5. **Tests added to point 11** (review point 5): `UnknownInterface` → `Unsupported`; subscribe (`AddMatch`) `TimedOut` → `Timeout`,
   covered by a unit test of the error-mapping function only: `AddMatch` is answered by `dbus-daemon`, not by the fake portal, so
   an integration test probably cannot delay it, and the unit test does not show that the worker ends; the connection lost while
   following (fake portal's private bus killed) → `Unavailable` and the worker ends (sink dropped); a non-`u32` reply and a non-`v` reply body → `UnknownValue` and `Unavailable`; a
   `SettingChanged` with a body that is not `(ssv)` → `Unavailable`, following goes on. Every row of the point 5 table
   has at least one test.
6. **`ControlFlow` name** (review point 6). `vigie-shell` already imports `tao::event_loop::ControlFlow`. The shell writes the
   port's type as `std::ops::ControlFlow` (full path) in the sink; no alias. The port and the adapter have no clash and import it
   normally.
7. **Sender filter kept; spoofing limit written down** (review point 7). Rejected: a single `MessageStream::for_match_rule`
   without `GetNameOwner`. A well-known `sender` in that rule is not checked on the client side (Z7) and whether `dbus-daemon`
   enforces it was not verified. Removing `GetNameOwner` would not remove the unbounded step either (connect stays unbounded,
   point 1). The `Proxy` subscription stays, but it is not a proof against spoofing: it also matches `NameOwnerChanged` from the
   well-known `org.freedesktop.DBus`, which the client does not check (Z7), and `SignalStream::filter` adopts any `new_owner`
   (`zbus-5.19.0/src/proxy/mod.rs` l. 1163-1170, 1276-1284), so a forged unicast `NameOwnerChanged` could defeat the filter (not
   verified: `dbus-daemon` behaviour for a unicast signal with a forged member). Also, when no portal runs any same-user client
   can own `org.freedesktop.portal.Desktop` (Z3 follows the new owner). Spoofing is therefore accepted in every design.
   **Accepted limit** (PO condition, #963): a spoofed or hostile `SettingChanged` or `ReadOne` reply can switch the theme between
   Light and Dark, repeatedly, and show any fixed `ColorSchemeError` notice (`UnknownValue`, `SettingNotFound`, `Unsupported`,
   `Timeout`, `Unavailable`), repeatedly: "report once" resets when a value arrives, so a spoofer alternating a value and an
   error gets a notice each cycle, and nothing bounds the flicker. It cannot carry text
   to the UI (fixed sentences, no bus text) and cannot change the stored appearance (the portal value is never written to
   `appearance.toml`); through the values and notices it reaches only `ColorScheme`.
   **Second accepted limit** (forged `NameOwnerChanged`): during the subscribe step `receive_signal_with_args` calls
   `.expect("`NameOwnerChanged` signal has no args")` on the first signal that passes the filter (`zbus-5.19.0/src/proxy/mod.rs`
   l. 1202-1203). The sender `org.freedesktop.DBus` is not checked on the client side (Z7) and the filter checks only arg0 as a
   string, so a unicast signal from a same-user process with a body such as `("org.freedesktop.portal.Desktop")` can make zbus
   panic. The workspace sets `panic = "abort"` in release, so the whole browser would exit, not only the worker. Window: from the
   creation of the stream until the `GetNameOwner` reply. Accepted: the same user can already `kill` the process (same reasoning as
   point 1). Not mitigated: the `for_match_rule` path would skip this code but was rejected above, and `abort` rules out catching
   it at the thread boundary. Not verified: whether `dbus-daemon` delivers such a unicast signal. Any later change that lets a portal value do more (a string,
   a stored setting, an accent) must revisit this point first.

### 7. Card shrink: measured before the card ships rounded

The card ships rounded only if the research story shows, on the product's `gtk::Layout` (G4), that the
window grows **and shrinks** with the corners kept, that a hostile page (`z-index: 2147483647`,
fullscreen request) cannot paint the corners, margin or chrome with the card on, and that the shape
survives an interface view recovery (ADR-0012) and a tab switch. Otherwise the card ships
square with the margin (PO decision 5), and the board sees it in the weekly report.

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
   answer within the startup bound, the first frame is Light, as the #949 amendment point 3 already
   accepts. Stories: #935 (adapter), #943 (passes the resolved appearance).
2. **Atomic write** (§4). Already settled in code by #938 (H5). The §4 "Write" bullet reads: the
   temporary file has a unique name per attempt (process id and a counter), is created exclusively
   with mode `0600`, and a leftover from a crash is skipped, never reused. The directory is created
   with mode `0700` if it is missing. A leftover is not deleted later: at most 4 KiB per crash during
   a save. Accepted.
3. **Malformed file** (§4). `load` returns `Malformed` (or `Unreadable`, `TooLarge`) once, at start.
   The shell turns it into the `StoredChoiceUnreadable` notice under the "report once" rule of the
   #949 amendment point 6; nothing repeats it on later renders. Trade-off, accepted: the file is not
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
     #936 opens a follow-up story instead of styling it in passing.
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
   two array literals, `THEMES` and `ACCENTS`. A Rust test in `chrome.rs` extracts them from the asset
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
  OS-scheme research may add one, through an amendment with `cargo info` proof. (Decided by the #949 amendment:
  `vigie-adapter-portal`, `zbus` 5.19.0 already in the tree.)
- Each PR that changes the look links Xvfb screenshots of each theme (ADR-0014 "Screenshots").
