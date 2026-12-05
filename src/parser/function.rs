//! Top-level items: function declarations, typed parameters and `return`.

use super::Parser;
use crate::error::{DoniError, ErrorCode};
use crate::lexer::TokenKind;
use crate::parser::ast::{DeclType, FunctionDecl, Param, SigType, Statement, TypeRef};

/// Words that can stand before or after a function signature.
const SPECIFIERS: [&str; 2] = ["nodiscard", "noexcept"];

#[allow(clippy::indexing_slicing)]
impl Parser {
    /// Parse one item written outside any block: a function or a statement.
    pub(super) fn parse_top_level_item(&mut self) -> Result<Statement, DoniError> {
        if self.looks_like_function() {
            self.parse_function()
        } else {
            self.parse_statement()
        }
    }

    /// `return;` or `return expr;`.
    pub(super) fn parse_return(&mut self) -> Result<Statement, DoniError> {
        let span = self.current_span();
        self.expect(&TokenKind::Return)?;
        if self.check(&TokenKind::Semicolon) {
            self.advance();
            return Ok(Statement::Return(span));
        }
        if self.check(&TokenKind::RightBrace) || self.is_at_end() {
            return Ok(Statement::Return(span));
        }
        let value = self.parse_expr()?;
        if self.check(&TokenKind::Semicolon) {
            self.advance();
        }
        Ok(Statement::ReturnValue(value, span))
    }

    /// Scan ahead without consuming: `[spec] [const] type[<T>][&] name (`.
    fn looks_like_function(&self) -> bool {
        let mut i = self.current;
        while self.is_specifier_at(i) {
            i += 1;
        }
        if self.kind_at(i) == Some(&TokenKind::Const) {
            i += 1;
        }
        if !self.kind_at(i).is_some_and(is_type_token) {
            return false;
        }
        i += 1;
        if self.kind_at(i) == Some(&TokenKind::LessThan) {
            i += 1;
            while self
                .kind_at(i)
                .is_some_and(|k| !matches!(k, TokenKind::GreaterThan | TokenKind::Eof))
            {
                i += 1;
            }
            i += 1;
        }
        if self.kind_at(i) == Some(&TokenKind::Ampersand) {
            i += 1;
        }
        self.kind_at(i) == Some(&TokenKind::Identifier)
            && self.kind_at(i + 1) == Some(&TokenKind::LeftParen)
    }

    fn parse_function(&mut self) -> Result<Statement, DoniError> {
        let span = self.current_span();
        let mut nodiscard = false;
        let mut noexcept = false;
        self.parse_specifiers(&mut nodiscard, &mut noexcept);

        let return_type = self.parse_type_ref()?;
        let name = self.expect_identifier()?;
        self.expect(&TokenKind::LeftParen)?;
        let mut params = Vec::new();
        while !self.check(&TokenKind::RightParen) {
            let param_span = self.current_span();
            let type_ref = self.parse_type_ref()?;
            let param_name = self.expect_identifier()?;
            params.push(Param {
                type_ref,
                name: param_name,
                span: param_span,
            });
            if !self.check(&TokenKind::Comma) {
                break;
            }
            self.advance();
        }
        self.expect(&TokenKind::RightParen)?;

        self.parse_specifiers(&mut nodiscard, &mut noexcept);
        if self.check(&TokenKind::Identifier) {
            return Err(self
                .error(&format!(
                    "unknown function specifier '{}', expected 'nodiscard' or 'noexcept'",
                    self.peek_lexeme()
                ))
                .with_code(ErrorCode::E001));
        }

        self.expect(&TokenKind::LeftBrace)?;
        let mut body = Vec::new();
        loop {
            self.skip_comments();
            if self.check(&TokenKind::RightBrace) || self.is_at_end() {
                break;
            }
            body.push(self.parse_statement()?);
        }
        self.expect(&TokenKind::RightBrace)?;

        Ok(Statement::Function(FunctionDecl {
            name,
            return_type,
            params,
            body,
            nodiscard,
            noexcept,
            span,
        }))
    }

    fn parse_specifiers(&mut self, nodiscard: &mut bool, noexcept: &mut bool) {
        while self.is_specifier_at(self.current) {
            if self.peek_lexeme() == "nodiscard" {
                *nodiscard = true;
            } else {
                *noexcept = true;
            }
            self.advance();
        }
    }

    /// `[const] name[<param>][&]`.
    fn parse_type_ref(&mut self) -> Result<TypeRef, DoniError> {
        let is_const = self.check(&TokenKind::Const);
        if is_const {
            self.advance();
        }
        let kind = match self.peek_kind() {
            TokenKind::Sound => SigType::Sound,
            TokenKind::Skit => SigType::Skit,
            TokenKind::Auto => SigType::Decl(DeclType::Auto),
            TokenKind::Identifier if self.peek_lexeme() == "void" => SigType::Void,
            _ => {
                let ty = self.parse_decl_type()?;
                return Ok(self.finish_type_ref(SigType::Decl(ty), is_const));
            }
        };
        self.advance();
        Ok(self.finish_type_ref(kind, is_const))
    }

    /// Read the optional `&` after a type.
    fn finish_type_ref(&mut self, kind: SigType, is_const: bool) -> TypeRef {
        let is_ref = self.check(&TokenKind::Ampersand);
        if is_ref {
            self.advance();
        }
        TypeRef {
            kind,
            is_const,
            is_ref,
        }
    }

    fn kind_at(&self, index: usize) -> Option<&TokenKind> {
        self.tokens.get(index).map(|t| &t.kind)
    }

    fn is_specifier_at(&self, index: usize) -> bool {
        self.tokens.get(index).is_some_and(|t| {
            t.kind == TokenKind::Identifier && SPECIFIERS.contains(&t.lexeme.as_str())
        })
    }
}

/// Tokens that can name a type in a signature.
const fn is_type_token(kind: &TokenKind) -> bool {
    matches!(
        kind,
        TokenKind::Identifier | TokenKind::Sound | TokenKind::Skit | TokenKind::Auto
    )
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
    use super::*;
    use crate::lexer::Lexer;
    use crate::parser::ast::{Expr, Program};

    fn parse_source(source: &str) -> Result<Program, DoniError> {
        let tokens = Lexer::new(source).tokenize().unwrap();
        Parser::new(tokens).parse()
    }

    fn only_function(source: &str) -> FunctionDecl {
        let program = parse_source(source).unwrap();
        match program.top_level.into_iter().next() {
            Some(Statement::Function(decl)) => decl,
            other => panic!("expected a function, got {other:?}"),
        }
    }

    #[test]
    fn void_function_with_trailing_noexcept() {
        let decl = only_function("void printAll() noexcept { println << \"hi\"; }");
        assert_eq!(decl.name, "printAll");
        assert_eq!(decl.return_type.kind, SigType::Void);
        assert!(decl.noexcept);
        assert!(!decl.nodiscard);
        assert!(decl.params.is_empty());
        assert_eq!(decl.body.len(), 1);
    }

    #[test]
    fn leading_nodiscard_and_params() {
        let decl = only_function(
            "nodiscard float computeGain(float input, float factor) { return input; }",
        );
        assert!(decl.nodiscard);
        assert_eq!(decl.params.len(), 2);
        assert_eq!(decl.params[1].name, "factor");
        assert_eq!(decl.params[1].type_ref.kind, SigType::Decl(DeclType::Float));
        assert!(matches!(decl.body[0], Statement::ReturnValue(..)));
    }

    #[test]
    fn const_generic_reference_param() {
        let decl = only_function("void f(const vector<double>& xs, const auto& y, sound s) { }");
        let first = &decl.params[0].type_ref;
        assert!(first.is_const && first.is_ref);
        assert_eq!(
            first.kind,
            SigType::Decl(DeclType::Vector(Box::new(DeclType::Double)))
        );
        assert_eq!(decl.params[1].type_ref.kind, SigType::Decl(DeclType::Auto));
        assert_eq!(decl.params[2].type_ref.kind, SigType::Sound);
        assert!(decl.body.is_empty());
    }

    #[test]
    fn generic_return_type() {
        let decl = only_function("vector<int> make() { return 1; }");
        assert_eq!(
            decl.return_type.kind,
            SigType::Decl(DeclType::Vector(Box::new(DeclType::Int)))
        );
        let decl = only_function("skit mix(ring_buffer<float, 8> r) { return 1; }");
        assert_eq!(decl.return_type.kind, SigType::Skit);
    }

    #[test]
    fn reference_return_type() {
        let decl = only_function("const sound& pick(sound s) { return s; }");
        assert!(decl.return_type.is_ref && decl.return_type.is_const);
    }

    #[test]
    fn comments_inside_body() {
        let decl = only_function("void f() {\n// note\nprintln << 1;\n// end\n}");
        assert_eq!(decl.body.len(), 1);
    }

    #[test]
    fn unknown_trailing_specifier_errors() {
        let err = parse_source("void f() noreturn { }").unwrap_err();
        assert!(
            err.message
                .contains("unknown function specifier 'noreturn'")
        );
    }

    #[test]
    fn missing_type_name_errors() {
        let err = parse_source("void f(1 x) { }").unwrap_err();
        assert!(err.message.contains("expected type name"));
        let err = parse_source("void f(blob x) { }").unwrap_err();
        assert!(err.message.contains("unknown type 'blob'"));
        let err = parse_source("vector<1> f() { }");
        assert!(err.is_err());
    }

    #[test]
    fn unclosed_body_errors() {
        assert!(parse_source("void f() { println << 1;").is_err());
    }

    #[test]
    fn top_level_statements_are_kept_in_order() {
        let program =
            parse_source("println << 1;\nvoid f() { }\nsound s = load(\"a.wav\");\nf();").unwrap();
        assert_eq!(program.top_level.len(), 4);
        assert!(matches!(program.top_level[0], Statement::PrintLn(_)));
        assert!(matches!(program.top_level[1], Statement::Function(_)));
        assert!(matches!(program.top_level[2], Statement::VarDecl(_)));
        assert!(matches!(
            program.top_level[3],
            Statement::ExprStmt(Expr::FunctionCall(_))
        ));
    }

    #[test]
    fn not_a_function_when_shape_differs() {
        // `name(` alone is a call, `type name =` is a declaration.
        let program = parse_source("f(1);").unwrap();
        assert!(matches!(program.top_level[0], Statement::ExprStmt(_)));
        assert!(parse_source("const;").is_err());
        assert!(parse_source("};").is_err());
        let program = parse_source("vector<int").unwrap_err();
        assert_ne!(program.message, "");
    }

    #[test]
    fn return_forms() {
        let decl = only_function("int f() { return; }");
        assert!(matches!(decl.body[0], Statement::Return(_)));
        let decl = only_function("int f() { return }");
        assert!(matches!(decl.body[0], Statement::Return(_)));
        let decl = only_function("int f() { return 3 }");
        assert!(matches!(decl.body[0], Statement::ReturnValue(..)));
        let program = parse_source("return").unwrap();
        assert!(matches!(program.top_level[0], Statement::Return(_)));
    }

    #[test]
    fn type_tokens() {
        assert!(is_type_token(&TokenKind::Skit));
        assert!(!is_type_token(&TokenKind::Comma));
    }
}
