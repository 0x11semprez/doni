//! Command sink that sends interpreter audio commands to the sound card.

use std::time::Duration;

use crate::audio::{AudioCommand, AudioEngine};
use crate::error::{DoniError, ErrorKind};
use crate::interpreter::CommandSink;

/// How often `wait_until_finished` checks whether playback is over.
const POLL_INTERVAL: Duration = Duration::from_millis(20);

/// Sends audio commands to the default output device.
///
/// The device opens on the first command, so programs that never play a
/// sound do not touch the audio system. If no device can be opened, the
/// error is kept for `device_error` and commands are dropped, so a headless
/// machine still runs the rest of the program.
#[derive(Debug)]
pub struct PlaybackSink {
    engine: Option<AudioEngine>,
    device_error: Option<DoniError>,
    /// Opens the device on first use. Swapped out in tests.
    opener: fn() -> Result<AudioEngine, DoniError>,
}

impl Default for PlaybackSink {
    fn default() -> Self {
        Self {
            engine: None,
            device_error: None,
            opener: open_device,
        }
    }
}

impl PlaybackSink {
    /// Create a sink. Does not open the audio device yet.
    pub fn new() -> Self {
        Self::default()
    }

    /// Create a sink that honours `DONI_NO_AUDIO`.
    ///
    /// When the variable is set to anything but `0` or an empty string, the
    /// sink never opens a device and reports why through `device_error`.
    pub fn from_env() -> Self {
        Self::from_env_value(std::env::var("DONI_NO_AUDIO").ok().as_deref())
    }

    fn from_env_value(value: Option<&str>) -> Self {
        match value {
            Some(v) if !v.is_empty() && v != "0" => Self::disabled("DONI_NO_AUDIO is set"),
            _ => Self::new(),
        }
    }

    /// Create a sink that never opens a device and drops every command.
    pub fn disabled(reason: &str) -> Self {
        Self {
            device_error: Some(DoniError::new(ErrorKind::Audio, reason.to_string())),
            ..Self::default()
        }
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
        match &mut self.engine {
            Some(engine) => Ok(engine),
            slot @ None => Ok(slot.insert((self.opener)()?)),
        }
    }
}

/// Open and start the default output device. Needs real audio hardware.
#[cfg_attr(coverage_nightly, coverage(off))]
fn open_device() -> Result<AudioEngine, DoniError> {
    let mut engine = AudioEngine::new()?;
    engine.start()?;
    Ok(engine)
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
#[cfg_attr(coverage_nightly, coverage(off))]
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
    fn open_sink_forwards_commands() {
        let mut sink = PlaybackSink {
            engine: Some(AudioEngine::new().unwrap()),
            ..PlaybackSink::default()
        };
        assert!(sink.is_open());
        assert!(sink.send(AudioCommand::StopAll).is_ok());
        sink.wait_until_finished();
    }

    #[test]
    fn first_command_opens_the_device() {
        let mut sink = PlaybackSink {
            opener: || AudioEngine::new(),
            ..PlaybackSink::default()
        };
        sink.send(AudioCommand::StopAll).unwrap();
        assert!(sink.is_open());
    }

    #[test]
    fn failed_open_is_remembered_and_commands_dropped() {
        let mut sink = PlaybackSink {
            opener: || Err(DoniError::new(ErrorKind::Audio, "no device")),
            ..PlaybackSink::default()
        };
        sink.send(AudioCommand::StopAll).unwrap();
        assert!(!sink.is_open());
        assert_eq!(sink.device_error().unwrap().message, "no device");
        sink.send(AudioCommand::StopAll).unwrap();
    }

    #[test]
    fn env_value_disables_audio() {
        assert!(
            PlaybackSink::from_env_value(Some("1"))
                .device_error()
                .is_some()
        );
        assert!(
            PlaybackSink::from_env_value(Some("0"))
                .device_error()
                .is_none()
        );
        assert!(
            PlaybackSink::from_env_value(Some(""))
                .device_error()
                .is_none()
        );
        assert!(PlaybackSink::from_env_value(None).device_error().is_none());
    }

    #[test]
    fn unavailable_sink_drops_commands() {
        let mut sink = PlaybackSink::disabled("no output audio device found");
        assert!(sink.send(AudioCommand::StopAll).is_ok());
        assert!(!sink.is_open());
        assert!(sink.device_error().is_some());
    }
}
