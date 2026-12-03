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

## C++ plugin effects

Doni loads custom effects from C++ shared libraries. This lets you write performance-critical audio processing in C++ and use it from Doni.

### Plugin locations

Doni searches for plugins in:

1. `~/.doni/plugins/`
2. Every directory in the `DONI_PLUGIN_PATH` environment variable (colon-separated)

```bash
export DONI_PLUGIN_PATH="/usr/local/lib/doni-plugins:/home/user/my-plugins"
```

### Plugin interface

A plugin is a shared library (.so on Linux, .dylib on macOS) that exports four C functions:

```c
// Allocate and return plugin state
void* create();

// Free plugin state
void destroy(void* state);

// Process audio buffer in place
void process(void* state, float* buffer, int num_samples);

// Set a named parameter
void set_param(void* state, const char* name, float value);
```

### Example plugin: bitcrusher

```c
// bitcrusher.c
#include <stdlib.h>
#include <math.h>

typedef struct {
    float bits;
    float rate;
} BitcrusherState;

void* create() {
    BitcrusherState* s = calloc(1, sizeof(BitcrusherState));
    s->bits = 16.0f;
    s->rate = 1.0f;
    return s;
}

void destroy(void* state) {
    free(state);
}

void process(void* state, float* buffer, int num_samples) {
    BitcrusherState* s = (BitcrusherState*)state;
    float step = powf(2.0f, s->bits);
    float held = 0.0f;
    int hold_counter = 0;

    for (int i = 0; i < num_samples; i++) {
        if (hold_counter <= 0) {
            held = roundf(buffer[i] * step) / step;
            hold_counter = (int)s->rate;
        }
        buffer[i] = held;
        hold_counter--;
    }
}

void set_param(void* state, const char* name, float value) {
    BitcrusherState* s = (BitcrusherState*)state;
    if (strcmp(name, "bits") == 0) s->bits = value;
    else if (strcmp(name, "rate") == 0) s->rate = value;
}
```

Build it:

```bash
# Linux
gcc -shared -fPIC -o bitcrusher.so bitcrusher.c -lm

# macOS
gcc -shared -fPIC -o bitcrusher.dylib bitcrusher.c -lm
```

Install it:

```bash
mkdir -p ~/.doni/plugins
cp bitcrusher.so ~/.doni/plugins/
```

### Listing plugins

From Doni code:

```
constructor {
    plugin_list();
    plugin_path();
}
```

From the CLI, run a quick check:

```bash
doni -e 'constructor { plugin_list(); }'
```

### Safety notes

- Plugins run native code with full system access. Only install plugins you trust.
- A plugin that writes outside its buffer or leaks memory will crash or corrupt the audio thread.
- Doni loads plugins at startup. Add or remove plugins, then restart.
