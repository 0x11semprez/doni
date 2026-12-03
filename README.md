# doni

A language for live sound mixing, sample analysis, and audio effects.

Write code, hear audio. No compile step.

## Quick start

```bash
# Install from source
git clone https://github.com/0x11semprez/doni.git
cd doni
cargo install --path .

# Run a file
doni examples/hello.doni

# Start the REPL
doni

# Evaluate an expression
doni -e 'constructor { println << "hello" << endl; }'
```

## Language

Doni programs have three blocks that run in order:

```
-> always be grateful.

use std::audio
use std::io

constructor {
    // Setup: load samples, declare variables, configure effects
    sound kick = load("kick.wav");
    vector<double> bpm = 128;
    println << "bpm: " << bpm << endl;
}

meta {
    // Analysis: BPM detection, key detection, sample info
    println << "analysis done" << endl;
}

realtime {
    // Audio output: mixing, effects, playback
    // Runs on the audio thread — no allocations, no I/O
}
```

### Blocks

| Block | Purpose | Thread |
|-------|---------|--------|
| `constructor` | Load samples, set variables, apply effects | Interpreter |
| `meta` | Analyze audio, print info | Interpreter |
| `realtime` | Mix and play audio | Audio (lock-free) |

### Types

```
sound kick = load("kick.wav");
skit my_set = create_set();
vector<double> bpm = 128;
vector<string> name = "my track";
```

### Control flow

```
for (const auto& sample : samples) {
    println << sample << endl;
}
```

### Error propagation

```
sound s = load("maybe_missing.wav")??;
```

## Standard library

### Math

| Function | Description |
|----------|-------------|
| `abs(x)` | Absolute value |
| `floor(x)` | Round down |
| `ceil(x)` | Round up |
| `round(x)` | Round to nearest |
| `min(x, y)` | Minimum |
| `max(x, y)` | Maximum |
| `clamp(x, min, max)` | Clamp to range |
| `db_to_linear(db)` | Decibels to linear gain |
| `linear_to_db(linear)` | Linear gain to decibels |
| `bpm_to_ms(bpm, beats)` | BPM + beat count to milliseconds |

### I/O

| Function | Description |
|----------|-------------|
| `load(path)` | Load an audio file, returns a sample handle |
| `info(sample)` | Get sample info (duration, rate, channels, BPM, key) |
| `plugin_list()` | List available effect plugins |
| `plugin_path()` | Show plugin search paths |

## Built-in effects

| Effect | Parameters |
|--------|-----------|
| Gain | `gain` |
| Delay | `time`, `feedback`, `mix` |
| Reverb | `decay`, `damping`, `room_size`, `wet` |
| EQ | `frequency`, `gain`, `q` |

C++ effect plugins go in `~/.doni/plugins/` or directories in `DONI_PLUGIN_PATH`.

## CLI

```
doni                      Start the REPL
doni <file.doni>          Run a file
doni -e "<code>"          Evaluate inline code
doni --version            Print version
doni --help               Show usage
doni --dump-tokens <file> Dump lexer output
doni --dump-ast <file>    Dump parser output
```

## REPL commands

```
doni> .help       Show commands
doni> .env        Show variables
doni> .history    Show input history
doni> .clear      Clear screen
doni> .quit       Exit
```

## Editor support

### Neovim / LazyVim

```lua
-- lua/plugins/doni.lua
return {
  dir = "path/to/doni/editors/doni.nvim",
  ft = "doni",
  config = function()
    require("doni").setup()
  end,
}
```

Features: LSP diagnostics, completions, hover, go-to-definition, syntax highlighting via tree-sitter, live eval.

### LSP server

```bash
cargo install --path . --bin doni-lsp
```

Works with any LSP-compatible editor (Neovim, VS Code, Helix, Zed).

## Architecture

Three threads, lock-free communication:

```
┌─────────────┐     rtrb ring buffer     ┌──────────────┐
│ Interpreter  │ ──────────────────────── │ Audio thread  │
│   thread     │     AudioCommand msgs    │   (cpal)      │
└─────────────┘                           └──────────────┘
       │
       │  channels
       ▼
┌─────────────┐
│  File I/O    │
│   thread     │
└─────────────┘
```

- **Interpreter thread**: lexer, parser, eval, REPL
- **Audio thread**: cpal callback, mixing, effects (zero-allocation, lock-free)
- **File I/O thread**: sample loading via symphonia

## Building

```bash
cargo build           # Debug build
cargo build --release # Release build (optimized, stripped)
cargo test            # Run all tests
cargo clippy -- -D warnings
cargo fmt --check
```

## License

Apache-2.0
