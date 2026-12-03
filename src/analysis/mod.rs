mod bpm;
mod info;
mod key;

pub use bpm::{detect_bpm, to_mono};
pub use info::{SampleInfo, analyze};
pub use key::{KeyResult, Mode, PitchClass, detect_key};
