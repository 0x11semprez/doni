//! Typed declarations: `int x = 1;`, `const auto& r = y;`,
//! `ring_buffer<float, 2048> rb;`.

use super::Parser;
use crate::error::{DoniError, ErrorCode};
use crate::lexer::TokenKind;
use crate::parser::ast::{DeclType, Statement, TypedDecl};

/// Number of elements in one audio block, the default container size.
pub const DEFAULT_CAPACITY: usize = 1024;

/// Map a primitive type keyword to its type.
fn primitive(name: &str) -> Option<DeclType> {
    match name {
        "int" => Some(DeclType::Int),
        "float" => Some(DeclType::Float),
        "double" => Some(DeclType::Double),
        "llint" => Some(DeclType::LLInt),
        "llfloat" => Some(DeclType::LLFloat),
        "string" => Some(DeclType::String),
        "string_view" => Some(DeclType::StringView),
        _ => None,
    }
}

impl Parser {
    /// Whether the current tokens start a typed declaration.
    pub(super) fn starts_typed_decl(&self) -> bool {
        match self.peek_kind() {
            TokenKind::Const | TokenKind::Auto => true,
            TokenKind::Identifier => {
                let name = self.peek_lexeme();
                if primitive(name).is_some() {
                    self.lookahead_is(1, &TokenKind::Identifier)
                        || self.lookahead_is(1, &TokenKind::Ampersand)
                } else if name == "ring_buffer" || name == "buffer" {
                    self.lookahead_is(1, &TokenKind::LessThan)
                } else {
                    // `vector<T> name = expr` keeps its legacy untyped path,
                    // except with an initializer list `{...}`.
                    let legacy = self.lookahead_is(5, &TokenKind::Equals)
                        && !self.lookahead_is(6, &TokenKind::LeftBrace);
                    name == "vector" && self.lookahead_is(1, &TokenKind::LessThan) && !legacy
                }
            }
            _ => false,
        }
    }

    pub(super) fn parse_typed_decl(&mut self) -> Result<Statement, DoniError> {
        let span = self.current_span();
        let is_const = self.check(&TokenKind::Const);
        if is_const {
            self.advance();
        }
        let ty = if self.check(&TokenKind::Auto) {
            self.advance();
            DeclType::Auto
        } else {
            self.parse_decl_type()?
        };
        let is_ref = self.check(&TokenKind::Ampersand);
        if is_ref {
            self.advance();
        }
        let name = self.expect_identifier()?;

        let initializer = if self.check(&TokenKind::Equals) {
            self.advance();
            Some(self.parse_expr()?)
        } else {
            let what = if is_ref {
                Some("a reference")
            } else if is_const {
                Some("a const variable")
            } else if ty == DeclType::Auto {
                Some("an auto variable")
            } else {
                None
            };
            if let Some(what) = what {
                return Err(Self::error_at(
                    &span,
                    format!("{what} needs an initializer: '{name} = ...'"),
                )
                .with_code(ErrorCode::E004));
            }
            None
        };

        if self.check(&TokenKind::Semicolon) {
            self.advance();
        }

        Ok(Statement::TypedDecl(TypedDecl {
            ty,
            is_const,
            is_ref,
            name,
            initializer,
            span,
        }))
    }

    pub(super) fn parse_decl_type(&mut self) -> Result<DeclType, DoniError> {
        let span = self.current_span();
        if !self.check(&TokenKind::Identifier) {
            return Err(self.error("expected type name").with_code(ErrorCode::E002));
        }
        let name = self.advance().lexeme.clone();
        if let Some(ty) = primitive(&name) {
            return Ok(ty);
        }
        match name.as_str() {
            "vector" => {
                self.expect(&TokenKind::LessThan)?;
                let elem = self.parse_decl_type()?;
                self.expect(&TokenKind::GreaterThan)?;
                Ok(DeclType::Vector(Box::new(elem)))
            }
            "ring_buffer" | "buffer" => {
                self.expect(&TokenKind::LessThan)?;
                let elem = Box::new(self.parse_decl_type()?);
                let capacity = if self.check(&TokenKind::Comma) {
                    self.advance();
                    self.parse_capacity()?
                } else {
                    DEFAULT_CAPACITY
                };
                self.expect(&TokenKind::GreaterThan)?;
                if name == "buffer" {
                    Ok(DeclType::Buffer(elem, capacity))
                } else {
                    Ok(DeclType::RingBuffer(elem, capacity))
                }
            }
            other => {
                Err(Self::error_at(&span, format!("unknown type '{other}'"))
                    .with_code(ErrorCode::E002))
            }
        }
    }

    fn parse_capacity(&mut self) -> Result<usize, DoniError> {
        let span = self.current_span();
        let size = if self.check(&TokenKind::IntLiteral) {
            self.peek_lexeme().parse::<usize>().ok().filter(|n| *n > 0)
        } else {
            None
        };
        let Some(size) = size else {
            return Err(Self::error_at(
                &span,
                format!(
                    "container size must be a positive integer, found '{}'",
                    self.peek_lexeme()
                ),
            )
            .with_code(ErrorCode::E010));
        };
        self.advance();
        Ok(size)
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
    use crate::lexer::Lexer;
    use crate::parser::ast::{DeclType, Expr, Statement, TypedDecl};
    use crate::parser::parse::Parser;

    fn parse_stmts(body: &str) -> Result<Vec<Statement>, crate::error::DoniError> {
        let src = format!("constructor {{\n{body}\n}}");
        let tokens = Lexer::new(&src).tokenize().unwrap();
        let program = Parser::new(tokens).parse()?;
        Ok(program.constructor.unwrap().statements)
    }

    fn decl(body: &str) -> TypedDecl {
        match parse_stmts(body).unwrap().remove(0) {
            Statement::TypedDecl(d) => d,
            other => panic!("expected TypedDecl, got {other:?}"),
        }
    }

    fn err(body: &str) -> String {
        parse_stmts(body).unwrap_err().message
    }

    #[test]
    fn primitive_types() {
        let cases = [
            ("int a = 1;", DeclType::Int),
            ("float a = 1.0;", DeclType::Float),
            ("double a = 1.0;", DeclType::Double),
            ("llint a = 1;", DeclType::LLInt),
            ("llfloat a = 1.0;", DeclType::LLFloat),
            ("string a = \"x\";", DeclType::String),
            ("string_view a = \"x\";", DeclType::StringView),
        ];
        for (src, ty) in cases {
            let d = decl(src);
            assert_eq!(d.ty, ty, "{src}");
            assert_eq!(d.name, "a");
            assert!(!d.is_const && !d.is_ref);
            assert!(d.initializer.is_some());
        }
    }

    #[test]
    fn declaration_without_initializer() {
        let d = decl("int a");
        assert!(d.initializer.is_none());
        let d = decl("vector<double> buffer;");
        assert_eq!(d.ty, DeclType::Vector(Box::new(DeclType::Double)));
        assert!(d.initializer.is_none());
    }

    #[test]
    fn auto_const_and_reference() {
        let d = decl("auto x = 42;");
        assert_eq!(d.ty, DeclType::Auto);
        let d = decl("const float pi = 3.14;");
        assert!(d.is_const);
        assert_eq!(d.ty, DeclType::Float);
        let d = decl("float& r = v;");
        assert!(d.is_ref && !d.is_const);
        assert!(matches!(d.initializer, Some(Expr::Identifier(..))));
        let d = decl("const auto& r = v;");
        assert!(d.is_ref && d.is_const);
        assert_eq!(d.ty, DeclType::Auto);
    }

    #[test]
    fn containers_with_default_and_custom_size() {
        assert_eq!(
            decl("ring_buffer<float> rb;").ty,
            DeclType::RingBuffer(Box::new(DeclType::Float), 1024)
        );
        assert_eq!(
            decl("ring_buffer<float, 2048> rb;").ty,
            DeclType::RingBuffer(Box::new(DeclType::Float), 2048)
        );
        assert_eq!(
            decl("buffer<double> b;").ty,
            DeclType::Buffer(Box::new(DeclType::Double), 1024)
        );
        assert_eq!(
            decl("buffer<int, 4> b;").ty,
            DeclType::Buffer(Box::new(DeclType::Int), 4)
        );
        assert_eq!(
            decl("vector<vector<int>> m;").ty,
            DeclType::Vector(Box::new(DeclType::Vector(Box::new(DeclType::Int))))
        );
        assert_eq!(
            decl("vector<int>& r = v;").ty,
            DeclType::Vector(Box::new(DeclType::Int))
        );
    }

    #[test]
    fn legacy_vector_with_initializer_stays_generic() {
        let stmts = parse_stmts("vector<double> xs = 4;").unwrap();
        assert!(matches!(stmts[0], Statement::VarDecl(..)));
    }

    #[test]
    fn vector_with_list_is_typed() {
        let d = decl("vector<int> xs = {1, 2};");
        assert_eq!(d.ty, DeclType::Vector(Box::new(DeclType::Int)));
        assert!(matches!(d.initializer, Some(Expr::List(..))));
    }

    #[test]
    fn missing_initializer_errors() {
        assert!(err("auto x;").contains("an auto variable needs an initializer"));
        assert!(err("const int x;").contains("a const variable needs an initializer"));
        assert!(err("int& x;").contains("a reference needs an initializer"));
    }

    #[test]
    fn bad_types_error() {
        assert!(err("const sound x = 1;").contains("expected type name"));
        assert!(err("const bogus x = 1;").contains("unknown type 'bogus'"));
        assert!(err("buffer<float, 0> b;").contains("positive integer"));
        assert!(err("buffer<float, x> b;").contains("positive integer"));
        assert!(err("buffer<float, 99999999999999999999999> b;").contains("positive integer"));
    }

    #[test]
    fn primitive_name_alone_is_an_expression() {
        let stmts = parse_stmts("int").unwrap();
        assert!(matches!(stmts[0], Statement::ExprStmt(..)));
    }
}
