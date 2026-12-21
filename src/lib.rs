//! Doni: a language for live sound mixing, sample analysis, and audio effects.
//!
//! Doni runs on a 3-thread model:
//!   1. **Interpreter thread** — parses and executes Doni source code.
//!   2. **Audio thread** (cpal callback) — mixes samples and applies effects in
//!      real time. This thread must never allocate, lock, or do I/O.
//!   3. **File I/O thread** — loads samples from disk via symphonia.
//!
//! The interpreter sends commands to the audio thread through a lock-free SPSC
//! (single-producer, single-consumer) ring buffer (`rtrb`). This avoids mutex
//! contention and keeps the audio callback deterministic.

#![cfg_attr(coverage_nightly, feature(coverage_attribute))]
pub mod analysis;
pub mod audio;
pub mod checker;
pub mod cli;
pub mod effects;
pub mod error;
pub mod formatter;
pub mod interpreter;
pub mod lexer;
pub mod lsp;
pub mod parser;
pub mod repl;
pub mod runtime;
pub mod sample;
pub mod session;
pub mod stdlib;
