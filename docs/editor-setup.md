# Editor Setup

Doni ships with editor tooling: an LSP server, a tree-sitter grammar, and a Neovim plugin.

## Neovim / LazyVim

The quickest setup. The Neovim plugin bundles LSP configuration, tree-sitter highlighting, and live eval.

### Install with lazy.nvim

Add to your plugin config (`~/.config/nvim/lua/plugins/doni.lua`):

```lua
return {
  dir = "/path/to/doni/editors/neovim",
  ft = "doni",
  config = function()
    require("doni").setup()
  end,
}
```

Replace `/path/to/doni` with the actual path to your Doni repo clone.

### What it sets up

- Filetype detection for `.doni` files
- Tree-sitter highlighting. The plugin compiles the parser into `editors/neovim/parser/doni.so` the first time it loads, using the `tree-sitter` CLI if it is installed and `cc` otherwise
- LSP: diagnostics, completions, hover docs, go-to-definition, formatting
- Format on save through `doni-lsp`. LazyVim already formats on save, so the plugin skips its own hook when `vim.g.autoformat` is set. Turn it off with `require("doni").setup({ lsp = { format_on_save = false } })`
- Live eval from within the editor

### Key mappings

The plugin sets these defaults for `.doni` files:

| Key | Action |
|-----|--------|
| `<leader>dr` | Run current file |
| `<leader>de` | Evaluate visual selection |
| `<leader>df` | Format current file |

### Commands

| Command | Action |
|---------|--------|
| `:DoniEval` | Run current file |
| `:DoniEvalSelection` | Evaluate selected lines |
| `:DoniFormat` | Format current file |
| `:DoniInstallParser` | Rebuild the tree-sitter parser (run after changing the grammar) |

### Troubleshooting

**LSP not starting**: Make sure `doni-lsp` is on your PATH:

```bash
cargo install --path /path/to/doni --bin doni-lsp
which doni-lsp
```

**No syntax highlighting**: rebuild the parser with `:DoniInstallParser`. It needs either the `tree-sitter` CLI or a C compiler (`cc`) on your PATH.

## LSP server (any editor)

The `doni-lsp` binary works with any editor that supports the Language Server Protocol.

### Install

```bash
cargo install --path . --bin doni-lsp
```

### Capabilities

| Feature | Description |
|---------|-------------|
| Diagnostics | Syntax and semantic errors shown inline |
| Completions | Keywords, built-in functions, variables in scope |
| Hover | Type info and documentation for symbols |
| Go-to-definition | Jump to where a variable was declared |
| Formatting | Whole-document formatting (`textDocument/formatting`) |

### VS Code

Create `.vscode/settings.json`:

```json
{
  "lsp.servers": {
    "doni": {
      "command": "doni-lsp",
      "filetypes": ["doni"]
    }
  }
}
```

Or use a generic LSP client extension and point it at `doni-lsp`.

### Helix

Add to `~/.config/helix/languages.toml`:

```toml
[[language]]
name = "doni"
scope = "source.doni"
file-types = ["doni"]
roots = []
language-servers = ["doni-lsp"]

[language-server.doni-lsp]
command = "doni-lsp"
```

### Zed

Add to your Zed settings:

```json
{
  "lsp": {
    "doni-lsp": {
      "binary": {
        "path": "doni-lsp"
      }
    }
  },
  "languages": {
    "Doni": {
      "language_servers": ["doni-lsp"]
    }
  }
}
```

## Formatter

```bash
doni fmt examples/demo.doni          # format in place
doni fmt --check examples/*.doni     # exit 1 if a file needs formatting
```

The formatter only touches whitespace: 4-space indentation by brace and paren depth, one space between tokens (none around `.`, `::`, `(`, generics), and at most one blank line in a row. Comments and your line breaks stay. If the output would lex differently from the input, it refuses and leaves the file alone.

## Tree-sitter grammar

The tree-sitter grammar provides fast, incremental syntax highlighting. The generated parser (`src/parser.c`) is committed, so you only need to regenerate after editing `grammar.js`:

```bash
cd tree-sitter-doni
tree-sitter generate
tree-sitter test
```

### Queries

The grammar ships with highlight queries in `tree-sitter-doni/queries/`:

- `highlights.scm` — syntax highlighting
- `locals.scm` — scope and reference tracking

### Supported syntax elements

- Keywords: `constructor`, `meta`, `realtime`, `use`, `for`, `return`, `const`, `auto`, `sound`, `skit`
- Print statements: `println`, `print`, `cout` with `<<` and `endl`
- Block signatures: `constructor() -> init { ... }`
- Calls: `load("a.wav")`, `load::"a.wav"`, `std::sin(x)`, `drums.play()`, `pair.0`
- Literals: strings, integers, floats
- Comments: `//` line comments
- Operators: `<<`, `??`, `=`
- Types: `sound`, `skit`, `vector<double>`
- Semicolons are optional, as in the interpreter

## Colors by thread

Each top-level block runs on its own thread, and `doni-lsp` sends semantic tokens that mark the code inside each block with that thread:

| Block         | Thread      | Modifier            | Default color   |
| ------------- | ----------- | ------------------- | --------------- |
| `constructor` | file I/O    | `ioThread`          | blue `#61afef`  |
| `realtime`    | audio       | `audioThread`       | red `#e06c75`   |
| `meta`        | interpreter | `interpreterThread` | green `#98c379` |

Only identifiers and the block keywords are tinted; strings, numbers and other keywords keep the theme's colors.

Neovim: change or disable the colors with `thread_colors` in `setup`, or override the `@lsp.mod.audioThread.doni` (and the two other) highlight groups:

```lua
require("doni").setup({
  thread_colors = { audio = "#ff9e64", io = false },
})
```

VS Code: install the extension from `editors/vscode` (see its README) and override the rules in `editor.semanticTokenColorCustomizations`.
