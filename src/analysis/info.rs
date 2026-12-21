//! Full sample analysis: computes metadata, levels, BPM, and musical key
//! for a loaded audio sample.

use crate::analysis::bpm::{detect_bpm, to_mono};
use crate::analysis::key::{KeyResult, detect_key};
use crate::sample::Sample;

/// Complete analysis results for one audio sample.
#[derive(Debug, Clone)]
pub struct SampleInfo {
    /// Sample rate in Hz.
    pub sample_rate: u32,
    /// Number of channels (1 = mono, 2 = stereo).
    pub channels: u16,
    /// Duration in seconds.
    pub duration_secs: f64,
    /// Total number of audio frames (each frame has `channels` samples).
    pub total_frames: usize,
    /// Highest absolute sample value in the entire file.
    pub peak_amplitude: f32,
    /// Root mean square level across all samples. Gives a sense of
    /// perceived loudness (higher = louder).
    pub rms_level: f32,
    /// Detected tempo in beats per minute, if a periodic beat was found.
    pub bpm: Option<f64>,
    /// Detected musical key (pitch class + major/minor), if detectable.
    pub key: Option<KeyResult>,
}

/// Analyze a loaded sample and return all computed properties.
/// Downmixes to mono internally for BPM and key detection.
pub fn analyze(sample: &Sample) -> SampleInfo {
    let total_frames = if sample.channels > 0 {
        sample.data.len() / sample.channels as usize
    } else {
        0
    };

    let peak_amplitude = sample.data.iter().fold(0.0_f32, |max, &s| max.max(s.abs()));

    let rms_level = if sample.data.is_empty() {
        0.0
    } else {
        let sum_squares: f64 = sample
            .data
            .iter()
            .map(|&s| f64::from(s) * f64::from(s))
            .sum();
        (sum_squares / sample.data.len() as f64).sqrt() as f32
    };

    let mono = to_mono(&sample.data, sample.channels);
    let bpm = detect_bpm(&mono, sample.sample_rate);
    let key = detect_key(&mono, sample.sample_rate);

    SampleInfo {
        sample_rate: sample.sample_rate,
        channels: sample.channels,
        duration_secs: sample.duration_secs,
        total_frames,
        peak_amplitude,
        rms_level,
        bpm,
        key,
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

    fn make_sample(data: Vec<f32>, sample_rate: u32, channels: u16) -> Sample {
        let total_frames = if channels > 0 {
            data.len() / channels as usize
        } else {
            0
        };
        let duration_secs = if sample_rate > 0 {
            total_frames as f64 / f64::from(sample_rate)
        } else {
            0.0
        };
        Sample {
            data,
            sample_rate,
            channels,
            duration_secs,
        }
    }

    #[test]
    fn analyze_empty_sample() {
        let sample = make_sample(vec![], 44100, 1);
        let info = analyze(&sample);
        assert_eq!(info.total_frames, 0);
        assert!(info.peak_amplitude.abs() < f32::EPSILON);
        assert!(info.rms_level.abs() < f32::EPSILON);
    }

    #[test]
    fn analyze_silence() {
        let sample = make_sample(vec![0.0; 44100], 44100, 1);
        let info = analyze(&sample);
        assert_eq!(info.total_frames, 44100);
        assert!(info.peak_amplitude.abs() < f32::EPSILON);
        assert!(info.rms_level.abs() < f32::EPSILON);
        assert!((info.duration_secs - 1.0).abs() < 0.001);
    }

    #[test]
    fn analyze_peak_detection() {
        let mut data = vec![0.0; 100];
        data[50] = 0.75;
        data[75] = -0.9;
        let sample = make_sample(data, 44100, 1);
        let info = analyze(&sample);
        assert!((info.peak_amplitude - 0.9).abs() < 0.001);
    }

    #[test]
    fn analyze_rms_known_signal() {
        // DC signal of 0.5 has RMS of 0.5
        let sample = make_sample(vec![0.5; 1000], 44100, 1);
        let info = analyze(&sample);
        assert!((info.rms_level - 0.5).abs() < 0.001);
    }

    #[test]
    fn analyze_stereo_frame_count() {
        let sample = make_sample(vec![0.0; 200], 44100, 2);
        let info = analyze(&sample);
        assert_eq!(info.total_frames, 100);
        assert_eq!(info.channels, 2);
    }

    #[test]
    fn analyze_zero_channels() {
        let sample = make_sample(vec![], 44100, 0);
        let info = analyze(&sample);
        assert_eq!(info.total_frames, 0);
    }

    #[test]
    fn make_sample_zero_rate() {
        let sample = make_sample(vec![0.0; 10], 0, 1);
        assert!((sample.duration_secs - 0.0).abs() < f64::EPSILON);
    }

    #[test]
    fn analyze_preserves_metadata() {
        let sample = make_sample(vec![0.0; 100], 48000, 2);
        let info = analyze(&sample);
        assert_eq!(info.sample_rate, 48000);
        assert_eq!(info.channels, 2);
    }
}
