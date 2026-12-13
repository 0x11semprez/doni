#![cfg_attr(coverage_nightly, feature(coverage_attribute))]
pub mod analysis;
pub mod audio;
pub mod checker;
pub mod cli;
pub mod effects;
pub mod error;
pub mod formatter;
pub mod interpreter;
pub mod lexer;
pub mod lsp;
pub mod parser;
pub mod repl;
pub mod runtime;
pub mod sample;
pub mod session;
pub mod stdlib;
