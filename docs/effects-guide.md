# Effects Guide

Doni processes audio through effect chains. Effects modify an audio buffer in place: they read samples, transform them, and write the result back.

## Built-in effects

### Gain

Volume control. Multiplies every sample by the gain value.

| Parameter | Range | Default | Description |
|-----------|-------|---------|-------------|
| `gain` | 0.0+ | 1.0 | Volume multiplier. 1.0 = no change, 0.5 = half volume, 2.0 = double |

A gain of 0.0 produces silence. Values above 1.0 boost the signal and can cause clipping.

### Delay

Repeating echo effect. Stores audio in a buffer and plays it back after a set time.

| Parameter | Range | Default | Description |
|-----------|-------|---------|-------------|
| `time` | 1+ | 22050 | Delay time in samples (at 44100 Hz, 22050 = 500ms) |
| `feedback` | 0.0–1.0 | 0.3 | How much delayed signal feeds back into the buffer |
| `mix` | 0.0–1.0 | 0.5 | Dry/wet balance. 0.0 = all dry, 1.0 = all wet |

Convert BPM to delay time with `bpm_to_ms`:

```
vector<double> quarter_note_ms = bpm_to_ms(120.0, 1.0);
// quarter_note_ms = 500.0
// At 44100 Hz: 500ms * 44.1 = 22050 samples
```

Feedback above 0.9 produces long tails that build up. At 1.0 the echoes never decay.

### Reverb

Room simulation using a network of allpass and comb filters.

| Parameter | Range | Default | Description |
|-----------|-------|---------|-------------|
| `decay` | 0.0–1.0 | 0.5 | How long the reverb tail lasts |
| `damping` | 0.0–1.0 | 0.5 | High-frequency absorption. Higher = warmer, darker sound |
| `room_size` | 0.0+ | 0.8 | Size of the simulated space |
| `wet` | 0.0–1.0 | 0.3 | Mix level. 0.0 = dry, 1.0 = fully wet |

Short decay and small room size simulate a closet or small booth. Long decay and large room size simulate a hall or cathedral.

### EQ (Parametric Equalizer)

Boost or cut frequencies with adjustable bandwidth.

| Parameter | Range | Default | Description |
|-----------|-------|---------|-------------|
| `frequency` | 20.0–20000.0 | 1000.0 | Center frequency in Hz |
| `gain` | any | 0.0 | Boost or cut in dB. Positive = boost, negative = cut |
| `q` | 0.1+ | 0.707 | Bandwidth. Higher Q = narrower band. 0.707 = gentle slope |

Common uses:
- Cut low rumble: frequency = 80, gain = -12, q = 1.0
- Boost vocal presence: frequency = 3000, gain = 3, q = 1.5
- Cut harsh frequencies: frequency = 4000, gain = -6, q = 2.0

## Adding effects

New effects are implemented in Rust in `src/effects/builtin.rs`. Each effect implements the `Effect` trait with `process` and `set_param` methods. The `process` method must be real-time safe: no allocations, no locks, no I/O. Pre-allocate buffers (delay lines, filter state) in the constructor.
