//! Audio analysis: BPM detection, musical key detection, and sample metadata.
//!
//! These functions run on the interpreter thread (not the audio thread) and
//! are free to allocate. They analyze decoded sample data to extract
//! information like tempo and key signature.

mod bpm;
mod info;
mod key;

pub use bpm::{detect_bpm, to_mono};
pub use info::{SampleInfo, analyze};
pub use key::{KeyResult, Mode, PitchClass, detect_key};
