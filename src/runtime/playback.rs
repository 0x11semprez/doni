//! Command sink that sends interpreter audio commands to the sound card.

use std::time::Duration;

use crate::audio::{AudioCommand, AudioEngine};
use crate::error::DoniError;
use crate::interpreter::CommandSink;

/// How often `wait_until_finished` checks whether playback is over.
const POLL_INTERVAL: Duration = Duration::from_millis(20);

/// Sends audio commands to the default output device.
///
/// The device opens on the first command, so programs that never play a
/// sound do not touch the audio system. If no device can be opened, the
/// error is kept for `device_error` and commands are dropped, so a headless
/// machine still runs the rest of the program.
#[derive(Debug, Default)]
pub struct PlaybackSink {
    engine: Option<AudioEngine>,
    device_error: Option<DoniError>,
}

impl PlaybackSink {
    /// Create a sink. Does not open the audio device yet.
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether the audio device was opened.
    pub const fn is_open(&self) -> bool {
        self.engine.is_some()
    }

    /// Why the audio device could not be opened, if it failed.
    pub const fn device_error(&self) -> Option<&DoniError> {
        self.device_error.as_ref()
    }

    /// Block until every sound sent so far has finished playing.
    /// Returns immediately if nothing was played.
    pub fn wait_until_finished(&self) {
        if let Some(engine) = &self.engine {
            engine.wait_until_idle(POLL_INTERVAL);
        }
    }

    fn open(&mut self) -> Result<&mut AudioEngine, DoniError> {
        if self.engine.is_none() {
            let mut engine = AudioEngine::new()?;
            engine.start()?;
            self.engine = Some(engine);
        }
        // Just ensured above.
        self.engine
            .as_mut()
            .ok_or_else(|| DoniError::new(crate::error::ErrorKind::Audio, "audio engine missing"))
    }
}

impl CommandSink for PlaybackSink {
    fn send(&mut self, command: AudioCommand) -> Result<(), DoniError> {
        if self.device_error.is_some() {
            return Ok(());
        }
        match self.open() {
            Ok(engine) => engine.send(command),
            Err(e) => {
                self.device_error = Some(e);
                Ok(())
            }
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn new_sink_does_not_open_device() {
        let sink = PlaybackSink::new();
        assert!(!sink.is_open());
    }

    #[test]
    fn wait_returns_immediately_without_playback() {
        let sink = PlaybackSink::new();
        let start = std::time::Instant::now();
        sink.wait_until_finished();
        assert!(start.elapsed() < Duration::from_millis(100));
    }

    #[test]
    fn unavailable_sink_drops_commands() {
        let mut sink = PlaybackSink {
            engine: None,
            device_error: Some(DoniError::new(
                crate::error::ErrorKind::Audio,
                "no output audio device found",
            )),
        };
        assert!(sink.send(AudioCommand::StopAll).is_ok());
        assert!(!sink.is_open());
        assert!(sink.device_error().is_some());
    }
}
