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

/// A loop over one second of 44.1 kHz sine must finish within that second.
/// Only meaningful with optimizations: run with `cargo test --release`.
#[test]
#[cfg_attr(debug_assertions, ignore = "timing is only checked in release")]
fn loop_over_one_second_of_sine_is_realtime() {
    use doni::interpreter::{Interpreter, VecSink};
    use doni::lexer::Lexer;
    use doni::parser::parse::Parser;

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sine.wav");
    create_test_wav(&path, 44100, 1, 1.0);
    let source = format!(
        "meta {{\n    sound s = load(\"{}\");\n    vector<double> xs = s.arraySamples();\n    double sum = 0;\n    for (const auto& x : xs) {{\n        sum += x;\n    }}\n    for (int i = 0; i < xs.size();) {{\n        sum += xs[i];\n    }}\n    println << sum;\n}}\n",
        path.display().to_string().replace('\\', "/")
    );
    let tokens = Lexer::new(&source).tokenize().unwrap();
    let program = Parser::new(tokens).parse().unwrap();
    let mut interp = Interpreter::new(VecSink::default());
    let start = std::time::Instant::now();
    interp.run(&program).unwrap();
    let elapsed = start.elapsed();
    assert_eq!(interp.output().lines.len(), 1);
    assert!(elapsed.as_secs_f64() < 1.0, "took {elapsed:?}");
}
