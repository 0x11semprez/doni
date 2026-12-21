//! Interactive read-eval-print loop for Doni.
//!
//! Reads Doni expressions from stdin, evaluates them, and prints results.
//! Used by `doni --repl` for quick sound experiments.

mod session;

pub use session::Repl;
