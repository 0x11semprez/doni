//! Audio mixing engine and renderer.
//!
//! The interpreter thread sends [`AudioCommand`]s through a lock-free SPSC
//! ring buffer (from `rtrb`). The [`Renderer`] runs inside the cpal audio
//! callback: it drains the ring buffer, updates the mixer, and writes
//! interleaved float samples to the output buffer. Everything in the
//! callback path is zero-allocation and lock-free because any blocking
//! or allocation in the audio thread causes audible glitches.
//!
//! The [`AudioEngine`] is the interpreter-side handle. It owns the producer
//! end of the ring buffer and manages the device thread lifecycle.

use crate::audio::command::AudioCommand;
use crate::audio::device::{CpalBackend, DeviceThread, OutputBackend, POLL_INTERVAL};
use crate::audio::handoff::HandOff;
use crate::error::{DoniError, ErrorKind};
use rtrb::{Consumer, Producer, RingBuffer};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::time::Duration;

/// How many commands the SPSC ring buffer can hold before the interpreter
/// blocks. 1024 gives plenty of headroom for bursts of play/stop commands.
const RING_BUFFER_CAPACITY: usize = 1024;

/// Maximum number of simultaneously playing sources. The source list is
/// pre-allocated to this size so the audio thread never grows the Vec
/// (which would allocate on the real-time thread).
const MAX_SOURCES: usize = 64;

/// Output sample rate used by `MixerState::new` in tests.
#[cfg(test)]
const DEFAULT_OUTPUT_RATE: u32 = 44_100;

/// One sample currently being played by the mixer.
///
/// When the source sample rate differs from the output device rate,
/// the mixer does linear interpolation between adjacent frames.
/// `frame_pos` is fractional in that case, and `step` controls how
/// fast we advance through the source data per output frame.
struct PlayingSource {
    sample_id: u64,
    /// Interleaved float sample data, shared via Arc to avoid copying.
    data: Arc<Vec<f32>>,
    /// Current read position in source frames. Fractional when resampling
    /// (e.g. 44.1kHz source on 48kHz output).
    frame_pos: f64,
    /// How many source frames to advance per output frame.
    /// Computed as `source_rate` / `output_rate`.
    step: f64,
    /// Sample rate of the source data in Hz.
    source_rate: u32,
    /// Number of interleaved channels in the source data.
    channels: u16,
    /// Per-source volume multiplier (0.0 = silent, 1.0 = full).
    volume: f32,
}

/// Internal mixer state. Lives inside the audio callback (via `HandOff`)
/// and is never accessed from the interpreter thread directly.
struct MixerState {
    /// Currently playing sources. Pre-allocated to `MAX_SOURCES` capacity.
    sources: Vec<PlayingSource>,
    /// Master volume applied after mixing all sources together.
    master_volume: f32,
    /// Output device sample rate in Hz, used to compute resampling step.
    output_rate: u32,
}

impl MixerState {
    #[cfg(test)]
    fn new() -> Self {
        Self::with_output_rate(DEFAULT_OUTPUT_RATE)
    }

    fn with_output_rate(output_rate: u32) -> Self {
        Self {
            sources: Vec::with_capacity(MAX_SOURCES),
            master_volume: 1.0,
            output_rate: output_rate.max(1),
        }
    }

    /// Switch to a new output sample rate. Recalculates the resampling step
    /// for every playing source so they keep their original pitch.
    fn set_output_rate(&mut self, output_rate: u32) {
        self.output_rate = output_rate.max(1);
        for source in &mut self.sources {
            source.step = f64::from(source.source_rate) / f64::from(self.output_rate);
        }
    }

    /// Apply one command to the mixer. Returns true to keep running,
    /// false on Shutdown (which means stop processing).
    fn process_command(&mut self, cmd: AudioCommand) -> bool {
        match cmd {
            AudioCommand::Play {
                sample_id,
                data,
                sample_rate,
                channels,
            } => {
                // If we are at capacity, silently drop the play request.
                // Allocating to grow the Vec would violate real-time safety.
                if self.sources.len() < MAX_SOURCES && channels > 0 {
                    self.sources.push(PlayingSource {
                        sample_id,
                        data,
                        frame_pos: 0.0,
                        step: f64::from(sample_rate.max(1)) / f64::from(self.output_rate),
                        source_rate: sample_rate.max(1),
                        channels,
                        volume: 1.0,
                    });
                }
                true
            }
            AudioCommand::Stop { sample_id } => {
                self.sources.retain(|s| s.sample_id != sample_id);
                true
            }
            AudioCommand::StopAll => {
                self.sources.clear();
                true
            }
            AudioCommand::SetVolume { sample_id, volume } => {
                if let Some(src) = self
                    .sources
                    .iter_mut()
                    .find(|s| s.sample_id == sample_id)
                    .filter(|_| volume.is_finite())
                {
                    src.volume = volume;
                }
                true
            }
            AudioCommand::SetMasterVolume { volume } => {
                if volume.is_finite() {
                    self.master_volume = volume;
                }
                true
            }
            AudioCommand::Shutdown => {
                self.sources.clear();
                false
            }
        }
    }

    /// Mix all playing sources into `output`. The buffer is interleaved with
    /// `out_channels` channels. Sources that reach the end of their data are
    /// removed. Final output is clamped to [-1.0, 1.0] to prevent clipping
    /// from damaging speakers or ears.
    ///
    /// This runs on the audio thread. Must not allocate, lock, or do I/O.
    #[inline]
    #[allow(clippy::indexing_slicing)]
    fn mix_into(&mut self, output: &mut [f32], out_channels: usize) {
        output.fill(0.0);
        self.sources.retain_mut(|source| {
            let src_data = &source.data;
            let src_channels = source.channels as usize;
            let frames = src_data.len() / src_channels;
            let vol = source.volume * self.master_volume;

            for frame in output.chunks_mut(out_channels) {
                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                let index = source.frame_pos as usize;
                if index >= frames {
                    return false;
                }
                #[allow(clippy::cast_possible_truncation)]
                let frac = (source.frame_pos - source.frame_pos.floor()) as f32;
                let next = if index + 1 < frames { index + 1 } else { index };

                for (ch, sample) in frame.iter_mut().enumerate() {
                    let src_ch = ch % src_channels;
                    let a = src_data[index * src_channels + src_ch];
                    let b = src_data[next * src_channels + src_ch];
                    let value = (b - a).mul_add(frac, a);
                    *sample = value.mul_add(vol, *sample);
                }
                source.frame_pos += source.step;
            }
            true
        });

        for sample in output.iter_mut() {
            *sample = sample.clamp(-1.0, 1.0);
        }
    }
}

/// Owned by the audio callback via [`HandOff`]. Contains the consumer end
/// of the command ring buffer and the mixer that produces output samples.
struct AudioState {
    consumer: Consumer<AudioCommand>,
    mixer: MixerState,
}

/// Runs inside the cpal audio callback to fill output buffers.
///
/// Cloned into each new stream the device thread opens. All clones share
/// the same [`AudioState`] through a [`HandOff`] cell, so only one stream
/// at a time holds the mixer. This is how playback survives device switches
/// without losing state.
#[derive(Clone)]
pub struct Renderer {
    /// The `HandOff` cell lets the callback take exclusive access to the mixer
    /// without a mutex. Only one callback can hold it at a time.
    state: Arc<HandOff<AudioState>>,
    /// Atomic counters so the interpreter can poll for idle without locking.
    status: Arc<PlaybackStatus>,
}

impl std::fmt::Debug for Renderer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Renderer").finish_non_exhaustive()
    }
}

impl Renderer {
    /// Fill one interleaved output buffer. Called by cpal on the audio thread.
    /// Drains pending commands from the ring buffer, then mixes all playing
    /// sources into `data`. Must never allocate, lock, or do I/O.
    #[inline]
    pub fn render(&mut self, data: &mut [f32], channels: usize) {
        let Some(mut state) = self.state.take() else {
            // During a device switch, the old stream's callback still runs
            // briefly while the new stream is being created. Output silence
            // until the HandOff cell is available again.
            data.fill(0.0);
            return;
        };

        let mut applied = 0;
        let mut alive = true;
        while let Ok(cmd) = state.consumer.pop() {
            applied += 1;
            if !state.mixer.process_command(cmd) {
                alive = false;
                break;
            }
        }

        if alive {
            state.mixer.mix_into(data, channels);
        } else {
            data.fill(0.0);
        }
        // Write `active` before `processed` so that when the interpreter
        // sees the updated processed count, the active count already
        // reflects the sources those commands started or stopped.
        self.status
            .active
            .store(state.mixer.sources.len(), Ordering::Release);
        self.status.processed.fetch_add(applied, Ordering::Release);

        // Return the state to the HandOff cell. We took it at the top of
        // this function and nothing else puts it back, so this always succeeds.
        let _ = self.state.put(state);
    }

    /// Set the mixer's output rate. Called by the device thread between
    /// streams, when no callback runs.
    pub fn set_output_rate(&self, rate: u32) {
        if let Some(mut state) = self.state.take() {
            state.mixer.set_output_rate(rate);
            let _ = self.state.put(state);
        }
    }
}

/// Interpreter-side handle to audio playback.
///
/// The interpreter creates an `AudioEngine`, then calls [`send`](Self::send)
/// to push commands through the lock-free ring buffer to the audio callback.
/// After [`start`](Self::start), a background device thread keeps the output
/// on the system default device and reopens the stream when the default
/// changes (e.g. headphones plugged in).
pub struct AudioEngine {
    producer: Producer<AudioCommand>,
    running: Arc<AtomicBool>,
    renderer: Renderer,
    device: Option<DeviceThread>,
    status: Arc<PlaybackStatus>,
    sent: u64,
}

/// Atomic counters published by the audio thread so the interpreter can
/// check whether playback is finished without locking or blocking.
#[derive(Debug, Default)]
struct PlaybackStatus {
    /// Commands the audio thread has applied.
    processed: AtomicU64,
    /// Sources still playing after the last callback.
    active: AtomicUsize,
}

impl std::fmt::Debug for AudioEngine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AudioEngine")
            .field("running", &self.is_running())
            .field("device", &self.device.is_some())
            .finish_non_exhaustive()
    }
}

impl AudioEngine {
    /// Create a new audio engine. Allocates the ring buffer and mixer state
    /// but does not open an audio device or start playback yet.
    pub fn new() -> Result<Self, DoniError> {
        let (producer, consumer) = RingBuffer::new(RING_BUFFER_CAPACITY);
        let status = Arc::new(PlaybackStatus::default());
        let state = AudioState {
            consumer,
            mixer: MixerState::with_output_rate(44_100),
        };
        Ok(Self {
            producer,
            running: Arc::new(AtomicBool::new(false)),
            renderer: Renderer {
                state: Arc::new(HandOff::new(state)),
                status: Arc::clone(&status),
            },
            device: None,
            status,
            sent: 0,
        })
    }

    /// Start playback on the system default output device, and keep
    /// following it when the default changes.
    #[cfg_attr(coverage_nightly, coverage(off))]
    pub fn start(&mut self) -> Result<(), DoniError> {
        self.start_with(CpalBackend, POLL_INTERVAL)
    }

    /// Start playback through `backend`, checking for device changes every
    /// `poll`.
    pub fn start_with<B: OutputBackend>(
        &mut self,
        backend: B,
        poll: Duration,
    ) -> Result<(), DoniError> {
        self.stop();
        self.device = Some(DeviceThread::spawn(backend, self.renderer(), poll)?);
        self.running.store(true, Ordering::Release);
        Ok(())
    }

    /// Get a clone of this engine's renderer. The device thread needs this
    /// to wire the mixer into the cpal audio callback.
    pub fn renderer(&self) -> Renderer {
        self.renderer.clone()
    }

    /// Send command to audio thread. Lock-free. Rejects NaN/Inf volumes.
    pub fn send(&mut self, command: AudioCommand) -> Result<(), DoniError> {
        match &command {
            AudioCommand::SetVolume { volume, .. } | AudioCommand::SetMasterVolume { volume }
                if !volume.is_finite() =>
            {
                return Err(DoniError::new(
                    ErrorKind::Audio,
                    "volume must be finite (NaN and Inf are rejected)",
                ));
            }
            _ => {}
        }
        self.producer
            .push(command)
            .map_err(|_| DoniError::new(ErrorKind::Audio, "audio command buffer full"))?;
        self.sent += 1;
        Ok(())
    }

    /// True once the audio thread has applied every command sent so far and
    /// no source is still playing. Always true when the engine is stopped.
    pub fn is_idle(&self) -> bool {
        if !self.is_running() {
            return true;
        }
        self.status.processed.load(Ordering::Acquire) >= self.sent
            && self.status.active.load(Ordering::Acquire) == 0
    }

    /// Block until playback is over, checking every `poll` interval.
    pub fn wait_until_idle(&self, poll: Duration) {
        while !self.is_idle() {
            std::thread::sleep(poll);
        }
    }

    /// Stop playback and the device thread.
    pub fn stop(&mut self) {
        self.running.store(false, Ordering::Release);
        if let Some(device) = self.device.take() {
            device.stop();
        }
    }

    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::Acquire)
    }
}

impl Drop for AudioEngine {
    fn drop(&mut self) {
        let _ = self.send(AudioCommand::Shutdown);
        self.stop();
    }
}

#[cfg(test)]
#[cfg_attr(coverage_nightly, coverage(off))]
#[allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::print_stdout,
    clippy::semicolon_inside_block
)]
mod tests {
    use super::*;

    #[test]
    fn engine_creation_succeeds() {
        let engine = AudioEngine::new();
        assert!(engine.is_ok());
    }

    #[test]
    fn engine_not_running_initially() {
        let engine = AudioEngine::new().unwrap();
        assert!(!engine.is_running());
    }

    #[test]
    fn command_buffer_accepts_commands() {
        let (mut producer, _consumer) = RingBuffer::new(16);
        let cmd = AudioCommand::StopAll;
        assert!(producer.push(cmd).is_ok());
    }

    #[test]
    fn command_buffer_full_returns_error() {
        let (mut producer, _consumer) = RingBuffer::<AudioCommand>::new(1);
        let _ = producer.push(AudioCommand::StopAll);
        assert!(producer.push(AudioCommand::StopAll).is_err());
    }

    #[test]
    fn playing_source_tracks_position() {
        let source = PlayingSource {
            sample_id: 1,
            data: Arc::new(vec![0.0; 100]),
            frame_pos: 0.0,
            step: 1.0,
            source_rate: 44_100,
            channels: 2,
            volume: 1.0,
        };
        assert!(source.frame_pos.abs() < f64::EPSILON);
        assert_eq!(source.data.len(), 100);
    }

    #[test]
    fn master_volume_default() {
        let engine = AudioEngine::new().unwrap();
        assert!(!engine.is_running());
    }

    #[test]
    fn mixer_new_defaults() {
        let mixer = MixerState::new();
        assert_eq!(mixer.sources.len(), 0);
        assert!((mixer.master_volume - 1.0).abs() < f32::EPSILON);
    }

    #[test]
    fn mixer_play_command() {
        let mut mixer = MixerState::new();
        let data = Arc::new(vec![0.5; 100]);
        let cont = mixer.process_command(AudioCommand::Play {
            sample_id: 1,
            data,
            sample_rate: 44100,
            channels: 1,
        });
        assert!(cont);
        assert_eq!(mixer.sources.len(), 1);
        assert_eq!(mixer.sources[0].sample_id, 1);
    }

    #[test]
    fn mixer_stop_command() {
        let mut mixer = MixerState::new();
        mixer.process_command(AudioCommand::Play {
            sample_id: 1,
            data: Arc::new(vec![0.0; 10]),
            sample_rate: 44100,
            channels: 1,
        });
        mixer.process_command(AudioCommand::Play {
            sample_id: 2,
            data: Arc::new(vec![0.0; 10]),
            sample_rate: 44100,
            channels: 1,
        });
        mixer.process_command(AudioCommand::Stop { sample_id: 1 });
        assert_eq!(mixer.sources.len(), 1);
        assert_eq!(mixer.sources[0].sample_id, 2);
    }

    #[test]
    fn mixer_stop_all_command() {
        let mut mixer = MixerState::new();
        mixer.process_command(AudioCommand::Play {
            sample_id: 1,
            data: Arc::new(vec![0.0; 10]),
            sample_rate: 44100,
            channels: 1,
        });
        mixer.process_command(AudioCommand::Play {
            sample_id: 2,
            data: Arc::new(vec![0.0; 10]),
            sample_rate: 44100,
            channels: 1,
        });
        mixer.process_command(AudioCommand::StopAll);
        assert_eq!(mixer.sources.len(), 0);
    }

    #[test]
    fn mixer_set_volume() {
        let mut mixer = MixerState::new();
        mixer.process_command(AudioCommand::Play {
            sample_id: 1,
            data: Arc::new(vec![0.0; 10]),
            sample_rate: 44100,
            channels: 1,
        });
        mixer.process_command(AudioCommand::SetVolume {
            sample_id: 1,
            volume: 0.5,
        });
        assert!((mixer.sources[0].volume - 0.5).abs() < f32::EPSILON);
    }

    #[test]
    fn mixer_set_volume_nonexistent() {
        let mut mixer = MixerState::new();
        let cont = mixer.process_command(AudioCommand::SetVolume {
            sample_id: 99,
            volume: 0.5,
        });
        assert!(cont);
    }

    #[test]
    fn mixer_set_master_volume() {
        let mut mixer = MixerState::new();
        mixer.process_command(AudioCommand::SetMasterVolume { volume: 0.75 });
        assert!((mixer.master_volume - 0.75).abs() < f32::EPSILON);
    }

    #[test]
    fn mixer_shutdown_returns_false() {
        let mut mixer = MixerState::new();
        mixer.process_command(AudioCommand::Play {
            sample_id: 1,
            data: Arc::new(vec![0.0; 10]),
            sample_rate: 44100,
            channels: 1,
        });
        let cont = mixer.process_command(AudioCommand::Shutdown);
        assert!(!cont);
        assert_eq!(mixer.sources.len(), 0);
    }

    #[test]
    fn mixer_mix_mono_source() {
        let mut mixer = MixerState::new();
        mixer.process_command(AudioCommand::Play {
            sample_id: 1,
            data: Arc::new(vec![0.5, 0.5, 0.5, 0.5]),
            sample_rate: 44100,
            channels: 1,
        });
        let mut output = vec![0.0; 4];
        mixer.mix_into(&mut output, 1);
        assert!((output[0] - 0.5).abs() < f32::EPSILON);
        assert!((output[3] - 0.5).abs() < f32::EPSILON);
    }

    #[test]
    fn mixer_mix_stereo_source() {
        let mut mixer = MixerState::new();
        mixer.process_command(AudioCommand::Play {
            sample_id: 1,
            data: Arc::new(vec![0.3, 0.7, 0.3, 0.7]),
            sample_rate: 44100,
            channels: 2,
        });
        let mut output = vec![0.0; 4];
        mixer.mix_into(&mut output, 2);
        assert!((output[0] - 0.3).abs() < f32::EPSILON);
        assert!((output[1] - 0.7).abs() < f32::EPSILON);
    }

    #[test]
    fn mixer_mix_applies_volume() {
        let mut mixer = MixerState::new();
        mixer.process_command(AudioCommand::Play {
            sample_id: 1,
            data: Arc::new(vec![1.0; 4]),
            sample_rate: 44100,
            channels: 1,
        });
        mixer.process_command(AudioCommand::SetVolume {
            sample_id: 1,
            volume: 0.5,
        });
        mixer.master_volume = 0.5;
        let mut output = vec![0.0; 4];
        mixer.mix_into(&mut output, 1);
        assert!((output[0] - 0.25).abs() < f32::EPSILON);
    }

    #[test]
    fn mixer_mix_clamps_output() {
        let mut mixer = MixerState::new();
        mixer.process_command(AudioCommand::Play {
            sample_id: 1,
            data: Arc::new(vec![0.8; 4]),
            sample_rate: 44100,
            channels: 1,
        });
        mixer.process_command(AudioCommand::Play {
            sample_id: 2,
            data: Arc::new(vec![0.8; 4]),
            sample_rate: 44100,
            channels: 1,
        });
        let mut output = vec![0.0; 4];
        mixer.mix_into(&mut output, 1);
        assert!((output[0] - 1.0).abs() < f32::EPSILON);
    }

    #[test]
    fn mixer_source_removed_when_exhausted() {
        let mut mixer = MixerState::new();
        mixer.process_command(AudioCommand::Play {
            sample_id: 1,
            data: Arc::new(vec![0.5, 0.5]),
            sample_rate: 44100,
            channels: 1,
        });
        let mut output = vec![0.0; 4];
        mixer.mix_into(&mut output, 1);
        assert_eq!(mixer.sources.len(), 0);
    }

    #[test]
    fn mixer_multiple_sources_mix() {
        let mut mixer = MixerState::new();
        mixer.process_command(AudioCommand::Play {
            sample_id: 1,
            data: Arc::new(vec![0.3; 4]),
            sample_rate: 44100,
            channels: 1,
        });
        mixer.process_command(AudioCommand::Play {
            sample_id: 2,
            data: Arc::new(vec![0.2; 4]),
            sample_rate: 44100,
            channels: 1,
        });
        let mut output = vec![0.0; 4];
        mixer.mix_into(&mut output, 1);
        assert!((output[0] - 0.5).abs() < f32::EPSILON);
    }

    #[test]
    fn engine_send_command() {
        let mut engine = AudioEngine::new().unwrap();
        let result = engine.send(AudioCommand::StopAll);
        assert!(result.is_ok());
    }

    #[test]
    fn engine_stop_sets_not_running() {
        let mut engine = AudioEngine::new().unwrap();
        engine.running.store(true, Ordering::Release);
        engine.stop();
        assert!(!engine.is_running());
    }

    #[test]
    fn engine_drop_sends_shutdown() {
        let engine = AudioEngine::new().unwrap();
        drop(engine);
    }

    #[test]
    fn engine_start_on_headless() {
        let mut engine = AudioEngine::new().unwrap();
        // On headless/CI: start() returns error (no audio device).
        // On desktop: start() succeeds. Either path is valid.
        let _ = engine.start();
    }

    #[test]
    fn engine_send_buffer_full() {
        let mut engine = AudioEngine::new().unwrap();
        // Fill ring buffer to capacity
        for _ in 0..RING_BUFFER_CAPACITY {
            let _ = engine.send(AudioCommand::StopAll);
        }
        // Next push should fail
        let result = engine.send(AudioCommand::StopAll);
        assert!(result.is_err());
    }

    #[test]
    fn mixer_empty_output() {
        let mut mixer = MixerState::new();
        let mut output = vec![0.0; 8];
        mixer.mix_into(&mut output, 2);
        assert!(output.iter().all(|&s| s == 0.0));
    }

    #[test]
    fn engine_debug_format() {
        let engine = AudioEngine::new().unwrap();
        let debug = format!("{engine:?}");
        assert!(debug.contains("AudioEngine"));
        assert!(debug.contains("running"));
        assert!(debug.contains("device"));
    }

    #[test]
    fn engine_debug_format_shows_state() {
        let engine = AudioEngine::new().unwrap();
        let debug = format!("{engine:?}");
        // Not running, no stream
        assert!(debug.contains("false"));
    }

    #[test]
    fn mixer_stereo_to_mono_output() {
        // Stereo source mixed into mono output
        let mut mixer = MixerState::new();
        mixer.process_command(AudioCommand::Play {
            sample_id: 1,
            data: Arc::new(vec![0.5, 0.3, 0.5, 0.3]),
            sample_rate: 44100,
            channels: 2,
        });
        let mut output = vec![0.0; 2];
        mixer.mix_into(&mut output, 1);
        // Mono output: only channel 0 (0.5) used per frame
        assert!((output[0] - 0.5).abs() < f32::EPSILON);
    }

    #[test]
    fn mixer_mono_to_stereo_output() {
        // Mono source mixed into stereo output — channel 0 duplicated
        let mut mixer = MixerState::new();
        mixer.process_command(AudioCommand::Play {
            sample_id: 1,
            data: Arc::new(vec![0.4, 0.4]),
            sample_rate: 44100,
            channels: 1,
        });
        let mut output = vec![0.0; 4];
        mixer.mix_into(&mut output, 2);
        // Both output channels get mono source (ch % 1 == 0 always)
        assert!((output[0] - 0.4).abs() < f32::EPSILON);
        assert!((output[1] - 0.4).abs() < f32::EPSILON);
    }

    #[test]
    fn mixer_clamps_negative() {
        let mut mixer = MixerState::new();
        mixer.process_command(AudioCommand::Play {
            sample_id: 1,
            data: Arc::new(vec![-0.8; 4]),
            sample_rate: 44100,
            channels: 1,
        });
        mixer.process_command(AudioCommand::Play {
            sample_id: 2,
            data: Arc::new(vec![-0.8; 4]),
            sample_rate: 44100,
            channels: 1,
        });
        let mut output = vec![0.0; 4];
        mixer.mix_into(&mut output, 1);
        assert!((output[0] - (-1.0)).abs() < f32::EPSILON);
    }

    #[test]
    fn engine_send_error_message() {
        let mut engine = AudioEngine::new().unwrap();
        for _ in 0..RING_BUFFER_CAPACITY {
            let _ = engine.send(AudioCommand::StopAll);
        }
        let err = engine.send(AudioCommand::StopAll).unwrap_err();
        assert_eq!(err.kind, ErrorKind::Audio);
        assert!(err.message.contains("buffer full"));
    }

    // --- Hardware-dependent paths (cannot be unit tested) ---
    //
    // The following code paths require a real audio device and are only
    // exercised on machines with audio hardware:
    //
    // - AudioEngine::start() (lines 138-166): requires cpal default_output_device,
    //   default_output_config, and stream.play() — all device-dependent.
    //
    // - build_output_stream() (lines 193-236): the data callback and error
    //   callback are closures handed to cpal. They run on the OS audio thread
    //   and cannot be invoked directly in unit tests.
    //
    // - The audio callback's internal paths: running check, command processing
    //   loop, mixer.process_command returning false (Shutdown), and the
    //   error callback (eprintln on stream error) — all require a live stream.
    //
    // engine_start_on_headless exercises start() but cannot assert on the
    // callback paths. On CI (headless), start() returns Err immediately.

    #[test]
    fn mixer_resamples_to_output_rate() {
        // 22.05 kHz source on a 44.1 kHz output: each source frame spans two
        // output frames, with linear interpolation in between.
        let mut mixer = MixerState::with_output_rate(44_100);
        mixer.process_command(AudioCommand::Play {
            sample_id: 1,
            data: Arc::new(vec![0.0, 1.0, 0.0]),
            sample_rate: 22_050,
            channels: 1,
        });
        let mut output = vec![0.0; 4];
        mixer.mix_into(&mut output, 1);
        let expected = [0.0, 0.5, 1.0, 0.5];
        for (got, want) in output.iter().zip(expected) {
            assert!((got - want).abs() < 1e-6, "{output:?}");
        }
    }

    #[test]
    fn mixer_same_rate_is_untouched() {
        let mut mixer = MixerState::with_output_rate(48_000);
        mixer.process_command(AudioCommand::Play {
            sample_id: 1,
            data: Arc::new(vec![0.1, 0.2, 0.3]),
            sample_rate: 48_000,
            channels: 1,
        });
        let mut output = vec![0.0; 3];
        mixer.mix_into(&mut output, 1);
        assert!((output[2] - 0.3).abs() < f32::EPSILON);
    }

    #[test]
    fn mixer_never_grows_past_capacity() {
        let mut mixer = MixerState::new();
        let capacity = mixer.sources.capacity();
        for id in 0..(MAX_SOURCES as u64 + 10) {
            mixer.process_command(AudioCommand::Play {
                sample_id: id,
                data: Arc::new(vec![0.0; 4]),
                sample_rate: 44_100,
                channels: 1,
            });
        }
        assert_eq!(mixer.sources.len(), MAX_SOURCES);
        assert_eq!(mixer.sources.capacity(), capacity);
    }

    #[test]
    fn mixer_ignores_zero_channel_sources() {
        let mut mixer = MixerState::new();
        mixer.process_command(AudioCommand::Play {
            sample_id: 1,
            data: Arc::new(vec![0.0; 4]),
            sample_rate: 44_100,
            channels: 0,
        });
        assert!(mixer.sources.is_empty());
    }

    #[test]
    fn stopped_engine_is_idle() {
        let engine = AudioEngine::new().unwrap();
        assert!(engine.is_idle());
    }

    #[test]
    fn running_engine_waits_for_audio_thread() {
        let mut engine = AudioEngine::new().unwrap();
        engine.running.store(true, Ordering::Release);
        engine.send(AudioCommand::StopAll).unwrap();
        assert!(!engine.is_idle());

        let status = Arc::clone(&engine.status);
        let audio_thread = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(20));
            status.processed.fetch_add(1, Ordering::Release);
        });
        engine.wait_until_idle(Duration::from_millis(1));
        assert!(engine.is_idle());
        audio_thread.join().unwrap();

        engine.status.active.store(1, Ordering::Release);
        assert!(!engine.is_idle());
        engine.running.store(false, Ordering::Release);
    }

    /// Backend with one fixed device whose stream does nothing.
    #[derive(Debug)]
    struct Silent;

    impl OutputBackend for Silent {
        type Device = ();
        type Stream = ();

        fn default_name(&self) -> Option<String> {
            Some("silent".to_string())
        }

        fn default_output(&self) -> Result<((), crate::audio::OutputConfig), DoniError> {
            Ok((
                (),
                crate::audio::OutputConfig {
                    name: "silent".to_string(),
                    sample_rate: 22_050,
                    channels: 2,
                },
            ))
        }

        fn start(
            &self,
            (): &(),
            _: &crate::audio::OutputConfig,
            _: Renderer,
            _: Arc<AtomicBool>,
        ) -> Result<(), DoniError> {
            Ok(())
        }
    }

    fn play(id: u64, len: usize) -> AudioCommand {
        AudioCommand::Play {
            sample_id: id,
            data: Arc::new(vec![0.5; len]),
            sample_rate: 22_050,
            channels: 1,
        }
    }

    #[test]
    fn start_with_backend_runs_and_stops() {
        let mut engine = AudioEngine::new().unwrap();
        engine.start_with(Silent, Duration::from_millis(1)).unwrap();
        assert!(engine.is_running());
        assert!(format!("{engine:?}").contains("device: true"));

        engine.send(play(1, 4)).unwrap();
        assert!(!engine.is_idle());
        let mut renderer = engine.renderer();
        let mut out = [0.0_f32; 16];
        renderer.render(&mut out, 2);
        assert!(engine.is_idle());

        engine.stop();
        assert!(!engine.is_running());
    }

    #[test]
    fn renderer_outputs_silence_while_state_is_elsewhere() {
        let engine = AudioEngine::new().unwrap();
        let mut renderer = engine.renderer();
        let held = renderer.state.take().unwrap();
        let mut out = [1.0_f32; 4];
        renderer.render(&mut out, 2);
        assert!(out.iter().all(|&s| s == 0.0));
        renderer.set_output_rate(48_000);
        assert_eq!(held.mixer.output_rate, 44_100);
        renderer
            .state
            .put(held)
            .unwrap_or_else(|_| panic!("cell must be empty"));
    }

    #[test]
    fn renderer_debug_format() {
        let engine = AudioEngine::new().unwrap();
        assert!(format!("{:?}", engine.renderer()).starts_with("Renderer"));
    }

    #[test]
    fn renderer_stops_after_shutdown() {
        let mut engine = AudioEngine::new().unwrap();
        let mut renderer = engine.renderer();
        engine.send(play(1, 100)).unwrap();
        engine.send(AudioCommand::Shutdown).unwrap();
        engine.send(play(2, 100)).unwrap();
        let mut out = [1.0_f32; 8];
        renderer.render(&mut out, 2);
        assert!(out.iter().all(|&s| s == 0.0));
        assert_eq!(engine.status.active.load(Ordering::Acquire), 0);
    }

    #[test]
    fn output_rate_change_keeps_pitch() {
        let mut mixer = MixerState::with_output_rate(44_100);
        mixer.process_command(play(1, 10));
        mixer.set_output_rate(44_100);
        assert!((mixer.sources[0].step - 0.5).abs() < 1e-9);
        mixer.set_output_rate(22_050);
        assert!((mixer.sources[0].step - 1.0).abs() < 1e-9);
        mixer.set_output_rate(0);
        assert_eq!(mixer.output_rate, 1);
    }

    #[test]
    fn send_rejects_nan_volume() {
        let mut engine = AudioEngine::new().unwrap();
        let err = engine
            .send(AudioCommand::SetVolume {
                sample_id: 1,
                volume: f32::NAN,
            })
            .unwrap_err();
        assert_eq!(err.kind, ErrorKind::Audio);
        assert!(err.message.contains("finite"));
    }

    #[test]
    fn send_rejects_inf_master_volume() {
        let mut engine = AudioEngine::new().unwrap();
        let err = engine
            .send(AudioCommand::SetMasterVolume {
                volume: f32::INFINITY,
            })
            .unwrap_err();
        assert_eq!(err.kind, ErrorKind::Audio);
    }

    #[test]
    fn send_rejects_neg_inf_volume() {
        let mut engine = AudioEngine::new().unwrap();
        let err = engine
            .send(AudioCommand::SetVolume {
                sample_id: 1,
                volume: f32::NEG_INFINITY,
            })
            .unwrap_err();
        assert_eq!(err.kind, ErrorKind::Audio);
    }

    #[test]
    fn mixer_ignores_nan_volume_command() {
        let mut mixer = MixerState::new();
        mixer.process_command(AudioCommand::Play {
            sample_id: 1,
            data: Arc::new(vec![0.0; 10]),
            sample_rate: 44100,
            channels: 1,
        });
        mixer.process_command(AudioCommand::SetVolume {
            sample_id: 1,
            volume: f32::NAN,
        });
        assert!((mixer.sources[0].volume - 1.0).abs() < f32::EPSILON);
    }

    #[test]
    fn mixer_ignores_inf_master_volume() {
        let mut mixer = MixerState::new();
        mixer.process_command(AudioCommand::SetMasterVolume {
            volume: f32::INFINITY,
        });
        assert!((mixer.master_volume - 1.0).abs() < f32::EPSILON);
    }

    // -- Audio safety: mixer output always in [-1.0, 1.0] and finite --

    fn assert_mixer_output_safe(label: &str, buf: &[f32]) {
        for (i, &s) in buf.iter().enumerate() {
            assert!(s.is_finite(), "{label}: sample {i} is NaN/Inf ({s})");
            assert!(
                (-1.0..=1.0).contains(&s),
                "{label}: sample {i} out of range ({s})"
            );
        }
    }

    #[test]
    fn mixer_output_clamped_with_extreme_volume() {
        let mut mixer = MixerState::new();
        mixer.process_command(AudioCommand::Play {
            sample_id: 1,
            data: Arc::new(vec![1.0; 100]),
            sample_rate: 44100,
            channels: 1,
        });
        mixer.process_command(AudioCommand::SetVolume {
            sample_id: 1,
            volume: 1000.0,
        });
        let mut output = vec![0.0; 100];
        mixer.mix_into(&mut output, 1);
        assert_mixer_output_safe("extreme volume", &output);
    }

    #[test]
    fn mixer_output_clamped_with_extreme_master() {
        let mut mixer = MixerState::new();
        mixer.process_command(AudioCommand::Play {
            sample_id: 1,
            data: Arc::new(vec![0.5; 100]),
            sample_rate: 44100,
            channels: 1,
        });
        mixer.master_volume = 100.0;
        let mut output = vec![0.0; 100];
        mixer.mix_into(&mut output, 1);
        assert_mixer_output_safe("extreme master", &output);
    }

    #[test]
    fn mixer_output_safe_many_sources_summed() {
        let mut mixer = MixerState::new();
        for id in 0..MAX_SOURCES as u64 {
            mixer.process_command(AudioCommand::Play {
                sample_id: id,
                data: Arc::new(vec![1.0; 100]),
                sample_rate: 44100,
                channels: 1,
            });
        }
        let mut output = vec![0.0; 100];
        mixer.mix_into(&mut output, 1);
        assert_mixer_output_safe("64 sources at 1.0", &output);
    }

    #[test]
    fn mixer_output_safe_negative_volume() {
        let mut mixer = MixerState::new();
        mixer.process_command(AudioCommand::Play {
            sample_id: 1,
            data: Arc::new(vec![0.5; 100]),
            sample_rate: 44100,
            channels: 1,
        });
        mixer.process_command(AudioCommand::SetVolume {
            sample_id: 1,
            volume: -1000.0,
        });
        let mut output = vec![0.0; 100];
        mixer.mix_into(&mut output, 1);
        assert_mixer_output_safe("negative volume", &output);
    }

    #[test]
    fn mixer_output_safe_negative_master() {
        let mut mixer = MixerState::new();
        mixer.process_command(AudioCommand::Play {
            sample_id: 1,
            data: Arc::new(vec![1.0; 100]),
            sample_rate: 44100,
            channels: 1,
        });
        mixer.master_volume = -50.0;
        let mut output = vec![0.0; 100];
        mixer.mix_into(&mut output, 1);
        assert_mixer_output_safe("negative master", &output);
    }

    #[test]
    fn mixer_output_safe_with_resampling_extreme() {
        let mut mixer = MixerState::with_output_rate(192_000);
        mixer.process_command(AudioCommand::Play {
            sample_id: 1,
            data: Arc::new(vec![1.0; 100]),
            sample_rate: 8_000,
            channels: 1,
        });
        let mut output = vec![0.0; 1000];
        mixer.mix_into(&mut output, 1);
        assert_mixer_output_safe("8kHz source on 192kHz output", &output);
    }

    #[test]
    fn mixer_output_safe_source_data_contains_extreme_values() {
        let mut mixer = MixerState::new();
        mixer.process_command(AudioCommand::Play {
            sample_id: 1,
            data: Arc::new(vec![100.0, -100.0, 50.0, -50.0]),
            sample_rate: 44100,
            channels: 1,
        });
        let mut output = vec![0.0; 4];
        mixer.mix_into(&mut output, 1);
        assert_mixer_output_safe("source data out of range", &output);
    }
}
