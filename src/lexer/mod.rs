//! Lexer: turns Doni source text into a sequence of tokens.
//!
//! The lexer scans the input character by character, producing [`Token`]s
//! that carry a [`TokenKind`], the original text (lexeme), and a [`Span`]
//! with line/column information for error reporting.

mod operators;
mod token;
mod tokenizer;

pub use token::{Span, Token, TokenKind};
pub use tokenizer::Lexer;
