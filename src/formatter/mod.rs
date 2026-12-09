//! Source formatter for Doni.
//!
//! Works on the token stream rather than the AST so comments and the
//! author's line breaks survive. The formatter only changes whitespace:
//! indentation, spacing between tokens on a line, and blank lines. The
//! result is re-lexed and compared against the input tokens, so a bug in the
//! layout rules returns an error instead of changing the program.

use crate::error::{DoniError, ErrorCode, ErrorKind};
use crate::lexer::{Lexer, Token, TokenKind};

/// Number of spaces per indentation level.
pub const INDENT_WIDTH: usize = 4;

/// Format Doni source code.
///
/// Returns the formatted text, always ending with a single newline. Fails if
/// the source does not lex.
pub fn format_source(source: &str) -> Result<String, DoniError> {
    let normalized;
    let input = if source.contains('\r') {
        normalized = source.replace('\r', "");
        &normalized
    } else {
        source
    };
    let tokens = Lexer::new(input).tokenize()?;
    let formatted = layout(&tokens);

    verify(&tokens, formatted)
}

/// Check that `formatted` lexes to the same tokens as the original source.
fn verify(tokens: &[Token], formatted: String) -> Result<String, DoniError> {
    let reformatted_tokens = Lexer::new(&formatted).tokenize()?;
    if same_tokens(tokens, &reformatted_tokens) {
        Ok(formatted)
    } else {
        Err(DoniError::new(
            ErrorKind::Syntax,
            "formatter changed the meaning of the source; file left untouched".to_string(),
        )
        .with_code(ErrorCode::E001))
    }
}

fn same_tokens(a: &[Token], b: &[Token]) -> bool {
    a.len() == b.len()
        && a.iter()
            .zip(b)
            .all(|(x, y)| x.kind == y.kind && x.lexeme == y.lexeme)
}

/// Last source line a token occupies (strings may span lines).
fn end_line(token: &Token) -> usize {
    token.span.line + token.lexeme.matches('\n').count()
}

fn layout(tokens: &[Token]) -> String {
    let lines = group_by_line(tokens);
    let mut out =
        String::with_capacity(tokens.iter().map(|t| t.lexeme.len() + 1).sum::<usize>() * 5 / 4);
    let mut depth: usize = 0;
    let mut prev: Option<&[&Token]> = None;

    for (first, line) in lines.iter().filter_map(|l| Some((l.first()?, l))) {
        if let Some(prev_line) = prev {
            let prev_last = prev_line.last().map_or(0, |t| end_line(t));
            let gap = first.span.line.saturating_sub(prev_last + 1);
            let after_open = prev_line
                .last()
                .is_some_and(|t| t.kind == TokenKind::LeftBrace);
            let before_close = first.kind == TokenKind::RightBrace;
            if gap > 0 && !after_open && !before_close {
                out.push('\n');
            }
        }

        let leading_closers = line.iter().take_while(|t| is_closer(&t.kind)).count();
        let indent = depth.saturating_sub(leading_closers);
        push_spaces(&mut out, indent * INDENT_WIDTH);

        let mut before: Option<&Token> = None;
        for token in line {
            if before.is_some_and(|b| needs_space(b, token)) {
                out.push(' ');
            }
            before = Some(token);
            out.push_str(&token.lexeme);

            if is_opener(&token.kind) {
                depth += 1;
            } else if is_closer(&token.kind) {
                depth = depth.saturating_sub(1);
            }
        }
        out.push('\n');
        prev = Some(line);
    }

    out
}

/// Append `n` spaces without allocating a temporary string.
fn push_spaces(out: &mut String, n: usize) {
    const SPACES: &str = "                                ";
    let mut left = n;
    while left > 0 {
        let chunk = left.min(SPACES.len());
        out.push_str(&SPACES[..chunk]);
        left -= chunk;
    }
}

fn group_by_line(tokens: &[Token]) -> Vec<Vec<&Token>> {
    let mut lines: Vec<Vec<&Token>> = Vec::new();
    let mut current_line = 0;

    for token in tokens {
        if token.kind == TokenKind::Eof {
            break;
        }
        match lines.last_mut() {
            Some(line) if token.span.line <= current_line => line.push(token),
            _ => lines.push(vec![token]),
        }
        current_line = end_line(token);
    }

    lines
}

fn is_opener(kind: &TokenKind) -> bool {
    matches!(kind, TokenKind::LeftBrace | TokenKind::LeftParen)
}

fn is_closer(kind: &TokenKind) -> bool {
    matches!(kind, TokenKind::RightBrace | TokenKind::RightParen)
}

fn is_word(kind: &TokenKind) -> bool {
    !matches!(
        kind,
        TokenKind::Arrow
            | TokenKind::MetadataText
            | TokenKind::StringLiteral
            | TokenKind::IntLiteral
            | TokenKind::FloatLiteral
            | TokenKind::DoubleColon
            | TokenKind::Colon
            | TokenKind::ShiftLeft
            | TokenKind::LessThan
            | TokenKind::GreaterThan
            | TokenKind::Equals
            | TokenKind::Dot
            | TokenKind::Comma
            | TokenKind::Semicolon
            | TokenKind::QuestionQuestion
            | TokenKind::Ampersand
            | TokenKind::LeftParen
            | TokenKind::RightParen
            | TokenKind::LeftBrace
            | TokenKind::RightBrace
            | TokenKind::Comment
            | TokenKind::Eof
    ) && !is_operator(kind)
}

/// Arithmetic, comparison, logic and assignment operators.
const fn is_operator(kind: &TokenKind) -> bool {
    use TokenKind as K;

    matches!(
        kind,
        K::Plus
            | K::Minus
            | K::Star
            | K::Slash
            | K::Percent
            | K::EqualEqual
            | K::BangEqual
            | K::LessEqual
            | K::GreaterEqual
            | K::AndAnd
            | K::OrOr
            | K::Bang
            | K::PlusEqual
            | K::MinusEqual
            | K::StarEqual
            | K::SlashEqual
            | K::PlusPlus
            | K::MinusMinus
            | K::LeftBracket
            | K::RightBracket
    )
}

/// Whether a single space goes between two adjacent tokens on one line.
fn needs_space(before: &Token, after: &Token) -> bool {
    use TokenKind as K;

    let tight = match (&before.kind, &after.kind) {
        // Trailing comment and `for (`, `if (`...: keep one space.
        (_, K::Comment) | (K::For | K::If | K::El | K::While | K::Switch, K::LeftParen) => false,
        // Punctuation that hugs its neighbours, generics (vector<double>),
        // reference bindings (auto& x) and empty blocks ({}).
        (
            _,
            K::Semicolon
            | K::Comma
            | K::RightParen
            | K::Dot
            | K::QuestionQuestion
            | K::DoubleColon
            | K::LessThan
            | K::GreaterThan
            | K::Ampersand
            // Indexing (xs[i]) and postfix x++ / x--.
            | K::LeftBracket
            | K::RightBracket
            | K::PlusPlus
            | K::MinusMinus,
        )
        // Prefix !x and the inside of xs[i].
        | (K::DoubleColon | K::Dot | K::LeftParen | K::LessThan | K::LeftBracket | K::Bang, _)
        | (K::LeftBrace, K::RightBrace) => true,
        // Calls and block signatures: load(...), constructor()
        (kind, K::LeftParen) => is_word(kind),
        _ => false,
    };
    !tight
}

#[cfg(test)]
#[cfg_attr(coverage_nightly, coverage(off))]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    fn fmt(source: &str) -> String {
        format_source(source).unwrap()
    }

    #[test]
    fn reindents_blocks() {
        let input = "constructor {\nsound a = load(\"a.wav\")\n      a.play()\n}\n";
        let expected = "constructor {\n    sound a = load(\"a.wav\")\n    a.play()\n}\n";
        assert_eq!(fmt(input), expected);
    }

    #[test]
    fn control_flow_keywords_keep_space_before_paren() {
        let input = "meta {\nif(a){\n}el(b){\n}e{\n}\nwhile(a){\n}\nswitch(a){\n}\n}\n";
        let expected = "meta {\n    if (a) {\n    } el (b) {\n    } e {\n    }\n    while (a) {\n    }\n    switch (a) {\n    }\n}\n";
        assert_eq!(fmt(input), expected);
    }

    #[test]
    fn normalizes_spacing() {
        let input = "meta {\n  println<<\"bpm: \"  <<  x.bpm( )<<endl ;\n}\n";
        let expected = "meta {\n    println << \"bpm: \" << x.bpm() << endl;\n}\n";
        assert_eq!(fmt(input), expected);
    }

    #[test]
    fn formats_generics_and_for_loops() {
        let input = "meta {\nvector < double > xs = s.arraySamples()\nfor(const auto & v:xs){\nprint << v\n}\n}\n";
        let expected = "meta {\n    vector<double> xs = s.arraySamples()\n    for (const auto& v : xs) {\n        print << v\n    }\n}\n";
        assert_eq!(fmt(input), expected);
    }

    #[test]
    fn keeps_comments_and_collapses_blank_lines() {
        let input = "// header\n\n\n\nuse std::audio\n\n\nconstructor {\n\n    // load\n    sound a = load(\"a.wav\")   // trailing\n\n}\n";
        let expected = "// header\n\nuse std::audio\n\nconstructor {\n    // load\n    sound a = load(\"a.wav\") // trailing\n}\n";
        assert_eq!(fmt(input), expected);
    }

    #[test]
    fn formats_metadata_and_signatures() {
        let input = "->   always be grateful.\nconstructor ( ) -> init {\n}\n";
        let expected = "-> always be grateful.\nconstructor() -> init {\n}\n";
        assert_eq!(fmt(input), expected);
    }

    #[test]
    fn error_propagation_and_namespaces() {
        let input = "constructor {\nsound d = load :: ( \"d.wav\" ) ?? . expect(\"missing\")\n}\n";
        let expected = "constructor {\n    sound d = load::(\"d.wav\")??.expect(\"missing\")\n}\n";
        assert_eq!(fmt(input), expected);
    }

    #[test]
    fn adds_trailing_newline_and_is_idempotent() {
        let once = fmt("meta {\nprint << 1}");
        assert!(once.ends_with('\n'));
        assert_eq!(fmt(&once), once);
    }

    #[test]
    fn multiline_arguments_get_extra_indent() {
        let input = "realtime {\nmelody.reverb(\n0.6,\n0.3\n)\n}\n";
        let expected = "realtime {\n    melody.reverb(\n        0.6,\n        0.3\n    )\n}\n";
        assert_eq!(fmt(input), expected);
    }

    #[test]
    fn formats_operators() {
        let input = "meta {\nx=a+b*(c-1)\nxs [ i ] ++\ny = ! ok&&x>=2\n}\n";
        let expected = "meta {\n    x = a + b * (c - 1)\n    xs[i]++\n    y = !ok && x >= 2\n}\n";
        assert_eq!(fmt(input), expected);
    }

    #[test]
    fn normalizes_crlf() {
        let crlf = "meta {\r\n    print << 1\r\n}\r\n";
        let lf = "meta {\n    print << 1\n}\n";
        assert_eq!(fmt(crlf), lf);
    }

    #[test]
    fn empty_source_stays_empty() {
        assert_eq!(fmt(""), "");
    }

    #[test]
    fn lex_errors_are_reported() {
        assert!(format_source("meta { x = 1 @ 2 }").is_err());
    }

    #[test]
    fn verify_rejects_changed_tokens() {
        let tokens = Lexer::new("meta { x }").tokenize().unwrap();
        assert!(verify(&tokens, "meta { y }".to_string()).is_err());
        assert!(verify(&tokens, "meta {\n    x\n}\n".to_string()).is_ok());
    }
}
