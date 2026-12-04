//! Parsing of control flow: `if` / `el` / `e`, `switch`, `while` and the
//! C-style `for`. A child module of `parse`, so it shares the parser helpers.

use super::Parser;
use crate::error::{DoniError, ErrorCode};
use crate::lexer::Span;
use crate::lexer::TokenKind;
use crate::parser::ast::{
    CForLoop, CondBranch, Expr, IfStmt, IncDecExpr, Statement, SwitchArm, SwitchStmt, WhileLoop,
};

/// Spelling of a control flow keyword, if `kind` is one.
const fn reserved_word(kind: &TokenKind) -> Option<&'static str> {
    match kind {
        TokenKind::If => Some("if"),
        TokenKind::El => Some("el"),
        TokenKind::E => Some("e"),
        TokenKind::Switch => Some("switch"),
        TokenKind::Case => Some("case"),
        TokenKind::Default => Some("default"),
        TokenKind::While => Some("while"),
        _ => None,
    }
}

/// The `i++` of a `for` with an empty step, when the init declares `i`.
fn implicit_step(init: Option<&Statement>, span: &Span) -> Option<Expr> {
    let Some(Statement::TypedDecl(decl)) = init else {
        return None;
    };
    Some(Expr::IncDec(IncDecExpr {
        target: Box::new(Expr::Identifier(decl.name.clone(), decl.span.clone())),
        increment: true,
        span: span.clone(),
    }))
}

impl Parser {
    /// Error for a control flow keyword found where a name was expected.
    pub(super) fn reserved_word_error(&self) -> Option<DoniError> {
        let word = reserved_word(&self.peek_kind())?;
        Some(
            Self::error_at(
                &self.current_span(),
                format!("'{word}' is a reserved word and cannot be used as a name"),
            )
            .with_code(ErrorCode::E002),
        )
    }

    /// Error for `el`, `e`, `case` or `default` found outside their construct.
    pub(super) fn stray_keyword_error(&self) -> DoniError {
        let message = match self.peek_kind() {
            TokenKind::El | TokenKind::E => {
                format!("'{}' must follow the '}}' of an if", self.peek_lexeme())
            }
            _ => format!("'{}' can only appear inside a switch", self.peek_lexeme()),
        };
        Self::error_at(&self.current_span(), message).with_code(ErrorCode::E001)
    }

    /// Whether the `for` at the cursor is C-style: a `;` comes before any
    /// `:` or the closing `)` of its header.
    pub(super) fn is_c_for(&self) -> bool {
        let mut depth = 0usize;
        self.tokens
            .iter()
            .skip(self.current + 2)
            .find_map(|token| match token.kind {
                TokenKind::Semicolon if depth == 0 => Some(true),
                TokenKind::Colon | TokenKind::Eof | TokenKind::RightParen if depth == 0 => {
                    Some(false)
                }
                TokenKind::LeftParen => {
                    depth += 1;
                    None
                }
                TokenKind::RightParen => {
                    depth -= 1;
                    None
                }
                _ => None,
            })
            .unwrap_or(false)
    }

    pub(super) fn parse_if(&mut self) -> Result<Statement, DoniError> {
        let span = self.current_span();
        self.expect(&TokenKind::If)?;
        let mut branches = vec![self.parse_cond_branch()?];
        let mut else_body = None;

        loop {
            self.skip_comments();
            if self.check(&TokenKind::El) {
                self.advance();
                branches.push(self.parse_cond_branch()?);
            } else if self.check(&TokenKind::E) {
                self.advance();
                else_body = Some(self.parse_body()?);
                break;
            } else {
                break;
            }
        }

        Ok(Statement::If(IfStmt {
            branches,
            else_body,
            span,
        }))
    }

    fn parse_cond_branch(&mut self) -> Result<CondBranch, DoniError> {
        let condition = self.parse_paren_expr()?;
        let body = self.parse_body()?;
        Ok(CondBranch { condition, body })
    }

    pub(super) fn parse_while(&mut self) -> Result<Statement, DoniError> {
        let span = self.current_span();
        self.expect(&TokenKind::While)?;
        let condition = self.parse_paren_expr()?;
        let body = self.parse_body()?;
        Ok(Statement::While(WhileLoop {
            condition,
            body,
            span,
        }))
    }

    pub(super) fn parse_switch(&mut self) -> Result<Statement, DoniError> {
        let span = self.current_span();
        self.expect(&TokenKind::Switch)?;
        let subject = self.parse_paren_expr()?;
        self.expect(&TokenKind::LeftBrace)?;

        let mut arms = Vec::new();
        let mut values = Vec::new();
        let mut is_default = false;
        let mut labeled = false;

        loop {
            self.skip_comments();
            match self.peek_kind() {
                TokenKind::Case => {
                    self.advance();
                    values.push(self.parse_expr()?);
                    self.expect(&TokenKind::Colon)?;
                    labeled = true;
                }
                TokenKind::Default => {
                    self.advance();
                    self.expect(&TokenKind::Colon)?;
                    is_default = true;
                    labeled = true;
                }
                TokenKind::RightBrace => break,
                _ if !labeled => {
                    return Err(Self::error_at(
                        &self.current_span(),
                        format!(
                            "expected 'case' or 'default' in switch, found '{}'",
                            self.peek_lexeme()
                        ),
                    )
                    .with_code(ErrorCode::E001));
                }
                _ => {
                    let body = self.parse_arm_body()?;
                    arms.push(SwitchArm {
                        values: std::mem::take(&mut values),
                        is_default,
                        body,
                    });
                    is_default = false;
                    labeled = false;
                }
            }
        }

        if labeled {
            arms.push(SwitchArm {
                values,
                is_default,
                body: Vec::new(),
            });
        }
        self.expect(&TokenKind::RightBrace)?;

        Ok(Statement::Switch(SwitchStmt {
            subject,
            arms,
            span,
        }))
    }

    /// Statements of one switch arm, up to the next label or the closing `}`.
    fn parse_arm_body(&mut self) -> Result<Vec<Statement>, DoniError> {
        let mut body = Vec::new();
        loop {
            self.skip_comments();
            if self.is_at_end()
                || self.check(&TokenKind::Case)
                || self.check(&TokenKind::Default)
                || self.check(&TokenKind::RightBrace)
            {
                return Ok(body);
            }
            body.push(self.parse_statement()?);
        }
    }

    pub(super) fn parse_c_for(&mut self) -> Result<Statement, DoniError> {
        let span = self.current_span();
        self.expect(&TokenKind::For)?;
        self.expect(&TokenKind::LeftParen)?;

        let init = self.parse_for_init()?;

        let condition = if self.check(&TokenKind::Semicolon) {
            None
        } else {
            Some(self.parse_expr()?)
        };
        self.expect(&TokenKind::Semicolon)?;

        let step = if self.check(&TokenKind::RightParen) {
            implicit_step(init.as_deref(), &span)
        } else {
            Some(self.parse_expr()?)
        };
        self.expect(&TokenKind::RightParen)?;
        let body = self.parse_body()?;

        Ok(Statement::CFor(Box::new(CForLoop {
            init,
            condition,
            step,
            body,
            span,
        })))
    }

    /// First clause of a C-style `for`, including its `;`.
    fn parse_for_init(&mut self) -> Result<Option<Box<Statement>>, DoniError> {
        if self.check(&TokenKind::Semicolon) {
            self.advance();
            return Ok(None);
        }

        let stmt = self.parse_statement()?;
        let ended = self
            .tokens
            .get(self.current.saturating_sub(1))
            .is_some_and(|t| t.kind == TokenKind::Semicolon);
        if !ended {
            self.expect(&TokenKind::Semicolon)?;
        }
        Ok(Some(Box::new(stmt)))
    }

    fn parse_paren_expr(&mut self) -> Result<Expr, DoniError> {
        self.expect(&TokenKind::LeftParen)?;
        let expr = self.parse_expr()?;
        self.expect(&TokenKind::RightParen)?;
        Ok(expr)
    }

    /// `{ statements }`.
    fn parse_body(&mut self) -> Result<Vec<Statement>, DoniError> {
        self.expect(&TokenKind::LeftBrace)?;
        let mut body = Vec::new();
        loop {
            self.skip_comments();
            if self.is_at_end() || self.check(&TokenKind::RightBrace) {
                break;
            }
            body.push(self.parse_statement()?);
        }
        self.expect(&TokenKind::RightBrace)?;
        Ok(body)
    }
}

#[cfg(test)]
#[cfg_attr(coverage_nightly, coverage(off))]
#[allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]
mod tests {
    use crate::error::DoniError;
    use crate::lexer::Lexer;
    use crate::parser::ast::{Expr, Statement};
    use crate::parser::parse::Parser;

    fn stmts(body: &str) -> Vec<Statement> {
        try_stmts(body).unwrap()
    }

    fn try_stmts(body: &str) -> Result<Vec<Statement>, DoniError> {
        let source = format!("meta {{\n{body}\n}}");
        let tokens = Lexer::new(&source).tokenize().unwrap();
        let program = Parser::new(tokens).parse()?;
        Ok(program.meta.unwrap().statements)
    }

    fn err(body: &str) -> String {
        try_stmts(body).unwrap_err().to_string()
    }

    #[test]
    fn if_alone() {
        let s = stmts("if (1) { println << \"a\"; }");
        let Statement::If(stmt) = &s[0] else {
            panic!("expected if")
        };
        assert_eq!(stmt.branches.len(), 1);
        assert_eq!(stmt.branches[0].body.len(), 1);
        assert!(stmt.else_body.is_none());
    }

    #[test]
    fn if_el_e_with_comments() {
        let s = stmts("if (a) { } // c\n el (b) { x; } el (c) { } e { y; z; }\nfoo;");
        assert_eq!(s.len(), 2);
        let Statement::If(stmt) = &s[0] else {
            panic!("expected if")
        };
        assert_eq!(stmt.branches.len(), 3);
        assert!(matches!(&stmt.branches[1].condition, Expr::Identifier(n, _) if n == "b"));
        assert_eq!(stmt.else_body.as_ref().unwrap().len(), 2);
    }

    #[test]
    fn nested_if() {
        let s = stmts("if (1) { if (0) { } e { } }");
        let Statement::If(stmt) = &s[0] else {
            panic!("expected if")
        };
        assert!(matches!(stmt.branches[0].body[0], Statement::If(_)));
    }

    #[test]
    fn if_missing_paren_errors() {
        assert!(err("if 1 { }").contains("LeftParen"));
    }

    #[test]
    fn unclosed_body_errors() {
        assert!(err("if (1) {").contains("RightBrace"));
    }

    #[test]
    fn while_loop() {
        let s = stmts("while (0) { x; }");
        let Statement::While(w) = &s[0] else {
            panic!("expected while")
        };
        assert_eq!(w.body.len(), 1);
    }

    #[test]
    fn switch_stacked_and_default() {
        let s = stmts(
            "switch (bars) {\n case 4:\n case 8:\n a; // c\n case 16: b; c;\n default: d;\n}",
        );
        let Statement::Switch(sw) = &s[0] else {
            panic!("expected switch")
        };
        assert_eq!(sw.arms.len(), 3);
        assert_eq!(sw.arms[0].values.len(), 2);
        assert_eq!(sw.arms[0].body.len(), 1);
        assert_eq!(sw.arms[1].body.len(), 2);
        assert!(sw.arms[2].is_default);
        assert!(sw.arms[2].values.is_empty());
    }

    #[test]
    fn switch_trailing_labels_have_empty_body() {
        let s = stmts("switch (x) { case \"a\": default: }");
        let Statement::Switch(sw) = &s[0] else {
            panic!("expected switch")
        };
        assert_eq!(sw.arms.len(), 1);
        assert!(sw.arms[0].is_default);
        assert!(sw.arms[0].body.is_empty());
    }

    #[test]
    fn switch_empty() {
        let s = stmts("switch (x) { }");
        let Statement::Switch(sw) = &s[0] else {
            panic!("expected switch")
        };
        assert!(sw.arms.is_empty());
    }

    #[test]
    fn switch_statement_before_case_errors() {
        assert!(err("switch (x) { a; }").contains("expected 'case' or 'default'"));
    }

    #[test]
    fn switch_case_missing_colon_errors() {
        assert!(err("switch (x) { case 1 a; }").contains("Colon"));
        assert!(err("switch (x) { default a; }").contains("Colon"));
    }

    #[test]
    fn switch_unclosed_errors() {
        let tokens = Lexer::new("meta { switch (x) { case 1: a;")
            .tokenize()
            .unwrap();
        assert!(Parser::new(tokens).parse().is_err());
    }

    #[test]
    fn c_for_full() {
        let s = stmts("for (int i = 0; i < n; i += 2) { x; }");
        let Statement::CFor(f) = &s[0] else {
            panic!("expected c for")
        };
        let Some(Statement::TypedDecl(decl)) = f.init.as_deref() else {
            panic!("expected typed decl")
        };
        assert_eq!(decl.name, "i");
        assert!(matches!(f.condition, Some(Expr::Binary(_))));
        assert!(matches!(f.step, Some(Expr::Assign(_))));
        assert_eq!(f.body.len(), 1);
    }

    #[test]
    fn c_for_auto_and_no_step() {
        let s = stmts("for (auto i = 0; i;) { }");
        let Statement::CFor(f) = &s[0] else {
            panic!("expected c for")
        };
        assert!(matches!(f.init.as_deref(), Some(Statement::TypedDecl(_))));
        let Some(Expr::IncDec(step)) = &f.step else {
            panic!("expected implicit i++")
        };
        assert!(step.increment);
        assert!(matches!(step.target.as_ref(), Expr::Identifier(n, _) if n == "i"));
    }

    #[test]
    fn c_for_all_empty() {
        let s = stmts("for (;;) { }");
        let Statement::CFor(f) = &s[0] else {
            panic!("expected c for")
        };
        assert!(f.init.is_none());
        assert!(f.condition.is_none());
        assert!(f.step.is_none());
    }

    #[test]
    fn c_for_statement_init() {
        let s = stmts("for (sound s = load(\"a.wav\");;) { }");
        let Statement::CFor(f) = &s[0] else {
            panic!("expected c for")
        };
        assert!(matches!(f.init.as_deref(), Some(Statement::VarDecl(_))));
        assert!(f.condition.is_none());
        assert!(f.step.is_none());

        let s = stmts("for (setup() ; 1;) { }");
        let Statement::CFor(f) = &s[0] else {
            panic!("expected c for")
        };
        assert!(matches!(f.init.as_deref(), Some(Statement::ExprStmt(_))));
        assert!(f.condition.is_some());
    }

    #[test]
    fn c_for_init_without_semicolon_errors() {
        // `a b` is an expression statement `a` followed by `b`, not a `;`.
        assert!(err("for (a b; ;) { }").contains("Semicolon"));
    }

    #[test]
    fn c_for_decl_errors() {
        assert!(err("for (int i = ; ;) { }").contains("expected expression"));
        assert!(err("for (int i = 0 1;) { }").contains("Semicolon"));
        assert!(err("for (int i = 0; 1 2) { }").contains("Semicolon"));
        assert!(err("for (int i = 0; 1; 2 3) { }").contains("RightParen"));
    }

    #[test]
    fn range_for_still_parses() {
        let s = stmts("for (const auto& x : xs) { }");
        assert!(matches!(s[0], Statement::ForLoop(_)));
    }

    #[test]
    fn is_c_for_edge_cases() {
        // Parentheses inside the header are skipped while looking for `;`.
        let s = stmts("for (f(a); 1;) { }");
        assert!(matches!(s[0], Statement::CFor(_)));
        // No `;` or `:` at all: falls back to the range-based parser.
        assert!(err("for (x) { }").contains("Colon"));
        // Header that never closes.
        let tokens = Lexer::new("meta { for (x").tokenize().unwrap();
        assert!(Parser::new(tokens).parse().is_err());
    }

    #[test]
    fn reserved_words_cannot_name_variables() {
        for word in ["if", "el", "e", "switch", "case", "default", "while"] {
            let msg = err(&format!("sound {word} = load(\"a.wav\");"));
            assert!(
                msg.contains(&format!("'{word}' is a reserved word")),
                "{word}: {msg}"
            );
        }
        let msg = err("for (const auto& e : xs) { }");
        assert!(msg.contains("'e' is a reserved word"));
    }

    #[test]
    fn stray_keywords_error() {
        assert!(err("el (1) { }").contains("'el' must follow"));
        assert!(err("e { }").contains("'e' must follow"));
        assert!(err("case 1:").contains("'case' can only appear inside a switch"));
        assert!(err("default:").contains("'default' can only appear inside a switch"));
    }
}
