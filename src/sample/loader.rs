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

    #[test]
    fn load_file_without_extension() {
        let dir = tempfile::tempdir().unwrap();
        // Create a valid WAV but give it no extension — hits the hint.with_extension skip
        let wav_path = dir.path().join("test.wav");
        create_test_wav(&wav_path, 44100, 1, 0.1);
        let no_ext_path = dir.path().join("audiofile");
        std::fs::copy(&wav_path, &no_ext_path).unwrap();

        // symphonia may or may not probe successfully without extension hint
        let _ = SampleLoader::load(&no_ext_path);
    }

    #[test]
    fn load_truncated_wav_returns_error() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("truncated.wav");
        // Write a valid WAV header but truncate the data section
        create_test_wav(&path, 44100, 1, 1.0);
        let data = std::fs::read(&path).unwrap();
        // Keep header + first few bytes of data, chop rest
        let truncated = &data[..std::cmp::min(60, data.len())];
        std::fs::write(&path, truncated).unwrap();

        // Should either error or return a very short sample
        let result = SampleLoader::load(&path);
        // Either outcome is valid — we just want no panic
        match result {
            Ok(s) => assert!(s.data.len() < 100),
            Err(e) => assert_eq!(e.kind, ErrorKind::SampleLoad),
        }
    }

    #[test]
    fn load_empty_wav() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("empty.wav");
        // Zero-duration WAV: valid header, no samples
        create_test_wav(&path, 44100, 1, 0.0);

        let sample = SampleLoader::load(&path).unwrap();
        assert_eq!(sample.data.len(), 0);
        assert!((sample.duration_secs - 0.0).abs() < f64::EPSILON);
    }

    #[test]
    fn load_error_message_contains_path() {
        let result = SampleLoader::load(Path::new("/no/such/audio.wav"));
        let err = result.unwrap_err();
        assert!(err.message.contains("/no/such/audio.wav"));
    }

    #[test]
    fn load_invalid_format_error_message() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("garbage.wav");
        std::fs::write(&path, b"not audio data at all").unwrap();
        let err = SampleLoader::load(&path).unwrap_err();
        assert_eq!(err.kind, ErrorKind::SampleLoad);
        assert!(
            err.message.contains("unsupported") || err.message.contains("cannot"),
            "error should mention format: {}",
            err.message
        );
    }

    #[test]
    fn sample_clone() {
        let sample = Sample {
            data: vec![0.1, 0.2, 0.3],
            sample_rate: 48000,
            channels: 2,
            duration_secs: 0.5,
        };
        let cloned = sample.clone();
        assert_eq!(cloned.data, sample.data);
        assert_eq!(cloned.sample_rate, sample.sample_rate);
        assert_eq!(cloned.channels, sample.channels);
        assert!((cloned.duration_secs - sample.duration_secs).abs() < f64::EPSILON);
    }

    #[test]
    fn sample_debug_format() {
        let sample = Sample {
            data: vec![0.0],
            sample_rate: 44100,
            channels: 1,
            duration_secs: 0.0,
        };
        let debug = format!("{sample:?}");
        assert!(debug.contains("Sample"));
        assert!(debug.contains("44100"));
    }

    #[test]
    fn sample_loader_debug_format() {
        let loader = SampleLoader;
        let debug = format!("{loader:?}");
        assert!(debug.contains("SampleLoader"));
    }

    #[test]
    fn load_very_short_wav() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("short.wav");
        // Single sample per channel
        let spec = hound::WavSpec {
            channels: 2,
            sample_rate: 44100,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut writer = hound::WavWriter::create(&path, spec).unwrap();
        writer.write_sample(1000_i16).unwrap();
        writer.write_sample(-1000_i16).unwrap();
        writer.finalize().unwrap();

        let sample = SampleLoader::load(&path).unwrap();
        assert_eq!(sample.channels, 2);
        assert_eq!(sample.data.len(), 2);
    }

    #[test]
    fn load_wav_with_corrupted_data_section() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("corrupted.wav");
        // Create valid WAV then corrupt bytes in the data section
        create_test_wav(&path, 44100, 1, 0.5);
        let mut data = std::fs::read(&path).unwrap();
        // Corrupt bytes in the middle of the data section
        // WAV header is ~44 bytes, corrupt well past that
        let end = std::cmp::min(120, data.len());
        if end > 80 {
            for byte in &mut data[80..end] {
                *byte = 0xFF;
            }
        }
        std::fs::write(&path, &data).unwrap();

        // May succeed (PCM is raw bytes) or error — either way, no panic
        let _ = SampleLoader::load(&path);
    }

    #[test]
    fn load_wav_with_mangled_header() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("mangled.wav");
        // Create valid WAV then corrupt the format chunk
        create_test_wav(&path, 44100, 1, 0.1);
        let mut data = std::fs::read(&path).unwrap();
        // Keep RIFF header but mangle the fmt chunk (bytes 12-35)
        if data.len() > 36 {
            // Change format tag to something invalid
            data[20] = 0xFF;
            data[21] = 0xFF;
        }
        std::fs::write(&path, &data).unwrap();

        // Should fail with format or decoder error
        let result = SampleLoader::load(&path);
        match result {
            Ok(_) => {} // symphonia might still try to decode raw PCM
            Err(e) => assert_eq!(e.kind, ErrorKind::SampleLoad),
        }
    }

    #[test]
    fn load_wav_with_zero_length_data() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("zero_data.wav");
        // Hand-craft a WAV with valid header but data chunk size = 0
        // RIFF header
        let mut wav: Vec<u8> = Vec::new();
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&36_u32.to_le_bytes()); // file size - 8
        wav.extend_from_slice(b"WAVE");
        // fmt chunk
        wav.extend_from_slice(b"fmt ");
        wav.extend_from_slice(&16_u32.to_le_bytes()); // chunk size
        wav.extend_from_slice(&1_u16.to_le_bytes()); // PCM format
        wav.extend_from_slice(&1_u16.to_le_bytes()); // 1 channel
        wav.extend_from_slice(&44100_u32.to_le_bytes()); // sample rate
        wav.extend_from_slice(&88200_u32.to_le_bytes()); // byte rate
        wav.extend_from_slice(&2_u16.to_le_bytes()); // block align
        wav.extend_from_slice(&16_u16.to_le_bytes()); // bits per sample
        // data chunk with zero samples
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&0_u32.to_le_bytes()); // data size = 0
        std::fs::write(&path, &wav).unwrap();

        // Should produce empty sample or early EOF
        let result = SampleLoader::load(&path);
        match result {
            Ok(s) => assert_eq!(s.data.len(), 0),
            Err(e) => assert_eq!(e.kind, ErrorKind::SampleLoad),
        }
    }
}
