use crate::error::{DoniError, ErrorKind};
use std::path::Path;
use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::DecoderOptions;
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;

#[derive(Debug, Clone)]
pub struct Sample {
    pub data: Vec<f32>,
    pub sample_rate: u32,
    pub channels: u16,
    pub duration_secs: f64,
}

#[derive(Debug)]
pub struct SampleLoader;

impl SampleLoader {
    /// Load audio file from path. Supports WAV, MP3, FLAC, OGG, and more via symphonia.
    pub fn load(path: &Path) -> Result<Sample, DoniError> {
        let file = std::fs::File::open(path).map_err(|e| {
            DoniError::new(
                ErrorKind::SampleLoad,
                format!("cannot open file '{}': {e}", path.display()),
            )
        })?;

        let mss = MediaSourceStream::new(
            Box::new(file),
            symphonia::core::io::MediaSourceStreamOptions::default(),
        );

        let mut hint = Hint::new();
        if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
            hint.with_extension(ext);
        }

        let probed = symphonia::default::get_probe()
            .format(
                &hint,
                mss,
                &FormatOptions::default(),
                &MetadataOptions::default(),
            )
            .map_err(|e| {
                DoniError::new(
                    ErrorKind::SampleLoad,
                    format!("unsupported audio format '{}': {e}", path.display()),
                )
            })?;

        let mut format = probed.format;

        let track = format.default_track().ok_or_else(|| {
            DoniError::new(ErrorKind::SampleLoad, "no audio tracks found in file")
        })?;

        let sample_rate = track
            .codec_params
            .sample_rate
            .ok_or_else(|| DoniError::new(ErrorKind::SampleLoad, "unknown sample rate"))?;

        let channels = track.codec_params.channels.map_or(1, |c| c.count() as u16);

        let track_id = track.id;

        let mut decoder = symphonia::default::get_codecs()
            .make(&track.codec_params, &DecoderOptions::default())
            .map_err(|e| {
                DoniError::new(
                    ErrorKind::SampleLoad,
                    format!("failed to create decoder: {e}"),
                )
            })?;

        let mut all_samples: Vec<f32> = Vec::new();

        loop {
            let packet = match format.next_packet() {
                Ok(packet) => packet,
                Err(symphonia::core::errors::Error::IoError(ref e))
                    if e.kind() == std::io::ErrorKind::UnexpectedEof =>
                {
                    break;
                }
                Err(e) => {
                    return Err(DoniError::new(
                        ErrorKind::SampleLoad,
                        format!("error reading packet: {e}"),
                    ));
                }
            };

            if packet.track_id() != track_id {
                continue;
            }

            let decoded = decoder
                .decode(&packet)
                .map_err(|e| DoniError::new(ErrorKind::SampleLoad, format!("decode error: {e}")))?;

            let spec = *decoded.spec();
            let mut sample_buf = SampleBuffer::<f32>::new(decoded.capacity() as u64, spec);
            sample_buf.copy_interleaved_ref(decoded);
            all_samples.extend_from_slice(sample_buf.samples());
        }

        let total_frames = if channels > 0 {
            all_samples.len() / channels as usize
        } else {
            0
        };
        let duration_secs = if sample_rate > 0 {
            total_frames as f64 / f64::from(sample_rate)
        } else {
            0.0
        };

        Ok(Sample {
            data: all_samples,
            sample_rate,
            channels,
            duration_secs,
        })
    }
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
    fn create_test_wav(path: &Path, sample_rate: u32, channels: u16, duration_secs: f32) {
        let spec = hound::WavSpec {
            channels,
            sample_rate,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut writer = hound::WavWriter::create(path, spec).unwrap();
        let num_samples = (sample_rate as f32 * duration_secs) as usize;
        for i in 0..num_samples * channels as usize {
            let t = i as f32 / sample_rate as f32;
            let sample = (t * 440.0 * 2.0 * std::f32::consts::PI).sin();
            let amplitude = (sample * f32::from(i16::MAX)) as i16;
            writer.write_sample(amplitude).unwrap();
        }
        writer.finalize().unwrap();
    }

    #[test]
    fn load_nonexistent_file_returns_error() {
        let result = SampleLoader::load(Path::new("/nonexistent/file.wav"));
        assert!(result.is_err());
        let err = result.unwrap_err();
        assert_eq!(err.kind, ErrorKind::SampleLoad);
    }

    #[test]
    fn load_wav_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("test.wav");
        create_test_wav(&path, 44100, 2, 0.5);

        let sample = SampleLoader::load(&path).unwrap();
        assert_eq!(sample.sample_rate, 44100);
        assert_eq!(sample.channels, 2);
        assert!((sample.duration_secs - 0.5).abs() < 0.01);
        assert_ne!(sample.data.len(), 0);
    }

    #[test]
    fn load_mono_wav() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("mono.wav");
        create_test_wav(&path, 22050, 1, 1.0);

        let sample = SampleLoader::load(&path).unwrap();
        assert_eq!(sample.channels, 1);
        assert_eq!(sample.sample_rate, 22050);
        assert!((sample.duration_secs - 1.0).abs() < 0.01);
    }

    #[test]
    fn load_invalid_file_returns_error() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("invalid.wav");
        std::fs::write(&path, b"not audio data").unwrap();

        let result = SampleLoader::load(&path);
        assert!(result.is_err());
    }

    #[test]
    fn sample_data_contains_valid_floats() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("valid.wav");
        create_test_wav(&path, 44100, 1, 0.1);

        let sample = SampleLoader::load(&path).unwrap();
        for &s in &sample.data {
            assert!(s.is_finite());
            assert!((-1.0..=1.0).contains(&s));
        }
    }
}
