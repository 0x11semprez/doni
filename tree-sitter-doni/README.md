# tree-sitter-doni

Tree-sitter grammar for the [Doni](https://github.com/0x11semprez/doni) language.

## Install with nvim-treesitter

Add this to your Neovim config (Lua):

```lua
local parser_config = require("nvim-treesitter.parsers").get_parser_configs()

parser_config.doni = {
  install_info = {
    url = "https://github.com/0x11semprez/doni",
    files = { "tree-sitter-doni/src/parser.c" },
    location = "tree-sitter-doni",
    branch = "main",
  },
  filetype = "doni",
}

vim.filetype.add({
  extension = {
    doni = "doni",
  },
})
```

Then run `:TSInstall doni`.

## Generate the parser

```bash
cd tree-sitter-doni
npx tree-sitter generate
npx tree-sitter test
```

## Highlights

The `queries/highlights.scm` file provides syntax highlighting for all Doni constructs:
keywords, blocks, types, functions, strings, numbers, comments, and operators.
