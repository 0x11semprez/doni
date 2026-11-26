# Doni

A language for live sound mixing, sample analysis, and audio effects.
Rust core + C++ effects via FFI plugin system.

## Build

```bash
cargo build
cargo test
cargo clippy -- -D warnings
cargo fmt --check
```

## Architecture

- **Deep modules**: small interface, large implementation. No shallow pass-throughs.
- **Hard real-time audio thread**: no allocations, no locks, no I/O in audio callback.
- **Lock-free communication**: `rtrb` SPSC ring buffer between interpreter and audio thread.
- **3-thread model**: interpreter thread, audio thread (cpal), file I/O thread.
- **C++ effects**: dynamic plugins (.so/.dylib) loaded via `libloading`. Built with `cc` crate in `build.rs`.

## Module layout

```
src/
  audio/     — cpal backend, engine, mixing, ring buffer commands
  sample/    — sample loading via symphonia, Sample struct
  analysis/  — sample info (duration, rate, channels, BPM, key)
  effects/   — C++ plugin loading, Effect trait, FFI bridge
  error/     — rich error types with line/column and suggestions
```

Lexer, parser, interpreter, and REPL modules will be added when syntax is finalized.

## Rules

- No `Co-Authored-By` in commits. Ever.
- Every change goes through issue + branch + PR. Never commit directly to main.
- Every module must have unit tests. Integration tests in `tests/`. E2E tests with `assert_cmd`.
- Audio thread code must be `#[inline]` where hot, zero-allocation, lock-free.
- C++ effects expose flat C interface: `create()`, `destroy()`, `process()`, `set_param()`.
- Plugin discovery: `~/.doni/plugins/` + `DONI_PLUGIN_PATH` env var.
- All clippy lints must pass with `-D warnings`.
- `cargo fmt` enforced.

## Testing

- Unit tests: `#[cfg(test)]` module in each source file
- Integration tests: `tests/` directory
- E2E tests: `tests/` with `assert_cmd`
- Test audio fixtures: generated programmatically with `hound` crate (sine waves, silence)

## Conventions

- Error types use `thiserror` derive macros
- All public functions documented (will enforce with clippy `missing_docs` later)
- Prefer returning `Result<T, E>` over panicking
- Use `tracing` for logging when added (not yet)
