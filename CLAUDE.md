# Doni

A language for live sound mixing, sample analysis, and audio effects.
Rust core with built-in audio effects.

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
- **Built-in effects**: Gain, Delay, Reverb, EQ implemented in pure Rust.

## Module layout

```
src/
  audio/     — cpal backend, engine, mixing, ring buffer commands
  sample/    — sample loading via symphonia, Sample struct
  analysis/  — sample info (duration, rate, channels, BPM, key)
  effects/   — built-in Rust effects, Effect trait
  error/     — rich error types with line/column and suggestions
```

Lexer, parser, and interpreter modules will be added when syntax is finalized.

## Agent rules (hard rules, no exceptions)

- Every agent, subagent, and fork must load `caveman:caveman` skill before any work.
- Every agent must load `humanizer:humanizer` for GitHub-facing text (commits, PRs, issues).
- When launching an Agent(), always start the prompt with: "Load skill caveman:caveman first. Load skill humanizer:humanizer for any GitHub text."
- Every fix or feature must include new dedicated tests that verify the change works. Updating existing tests is not enough.
- Before pushing: run `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`. All three must pass. If pre-push hook fails, fix and retry. Never force push.
- Never push code that has not been fully tested locally.

## Rules

### Git hygiene (hard rules, no exceptions)

- No `Co-Authored-By` in commits. Ever. No Claude, no AI mention, no bot email.
- Commit messages and PR descriptions are written for humans. Clear, concise, no AI attribution.
- Use the humanizer skill for all text going to GitHub (commits, PRs, issues).
- Every change goes through issue + branch + PR. Never commit directly to main.
- Never merge a PR where CI has not fully passed. If runners time out, rerun and wait.
- If CI fails, fix the failure before merging. A strict CI exists for a reason.

### Architecture decisions

- Every architectural decision (new modules, public APIs, protocol choices, thread model changes) must be validated by the owner before implementation.
- Do not make autonomous design choices on structural changes. Present the approach and wait.

### DSP ownership

- DSP effects and DJ transitions belong to the owner (JUCE implementation). Do not implement audio processing, effect algorithms, or transition logic.
- Implement surrounding infrastructure (APIs, placeholders, interface tests) but leave signal processing empty.

### Code quality

- Every module must have unit tests. Integration tests in `tests/`. E2E tests with `assert_cmd`.
- Audio thread code must be `#[inline]` where hot, zero-allocation, lock-free.
- Effects are pure Rust, real-time safe: no allocations, no locks, no I/O in `process`.
- All clippy lints must pass with `-D warnings`.
- `cargo fmt` enforced.

### Safety

- This is a live concert language. A bug can damage hearing. Test thoroughly.
- Spend time testing. Coverage matters. Edge cases matter.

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
