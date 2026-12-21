//! Loads audio files from disk into in-memory `Sample` structs.
//!
//! Uses symphonia for codec detection and decoding. Symphonia handles WAV,
//! FLAC, MP3, OGG/Vorbis, and other formats, so callers do not need to care
//! about the on-disk encoding. The output is always interleaved f32 samples
//! normalized to the [-1.0, 1.0] range.

use crate::error::{DoniError, ErrorKind};
use std::path::Path;
use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::{CodecParameters, Decoder, DecoderOptions};
use symphonia::core::errors::{Error as SymphoniaError, Result as SymphoniaResult};
use symphonia::core::formats::{FormatOptions, FormatReader, Packet, Track};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;

/// A decoded audio sample stored as interleaved f32 data in memory.
/// Ready to be sent to the audio engine for playback.
#[derive(Debug, Clone)]
pub struct Sample {
    /// Interleaved sample data, normalized to [-1.0, 1.0].
    pub data: Vec<f32>,
    /// Sample rate in Hz (e.g. 44100, 48000).
    pub sample_rate: u32,
    /// Number of interleaved channels (1 = mono, 2 = stereo).
    pub channels: u16,
    /// Total duration in seconds, computed from frame count and sample rate.
    pub duration_secs: f64,
}

/// Stateless loader that reads audio files from disk and decodes them
/// into [`Sample`] structs using symphonia.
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

        decode_all(probed.format)
    }
}

/// Decode every packet of the default track into interleaved f32 samples.
fn decode_all(mut format: Box<dyn FormatReader>) -> Result<Sample, DoniError> {
    let (track_id, sample_rate, channels, params) = track_info(format.default_track())?;
    let mut decoder = make_decoder(&params)?;

    collect_packets(
        &mut || format.next_packet(),
        &mut |packet| decode_interleaved(decoder.as_mut(), packet),
        track_id,
    )
    .map(|data| {
        // `track_info` guarantees a non-zero rate and at least one channel.
        let total_frames = data.len() / usize::from(channels);
        Sample {
            duration_secs: total_frames as f64 / f64::from(sample_rate),
            data,
            sample_rate,
            channels,
        }
    })
}

/// Extract the track ID, sample rate, channel count, and codec parameters
/// from a symphonia track. Returns an error if no track exists or if the
/// sample rate is missing/zero. Defaults to 1 channel if not specified.
fn track_info(track: Option<&Track>) -> Result<(u32, u32, u16, CodecParameters), DoniError> {
    let track = track
        .ok_or_else(|| DoniError::new(ErrorKind::SampleLoad, "no audio tracks found in file"))?;
    let params = &track.codec_params;
    let sample_rate = params
        .sample_rate
        .filter(|&rate| rate > 0)
        .ok_or_else(|| DoniError::new(ErrorKind::SampleLoad, "unknown sample rate"))?;
    let channels = params.channels.map_or(1, |c| c.count() as u16).max(1);
    Ok((track.id, sample_rate, channels, params.clone()))
}

/// Create a symphonia decoder for the given codec parameters.
fn make_decoder(params: &CodecParameters) -> Result<Box<dyn Decoder>, DoniError> {
    symphonia::default::get_codecs()
        .make(params, &DecoderOptions::default())
        .map_err(|e| {
            DoniError::new(
                ErrorKind::SampleLoad,
                format!("failed to create decoder: {e}"),
            )
        })
}

/// Decode one packet into interleaved f32 samples using the given decoder.
fn decode_interleaved(decoder: &mut dyn Decoder, packet: &Packet) -> SymphoniaResult<Vec<f32>> {
    let decoded = decoder.decode(packet)?;
    let mut buf = SampleBuffer::<f32>::new(decoded.capacity() as u64, *decoded.spec());
    buf.copy_interleaved_ref(decoded);
    Ok(buf.samples().to_vec())
}

/// Pull packets until end of stream, decoding those that belong to
/// `track_id`. A clean end of file stops the loop; any other error fails.
fn collect_packets(
    next: &mut dyn FnMut() -> SymphoniaResult<Packet>,
    decode: &mut dyn FnMut(&Packet) -> SymphoniaResult<Vec<f32>>,
    track_id: u32,
) -> Result<Vec<f32>, DoniError> {
    let mut samples = Vec::new();
    loop {
        let packet = match next() {
            Ok(packet) => packet,
            Err(SymphoniaError::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => {
                return Ok(samples);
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
        let decoded = decode(&packet)
            .map_err(|e| DoniError::new(ErrorKind::SampleLoad, format!("decode error: {e}")))?;
        samples.extend_from_slice(&decoded);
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

    fn packet(track_id: u32) -> Packet {
        Packet::new_from_slice(track_id, 0, 1, &[])
    }

    fn eof() -> SymphoniaError {
        SymphoniaError::IoError(std::io::Error::from(std::io::ErrorKind::UnexpectedEof))
    }

    #[test]
    fn track_info_requires_a_track() {
        let err = track_info(None).unwrap_err();
        assert!(err.message.contains("no audio tracks"));
    }

    #[test]
    fn track_info_requires_a_sample_rate() {
        let track = Track::new(0, CodecParameters::new());
        let err = track_info(Some(&track)).unwrap_err();
        assert!(err.message.contains("unknown sample rate"));
    }

    #[test]
    fn track_info_defaults_to_one_channel() {
        let mut params = CodecParameters::new();
        params.with_sample_rate(8000);
        let track = Track::new(3, params);
        let (id, rate, channels, _) = track_info(Some(&track)).unwrap();
        assert_eq!((id, rate, channels), (3, 8000, 1));
    }

    #[test]
    fn make_decoder_rejects_unknown_codec() {
        let Err(err) = make_decoder(&CodecParameters::new()) else {
            panic!("unknown codec must fail");
        };
        assert!(err.message.contains("failed to create decoder"));
    }

    #[test]
    fn collect_packets_skips_other_tracks() {
        let mut packets = vec![Ok(packet(1)), Ok(packet(2)), Ok(packet(1)), Err(eof())].into_iter();
        let samples = collect_packets(
            &mut || packets.next().unwrap(),
            &mut |p| {
                assert_eq!(p.track_id(), 1);
                Ok(vec![0.5])
            },
            1,
        )
        .unwrap();
        assert_eq!(samples, [0.5, 0.5]);
    }

    #[test]
    fn collect_packets_reports_read_errors() {
        let err = collect_packets(
            &mut || Err(SymphoniaError::DecodeError("broken container")),
            &mut |_| Ok(Vec::new()),
            0,
        )
        .unwrap_err();
        assert!(err.message.contains("error reading packet"));
    }

    #[test]
    fn collect_packets_reports_decode_errors() {
        let err = collect_packets(
            &mut || Ok(packet(0)),
            &mut |_| Err(SymphoniaError::DecodeError("bad frame")),
            0,
        )
        .unwrap_err();
        assert!(err.message.contains("decode error"));
    }

    #[test]
    fn collect_packets_reports_non_eof_io_errors() {
        let err = collect_packets(
            &mut || Err(SymphoniaError::IoError(std::io::Error::other("disk gone"))),
            &mut |_| Ok(Vec::new()),
            0,
        )
        .unwrap_err();
        assert!(err.message.contains("disk gone"));
    }
}
