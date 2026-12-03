# Doni Language Reference

## Program structure

Every Doni program has up to four parts, in order:

1. **Metadata line** (optional): `-> always be grateful.`
2. **Use declarations**: import modules
3. **Blocks**: `constructor`, `meta`, `realtime`

```
-> track title goes here.

use std::audio
use std::io

constructor { ... }
meta { ... }
realtime { ... }
```

All three blocks are optional. A program with just a constructor is valid.

## Use declarations

Import modules with `use`:

```
use std::audio
use std::io
```

Modules provide built-in functions. `std::audio` gives access to `load()` and audio operations. `std::io` provides `println` and output.

## Blocks

### constructor

Runs first. Set up samples, variables, and effects.

```
constructor {
    sound kick = load("samples/kick.wav");
    vector<double> bpm = 128;
    vector<string> title = "my set";
    println << "loaded" << endl;
}
```

### meta

Runs after constructor. Analyze audio, print info, run non-realtime computations.

```
meta {
    println << "ready" << endl;
}
```

### realtime

Runs on the audio thread. Mix samples, apply effects, produce output. Code here must be lock-free: no allocations, no I/O, no blocking calls.

```
realtime {
    // Audio processing happens here
}
```

## Types

### sound

An audio sample handle. Created by loading a file:

```
sound kick = load("kick.wav");
```

### skit

A collection or set of sounds:

```
skit my_set = create_set();
```

### vector\<T\>

Typed values. The type parameter sets the value type:

```
vector<double> bpm = 128;
vector<double> gain = 0.75;
vector<string> name = "track one";
```

`double` holds numbers (integers and floats). `string` holds text.

## Literals

| Type | Examples |
|------|---------|
| Integer | `42`, `128`, `0` |
| Float | `0.75`, `3.14`, `1.0` |
| String | `"hello"`, `"kick.wav"` |

## Output

Print with `println` and the `<<` operator:

```
println << "bpm: " << bpm << endl;
println << "value: " << 42 << endl;
```

`endl` adds a newline.

## Control flow

### for loops

C++-style iteration:

```
for (const auto& item : collection) {
    println << item << endl;
}
```

Qualifiers:
- `auto` — type inference
- `const` — immutable binding
- `&` — reference (no copy)

These can combine: `const auto&` is the most common form.

## Expressions

### Function calls

```
load("file.wav")
abs(-5.0)
min(a, b)
```

### Namespaced calls

```
std::audio::load("file.wav")
```

### Method calls

```
sample.duration()
sample.channels()
```

### Member access

```
info.bpm
info.key
```

### Error propagation

The `??` operator propagates errors, returning a default value on failure instead of crashing:

```
sound s = load("maybe.wav")??;
```

## Comments

Line comments with `//`:

```
// This is a comment
vector<double> x = 42; // inline comment
```

## Standard library functions

### Math

All math functions operate on `double` values.

**abs(x)** — Absolute value.
```
abs(-5.0)   // 5.0
```

**floor(x)** — Round down to nearest integer.
```
floor(3.7)  // 3.0
```

**ceil(x)** — Round up to nearest integer.
```
ceil(3.2)   // 4.0
```

**round(x)** — Round to nearest integer.
```
round(3.5)  // 4.0
```

**min(x, y)** — Return the smaller value.
```
min(3.0, 7.0)  // 3.0
```

**max(x, y)** — Return the larger value.
```
max(3.0, 7.0)  // 7.0
```

**clamp(x, low, high)** — Restrict x to the range [low, high].
```
clamp(15.0, 0.0, 10.0)  // 10.0
```

**db_to_linear(db)** — Convert decibels to linear gain. 0 dB = 1.0, -6 dB ~ 0.5.
```
db_to_linear(-6.0)  // ~0.501
```

**linear_to_db(gain)** — Convert linear gain to decibels.
```
linear_to_db(0.5)  // ~-6.02
```

**bpm_to_ms(bpm, beats)** — Convert a BPM and beat count to milliseconds. Useful for setting delay times.
```
bpm_to_ms(120.0, 1.0)  // 500.0 (one beat at 120 BPM = 500ms)
```

### I/O

**load(path)** — Load an audio file. Supports WAV, FLAC, MP3, OGG, and other formats via symphonia. Path is relative to the .doni file being executed.
```
sound s = load("samples/kick.wav");
```

**info(sample)** — Get analysis info for a loaded sample. Returns duration, sample rate, channel count, estimated BPM, and detected musical key.

**plugin_list()** — List available C++ effect plugins found in `~/.doni/plugins/` and `DONI_PLUGIN_PATH`.

**plugin_path()** — Show the directories searched for plugins.

## Effects

### Built-in effects

Doni ships with four built-in effects:

**Gain** — Volume control.
- `gain`: multiplier (1.0 = unity, 0.5 = half volume)

**Delay** — Echo effect.
- `time`: delay time in samples
- `feedback`: how much signal feeds back (0.0 to 1.0)
- `mix`: dry/wet balance (0.0 = dry, 1.0 = wet)

**Reverb** — Room simulation.
- `decay`: how long the reverb tail lasts (0.0 to 1.0)
- `damping`: high-frequency absorption (0.0 to 1.0)
- `room_size`: size of the simulated space
- `wet`: mix level (0.0 to 1.0)

**EQ** — Parametric equalizer.
- `frequency`: center frequency in Hz
- `gain`: boost/cut in dB
- `q`: bandwidth (higher = narrower)

### C++ plugins

Custom effects are C++ shared libraries (.so on Linux, .dylib on macOS) that expose a flat C interface:

```c
void* create();
void destroy(void* state);
void process(void* state, float* buffer, int num_samples);
void set_param(void* state, const char* name, float value);
```

Place compiled plugins in `~/.doni/plugins/` or set `DONI_PLUGIN_PATH` to additional directories.

## Error handling

Doni reports errors with:
- Error code (e.g., `[E001]`)
- File, line, and column
- Source line with caret pointing to the error
- Context chain showing where the error occurred
- Suggestions for how to fix it

Example error output:
```
[E001] syntax error: unexpected token 'foo'
  --> main.doni:5:3
   |
 5 |   foo bar
   |   ^
   = help: did you mean 'for'?
```
