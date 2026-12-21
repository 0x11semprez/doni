//! Built-in audio effects: Gain, Delay, Reverb, and EQ.
//!
//! All effects implement the [`Effect`] trait and are real-time safe:
//! no allocations, no locks, no I/O inside the `process` method.
//! Delay lines and reverb buffers are pre-allocated at construction time.

mod builtin;

pub use builtin::{DelayEffect, Effect, EqEffect, GainEffect, ReverbEffect};
