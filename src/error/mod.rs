//! Error types for Doni.
//!
//! All errors flow through [`DoniError`], which carries the error kind,
//! a human-readable message, an optional source location (line/column),
//! suggestions for how to fix the problem, and an optional error code.
//! Errors are designed to produce helpful diagnostic messages in the REPL,
//! CLI, and editor integrations (LSP/session).

mod report;

pub use report::{DoniError, ErrorCode, ErrorKind, RelatedSpan, SourceLocation, Suggestion};
