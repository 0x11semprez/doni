//! BPM (beats per minute) detection.
//!
//! Uses an energy-based onset detection function followed by autocorrelation
//! to find the strongest periodic beat in the signal. The search range is
//! limited to [`MIN_BPM`]..=[`MAX_BPM`] to avoid detecting sub-harmonics
//! or noise as tempo.

/// Lowest BPM the detector considers. Below this, autocorrelation lags
/// get too long for typical signals.
const MIN_BPM: f64 = 60.0;
/// Highest BPM the detector considers.
const MAX_BPM: f64 = 200.0;

/// Detect BPM from mono audio samples at the given sample rate.
/// Returns `None` if the signal is too short or has no detectable beat.
///
/// The algorithm:
///  1. Compute an onset signal by measuring frame-to-frame energy changes.
///  2. Autocorrelate the onset signal at lags corresponding to 60-200 BPM.
///  3. The lag with the highest positive correlation gives the tempo.
pub fn detect_bpm(samples: &[f32], sample_rate: u32) -> Option<f64> {
    let rate = f64::from(sample_rate);
    let hop_size = (rate * 0.01) as usize; // 10ms hops between frames
    let frame_size = hop_size * 2;

    if samples.len() < frame_size * 4 {
        return None;
    }

    // At least four frames means at least seven onset values, so the
    // autocorrelation always has data to work with.
    let onset_signal = compute_onset_signal(samples, frame_size, hop_size);

    let onset_rate = rate / hop_size as f64;
    find_bpm_from_onsets(&onset_signal, onset_rate)
}

/// Build an onset detection signal from frame-to-frame energy differences.
/// Each value is the positive energy increase from one frame to the next.
/// Energy decreases are clamped to zero because onsets (beats, transients)
/// show up as sharp energy increases.
fn compute_onset_signal(samples: &[f32], frame_size: usize, hop_size: usize) -> Vec<f64> {
    let mut onsets = Vec::new();
    let mut prev_energy = 0.0_f64;

    let mut pos = 0;
    while pos + frame_size <= samples.len() {
        let energy: f64 = samples.get(pos..pos + frame_size).map_or(0.0, |frame| {
            frame.iter().map(|&s| f64::from(s) * f64::from(s)).sum()
        });

        let diff = (energy - prev_energy).max(0.0);
        onsets.push(diff);
        prev_energy = energy;
        pos += hop_size;
    }

    onsets
}

/// Find BPM by autocorrelating the onset signal. Checks every lag in the
/// range that corresponds to `MIN_BPM`..`MAX_BPM` and picks the one with the
/// strongest positive correlation. Returns None if no lag shows positive
/// correlation (e.g. silence or noise with no periodic beat).
fn find_bpm_from_onsets(onsets: &[f64], onset_rate: f64) -> Option<f64> {
    let min_lag = (onset_rate * 60.0 / MAX_BPM) as usize;
    let max_lag = (onset_rate * 60.0 / MIN_BPM) as usize;

    if max_lag >= onsets.len() || min_lag >= max_lag {
        return None;
    }

    let mean: f64 = onsets.iter().sum::<f64>() / onsets.len() as f64;

    let mut best_lag = min_lag;
    let mut best_corr = f64::NEG_INFINITY;

    for lag in min_lag..=max_lag {
        let mut corr = 0.0_f64;
        let mut count = 0_usize;

        for (i, &val) in onsets.iter().enumerate() {
            if let Some(&delayed) = onsets.get(i + lag) {
                corr = (val - mean).mul_add(delayed - mean, corr);
                count += 1;
            }
        }

        // Because lag < onsets.len(), at least one pair overlaps, so count >= 1.
        corr /= count.max(1) as f64;

        if corr > best_corr {
            best_corr = corr;
            best_lag = lag;
        }
    }

    if best_corr <= 0.0 {
        return None;
    }

    Some(onset_rate * 60.0 / best_lag as f64)
}

/// Downmix multi-channel audio to mono by averaging all channels per frame.
/// If the input is already mono (channels <= 1), returns a copy unchanged.
pub fn to_mono(samples: &[f32], channels: u16) -> Vec<f32> {
    if channels <= 1 {
        return samples.to_vec();
    }
    let ch = channels as usize;
    samples
        .chunks(ch)
        .map(|frame| {
            let sum: f32 = frame.iter().sum();
            sum / f32::from(channels)
        })
        .collect()
}

#[cfg(test)]
#[cfg_attr(coverage_nightly, coverage(off))]
#[allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::semicolon_inside_block
)]
mod tests {
    use super::*;
    use std::f64::consts::PI;

    fn generate_click_track(bpm: f64, sample_rate: u32, duration_secs: f64) -> Vec<f32> {
        let num_samples = (f64::from(sample_rate) * duration_secs) as usize;
        let samples_per_beat = f64::from(sample_rate) * 60.0 / bpm;
        let click_len = (f64::from(sample_rate) * 0.01) as usize; // 10ms click

        let mut signal = vec![0.0_f32; num_samples];
        let mut beat_pos = 0.0_f64;

        while (beat_pos as usize) + click_len < num_samples {
            let start = beat_pos as usize;
            for i in 0..click_len {
                let t = i as f64 / f64::from(sample_rate);
                signal[start + i] = (2.0 * PI * 1000.0 * t).sin() as f32;
            }
            beat_pos += samples_per_beat;
        }

        signal
    }

    #[test]
    fn detect_120_bpm() {
        let signal = generate_click_track(120.0, 44100, 8.0);
        let bpm = detect_bpm(&signal, 44100).unwrap();
        assert!((bpm - 120.0).abs() < 3.0, "Expected ~120 BPM, got {bpm}");
    }

    #[test]
    fn detect_90_bpm() {
        let signal = generate_click_track(90.0, 44100, 10.0);
        let bpm = detect_bpm(&signal, 44100).unwrap();
        assert!((bpm - 90.0).abs() < 3.0, "Expected ~90 BPM, got {bpm}");
    }

    #[test]
    fn detect_140_bpm() {
        let signal = generate_click_track(140.0, 44100, 8.0);
        let bpm = detect_bpm(&signal, 44100).unwrap();
        assert!((bpm - 140.0).abs() < 3.0, "Expected ~140 BPM, got {bpm}");
    }

    #[test]
    fn too_short_returns_none() {
        let signal = vec![0.0_f32; 100];
        assert!(detect_bpm(&signal, 44100).is_none());
    }

    #[test]
    fn silence_returns_none() {
        let signal = vec![0.0_f32; 44100 * 4];
        assert!(detect_bpm(&signal, 44100).is_none());
    }

    #[test]
    fn to_mono_passthrough() {
        let samples = vec![1.0, 2.0, 3.0];
        let mono = to_mono(&samples, 1);
        assert_eq!(mono, samples);
    }

    #[test]
    fn to_mono_stereo() {
        let samples = vec![0.5, 1.5, 0.3, 0.7];
        let mono = to_mono(&samples, 2);
        assert_eq!(mono.len(), 2);
        assert!((mono[0] - 1.0).abs() < f32::EPSILON);
        assert!((mono[1] - 0.5).abs() < f32::EPSILON);
    }

    #[test]
    fn detect_bpm_at_48k() {
        let signal = generate_click_track(120.0, 48000, 8.0);
        let bpm = detect_bpm(&signal, 48000).unwrap();
        assert!(
            (bpm - 120.0).abs() < 3.0,
            "Expected ~120 BPM at 48kHz, got {bpm}"
        );
    }
}
