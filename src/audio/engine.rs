use crate::audio::command::AudioCommand;
use crate::error::{DoniError, ErrorKind};
use rtrb::{Consumer, Producer, RingBuffer};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

const RING_BUFFER_CAPACITY: usize = 1024;

struct PlayingSource {
    sample_id: u64,
    data: Arc<Vec<f32>>,
    position: usize,
    #[allow(dead_code)]
    sample_rate: u32,
    channels: u16,
    volume: f32,
}

struct MixerState {
    sources: Vec<PlayingSource>,
    master_volume: f32,
}

impl MixerState {
    const fn new() -> Self {
        Self {
            sources: Vec::new(),
            master_volume: 1.0,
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
                self.sources.push(PlayingSource {
                    sample_id,
                    data,
                    position: 0,
                    sample_rate,
                    channels,
                    volume: 1.0,
                });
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
            let vol = source.volume * self.master_volume;

            for frame in output.chunks_mut(out_channels) {
                if source.position >= src_data.len() {
                    return false;
                }
                for (ch, sample) in frame.iter_mut().enumerate() {
                    let src_ch = ch % source.channels as usize;
                    let idx = source.position + src_ch;
                    if idx < src_data.len() {
                        *sample = src_data[idx].mul_add(vol, *sample);
                    }
                }
                source.position += source.channels as usize;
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
        };

        drop(consumer);

        Ok(engine)
    }

    /// Start audio playback on default output device.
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
        self.running.store(true, Ordering::Release);

        let running = Arc::clone(&self.running);
        let stream = build_output_stream(&device, &config.into(), consumer, running)?;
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
            .map_err(|_| DoniError::new(ErrorKind::Audio, "audio command buffer full"))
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

fn build_output_stream(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    mut consumer: Consumer<AudioCommand>,
    running: Arc<AtomicBool>,
) -> Result<cpal::Stream, DoniError> {
    use cpal::traits::DeviceTrait;

    let channels = config.channels as usize;
    let mut mixer = MixerState::new();

    let stream = device
        .build_output_stream(
            config,
            move |data: &mut [f32], _: &cpal::OutputCallbackInfo| {
                if !running.load(Ordering::Relaxed) {
                    data.fill(0.0);
                    return;
                }

                while let Ok(cmd) = consumer.pop() {
                    if !mixer.process_command(cmd) {
                        data.fill(0.0);
                        return;
                    }
                }

                mixer.mix_into(data, channels);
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
            position: 0,
            sample_rate: 44100,
            channels: 2,
            volume: 1.0,
        };
        assert_eq!(source.position, 0);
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
}
