//! The Doni tokenizer. Scans source text character by character and
//! produces a flat list of tokens. Tracks line and column numbers for
//! error reporting.

use crate::error::{DoniError, ErrorCode, ErrorKind, SourceLocation};
use crate::lexer::operators;
use crate::lexer::token::{Span, Token, TokenKind};

/// The lexer. Create one per source string, call [`tokenize`](Self::tokenize)
/// to get the token list. Each Lexer is single-use.
#[derive(Debug)]
pub struct Lexer {
    /// Source text as a Vec of chars (for indexed random access).
    source: Vec<char>,
    /// Tokens accumulated during scanning.
    tokens: Vec<Token>,
    /// Start position (in chars) of the current token being scanned.
    start: usize,
    /// Current read position (in chars).
    current: usize,
    /// Current 1-based line number.
    line: usize,
    /// Current 1-based column number.
    column: usize,
    /// Column where the current token started.
    start_column: usize,
}

#[allow(clippy::indexing_slicing)]
impl Lexer {
    /// Create a new lexer for the given source text. Pre-allocates the
    /// token list assuming roughly one token per four characters.
    pub fn new(source: &str) -> Self {
        Self {
            source: source.chars().collect(),
            tokens: Vec::with_capacity(source.len() / 4 + 1),
            start: 0,
            current: 0,
            line: 1,
            column: 1,
            start_column: 1,
        }
    }

    /// Scan the entire source and return all tokens, ending with Eof.
    /// Returns an error on the first invalid character or unterminated string.
    pub fn tokenize(&mut self) -> Result<Vec<Token>, DoniError> {
        while !self.is_at_end() {
            self.start = self.current;
            self.start_column = self.column;
            self.scan_token()?;
        }

        self.tokens.push(Token {
            kind: TokenKind::Eof,
            lexeme: String::new(),
            span: Span {
                start: self.current,
                end: self.current,
                line: self.line,
                column: self.column,
            },
        });

        Ok(std::mem::take(&mut self.tokens))
    }

    fn scan_token(&mut self) -> Result<(), DoniError> {
        let c = self.advance();

        if let Some((kind, len)) = operators::scan(c, self.peek()) {
            if len == 2 {
                self.advance();
            }
            self.add_token(kind);
            return Ok(());
        }

        match c {
            ' ' | '\r' | '\t' => {}
            '\n' => {
                self.line += 1;
                self.column = 1;
            }
            '(' => self.add_token(TokenKind::LeftParen),
            ')' => self.add_token(TokenKind::RightParen),
            '{' => self.add_token(TokenKind::LeftBrace),
            '}' => self.add_token(TokenKind::RightBrace),
            '.' => self.add_token(TokenKind::Dot),
            ',' => self.add_token(TokenKind::Comma),
            ';' => self.add_token(TokenKind::Semicolon),
            '=' => self.add_token(TokenKind::Equals),
            '-' if self.peek() == '>' => {
                self.advance();
                if self.line == 1 && self.tokens.is_empty() {
                    self.add_token(TokenKind::Arrow);
                    self.skip_whitespace();
                    self.start = self.current;
                    self.start_column = self.column;
                    while !self.is_at_end() && self.peek() != '\n' {
                        self.advance();
                    }
                    self.add_token(TokenKind::MetadataText);
                } else {
                    self.add_token(TokenKind::Arrow);
                }
            }
            ':' if self.peek() == ':' => {
                self.advance();
                self.add_token(TokenKind::DoubleColon);
            }
            ':' => self.add_token(TokenKind::Colon),
            '<' if self.peek() == '<' => {
                self.advance();
                self.add_token(TokenKind::ShiftLeft);
            }
            '<' => self.add_token(TokenKind::LessThan),
            '>' => self.add_token(TokenKind::GreaterThan),
            '?' if self.peek() == '?' => {
                self.advance();
                self.add_token(TokenKind::QuestionQuestion);
            }
            '&' => self.add_token(TokenKind::Ampersand),
            '/' if self.peek() == '/' => {
                while !self.is_at_end() && self.peek() != '\n' {
                    self.advance();
                }
                self.add_token(TokenKind::Comment);
            }
            '"' => self.string()?,
            c if c.is_ascii_digit() => self.number(),
            c if c.is_ascii_alphabetic() || c == '_' => self.identifier(),
            _ => {
                return Err(self
                    .make_error(format!("unexpected character '{c}'"))
                    .with_code(ErrorCode::E001));
            }
        }

        Ok(())
    }

    fn string(&mut self) -> Result<(), DoniError> {
        while !self.is_at_end() && self.peek() != '"' {
            if self.peek() == '\\' {
                self.advance(); // consume backslash
                if self.is_at_end() {
                    return Err(self
                        .make_error("unterminated string".to_string())
                        .with_code(ErrorCode::E004));
                }
                let escaped = self.peek();
                match escaped {
                    '"' | '\\' | 'n' | 't' | 'r' | '0' => {
                        self.advance();
                    }
                    _ => {
                        self.advance();
                        return Err(self
                            .make_error(format!("invalid escape sequence '\\{escaped}'"))
                            .with_code(ErrorCode::E007));
                    }
                }
            } else {
                if self.peek() == '\n' {
                    self.line += 1;
                    self.column = 1;
                }
                self.advance();
            }
        }

        if self.is_at_end() {
            return Err(self
                .make_error("unterminated string".to_string())
                .with_code(ErrorCode::E004));
        }

        self.advance(); // closing "
        self.add_token(TokenKind::StringLiteral);
        Ok(())
    }

    fn number(&mut self) {
        while !self.is_at_end() && self.peek().is_ascii_digit() {
            self.advance();
        }

        if !self.is_at_end() && self.peek() == '.' && self.peek_next().is_ascii_digit() {
            self.advance(); // consume .
            while !self.is_at_end() && self.peek().is_ascii_digit() {
                self.advance();
            }
            self.add_token(TokenKind::FloatLiteral);
        } else {
            self.add_token(TokenKind::IntLiteral);
        }
    }

    fn identifier(&mut self) {
        while !self.is_at_end() && (self.peek().is_ascii_alphanumeric() || self.peek() == '_') {
            self.advance();
        }

        let text: String = self.source[self.start..self.current].iter().collect();
        let kind = TokenKind::keyword_from_str(&text).unwrap_or(TokenKind::Identifier);
        self.add_token(kind);
    }

    fn advance(&mut self) -> char {
        let c = self.source[self.current];
        self.current += 1;
        if c != '\n' {
            self.column += 1;
        }
        c
    }

    fn peek(&self) -> char {
        if self.is_at_end() {
            '\0'
        } else {
            self.source[self.current]
        }
    }

    fn peek_next(&self) -> char {
        if self.current + 1 >= self.source.len() {
            '\0'
        } else {
            self.source[self.current + 1]
        }
    }

    const fn is_at_end(&self) -> bool {
        self.current >= self.source.len()
    }

    fn skip_whitespace(&mut self) {
        while !self.is_at_end() && (self.peek() == ' ' || self.peek() == '\t') {
            self.advance();
        }
    }

    fn add_token(&mut self, kind: TokenKind) {
        let lexeme: String = self.source[self.start..self.current].iter().collect();
        self.tokens.push(Token {
            kind,
            lexeme,
            span: Span {
                start: self.start,
                end: self.current,
                line: self.line,
                column: self.start_column,
            },
        });
    }

    fn make_error(&self, message: String) -> DoniError {
        let source_line = self.current_source_line();
        DoniError::new(ErrorKind::Syntax, message).with_location(SourceLocation {
            line: self.line,
            column: self.start_column,
            file: None,
            source_line: Some(source_line),
        })
    }

    fn current_source_line(&self) -> String {
        let mut line_start = self.start;
        while line_start > 0 && self.source[line_start - 1] != '\n' {
            line_start -= 1;
        }
        let mut line_end = self.current;
        while line_end < self.source.len() && self.source[line_end] != '\n' {
            line_end += 1;
        }
        self.source[line_start..line_end].iter().collect()
    }
}

#[cfg(test)]
#[cfg_attr(coverage_nightly, coverage(off))]
#[allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::print_stdout,
    clippy::semicolon_inside_block
)]
mod tests {
    use super::*;

    fn lex(source: &str) -> Vec<Token> {
        Lexer::new(source).tokenize().unwrap()
    }

    fn token_kinds(source: &str) -> Vec<TokenKind> {
        lex(source).into_iter().map(|t| t.kind).collect()
    }

    #[test]
    fn empty_source() {
        let tokens = lex("");
        assert_eq!(tokens.len(), 1);
        assert_eq!(tokens[0].kind, TokenKind::Eof);
    }

    #[test]
    fn metadata_line() {
        let tokens = lex("-> always be grateful.");
        assert_eq!(tokens[0].kind, TokenKind::Arrow);
        assert_eq!(tokens[1].kind, TokenKind::MetadataText);
        assert_eq!(tokens[1].lexeme, "always be grateful.");
    }

    #[test]
    fn comment() {
        let kinds = token_kinds("// this is a comment");
        assert_eq!(kinds, vec![TokenKind::Comment, TokenKind::Eof]);
    }

    #[test]
    fn use_declaration() {
        let kinds = token_kinds("use std::thread::{ constructor, realtime, actual };");
        assert_eq!(
            kinds,
            vec![
                TokenKind::Use,
                TokenKind::Std,
                TokenKind::DoubleColon,
                TokenKind::Identifier, // thread
                TokenKind::DoubleColon,
                TokenKind::LeftBrace,
                TokenKind::Constructor,
                TokenKind::Comma,
                TokenKind::Realtime,
                TokenKind::Comma,
                TokenKind::Actual,
                TokenKind::RightBrace,
                TokenKind::Semicolon,
                TokenKind::Eof,
            ]
        );
    }

    #[test]
    fn constructor_signature() {
        let kinds = token_kinds("constructor () -> init {");
        assert_eq!(
            kinds,
            vec![
                TokenKind::Constructor,
                TokenKind::LeftParen,
                TokenKind::RightParen,
                TokenKind::Arrow,
                TokenKind::Init,
                TokenKind::LeftBrace,
                TokenKind::Eof,
            ]
        );
    }

    #[test]
    fn static_set_declaration() {
        let kinds = token_kinds("static set navset {");
        assert_eq!(
            kinds,
            vec![
                TokenKind::Static,
                TokenKind::Set,
                TokenKind::Identifier,
                TokenKind::LeftBrace,
                TokenKind::Eof,
            ]
        );
    }

    #[test]
    fn sound_declaration_with_load() {
        let kinds = token_kinds(r#"sound callme = load::("../callme.wav"),"#);
        assert_eq!(
            kinds,
            vec![
                TokenKind::Sound,
                TokenKind::Identifier,
                TokenKind::Equals,
                TokenKind::Load,
                TokenKind::DoubleColon,
                TokenKind::LeftParen,
                TokenKind::StringLiteral,
                TokenKind::RightParen,
                TokenKind::Comma,
                TokenKind::Eof,
            ]
        );
    }

    #[test]
    fn load_without_parens() {
        let kinds = token_kinds(r#"load::"../skit1.wav""#);
        assert_eq!(
            kinds,
            vec![
                TokenKind::Load,
                TokenKind::DoubleColon,
                TokenKind::StringLiteral,
                TokenKind::Eof,
            ]
        );
    }

    #[test]
    fn play_expression() {
        let kinds = token_kinds("play(set1.1)");
        assert_eq!(
            kinds,
            vec![
                TokenKind::Play,
                TokenKind::LeftParen,
                TokenKind::Identifier,
                TokenKind::Dot,
                TokenKind::IntLiteral,
                TokenKind::RightParen,
                TokenKind::Eof,
            ]
        );
    }

    #[test]
    fn method_call_with_args() {
        let kinds = token_kinds("callme.reverb(23, 43, 4, 40);");
        assert_eq!(
            kinds,
            vec![
                TokenKind::Identifier,
                TokenKind::Dot,
                TokenKind::Identifier, // reverb as method, not keyword here
                TokenKind::LeftParen,
                TokenKind::IntLiteral,
                TokenKind::Comma,
                TokenKind::IntLiteral,
                TokenKind::Comma,
                TokenKind::IntLiteral,
                TokenKind::Comma,
                TokenKind::IntLiteral,
                TokenKind::RightParen,
                TokenKind::Semicolon,
                TokenKind::Eof,
            ]
        );
    }

    #[test]
    fn cout_statement() {
        let kinds = token_kinds("cout << set1.1.bpm() << endl;");
        assert_eq!(
            kinds,
            vec![
                TokenKind::Cout,
                TokenKind::ShiftLeft,
                TokenKind::Identifier,
                TokenKind::Dot,
                TokenKind::IntLiteral,
                TokenKind::Dot,
                TokenKind::Identifier,
                TokenKind::LeftParen,
                TokenKind::RightParen,
                TokenKind::ShiftLeft,
                TokenKind::Endl,
                TokenKind::Semicolon,
                TokenKind::Eof,
            ]
        );
    }

    #[test]
    fn return_statement() {
        let kinds = token_kinds("return;");
        assert_eq!(
            kinds,
            vec![TokenKind::Return, TokenKind::Semicolon, TokenKind::Eof]
        );
    }

    #[test]
    fn string_literal_content() {
        let tokens = lex(r#""../callme.wav""#);
        assert_eq!(tokens[0].kind, TokenKind::StringLiteral);
        assert_eq!(tokens[0].lexeme, r#""../callme.wav""#);
    }

    #[test]
    fn float_literal() {
        let tokens = lex("3.14");
        assert_eq!(tokens[0].kind, TokenKind::FloatLiteral);
        assert_eq!(tokens[0].lexeme, "3.14");
    }

    #[test]
    fn int_literal() {
        let tokens = lex("42");
        assert_eq!(tokens[0].kind, TokenKind::IntLiteral);
        assert_eq!(tokens[0].lexeme, "42");
    }

    #[test]
    fn span_tracking() {
        let tokens = lex("use std");
        assert_eq!(tokens[0].span.line, 1);
        assert_eq!(tokens[0].span.column, 1);
        assert_eq!(tokens[1].span.line, 1);
        assert_eq!(tokens[1].span.column, 5);
    }

    #[test]
    fn multiline_span_tracking() {
        let tokens = lex("use\nstd");
        assert_eq!(tokens[0].span.line, 1);
        assert_eq!(tokens[1].span.line, 2);
    }

    #[test]
    fn unterminated_string_error() {
        let result = Lexer::new(r#""unterminated"#).tokenize();
        assert!(result.is_err());
        let err = result.unwrap_err();
        assert_eq!(err.kind, ErrorKind::Syntax);
    }

    #[test]
    fn unexpected_character_error() {
        let result = Lexer::new("@").tokenize();
        assert!(result.is_err());
    }

    #[test]
    fn full_constructor_block() {
        let source = r#"constructor () -> init {
    static set navset {
        sound callme = load::("../callme.wav"),
    }
    return;
}"#;
        let tokens = lex(source);
        let kinds: Vec<_> = tokens.iter().map(|t| &t.kind).collect();
        assert!(kinds.contains(&&TokenKind::Constructor));
        assert!(kinds.contains(&&TokenKind::Static));
        assert!(kinds.contains(&&TokenKind::Set));
        assert!(kinds.contains(&&TokenKind::Return));
        assert!(kinds.contains(&&TokenKind::Eof));
    }

    #[test]
    fn realtime_block() {
        let source = r"realtime () -> music {
    sound callme = play(navset.1);
    callme.reverb(23, 43, 4, 40);
}";
        let tokens = lex(source);
        let kinds: Vec<_> = tokens.iter().map(|t| &t.kind).collect();
        assert!(kinds.contains(&&TokenKind::Realtime));
        assert!(kinds.contains(&&TokenKind::Music));
        assert!(kinds.contains(&&TokenKind::Play));
    }

    #[test]
    fn tokenize_full_example() {
        let source = std::fs::read_to_string("examples/demo.doni");
        if let Ok(source) = source {
            let result = Lexer::new(&source).tokenize();
            assert!(result.is_ok(), "failed to tokenize demo.doni: {result:?}");
            let tokens = result.unwrap();
            assert!(tokens.len() > 10);
            assert_eq!(tokens.last().unwrap().kind, TokenKind::Eof);
        }
    }

    #[test]
    fn colon_token() {
        let kinds = token_kinds("a : b");
        assert_eq!(
            kinds,
            vec![
                TokenKind::Identifier,
                TokenKind::Colon,
                TokenKind::Identifier,
                TokenKind::Eof,
            ]
        );
    }

    #[test]
    fn less_than_and_greater_than() {
        let kinds = token_kinds("vector<double>");
        assert_eq!(
            kinds,
            vec![
                TokenKind::Identifier,
                TokenKind::LessThan,
                TokenKind::Identifier,
                TokenKind::GreaterThan,
                TokenKind::Eof,
            ]
        );
    }

    #[test]
    fn question_question_operator() {
        let kinds = token_kinds("load(\"f\")??");
        assert_eq!(
            kinds,
            vec![
                TokenKind::Load,
                TokenKind::LeftParen,
                TokenKind::StringLiteral,
                TokenKind::RightParen,
                TokenKind::QuestionQuestion,
                TokenKind::Eof,
            ]
        );
    }

    #[test]
    fn ampersand_token() {
        let kinds = token_kinds("const auto& x");
        assert_eq!(
            kinds,
            vec![
                TokenKind::Const,
                TokenKind::Auto,
                TokenKind::Ampersand,
                TokenKind::Identifier,
                TokenKind::Eof,
            ]
        );
    }

    #[test]
    fn for_const_auto_keywords() {
        let kinds = token_kinds("for const auto");
        assert_eq!(
            kinds,
            vec![
                TokenKind::For,
                TokenKind::Const,
                TokenKind::Auto,
                TokenKind::Eof
            ]
        );
    }

    #[test]
    fn multiline_string() {
        let tokens = lex("\"line1\nline2\"");
        assert_eq!(tokens[0].kind, TokenKind::StringLiteral);
    }

    #[test]
    fn escaped_quote_in_string() {
        let tokens = lex(r#""hello \"world\"""#);
        assert_eq!(tokens[0].kind, TokenKind::StringLiteral);
        assert_eq!(tokens[0].lexeme, r#""hello \"world\"""#);
    }

    #[test]
    fn escaped_backslash_in_string() {
        let tokens = lex(r#""path\\to\\file""#);
        assert_eq!(tokens[0].kind, TokenKind::StringLiteral);
        assert_eq!(tokens[0].lexeme, r#""path\\to\\file""#);
    }

    #[test]
    fn escaped_control_chars_in_string() {
        let tokens = lex(r#""line1\nline2\ttab\r\0""#);
        assert_eq!(tokens[0].kind, TokenKind::StringLiteral);
        assert_eq!(tokens[0].lexeme, r#""line1\nline2\ttab\r\0""#);
    }

    #[test]
    fn invalid_escape_sequence_error() {
        let result = Lexer::new(r#""bad\x""#).tokenize();
        assert!(result.is_err());
        let err = result.unwrap_err();
        assert_eq!(err.kind, ErrorKind::Syntax);
        assert!(err.message.contains(r"\x"));
    }

    #[test]
    fn backslash_at_end_of_unterminated_string() {
        let result = Lexer::new(r#""trailing\"#).tokenize();
        assert!(result.is_err());
        let err = result.unwrap_err();
        assert!(err.message.contains("unterminated string"));
    }

    #[test]
    fn escaped_quote_does_not_terminate_string() {
        let tokens = lex(r#""she said \"hi\"" "#);
        assert_eq!(tokens.len(), 2); // StringLiteral + Eof
        assert_eq!(tokens[0].kind, TokenKind::StringLiteral);
    }

    #[test]
    fn string_with_only_escapes() {
        let tokens = lex(r#""\"\\\n\t\r\0""#);
        assert_eq!(tokens[0].kind, TokenKind::StringLiteral);
    }

    #[test]
    fn multiple_strings_with_escapes() {
        let tokens = lex(r#""a\"b" "c\\d""#);
        assert_eq!(tokens[0].kind, TokenKind::StringLiteral);
        assert_eq!(tokens[0].lexeme, r#""a\"b""#);
        assert_eq!(tokens[1].kind, TokenKind::StringLiteral);
        assert_eq!(tokens[1].lexeme, r#""c\\d""#);
    }

    #[test]
    fn single_question_mark_error() {
        let result = Lexer::new("?").tokenize();
        assert!(result.is_err());
    }

    #[test]
    fn peek_at_end_returns_null() {
        let tokens = lex("");
        assert_eq!(tokens.len(), 1);
        assert_eq!(tokens[0].kind, TokenKind::Eof);
    }

    #[test]
    fn error_includes_source_line() {
        let result = Lexer::new("valid @invalid").tokenize();
        assert!(result.is_err());
        let err = result.unwrap_err();
        assert!(err.location.is_some());
        let loc = err.location.unwrap();
        assert!(loc.source_line.is_some());
        assert!(loc.source_line.unwrap().contains("@invalid"));
    }

    #[test]
    fn number_followed_by_dot_at_end() {
        // "42." at end of input: peek_next returns '\0' (not a digit),
        // so 42 is parsed as IntLiteral, dot is separate
        let tokens = Lexer::new("42.").tokenize().unwrap();
        assert!(tokens.iter().any(|t| t.kind == TokenKind::IntLiteral));
        assert!(tokens.iter().any(|t| t.kind == TokenKind::Dot));
    }

    #[test]
    fn every_keyword_round_trips() {
        for word in [
            "use",
            "std",
            "constructor",
            "realtime",
            "actual",
            "static",
            "set",
            "sound",
            "skit",
            "return",
            "play",
            "load",
            "cout",
            "endl",
            "init",
            "music",
            "meta",
            "mut",
            "for",
            "const",
            "auto",
            "if",
            "el",
            "e",
            "switch",
            "case",
            "default",
            "while",
        ] {
            let tokens = Lexer::new(word).tokenize().unwrap();
            assert_ne!(tokens[0].kind, TokenKind::Identifier, "{word}");
        }
    }
}
