# ADR-0009 — AI keys in the OS keychain: `SecretStore` port, keyring adapter, keychain worker

- Status: proposed (accepted by the board on merge)
- Date: 2026-12-01
- Epic: #199. Prerequisites: ADR-0001 (hexagon), ADR-0002 (typed errors), ADR-0003 (BYOK),
  ADR-0006 (interface ↔ core protocol), ADR-0008 (sensitive data never logged).

## Context

Epic #199 stores the user's API keys (Anthropic, OpenAI, Mistral) in the OS keychain and adds a
minimal "AI keys" view. The `SecretStore` port exists in `vigie-app` (`store`, `load`, a single
`Unavailable { reason: String }` error) with no production adapter. The PO left four facts to the
architect: the crate, the reference environment without a Secret Service, blocking of the UI
thread, and zeroising the key in memory. Order from VISION.md: privacy > hostile web > secrets >
robustness > performance > replaceability.

## Facts verified at the source (2026-12-01)

Sources read in `/usr/local/cargo/registry/src/index.crates.io-1949cf8c6b5b557f/`, resolved
through a throwaway crate (`cargo add keyring@4.2.0`, `cargo tree -e normal --target
x86_64-unknown-linux-gnu`). Publication dates: crates.io API `GET /api/v1/crates/<name>`.

| # | Fact | Proof |
|---|---|---|
| K1 | `keyring` 4.2.0 (2026-08-29, 94 days, `MIT OR Apache-2.0`, MSRV 1.88) is a thin facade: `v1` re-exports `keyring_core::{Error, Result}` and builds the platform store **once** in a `static LazyLock<Result<()>>`. If the Secret Service is absent at the first call, every later `Entry::new` returns `NoDefaultStore` for the life of the process, even if the daemon starts afterwards. | `keyring-4.2.0/src/v1.rs` (`SET_CREDENTIAL_STORE_RESULT`) |
| K2 | `keyring-core` 1.1.0 (2026-11-20, 11 days, `MIT OR Apache-2.0`, MSRV 1.85) exposes `Entry::new_in_store(&Arc<CredentialStore>, service, user)`, `set_password(&str)`, `get_password() -> String`, `delete_credential()`. A store can be built and dropped by the caller: no global state needed. | `keyring-core-1.1.0/src/lib.rs` l. 223, 410, 459, 556 |
| K3 | `zbus-secret-service-keyring-store` 1.0.1 (2026-08-15, `MIT OR Apache-2.0`, MSRV 1.88; now 2.0.0, MSRV 1.89, amendment #1161): `Store::new()` connects to the session bus right away (`SecretService::connect(EncryptionType::Dh)`); a failure becomes `Error::PlatformFailure`. Unchanged in 2.0.0. | `zbus-secret-service-keyring-store-1.0.1/src/store.rs` l. 31-70, `src/service.rs` l. 24-28; 2.0.0: `src/store.rs` l. 32-49, `src/service.rs` l. 30-34 |
| K4 | Error mapping of that store: `secret_service::Error::{Locked, NoResult, Prompt}` → `keyring_core::Error::NoStorageAccess`; everything else (`Unavailable`, `Zbus`, `PromptDisconnected`, `Crypto`…) → `PlatformFailure`. "Locked" and "prompt dismissed" are therefore **one** category without downcasting the boxed source. `NoResult` comes from an alias lookup that resolves to `/`: the `default` collection does not exist (K10). The boxed source of `NoStorageAccess` is the `secret_service::Error`, which a downcast tells apart; a missing entry is `NoEntry`. | `zbus-secret-service-keyring-store-1.0.1/src/errors.rs` l. 11-30; `secret-service-5.2.0/src/error.rs` l. 6-28; 2.0.0 mapping identical: `zbus-secret-service-keyring-store-2.0.0/src/errors.rs` l. 11-18; `secret-service-6.0.0/src/error.rs` l. 1-25 (same variants except that `Zvariant` is removed; `ZbusFdo` already exists in 5.2.0; still `#[non_exhaustive]`) |
| K5 | `keyring_core::Error` derives `Debug`, and `BadEncoding(Vec<u8>)` and `BadDataFormat(Vec<u8>, _)` **carry the raw secret bytes**: `{:?}` on such an error prints the key. `Display` of these two variants does not print the bytes, but `Ambiguous` prints the matching entries with `{:?}`. | `keyring-core-1.1.0/src/error.rs` l. 26-105 |
| K6 | Locked items trigger `unlock_all`, then `exec_prompt` (an `async fn` in 6.0.0; `secret-service` 6.0.0's blocking layer, `src/blocking/mod.rs` l. 37, calls it through `zruntime::block_on`) waits for the D-Bus `Completed` signal with **no timeout**: a call can block the calling thread until the user answers the unlock prompt. | `zbus-secret-service-keyring-store-1.0.1/src/service.rs` l. 34-42; `secret-service-5.2.0/src/util.rs` l. 104-140; 2.0.0 unchanged in this respect: `zbus-secret-service-keyring-store-2.0.0/src/service.rs` l. 47; `secret-service-6.0.0/src/util.rs` l. 82-96 (`receive_completed().await`, `prompt(..)`, `next().await`, no timeout) |
| K7 | The Linux tree is pure Rust with zbus 5.19.0 on `async-io` (no tokio); zbus starts its own executor thread by default (`internal_executor: true`). **Since #1159 (amendment #1161): zbus 6.9.0 on zruntime (`default-rt`, via the store's `rt-default`), no `async-io`; the executor-thread statement is not re-verified for zruntime.** 57 crates not yet in `Cargo.lock`, licences MIT / Apache-2.0 / `Unlicense OR MIT` / Unicode-3.0, all allowed by `deny.toml`; no new major-version duplicate (only semver-compatible patch levels that unify in the workspace). | `cargo tree`, `cargo metadata` of the throwaway crate; `zbus-5.19.0/src/connection/builder.rs` l. 94, 653, 785; the crate count was not re-measured for 6.9.0 |
| K8 | `keyring_core::mock` is always compiled (no feature): an in-memory store whose `Cred::set_error` injects the next error. It lets the adapter's mapping be tested without a daemon. | `keyring-core-1.1.0/src/lib.rs` l. 39, `src/mock.rs` l. 1-40 |
| K9 | Upstream code contains `.expect("Mutex failure …")` on its own mutex (poisoning only). Outside our lints; noted as a residual risk. | `zbus-secret-service-keyring-store-1.0.1/src/service.rs` l. 37-38; 2.0.0 still has them: `src/service.rs` l. 43, 69, 91 |
| K10 | The factory machine has `dbus-daemon` and `dbus-run-session` but no `gnome-keyring-daemon` nor `secret-tool` (`which`, 2026-12-01). `docker/` is a protected file. The crate warns that WSL has no `default` collection unless a daemon creates one. | `which`; `zbus-secret-service-keyring-store-1.0.1/src/lib.rs` l. 64-95; 2.0.0 repeats the WSL warning: `src/lib.rs` l. 96-97 |
| K11 | `zeroize` 1.9.2 (2026-11-17, 14 days, `Apache-2.0 OR MIT`, MSRV 1.85) is the latest version. | crates.io API |

`dbus-secret-service-keyring-store` 1.1.0 (libdbus, C) was published on 2026-12-01: under the
7-day rule it is not eligible, and it would add a system C library. Not retained.

## Decision

### 1. Crates: `keyring-core` + `zbus-secret-service-keyring-store`, not the `keyring` facade

`vigie-adapter-keyring` depends on `keyring-core = "1.1.0"` and, on Linux only
(`[target.'cfg(target_os = "linux")'.dependencies]`), `zbus-secret-service-keyring-store =
"1.0.1"` with its default features (`crypto-rust`, async-io), and `secret-service = "5.2.0"` (original decision; today the workspace has store 2.0.0 with `default-features = false` and `crypto-rust` + `rt-default`, and `secret-service` 6.0.0: see the amendment at the end)
(Linux, `default-features = false`), pinned to the major the store uses: the error downcast of
§3 only matches that exact type. A mapping test builds its input with the store's own
`errors::decode_error(secret_service::Error::NoResult)`, so a version mismatch fails to compile
instead of silently falling back to `AccessDenied`. It depends on `vigie-app` and
`vigie-domain` only. Reason: K1. With the facade, a keychain absent at startup would stay
absent until Vigie restarts. With our own store instance, each command retries the connection
(rank 4, robustness). Windows/macOS: the adapter compiles there and returns `Unavailable`
(out of scope for the epic, nothing measured).

Rejected: `keyring` 4.2.0 (K1); `dbus-secret-service-keyring-store` (not eligible, C library);
calling `secret-service` directly (more code, and the keyring-core error taxonomy already gives
the three categories the epic needs).

### 2. `SecretStore` port

```rust
pub trait SecretStore {
    fn store(&mut self, provider: ProviderKind, key: ApiKey) -> Result<(), SecretStoreError>;
    fn load(&self, provider: ProviderKind) -> Result<Option<ApiKey>, SecretStoreError>;
    /// Idempotent: removing a missing key is `Ok(())`.
    fn delete(&mut self, provider: ProviderKind) -> Result<(), SecretStoreError>;
}

pub enum SecretStoreError {
    Unavailable,   // no keychain service (connection refused, no Secret Service on the bus)
    AccessDenied,  // keychain locked, unlock prompt dismissed, access refused (K4)
    Malformed,     // stored entry unreadable: not UTF-8, bad format, ambiguous (K5)
    Failed,        // any other platform failure after a successful connection
}
```

No `String` in the error: an adapter has no free text to leak (K5, rank 3). "Entry not found"
is not an error: `load` → `Ok(None)`, `delete` → `Ok(())`. A `Malformed` entry is never
overwritten silently: `load` reports it, and only an explicit "set" or "remove" from the user
replaces or deletes it (rank 4).

### 3. Mapping and naming in the adapter

- Entry: service `vigie`, user = provider id (`anthropic`, `openai`, `mistral`); no modifiers.
- `Store::new()` failure → `Unavailable`. `NoStorageAccess` whose source is `secret_service::Error::NoResult` → `Unavailable` (no
  `default` collection, K4, K10); any other `NoStorageAccess` → `AccessDenied`.
  `BadEncoding` / `BadDataFormat` / `Ambiguous` / `BadStoreFormat` → `Malformed`. `NoEntry` →
  `Ok(None)` / `Ok(())`. Everything else → `Failed`. The mapping is one pure function over
  `keyring_core::Error`, tested with the mock store (K8).
- A `keyring_core::Error` is **never** formatted (`{}` or `{:?}`), logged or kept: it is consumed
  by the mapping (K5). A test checks that the `Debug` and `Display` of every `SecretStoreError`
  produced from an error carrying a witness key do not contain it.
- A stored value read back goes through `ApiKey::parse`; a value it rejects is `Malformed`.
- The store connection is opened on the first command and kept; after `Unavailable` or
  `Failed` it is dropped and the next command reconnects.

### 4. `ApiKey` form

`ApiKey::parse` keeps its rules (trim, `Empty`, `ContainsWhitespace`) and adds two:
`TooLong` beyond `ApiKey::MAX_LEN = 1_024` bytes, and `InvalidCharacter` for any character outside
printable ASCII (`'!'..='~'`). Today's provider keys are printable ASCII and under 200 bytes;
the rule rejects control, bidi and invisible characters from a bad paste before they reach
D-Bus. No error variant carries a part of the input.

### 5. Keychain worker: never on the UI thread

Every `SecretStore` call **that reaches the keychain** runs on one dedicated thread
(`vigie-keys`) started by the shell. The only exception is degraded mode (below): the shell
answers on the UI thread from a vault that makes no I/O and fails every call (`NoVault`). The thread
owns the adapter, receives `KeyCommand`s over a `std::sync::mpsc` channel, runs the app use
case, and posts the result (a `KeysView`, never a key) to the event loop through the
`EventLoopProxy` (`ShellEvent::Keys`), like page and interface events (ADR-0006 §5). Reason: K6.
An unlock prompt can block for as long as the user leaves it open. On the UI thread that would
freeze browsing (rank 5). The startup status check is the first job on that thread, so startup
does not wait for D-Bus. Commands are handled in order. A command sent while a prompt is open
waits behind it. The view shows "working…" until the result arrives.

Degraded mode: if the thread cannot start, or stops later, the shell drops the worker and
answers every key command itself with the unavailable view (a vault that fails every call);
nothing is queued.

In release builds (`panic = "abort"`), a panic on `vigie-keys`, including the upstream `expect`
of K9, aborts the whole process. Degraded mode after start-up therefore only covers a thread that
has ended without a panic: its loop stops once the event loop no longer accepts events. A panic
only unwinds in the test profile, where `StopNotice` posts `KeysStopped`. Degraded mode before
start-up (the thread fails to spawn) holds in every profile.

Rejected: calling on the UI thread (K6); one thread per command (concurrent writes to the same
entry, no ordering).

### 6. Interface protocol (extends ADR-0006 §2)

- `vigie-app`: `UiCommand::Keys(KeyCommand)` with
  `KeyCommand { Open, Close, Set(ProviderKind, ApiKeyInput), Remove(ProviderKind) }`.
  `ApiKeyInput` is a newtype over the raw text, with `Debug` = `ApiKeyInput(***)`, no `Display`.
  The use case parses it with `ApiKey::parse`, so form errors go back to the view.
- `vigie-adapter-wry` decodes `{"cmd":"keys_open"}`, `{"cmd":"keys_close"}`,
  `{"cmd":"key_set","provider":"openai","key":"…"}`, `{"cmd":"key_remove","provider":"openai"}`
  (`deny_unknown_fields`). A provider outside `anthropic|openai|mistral|ollama` is `Unknown`. A
  `key` field over `ApiKey::MAX_LEN` bytes after trimming is rejected as `KeyTooLong` before
  `ApiKeyInput` is built. `MAX_MESSAGE_LEN` is unchanged. No `UiMessageError` variant carries
  the message or the key, and the shell logs rejected messages without their content, at every
  level.
- Core → interface: `KeysView { keychain: KeychainState, rows: Vec<KeyRow>, notice:
  Option<KeyNotice> }`, with `KeyRow { provider, state: Configured | NotConfigured | NoKeyNeeded }`,
  `KeychainState { Available, Unavailable, AccessDenied }` and the notice listing the typed
  outcome of the last action. Encoded as JSON and rendered through `textContent` only (ADR-0006
  §3). **No field can carry a key** (PO decision 3).
- The view: `<input type="password" autocomplete="off" spellcheck="false">`, emptied right after
  sending. "Remove" is confirmed by a second click within `CONFIRM_MS`, the two-step button
  already used by "clear history" in `chrome.html`.
- Pages cannot send these commands: only the interface view has an IPC handler (ADR-0006 G2).
  The URI does not prove the origin (G3). An adversarial X11 test checks that a page calling
  `window.ipc.postMessage('{"cmd":"key_set",…}')` changes nothing in the keychain.

### 7. Zeroising: not adopted in this epic

The plain text exists in copies that Vigie cannot zero: the WebKit JS heap (input field), wry's
IPC `String`, serde_json buffers, and the secret-service buffers before DH encryption. Zeroing
only `ApiKey` would suggest a guarantee that does not hold. This epic guarantees **lifetime**
instead: no `ApiKey` or `ApiKeyInput` is stored outside the duration of a command (no field in
the shell, the worker or the view state holds one), which code review and a test on the worker
check. Revisit with the `LlmProvider` epic, where keys are loaded to make calls: `zeroize` 1.9.2
(K11) would then go in `vigie-app`, and widening its allowlist (`xtask/src/rules.rs`, protected)
needs a board PR.

### 8. Reference environment for measurements

Measurements need a Secret Service in the container (K10). `docker/` is protected: a board chore
adds `gnome-keyring` and `libsecret-tools` to the image. The measurement story runs Vigie under
`dbus-run-session`, starts `gnome-keyring-daemon --unlock --components=secrets` with a throwaway
password on stdin, and uses `secret-tool lookup service vigie username openai`. Whether this
daemon creates the `default` collection in the container is **not verified**: the measurement
story establishes it first and records it in `docs/knowledge/`. The "keychain absent" case is
the same run without the daemon.

## Consequences

- New crate `crates/vigie-adapter-keyring`. New workspace dependencies `keyring-core = "1.1.0"`,
  `zbus-secret-service-keyring-store = "1.0.1"` (now 2.0.0), `secret-service = "5.2.0"` (now 6.0.0) (Linux, pinned to the
  store's major, guarded at compile time by the mapping test), to recheck with `check-versions` on the day of
  implementation. `vigie-app` and `vigie-domain` allowlists unchanged.
- Port change: `delete` added, `SecretStoreError` reshaped. `configure_provider` tests and the
  `LockedStore` fake are updated.
- One more long-lived thread (`vigie-keys`) plus the zbus executor thread (K7; wording for zbus 5, see the amendment), both only once a
  key command or the startup check runs.
- Residual risks: upstream `expect` on a poisoned mutex (K9, would abort the process under
  `panic = "abort"`); unzeroised copies of the key in memory and potentially in swap (§7); a
  `DBUS_SESSION_BUS_ADDRESS` pointing to a `tcp:` transport would make D-Bus traffic go over the
  network. That depends on the user's session and is outside Vigie's control; the `strace` measurement
  covers the default Unix socket.

## Amendment (2026-12-28, #1161): store 2.0.0, secret-service 6.0.0, zbus 6.9.0

#1159 (`5117523`) moved the keyring to `zbus-secret-service-keyring-store` 2.0.0 and `secret-service` 6.0.0, which use
zbus 6.9.0. The facts K3, K4, K6, K7, K9 and K10 and the crate decisions above carry the 2.0.0 / 6.0.0 references in place.
Checked on `main` 23ea7bf:

| # | Fact | Proof |
|---|---|---|
| N1 | The workspace has `zbus-secret-service-keyring-store = { version = "2.0.0", default-features = false, features = ["crypto-rust", "rt-default"] }` and `secret-service = { version = "6.0.0", default-features = false }`; `Cargo.lock` resolves `secret-service` 6.0.0, store 2.0.0, `zbus` 6.9.0. The store's `default` is `rt-default`, which enables `secret-service/rt-default`, which enables `zbus/default-rt`. | `Cargo.toml` l. 32-34; `Cargo.lock`; `zbus-secret-service-keyring-store-2.0.0/Cargo.toml` l. 43-45; `secret-service-6.0.0/Cargo.toml` l. 47-48 |
| N2 | **Content type changed.** Store 2.0.0 `set_password` writes the content type `text/plain`; `set_secret` writes `application/octet-stream`. Store 1.0.1 wrote `application/octet-stream` for every secret. Vigie stores keys with `set_password`, so a key saved after the bump is `text/plain`, a key saved before is `application/octet-stream`. The read path is unchanged: 2.0.0 `get_password` and `get_secret` do not depend on the stored content type (not re-read for old items: the #1159 review states the read path is unchanged). | `zbus-secret-service-keyring-store-2.0.0/src/lib.rs` l. 103-110; `src/service.rs` l. 20-23; `src/cred.rs` l. 152-153; `zbus-secret-service-keyring-store-1.0.1/src/service.rs` l. 74, 113 |
| N3 | The error mapping (K4) is the same for `Locked`, `NoResult` and `Prompt`. `secret_service::Error` in 6.0.0 drops `Zvariant` (5.2.0 `src/error.rs` l. 14; `ZbusFdo` exists in both) and stays `#[non_exhaustive]`; `ZbusFdo` falls under `PlatformFailure`. | `zbus-secret-service-keyring-store-2.0.0/src/errors.rs` l. 11-18; `secret-service-6.0.0/src/error.rs` l. 1-25 |
| N4 | The store keeps its blocking facade: `Service::new` calls `SecretService::connect(EncryptionType::Dh)` of the `blocking` module, which runs `zruntime::block_on` internally. | `zbus-secret-service-keyring-store-2.0.0/src/service.rs` l. 32; `secret-service-6.0.0/src/blocking/mod.rs` l. 37 |

Consequences: K6 (no timeout on the unlock prompt) and K9 (upstream `expect` on a poisoned mutex) still hold. Not verified:
the thread layout of zruntime under `block_on` (the "zbus executor thread" of the Consequences section), the number of new
crates, and the behaviour of 2.0.0 reading an item stored with 1.0.1's content type on a real Secret Service (no daemon on
the factory machine, K10).
