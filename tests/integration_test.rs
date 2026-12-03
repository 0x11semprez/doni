#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]

use doni::analysis;
use doni::sample::SampleLoader;
use std::path::Path;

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
fn load_and_analyze_wav() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("test.wav");
    create_test_wav(&path, 44100, 2, 1.0);

    let sample = SampleLoader::load(&path).unwrap();
    let info = analysis::analyze(&sample);

    assert_eq!(info.sample_rate, 44100);
    assert_eq!(info.channels, 2);
    assert!((info.duration_secs - 1.0).abs() < 0.01);
    assert!(info.peak_amplitude > 0.0);
    assert!(info.rms_level > 0.0);
    assert_eq!(info.total_frames, 44100);
}

#[test]
fn load_and_analyze_silence() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("silence.wav");

    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: 48000,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut writer = hound::WavWriter::create(&path, spec).unwrap();
    for _ in 0..48000 {
        writer.write_sample(0_i16).unwrap();
    }
    writer.finalize().unwrap();

    let sample = SampleLoader::load(&path).unwrap();
    let info = analysis::analyze(&sample);

    assert!(info.peak_amplitude.abs() < f32::EPSILON);
    assert!(info.rms_level.abs() < f32::EPSILON);
    assert!((info.duration_secs - 1.0).abs() < 0.01);
}
