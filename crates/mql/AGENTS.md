# AGENTS.md — degenview-mql

Guidance for AI coding agents working in this repository. This crate interprets untrusted
script text on the user's machine; memory safety, determinism and never touching the user's
files or accounts come before convenience.

## Rules

- **Clean room.** Reproduce documented MQL5 behaviour only. Never copy MetaQuotes
  documentation, example code, Standard Library `.mqh` sources or other people's scripts into
  this repository. Own corpus and oracle scripts are original code.
- **Never silent.** Anything recognised but unsupported fails with a named diagnostic at
  compile time (preferred) or run time, or, for visual-only properties, emits an `MQL7xxx`
  warning with a documented fallback. No feature is silently dropped or ignored.
- **Never panic on script input.** Non-test code denies `unwrap`, `expect`, `panic`, indexing,
  `let_underscore_must_use` and `unused_must_use`, and forbids `unsafe`. Mark results that
  matter `#[must_use]`. Fuzz every front-end and runtime layer.
- **Root causes.** When behaviour is wrong, fix the model where it lives (types, scoping,
  lowering, runtime rules) and every caller; no symptom-specific branches.
- **Scoping is a pass.** Resolve names in a separate pass into bindings keyed by source spans
  and slots. The interpreter runs slot-addressed IR and never looks a name up by string.
- **Determinism and bounds.** Host supplies clock, bars, symbol and timeframe. Interpreter is
  bounded by instruction, memory, recursion and deadline limits; a limit hit is a coded
  diagnostic. No file system, network, process or ambient time in the crate.
- **Sandbox.** No `#import`/DLL/EX5, file functions, network, resources, blocking/system calls
  or trading in indicators. Refusals are named diagnostics.
- **MQL semantics.** Model return values and `_LastError`/`GetLastError`/`ResetLastError`
  exactly as measured. A script that ignores a failure behaves as on MT5; every builtin gets
  success and failure tests.
- **Measure, do not infer.** Where the documentation is silent or ambiguous (design §14),
  measure on MT5 and record the date, build, symbol and timeframe. Disagreements belong in
  `docs/known-differences.md`. Inferred behaviour is labelled as inferred.
- **Supply chain.** crates.io dependencies only, pinned, `cargo deny check` clean, every
  workflow `uses:` pinned to a commit, minimal permissions, `--locked`. Never run
  `cargo publish` or push a tag; the maintainer does. Do not add git dependencies.
- **Tests are for behaviour.** Test rules, builtins, edge values and limits, not wording.

## Layout

```
src/          the pure crate: preprocess, syntax, scope, check, lower, runtime, builtins,
              outputs, host trait, diagnostics (see docs/design.md §2)
docs/         design.md (source of truth), known-differences.md
oracle/       original MT5 helper scripts and measured fixtures
corpus/       original conformance and indicator scripts
```

## Before a change is done

`cargo fmt --all`, `cargo clippy --locked --all-targets --all-features -- -D warnings`,
`cargo test --locked --all-features`, `cargo deny check`. Update `docs/design.md` when
behaviour or the supported matrix changes, and `docs/known-differences.md` for measured
disagreements.
