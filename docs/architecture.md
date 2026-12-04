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

## Code map: what runs today

The first diagram shows where Doni is going. This one shows the code as it is now, function by function.

![Doni code map](architecture-code.svg)

### From `doni file.doni` to the speakers

1. `main()` reads the arguments with `Cli::parse_from` and calls `run_file`, which reads the file and calls `run_source`.
2. `Lexer::new(source).tokenize()` returns a `Vec<Token>`. `scan_token` reads one token at a time, and `TokenKind::keyword_from_str` tells keywords from identifiers. Each token keeps its `Span` (line and column) for error messages.
3. `Parser::new(tokens).parse()` returns a `Program` with its `use` lines and its three blocks. `parse_block` calls `parse_statement` for each statement, and expressions go through `parse_expr`, `parse_primary` and `parse_dot_access`.
4. `Interpreter::new(PlaybackSink::from_env())` creates the interpreter, and `run` executes the program. `eval_use` checks each `use` line with `resolve_use`. `eval_block` then runs `constructor`, `meta` and `realtime`, in that order and once each.
5. Inside a block, `eval_statement` dispatches to `eval_var_decl`, `eval_println`, `eval_for_loop` or `eval_expr`. A `load()` call goes to `eval_load`, which decodes the file with `SampleLoader::load` (symphonia). A method call such as `drums.play()` goes to `eval_method_call`, then `method_play`.
6. `method_play` builds an `AudioCommand::Play` holding the samples in an `Arc<Vec<f32>>`, so nothing is copied, and passes it to `sink.send`.
7. `PlaybackSink::send` opens the sound card on the first command: `open_device` calls `AudioEngine::new` and `start`. `start` starts the device thread with `DeviceThread::spawn`, and that thread opens the cpal stream with `backend.start(renderer)`.
8. `AudioEngine::send` pushes the command into the `rtrb` ring buffer, which holds 1024 commands.
9. On the audio thread, cpal calls `Renderer::render` for each buffer. It takes the mixer state out of the `HandOff` cell, pops every pending command, applies each one with `MixerState::process_command`, mixes with `mix_into` (resampling, volume, clamping) and puts the state back. It never allocates, locks or does I/O.
10. `render` also updates two atomic counters in `PlaybackStatus`. At the end of `run_source`, `wait_until_finished` polls them through `is_idle` every 20 ms and returns when every sound has finished.

### The other entry points

- `doni` with no arguments starts the REPL. `Repl::run` reads lines, waits for unclosed braces with `input_is_incomplete`, wraps bare statements in `constructor { ... }` with `wrap_for_repl`, then runs the same lexer, parser and interpreter. Variables are kept between lines, and `.clear` calls `Interpreter::reset`.
- `doni-lsp` runs the language server on tokio. Each change to a file calls `analyze_document`, which lexes and parses it and turns errors into diagnostics with `diagnostics::from_doni_error`. Completion, hover, go to definition, semantic tokens (the thread colors) and formatting each have their own function in `src/lsp/`.
- `doni fmt` calls `formatter::format_source` on each file.

### Known gaps in today's code

- `bpm()` returns `240 / duration` and `key()` returns a fixed value, even though `analysis::detect_bpm` and `detect_key` exist (#73).
- `reverb()` and `delay()` check their arguments and do nothing. The effects in `src/effects/builtin.rs` are not connected to the mixer (#70).
- `realtime` runs once, like the other blocks (#69).
- `DoniRuntime` in `src/runtime/engine.rs` still sends commands to a `VecSink`.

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

Both diagrams are SVG files. To edit one, change `docs/architecture.svg` or `docs/architecture-code.svg` and check the result with `rsvg-convert docs/architecture-code.svg -o /tmp/code.png`.
