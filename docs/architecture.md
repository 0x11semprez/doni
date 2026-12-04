# Architecture

![Doni architecture](architecture.svg)

Dashed parts are planned. Each one carries the issue that tracks it.

## Editors

You write Doni in the Doni editor (#79), in Neovim, or in VS Code. Neovim and VS Code get highlighting from the tree-sitter grammar and diagnostics, completions and hover from `doni-lsp`. All three color code by track: blue for `constructor`, red for `realtime`, green for `meta`.

When you press Ctrl+S, the editor sends the whole file to `doni session` with `doni/eval` (#78). The session answers with errors, if there are any, and streams what `meta` shows back to a panel in the editor.

## doni session

One process runs for the whole set and owns the sound card (#77). Because it never restarts, the music keeps playing while you change the code.

Each save goes through the same pipeline:

1. The lexer turns the source into tokens.
2. The parser builds the AST.
3. The checker rejects a `realtime` block that would read files, allocate or print (#67).
4. The interpreter runs `constructor` and `meta`.
5. `realtime` is compiled to bytecode (#69).

If any step fails, the errors go back to the editor and the old `realtime` code keeps playing. If they all pass, the new `realtime` is swapped in between two audio cycles, and on the next beat once #80 lands.

## The three tracks

`constructor` loads sounds and sets variables. It runs once, and again only when its code changes. Files are decoded with symphonia on the file I/O thread, and each one is analyzed once for tempo and key (#73).

`realtime` runs on the audio thread, once per cycle of 1024 frames. It must not allocate, lock or do I/O, so it runs as bytecode on a small VM. It drives the mixer, the built-in effects (#70) and the transitions: crossfade, sync, loops (#72). It gets new code and values from `constructor` through the `rtrb` ring buffer and the `HandOff` cell, neither of which takes a lock.

`meta` is read only. It shows tempo, key, Camelot code and the position of each sound, and sees a sound as soon as `constructor` loads it. It reads positions from `realtime` through atomics and cannot change anything there.

## Audio output

The mixer writes to the system default output device through cpal: ALSA or PulseAudio on Linux, CoreAudio on macOS, WASAPI on Windows. When the default device changes, playback follows it (#53).

## Where the code lives

| Part | Path |
|------|------|
| Lexer | `src/lexer/` |
| Parser and AST | `src/parser/` |
| Interpreter | `src/interpreter/` |
| Mixer and audio thread | `src/audio/` |
| Sample loading | `src/sample/` |
| Tempo and key analysis | `src/analysis/` |
| Effects | `src/effects/` |
| LSP server | `src/lsp/`, `src/bin/doni_lsp.rs` |
| REPL | `src/repl/` |
| Editor plugins | `editors/`, `tree-sitter-doni/` |

The diagram is generated as SVG. To edit it, change `docs/architecture.svg` and check the result with `rsvg-convert docs/architecture.svg -o /tmp/arch.png`.
