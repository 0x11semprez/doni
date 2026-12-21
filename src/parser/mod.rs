//! Parser: transforms a token stream into an abstract syntax tree (AST).
//!
//! Uses recursive descent parsing. The parser reads the flat token list
//! produced by the lexer and builds a tree of [`ast::Statement`] nodes.
//! Parsing errors carry source locations and suggestions for the user.

pub mod ast;
mod expr;
pub mod parse;
