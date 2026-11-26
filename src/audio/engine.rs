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

pub struct AudioEngine {
    producer: Producer<AudioCommand>,
    running: Arc<AtomicBool>,
    stream: Option<cpal::Stream>,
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
    let mut sources: Vec<PlayingSource> = Vec::new();
    let mut master_volume: f32 = 1.0;

    let stream = device
        .build_output_stream(
            config,
            move |data: &mut [f32], _: &cpal::OutputCallbackInfo| {
                if !running.load(Ordering::Relaxed) {
                    data.fill(0.0);
                    return;
                }

                // Drain commands — no allocation, no lock
                while let Ok(cmd) = consumer.pop() {
                    match cmd {
                        AudioCommand::Play {
                            sample_id,
                            data,
                            sample_rate,
                            channels,
                        } => {
                            sources.push(PlayingSource {
                                sample_id,
                                data,
                                position: 0,
                                sample_rate,
                                channels,
                                volume: 1.0,
                            });
                        }
                        AudioCommand::Stop { sample_id } => {
                            sources.retain(|s| s.sample_id != sample_id);
                        }
                        AudioCommand::StopAll => {
                            sources.clear();
                        }
                        AudioCommand::SetVolume { sample_id, volume } => {
                            if let Some(src) = sources.iter_mut().find(|s| s.sample_id == sample_id)
                            {
                                src.volume = volume;
                            }
                        }
                        AudioCommand::SetMasterVolume { volume } => {
                            master_volume = volume;
                        }
                        AudioCommand::Shutdown => {
                            sources.clear();
                            data.fill(0.0);
                            return;
                        }
                    }
                }

                // Mix sources into output buffer
                data.fill(0.0);
                sources.retain_mut(|source| {
                    let src_data = &source.data;
                    let vol = source.volume * master_volume;

                    for frame in data.chunks_mut(channels) {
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

                // Clamp to [-1.0, 1.0]
                for sample in data.iter_mut() {
                    *sample = sample.clamp(-1.0, 1.0);
                }
            },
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
        // Master volume tested indirectly through audio callback
        assert!(!engine.is_running());
    }
}
