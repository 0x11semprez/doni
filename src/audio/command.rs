//! Commands sent from the interpreter thread to the audio thread.
//!
//! These are pushed into the lock-free SPSC ring buffer by the interpreter
//! and popped by the audio engine inside the cpal callback. Every variant
//! must be safe to send without blocking: no heap allocation, no I/O.

/// A single instruction for the audio engine.
///
/// The interpreter creates these and pushes them into the ring buffer.
/// The audio callback drains the buffer each tick and acts on them.
/// `Arc<Vec<f32>>` is used for sample data so the audio thread gets a
/// reference-counted pointer without copying the entire waveform.
#[derive(Debug, Clone)]
pub enum AudioCommand {
    /// Start playing a sample. `data` holds interleaved float samples
    /// (values in -1.0..1.0). `sample_rate` and `channels` describe the
    /// format so the engine can resample if needed.
    Play {
        sample_id: u64,
        data: std::sync::Arc<Vec<f32>>,
        sample_rate: u32,
        channels: u16,
    },
    /// Stop a single sample by its ID.
    Stop { sample_id: u64 },
    /// Stop every sample that is currently playing.
    StopAll,
    /// Change the volume of one sample (0.0 = silent, 1.0 = full).
    SetVolume { sample_id: u64, volume: f32 },
    /// Change the master output volume applied after mixing.
    SetMasterVolume { volume: f32 },
    /// Tell the audio engine to shut down. The cpal stream will be dropped
    /// after this command is processed.
    Shutdown,
}
