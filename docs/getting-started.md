# Getting Started with Doni

## Install

```bash
git clone https://github.com/0x11semprez/doni.git
cd doni
cargo install --path .
```

This builds two binaries:

- `doni` — the language runtime and REPL
- `doni-lsp` — the language server for editor integration

## Your first program

Create a file called `hello.doni`:

```
-> my first program.

use std::io

constructor {
    println << "hello from doni" << endl;
}
```

Run it:

```bash
doni hello.doni
```

Output:

```
hello from doni
```

## Working with samples

Load an audio file and inspect it:

```
use std::audio
use std::io

constructor {
    sound kick = load("kick.wav");
    println << "loaded kick" << endl;
}

meta {
    println << "analysis complete" << endl;
}
```

The `load` function supports WAV, FLAC, MP3, OGG, and other common formats. Paths are relative to the `.doni` file.

## Variables

Doni uses typed variables with C++ vector syntax:

```
constructor {
    vector<double> bpm = 128;
    vector<double> gain = 0.75;
    vector<string> title = "late night set";

    println << "bpm: " << bpm << endl;
    println << "gain: " << gain << endl;
    println << "title: " << title << endl;
}
```

Types:
- `double` — numbers (integers and floats)
- `string` — text
- `sound` — audio sample handle
- `skit` — collection of sounds

## Using the REPL

Start the interactive REPL:

```bash
doni
```

You get a prompt where you can type Doni code:

```
doni> constructor { println << "hello" << endl; }
hello
doni> .help
```

REPL commands start with a dot:

| Command | What it does |
|---------|-------------|
| `.help` | Show available commands |
| `.env` | Show all defined variables |
| `.history` | Show input history |
| `.clear` | Clear the screen |
| `.quit` | Exit the REPL |

## Math functions

Doni includes math functions useful for audio work:

```
constructor {
    vector<double> gain_db = -6.0;
    vector<double> gain_linear = db_to_linear(gain_db);
    println << "linear gain: " << gain_linear << endl;

    vector<double> delay_ms = bpm_to_ms(120.0, 1.0);
    println << "quarter note delay: " << delay_ms << "ms" << endl;
}
```

## Debug tools

Dump the lexer output for a file:

```bash
doni --dump-tokens hello.doni
```

Dump the parser AST:

```bash
doni --dump-ast hello.doni
```

## Error messages

Doni gives detailed errors when something goes wrong:

```
[E001] syntax error: unexpected token 'foo'
  --> hello.doni:5:3
   |
 5 |   foo bar
   |   ^
   = help: did you mean 'for'?
```

Errors include the file, line, column, the source line with a caret, and a suggestion when possible.

## Next steps

- [Language Reference](language-reference.md) — full syntax and standard library docs
- [Effects Guide](effects-guide.md) — using built-in and plugin effects
- [Editor Setup](editor-setup.md) — Neovim, LSP, and tree-sitter
