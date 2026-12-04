//! Arithmetic, comparison, logic and assignment operators.
//!
//! The lexer asks this table first. It only answers for the operator tokens;
//! everything else (`->`, `<<`, `<`, `=`, `&`, `//`) falls through to the
//! lexer's own rules, so `vector<T>`, `println <<` and `auto&` keep working.

use crate::lexer::token::TokenKind;

/// Match an operator that starts with `c`, given the character after it.
///
/// Returns the token kind and how many characters it spans (1 or 2).
pub(super) fn scan(c: char, next: char) -> Option<(TokenKind, usize)> {
    use TokenKind as K;

    let (kind, len) = match (c, next) {
        ('-', '>') | ('/', '/') => return None,
        ('+', '+') => (K::PlusPlus, 2),
        ('+', '=') => (K::PlusEqual, 2),
        ('+', _) => (K::Plus, 1),
        ('-', '-') => (K::MinusMinus, 2),
        ('-', '=') => (K::MinusEqual, 2),
        ('-', _) => (K::Minus, 1),
        ('*', '=') => (K::StarEqual, 2),
        ('*', _) => (K::Star, 1),
        ('/', '=') => (K::SlashEqual, 2),
        ('/', _) => (K::Slash, 1),
        ('%', _) => (K::Percent, 1),
        ('=', '=') => (K::EqualEqual, 2),
        ('!', '=') => (K::BangEqual, 2),
        ('!', _) => (K::Bang, 1),
        ('<', '=') => (K::LessEqual, 2),
        ('>', '=') => (K::GreaterEqual, 2),
        ('&', '&') => (K::AndAnd, 2),
        ('|', '|') => (K::OrOr, 2),
        ('[', _) => (K::LeftBracket, 1),
        (']', _) => (K::RightBracket, 1),
        _ => return None,
    };
    Some((kind, len))
}

#[cfg(test)]
#[cfg_attr(coverage_nightly, coverage(off))]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;
    use crate::lexer::{Lexer, Token};

    fn lex(source: &str) -> Vec<Token> {
        Lexer::new(source).tokenize().unwrap()
    }

    fn token_kinds(source: &str) -> Vec<TokenKind> {
        lex(source).into_iter().map(|t| t.kind).collect()
    }

    #[test]
    fn two_char_operators() {
        assert_eq!(scan('+', '+'), Some((TokenKind::PlusPlus, 2)));
        assert_eq!(scan('&', '&'), Some((TokenKind::AndAnd, 2)));
        assert_eq!(scan('|', '|'), Some((TokenKind::OrOr, 2)));
    }

    #[test]
    fn leaves_other_tokens_to_the_lexer() {
        assert_eq!(scan('-', '>'), None);
        assert_eq!(scan('/', '/'), None);
        assert_eq!(scan('<', '<'), None);
        assert_eq!(scan('<', ' '), None);
        assert_eq!(scan('=', ' '), None);
        assert_eq!(scan('&', ' '), None);
        assert_eq!(scan('|', ' '), None);
    }

    #[test]
    fn arithmetic_and_comparison_operators() {
        use TokenKind as K;
        let kinds = token_kinds("+ - * / % == != <= >= && || ! += -= *= /= ++ -- [ ]");
        assert_eq!(
            kinds,
            vec![
                K::Plus,
                K::Minus,
                K::Star,
                K::Slash,
                K::Percent,
                K::EqualEqual,
                K::BangEqual,
                K::LessEqual,
                K::GreaterEqual,
                K::AndAnd,
                K::OrOr,
                K::Bang,
                K::PlusEqual,
                K::MinusEqual,
                K::StarEqual,
                K::SlashEqual,
                K::PlusPlus,
                K::MinusMinus,
                K::LeftBracket,
                K::RightBracket,
                K::Eof,
            ]
        );
    }

    #[test]
    fn minus_next_to_arrow() {
        use TokenKind as K;
        let kinds = token_kinds("x - 1\nconstructor() -> init x-->0 a-b");
        assert_eq!(
            kinds,
            vec![
                K::Identifier,
                K::Minus,
                K::IntLiteral,
                K::Constructor,
                K::LeftParen,
                K::RightParen,
                K::Arrow,
                K::Init,
                K::Identifier,
                K::MinusMinus,
                K::GreaterThan,
                K::IntLiteral,
                K::Identifier,
                K::Minus,
                K::Identifier,
                K::Eof,
            ]
        );
    }

    #[test]
    fn less_than_next_to_shift_and_generics() {
        use TokenKind as K;
        let kinds = token_kinds("vector<double> println << a < b <= c & d // x");
        assert_eq!(
            kinds,
            vec![
                K::Identifier,
                K::LessThan,
                K::Identifier,
                K::GreaterThan,
                K::Identifier,
                K::ShiftLeft,
                K::Identifier,
                K::LessThan,
                K::Identifier,
                K::LessEqual,
                K::Identifier,
                K::Ampersand,
                K::Identifier,
                K::Comment,
                K::Eof,
            ]
        );
    }

    #[test]
    fn negative_literal_and_crlf() {
        use TokenKind as K;
        let tokens = lex("{0.1, -0.3}\r\nx");
        let kinds: Vec<_> = tokens.iter().map(|t| t.kind.clone()).collect();
        assert_eq!(
            kinds,
            vec![
                K::LeftBrace,
                K::FloatLiteral,
                K::Comma,
                K::Minus,
                K::FloatLiteral,
                K::RightBrace,
                K::Identifier,
                K::Eof,
            ]
        );
        assert_eq!((tokens[6].span.line, tokens[6].span.column), (2, 1));
    }

    #[test]
    fn single_pipe_is_an_error() {
        assert!(Lexer::new("a | b").tokenize().is_err());
    }
}
