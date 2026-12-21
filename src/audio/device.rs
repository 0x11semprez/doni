//! Manages the system audio output device and follows device changes.
//!
//! A dedicated thread owns the cpal stream because cpal streams cannot safely
//! move between threads on every platform. This thread polls the default
//! output device every [`POLL_INTERVAL`] and reopens the stream when the
//! default changes (e.g. headphones plugged in) or when the existing stream
//! reports that its device disconnected. Audio playback survives device
//! switches because the mixer state lives in the [`Renderer`], not in the
//! stream itself.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::thread::{self, JoinHandle};
use std::time::Duration;

use super::engine::Renderer;
use crate::error::{DoniError, ErrorKind};

/// How often the device thread checks the default output device.
pub const POLL_INTERVAL: Duration = Duration::from_millis(250);

/// Format of the device a stream is opened on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutputConfig {
    /// Device name, used to notice when the default device changes.
    pub name: String,
    /// Frames per second the device plays.
    pub sample_rate: u32,
    /// Interleaved output channels.
    pub channels: u16,
}

/// Access to the platform audio system.
pub trait OutputBackend: Send + 'static {
    /// Handle to an output device.
    type Device;
    /// A running output stream. Dropping it stops playback.
    type Stream;

    /// Name of the current default output device, if there is one.
    fn default_name(&self) -> Option<String>;

    /// The current default output device and its preferred format.
    fn default_output(&self) -> Result<(Self::Device, OutputConfig), DoniError>;

    /// Start a stream on `device` that fills buffers with `renderer`.
    /// The stream sets `failed` if its device goes away.
    fn start(
        &self,
        device: &Self::Device,
        config: &OutputConfig,
        renderer: Renderer,
        failed: Arc<AtomicBool>,
    ) -> Result<Self::Stream, DoniError>;
}

/// Closure signature for the device thread body. Receives a stop flag
/// (set to true when the thread should exit) and a one-shot channel to
/// report whether the first stream opened successfully.
type ThreadBody = dyn FnOnce(&AtomicBool, mpsc::Sender<Result<(), DoniError>>) + Send;

/// Handle to the background thread that owns the cpal output stream.
/// Call [`stop`](DeviceThread::stop) to shut down playback and join the thread.
#[derive(Debug)]
pub struct DeviceThread {
    stop: Arc<AtomicBool>,
    handle: JoinHandle<()>,
}

impl DeviceThread {
    /// Open the default output device and keep following it.
    ///
    /// Returns once the first stream is playing, or with the error if no
    /// device could be opened.
    pub fn spawn<B: OutputBackend>(
        backend: B,
        renderer: Renderer,
        poll: Duration,
    ) -> Result<Self, DoniError> {
        Self::spawn_body(Box::new(move |stop, ready| {
            follow_default(&backend, &renderer, stop, poll, ready);
        }))
    }

    /// Run `body` on a new thread and wait for its first report.
    fn spawn_body(body: Box<ThreadBody>) -> Result<Self, DoniError> {
        let stop = Arc::new(AtomicBool::new(false));
        let (ready_tx, ready_rx) = mpsc::channel();
        let thread_stop = Arc::clone(&stop);
        let spawned = thread::Builder::new()
            .name("doni-audio-device".to_string())
            .spawn(move || body(&thread_stop, ready_tx));
        let handle = spawned.map_err(spawn_error)?;

        // The thread always sends one result before exiting. A closed
        // channel means the thread panicked before it could report.
        let started = match ready_rx.recv() {
            Ok(Ok(())) => return Ok(Self { stop, handle }),
            Ok(Err(e)) => e,
            Err(_) => audio_error("audio device thread stopped unexpectedly"),
        };
        let _ = handle.join();
        Err(started)
    }

    /// Stop the stream and wait for the thread to exit.
    pub fn stop(self) {
        self.stop.store(true, Ordering::Release);
        self.handle.thread().unpark();
        let _ = self.handle.join();
    }
}

#[allow(clippy::needless_pass_by_value)] // Shaped for `map_err`.
fn spawn_error(e: std::io::Error) -> DoniError {
    audio_error(format!("cannot start audio device thread: {e}"))
}

fn audio_error(message: impl Into<String>) -> DoniError {
    DoniError::new(ErrorKind::Audio, message)
}

/// Main loop of the device thread. Opens the default output device, streams
/// audio through it, and reopens when the device changes or disconnects.
/// If no device is available after startup, waits and retries.
fn follow_default<B: OutputBackend>(
    backend: &B,
    renderer: &Renderer,
    stop: &AtomicBool,
    poll: Duration,
    ready: mpsc::Sender<Result<(), DoniError>>,
) {
    let mut ready = Some(ready);
    while !stop.load(Ordering::Acquire) {
        match open(backend, renderer) {
            Ok((stream, name, failed)) => {
                if let Some(tx) = ready.take() {
                    let _ = tx.send(Ok(()));
                }
                while !stop.load(Ordering::Acquire)
                    && !needs_reopen(&name, backend.default_name().as_deref(), &failed)
                {
                    thread::park_timeout(poll);
                }
                // Dropping the stream stops the cpal callback. The mixer
                // state stays in the Renderer (shared via Arc<Mutex>),
                // so the next stream picks up where this one left off.
                drop(stream);
            }
            Err(e) => {
                if let Some(tx) = ready.take() {
                    let _ = tx.send(Err(e));
                    return;
                }
                // Device disappeared after initial startup succeeded.
                // Sleep and try again next poll cycle.
                thread::park_timeout(poll);
            }
        }
    }
}

/// Open the default output device. Sets the renderer's output sample rate
/// to match the device so it can resample if needed.
fn open<B: OutputBackend>(
    backend: &B,
    renderer: &Renderer,
) -> Result<(B::Stream, String, Arc<AtomicBool>), DoniError> {
    let (device, config) = backend.default_output()?;
    renderer.set_output_rate(config.sample_rate);
    let failed = Arc::new(AtomicBool::new(false));
    let stream = backend.start(&device, &config, renderer.clone(), Arc::clone(&failed))?;
    Ok((stream, config.name, failed))
}

/// Check whether the current stream needs to be reopened. Returns true if
/// the default device name changed, there is no default device, or the
/// stream's error callback set the `failed` flag (device disconnected).
fn needs_reopen(current: &str, default: Option<&str>, failed: &AtomicBool) -> bool {
    failed.load(Ordering::Acquire) || default != Some(current)
}

/// Production backend that wraps cpal's default host. Used in the real
/// binary; tests substitute a fake backend instead.
#[derive(Debug, Clone, Copy, Default)]
pub struct CpalBackend;

impl OutputBackend for CpalBackend {
    type Device = cpal::Device;
    type Stream = cpal::Stream;

    #[cfg_attr(coverage_nightly, coverage(off))]
    fn default_name(&self) -> Option<String> {
        use cpal::traits::{DeviceTrait, HostTrait};
        cpal::default_host().default_output_device()?.name().ok()
    }

    #[cfg_attr(coverage_nightly, coverage(off))]
    fn default_output(&self) -> Result<(Self::Device, OutputConfig), DoniError> {
        use cpal::traits::{DeviceTrait, HostTrait};

        let device = cpal::default_host()
            .default_output_device()
            .ok_or_else(|| audio_error("no output audio device found"))?;
        let config = device
            .default_output_config()
            .map_err(|e| audio_error(format!("failed to get audio config: {e}")))?;
        let name = device.name().unwrap_or_default();
        let config = OutputConfig {
            name,
            sample_rate: config.sample_rate().0,
            channels: config.channels(),
        };
        Ok((device, config))
    }

    #[cfg_attr(coverage_nightly, coverage(off))]
    fn start(
        &self,
        device: &Self::Device,
        config: &OutputConfig,
        mut renderer: Renderer,
        failed: Arc<AtomicBool>,
    ) -> Result<Self::Stream, DoniError> {
        use cpal::traits::{DeviceTrait, StreamTrait};

        let channels = usize::from(config.channels);
        let stream_config = cpal::StreamConfig {
            channels: config.channels,
            sample_rate: cpal::SampleRate(config.sample_rate),
            buffer_size: cpal::BufferSize::Default,
        };
        let stream = device
            .build_output_stream(
                &stream_config,
                move |data: &mut [f32], _: &cpal::OutputCallbackInfo| {
                    renderer.render(data, channels);
                },
                #[allow(clippy::print_stderr)]
                move |err| {
                    if matches!(err, cpal::StreamError::DeviceNotAvailable) {
                        failed.store(true, Ordering::Release);
                    } else {
                        eprintln!("audio stream error: {err}");
                    }
                },
                None,
            )
            .map_err(|e| audio_error(format!("failed to build output stream: {e}")))?;
        stream
            .play()
            .map_err(|e| audio_error(format!("failed to start audio stream: {e}")))?;
        Ok(stream)
    }
}

#[cfg(test)]
#[cfg_attr(coverage_nightly, coverage(off))]
#[allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::significant_drop_tightening
)]
mod tests {
    use super::*;
    use crate::audio::AudioCommand;
    use crate::audio::engine::AudioEngine;
    use std::sync::Mutex;
    use std::time::Instant;

    const FAST: Duration = Duration::from_millis(2);

    /// What the fake audio system looks like right now.
    #[derive(Debug, Default)]
    struct World {
        default: Option<OutputConfig>,
        start_error: bool,
        /// Streams opened so far, by device name.
        opened: Vec<String>,
        /// Streams currently alive.
        live: usize,
        /// `failed` flag and renderer of the latest stream.
        latest: Option<(Arc<AtomicBool>, Renderer)>,
    }

    #[derive(Debug, Clone, Default)]
    struct Fake(Arc<Mutex<World>>);

    struct FakeStream(Arc<Mutex<World>>);

    impl Drop for FakeStream {
        fn drop(&mut self) {
            self.0.lock().unwrap().live -= 1;
        }
    }

    impl Fake {
        fn with_default(name: &str, rate: u32) -> Self {
            let fake = Self::default();
            fake.set_default(Some((name, rate)));
            fake
        }

        fn set_default(&self, device: Option<(&str, u32)>) {
            self.0.lock().unwrap().default = device.map(|(name, sample_rate)| OutputConfig {
                name: name.to_string(),
                sample_rate,
                channels: 2,
            });
        }

        fn world(&self) -> std::sync::MutexGuard<'_, World> {
            self.0.lock().unwrap()
        }

        /// Wait until `check` holds, or fail after a second.
        fn wait_for(&self, what: &str, check: impl Fn(&World) -> bool) {
            let deadline = Instant::now() + Duration::from_secs(1);
            while !check(&self.world()) {
                assert!(Instant::now() < deadline, "timed out waiting for {what}");
                thread::sleep(FAST);
            }
        }
    }

    impl OutputBackend for Fake {
        type Device = OutputConfig;
        type Stream = FakeStream;

        fn default_name(&self) -> Option<String> {
            self.world().default.as_ref().map(|c| c.name.clone())
        }

        fn default_output(&self) -> Result<(OutputConfig, OutputConfig), DoniError> {
            let config = self
                .world()
                .default
                .clone()
                .ok_or_else(|| audio_error("no output audio device found"))?;
            Ok((config.clone(), config))
        }

        fn start(
            &self,
            device: &OutputConfig,
            _config: &OutputConfig,
            renderer: Renderer,
            failed: Arc<AtomicBool>,
        ) -> Result<FakeStream, DoniError> {
            let mut world = self.world();
            if world.start_error {
                return Err(audio_error("device busy"));
            }
            world.opened.push(device.name.clone());
            world.live += 1;
            world.latest = Some((failed, renderer));
            Ok(FakeStream(Arc::clone(&self.0)))
        }
    }

    fn renderer() -> (AudioEngine, Renderer) {
        let engine = AudioEngine::new().unwrap();
        let renderer = engine.renderer();
        (engine, renderer)
    }

    #[test]
    fn opens_default_device_and_stops() {
        let fake = Fake::with_default("speakers", 48_000);
        let (_engine, renderer) = renderer();
        let thread = DeviceThread::spawn(fake.clone(), renderer, FAST).unwrap();
        assert_eq!(fake.world().opened, ["speakers"]);
        thread.stop();
        assert_eq!(fake.world().live, 0);
    }

    #[test]
    fn no_device_at_startup_is_an_error() {
        let (_engine, renderer) = renderer();
        let err = DeviceThread::spawn(Fake::default(), renderer, FAST).unwrap_err();
        assert!(err.message.contains("no output audio device"));
    }

    #[test]
    fn start_failure_at_startup_is_an_error() {
        let fake = Fake::with_default("speakers", 48_000);
        fake.world().start_error = true;
        let (_engine, renderer) = renderer();
        let err = DeviceThread::spawn(fake, renderer, FAST).unwrap_err();
        assert!(err.message.contains("device busy"));
    }

    #[test]
    fn follows_new_default_device_and_keeps_sounds() {
        let fake = Fake::with_default("speakers", 44_100);
        let (mut engine, renderer) = renderer();
        let thread = DeviceThread::spawn(fake.clone(), renderer, FAST).unwrap();

        // Start a sound on the speakers.
        engine
            .send(AudioCommand::Play {
                sample_id: 1,
                data: Arc::new(vec![0.25; 44_100]),
                sample_rate: 44_100,
                channels: 1,
            })
            .unwrap();
        let mut out = [0.0_f32; 64];
        fake.world().latest.as_mut().unwrap().1.render(&mut out, 2);
        assert!(out.iter().all(|&s| (s - 0.25).abs() < 1e-6));

        // Plug in headphones at a different rate.
        fake.set_default(Some(("headphones", 48_000)));
        fake.wait_for("headphones stream", |w| w.opened.len() == 2 && w.live == 1);
        assert_eq!(fake.world().opened, ["speakers", "headphones"]);

        // The same sound continues on the new stream.
        let mut out = [0.0_f32; 64];
        fake.world().latest.as_mut().unwrap().1.render(&mut out, 2);
        assert!(out.iter().all(|&s| (s - 0.25).abs() < 1e-6));

        thread.stop();
    }

    #[test]
    fn reopens_when_stream_reports_failure() {
        let fake = Fake::with_default("usb", 48_000);
        let (_engine, renderer) = renderer();
        let thread = DeviceThread::spawn(fake.clone(), renderer, FAST).unwrap();

        let failed = Arc::clone(&fake.world().latest.as_ref().unwrap().0);
        failed.store(true, Ordering::Release);
        fake.wait_for("reopen after failure", |w| w.opened.len() == 2);
        thread.stop();
    }

    #[test]
    fn waits_for_a_device_to_come_back() {
        let fake = Fake::with_default("usb", 48_000);
        let (_engine, renderer) = renderer();
        let thread = DeviceThread::spawn(fake.clone(), renderer, FAST).unwrap();

        // Unplug: no default device for a while, so opening fails.
        fake.set_default(None);
        fake.wait_for("stream closed", |w| w.live == 0);
        thread::sleep(FAST * 5);
        assert_eq!(fake.world().opened.len(), 1);

        fake.set_default(Some(("speakers", 44_100)));
        fake.wait_for("speakers stream", |w| w.live == 1);
        assert_eq!(fake.world().opened, ["usb", "speakers"]);
        thread.stop();
    }

    #[test]
    fn spawn_error_message() {
        let err = spawn_error(std::io::Error::other("out of threads"));
        assert!(err.message.contains("out of threads"));
    }

    #[test]
    fn needs_reopen_rules() {
        let ok = AtomicBool::new(false);
        let failed = AtomicBool::new(true);
        assert!(!needs_reopen("a", Some("a"), &ok));
        assert!(needs_reopen("a", Some("b"), &ok));
        assert!(needs_reopen("a", None, &ok));
        assert!(needs_reopen("a", Some("a"), &failed));
    }

    #[test]
    fn panicking_thread_is_reported() {
        #[derive(Debug)]
        struct Panics;
        impl OutputBackend for Panics {
            type Device = ();
            type Stream = ();
            fn default_name(&self) -> Option<String> {
                None
            }
            fn default_output(&self) -> Result<((), OutputConfig), DoniError> {
                panic!("backend exploded")
            }
            fn start(
                &self,
                (): &(),
                _: &OutputConfig,
                _: Renderer,
                _: Arc<AtomicBool>,
            ) -> Result<(), DoniError> {
                Ok(())
            }
        }
        let (_engine, renderer) = renderer();
        let err = DeviceThread::spawn(Panics, renderer, FAST).unwrap_err();
        assert!(err.message.contains("stopped unexpectedly"));
    }
}
