//! Tree-walking interpreter for Doni.
//!
//! Evaluates the AST produced by the parser. The interpreter manages an
//! environment of variable bindings, evaluates expressions, and sends
//! audio commands (play, stop, volume) to the audio engine through a
//! [`CommandSink`] trait so the audio subsystem can be swapped out in tests.

mod environment;
mod eval;
mod fallible;
mod ops;
mod types;
mod value;

pub use eval::{CommandSink, Interpreter, Output, VecSink};
pub use value::Value;
