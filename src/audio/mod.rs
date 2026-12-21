//! Audio subsystem: manages the real-time audio output thread.
//!
//! This module owns the cpal audio stream and the mixing engine that runs
//! inside the audio callback. The interpreter thread sends commands here
//! through a lock-free SPSC ring buffer (see `command`), so the audio
//! callback never blocks on a mutex or allocates memory.
//!
//! - `command` — defines the messages the interpreter sends to the audio thread
//! - `device` — opens and configures the cpal output device
//! - `engine` — the mixer that runs inside the audio callback, consuming
//!   commands and writing mixed sample data to the output buffer
//! - `handoff` — transfers loaded sample data from the file I/O thread to
//!   the audio thread without blocking

mod command;
mod device;
mod engine;
mod handoff;

pub use command::AudioCommand;
pub use device::{OutputBackend, OutputConfig, POLL_INTERVAL};
pub use engine::{AudioEngine, Renderer};
