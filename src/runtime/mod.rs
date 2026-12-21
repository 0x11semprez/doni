//! High-level runtime that ties the pipeline together.
//!
//! [`DoniRuntime`] orchestrates: source text goes through the lexer,
//! parser, optional static checkers, and interpreter. Audio commands
//! from the interpreter reach the audio engine through [`PlaybackSink`].

mod engine;
mod playback;

pub use engine::DoniRuntime;
pub use playback::PlaybackSink;
