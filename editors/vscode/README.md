# Doni for VS Code

Highlighting, language server features, and one color per thread for `.doni` files.

Each top-level block runs on its own thread, and `doni-lsp` marks the code inside it so it gets that thread's color:

| Block         | Thread      | Default color |
| ------------- | ----------- | ------------- |
| `constructor` | file I/O    | blue `#61afef` |
| `realtime`    | audio       | red `#e06c75` |
| `meta`        | interpreter | green `#98c379` |

## Install from source

```bash
cargo install --path ../..        # puts doni and doni-lsp on your PATH
cd editors/vscode
npm install
npx @vscode/vsce package          # builds doni-0.1.0.vsix
code --install-extension doni-0.1.0.vsix
```

Set `doni.lsp.path` if `doni-lsp` is not on your `PATH`.

## Change the thread colors

In `settings.json`:

```json
"editor.semanticTokenColorCustomizations": {
  "rules": {
    "*.audioThread:doni": "#ff9e64"
  }
}
```
