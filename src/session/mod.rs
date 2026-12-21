//! Editor session protocol: a lightweight JSON-RPC channel over stdio.
//!
//! An editor (like a future `LazyVim` plugin) communicates with a running
//! Doni process through [`Session`]. The editor sends requests (run file,
//! set volume) and Doni sends back diagnostics, output, and playback state.

mod protocol;
mod server;

pub use server::Session;
