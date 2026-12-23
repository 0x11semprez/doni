//! Musical key detection using the Krumhansl-Schmuckler algorithm.
//!
//! The approach:
//!  1. Build a 12-bin chromagram by running the Goertzel algorithm at every
//!     semitone frequency across octaves 2-6.
//!  2. Rotate the chromagram to each of the 12 possible root notes.
//!  3. Correlate each rotation against the Krumhansl-Kessler profiles for
//!     major and minor keys.
//!  4. The rotation and profile with the highest Pearson correlation wins.

use std::f64::consts::PI;

/// One of the 12 pitch classes in Western equal temperament.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PitchClass {
    C,
    CSharp,
    D,
    DSharp,
    E,
    F,
    FSharp,
    G,
    GSharp,
    A,
    ASharp,
    B,
}

impl PitchClass {
    const ALL: [Self; 12] = [
        Self::C,
        Self::CSharp,
        Self::D,
        Self::DSharp,
        Self::E,
        Self::F,
        Self::FSharp,
        Self::G,
        Self::GSharp,
        Self::A,
        Self::ASharp,
        Self::B,
    ];
}

impl std::fmt::Display for PitchClass {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let name = match self {
            Self::C => "C",
            Self::CSharp => "C#",
            Self::D => "D",
            Self::DSharp => "D#",
            Self::E => "E",
            Self::F => "F",
            Self::FSharp => "F#",
            Self::G => "G",
            Self::GSharp => "G#",
            Self::A => "A",
            Self::ASharp => "A#",
            Self::B => "B",
        };
        f.write_str(name)
    }
}

/// Major or minor tonality.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Major,
    Minor,
}

impl std::fmt::Display for Mode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Major => f.write_str("major"),
            Self::Minor => f.write_str("minor"),
        }
    }
}

/// The detected musical key: a pitch class (e.g. C, F#) and a mode
/// (major or minor).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyResult {
    pub pitch: PitchClass,
    pub mode: Mode,
}

impl std::fmt::Display for KeyResult {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} {}", self.pitch, self.mode)
    }
}

// Krumhansl-Kessler key profiles. These are empirically derived weights
// that describe how often each scale degree appears in music of a given
// key. The correlation between a chromagram and these profiles tells us
// which key the audio is most likely in.
const MAJOR_PROFILE: [f64; 12] = [
    6.35, 2.23, 3.48, 2.33, 4.38, 4.09, 2.52, 5.19, 2.39, 3.66, 2.29, 2.88,
];

const MINOR_PROFILE: [f64; 12] = [
    6.33, 2.68, 3.52, 5.38, 2.60, 3.53, 2.54, 4.75, 3.98, 2.69, 3.34, 3.17,
];

/// Detect musical key from mono audio samples.
/// Returns `None` if signal is too short or has no tonal content.
pub fn detect_key(samples: &[f32], sample_rate: u32) -> Option<KeyResult> {
    let min_samples = sample_rate as usize; // need at least 1 second
    if samples.len() < min_samples {
        return None;
    }

    let chroma = compute_chromagram(samples, sample_rate);

    let energy: f64 = chroma.iter().sum();
    if energy < f64::EPSILON {
        return None;
    }

    find_best_key(&chroma)
}

/// Compute a 12-bin chromagram. For each pitch class (C through B) across
/// octaves 2-6, run the Goertzel algorithm to get the magnitude at that
/// frequency, and accumulate into the corresponding chroma bin.
/// Frequencies at or above the Nyquist limit (`sample_rate` / 2) are skipped.
#[allow(clippy::indexing_slicing)]
fn compute_chromagram(samples: &[f32], sample_rate: u32) -> [f64; 12] {
    let mut chroma = [0.0_f64; 12];
    let rate = f64::from(sample_rate);
    let n = samples.len();

    for octave in 2..=6_u32 {
        for (pc_idx, _) in PitchClass::ALL.iter().enumerate() {
            let freq = pitch_class_freq(pc_idx, octave);
            if freq >= rate / 2.0 {
                continue;
            }

            let magnitude = goertzel(samples, n, freq, rate);
            chroma[pc_idx] += magnitude;
        }
    }

    chroma
}

/// Goertzel algorithm: compute the DFT magnitude at a single frequency.
/// More efficient than a full FFT when you only need a few frequencies.
/// Returns the magnitude (square root of power) at `freq` Hz.
fn goertzel(samples: &[f32], n: usize, freq: f64, sample_rate: f64) -> f64 {
    let k = (freq * n as f64 / sample_rate).round();
    let w = 2.0 * PI * k / n as f64;
    let coeff = 2.0 * w.cos();

    let mut s1 = 0.0_f64;
    let mut s2 = 0.0_f64;

    for &sample in samples.iter().take(n) {
        let s0 = coeff.mul_add(s1, f64::from(sample)) - s2;
        s2 = s1;
        s1 = s0;
    }

    let power = s1.mul_add(s1, s2.mul_add(s2, -(coeff * s1 * s2)));
    power.max(0.0).sqrt()
}

/// Compute the frequency in Hz of a pitch class in a given octave.
/// Uses standard A4 = 440 Hz tuning and 12-tone equal temperament.
fn pitch_class_freq(pitch_class: usize, octave: u32) -> f64 {
    let midi_note = (f64::from(octave) + 1.0).mul_add(12.0, pitch_class as f64);
    440.0 * ((midi_note - 69.0) / 12.0).exp2()
}

/// Try all 24 possible keys (12 pitch classes x 2 modes) and return the
/// one whose profile best correlates with the chromagram.
fn find_best_key(chroma: &[f64; 12]) -> Option<KeyResult> {
    let mut best_pitch = PitchClass::C;
    let mut best_mode = Mode::Major;
    let mut best_corr = f64::NEG_INFINITY;

    for (rotation, &pitch) in PitchClass::ALL.iter().enumerate() {
        let rotated = rotate_chroma(chroma, rotation);

        let major_corr = pearson_correlation(&rotated, &MAJOR_PROFILE);
        if major_corr > best_corr {
            best_corr = major_corr;
            best_pitch = pitch;
            best_mode = Mode::Major;
        }

        let minor_corr = pearson_correlation(&rotated, &MINOR_PROFILE);
        if minor_corr > best_corr {
            best_corr = minor_corr;
            best_pitch = pitch;
            best_mode = Mode::Minor;
        }
    }

    (best_corr > 0.0).then_some(KeyResult {
        pitch: best_pitch,
        mode: best_mode,
    })
}

/// Rotate the chromagram so that index 0 maps to a different pitch class.
/// This lets us compare the same chromagram against profiles rooted at
/// any of the 12 pitch classes.
#[allow(clippy::indexing_slicing)]
fn rotate_chroma(chroma: &[f64; 12], rotation: usize) -> [f64; 12] {
    let mut rotated = [0.0_f64; 12];
    for (i, slot) in rotated.iter_mut().enumerate() {
        *slot = chroma[(i + rotation) % 12];
    }
    rotated
}

/// Pearson correlation coefficient between two 12-element arrays.
/// Returns a value in [-1.0, 1.0]. Higher means the two distributions
/// have more similar shapes. Returns 0.0 if either array has zero variance.
fn pearson_correlation(a: &[f64; 12], b: &[f64; 12]) -> f64 {
    let n = 12.0_f64;
    let mean_a: f64 = a.iter().sum::<f64>() / n;
    let mean_b: f64 = b.iter().sum::<f64>() / n;

    let mut cov = 0.0_f64;
    let mut var_a = 0.0_f64;
    let mut var_b = 0.0_f64;

    for (ai, bi) in a.iter().zip(b.iter()) {
        let da = ai - mean_a;
        let db = bi - mean_b;
        cov = da.mul_add(db, cov);
        var_a = da.mul_add(da, var_a);
        var_b = db.mul_add(db, var_b);
    }

    let denom = (var_a * var_b).sqrt();
    if denom < f64::EPSILON {
        return 0.0;
    }
    cov / denom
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

    fn generate_tone(freq: f64, sample_rate: u32, duration_secs: f64) -> Vec<f32> {
        let n = (f64::from(sample_rate) * duration_secs) as usize;
        (0..n)
            .map(|i| {
                let t = i as f64 / f64::from(sample_rate);
                (2.0 * PI * freq * t).sin() as f32
            })
            .collect()
    }

    fn generate_chord(freqs: &[f64], sample_rate: u32, duration_secs: f64) -> Vec<f32> {
        let n = (f64::from(sample_rate) * duration_secs) as usize;
        let scale = 1.0 / freqs.len() as f64;
        (0..n)
            .map(|i| {
                let t = i as f64 / f64::from(sample_rate);
                let sum: f64 = freqs.iter().map(|&f| (2.0 * PI * f * t).sin()).sum();
                (sum * scale) as f32
            })
            .collect()
    }

    #[test]
    fn detect_a_major_from_chord() {
        // A major chord: A4 (440), C#5 (554.37), E5 (659.26)
        let signal = generate_chord(&[440.0, 554.37, 659.26], 44100, 4.0);
        let result = detect_key(&signal, 44100).unwrap();
        assert_eq!(
            result.pitch,
            PitchClass::A,
            "Expected A, got {}",
            result.pitch
        );
    }

    #[test]
    fn detect_c_major_from_chord() {
        // C major chord: C4 (261.63), E4 (329.63), G4 (392.00)
        let signal = generate_chord(&[261.63, 329.63, 392.00], 44100, 4.0);
        let result = detect_key(&signal, 44100).unwrap();
        assert_eq!(
            result.pitch,
            PitchClass::C,
            "Expected C, got {}",
            result.pitch
        );
        assert_eq!(
            result.mode,
            Mode::Major,
            "Expected Major, got {}",
            result.mode
        );
    }

    #[test]
    fn detect_a_minor_from_chord() {
        // A minor chord: A4 (440), C5 (523.25), E5 (659.26)
        let signal = generate_chord(&[440.0, 523.25, 659.26], 44100, 4.0);
        let result = detect_key(&signal, 44100).unwrap();
        assert_eq!(
            result.pitch,
            PitchClass::A,
            "Expected A, got {}",
            result.pitch
        );
    }

    #[test]
    fn too_short_returns_none() {
        let signal = vec![0.0_f32; 100];
        assert!(detect_key(&signal, 44100).is_none());
    }

    #[test]
    fn silence_returns_none() {
        let signal = vec![0.0_f32; 44100 * 2];
        assert!(detect_key(&signal, 44100).is_none());
    }

    #[test]
    fn pure_a440_detects_a() {
        let signal = generate_tone(440.0, 44100, 3.0);
        let result = detect_key(&signal, 44100).unwrap();
        assert_eq!(
            result.pitch,
            PitchClass::A,
            "Pure A440 should detect A, got {}",
            result.pitch
        );
    }

    #[test]
    fn pitch_class_display() {
        assert_eq!(PitchClass::C.to_string(), "C");
        assert_eq!(PitchClass::CSharp.to_string(), "C#");
        assert_eq!(PitchClass::FSharp.to_string(), "F#");
    }

    #[test]
    fn mode_display() {
        assert_eq!(Mode::Major.to_string(), "major");
        assert_eq!(Mode::Minor.to_string(), "minor");
    }

    #[test]
    fn key_result_display() {
        let key = KeyResult {
            pitch: PitchClass::A,
            mode: Mode::Minor,
        };
        assert_eq!(key.to_string(), "A minor");
    }

    #[test]
    fn goertzel_detects_frequency() {
        let signal = generate_tone(440.0, 44100, 1.0);
        let mag_440 = goertzel(&signal, signal.len(), 440.0, 44100.0);
        let mag_300 = goertzel(&signal, signal.len(), 300.0, 44100.0);
        assert!(
            mag_440 > mag_300 * 5.0,
            "440 Hz should dominate over 300 Hz"
        );
    }

    #[test]
    fn pearson_self_correlation() {
        let corr = pearson_correlation(&MAJOR_PROFILE, &MAJOR_PROFILE);
        assert!(
            (corr - 1.0).abs() < 0.001,
            "Self correlation should be 1.0, got {corr}"
        );
    }

    #[test]
    fn detect_key_at_48k() {
        let signal = generate_chord(&[261.63, 329.63, 392.00], 48000, 4.0);
        let result = detect_key(&signal, 48000).unwrap();
        assert_eq!(
            result.pitch,
            PitchClass::C,
            "Expected C at 48kHz, got {}",
            result.pitch
        );
    }

    #[test]
    fn pitch_class_freq_a4() {
        let freq = pitch_class_freq(9, 4); // A is index 9, octave 4
        assert!((freq - 440.0).abs() < 0.1, "A4 should be ~440, got {freq}");
    }

    #[test]
    fn rotate_chroma_identity() {
        let chroma = [
            1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0, 10.0, 11.0, 12.0,
        ];
        let rotated = rotate_chroma(&chroma, 0);
        for (a, b) in chroma.iter().zip(rotated.iter()) {
            assert!((a - b).abs() < f64::EPSILON);
        }
    }

    #[test]
    fn rotate_chroma_by_one() {
        let chroma = [
            1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0, 10.0, 11.0, 12.0,
        ];
        let rotated = rotate_chroma(&chroma, 1);
        assert!((rotated[0] - 2.0).abs() < f64::EPSILON);
        assert!((rotated[11] - 1.0).abs() < f64::EPSILON);
    }

    #[test]
    fn every_pitch_class_has_a_name() {
        let names: Vec<String> = PitchClass::ALL.iter().map(ToString::to_string).collect();
        assert_eq!(
            names,
            [
                "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"
            ]
        );
    }

    #[test]
    fn low_sample_rate_skips_frequencies_above_nyquist() {
        let tone = generate_tone(220.0, 1000, 0.5);
        let chroma = compute_chromagram(&tone, 1000);
        assert!(chroma.iter().all(|v| v.is_finite()));
    }

    #[test]
    fn flat_profile_has_zero_correlation() {
        assert!(pearson_correlation(&[1.0; 12], &[2.0; 12]).abs() < f64::EPSILON);
    }
}
