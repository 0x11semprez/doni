//! Language Server Protocol implementation for Doni.
//!
//! Provides real-time diagnostics, autocompletion, and semantic highlighting
//! for editors that speak LSP (VS Code, Neovim, etc.). Built on `tower-lsp`.

pub mod completions;
pub mod diagnostics;
pub mod semantic;
pub mod server;
