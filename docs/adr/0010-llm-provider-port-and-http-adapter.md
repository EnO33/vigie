# ADR-0010 — `LlmProvider` port, one blocking HTTP adapter (ureq + rustls), AI worker thread

- Status: proposed (accepted by the board on merge)
- Date: 2026-12-02
- Epic: #230. Prerequisites: ADR-0001 (hexagon), ADR-0002 (typed errors), ADR-0003 (BYOK),
  ADR-0008 (sensitive data never logged), ADR-0009 (keychain, worker thread).

## Context

Epic #230 asks for an `LlmProvider` port in `vigie-app` and four adapters (Anthropic, OpenAI,
Mistral, Ollama) with streaming, cancellation and typed errors. There is no UI in this epic. The PO
left these choices to the architect: the HTTP client and TLS stack, one crate per provider or per
protocol, OpenAI Chat Completions or Responses, how the stream reaches the shell without blocking
the UI thread, zeroising the key, and the wire facts. Order from VISION.md: privacy > hostile web
> secrets > robustness > performance > replaceability.

## Facts verified at the source (2026-12-02)

Crate sources read in `/usr/local/cargo/registry/src/index.crates.io-1949cf8c6b5b557f/`. Trees
come from a throwaway crate (`cargo tree -e normal --target x86_64-unknown-linux-gnu`) checked
with this repository's `deny.toml` (`cargo deny check licenses bans sources advisories`).
Publication dates come from the crates.io API `GET /api/v1/crates/<name>`.

| # | Fact | Proof |
|---|---|---|
| L1 (2026-12-02) | `ureq` 3.5.2 (2026-11-12, 20 days, `MIT OR Apache-2.0`, MSRV 1.85) is a **blocking** client with no async runtime. With `default-features = false, features = ["rustls-no-provider"]` + `rustls` 0.23.46 (`ring`, since replaced by `aws_lc_rs`, see the #627 amendment, `std`, `tls12`) + `rustls-native-certs` 0.8.5, the Linux tree has 27 crates, **no tokio**, and passes `cargo deny` with the current `deny.toml` (only warning: a `windows-sys` duplicate). | throwaway crate, `cargo tree`, `cargo deny` |
| L2 (2026-12-02) | `rustls`: top version on crates.io is `0.24.0-dev.3` (pre-release, not eligible). Latest stable: **0.23.46** (2026-10-14, `Apache-2.0 OR ISC OR MIT`, MSRV 1.71). `ring` 0.17.14 (2025-03-11, `Apache-2.0 AND ISC`). `rustls-native-certs` 0.8.5 (2026-10-13, `Apache-2.0 OR ISC OR MIT`). | crates.io API |
| L1b (2026-12-10) | Current TLS stack after #627: `rustls` 0.23.48 with `["aws_lc_rs", "std", "tls12"]`, `aws-lc-rs` 1.19.0, `aws-lc-sys` 0.47.0. `cargo tree -p vigie-adapter-llm -e normal --target x86_64-unknown-linux-gnu --prefix none \| sort -u` gives 83 entries (the adapter itself and its workspace dependencies included). | `cargo tree`, `Cargo.lock`, `rustls-0.23.48/Cargo.toml` |
| L3 | The ureq `rustls` feature pulls `webpki-roots` (`CDLA-Permissive-2.0`). The `platform-verifier` feature pulls `rustls-platform-verifier` 0.7.1, which depends on `webpki-root-certs` (`CDLA-Permissive-2.0`) for `wasm32`. `deny.toml` has no `targets` and does not allow that licence, so `cargo deny` **fails** with either feature. On Linux the platform verifier is itself `rustls-native-certs` + webpki. | `ureq-3.5.2` features (`cargo info`); `rustls-platform-verifier-0.7.1/Cargo.toml` l. 94-119; `cargo deny` output |
| L4 | ureq defaults: `proxy: Proxy::try_from_env()` (reads `HTTPS_PROXY`/`ALL_PROXY`…), `max_redirects: 10`, `http_status_as_error: true`, `https_only: false`, every timeout `None` except `await_100`. | `ureq-3.5.2/src/config.rs` l. 1065-1110 |
| L5 | ureq crypto provider: it uses the one set in `TlsConfig`, otherwise the process default, otherwise ring if the `_ring` feature is on, otherwise it **panics** ("No CryptoProvider for Rustls"). Root certificates: `RootCerts::Specific(Arc<Vec<Certificate>>)`, built with `Certificate::from_der`. Upstream has `.expect("all TLS versions")` when it builds the config. | `ureq-3.5.2/src/tls/rustls.rs` l. 137-195; `src/tls/mod.rs` l. 298-365; `src/tls/cert.rs` l. 46 |
| L6 | ureq has no way to interrupt a blocking read from another thread. `timeout_per_read` bounds each transport read (it restarts on every read); `timeout_recv_body` bounds the **whole** body. | `ureq-3.5.2/src/config.rs` l. 775-795, 914-927 |
| L7 | `reqwest` 0.13.5 (2026-09-08): `blocking` runs a tokio runtime on its own thread (`src/blocking/client.rs` l. 1424-1427); default TLS is `rustls` with `aws-lc-rs` and `rustls-platform-verifier` (L3). | `cargo info reqwest@0.13.5`, source |
| L8 | Anthropic Messages API: `POST https://api.anthropic.com/v1/messages`, headers `x-api-key` and `anthropic-version: 2026-10-21` (the value in the official examples on 2026-12-02). With `"stream": true`, the answer is named SSE events: `message_start`, `content_block_start`, `ping`, `content_block_delta` (`{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"…"}}`), `content_block_stop`, `message_delta`, `message_stop`. Errors can arrive in the stream: `event: error` / `{"type":"error","error":{"type":"overloaded_error","message":"Overloaded"}}`. | https://platform.claude.com/docs/en/build-with-claude/streaming |
| L9 | Anthropic HTTP errors: 400 `invalid_request_error` (also returned when an org/workspace spend limit is reached), 401 `authentication_error`, 402 `billing_error`, 403 `permission_error`, 404 `not_found_error`, 409, 413 `request_too_large`, 429 `rate_limit_error`, 500 `api_error`, 504 `timeout_error`, 529 `overloaded_error`. The body is JSON `{"type":"error","error":{"type","message"},"request_id"}`. | https://platform.claude.com/docs/en/api/errors |
| L10 | Anthropic models on 2026-12-02: `claude-fable-5-2`, `claude-opus-5-5`, `claude-sonnet-5-5`, `claude-haiku-5-5` ("fastest"); dateless IDs are pinned snapshots. | https://platform.claude.com/docs/en/about-claude/models/overview |
| L11 | OpenAI Chat Completions: `POST https://api.openai.com/v1/chat/completions`, `Authorization: Bearer …`. Streaming chunks: `data: {"object":"chat.completion.chunk","choices":[{"index":0,"delta":{"content":"…"},"finish_reason":null}]}`, then a chunk with `"finish_reason":"stop"`, then `data: [DONE]`. The page does **not** deprecate Chat Completions. It recommends Responses "to take advantage of the latest OpenAI platform features". | https://developers.openai.com/api/reference/resources/chat |
| L12 | Mistral: `POST /v1/chat/completions`, fields `model`, `messages` (`role`, `content`), `stream`. With `stream: true`, data-only SSE ending with `data: [DONE]`, chunks with `choices[].delta.content`. Auth header and host: not shown on the page read (**not verified**). | https://docs.mistral.ai/api/endpoint/chat |
| L13 | Ollama `POST /api/chat`: fields `model`, `messages`, `stream` (streams by default). It sends a series of JSON objects with `message.content` and `"done": false`, then a final object with `"done": true`. All examples use `http://localhost:11434`. The doc states neither the default port nor the error format (**not verified**). | https://github.com/ollama/ollama/blob/main/docs/api.md |

**Not verified on this date**, so left to story #233 "LLM wire facts" (first story of the epic): the
error statuses and bodies of OpenAI, Mistral and Ollama, and whether they echo part of the key;
how mid-stream errors look on OpenAI and Mistral; the Mistral host and auth header; Ollama's
default port in its source code; the default model of OpenAI, Mistral and Ollama. Decision §6
holds whatever those facts turn out to be.

## Decision

### 1. HTTP stack: `ureq` 3 (blocking) + `rustls` 0.23 (aws-lc-rs) + `rustls-native-certs`

Workspace dependencies: `ureq = { version = "3.5.2", default-features = false, features =
["rustls-no-provider"] }`, `rustls = { version = "0.23.48", default-features = false, features =
["aws_lc_rs", "std", "tls12"] }`, `rustls-native-certs = "0.8.5"`. **Recheck with `check-versions` on
the day of implementation.**

Reasons: no async runtime in the process (L1). The call already runs on a worker thread (§5), so
async would only add a runtime thread and a large tree (L7). The tree is pure Rust apart from
the C/assembly in `aws-lc-sys` (see the #627 amendment); there is no `openssl` (banned in `deny.toml`) and no licence outside `deny.toml` (L3; `aws-lc-sys` 0.47.0 adds `ISC`, `BSD-3-Clause`, `MIT` and `Apache-2.0` terms, `cargo deny` passes).
CA roots come from the system store, as WebKit does for pages, so a user with a corporate CA gets
the same trust for pages and AI.

Rejected: `reqwest` (L7: tokio, platform verifier → `deny.toml` change);
`ureq` with `rustls` or `platform-verifier` (L3: CDLA licence, protected `deny.toml`); bundled
roots (same licence, and a different trust from the pages).

### 2. One adapter crate, one module per wire protocol

New crate `crates/vigie-adapter-llm`, which depends on `vigie-app` only (and `vigie-domain` for
`OllamaEndpoint`). Modules:

- `http`: the **only** place that builds a ureq `Agent` (§3), maps HTTP status codes and
  transport failures to `LlmError`, and reads a body as bounded lines (§4);
- `anthropic`: Messages API, SSE (L8);
- `chat_completions`: OpenAI **and** Mistral. Same request and SSE shape (L11, L12); host, model
  and error-body details are per-provider constants;
- `ollama`: `/api/chat`, NDJSON (L13), loopback only (§7).

The crate exposes one type, `HttpLlm`, which implements `LlmProvider` and dispatches on the
request's `ProviderKind`. Reason: the rules that guard privacy and secrets (HTTPS only, verified
TLS, no proxy, no redirects, no raw error bodies) live in one module that one review can check.
Four crates would mean four copies or one more shared crate. Adding a provider stays "add a
module and a match arm", with no port change (rank 6).

OpenAI: **Chat Completions**, not Responses. It is documented and not deprecated (L11). It
shares its format with Mistral, so one parser serves both. The features Responses adds (tools,
state on the server) are out of scope. Revisit if OpenAI announces a deprecation.

### 3. HTTP policy (the `http` module)

- `https_only(true)` for Anthropic, OpenAI and Mistral. Only Ollama has a separate agent with
  `https_only(false)`, and its endpoint is a loopback `OllamaEndpoint` (§7).
- `proxy(None)`: ureq would otherwise read proxy variables from the environment (L4) and send the
  conversation to a host other than the provider. The epic puts proxy configuration out of scope.
- `max_redirects(0)`: never follow a redirect to another host. A 3xx is `Rejected`.
- `http_status_as_error(false)`: we map the status ourselves (§6) without reading ureq's error.
- TLS: crypto provider set explicitly (`rustls::crypto::aws_lc_rs::default_provider()`) through
  `TlsConfig::unversioned_rustls_crypto_provider`, so the panicking path of L5 is unreachable.
  Roots: `rustls_native_certs::load_native_certs()` → `RootCerts::Specific`. If no root loads,
  the result is `Unreachable`, and verification is never disabled.
- Timeouts: `timeout_connect(10 s)`, `timeout_recv_response(60 s)`, `timeout_per_read(60 s)`
  (idle stream). No `timeout_recv_body`: a long answer is legitimate.
- No pool: one agent per send, dropped at the end, so no connection outlives a send (decision 3:
  no warm-up connection).
- `user_agent`: a fixed `vigie/<version>`. No other header beyond what the protocol needs.

### 4. Bounded stream reading

One line reader over the body, shared by SSE and NDJSON: lines ≤ `MAX_LINE_BYTES = 256 KiB`,
the whole answer ≤ `MAX_ANSWER_BYTES = 8 MiB`, and invalid UTF-8 → `MalformedAnswer`, with no
panic, no indexing and no unbounded allocation. After **each** transport read the adapter checks
the `CancelToken`. If it is set, the adapter drops the response, which closes the connection
(no pool, §3), and returns `Ok(StreamEnd::Cancelled)`.

### 5. Threads: one AI worker thread per send, never the UI thread

The shell runs each send on a new thread `vigie-ai`. The thread builds its own `KeyringStore`,
because the `vigie-keys` worker (ADR-0009 §5) must not wait behind a stream. It runs the
`send_to_model` use case and posts each `AnswerChunk` and the end to the event loop through the
`EventLoopProxy` (`ShellEvent::Ai`). At most one send is active. A new send first cancels the
previous one.

Cancellation, given L6: the shell sets the `CancelToken` **and ends the stream on the caller's
side at once** (it posts `Cancelled` itself and ignores later events of that send, tagged with a
`SendId`). The worker closes the connection on its next read, at most `timeout_per_read`
later. This is how the epic's "< 200 ms on the caller's side" can hold even against a silent
server. The connection-close time is measured separately (story "measurements").

Rejected: the `vigie-keys` thread (a stream would block key commands); a long-lived AI thread
(blocked by a silent read, so a new send would wait up to 60 s); async (§1).

### 6. Port and errors (`vigie-app`, std only)

```rust
pub trait LlmProvider {
    /// Blocking. Calls `on_chunk` for each piece of text, in order. Never on the UI thread.
    fn stream(
        &self,
        request: &LlmRequest<'_>,
        cancel: &CancelToken,
        on_chunk: &mut dyn FnMut(AnswerChunk),
    ) -> Result<StreamEnd, LlmError>;
}

pub struct LlmRequest<'a> {
    pub provider: ProviderKind,
    pub model: &'a ModelName,
    pub key: Option<&'a ApiKey>,       // None only for Ollama
    pub conversation: &'a Conversation,
}

pub enum StreamEnd { Done, Cancelled }

pub enum LlmError {
    InvalidKey,        // 401, 403
    QuotaOrRateLimit,  // 429, 402, and provider-specific quota answers (wire facts story)
    Unreachable,       // DNS, connect, TLS, no root certificate, timeout before the response headers (amendment #311), Ollama not running
    ModelUnknown,      // 404 on the model, provider-specific "model not found"
    Rejected,          // other 4xx, 3xx (request refused as sent)
    ProviderFailure,   // 5xx, 529, error event inside the stream
    Interrupted,       // connection lost or idle timeout after the stream started
    MalformedAnswer,   // bad JSON, non-UTF-8, over the bounds of §4, missing terminator
}
```

**Unit variants only.** A provider error body is read only to pick a variant (bounded to
`MAX_ERROR_BODY = 16 KiB`, then dropped), and is never formatted, logged or kept (PO decision 5,
rank 3). No variant carries a status code either: the category is enough for the panel, and a
`tracing` event may record the status as a number.

Types, all in `vigie-app::ai` (std only, `vigie-app` allowlist unchanged):

- `Role { User, Assistant }`, `Message { role, text: MessageText }`.
- `MessageText`: non-empty after trimming, ≤ `MAX_MESSAGE_BYTES = 256 KiB`.
- `Conversation`: 1 to `MAX_MESSAGES = 200` messages, the **last one from the user**, total ≤
  `MAX_CONVERSATION_BYTES = 1 MiB`. `ConversationError { Empty, TooManyMessages, TooLarge,
  LastNotFromUser }`, `MessageTextError { Empty, TooLong }`.
- `ModelName`: 1 to 128 bytes of `[A-Za-z0-9._:/-]`. `ModelNameError { Empty, TooLong,
  InvalidCharacter, CloudModel }`. `ModelName::default_for(ProviderKind)` holds the defaults.
  `ModelName::parse_for(provider, raw)` rejects Ollama cloud models (PO decision on #236), mirroring
  Ollama's own rule: tag after the last `:`, case-insensitive, equal to `cloud` or ending in
  `-cloud` (tag without `/`).
- `AnswerChunk`: model text as **plain data**. A newtype over `String`, with no `Display` and no
  method that renders markup. The panel (roadmap item 8) is responsible for rendering it as text.
- `CancelToken`: `Arc<AtomicBool>` newtype, `cancel()`, `is_cancelled()`.
- `MessageText`, `Conversation` and `AnswerChunk` have a `Debug` that prints only lengths: a
  conversation is personal data, so it stays out of logs (rank 1).

Use case `send_to_model(provider, conversation, settings, store, llm, cancel, on_chunk) ->
Result<StreamEnd, SendError>` with `SendError { KeyMissing, Keychain(SecretStoreError),
Settings(SettingsError), Provider(LlmError) }`. Order: model and endpoint settings, then the key
(only if `requires_api_key`), then `stream`. No key and no valid settings means no call to the
port, so no connection. The key is loaded on each send and not cached (PO decision 6). It is
dropped when the use case returns.

### 7. Settings and the Ollama endpoint

`config.toml` gains per-provider tables, which are optional (absent means the default):

```toml
[ai.anthropic]
model = "claude-haiku-5-5"
[ai.openai]
model = "…"
[ai.mistral]
model = "…"
[ai.ollama]
model = "…"
endpoint = "http://127.0.0.1:11434"
```

`Settings` gains `ai_model(ProviderKind) -> Result<Option<ModelName>, SettingsError>` and
`ollama_endpoint() -> Result<Option<OllamaEndpoint>, SettingsError>`. `SettingsError` gains
`InvalidModel(ModelNameError)` and `InvalidOllamaEndpoint(OllamaEndpointError)`. An invalid value
is an error, never replaced by the default (PO decision 4).

`OllamaEndpoint` (in `vigie-domain`, which already has `url`) accepts only `http://` with a
host that is `127.0.0.0/8`, `[::1]` or `localhost`. `localhost` is turned into `127.0.0.1` when
parsed, so `/etc/hosts` cannot send it elsewhere. A port is allowed. Path empty or `/`; no user
info, query or fragment. `OllamaEndpointError { NotUrl, NotHttp, NotLoopback, HasCredentials,
HasPathOrQuery }`. Default: `http://127.0.0.1:11434`, pending confirmation of the port by the
wire facts story (L13).

Default models (`ModelName::default_for`): Anthropic `claude-haiku-5-5` (L10: the fastest and
cheapest current model; the user pays per use, BYOK). OpenAI, Mistral and Ollama: set by the wire
facts story from the provider docs of that day. Not verified here.

### 8. Zeroising: still not adopted

Same reason as ADR-0009 §7, and stronger here: on top of the keychain copies, the key is copied
into a ureq header value and into rustls plaintext buffers, which we do not control. Zeroing only
`ApiKey` would suggest a guarantee that does not hold. The guarantee stays **lifetime**: an
`ApiKey` exists only for the duration of one send, on the `vigie-ai` thread. `zeroize` is not
added.

### 9. Tests without a network and the opt-in live test

- Each protocol module is tested against a local fake server: a `std::net::TcpListener` on
  `127.0.0.1:0` in the crate's tests that replays fixtures recorded from the wire facts story and
  checks the request (method, path, headers, body, model). No new crate is needed. A
  `#[cfg(test)]` constructor points `HttpLlm` to `http://127.0.0.1:<port>`. The production
  constructor takes no URL for remote providers (custom base URLs are out of scope).
- The HTTPS policy is tested on the production agent configuration (`Config::https_only()`,
  `proxy()`, `max_redirects()`): that is the code which ships.
- Live tests: `crates/vigie-adapter-llm/tests/live.rs`, one test per remote provider, run only
  if `VIGIE_LIVE_<PROVIDER>_KEY` is set; otherwise they return early and pass (skipped). Run by
  the board only, never in CI.

## Consequences

- New crate `vigie-adapter-llm`. New workspace dependencies `ureq`, `rustls`,
  `rustls-native-certs` (versions to recheck on implementation day). `vigie-domain` and
  `vigie-app` allowlists unchanged; `deny.toml` unchanged.
- `Settings` port gains two methods and two error variants; `FakeSettings` and `TomlSettings` follow.
- One more thread per active send (`vigie-ai`), and at most one active send.
- Residual risks: upstream `expect` in ureq's rustls config (L5, would abort under
  `panic = "abort"`; it only fails if aws-lc-rs lacks a TLS version, which does not happen with the
  features chosen); unzeroised copies of the key (§8); a cancelled send against a silent server
  holds a socket for up to `timeout_per_read`; system roots mean a CA installed by the user or an
  administrator is trusted for AI calls, as it is for pages.

## Amendment (#246)

Decisions from the review of PR #245, settled by the architect on 2026-12-02.

1. **Answer size.** `MAX_ANSWER_BYTES` (§4, 8 MiB) bounds the raw body, framing included, and
   stays in the adapter. The text of an answer is bounded by `MAX_MESSAGE_BYTES` (256 KiB), so a
   completed answer can always become a `Message`. `send_to_model` (#237) counts the bytes of the
   chunks it forwards. The first chunk that would exceed the bound is not forwarded: the use case
   calls `cancel.cancel()` and returns `SendError::AnswerTooLong`, whatever the stream returns.
   Silent truncation and a larger message bound are rejected.
2. **`MessageText` (§6).** `MessageText::from_answer(String)` keeps assistant text byte for byte
   (no trim). `Empty` if blank, `TooLong { max }` above `MAX_MESSAGE_BYTES`. `parse` stays for user
   input and still trims.
3. **`Conversation` (§6).** Roles must be `User, Assistant, User, …`
   (`ConversationError::NotAlternating`). Check order: `Empty`, `TooManyMessages`, `TooLarge`,
   `NotAlternating`, `LastNotFromUser`. Provider rules for a leading assistant message are not
   verified, so the type enforces the strict form for every provider.
   **Panel recording rule:** after a send, record `Message { Assistant, from_answer(text) }` only
   if the end is `Done` or `Cancelled` and `from_answer` succeeds. Otherwise (error, empty answer,
   `AnswerTooLong`), remove the trailing user message from the history and put its text back in
   the input field.
4. **No `Send` bound on `LlmProvider`.** `send_to_model` is generic (`L: LlmProvider + ?Sized`),
   so `Send` is checked on the concrete type where the `vigie-ai` thread is spawned. For a stored
   `dyn`, write `Box<dyn LlmProvider + Send>` at that point.

## Amendment (#311)

Decisions from the review of PR #310, settled by the architect on 2026-12-03. Facts read in
`ureq-3.5.2/src/config.rs` (l. 796-930, 1010-1100), `src/lib.rs` (l. 90-105) and
`src/unversioned/resolver.rs` (l. 110-155). ureq 3.5.2 is still the latest stable release on
2026-12-03 (crates.io API, `max_stable_version`).

| # | Fact | Proof |
|---|---|---|
| L14 | `timeout_per_write` bounds each transport write, restarted on every write. It covers headers, body and TLS handshake writes. `timeout_send_request` is a **total** budget for the request headers, `timeout_send_body` a total budget for the body. All default to `None`. | `config.rs` l. 796-905, 1080-1085 |
| L15 | `timeout_connect` starts **after** local name resolution. `timeout_resolve` bounds the lookup: when it is set, ureq runs `to_socket_addrs` on a spawned thread and gives up on `recv_timeout`; when it is `None`, the lookup runs on the calling thread with no bound from ureq. | `config.rs` l. 816-850; `resolver.rs` l. 113-153 |
| L16 | `timeout_recv_response` covers the wait for the first response byte **and** the headers. It stops applying once the headers are received. | `config.rs` l. 895-910 |

1. **Write side and resolution (§3).** The builder also sets `timeout_resolve(10 s)`,
   `timeout_send_request(10 s)`, `timeout_send_body(60 s)` and `timeout_per_write(60 s)`. With
   these, every phase before the response headers has a total bound: resolve 10 s, connect 10 s,
   headers 10 s, body 60 s, response headers 60 s. A server that accepts the connection and stops
   reading can hold the `vigie-ai` worker for at most these budgets, never forever. 60 s for a
   body of at most `MAX_CONVERSATION_BYTES` (1 MiB, plus JSON framing) needs an upload rate of
   about 20 KB/s. `timeout_recv_body`, `timeout_per_call` and `timeout_global` stay unset: a long
   answer is legitimate, and the idle stream is bounded by `timeout_per_read`. The constants live
   in `http.rs` next to the existing ones, and the policy test checks every timeout getter
   (`timeout_per_read()`, `timeout_per_write()`, and the `Timeouts` fields `resolve`, `connect`,
   `send_request`, `send_body`, `recv_response`), plus `max_idle_connections_per_host()`.
   Residual risk: a lookup that never returns leaves its ureq thread behind (L15); the worker
   still returns `Unreachable`.
2. **"Before the first byte" means before the response headers (§6).** The phase is decided by
   which call failed, and nothing else:
   - an error from `call()`/`send()` (resolve, connect, TLS, send, waiting for the headers) is
     `Unreachable`;
   - once `call()` has returned a response, the provider was reached: any body read error or
     timeout is `Interrupted`, even before the first body byte. Example: Ollama sends 200 headers,
     then loads a model for more than `timeout_per_read`. Saying "unreachable" there would
     wrongly suggest the server is not running.

   Owner: `http::map_transport` keeps the request-side half and loses its `started` parameter
   (the error is still dropped unread); `LineReader::next_line` keeps the body-side half. The
   `LlmError::Unreachable` comment in §6 reads "timeout before the response headers".
3. **Cancel wins over a read error (§4).** `LineReader::next_line` checks the `CancelToken`
   after each read **before** looking at the read result: a cancelled send returns
   `Ok(Line::Cancelled)`, even when the read failed.
4. **Empty roots are tested.** `remote_agent()` only loads the native certificates and hands them
   to a private helper that converts them and returns `Unreachable` on an empty list. Unit tests
   call the helper with an empty list and with one certificate.
5. **Test server.** `fake_server` gets `Script::chunked(status, chunks, mode)` and drops
   `Script::new(..).chunks(..)`. A chunk with an empty payload is never written as `0\r\n\r\n`
   (it would end the body): the constructor skips it, or the writer does.
6. **Round-1 reminders.**
   - **CRLF:** `LineReader` removes one `\r` right before the `\n` that ends a line (SSE allows
     CRLF). A lone `\r` as a line end is not supported: no provider of L8-L13 is known to send
     it (**not verified**), and it stays part of the line.
   - **Roots in a `OnceLock`: rejected.** Roots are loaded on each send, like the agent itself
     (§3, no state outlives a send). The cost is measured in the measurements story; caching
     can be reconsidered with a number.
   - **`pub mod` → private:** done by the story that adds `HttpLlm` (the first of #239, #240,
     #241 to land), not by #311, because the modules have no other user before that.
   - **Policy test coverage:** see point 1.

## Amendment (#343)

Decision on the remote-model leak, settled by the architect on 2026-12-04. Facts read in the
Ollama source at tag `v0.40.19` (the latest stable release published at least 7 days ago; GitHub
releases API, 2026-12-04). In `v0.40.21`, the latest release, `modelref.go` is identical and the L18 guard is still there (`routes.go` l. 3146).

| # | Fact | Proof |
|---|---|---|
| L17 | A model name may end with an explicit source suffix. The text after the last `:` is compared case-insensitively: `local` gives `ModelSourceLocal`, `cloud` (or a `-cloud` tag) gives `ModelSourceCloud`, anything else `ModelSourceUnspecified`. Two suffixes (`x:cloud:local`, `x:20b-cloud:local`, `x:local:local`) are a parse error (`use either :local or :cloud, not both`), answered 400. | `internal/modelref/modelref.go` l. 28-47, 99-118 |
| L18 | In `ChatHandler`, a name with `ModelSourceLocal` whose config has `RemoteHost` and `RemoteModel` is answered **404 `model '…' not found`** before the remote branch. The cloud proxy runs only for `ModelSourceCloud`. So with `:local`, the conversation is never forwarded: the check and the forwarding read the same loaded config in the same request (no time-of-check gap). | `server/routes.go` l. 3074-3089 (parse, cloud proxy), l. 3098 (config loaded once), l. 3118-3121 (404), l. 3137-3160 (remote branch) |
| L19 | `/api/show` also reports `remote_host`/`remote_model`, but checking it before `/api/chat` leaves a gap: the model can be re-created between the two calls. Not used. | `api/types.go` l. 939-940; `server/routes.go` l. 1977-1979 |
| L20 | The `ModelSourceLocal` guard of L18 first appears in `v0.18.0` (absent from `v0.17.7`). What an older daemon does with `x:local` (probably a 404 for an unknown tag `local`) is **not verified**. | `server/routes.go` at both tags |

1. **The Ollama adapter always asks for a local source.** `ollama::body` sends
   `"<model>:local"` in the `model` field. If the tag after the last `:` already equals `local`
   (ASCII case-insensitive), the name is sent unchanged, so Ollama never sees two suffixes. The
   suffix exists only on the wire: `ModelName` and `config.toml` keep what the user wrote.
2. **No extra call.** No `/api/show` before the send (L19). A remote-configured model gets 404,
   which `map_status` already maps to `LlmError::ModelUnknown`: the send is refused before any
   user content leaves the machine, as the PO asked (principle 1 over principle 5).
3. **The `:cloud` check stays** (`ModelName::parse_for`): it gives a clear error in the settings,
   before any request.
4. **Minimum Ollama version: `v0.18.0`** (L20). The behaviour of older daemons is measured by
   the measurements story (#243), and is listed there as a known limit until then.
5. **Not adopted:** reading `remote_host` in the `/api/chat` answer. It arrives after the
   conversation has been forwarded, so it cannot protect it.

## Amendment (#359)

Decisions on five questions raised by the reviews of PRs #331, #345 and #348 (issues #332, #346,
#349), settled by the architect on 2026-12-04. ureq 3.5.2 is still the latest stable release
(`cargo info ureq`, 2026-12-04), so L6 still holds.

| # | Fact | Proof |
|---|---|---|
| L21 | Anthropic `stop_reason` values: `end_turn`, `max_tokens` ("reached your `max_tokens` limit"), `stop_sequence`, `tool_use`, `pause_turn`, `refusal` ("Claude declined to respond"), `model_context_window_exceeded` ("filled the model's context window"). In a stream it is `null` in `message_start` and given in `message_delta` (`{"type":"message_delta","delta":{"stop_reason":"end_turn","stop_sequence":null},…}`). There are "one or more" `message_delta` events. | https://platform.claude.com/docs/en/build-with-claude/handling-stop-reasons and `/streaming`, read 2026-12-04 |
| L22 | OpenAI `ChatCompletionChunk`: `choices[].finish_reason` is `stop`, `length`, `tool_calls`, `content_filter` ("content was omitted due to a flag from our content filters"), `function_call` (deprecated) or null. `choices[].delta.refusal` is an optional string or null, "The refusal message generated by the model". The page does not say when a refusal is produced (**not verified**). | https://developers.openai.com/api/reference/resources/chat, read 2026-12-04 |
| L23 | Mistral `CompletionResponseStreamChoice.finish_reason` enum: `stop`, `length`, `error`, `tool_calls`, null. There is no `content_filter` and no refusal field. | https://docs.mistral.ai/openapi.yaml, schema `CompletionResponseStreamChoice`, read 2026-12-04 |
| L24 | Mistral `DeltaMessage.content` is `string`, `null` **or an array of `ContentChunk`**. `ContentChunk` is a `oneOf` discriminated by `type`: `text` (`TextChunk {type: "text" (default), text}`, only `text` required), `thinking` (`ThinkChunk {thinking: [TextChunk…], signature, closed}`), `image_url`, `document_url`, `reference`, `file`, `input_audio`, `resource`, `resource_link`. | same spec, schemas `DeltaMessage`, `ContentChunk`, `TextChunk`, `ThinkChunk` |
| L25 | Ollama `done_reason` on the last chunk is `stop` or `length`. | wire facts L3 (`api/types.go` at `v0.40.19`) |

### 1. A cut or refused answer has its own end (§6)

`StreamEnd` gains two variants:

```rust
pub enum StreamEnd {
    Done,       // the model finished its answer
    Cancelled,  // the caller cancelled
    Truncated,  // the provider stopped at a length limit: the text is incomplete
    Refused,    // the provider refused or filtered the answer: the text may be partial or empty
}
```

The PO requires that a cut or refused answer is never presented as complete (VISION principle
4). An `Ok` end is chosen rather than an `LlmError` because the text already streamed is valid
and the user may want it. An error, by the recording rule of amendment #246 §3, removes the answer
and restores the input. That fits a failure, not a cut answer. Two flat variants are chosen
rather than `Stopped(StopReason)`: the panel words the two cases differently, and a nested enum
would add a type with no extra case.

Mapping. The adapter keeps the last **non-null** reason seen (a later null never erases it) and, for
Chat Completions, a sticky `refused` flag set by any non-empty `delta.refusal`. At the stream
terminator, which is unchanged (`message_stop`, `[DONE]`, `done: true`), it returns the mapped
end; `refused` wins over the reason (OpenAI ends a refusal with `finish_reason: "stop"`):

| Provider | `Truncated` | `Refused` | `Err(ProviderFailure)` | `Done` |
|---|---|---|---|---|
| Anthropic (L21) | `max_tokens`, `model_context_window_exceeded` | `refusal` | — | `end_turn`, `stop_sequence`, null, absent, any other value |
| Chat Completions (OpenAI L22, Mistral L23, one parser and one table) | `length` | `content_filter`, or `refused` set | `error` (Mistral only documents it), returned as soon as it is read | `stop`, null, any other value |
| Ollama (L25) | `done_reason: "length"` | — | — | anything else (see below) |

- Ollama has an internal connection-closed `done_reason` (wire facts L3); its exact value is
  **not verified**, so it maps to `Done` like any unknown value. A stream that closes without
  `done: true` is already an error (L3).
- An unknown reason is `Done`: a new normal reason must not mark every answer as cut. Only
  documented truncation and refusal reasons change the end.
- `tool_use`, `tool_calls`, `pause_turn` and `function_call` cannot occur because Vigie sends
  no tools. They map to `Done`.
- OpenAI `delta.refusal` text is forwarded as `AnswerChunk`s, like `content`: it is the model's
  message to the user, and the end tells the panel that it is a refusal.
- Mistral `finish_reason: "error"` is now documented (L23). Its partial text is not trusted, so
  it is an error, not a `Refused` end.
- `MAX_TOKENS` (Anthropic, 4096) is unchanged. A cut is now visible. Raising the limit is a cost
  question for the PO (BYOK), outside this amendment.
- `send_to_model` forwards the end unchanged. `AnswerTooLong` (amendment #246 §1) is unchanged.

**Panel recording rule (replaces the **Panel recording rule** paragraph of amendment #246 §3):** after a send,
record `Message { Assistant, from_answer(text) }` if the end is `Done`, `Cancelled`,
`Truncated` or `Refused` and `from_answer` succeeds. For `Truncated` and `Refused`, the panel
also shows that the answer was cut or refused (wording by the panel story). If the end is
`Truncated` or `Refused` and the text is empty, no message is recorded, the input is restored
and the same cut or refused notice is shown: the user must learn the answer was refused.
Otherwise, as before.

### 2. Mistral array content (L24)

The shared `chat_completions` delta parser accepts `content` as a string, null or an array. In an
array it forwards the `text` of parts whose `type` is `text` or absent (the spec default), in
order. It ignores every other part type, `thinking` included: reasoning is not shown, as
Anthropic `thinking_delta` is not. A part is read as a struct with optional fields, not a tagged
enum, so a new part type is ignored rather than turned into `MalformedAnswer`. A part type that
Vigie does not know is never an error. The same parser serves OpenAI, which documents only a
string (L22): the array path is harmless there.

### 3. The Ollama endpoint is read on each send and travels in `LlmRequest` (§6, §7)

```rust
pub struct LlmRequest<'a> {
    pub provider: ProviderKind,
    pub model: &'a ModelName,
    pub key: Option<&'a ApiKey>,                     // None only for Ollama
    pub ollama_endpoint: Option<&'a OllamaEndpoint>, // Some only for Ollama
    pub conversation: &'a Conversation,
}
```

- `send_to_model` already reads and validates `settings.ollama_endpoint()` on every Ollama send.
  It now passes the result, or the default (`OllamaEndpoint::parse(OllamaEndpoint::DEFAULT)`,
  whose error maps to `SendError::Settings(SettingsError::InvalidOllamaEndpoint(_))` without a
  panic; an infallible domain constructor for the built-in default would be cleaner and is left
  to the story), in the request. Remote providers get `None`.
- `HttpLlm::new()` takes no argument and holds no endpoint. An Ollama request with `None` is
  `Err(Rejected)` with no connection: like a key sent to Ollama, it can only be a bug.
  An endpoint on a remote request is ignored: remote hosts are constants (§9).
- Reasons: one source of truth and one read per send, so a changed setting applies to the next
  send without a restart, as the model setting already does. There is no gap between a value
  read by the shell and one read by the use case. #242 then builds `HttpLlm::new()` without
  reading settings itself. The adapter cannot widen the host: the type is still loopback only.

### 4. Cancel while waiting for the response headers (§4, §5, amendment #311)

- **Accepted as is for the caller.** ureq cannot interrupt `call()`/`send()` (L6). The 200 ms
  target of epic #230 is on the caller's side, and §5 already meets it: the shell posts
  `Cancelled` itself at once and drops later events of that send. The worker stays blocked for
  at most the request-side budgets of amendment #311 §1, then exits. This residual risk is
  already listed in the Consequences. The timeouts do not change.
- **Cancel wins on the request side too** (extends #311 §3). When `send()` returns, with a
  response or an error, the adapter checks the `CancelToken` **before** it looks at the result:
  if the token is set, it drops the response or the error and returns `Ok(StreamEnd::Cancelled)`.
  A cancelled send never ends as `Unreachable`, and it never reads a body that nobody waits for.
  Owner: one helper in `http`, used by the three protocol modules.
- Whether Ollama really delays its headers while it loads a model is **not verified**. The
  decision does not depend on it. The measurements story (#243) times the connection close.

### 5. Ollama 401 and 403 are `Rejected`

`map_status` keeps 401/403 → `InvalidKey` for remote providers. The `ollama` module maps 401 and
403 to `Rejected` before calling `map_status`. Ollama has no key (wire facts L6), and its own
401/403 answers belong to the cloud paths (wire facts L8) that `:cloud` rejection and the
`:local` suffix (amendment #343) keep out of reach. A 401 or 403 on the loopback therefore comes
from something in front of Ollama, or from a configuration Vigie does not support. "The
provider rejected the request" is accurate. "Invalid key" would send the user to a key that
does not exist.

### Consequences of this amendment

- `StreamEnd` gains `Truncated` and `Refused`. `LlmRequest` gains `ollama_endpoint`.
  `HttpLlm::new` loses its parameter. No new `LlmError` variant, no new dependency.
- The decisions are implemented by stories under epic #230: §1 is split by protocol, and §2 to
  §5 get one story each.

## Amendment (#627)

Date: 2026-12-10. Replaces `ring` with `aws-lc-rs` as the rustls crypto provider (§1, §3).

- `rustls::crypto::ring::default_provider` is `#[deprecated(since = "0.23.48", note = "no support
  for post-quantum algorithms")]` (`rustls-0.23.48/src/crypto/ring/mod.rs` l. 32-50). The ring
  provider's random/key parts are private, so it cannot be rebuilt by hand. With it,
  `cargo clippy -- -D warnings` failed on `main`.
- `rustls::crypto::aws_lc_rs::default_provider` is not deprecated, and its default key exchange
  groups start with `X25519MLKEM768` (`rustls-0.23.48/src/crypto/aws_lc_rs/mod.rs` l. 43, 254-255).
  The `aws_lc_rs` feature pulls `aws-lc-rs` 1.19.0 and `aws-lc-sys` 0.47.0 (`rustls-0.23.48/Cargo.toml`
  l. 57-63).
- Workspace feature set is now `["aws_lc_rs", "std", "tls12"]`, `rustls` 0.23.48; the `prefer-post-quantum`
  feature is not used: in rustls 0.23.48 it "is now obsolete and has no effect"
  (`rustls-0.23.48/src/lib.rs` l. 302). `deny.toml` is unchanged.
- The C/assembly lives in `aws-lc-sys`, not in `aws-lc-rs`. It adds build dependencies: `cc` (with
  `jobserver`), `cmake` (fallback builder, the default build uses `cc`), `fs_extra`, `dunce`, `pkg-config` (`cargo tree -p vigie-adapter-llm
  -e normal,build --target x86_64-unknown-linux-gnu`; `Cargo.lock` `aws-lc-sys` entry).
- Phantom `ring` edge: `Cargo.lock` still lists `ring` 0.17.14 because `rustls-webpki` 0.103.17 has the
  weak feature `"ring?/alloc"` (`rustls-webpki-0.103.17/Cargo.toml` l. 84). `ring` is never compiled
  (`cargo tree -i ring` finds nothing for the adapter), but `cargo metadata` and lockfile-based scanners
  still see it. The duplicates (`getrandom` 0.2.17, `windows-targets` 0.52.6) make clippy's `multiple_crate_versions` fire once `vigie-shell` depends on the adapter (#361); it does not fire on `main`.
- Trade-off accepted: the C/assembly part of the tree is AWS-LC, larger and slower to build than
  ring, in return for post-quantum key exchange and the provider rustls supports by default.
- `reqwest` stays rejected for tokio and the platform verifier; aws-lc-rs is no longer a reason.
