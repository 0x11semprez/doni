//! Semantic tokens that tell the editor which thread each piece of code
//! runs on.
//!
//! Every top-level block runs on its own thread: `constructor` on the file
//! I/O thread, `realtime` on the audio thread and `meta` on the interpreter
//! thread. Identifiers and block keywords inside a block get a modifier
//! naming that thread, so the editor can color them per thread while
//! keywords, strings and numbers keep their usual syntax colors.

use tower_lsp::lsp_types::{
    SemanticToken, SemanticTokenModifier, SemanticTokenType, SemanticTokensLegend,
};

use crate::lexer::{Lexer, Token, TokenKind};

/// Token types, in legend order.
const TYPES: [SemanticTokenType; 5] = [
    SemanticTokenType::VARIABLE,
    SemanticTokenType::FUNCTION,
    SemanticTokenType::METHOD,
    SemanticTokenType::PROPERTY,
    SemanticTokenType::KEYWORD,
];

/// Thread modifiers, in legend order. Bit `i` of a token's modifier set is
/// `MODIFIERS[i]`.
pub const MODIFIERS: [&str; 3] = ["ioThread", "audioThread", "interpreterThread"];

/// The legend advertised in the server capabilities.
pub fn legend() -> SemanticTokensLegend {
    SemanticTokensLegend {
        token_types: TYPES.to_vec(),
        token_modifiers: MODIFIERS
            .iter()
            .map(|m| SemanticTokenModifier::new(m))
            .collect(),
    }
}

/// Thread a block runs on, as an index into [`MODIFIERS`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Thread {
    Io = 0,
    Audio = 1,
    Interpreter = 2,
}

impl Thread {
    const fn of_block(kind: &TokenKind) -> Option<Self> {
        match kind {
            TokenKind::Constructor => Some(Self::Io),
            TokenKind::Realtime => Some(Self::Audio),
            TokenKind::Meta => Some(Self::Interpreter),
            _ => None,
        }
    }

    const fn bit(self) -> u32 {
        1 << self as u32
    }
}

/// Indexes into [`TYPES`].
const VARIABLE: u32 = 0;
const FUNCTION: u32 = 1;
const METHOD: u32 = 2;
const PROPERTY: u32 = 3;
const KEYWORD: u32 = 4;

/// One colored span before delta encoding: 0-based line, UTF-16 start
/// column and length.
#[derive(Debug, PartialEq, Eq)]
struct Span {
    line: u32,
    start: u32,
    length: u32,
    token_type: u32,
    thread: Thread,
}

/// Semantic tokens for `source`, delta-encoded as LSP expects. Empty when
/// the source does not lex.
pub fn tokens(source: &str) -> Vec<SemanticToken> {
    let Ok(tokens) = Lexer::new(source).tokenize() else {
        return Vec::new();
    };
    let lines: Vec<&str> = source.split('\n').collect();
    encode(&spans(&tokens, &lines))
}

/// Walk the tokens, tracking which top-level block each one is in.
fn spans(tokens: &[Token], lines: &[&str]) -> Vec<Span> {
    let mut out = Vec::new();
    let mut depth = 0_usize;
    // Thread of the block whose keyword was seen but whose `{` was not.
    let mut pending: Option<Thread> = None;
    let mut current: Option<Thread> = None;

    for (i, token) in tokens.iter().enumerate() {
        // A block keyword at top level, but not a return type (`-> meta`).
        let after_arrow = i
            .checked_sub(1)
            .and_then(|p| tokens.get(p))
            .is_some_and(|t| t.kind == TokenKind::Arrow);
        if let Some(thread) = Thread::of_block(&token.kind).filter(|_| depth == 0 && !after_arrow) {
            pending = Some(thread);
            out.extend(span(token, lines, KEYWORD, thread));
            continue;
        }
        match &token.kind {
            TokenKind::LeftBrace => {
                if depth == 0 {
                    current = pending.take();
                }
                depth += 1;
            }
            TokenKind::RightBrace => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    current = None;
                }
            }
            // Members can share a keyword's spelling: `kick.play()`.
            kind if *kind == TokenKind::Identifier || follows_dot(tokens, i) => {
                if let Some(thread) = current {
                    let kind = identifier_kind(tokens, i);
                    out.extend(span(token, lines, kind, thread));
                }
            }
            _ => {}
        }
    }
    out
}

/// Whether token `i` is a word right after a `.`.
fn follows_dot(tokens: &[Token], i: usize) -> bool {
    let word = tokens
        .get(i)
        .is_some_and(|t| t.lexeme.starts_with(|c: char| c.is_ascii_alphabetic()));
    word && i
        .checked_sub(1)
        .and_then(|p| tokens.get(p))
        .is_some_and(|t| t.kind == TokenKind::Dot)
}

/// Variable, function, method or property, from the neighbouring tokens.
fn identifier_kind(tokens: &[Token], i: usize) -> u32 {
    let after_dot = follows_dot(tokens, i);
    let called = tokens
        .get(i + 1)
        .is_some_and(|t| t.kind == TokenKind::LeftParen);
    match (after_dot, called) {
        (true, true) => METHOD,
        (true, false) => PROPERTY,
        (false, true) => FUNCTION,
        (false, false) => VARIABLE,
    }
}

/// The span of a single-line token, with columns converted to UTF-16.
fn span(token: &Token, lines: &[&str], token_type: u32, thread: Thread) -> Option<Span> {
    let line_index = token.span.line.checked_sub(1)?;
    let text = lines.get(line_index)?;
    let start: usize = text
        .chars()
        .take(token.span.column.saturating_sub(1))
        .map(char::len_utf16)
        .sum();
    let length: usize = token.lexeme.chars().map(char::len_utf16).sum();
    Some(Span {
        line: u32::try_from(line_index).ok()?,
        start: u32::try_from(start).ok()?,
        length: u32::try_from(length).ok()?,
        token_type,
        thread,
    })
}

/// LSP relative encoding: each token's line and start are deltas from the
/// previous token.
fn encode(spans: &[Span]) -> Vec<SemanticToken> {
    let mut prev_line = 0;
    let mut prev_start = 0;
    spans
        .iter()
        .map(|s| {
            let delta_line = s.line - prev_line;
            let delta_start = if delta_line == 0 {
                s.start - prev_start
            } else {
                s.start
            };
            prev_line = s.line;
            prev_start = s.start;
            SemanticToken {
                delta_line,
                delta_start,
                length: s.length,
                token_type: s.token_type,
                token_modifiers_bitset: s.thread.bit(),
            }
        })
        .collect()
}

#[cfg(test)]
#[cfg_attr(coverage_nightly, coverage(off))]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    fn decoded(source: &str) -> Vec<(u32, u32, u32, u32, u32)> {
        let mut line = 0;
        let mut start = 0;
        tokens(source)
            .into_iter()
            .map(|t| {
                if t.delta_line > 0 {
                    start = 0;
                }
                line += t.delta_line;
                start += t.delta_start;
                (
                    line,
                    start,
                    t.length,
                    t.token_type,
                    t.token_modifiers_bitset,
                )
            })
            .collect()
    }

    #[test]
    fn legend_matches_constants() {
        let legend = legend();
        assert_eq!(
            legend.token_types[METHOD as usize],
            SemanticTokenType::METHOD
        );
        assert_eq!(legend.token_modifiers.len(), 3);
        assert_eq!(legend.token_modifiers[1].as_str(), "audioThread");
    }

    #[test]
    fn each_block_gets_its_thread() {
        let src = "use std::audio\n\
                   constructor {\n    sound kick = load(\"k.wav\")\n}\n\
                   realtime {\n    kick.play()\n    kick.name\n}\n\
                   meta {\n    println << kick\n}\n";
        let io = Thread::Io.bit();
        let audio = Thread::Audio.bit();
        let interp = Thread::Interpreter.bit();
        assert_eq!(
            decoded(src),
            [
                (1, 0, 11, KEYWORD, io),
                (2, 10, 4, VARIABLE, io),
                (4, 0, 8, KEYWORD, audio),
                (5, 4, 4, VARIABLE, audio),
                (5, 9, 4, METHOD, audio),
                (6, 4, 4, VARIABLE, audio),
                (6, 9, 4, PROPERTY, audio),
                (8, 0, 4, KEYWORD, interp),
                (9, 4, 7, VARIABLE, interp),
                (9, 15, 4, VARIABLE, interp),
            ]
        );
    }

    #[test]
    fn nested_braces_stay_in_block_and_code_outside_is_plain() {
        let src = "meta {\n    for (const auto& v : xs) {\n        f(v)\n    }\n    w\n}\nz\n";
        let rows = decoded(src);
        assert!(rows.iter().all(|r| r.4 == Thread::Interpreter.bit()));
        assert!(rows.contains(&(2, 8, 1, FUNCTION, Thread::Interpreter.bit())));
        assert!(rows.contains(&(4, 4, 1, VARIABLE, Thread::Interpreter.bit())));
        assert!(!rows.iter().any(|r| r.0 == 6));
    }

    #[test]
    fn block_signature_is_colored_once_entered() {
        let rows = decoded("realtime() -> music {\n    x\n}\n");
        assert_eq!(rows[0], (0, 0, 8, KEYWORD, Thread::Audio.bit()));
        assert_eq!(rows[1], (1, 4, 1, VARIABLE, Thread::Audio.bit()));
    }

    #[test]
    fn meta_as_return_type_does_not_start_a_block() {
        let rows = decoded("constructor() -> meta {\n    x\n}\n");
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[1], (1, 4, 1, VARIABLE, Thread::Io.bit()));
    }

    #[test]
    fn columns_are_utf16() {
        let rows = decoded("meta {\n    println << \"\u{1f3b5}\" << x\n}\n");
        // 22 characters before x, and the emoji counts as two UTF-16 units.
        assert_eq!(rows.last().unwrap().1, 23);
    }

    #[test]
    fn unlexable_source_has_no_tokens() {
        assert_eq!(tokens("meta { 1 - 2 }").len(), 0);
    }

    #[test]
    fn stray_closing_brace_is_ignored() {
        assert_eq!(decoded("}\nmeta {\n    x\n}\n").len(), 2);
    }

    #[test]
    fn token_on_unknown_line_is_skipped() {
        let tok = Lexer::new("x").tokenize().unwrap().remove(0);
        assert!(span(&tok, &[], VARIABLE, Thread::Io).is_none());
    }
}
