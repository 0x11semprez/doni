//! Built-in pure-Rust audio effects that bypass the C++ FFI plugin path.
//!
//! Each effect implements the [`Effect`] trait: process an f32 audio buffer
//! and accept named parameters at runtime.

/// Trait for built-in audio effects. All implementations must be safe for
/// real-time use: no allocations, no locks, no I/O in `process`.
pub trait Effect: std::fmt::Debug + Send {
    /// Process audio from `input` into `output`. Both slices must be the same
    /// length; if they differ, output is filled with silence.
    fn process(&mut self, input: &[f32], output: &mut [f32]);

    /// Set a named parameter. Unknown names are silently ignored.
    fn set_param(&mut self, name: &str, value: f32);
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

    fn set_param(&mut self, name: &str, value: f32) {
        if name == "gain" {
            self.gain = value;
        }
    }
}


// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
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
    fn delay_clamps_feedback() {
        let mut fx = DelayEffect::new(44100);
        fx.set_param("feedback", 2.0);
        assert!((fx.feedback - 1.0).abs() < f32::EPSILON);
        fx.set_param("feedback", -1.0);
        assert!(fx.feedback.abs() < f32::EPSILON);
    }

    #[test]
    fn delay_clamps_mix() {
        let mut fx = DelayEffect::new(44100);
        fx.set_param("mix", 5.0);
        assert!((fx.mix - 1.0).abs() < f32::EPSILON);
        fx.set_param("mix", -1.0);
        assert!(fx.mix.abs() < f32::EPSILON);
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
}
