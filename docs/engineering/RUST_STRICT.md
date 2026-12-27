# Strict Rust — the equivalent of `strict: true` + `no-explicit-any`

Everything is **enforced by the machine** (lints in `Cargo.toml`, `clippy.toml`, `deny.toml`,
`cargo xtask arch`). A rule that is not checked automatically does not exist.

## TypeScript → Rust mapping

| Forbidden in strict TS | Forbidden Rust equivalent | What we do instead | Enforced by |
|---|---|---|---|
| `any` | `unsafe`, `transmute`, `as` casts | `From` / `TryFrom` conversions | `unsafe_code = forbid`, `clippy::as_conversions` |
| `unknown` | `serde_json::Value`, `Box<dyn Any>`, `Box<dyn Error>`, `anyhow` | concrete types, `thiserror` error enums | `clippy.toml` disallowed-types, `deny.toml` bans |
| `try/catch` | `std::panic::catch_unwind` | `Result<T, E>` + `?` | `clippy.toml` disallowed-methods |
| unhandled exception | `unwrap`, `expect`, `panic!`, `todo!`, `unreachable!`, indexing `v[i]`, arithmetic overflow | `?`, `.get(i)`, `checked_*`, `saturating_*` | `clippy::*` lints at `deny` |
| `// @ts-ignore` | `#[allow(...)]` | a justified `#[expect(lint, reason = "...")]`, checked by the reviewer | `clippy::allow_attributes`, `allow_attributes_without_reason` |
| `default:` in a switch on a union | `_ =>` on an enum | exhaustive match | `clippy::wildcard_enum_match_arm` |
| ignored promise | ignored `Result`, `let _ = f()` | handle or propagate | `unused_must_use`, `let_underscore_must_use` |
| `console.log` | `println!`, `dbg!` | `tracing` | `print_stdout`, `dbg_macro` |

In **tests**, `unwrap`/`expect`/`panic` are tolerated (`clippy.toml`): a failing test *must*
panic.

## Error handling

- Each crate exposes **its own error enums** (`thiserror`), one variant per domain case.
- Errors from a lower layer are **wrapped** (`#[from]`) or **translated**, never flattened
  into a `String`.
- The final binary returns `std::process::ExitCode` after an exhaustive `match` on the root error.
- Release profile: `panic = "abort"`. If a panic still happens (in a dependency), it is loud and
  immediate, never swallowed.

## Modelling: "parse, don't validate"

- No bare `String` / `u64` for domain concepts: **newtypes** (`TabId`, `WebUrl`, `ApiKey`).
- A newtype is built **only** through a fallible constructor (`parse`, `TryFrom`):
  an existing `WebUrl` is always valid. Exceptions: a newtype whose inner type has no invalid
  value (`Rgb(u8, u8, u8)`, `Px(u32)`) may have an infallible `const fn new`; a compile-time
  constant with a restricted range is built by a `const fn` that fails at compile time
  (const generic + inline `const { assert!(..) }`, never a runtime panic).
- Secrets have a masked `Debug` and are never `Display`.
- Mutually exclusive states → an enum, not combined booleans.

## Layering (hexagonal architecture)

```
crates/
  vigie-domain        pure domain types: no I/O, no async, no clock
  vigie-app           use cases + ports (traits); depends on domain only
  vigie-adapter-*     port implementations (web engine, LLM, keychain, storage)
  vigie-shell         binary, composition root: the only crate that knows everyone
xtask/                tooling (architecture gate)
```

| Crate | May depend on (workspace) | External dependencies |
|---|---|---|
| domain | nothing | allowlist (`xtask/src/rules.rs`) |
| app | domain | allowlist |
| adapter-* | domain, app (never another adapter) | free (must pass `cargo deny`) |
| shell | everything except xtask | free |

Any violation fails `cargo xtask arch`. Widening an allowlist requires an ADR.

## Tests (TDD)

1. **Red**: write the test that expresses the acceptance criterion, watch it fail.
2. **Green**: the minimal code that passes.
3. **Refactor**: clean up, lints green.

- Unit tests in the module (`#[cfg(test)]`), integration tests in `tests/`.
- Ports are tested with in-memory **fakes**, never with magic mocks.
- `cargo mutants` on the diff: a surviving mutant = a missing test.
- Properties and parsers: `proptest` / fuzzing when the input comes from the web.
