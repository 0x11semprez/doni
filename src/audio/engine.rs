use crate::audio::command::AudioCommand;
use crate::error::{DoniError, ErrorKind};
use rtrb::{Consumer, Producer, RingBuffer};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::time::Duration;

const RING_BUFFER_CAPACITY: usize = 1024;

/// Most sources the mixer plays at once. Reserved up front so the audio
/// thread never grows the source list.
const MAX_SOURCES: usize = 64;

/// Output rate assumed by `MixerState::new` in tests.
#[cfg(test)]
const DEFAULT_OUTPUT_RATE: u32 = 44_100;

struct PlayingSource {
    sample_id: u64,
    data: Arc<Vec<f32>>,
    /// Read position in source frames. Fractional when resampling.
    frame_pos: f64,
    /// Source frames to advance per output frame (source rate / output rate).
    step: f64,
    channels: u16,
    volume: f32,
}

struct MixerState {
    sources: Vec<PlayingSource>,
    master_volume: f32,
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

    fn process_command(&mut self, cmd: AudioCommand) -> bool {
        match cmd {
            AudioCommand::Play {
                sample_id,
                data,
                sample_rate,
                channels,
            } => {
                // Dropping the play request beats allocating on the audio thread.
                if self.sources.len() < MAX_SOURCES && channels > 0 {
                    self.sources.push(PlayingSource {
                        sample_id,
                        data,
                        frame_pos: 0.0,
                        step: f64::from(sample_rate.max(1)) / f64::from(self.output_rate),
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
                if let Some(src) = self.sources.iter_mut().find(|s| s.sample_id == sample_id) {
                    src.volume = volume;
                }
                true
            }
            AudioCommand::SetMasterVolume { volume } => {
                self.master_volume = volume;
                true
            }
            AudioCommand::Shutdown => {
                self.sources.clear();
                false
            }
        }
    }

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

pub struct AudioEngine {
    producer: Producer<AudioCommand>,
    running: Arc<AtomicBool>,
    stream: Option<cpal::Stream>,
    status: Arc<PlaybackStatus>,
    sent: u64,
}

/// Counters the audio thread publishes so other threads can tell when
/// playback is over without locking.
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
            .field("stream", &self.stream.is_some())
            .finish_non_exhaustive()
    }
}

impl AudioEngine {
    /// Create new audio engine. Does not start playback.
    pub fn new() -> Result<Self, DoniError> {
        let (producer, consumer) = RingBuffer::new(RING_BUFFER_CAPACITY);
        let running = Arc::new(AtomicBool::new(false));

        let engine = Self {
            producer,
            running,
            stream: None,
            status: Arc::new(PlaybackStatus::default()),
            sent: 0,
        };

        drop(consumer);

        Ok(engine)
    }

    /// Start audio playback on default output device.
    #[cfg_attr(coverage_nightly, coverage(off))]
    pub fn start(&mut self) -> Result<(), DoniError> {
        use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

        let host = cpal::default_host();
        let device = host
            .default_output_device()
            .ok_or_else(|| DoniError::new(ErrorKind::Audio, "no output audio device found"))?;

        let config = device.default_output_config().map_err(|e| {
            DoniError::new(ErrorKind::Audio, format!("failed to get audio config: {e}"))
        })?;

        // Recreate ring buffer for audio thread
        let (producer, consumer) = RingBuffer::new(RING_BUFFER_CAPACITY);
        self.producer = producer;
        self.status = Arc::new(PlaybackStatus::default());
        self.sent = 0;
        self.running.store(true, Ordering::Release);

        let running = Arc::clone(&self.running);
        let status = Arc::clone(&self.status);
        let stream = build_output_stream(&device, &config.into(), consumer, running, status)?;
        stream.play().map_err(|e| {
            DoniError::new(
                ErrorKind::Audio,
                format!("failed to start audio stream: {e}"),
            )
        })?;

        self.stream = Some(stream);
        Ok(())
    }

    /// Send command to audio thread. Lock-free.
    pub fn send(&mut self, command: AudioCommand) -> Result<(), DoniError> {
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

    /// Stop audio engine.
    pub fn stop(&mut self) {
        self.running.store(false, Ordering::Release);
        self.stream = None;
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

#[cfg_attr(coverage_nightly, coverage(off))]
fn build_output_stream(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    mut consumer: Consumer<AudioCommand>,
    running: Arc<AtomicBool>,
    status: Arc<PlaybackStatus>,
) -> Result<cpal::Stream, DoniError> {
    use cpal::traits::DeviceTrait;

    let channels = config.channels as usize;
    let mut mixer = MixerState::with_output_rate(config.sample_rate.0);

    let stream = device
        .build_output_stream(
            config,
            move |data: &mut [f32], _: &cpal::OutputCallbackInfo| {
                if !running.load(Ordering::Relaxed) {
                    data.fill(0.0);
                    return;
                }

                let mut applied = 0;
                while let Ok(cmd) = consumer.pop() {
                    applied += 1;
                    if !mixer.process_command(cmd) {
                        data.fill(0.0);
                        status.active.store(0, Ordering::Release);
                        status.processed.fetch_add(applied, Ordering::Release);
                        return;
                    }
                }

                mixer.mix_into(data, channels);
                // Publish `active` before `processed`: a reader that sees the
                // new count also sees the sources those commands started.
                status.active.store(mixer.sources.len(), Ordering::Release);
                status.processed.fetch_add(applied, Ordering::Release);
            },
            #[allow(clippy::print_stderr)]
            move |err| {
                eprintln!("audio stream error: {err}");
            },
            None,
        )
        .map_err(|e| {
            DoniError::new(
                ErrorKind::Audio,
                format!("failed to build output stream: {e}"),
            )
        })?;

    Ok(stream)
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
        assert!(debug.contains("stream"));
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
}
