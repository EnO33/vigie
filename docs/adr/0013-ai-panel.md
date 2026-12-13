# ADR-0013 — AI panel: a column of the interface view, coalesced stream, in-memory state

- Status: proposed (accepted by the board on merge)
- Date: 2026-12-12
- Epic: #704. Absorbs #671. Prerequisites: ADR-0001 (hexagon), ADR-0006 (interface view and its
  protocol), ADR-0009 (keychain worker), ADR-0010 (AI worker thread, `SendId`), ADR-0011 (one
  `gtk::Layout`, focus), ADR-0012 (interface view recovery).

## Context

Epic #704 asks for an AI panel: pick a provider, send a message, read the answer as it streams,
stop it, start a new conversation, and get one actionable message per failure category. The PO
left six points to the architect: where the panel lives, how chunks reach it without freezing the
GTK main loop (and the design of `ShellEvent::Ai` that #671 waits for), what a running send does
when the panel closes, the keyboard shortcuts, ARIA live regions on WebKitGTK, and whether
`textContent` plus the CSP meets decision 2 (plain text). Order from VISION.md: privacy > hostile
web > secrets > robustness > performance > replaceability.

## Facts verified at the source (2026-12-12)

Crate sources read in `/usr/local/cargo/registry/src/index.crates.io-1949cf8c6b5b557f/`; versions
are the ones in `Cargo.lock` (tao 0.38.0, gtk 0.19.0, wry 0.58.2). No crate is added by this ADR.

| # | Fact | Proof |
|---|---|---|
| P1 | The interface view's CSP is `default-src 'none'; style-src 'unsafe-inline'; script-src 'sha256-…'`: no image, font, frame, media or `connect-src` load is allowed, and only the one hashed inline script runs. A test keeps the hash in step with the script. | `crates/vigie-adapter-wry/assets/chrome.html` l. 5; `crates/vigie-adapter-wry/src/chrome.rs` test `csp_hash_matches_script` |
| P2 | The interface view already hosts the history panel and the "AI keys" view as `<section>`s, written with `textContent` only; ADR-0012 already names the AI panel as a future part of that view. | `chrome.html` l. 54-70 and its `textContent` uses; ADR-0012 "Context" |
| P3 | The window is split by `vigie_app::layout::layout(width, height)` into a fixed 300 px interface column and the pages; the shell applies it on every resize through `WryChrome::set_area` and `PageEngine::set_page_area`. | `crates/vigie-app/src/layout.rs`; `crates/vigie-shell/src/main.rs` `fit`; `crates/vigie-adapter-wry/src/chrome.rs` `set_area` |
| P4 | tao 0.38.0 connects `key-press-event` on the GTK toplevel and returns `Propagation::Proceed` after emitting `WindowEvent::KeyboardInput`; it never consumes a key. The toplevel is reachable with `WindowExtUnix::gtk_window()`. | `tao-0.38.0/src/platform_impl/linux/event_loop.rs` l. 884-889; `tao-0.38.0/src/platform/unix.rs` l. 79, 92 |
| P5 | gtk 0.19.0 exposes `WidgetExt::connect_key_press_event(Fn(&Self, &gdk::EventKey) -> glib::Propagation)`. | `gtk-0.19.0/src/auto/widget.rs` l. 3099-3100 |
| P6 | Today a chunk `post` runs while it holds the send's `closed` lock, which `cancel()` and `Drop for AiWorker` also take; `SendError::Interrupted` is produced only by the shell's `EndGuard`, never by `send_to_model`. | `crates/vigie-shell/src/ai.rs` (`send`, `finish`, `EndGuard`); `crates/vigie-app/src/send_to_model.rs` |
| P7 | `send_to_model` loads the key before calling the provider and returns `SendError::KeyMissing` without any connection when it is absent. | `crates/vigie-app/src/send_to_model.rs` |
| P8 | The interface protocol bounds a message at `MAX_MESSAGE_LEN = 65 536` bytes. A conversation is bounded at `MAX_MESSAGES = 200`, `MAX_MESSAGE_BYTES = 262 144` and `MAX_CONVERSATION_BYTES = 1 048 576`. | `ui_protocol.rs`; `crates/vigie-app/src/ai/conversation.rs` |
| P9 | The factory image has no AT-SPI client (`python3 -c "import pyatspi"` → `ModuleNotFoundError`; no `accerciser`), so the live-region behaviour of WebKitGTK cannot be measured there today. | command run on 2026-12-12 |

**Not verified:** that GTK runs a handler connected on the toplevel's `key-press-event` before the
window's default handler forwards the key to the focused WebKit widget (GTK 3 declares the signal
`G_SIGNAL_RUN_LAST`; the GTK C source is not in the image). The shortcut story proves it with a
window-manager scenario (focus in a page, shortcut pressed, page receives no key). Also not
verified: how often Orca announces an `aria-live` region updated many times per second on WebKitGTK.

## Decision

### 1. The panel is a second column of the interface view

When the panel is open, the interface view widens from 300 px to `300 + AI_PANEL_WIDTH`
(`AI_PANEL_WIDTH = 380`) and the page area shrinks by the same amount; closing it gives the space
back to the pages (epic criterion). `layout(width, height, panel: PanelState)` gains a closed enum
`PanelState { Closed, Open }`. If the window is too narrow, the panel width is reduced so that the
pages keep at least 1 px, as today (`layout.rs` filters on a width above 0); a window of 300 px or
less is still `TooNarrow`. The panel also has a minimum width, `AI_PANEL_MIN_WIDTH = 200`: when
the window cannot give it, opening is refused (`Ctrl+Shift+A` does nothing, the focus stays where
it is) and an open panel is closed on resize, so the focus never sits in an invisible field.

The panel is a `<section id="ai">` in that second column, in the same document as the tabs, the
history panel and the "AI keys" view. The tab column does not move.

Reasons: one web view keeps one CSP (P1), one protocol and codec (ADR-0006), one recovery path
(ADR-0012) and one focus story (ADR-0011). The "open AI keys" link is a local call.

Rejected: a **second web view** (a new IPC channel, a second CSP, a second recovery path, and a
third view to route focus between: more surface for no user gain); a panel **over the page**
(it hides the page the user is reading, and stacking overlapping views in the `gtk::Layout` is
"not tested", ADR-0011). M3's compact mode can collapse the tab column later without touching
this decision.

### 2. Panel state lives in the app layer, in memory, held by the shell

New module `crates/vigie-app/src/ai_panel.rs`, std only:

- `AiPanel`: `selected: Option<ProviderKind>`, `turns: Vec<Turn>`, `phase: Phase { Idle, Sending }`,
  `keys: KeysView` (the existing view, so it carries the `KeychainState` and the per-provider
  `KeyState`, from the keys worker), `panel: PanelState` (the §1 enum, the one source of truth for
  open or closed).
- `Turn { role: Role, text: String, state: TurnState }`, `TurnState { Complete, Streaming,
  Stopped, Failed(AiNotice) }`. The assistant text is bounded by the use case
  (`MAX_MESSAGE_BYTES`).
- Inputs: `select`, `send(MessageText) -> Result<(ProviderKind, Conversation), SendRefusal>`,
  `append(&str)`, `end(AnswerEnd)`, `stop`, `new_conversation`, `set_keys(KeysView)`.
  `AnswerEnd { Finished(StreamEnd), Failed(SendError), Interrupted, SpawnFailed }` is a panel
  input: the "thread stopped" and "thread never started" outcomes live here and in the shell, no
  longer in `SendError` (#671 point 2).
- Spawn failure: the shell calls `AiWorker::send` after `AiPanel::send` has returned the
  conversation, and if it returns `AiWorkerError::Spawn` it feeds `end(AnswerEnd::SpawnFailed)` at
  once. The turn ends `Failed(AiNotice)`, the phase goes back to `Idle`, and the user can retry.
  No `End` is awaited for a thread that never ran.
- `SendRefusal { NoProvider, Busy, KeyMissing(ProviderKind), ConversationFull }`. A refusal
  starts no thread and opens no connection (decision 4 of the epic, P7 as a second line).
- Context rule: an exchange whose answer is blank (failed or stopped before any text, judged like
  `MessageText::from_answer`, which rejects `text.trim().is_empty()`, so `"\n\n"` is blank) stays
  on screen, marked, but is **left out** of the next conversation, so the context stays an
  alternation of user and assistant turns. A partial answer (stopped or failed mid-stream) is sent
  as context with its partial text.
- `AiNotice`: a closed enum, one variant per category the user must act on, built from
  `(ProviderKind, AnswerEnd | SendRefusal)`, so `Interrupted` and `SpawnFailed` each have a message. It never carries provider text. Ollama's
  `Unreachable` is its own variant ("start Ollama"). The English strings live in `chrome.html`,
  keyed by the wire name, like the key states.
- `AiPanelView`: the projection sent to the view (no key, no key material, only `KeyState`).

Nothing about the conversation is written to disk or logged: the shell logs only the end category
(as today, `end_line`). Closing Vigie drops the state.

### 3. Event path: a per-send mailbox, one outstanding notification (`ShellEvent::Ai`)

Each send owns a `Mutex<Mailbox { closed: bool, pending: String, notified: bool }>`:

- Worker thread, per chunk: lock; if `closed`, drop the chunk; else append to `pending`, and if
  `!notified` set it and remember to post; unlock; then post `ShellEvent::Ai(AiEvent::Ready(id))`.
  **No `post` ever runs under the lock** (#671 point 1).
- UI thread on `Ready(id)`: if `id` is the active send, `AiWorker::take(id)` locks, clears
  `notified`, takes `pending`, unlocks; the shell appends the text to the panel and runs one
  `vigie.aiAppend(…)`.
- End: the thread sets `closed` under the lock, then posts `End(id, AnswerEnd)` after unlocking.
  The UI drains what is left before applying the end. The shell posts the app type `AnswerEnd`
  itself, so there is one enum and no mapping (#671 point 2). Exactly one `End` is posted per id,
  cancel included (`cancel()` posts `End(Cancelled)` through `finish`, as today).

At most one `Ready` per send is in the event queue at any time, whatever the chunk rate: the UI
thread does one script call per drain, and a slow UI simply receives bigger drains. No timer, no
added latency at low rates. The view appends with `Text.appendData`, never by rewriting the whole
turn.

Stop and cancel (unchanged from ADR-0010 §5): the shell sets the `CancelToken`, marks the mailbox
`closed`, and ends the turn as `Stopped` at once on the UI thread; text still pending and not yet
shown is dropped (what the user saw is what stays). Later events of that id are ignored.

### 4. Lifetime of a send

- Closing the panel, switching tabs or navigating does **not** cancel: the send keeps running into
  the hidden panel, and reopening shows the answer. The panel is not tied to a tab, and closing it
  to glance at the page is common; cancelling would lose a paid answer.
- "New conversation" cancels first, then clears.
- Exit: `Drop for AiWorker` cancels; since no `post` runs under the lock, it cannot wait on the UI
  thread (#671 point 1).
- Interface view recovery (ADR-0012): the shell replays the full panel (`vigie.renderAi(view)`),
  as it does for tabs and keys.

### 5. Provider choice and keys

- `Settings::ai_default_provider() -> Result<Option<ProviderKind>, SettingsError>`, read from
  `[ai] default_provider = "<name>"` (names from `ProviderKind::name`). An unknown name is
  `SettingsError::InvalidProvider`; the panel then preselects nothing and shows the settings
  notice. Read when the panel first opens, never written (epic decision 3).
- Key states: when the panel opens, and after every action in the "AI keys" view, the shell asks
  the existing keys worker for `key_statuses` (ADR-0009 §5) and calls `set_keys`. This reads the
  keychain, never the network (epic decision 4). `KeyState::NotConfigured` also means "the vault
  could not be read" (`keys_view.rs`), so the pre-check refuses with `SendRefusal::KeyMissing` only
  when `KeychainState` is `Available` and the provider is `NotConfigured`; the panel then offers
  the "AI keys" view. In any other case (vault locked or unknown, or a stale snapshot) the send
  goes through and `send_to_model` decides: it returns `KeyMissing` or the keychain error without
  any connection (P7), which gives the "keychain locked" message and lets the user retry.

### 6. Keyboard

- `Ctrl+Shift+A` toggles the panel from anywhere, including when a page has the focus. The shell
  connects its own `key-press-event` handler on `gtk_window()` (P4, P5) and returns
  `Propagation::Stop` for that chord only; every other key proceeds. The chord is "not forwarded
  to the page", not hidden from tao: its handler is connected first and still emits
  `KeyboardInput` (P4), which the shell ignores. Opening focuses the message
  field; closing returns the focus to the page view.
- `Escape` in the panel stops a running answer; when idle it does nothing (it never closes the
  panel, to avoid losing a half-typed message). `Enter` sends, `Shift+Enter` inserts a line break.
- Rejected: `Ctrl+Shift+Space` and function keys (taken by input methods and some window
  managers); a single-letter or `Ctrl+<letter>` chord (clashes with pages and editing keys).
  `Ctrl+Shift+A` is a tab-search shortcut in some browsers, which Vigie does not have.

### 7. Plain text and defence in depth

Every model or user text is written with `textContent` or `Text.appendData` into an element styled
`white-space: pre-wrap`; never `innerHTML`, `insertAdjacentHTML` or `document.write`. The view
never creates an `<a>`, an `<img>` or an event handler from conversation data. The CSP (P1) stays
as is: even markup that slipped through could not load anything or run a script. A test greps the
script for the forbidden sinks.

### 8. Accessibility

The answer container has `aria-busy="true"` while it streams and is not itself a live region. A
separate `role="status"` line announces "Answer complete", "Answer stopped" or the failure notice
once per send. This bounds announcements by design, whatever WebKitGTK does with frequent updates.
Measuring it with AT-SPI needs a client in the factory image (P9): a board chore, then a
measurement story.

### 9. Size of a message

The message field and the decoder bound a prompt at `PROMPT_MAX_BYTES = 8 192` bytes, the same
order as the address bar. A textarea `maxlength` counts UTF-16 units, not bytes, so the script
checks the byte length with `TextEncoder`, as the history query and the key field do (the address
bar only sets `maxlength="8194"` in `chrome.html`), and shows a visible notice when the prompt is
too long. At that bound a prompt fully escaped as `\u00XX` stays under
`MAX_MESSAGE_LEN` (P8). Longer prompts need a protocol change and are out of scope (no page content in M2).

## Consequences

- `SendError::Interrupted` disappears from `vigie-app`; `--ai-send` and the AI worker use
  `AnswerEnd`.
- `layout` takes a `PanelState`; every caller passes one.
- `UiCommand::Ai(AiCommand)` joins the closed protocol: `Open`, `Close`, `Select(ProviderKind)`,
  `Send(MessageText)`, `Stop`, `NewConversation`.
- The epic's measurable criteria are covered by two measurement stories (privacy and secrets;
  performance and robustness). The input-latency threshold is set here: with a fake provider at
  500 chunks/s of 8 bytes for 10 s, the keystroke-to-echo latency in the panel field stays at a
  p95 ≤ 100 ms and a maximum ≤ 250 ms (measured like `ui_drive.py typing`).
