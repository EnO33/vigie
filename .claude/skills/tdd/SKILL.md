---
name: tdd
description: Red-green-refactor loop for Vigie in Rust — failing test first, minimal code, refactor while green, innermost layer first (domain, app, adapters, shell). Use for any new behaviour or bug fix, "/tdd", "in TDD".
argument-hint: "<behaviour to add or bug to fix>"
---

# tdd

Behaviour: `$ARGUMENTS`.

## 0. Pick the layer (innermost first)

1. `crates/vigie-domain`: pure types and functions (newtypes, invariants, state transitions).
   Simple tests, no fakes.
2. `crates/vigie-app`: use cases with **fakes** of the ports written in the test module
   (`InMemory…`, `Failing…`). Never a mocking crate.
3. `crates/vigie-adapter-*`: against real anonymised fixtures (`tests/fixtures/`, with a
   neighbouring `.md`: source, version, date). No real network call in tests.
4. `crates/vigie-shell`: composition only; an integration test that starts and stops.

## 1. Red

- A test for the next smallest behaviour, named after it:
  `fn closing_active_tab_activates_right_neighbour()`.
- Run only that one: `cargo test -p <crate> <name>`. It must fail **on the assertion**,
  not on a compilation error. Bug: the first test reproduces the bug.

## 2. Green

- The least code that passes. No option or abstraction "for later".
- Always within the rules of `docs/engineering/RUST_STRICT.md`: typed `Result`, no panic.

## 3. Refactor

- Only while green: duplication, names, function > ~40 lines, file > ~300 lines.
- `cargo clippy -p <crate> --all-targets -- -D warnings` green.

## 4. Widen, then finish

- Next cases: empty input, invalid input, limits (`u64::MAX`, empty string, Unicode), port error,
  hostile input from the web (for anything that parses).
- Properties: `proptest` when the input space is large (check the version with `check-versions`).
- Done: `factory/gates.sh --local` green (coverage ≥ 80 %, mutants killed on the diff).

## Rules

- No production code without a test that required it. Never weaken or delete a test to pass.
- No network, no real clock (clock injected through a port), no `sleep`, no order dependency.
- No `git stash`: commit work in progress on the branch (the PR is squashed).
- Test names, comments and messages in English.
