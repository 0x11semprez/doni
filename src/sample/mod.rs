//! Sample loading: reads audio files from disk into memory.
//!
//! Uses symphonia for format decoding (WAV, FLAC, MP3, OGG, etc.)
//! so the rest of the codebase works with a uniform `Sample` type
//! of interleaved f32 buffers.

mod loader;

pub use loader::{Sample, SampleLoader};
