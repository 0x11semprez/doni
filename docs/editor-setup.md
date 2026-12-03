# Editor Setup

Doni ships with editor tooling: an LSP server, a tree-sitter grammar, and a Neovim plugin.

## Neovim / LazyVim

The quickest setup. The Neovim plugin bundles LSP configuration, tree-sitter highlighting, and live eval.

### Install with lazy.nvim

Add to your plugin config (`~/.config/nvim/lua/plugins/doni.lua`):

```lua
return {
  dir = "/path/to/doni/plugin/doni.nvim",
  ft = "doni",
  config = function()
    require("doni").setup()
  end,
}
```

Replace `/path/to/doni` with the actual path to your Doni repo clone.

### What it sets up

- **Filetype detection**: `.doni` files are recognized automatically
- **Syntax highlighting**: tree-sitter-based, covers keywords, strings, numbers, comments, blocks
- **LSP**: diagnostics, completions, hover docs, go-to-definition
- **Live eval**: evaluate Doni code from within the editor

### Key mappings

The plugin sets these defaults for `.doni` files:

| Key | Action |
|-----|--------|
| `<leader>de` | Evaluate current buffer |
| `<leader>ds` | Evaluate visual selection |
| `<leader>di` | Show info for symbol under cursor |

### Troubleshooting

**LSP not starting**: Make sure `doni-lsp` is on your PATH:

```bash
cargo install --path /path/to/doni --bin doni-lsp
which doni-lsp
```

**No syntax highlighting**: tree-sitter parser needs to be compiled:

```bash
cd /path/to/doni/tree-sitter-doni
npm install
npx tree-sitter generate
```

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

## Tree-sitter grammar

The tree-sitter grammar provides fast, incremental syntax highlighting.

### Build from source

```bash
cd tree-sitter-doni
npm install
npx tree-sitter generate
```

### Queries

The grammar ships with highlight queries in `tree-sitter-doni/queries/`:

- `highlights.scm` — syntax highlighting
- `locals.scm` — scope and reference tracking

### Supported syntax elements

- Keywords: `constructor`, `meta`, `realtime`, `use`, `for`, `return`, `const`, `auto`, `sound`, `skit`
- Literals: strings, integers, floats
- Comments: `//` line comments
- Operators: `<<`, `??`
- Types: `vector<double>`, `vector<string>`
- Block structure: braces and indentation
