//! Built-in pure-Rust audio effects.
//!
//! Each effect implements the [`Effect`] trait: process an f32 audio buffer
//! and accept named parameters at runtime.

/// Trait for built-in audio effects. All implementations must be safe for
/// real-time use: no allocations, no locks, no I/O in `process`.
pub trait Effect: std::fmt::Debug + Send {
    /// Process audio from `input` into `output`. Both slices must be the same
    /// length; if they differ, output is filled with silence.
    fn process(&mut self, input: &[f32], output: &mut [f32]);

    /// Set a named parameter. Returns `false` if the value is rejected
    /// (NaN, Inf, or out of range). Unknown names return `true`.
    fn set_param(&mut self, name: &str, value: f32) -> bool;
}

/// Reject NaN and Inf. Real-time safe (no allocation).
#[inline]
fn is_valid_param(value: f32) -> bool {
    value.is_finite()
}

// ---------------------------------------------------------------------------
// GainEffect
// ---------------------------------------------------------------------------

/// Simple volume multiplier. Param: `"gain"` (default 1.0).
#[derive(Debug)]
pub struct GainEffect {
    gain: f32,
}

impl GainEffect {
    #[must_use]
    pub fn new() -> Self {
        Self { gain: 1.0 }
    }
}

impl Default for GainEffect {
    fn default() -> Self {
        Self::new()
    }
}

impl Effect for GainEffect {
    #[inline]
    fn process(&mut self, input: &[f32], output: &mut [f32]) {
        if input.len() != output.len() {
            output.fill(0.0);
            return;
        }
        for (out, inp) in output.iter_mut().zip(input.iter()) {
            *out = *inp * self.gain;
        }
    }

    fn set_param(&mut self, name: &str, value: f32) -> bool {
        if name == "gain" {
            if !is_valid_param(value) {
                return false;
            }
            self.gain = value;
        }
        true
    }
}

// ---------------------------------------------------------------------------
// DelayEffect
// ---------------------------------------------------------------------------

/// Simple echo/delay using an internal ring buffer.
///
/// Params:
/// - `"time"` — delay time in seconds (default 0.25, clamped to buffer capacity)
/// - `"feedback"` — 0.0–1.0, how much delayed signal feeds back (default 0.3)
/// - `"mix"` — 0.0–1.0, wet/dry blend (default 0.5)
#[derive(Debug)]
pub struct DelayEffect {
    buffer: Vec<f32>,
    write_pos: usize,
    delay_samples: usize,
    feedback: f32,
    mix: f32,
    sample_rate: u32,
}

impl DelayEffect {
    /// Create delay with given sample rate. Max delay is 2 seconds.
    #[must_use]
    pub fn new(sample_rate: u32) -> Self {
        let max_samples = sample_rate as usize * 2; // 2 second max
        let delay_samples = sample_rate as usize / 4; // 0.25s default
        Self {
            buffer: vec![0.0; max_samples],
            write_pos: 0,
            delay_samples,
            feedback: 0.3,
            mix: 0.5,
            sample_rate,
        }
    }
}

impl Effect for DelayEffect {
    #[inline]
    fn process(&mut self, input: &[f32], output: &mut [f32]) {
        if input.len() != output.len() {
            output.fill(0.0);
            return;
        }
        let buf_len = self.buffer.len();
        if buf_len == 0 {
            output.fill(0.0);
            return;
        }

        for (out, inp) in output.iter_mut().zip(input.iter()) {
            // Read from delay buffer
            let read_pos = (self.write_pos + buf_len - self.delay_samples) % buf_len;
            let delayed = self.buffer.get(read_pos).copied().unwrap_or(0.0);

            // Write input + feedback into buffer
            let write_val = delayed.mul_add(self.feedback, *inp);
            if let Some(slot) = self.buffer.get_mut(self.write_pos) {
                *slot = write_val;
            }

            self.write_pos = (self.write_pos + 1) % buf_len;

            // Mix dry and wet
            *out = (*inp).mul_add(1.0 - self.mix, delayed * self.mix);
        }
    }

    fn set_param(&mut self, name: &str, value: f32) -> bool {
        if !is_valid_param(value) {
            return false;
        }
        match name {
            "time" => {
                if value < 0.0 {
                    return false;
                }
                let samples = (value * self.sample_rate as f32) as usize;
                self.delay_samples = samples.min(self.buffer.len().saturating_sub(1));
            }
            "feedback" => {
                if !(0.0..=1.0).contains(&value) {
                    return false;
                }
                self.feedback = value;
            }
            "mix" => {
                if !(0.0..=1.0).contains(&value) {
                    return false;
                }
                self.mix = value;
            }
            _ => {}
        }
        true
    }
}

// ---------------------------------------------------------------------------
// ReverbEffect
// ---------------------------------------------------------------------------

/// Schroeder reverb using 4 parallel comb filters + 2 series all-pass filters.
///
/// Params:
/// - `"wet"` — wet/dry mix, 0.0–1.0 (default 0.3)
/// - `"decay"` — feedback amount in comb filters, 0.0–1.0 (default 0.5)
/// - `"room_size"` — scales comb delay lengths, 0.0–1.0 (default 0.5)
/// - `"damping"` — low-pass damping in comb filters, 0.0–1.0 (default 0.5)
#[derive(Debug)]
pub struct ReverbEffect {
    combs: [CombFilter; 4],
    allpasses: [AllPassFilter; 2],
    wet: f32,
}

/// A comb filter: feeds the output back into a delay line.
/// In a Schroeder reverb, multiple comb filters run in parallel with
/// different delay lengths (mutually prime to avoid resonance) to simulate
/// the dense reflections of a room. The damping low-pass filter models
/// how high frequencies are absorbed by walls and air.
#[derive(Debug, Clone)]
struct CombFilter {
    /// Circular delay buffer, pre-allocated at construction.
    buffer: Vec<f32>,
    /// Current write position in the circular buffer.
    pos: usize,
    /// How much of the delayed signal feeds back (0.0 = no feedback).
    feedback: f32,
    /// Low-pass damping coefficient (0.0 = no damping, 1.0 = heavy damping).
    damp: f32,
    /// Previous filtered output sample, used by the one-pole low-pass.
    prev: f32,
}

impl CombFilter {
    fn new(size: usize, feedback: f32, damp: f32) -> Self {
        Self {
            buffer: vec![0.0; size.max(1)],
            pos: 0,
            feedback,
            damp,
            prev: 0.0,
        }
    }

    /// Process one sample through the comb filter. Reads the delayed output,
    /// applies a one-pole low-pass for damping, writes input + feedback back.
    #[inline]
    fn process_sample(&mut self, input: f32) -> f32 {
        let buf_len = self.buffer.len();
        let output = self.buffer.get(self.pos).copied().unwrap_or(0.0);

        // One-pole low-pass on the feedback path: smooths the delayed signal
        // to simulate high-frequency absorption in a room.
        self.prev = self.prev.mul_add(self.damp, output * (1.0 - self.damp));
        let write_val = self.prev.mul_add(self.feedback, input);

        if let Some(slot) = self.buffer.get_mut(self.pos) {
            *slot = write_val;
        }
        self.pos = (self.pos + 1) % buf_len;
        output
    }

    fn set_feedback(&mut self, feedback: f32) {
        self.feedback = feedback;
    }

    fn set_damp(&mut self, damp: f32) {
        self.damp = damp;
    }
}

/// An all-pass filter: passes all frequencies with equal gain but
/// smears the phase, which diffuses the reverb and makes it sound
/// denser. In the Schroeder design, two all-pass filters run in
/// series after the parallel comb filters.
#[derive(Debug, Clone)]
struct AllPassFilter {
    /// Circular delay buffer, pre-allocated at construction.
    buffer: Vec<f32>,
    /// Current read/write position in the circular buffer.
    pos: usize,
}

impl AllPassFilter {
    fn new(size: usize) -> Self {
        Self {
            buffer: vec![0.0; size.max(1)],
            pos: 0,
        }
    }

    #[inline]
    fn process_sample(&mut self, input: f32) -> f32 {
        let buf_len = self.buffer.len();
        let buffered = self.buffer.get(self.pos).copied().unwrap_or(0.0);
        let output = buffered - input;

        if let Some(slot) = self.buffer.get_mut(self.pos) {
            *slot = buffered.mul_add(0.5, input);
        }
        self.pos = (self.pos + 1) % buf_len;
        output
    }
}

/// Base comb filter delay lengths in samples at 44100 Hz.
/// These are mutually prime to avoid creating audible resonances
/// when their echoes overlap. Scaled to the actual sample rate at
/// construction time.
const COMB_LENGTHS: [usize; 4] = [1116, 1188, 1277, 1356];
/// Base all-pass filter delay lengths in samples at 44100 Hz.
const ALLPASS_LENGTHS: [usize; 2] = [225, 556];

impl ReverbEffect {
    #[must_use]
    pub fn new(sample_rate: u32) -> Self {
        let scale = sample_rate as f32 / 44100.0;
        let room = 0.5_f32;
        let decay = 0.5_f32;
        let damp = 0.5_f32;

        let combs = [
            CombFilter::new(scale_delay(COMB_LENGTHS[0], scale, room), decay, damp),
            CombFilter::new(scale_delay(COMB_LENGTHS[1], scale, room), decay, damp),
            CombFilter::new(scale_delay(COMB_LENGTHS[2], scale, room), decay, damp),
            CombFilter::new(scale_delay(COMB_LENGTHS[3], scale, room), decay, damp),
        ];

        let allpasses = [
            AllPassFilter::new(scale_delay(ALLPASS_LENGTHS[0], scale, 1.0)),
            AllPassFilter::new(scale_delay(ALLPASS_LENGTHS[1], scale, 1.0)),
        ];

        Self {
            combs,
            allpasses,
            wet: 0.3,
        }
    }
}

impl Effect for ReverbEffect {
    #[inline]
    fn process(&mut self, input: &[f32], output: &mut [f32]) {
        if input.len() != output.len() {
            output.fill(0.0);
            return;
        }
        for (out, inp) in output.iter_mut().zip(input.iter()) {
            // Sum parallel comb filters
            let mut reverb = 0.0_f32;
            for comb in &mut self.combs {
                reverb += comb.process_sample(*inp);
            }
            reverb *= 0.25; // normalize 4 combs

            // Series all-pass filters
            for ap in &mut self.allpasses {
                reverb = ap.process_sample(reverb);
            }

            *out = reverb.mul_add(self.wet, *inp * (1.0 - self.wet));
        }
    }

    fn set_param(&mut self, name: &str, value: f32) -> bool {
        if !is_valid_param(value) {
            return false;
        }
        match name {
            "wet" => {
                if !(0.0..=1.0).contains(&value) {
                    return false;
                }
                self.wet = value;
            }
            "decay" => {
                if !(0.0..=1.0).contains(&value) {
                    return false;
                }
                for comb in &mut self.combs {
                    comb.set_feedback(value);
                }
            }
            "damping" => {
                if !(0.0..=1.0).contains(&value) {
                    return false;
                }
                for comb in &mut self.combs {
                    comb.set_damp(value);
                }
            }
            "room_size" => {
                // Resizing delay buffers allocates, which is forbidden on
                // the audio thread. Approximate by adjusting feedback instead.
                if !(0.0..=1.0).contains(&value) {
                    return false;
                }
                for comb in &mut self.combs {
                    comb.set_feedback(value);
                }
            }
            _ => {}
        }
        true
    }
}

/// Scale a base delay length from 44100 Hz to the actual sample rate,
/// then apply the room size factor. The room factor maps [0.0, 1.0]
/// to a [0.5, 1.0] multiplier on the delay length.
fn scale_delay(base: usize, rate_scale: f32, room: f32) -> usize {
    ((base as f32) * rate_scale * room.mul_add(0.5, 0.5)) as usize
}

// ---------------------------------------------------------------------------
// EqEffect
// ---------------------------------------------------------------------------

/// Single-band parametric EQ using a biquad filter (peaking EQ).
///
/// Params:
/// - `"frequency"` — center frequency in Hz (default 1000.0)
/// - `"gain"` — boost/cut in dB (default 0.0)
/// - `"q"` — quality factor (default 1.0, clamped to 0.1–30.0)
#[derive(Debug)]
pub struct EqEffect {
    // Biquad filter coefficients. These define the transfer function
    // H(z) = (b0 + b1*z^-1 + b2*z^-2) / (1 + a1*z^-1 + a2*z^-2).
    // Recomputed whenever frequency, gain, or Q changes.
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
    // Filter state: previous two input (x) and output (y) samples.
    // Needed for the Direct Form I difference equation.
    x1: f32,
    x2: f32,
    y1: f32,
    y2: f32,
    // User-facing parameters, stored so we can recompute coefficients
    // when any one of them changes.
    frequency: f32,
    gain_db: f32,
    q: f32,
    sample_rate: f32,
}

impl EqEffect {
    #[must_use]
    pub fn new(sample_rate: u32) -> Self {
        let mut eq = Self {
            b0: 1.0,
            b1: 0.0,
            b2: 0.0,
            a1: 0.0,
            a2: 0.0,
            x1: 0.0,
            x2: 0.0,
            y1: 0.0,
            y2: 0.0,
            frequency: 1000.0,
            gain_db: 0.0,
            q: 1.0,
            sample_rate: sample_rate as f32,
        };
        eq.recompute_coefficients();
        eq
    }

    /// Recalculate biquad coefficients from the current frequency, gain, and Q.
    /// Uses the peaking EQ formulas from Robert Bristow-Johnson's Audio EQ
    /// Cookbook. Frequency is clamped below Nyquist, Q is clamped to [0.1, 30.0].
    fn recompute_coefficients(&mut self) {
        let freq = self.frequency.clamp(20.0, self.sample_rate * 0.49);
        let q = self.q.clamp(0.1, 30.0);
        let a = 10.0_f32.powf(self.gain_db / 40.0);
        let w0 = 2.0 * std::f32::consts::PI * freq / self.sample_rate;
        let (sin_w0, cos_w0) = w0.sin_cos();
        let alpha = sin_w0 / (2.0 * q);

        // `alpha` and `a` are both positive after the clamps above, so `a0`
        // is always greater than 1 and the divisions below are safe.
        let a0 = 1.0 + alpha / a;

        self.b0 = alpha.mul_add(a, 1.0) / a0;
        self.b1 = (-2.0 * cos_w0) / a0;
        self.b2 = alpha.mul_add(-a, 1.0) / a0;
        self.a1 = (-2.0 * cos_w0) / a0;
        self.a2 = (alpha / a).mul_add(-1.0, 1.0) / a0;
    }
}

impl Effect for EqEffect {
    #[inline]
    fn process(&mut self, input: &[f32], output: &mut [f32]) {
        if input.len() != output.len() {
            output.fill(0.0);
            return;
        }
        for (out, inp) in output.iter_mut().zip(input.iter()) {
            let x0 = *inp;
            let y0 = self
                .b0
                .mul_add(x0, self.b1.mul_add(self.x1, self.b2 * self.x2))
                - self.a1.mul_add(self.y1, self.a2 * self.y2);
            self.x2 = self.x1;
            self.x1 = x0;
            self.y2 = self.y1;
            self.y1 = y0;
            *out = y0;
        }
    }

    fn set_param(&mut self, name: &str, value: f32) -> bool {
        if !is_valid_param(value) {
            return false;
        }
        match name {
            "frequency" => {
                if value <= 0.0 {
                    return false;
                }
                self.frequency = value;
                self.recompute_coefficients();
            }
            "gain" => {
                self.gain_db = value;
                self.recompute_coefficients();
            }
            "q" => {
                if value <= 0.0 {
                    return false;
                }
                self.q = value;
                self.recompute_coefficients();
            }
            _ => {}
        }
        true
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
#[cfg_attr(coverage_nightly, coverage(off))]
#[allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::print_stdout,
    clippy::semicolon_inside_block,
    clippy::redundant_type_annotations
)]
mod tests {
    use super::*;

    // -- GainEffect --

    #[test]
    fn gain_unity_passthrough() {
        let mut fx = GainEffect::new();
        let input = [0.5, -0.3, 1.0, 0.0];
        let mut output = [0.0; 4];
        fx.process(&input, &mut output);
        for i in 0..4 {
            assert!(
                (output[i] - input[i]).abs() < f32::EPSILON,
                "sample {i}: expected {}, got {}",
                input[i],
                output[i]
            );
        }
    }

    #[test]
    fn gain_half_amplitude() {
        let mut fx = GainEffect::new();
        fx.set_param("gain", 0.5);
        let input = [1.0, -1.0, 0.6, -0.4];
        let mut output = [0.0; 4];
        fx.process(&input, &mut output);
        assert!((output[0] - 0.5).abs() < f32::EPSILON);
        assert!((output[1] - (-0.5)).abs() < f32::EPSILON);
        assert!((output[2] - 0.3).abs() < f32::EPSILON);
        assert!((output[3] - (-0.2)).abs() < f32::EPSILON);
    }

    #[test]
    fn gain_zero_silences() {
        let mut fx = GainEffect::new();
        fx.set_param("gain", 0.0);
        let input = [0.5, -0.3, 1.0, -1.0];
        let mut output = [99.0; 4];
        fx.process(&input, &mut output);
        for &s in &output {
            assert!(s.abs() < f32::EPSILON);
        }
    }

    #[test]
    fn gain_unknown_param_ignored() {
        let mut fx = GainEffect::new();
        fx.set_param("nonexistent", 42.0);
        let input = [1.0];
        let mut output = [0.0];
        fx.process(&input, &mut output);
        assert!((output[0] - 1.0).abs() < f32::EPSILON);
    }

    #[test]
    fn gain_mismatched_buffers_fills_silence() {
        let mut fx = GainEffect::new();
        let input = [1.0, 0.5];
        let mut output = [99.0; 3];
        fx.process(&input, &mut output);
        for &s in &output {
            assert!(s.abs() < f32::EPSILON);
        }
    }

    #[test]
    fn gain_default_trait() {
        let fx = GainEffect::default();
        assert!((fx.gain - 1.0).abs() < f32::EPSILON);
    }

    // -- DelayEffect --

    #[test]
    fn delay_dry_signal_present() {
        let mut fx = DelayEffect::new(44100);
        fx.set_param("mix", 0.0); // fully dry
        let input = [1.0, 0.5, 0.25, 0.0];
        let mut output = [0.0; 4];
        fx.process(&input, &mut output);
        for i in 0..4 {
            assert!(
                (output[i] - input[i]).abs() < f32::EPSILON,
                "dry sample {i} mismatch"
            );
        }
    }

    #[test]
    fn delay_produces_echo() {
        let sr = 100; // small rate for testability
        let mut fx = DelayEffect::new(sr);
        fx.set_param("time", 0.05); // 5 samples delay
        fx.set_param("feedback", 0.0);
        fx.set_param("mix", 1.0); // fully wet

        // Send an impulse then silence
        let mut input = vec![0.0_f32; 20];
        input[0] = 1.0;
        let mut output = vec![0.0_f32; 20];
        fx.process(&input, &mut output);

        // First sample should be 0 (no delayed signal yet)
        assert!(output[0].abs() < f32::EPSILON, "no echo at t=0");
        // At sample 5 we should see the delayed impulse
        assert!(
            output[5].abs() > 0.5,
            "expected echo at t=5, got {}",
            output[5]
        );
    }

    #[test]
    fn delay_feedback_produces_repeats() {
        let sr = 100;
        let mut fx = DelayEffect::new(sr);
        fx.set_param("time", 0.05); // 5 samples
        fx.set_param("feedback", 0.5);
        fx.set_param("mix", 1.0);

        let mut input = vec![0.0_f32; 20];
        input[0] = 1.0;
        let mut output = vec![0.0_f32; 20];
        fx.process(&input, &mut output);

        // Should have echo at ~5 and another (quieter) at ~10
        assert!(output[5].abs() > 0.5);
        assert!(output[10].abs() > 0.1);
        assert!(output[10].abs() < output[5].abs());
    }

    #[test]
    fn delay_unknown_param_ignored() {
        let mut fx = DelayEffect::new(44100);
        fx.set_param("bogus", 1.0);
        // Should not crash or change behavior
    }

    #[test]
    fn delay_mismatched_buffers_fills_silence() {
        let mut fx = DelayEffect::new(44100);
        let input = [1.0];
        let mut output = [99.0; 2];
        fx.process(&input, &mut output);
        for &s in &output {
            assert!(s.abs() < f32::EPSILON);
        }
    }

    #[test]
    fn delay_rejects_out_of_range_feedback() {
        let mut fx = DelayEffect::new(44100);
        assert!(!fx.set_param("feedback", 2.0));
        assert!((fx.feedback - 0.3).abs() < f32::EPSILON);
        assert!(!fx.set_param("feedback", -1.0));
        assert!((fx.feedback - 0.3).abs() < f32::EPSILON);
    }

    #[test]
    fn delay_rejects_out_of_range_mix() {
        let mut fx = DelayEffect::new(44100);
        assert!(!fx.set_param("mix", 5.0));
        assert!((fx.mix - 0.5).abs() < f32::EPSILON);
        assert!(!fx.set_param("mix", -1.0));
        assert!((fx.mix - 0.5).abs() < f32::EPSILON);
    }

    // -- ReverbEffect --

    #[test]
    fn reverb_impulse_produces_output() {
        let mut fx = ReverbEffect::new(44100);
        fx.set_param("wet", 1.0);

        // Send impulse then silence, collect output
        let mut input = vec![0.0_f32; 4096];
        input[0] = 1.0;
        let mut output = vec![0.0_f32; 4096];
        fx.process(&input, &mut output);

        // After the impulse, there should be non-zero reverb tail
        let tail_energy: f32 = output.iter().skip(100).map(|s| s * s).sum();
        assert!(
            tail_energy > 0.0001,
            "reverb tail should have energy, got {tail_energy}"
        );
    }

    #[test]
    fn reverb_dry_when_wet_zero() {
        let mut fx = ReverbEffect::new(44100);
        fx.set_param("wet", 0.0);

        let input = [0.5_f32, -0.3, 0.8, 0.0];
        let mut output = [0.0; 4];
        fx.process(&input, &mut output);
        for i in 0..4 {
            assert!(
                (output[i] - input[i]).abs() < 0.001,
                "sample {i}: expected ~{}, got {}",
                input[i],
                output[i]
            );
        }
    }

    #[test]
    fn reverb_set_decay() {
        let mut fx = ReverbEffect::new(44100);
        fx.set_param("decay", 0.9);
        // Should not panic, combs updated
        for comb in &fx.combs {
            assert!((comb.feedback - 0.9).abs() < f32::EPSILON);
        }
    }

    #[test]
    fn reverb_set_damping() {
        let mut fx = ReverbEffect::new(44100);
        fx.set_param("damping", 0.8);
        for comb in &fx.combs {
            assert!((comb.damp - 0.8).abs() < f32::EPSILON);
        }
    }

    #[test]
    fn reverb_wet_out_of_range_rejected() {
        let mut fx = ReverbEffect::new(44100);
        assert!(!fx.set_param("wet", 1.5));
        assert!(!fx.set_param("wet", -0.1));
    }

    #[test]
    fn reverb_decay_out_of_range_rejected() {
        let mut fx = ReverbEffect::new(44100);
        assert!(!fx.set_param("decay", 2.0));
        assert!(!fx.set_param("decay", -1.0));
    }

    #[test]
    fn reverb_damping_out_of_range_rejected() {
        let mut fx = ReverbEffect::new(44100);
        assert!(!fx.set_param("damping", 1.1));
        assert!(!fx.set_param("damping", -0.5));
    }

    #[test]
    fn reverb_room_size_out_of_range_rejected() {
        let mut fx = ReverbEffect::new(44100);
        assert!(!fx.set_param("room_size", 5.0));
        assert!(!fx.set_param("room_size", -1.0));
    }

    #[test]
    fn reverb_room_size_valid_updates_combs() {
        let mut fx = ReverbEffect::new(44100);
        assert!(fx.set_param("room_size", 0.7));
        for comb in &fx.combs {
            assert!((comb.feedback - 0.7).abs() < f32::EPSILON);
        }
    }

    #[test]
    fn reverb_unknown_param_ignored() {
        let mut fx = ReverbEffect::new(44100);
        fx.set_param("nonexistent", 1.0);
    }

    #[test]
    fn reverb_mismatched_buffers_fills_silence() {
        let mut fx = ReverbEffect::new(44100);
        let input = [1.0, 0.5];
        let mut output = [99.0; 3];
        fx.process(&input, &mut output);
        for &s in &output {
            assert!(s.abs() < f32::EPSILON);
        }
    }

    // -- EqEffect --

    #[test]
    fn eq_flat_passthrough() {
        let mut fx = EqEffect::new(44100);
        // 0 dB gain = no change
        let input: Vec<f32> = (0..100).map(|i| (i as f32 * 0.1).sin()).collect();
        let mut output = vec![0.0; 100];
        fx.process(&input, &mut output);

        // With 0 dB gain, output should closely match input (biquad is unity)
        let max_diff: f32 = input
            .iter()
            .zip(output.iter())
            .map(|(i, o)| (i - o).abs())
            .fold(0.0_f32, f32::max);
        assert!(
            max_diff < 0.01,
            "flat EQ should pass through, max diff = {max_diff}"
        );
    }

    #[test]
    fn eq_boost_increases_amplitude_at_center() {
        let sr = 44100_u32;
        let freq = 1000.0_f32;

        // Generate sine at center frequency
        let n = 4096;
        let sine: Vec<f32> = (0..n)
            .map(|i| (2.0 * std::f32::consts::PI * freq * i as f32 / sr as f32).sin())
            .collect();

        // Process with +12 dB boost
        let mut fx = EqEffect::new(sr);
        fx.set_param("frequency", freq);
        fx.set_param("gain", 12.0);
        fx.set_param("q", 2.0);

        let mut output = vec![0.0; n];
        fx.process(&sine, &mut output);

        // Measure RMS of second half (after filter settles)
        let half = n / 2;
        let input_rms: f32 =
            (sine[half..].iter().map(|s| s * s).sum::<f32>() / (n - half) as f32).sqrt();
        let output_rms: f32 =
            (output[half..].iter().map(|s| s * s).sum::<f32>() / (n - half) as f32).sqrt();

        assert!(
            output_rms > input_rms * 1.5,
            "EQ boost should increase amplitude: input_rms={input_rms}, output_rms={output_rms}"
        );
    }

    #[test]
    fn eq_cut_decreases_amplitude_at_center() {
        let sr = 44100_u32;
        let freq = 1000.0_f32;
        let n = 4096;
        let sine: Vec<f32> = (0..n)
            .map(|i| (2.0 * std::f32::consts::PI * freq * i as f32 / sr as f32).sin())
            .collect();

        let mut fx = EqEffect::new(sr);
        fx.set_param("frequency", freq);
        fx.set_param("gain", -12.0);
        fx.set_param("q", 2.0);

        let mut output = vec![0.0; n];
        fx.process(&sine, &mut output);

        let half = n / 2;
        let input_rms: f32 =
            (sine[half..].iter().map(|s| s * s).sum::<f32>() / (n - half) as f32).sqrt();
        let output_rms: f32 =
            (output[half..].iter().map(|s| s * s).sum::<f32>() / (n - half) as f32).sqrt();

        assert!(
            output_rms < input_rms * 0.7,
            "EQ cut should decrease amplitude: input_rms={input_rms}, output_rms={output_rms}"
        );
    }

    #[test]
    fn eq_unknown_param_ignored() {
        let mut fx = EqEffect::new(44100);
        fx.set_param("nonexistent", 1.0);
    }

    #[test]
    fn eq_mismatched_buffers_fills_silence() {
        let mut fx = EqEffect::new(44100);
        let input = [1.0];
        let mut output = [99.0; 2];
        fx.process(&input, &mut output);
        for &s in &output {
            assert!(s.abs() < f32::EPSILON);
        }
    }

    #[test]
    fn eq_param_frequency_recomputes() {
        let mut fx = EqEffect::new(44100);
        fx.set_param("gain", 6.0); // non-zero gain so frequency change is visible
        let old_b0 = fx.b0;
        fx.set_param("frequency", 5000.0);
        assert!(
            (fx.b0 - old_b0).abs() > f32::EPSILON,
            "changing frequency should recompute coefficients"
        );
    }

    #[test]
    fn eq_param_q_recomputes() {
        let mut fx = EqEffect::new(44100);
        fx.set_param("gain", 6.0); // non-zero gain so Q matters
        let old_b0 = fx.b0;
        fx.set_param("q", 10.0);
        assert!(
            (fx.b0 - old_b0).abs() > f32::EPSILON,
            "changing Q should recompute coefficients"
        );
    }

    // -- Effect trait object --

    #[test]
    fn trait_object_dispatch() {
        let effects: Vec<Box<dyn Effect>> = vec![
            Box::new(GainEffect::new()),
            Box::new(DelayEffect::new(44100)),
            Box::new(ReverbEffect::new(44100)),
            Box::new(EqEffect::new(44100)),
        ];
        let input = [0.5; 64];
        let mut output = [0.0; 64];
        for mut fx in effects {
            fx.process(&input, &mut output);
            // Just verify no panic
        }
    }

    #[test]
    fn delay_with_zero_rate_outputs_silence() {
        let mut d = DelayEffect::new(0);
        let mut out = [1.0_f32; 4];
        d.process(&[0.5; 4], &mut out);
        assert!(out.iter().all(|&s| s == 0.0));
    }

    #[test]
    fn delay_tolerates_out_of_range_write_position() {
        let mut d = DelayEffect::new(4);
        d.write_pos = d.buffer.len();
        let mut out = [0.0_f32; 2];
        d.process(&[1.0, 1.0], &mut out);
        assert!(d.write_pos < d.buffer.len());
    }

    #[test]
    fn filters_tolerate_out_of_range_position() {
        let mut comb = CombFilter::new(2, 0.5, 0.5);
        comb.pos = 7;
        assert!(comb.process_sample(1.0).abs() < f32::EPSILON);
        assert!(comb.pos < comb.buffer.len());

        let mut ap = AllPassFilter::new(2);
        ap.pos = 7;
        assert!((ap.process_sample(1.0) + 1.0).abs() < f32::EPSILON);
        assert!(ap.pos < ap.buffer.len());
    }

    #[test]
    fn reverb_rejects_out_of_range_room_size() {
        let mut r = ReverbEffect::new(44_100);
        assert!(!r.set_param("room_size", 2.0));
        assert!(
            r.combs
                .iter()
                .all(|c| (c.feedback - 0.5).abs() < f32::EPSILON)
        );
    }

    // -- NaN/Inf rejection --

    #[test]
    fn gain_rejects_nan() {
        let mut fx = GainEffect::new();
        assert!(!fx.set_param("gain", f32::NAN));
        assert!((fx.gain - 1.0).abs() < f32::EPSILON);
    }

    #[test]
    fn gain_rejects_inf() {
        let mut fx = GainEffect::new();
        assert!(!fx.set_param("gain", f32::INFINITY));
        assert!((fx.gain - 1.0).abs() < f32::EPSILON);
        assert!(!fx.set_param("gain", f32::NEG_INFINITY));
        assert!((fx.gain - 1.0).abs() < f32::EPSILON);
    }

    #[test]
    fn delay_rejects_nan_time() {
        let mut fx = DelayEffect::new(44100);
        let old = fx.delay_samples;
        assert!(!fx.set_param("time", f32::NAN));
        assert_eq!(fx.delay_samples, old);
    }

    #[test]
    fn delay_rejects_negative_time() {
        let mut fx = DelayEffect::new(44100);
        let old = fx.delay_samples;
        assert!(!fx.set_param("time", -1.0));
        assert_eq!(fx.delay_samples, old);
    }

    #[test]
    fn delay_rejects_nan_feedback() {
        let mut fx = DelayEffect::new(44100);
        assert!(!fx.set_param("feedback", f32::NAN));
        assert!((fx.feedback - 0.3).abs() < f32::EPSILON);
    }

    #[test]
    fn delay_rejects_inf_mix() {
        let mut fx = DelayEffect::new(44100);
        assert!(!fx.set_param("mix", f32::INFINITY));
        assert!((fx.mix - 0.5).abs() < f32::EPSILON);
    }

    #[test]
    fn reverb_rejects_nan_wet() {
        let mut fx = ReverbEffect::new(44100);
        assert!(!fx.set_param("wet", f32::NAN));
        assert!((fx.wet - 0.3).abs() < f32::EPSILON);
    }

    #[test]
    fn reverb_rejects_inf_decay() {
        let mut fx = ReverbEffect::new(44100);
        assert!(!fx.set_param("decay", f32::INFINITY));
        assert!(
            fx.combs
                .iter()
                .all(|c| (c.feedback - 0.5).abs() < f32::EPSILON)
        );
    }

    #[test]
    fn reverb_rejects_nan_damping() {
        let mut fx = ReverbEffect::new(44100);
        assert!(!fx.set_param("damping", f32::NAN));
        assert!(fx.combs.iter().all(|c| (c.damp - 0.5).abs() < f32::EPSILON));
    }

    #[test]
    fn eq_rejects_nan_frequency() {
        let mut fx = EqEffect::new(44100);
        let old_b0 = fx.b0;
        assert!(!fx.set_param("frequency", f32::NAN));
        assert!((fx.b0 - old_b0).abs() < f32::EPSILON);
    }

    #[test]
    fn eq_rejects_inf_gain() {
        let mut fx = EqEffect::new(44100);
        let old_b0 = fx.b0;
        assert!(!fx.set_param("gain", f32::INFINITY));
        assert!((fx.b0 - old_b0).abs() < f32::EPSILON);
    }

    #[test]
    fn eq_rejects_negative_frequency() {
        let mut fx = EqEffect::new(44100);
        let old_b0 = fx.b0;
        assert!(!fx.set_param("frequency", -100.0));
        assert!((fx.b0 - old_b0).abs() < f32::EPSILON);
    }

    #[test]
    fn eq_rejects_zero_q() {
        let mut fx = EqEffect::new(44100);
        let old_b0 = fx.b0;
        assert!(!fx.set_param("q", 0.0));
        assert!((fx.b0 - old_b0).abs() < f32::EPSILON);
    }

    #[test]
    fn unknown_params_still_accepted() {
        let mut g = GainEffect::new();
        assert!(g.set_param("bogus", 1.0));
        let mut d = DelayEffect::new(44100);
        assert!(d.set_param("bogus", 1.0));
        let mut r = ReverbEffect::new(44100);
        assert!(r.set_param("bogus", 1.0));
        let mut e = EqEffect::new(44100);
        assert!(e.set_param("bogus", 1.0));
    }

    // -- Audio safety: no NaN/Inf in output buffers --

    fn assert_output_finite(label: &str, buf: &[f32]) {
        for (i, &s) in buf.iter().enumerate() {
            assert!(s.is_finite(), "{label}: sample {i} is not finite ({s})");
        }
    }

    fn sine_input(len: usize, freq: f32, rate: f32) -> Vec<f32> {
        (0..len)
            .map(|i| (2.0 * std::f32::consts::PI * freq * i as f32 / rate).sin())
            .collect()
    }

    // --- GainEffect safety ---

    #[test]
    fn gain_extreme_value_output_finite() {
        let mut fx = GainEffect::new();
        fx.set_param("gain", 100.0);
        let input = sine_input(512, 440.0, 44100.0);
        let mut output = vec![0.0; 512];
        fx.process(&input, &mut output);
        assert_output_finite("gain=100", &output);
    }

    #[test]
    fn gain_negative_extreme_output_finite() {
        let mut fx = GainEffect::new();
        fx.set_param("gain", -100.0);
        let input = sine_input(512, 440.0, 44100.0);
        let mut output = vec![0.0; 512];
        fx.process(&input, &mut output);
        assert_output_finite("gain=-100", &output);
    }

    #[test]
    fn gain_zero_input_stays_zero() {
        let mut fx = GainEffect::new();
        fx.set_param("gain", 1000.0);
        let input = vec![0.0; 64];
        let mut output = vec![0.0; 64];
        fx.process(&input, &mut output);
        assert!(output.iter().all(|&s| s == 0.0));
    }

    // --- DelayEffect safety ---

    #[test]
    fn delay_max_feedback_no_nan_after_long_run() {
        let mut fx = DelayEffect::new(44100);
        fx.set_param("feedback", 1.0);
        fx.set_param("mix", 1.0);
        fx.set_param("time", 0.01);
        let impulse = {
            let mut v = vec![0.0_f32; 44100];
            v[0] = 1.0;
            v
        };
        let mut output = vec![0.0; 44100];
        fx.process(&impulse, &mut output);
        assert_output_finite("delay feedback=1.0 after 1s", &output);
    }

    #[test]
    fn delay_feedback_energy_accumulation() {
        let mut fx = DelayEffect::new(44100);
        fx.set_param("feedback", 0.99);
        fx.set_param("mix", 0.5);
        fx.set_param("time", 0.01);
        let input = sine_input(44100 * 5, 440.0, 44100.0);
        let mut output = vec![0.0; 44100 * 5];
        fx.process(&input, &mut output);
        assert_output_finite("delay feedback=0.99 sustained 5s", &output);
    }

    // --- ReverbEffect safety ---

    #[test]
    fn reverb_max_decay_no_nan_after_long_run() {
        let mut fx = ReverbEffect::new(44100);
        fx.set_param("decay", 1.0);
        fx.set_param("wet", 1.0);
        let impulse = {
            let mut v = vec![0.0_f32; 44100 * 2];
            v[0] = 1.0;
            v
        };
        let mut output = vec![0.0; 44100 * 2];
        fx.process(&impulse, &mut output);
        assert_output_finite("reverb decay=1.0 after 2s", &output);
    }

    #[test]
    fn reverb_sustained_loud_input_no_nan() {
        let mut fx = ReverbEffect::new(44100);
        fx.set_param("decay", 0.95);
        fx.set_param("wet", 1.0);
        fx.set_param("damping", 0.0);
        let input = sine_input(44100 * 3, 440.0, 44100.0);
        let mut output = vec![0.0; 44100 * 3];
        fx.process(&input, &mut output);
        assert_output_finite("reverb sustained 3s", &output);
    }

    // --- EqEffect safety ---

    #[test]
    fn eq_extreme_boost_output_finite() {
        let mut fx = EqEffect::new(44100);
        fx.set_param("gain", 48.0);
        fx.set_param("q", 30.0);
        fx.set_param("frequency", 1000.0);
        let input = sine_input(4096, 1000.0, 44100.0);
        let mut output = vec![0.0; 4096];
        fx.process(&input, &mut output);
        assert_output_finite("eq gain=48dB", &output);
    }

    #[test]
    fn eq_extreme_cut_output_finite() {
        let mut fx = EqEffect::new(44100);
        fx.set_param("gain", -96.0);
        fx.set_param("q", 0.1);
        let input = sine_input(4096, 1000.0, 44100.0);
        let mut output = vec![0.0; 4096];
        fx.process(&input, &mut output);
        assert_output_finite("eq gain=-96dB", &output);
    }

    #[test]
    fn eq_nyquist_frequency_output_finite() {
        let mut fx = EqEffect::new(44100);
        fx.set_param("frequency", 22000.0);
        fx.set_param("gain", 24.0);
        let input = sine_input(4096, 20000.0, 44100.0);
        let mut output = vec![0.0; 4096];
        fx.process(&input, &mut output);
        assert_output_finite("eq near nyquist", &output);
    }

    #[test]
    fn eq_very_low_frequency_output_finite() {
        let mut fx = EqEffect::new(44100);
        fx.set_param("frequency", 20.0);
        fx.set_param("gain", 24.0);
        fx.set_param("q", 0.1);
        let input = sine_input(4096, 20.0, 44100.0);
        let mut output = vec![0.0; 4096];
        fx.process(&input, &mut output);
        assert_output_finite("eq freq=20Hz", &output);
    }

    #[test]
    fn eq_rapid_param_changes_no_nan() {
        let mut fx = EqEffect::new(44100);
        let input = sine_input(256, 440.0, 44100.0);
        let mut output = vec![0.0; 256];
        for freq in (100..10000).step_by(500) {
            fx.set_param("frequency", freq as f32);
            fx.set_param("gain", 12.0);
            fx.process(&input, &mut output);
            assert_output_finite(&format!("eq sweep freq={freq}"), &output);
        }
    }

    // --- Effect chaining safety ---

    #[test]
    fn chained_gain_effects_output_finite() {
        let mut g1 = GainEffect::new();
        let mut g2 = GainEffect::new();
        let mut g3 = GainEffect::new();
        g1.set_param("gain", 10.0);
        g2.set_param("gain", 10.0);
        g3.set_param("gain", 10.0);
        let input = sine_input(512, 440.0, 44100.0);
        let mut buf_a = vec![0.0; 512];
        let mut buf_b = vec![0.0; 512];
        g1.process(&input, &mut buf_a);
        assert_output_finite("chain stage 1 (10x)", &buf_a);
        g2.process(&buf_a, &mut buf_b);
        assert_output_finite("chain stage 2 (100x)", &buf_b);
        g3.process(&buf_b, &mut buf_a);
        assert_output_finite("chain stage 3 (1000x)", &buf_a);
    }

    #[test]
    fn gain_into_delay_feedback_loop_finite() {
        let mut gain = GainEffect::new();
        gain.set_param("gain", 5.0);
        let mut delay = DelayEffect::new(44100);
        delay.set_param("feedback", 0.9);
        delay.set_param("mix", 0.8);
        delay.set_param("time", 0.05);
        let input = sine_input(44100, 440.0, 44100.0);
        let mut after_gain = vec![0.0; 44100];
        let mut output = vec![0.0; 44100];
        gain.process(&input, &mut after_gain);
        delay.process(&after_gain, &mut output);
        assert_output_finite("gain(5) into delay(fb=0.9)", &output);
    }

    #[test]
    fn eq_boost_into_reverb_finite() {
        let mut eq = EqEffect::new(44100);
        eq.set_param("gain", 24.0);
        eq.set_param("frequency", 440.0);
        let mut reverb = ReverbEffect::new(44100);
        reverb.set_param("decay", 0.9);
        reverb.set_param("wet", 1.0);
        let input = sine_input(44100 * 2, 440.0, 44100.0);
        let mut after_eq = vec![0.0; 44100 * 2];
        let mut output = vec![0.0; 44100 * 2];
        eq.process(&input, &mut after_eq);
        reverb.process(&after_eq, &mut output);
        assert_output_finite("eq(+24dB) into reverb(0.9)", &output);
    }

    // --- DC offset / silence edge cases ---

    #[test]
    fn all_effects_handle_silence() {
        let input = vec![0.0_f32; 1024];
        let mut output = vec![0.0; 1024];

        let mut g = GainEffect::new();
        g.process(&input, &mut output);
        assert_output_finite("gain silence", &output);

        let mut d = DelayEffect::new(44100);
        d.process(&input, &mut output);
        assert_output_finite("delay silence", &output);

        let mut r = ReverbEffect::new(44100);
        r.process(&input, &mut output);
        assert_output_finite("reverb silence", &output);

        let mut e = EqEffect::new(44100);
        e.process(&input, &mut output);
        assert_output_finite("eq silence", &output);
    }

    #[test]
    fn all_effects_handle_dc_offset() {
        let input = vec![1.0_f32; 4096];
        let mut output = vec![0.0; 4096];

        let mut g = GainEffect::new();
        g.set_param("gain", 2.0);
        g.process(&input, &mut output);
        assert_output_finite("gain dc=1.0", &output);

        let mut d = DelayEffect::new(44100);
        d.set_param("feedback", 0.9);
        d.process(&input, &mut output);
        assert_output_finite("delay dc=1.0", &output);

        let mut r = ReverbEffect::new(44100);
        r.set_param("decay", 0.9);
        r.process(&input, &mut output);
        assert_output_finite("reverb dc=1.0", &output);

        let mut e = EqEffect::new(44100);
        e.set_param("gain", 12.0);
        e.process(&input, &mut output);
        assert_output_finite("eq dc=1.0", &output);
    }

    #[test]
    fn all_effects_handle_max_amplitude_input() {
        let input: Vec<f32> = (0..4096)
            .map(|i| if i % 2 == 0 { 1.0 } else { -1.0 })
            .collect();
        let mut output = vec![0.0; 4096];

        let mut g = GainEffect::new();
        g.set_param("gain", 1.0);
        g.process(&input, &mut output);
        assert_output_finite("gain square", &output);

        let mut d = DelayEffect::new(44100);
        d.set_param("feedback", 0.9);
        d.process(&input, &mut output);
        assert_output_finite("delay square", &output);

        let mut r = ReverbEffect::new(44100);
        r.set_param("decay", 0.9);
        r.process(&input, &mut output);
        assert_output_finite("reverb square", &output);

        let mut e = EqEffect::new(44100);
        e.set_param("gain", 12.0);
        e.process(&input, &mut output);
        assert_output_finite("eq square", &output);
    }
}
