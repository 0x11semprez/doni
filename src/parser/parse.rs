//! Recursive descent parser for Doni.
//!
//! Consumes a token list from the lexer and builds a [`Program`] AST.
//! Parsing methods are split across files for readability:
//! - `parse.rs` (this file): top-level structure, statements, expressions
//! - `decl.rs`: typed variable declarations
//! - `control.rs`: if/el/e, switch, while, for loops
//! - `function.rs`: function declarations and type signatures
//! - `expr.rs`: operator precedence (Pratt parsing)

use crate::error::{DoniError, ErrorCode, ErrorKind, SourceLocation, Suggestion};
use crate::lexer::{Span, Token, TokenKind};
use crate::parser::ast::{AssignExpr, BinaryExpr, IncDecExpr, IndexExpr, UnaryExpr};
use crate::parser::ast::{
    Block, BlockKind, Expr, ForBinding, ForLoop, FunctionCall, MemberAccess, MethodCall, PrintLn,
    Program, Statement, TypeName, UseDecl, VarDecl,
};
use crate::parser::expr;

#[path = "decl.rs"]
mod decl;

#[path = "control.rs"]
mod control;

#[path = "function.rs"]
mod function;

/// The Doni parser. Walks through tokens left to right, building an AST.
#[derive(Debug)]
pub struct Parser {
    tokens: Vec<Token>,
    /// Index of the next token to consume.
    current: usize,
    /// Current expression nesting depth to prevent stack overflow.
    expr_depth: usize,
}

const MAX_EXPR_DEPTH: usize = 32;

#[allow(clippy::indexing_slicing)]
impl Parser {
    pub const fn new(tokens: Vec<Token>) -> Self {
        Self {
            tokens,
            current: 0,
            expr_depth: 0,
        }
    }

    pub fn parse(&mut self) -> Result<Program, DoniError> {
        let start_span = self.current_span();
        let mut uses = Vec::new();
        let mut constructor = None;
        let mut meta = None;
        let mut realtime = None;
        let mut top_level = Vec::new();

        self.skip_comments();

        while !self.is_at_end() {
            self.skip_comments();
            if self.is_at_end() {
                break;
            }

            match self.peek_kind() {
                TokenKind::Use => uses.extend(self.parse_use()?),
                TokenKind::Constructor => {
                    if constructor.is_some() {
                        return Err(self
                            .error("duplicate constructor block")
                            .with_code(ErrorCode::E008));
                    }
                    constructor = Some(self.parse_block(BlockKind::Constructor)?);
                }
                TokenKind::Meta => {
                    if meta.is_some() {
                        return Err(self
                            .error("duplicate meta block")
                            .with_code(ErrorCode::E008));
                    }
                    meta = Some(self.parse_block(BlockKind::Meta)?);
                }
                TokenKind::Realtime => {
                    if realtime.is_some() {
                        return Err(self
                            .error("duplicate realtime block")
                            .with_code(ErrorCode::E008));
                    }
                    realtime = Some(self.parse_block(BlockKind::Realtime)?);
                }
                _ => top_level.push(self.parse_top_level_item()?),
            }
        }

        Ok(Program {
            uses,
            constructor,
            meta,
            realtime,
            span: start_span,
            top_level,
        })
    }

    fn parse_use(&mut self) -> Result<Vec<UseDecl>, DoniError> {
        let span = self.current_span();
        self.expect(&TokenKind::Use)?;
        let mut path = Vec::new();

        path.push(self.expect_identifier()?);

        while self.check(&TokenKind::DoubleColon) {
            self.advance();
            if self.check(&TokenKind::LeftBrace) {
                return self.parse_braced_imports(&path, &span);
            }
            path.push(self.expect_identifier_or_keyword()?);
        }

        if self.check(&TokenKind::Semicolon) {
            self.advance();
        }

        Ok(vec![UseDecl { path, span }])
    }

    fn parse_braced_imports(
        &mut self,
        prefix: &[String],
        span: &Span,
    ) -> Result<Vec<UseDecl>, DoniError> {
        self.expect(&TokenKind::LeftBrace)?;
        let mut decls = Vec::new();

        loop {
            self.skip_comments();
            if self.check(&TokenKind::RightBrace) {
                break;
            }
            let name = self.expect_import_name()?;
            let mut full_path = prefix.to_owned();
            full_path.push(name);
            decls.push(UseDecl {
                path: full_path,
                span: span.clone(),
            });
            if !self.check(&TokenKind::Comma) {
                break;
            }
            self.advance();
        }

        self.expect(&TokenKind::RightBrace)?;
        if self.check(&TokenKind::Semicolon) {
            self.advance();
        }

        Ok(decls)
    }

    fn parse_block(&mut self, kind: BlockKind) -> Result<Block, DoniError> {
        let span = self.current_span();

        match kind {
            BlockKind::Constructor => self.expect(&TokenKind::Constructor)?,
            BlockKind::Meta => self.expect(&TokenKind::Meta)?,
            BlockKind::Realtime => self.expect(&TokenKind::Realtime)?,
        };

        if self.check(&TokenKind::LeftParen) {
            self.advance();
            self.expect(&TokenKind::RightParen)?;
            if self.check(&TokenKind::Arrow) {
                self.advance();
                self.advance(); // skip return type name (init/music/meta)
            }
        }

        self.expect(&TokenKind::LeftBrace)?;

        let mut statements = Vec::new();
        while !self.check(&TokenKind::RightBrace) && !self.is_at_end() {
            self.skip_comments();
            if self.check(&TokenKind::RightBrace) {
                break;
            }
            statements.push(self.parse_statement()?);
        }

        self.expect(&TokenKind::RightBrace)?;

        Ok(Block {
            kind,
            statements,
            span,
        })
    }

    fn parse_statement(&mut self) -> Result<Statement, DoniError> {
        self.skip_comments();

        match self.peek_kind() {
            _ if self.starts_typed_decl() => self.parse_typed_decl(),
            TokenKind::Sound | TokenKind::Skit => self.parse_var_decl(),
            TokenKind::Return => self.parse_return(),
            TokenKind::For if self.is_c_for() => self.parse_c_for(),
            TokenKind::For => self.parse_for_loop(),
            TokenKind::If => self.parse_if(),
            TokenKind::Switch => self.parse_switch(),
            TokenKind::While => self.parse_while(),
            TokenKind::El | TokenKind::E | TokenKind::Case | TokenKind::Default => {
                Err(self.stray_keyword_error())
            }
            TokenKind::Identifier
                if self.peek_lexeme() == "println" || self.peek_lexeme() == "print" =>
            {
                self.parse_println()
            }
            TokenKind::Identifier
                if self.lookahead_is(1, &TokenKind::LessThan) && self.peek_lexeme() == "vector" =>
            {
                self.parse_generic_var_decl()
            }
            _ => self.parse_expr_statement(),
        }
    }

    fn parse_var_decl(&mut self) -> Result<Statement, DoniError> {
        let span = self.current_span();
        let type_name = match self.peek_kind() {
            TokenKind::Sound => {
                self.advance();
                TypeName::Sound
            }
            TokenKind::Skit => {
                self.advance();
                TypeName::Skit
            }
            _ => return Err(self.error("expected type name").with_code(ErrorCode::E001)),
        };

        let name = self.expect_identifier()?;
        self.expect(&TokenKind::Equals)?;
        let initializer = self.parse_expr()?;

        if self.check(&TokenKind::Semicolon) {
            self.advance();
        }

        Ok(Statement::VarDecl(VarDecl {
            type_name,
            name,
            initializer,
            span,
        }))
    }

    fn parse_generic_var_decl(&mut self) -> Result<Statement, DoniError> {
        let span = self.current_span();
        let container_name = self.expect_identifier()?;
        self.expect(&TokenKind::LessThan)?;
        let type_param = self.expect_identifier()?;
        self.expect(&TokenKind::GreaterThan)?;

        let type_name = TypeName::Generic {
            name: container_name,
            type_param,
        };

        let name = self.expect_identifier()?;
        self.expect(&TokenKind::Equals)?;
        let initializer = self.parse_expr()?;

        if self.check(&TokenKind::Semicolon) {
            self.advance();
        }

        Ok(Statement::VarDecl(VarDecl {
            type_name,
            name,
            initializer,
            span,
        }))
    }

    fn parse_println(&mut self) -> Result<Statement, DoniError> {
        let span = self.current_span();
        let keyword = self.peek_lexeme().to_string();
        self.advance();

        let mut parts = Vec::new();
        while self.check(&TokenKind::ShiftLeft) {
            self.advance();
            parts.push(self.parse_expr()?);
        }

        if self.check(&TokenKind::Semicolon) {
            self.advance();
        }

        Ok(Statement::PrintLn(PrintLn {
            keyword,
            parts,
            span,
        }))
    }

    fn parse_for_loop(&mut self) -> Result<Statement, DoniError> {
        let span = self.current_span();
        self.expect(&TokenKind::For)?;
        self.expect(&TokenKind::LeftParen)?;

        let is_const = if self.check(&TokenKind::Const) {
            self.advance();
            true
        } else {
            false
        };

        let is_auto = if self.check(&TokenKind::Auto) {
            self.advance();
            true
        } else {
            false
        };

        let is_ref = if self.check(&TokenKind::Ampersand) {
            self.advance();
            true
        } else {
            false
        };

        let name = self.expect_identifier()?;
        self.expect(&TokenKind::Colon)?;

        let iterable = self.parse_expr()?;
        self.expect(&TokenKind::RightParen)?;
        self.expect(&TokenKind::LeftBrace)?;

        let mut body = Vec::new();
        while !self.check(&TokenKind::RightBrace) && !self.is_at_end() {
            self.skip_comments();
            if self.check(&TokenKind::RightBrace) {
                break;
            }
            body.push(self.parse_statement()?);
        }

        self.expect(&TokenKind::RightBrace)?;

        Ok(Statement::ForLoop(ForLoop {
            binding: ForBinding {
                is_const,
                is_auto,
                is_ref,
                name,
            },
            iterable,
            body,
            span,
        }))
    }

    fn parse_expr_statement(&mut self) -> Result<Statement, DoniError> {
        let expr = self.parse_expr()?;
        if self.check(&TokenKind::Semicolon) {
            self.advance();
        }
        Ok(Statement::ExprStmt(expr))
    }

    fn parse_expr(&mut self) -> Result<Expr, DoniError> {
        self.expr_depth += 1;
        if self.expr_depth > MAX_EXPR_DEPTH {
            let span = self.current_span();
            self.expr_depth -= 1;
            return Err(
                Self::error_at(&span, "expression nesting is too deep".to_string())
                    .with_code(ErrorCode::E001),
            );
        }
        let result = self.parse_expr_inner();
        self.expr_depth -= 1;
        result
    }

    fn parse_expr_inner(&mut self) -> Result<Expr, DoniError> {
        let target = self.parse_binary(1)?;

        let Some(op) = expr::assign_op(&self.peek_kind()) else {
            return Ok(target);
        };
        let span = self.current_span();
        if !expr::is_place(&target) {
            return Err(
                Self::error_at(&span, "cannot assign to this expression".to_string())
                    .with_code(ErrorCode::E001),
            );
        }
        self.advance();
        let value = self.parse_expr()?;
        Ok(Expr::Assign(AssignExpr {
            target: Box::new(target),
            op,
            value: Box::new(value),
            span,
        }))
    }

    fn parse_binary(&mut self, min_power: u8) -> Result<Expr, DoniError> {
        let mut left = self.parse_unary()?;

        while let Some((op, power)) = expr::binary_op(&self.peek_kind()) {
            if power < min_power {
                break;
            }
            let span = self.current_span();
            self.advance();
            let right = self.parse_binary(power + 1)?;
            left = Expr::Binary(BinaryExpr {
                op,
                left: Box::new(left),
                right: Box::new(right),
                span,
            });
        }

        Ok(left)
    }

    fn parse_unary(&mut self) -> Result<Expr, DoniError> {
        let Some(op) = expr::unary_op(&self.peek_kind()) else {
            return self.parse_postfix();
        };
        let span = self.current_span();
        self.advance();
        let operand = self.parse_unary()?;
        Ok(Expr::Unary(UnaryExpr {
            op,
            operand: Box::new(operand),
            span,
        }))
    }

    fn parse_postfix(&mut self) -> Result<Expr, DoniError> {
        let mut expr = self.parse_primary()?;

        loop {
            if self.check(&TokenKind::LeftBracket) {
                let span = self.current_span();
                self.advance();
                let index = self.parse_expr()?;
                self.expect(&TokenKind::RightBracket)?;
                expr = Expr::Index(IndexExpr {
                    object: Box::new(expr),
                    index: Box::new(index),
                    span,
                });
            } else if self.check(&TokenKind::PlusPlus) || self.check(&TokenKind::MinusMinus) {
                let span = self.current_span();
                if !expr::is_place(&expr) {
                    return Err(Self::error_at(
                        &span,
                        format!("cannot apply '{}' to this expression", self.peek_lexeme()),
                    )
                    .with_code(ErrorCode::E001));
                }
                let increment = self.check(&TokenKind::PlusPlus);
                self.advance();
                expr = Expr::IncDec(IncDecExpr {
                    target: Box::new(expr),
                    increment,
                    span,
                });
            } else if self.check(&TokenKind::QuestionQuestion) {
                let span = self.current_span();
                self.advance();
                expr = Expr::ErrorPropagate(Box::new(expr), span);
            } else if self.check(&TokenKind::Dot) {
                expr = self.parse_dot_access(expr)?;
            } else {
                break;
            }
        }

        Ok(expr)
    }

    fn parse_dot_access(&mut self, object: Expr) -> Result<Expr, DoniError> {
        self.expect(&TokenKind::Dot)?;

        if self.check(&TokenKind::IntLiteral) {
            let span = self.current_span();
            let member = self.peek_lexeme().to_string();
            self.advance();

            let access = Expr::MemberAccess(MemberAccess {
                object: Box::new(object),
                member,
                span,
            });

            if self.check(&TokenKind::Dot) {
                return self.parse_dot_access(access);
            }
            return Ok(access);
        }

        let name = self.expect_identifier_or_keyword()?;
        let span = self.current_span();

        if self.check(&TokenKind::LeftParen) {
            self.advance();
            let args = self.parse_args()?;
            self.expect(&TokenKind::RightParen)?;
            let call = Expr::MethodCall(MethodCall {
                object: Box::new(object),
                method: name,
                args,
                span,
            });

            if self.check(&TokenKind::Dot) {
                return self.parse_dot_access(call);
            }
            Ok(call)
        } else {
            let access = Expr::MemberAccess(MemberAccess {
                object: Box::new(object),
                member: name,
                span,
            });

            if self.check(&TokenKind::Dot) {
                return self.parse_dot_access(access);
            }
            Ok(access)
        }
    }

    fn parse_primary(&mut self) -> Result<Expr, DoniError> {
        match self.peek_kind() {
            TokenKind::StringLiteral => {
                let span = self.current_span();
                let raw = self.peek_lexeme().to_string();
                let value = raw[1..raw.len() - 1].to_string();
                self.advance();
                Ok(Expr::StringLiteral(value, span))
            }
            TokenKind::IntLiteral => {
                let span = self.current_span();
                let value: i64 = self.peek_lexeme().parse().map_err(|_| {
                    Self::error_at(&span, format!("invalid integer '{}'", self.peek_lexeme()))
                        .with_code(ErrorCode::E010)
                })?;
                self.advance();
                Ok(Expr::IntLiteral(value, span))
            }
            TokenKind::FloatLiteral => {
                let span = self.current_span();
                let value: f64 = self.peek_lexeme().parse().map_err(|_| {
                    Self::error_at(&span, format!("invalid float '{}'", self.peek_lexeme()))
                        .with_code(ErrorCode::E010)
                })?;
                self.advance();
                Ok(Expr::FloatLiteral(value, span))
            }
            TokenKind::Load => self.parse_load_call(),
            TokenKind::Play => self.parse_function_call("play"),
            TokenKind::Identifier => {
                let name = self.peek_lexeme().to_string();
                let span = self.current_span();
                self.advance();

                if self.check(&TokenKind::LeftParen) {
                    self.advance();
                    let args = self.parse_args()?;
                    self.expect(&TokenKind::RightParen)?;
                    Ok(Expr::FunctionCall(FunctionCall {
                        name,
                        namespace: None,
                        args,
                        span,
                    }))
                } else {
                    Ok(Expr::Identifier(name, span))
                }
            }
            TokenKind::LeftParen => {
                self.advance();
                let inner = self.parse_expr()?;
                self.expect(&TokenKind::RightParen)?;
                Ok(inner)
            }
            TokenKind::LeftBrace => self.parse_list(),
            _ => {
                let token = &self.tokens[self.current];
                Err(Self::error_at(
                    &token.span,
                    format!("expected expression, found '{}'", token.lexeme),
                )
                .with_code(ErrorCode::E001))
            }
        }
    }

    fn parse_list(&mut self) -> Result<Expr, DoniError> {
        let span = self.current_span();
        self.expect(&TokenKind::LeftBrace)?;

        let mut items = Vec::new();
        while !self.check(&TokenKind::RightBrace) {
            items.push(self.parse_expr()?);
            if !self.check(&TokenKind::Comma) {
                break;
            }
            self.advance();
        }

        self.expect(&TokenKind::RightBrace)?;
        Ok(Expr::List(items, span))
    }

    fn parse_load_call(&mut self) -> Result<Expr, DoniError> {
        let span = self.current_span();
        self.expect(&TokenKind::Load)?;

        if self.check(&TokenKind::DoubleColon) {
            self.advance();
        }

        if self.check(&TokenKind::LeftParen) {
            self.advance();
            let args = self.parse_args()?;
            self.expect(&TokenKind::RightParen)?;
            Ok(Expr::FunctionCall(FunctionCall {
                name: "load".to_string(),
                namespace: Some("std::os".to_string()),
                args,
                span,
            }))
        } else if self.check(&TokenKind::StringLiteral) {
            let arg_span = self.current_span();
            let raw = self.peek_lexeme().to_string();
            let value = raw[1..raw.len() - 1].to_string();
            self.advance();
            Ok(Expr::FunctionCall(FunctionCall {
                name: "load".to_string(),
                namespace: Some("std::os".to_string()),
                args: vec![Expr::StringLiteral(value, arg_span)],
                span,
            }))
        } else {
            Err(self
                .error("expected '(' or string after 'load::'")
                .with_code(ErrorCode::E009))
        }
    }

    fn parse_function_call(&mut self, name: &str) -> Result<Expr, DoniError> {
        let span = self.current_span();
        self.advance();

        self.expect(&TokenKind::LeftParen)?;
        let args = self.parse_args()?;
        self.expect(&TokenKind::RightParen)?;

        Ok(Expr::FunctionCall(FunctionCall {
            name: name.to_string(),
            namespace: None,
            args,
            span,
        }))
    }

    fn parse_args(&mut self) -> Result<Vec<Expr>, DoniError> {
        let mut args = Vec::new();
        if self.check(&TokenKind::RightParen) {
            return Ok(args);
        }

        args.push(self.parse_expr()?);
        while self.check(&TokenKind::Comma) {
            self.advance();
            if self.check(&TokenKind::RightParen) {
                break;
            }
            args.push(self.parse_expr()?);
        }

        Ok(args)
    }

    // --- Helpers ---

    fn peek_kind(&self) -> TokenKind {
        self.tokens[self.current].kind.clone()
    }

    fn peek_lexeme(&self) -> &str {
        &self.tokens[self.current].lexeme
    }

    fn current_span(&self) -> Span {
        self.tokens[self.current].span.clone()
    }

    fn check(&self, kind: &TokenKind) -> bool {
        !self.is_at_end() && self.tokens[self.current].kind == *kind
    }

    fn lookahead_is(&self, offset: usize, kind: &TokenKind) -> bool {
        let idx = self.current + offset;
        idx < self.tokens.len() && self.tokens[idx].kind == *kind
    }

    fn advance(&mut self) -> &Token {
        if !self.is_at_end() {
            self.current += 1;
        }
        &self.tokens[self.current.saturating_sub(1)]
    }

    fn expect(&mut self, kind: &TokenKind) -> Result<Token, DoniError> {
        if self.check(kind) {
            Ok(self.advance().clone())
        } else {
            let token = &self.tokens[self.current];
            Err(Self::error_at(
                &token.span,
                format!("expected {kind:?}, found '{}'", token.lexeme),
            )
            .with_code(ErrorCode::E004))
        }
    }

    fn expect_identifier(&mut self) -> Result<String, DoniError> {
        if self.check(&TokenKind::Identifier) || self.check(&TokenKind::Std) {
            Ok(self.advance().lexeme.clone())
        } else if let Some(err) = self.reserved_word_error() {
            Err(err)
        } else {
            let token = &self.tokens[self.current];
            let mut err = Self::error_at(
                &token.span,
                format!("expected identifier, found '{}'", token.lexeme),
            )
            .with_code(ErrorCode::E002);
            if let Some(suggestion) = Self::suggest_identifier(&token.lexeme) {
                err = err.with_suggestion(Suggestion {
                    message: format!("did you mean '{suggestion}'?"),
                    replacement: Some(suggestion),
                });
            }
            Err(err)
        }
    }

    fn expect_identifier_or_keyword(&mut self) -> Result<String, DoniError> {
        let kind = self.peek_kind();
        match kind {
            TokenKind::Identifier
            | TokenKind::Std
            | TokenKind::Sound
            | TokenKind::Skit
            | TokenKind::Play
            | TokenKind::Load
            | TokenKind::Init
            | TokenKind::Music
            | TokenKind::Meta => Ok(self.advance().lexeme.clone()),
            _ => self.expect_identifier(),
        }
    }

    fn expect_import_name(&mut self) -> Result<String, DoniError> {
        let kind = self.peek_kind();
        if kind == TokenKind::Identifier
            || TokenKind::keyword_from_str(&self.tokens[self.current].lexeme).is_some()
        {
            Ok(self.advance().lexeme.clone())
        } else {
            let token = &self.tokens[self.current];
            Err(Self::error_at(
                &token.span,
                format!("expected import name, found '{}'", token.lexeme),
            )
            .with_code(ErrorCode::E002))
        }
    }

    fn skip_comments(&mut self) {
        while !self.is_at_end() && self.tokens[self.current].kind == TokenKind::Comment {
            self.current += 1;
        }
    }

    fn is_at_end(&self) -> bool {
        self.current >= self.tokens.len()
            || matches!(self.tokens[self.current].kind, TokenKind::Eof)
    }

    fn error(&self, message: &str) -> DoniError {
        let token = &self.tokens[self.current.min(self.tokens.len() - 1)];
        Self::error_at(&token.span, message.to_string())
    }

    fn error_at(span: &Span, message: String) -> DoniError {
        DoniError::new(ErrorKind::Syntax, message).with_location(SourceLocation {
            line: span.line,
            column: span.column,
            file: None,
            source_line: None,
        })
    }

    fn suggest_identifier(input: &str) -> Option<String> {
        let known = [
            "sound",
            "skit",
            "set",
            "play",
            "load",
            "constructor",
            "realtime",
            "meta",
            "return",
            "use",
            "println",
            "print",
        ];
        known
            .iter()
            .filter(|k| levenshtein(input, k) <= 2)
            .min_by_key(|k| levenshtein(input, k))
            .map(ToString::to_string)
    }
}

#[allow(clippy::indexing_slicing)]
fn levenshtein(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let mut matrix = vec![vec![0usize; b.len() + 1]; a.len() + 1];

    for (i, row) in matrix.iter_mut().enumerate() {
        row[0] = i;
    }
    for (j, val) in matrix[0].iter_mut().enumerate() {
        *val = j;
    }

    for i in 1..=a.len() {
        for j in 1..=b.len() {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            matrix[i][j] = (matrix[i - 1][j] + 1)
                .min(matrix[i][j - 1] + 1)
                .min(matrix[i - 1][j - 1] + cost);
        }
    }

    matrix[a.len()][b.len()]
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
    use crate::lexer::Lexer;

    fn parse_source(source: &str) -> Result<Program, DoniError> {
        let tokens = Lexer::new(source).tokenize().unwrap();
        Parser::new(tokens).parse()
    }

    #[test]
    fn empty_program() {
        let program = parse_source("").unwrap();
        assert_eq!(program.uses.len(), 0);
        assert!(program.constructor.is_none());
        assert!(program.meta.is_none());
        assert!(program.realtime.is_none());
    }

    #[test]
    fn use_declarations() {
        let program = parse_source("use std::audio\nuse std::effects").unwrap();
        assert_eq!(program.uses.len(), 2);
        assert_eq!(program.uses[0].path, vec!["std", "audio"]);
        assert_eq!(program.uses[1].path, vec!["std", "effects"]);
    }

    #[test]
    fn use_with_semicolon() {
        let program = parse_source("use std::audio;").unwrap();
        assert_eq!(program.uses[0].path, vec!["std", "audio"]);
    }

    #[test]
    fn braced_use_imports() {
        let program = parse_source("use std::thread::{ constructor, realtime, actual }").unwrap();
        assert_eq!(program.uses.len(), 3);
        assert_eq!(program.uses[0].path, vec!["std", "thread", "constructor"]);
        assert_eq!(program.uses[1].path, vec!["std", "thread", "realtime"]);
        assert_eq!(program.uses[2].path, vec!["std", "thread", "actual"]);
    }

    #[test]
    fn braced_use_imports_with_semicolon() {
        let program = parse_source("use std::thread::{ constructor, realtime };").unwrap();
        assert_eq!(program.uses.len(), 2);
        assert_eq!(program.uses[0].path, vec!["std", "thread", "constructor"]);
        assert_eq!(program.uses[1].path, vec!["std", "thread", "realtime"]);
    }

    #[test]
    fn braced_use_single_import() {
        let program = parse_source("use std::thread::{ constructor }").unwrap();
        assert_eq!(program.uses.len(), 1);
        assert_eq!(program.uses[0].path, vec!["std", "thread", "constructor"]);
    }

    #[test]
    fn braced_use_trailing_comma() {
        let program = parse_source("use std::thread::{ constructor, realtime, }").unwrap();
        assert_eq!(program.uses.len(), 2);
    }

    #[test]
    fn braced_use_mixed_with_simple() {
        let source = "use std::audio\nuse std::thread::{ constructor, realtime }";
        let program = parse_source(source).unwrap();
        assert_eq!(program.uses.len(), 3);
        assert_eq!(program.uses[0].path, vec!["std", "audio"]);
        assert_eq!(program.uses[1].path, vec!["std", "thread", "constructor"]);
        assert_eq!(program.uses[2].path, vec!["std", "thread", "realtime"]);
    }

    #[test]
    fn braced_use_bad_token_errors() {
        let err = parse_source("use std::thread::{ 42 }").unwrap_err();
        assert!(err.message.contains("expected import name"));
    }

    #[test]
    fn empty_constructor() {
        let program = parse_source("constructor {}").unwrap();
        assert!(program.constructor.is_some());
        let block = program.constructor.unwrap();
        assert_eq!(block.kind, BlockKind::Constructor);
        assert_eq!(block.statements.len(), 0);
    }

    #[test]
    fn constructor_with_parens_and_return_type() {
        let program = parse_source("constructor () -> init {}").unwrap();
        assert!(program.constructor.is_some());
    }

    #[test]
    fn empty_meta() {
        let program = parse_source("meta {}").unwrap();
        assert!(program.meta.is_some());
        assert_eq!(program.meta.unwrap().kind, BlockKind::Meta);
    }

    #[test]
    fn empty_realtime() {
        let program = parse_source("realtime {}").unwrap();
        assert!(program.realtime.is_some());
        assert_eq!(program.realtime.unwrap().kind, BlockKind::Realtime);
    }

    #[test]
    fn sound_var_decl_with_load() {
        let program = parse_source("constructor { sound drums = load(\"drums.wav\"); }").unwrap();
        let stmts = &program.constructor.unwrap().statements;
        assert_eq!(stmts.len(), 1);
        match &stmts[0] {
            Statement::VarDecl(decl) => {
                assert_eq!(decl.name, "drums");
                assert!(matches!(decl.type_name, TypeName::Sound));
            }
            _ => panic!("expected VarDecl"),
        }
    }

    #[test]
    fn load_with_double_colon() {
        let program = parse_source("constructor { sound x = load::(\"file.wav\"); }").unwrap();
        let stmts = &program.constructor.unwrap().statements;
        match &stmts[0] {
            Statement::VarDecl(decl) => match &decl.initializer {
                Expr::FunctionCall(call) => {
                    assert_eq!(call.name, "load");
                    assert_eq!(call.args.len(), 1);
                }
                _ => panic!("expected FunctionCall"),
            },
            _ => panic!("expected VarDecl"),
        }
    }

    #[test]
    fn error_propagation() {
        let program = parse_source("constructor { sound drums = load(\"drums.wav\")??; }").unwrap();
        let stmts = &program.constructor.unwrap().statements;
        match &stmts[0] {
            Statement::VarDecl(decl) => {
                assert!(matches!(decl.initializer, Expr::ErrorPropagate(..)));
            }
            _ => panic!("expected VarDecl"),
        }
    }

    #[test]
    fn method_call_chain() {
        let program = parse_source(
            "constructor { sound drums = load(\"drums.wav\")??.expect(\"not found\"); }",
        )
        .unwrap();
        let stmts = &program.constructor.unwrap().statements;
        match &stmts[0] {
            Statement::VarDecl(decl) => {
                assert!(matches!(decl.initializer, Expr::MethodCall(..)));
            }
            _ => panic!("expected VarDecl"),
        }
    }

    #[test]
    fn realtime_method_calls() {
        let program =
            parse_source("realtime {\n  drums.gain(1.4);\n  melody.reverb(0.6, 0.3);\n}").unwrap();
        let stmts = &program.realtime.unwrap().statements;
        assert_eq!(stmts.len(), 2);
        assert!(matches!(
            stmts[0],
            Statement::ExprStmt(Expr::MethodCall(..))
        ));
        assert!(matches!(
            stmts[1],
            Statement::ExprStmt(Expr::MethodCall(..))
        ));
    }

    #[test]
    fn println_statement() {
        let program = parse_source("meta { println << \"hello\"; }").unwrap();
        let stmts = &program.meta.unwrap().statements;
        match &stmts[0] {
            Statement::PrintLn(p) => {
                assert_eq!(p.keyword, "println");
                assert_eq!(p.parts.len(), 1);
            }
            _ => panic!("expected PrintLn"),
        }
    }

    #[test]
    fn println_with_method_call() {
        let program = parse_source("meta { println << \"bpm: \" << drums.bpm(); }").unwrap();
        let stmts = &program.meta.unwrap().statements;
        match &stmts[0] {
            Statement::PrintLn(p) => {
                assert_eq!(p.parts.len(), 2);
                assert!(matches!(p.parts[1], Expr::MethodCall(..)));
            }
            _ => panic!("expected PrintLn"),
        }
    }

    #[test]
    fn for_loop() {
        let program =
            parse_source("meta { for (const auto& item : items) { print << item; } }").unwrap();
        let stmts = &program.meta.unwrap().statements;
        match &stmts[0] {
            Statement::ForLoop(f) => {
                assert!(f.binding.is_const);
                assert!(f.binding.is_auto);
                assert!(f.binding.is_ref);
                assert_eq!(f.binding.name, "item");
                assert_eq!(f.body.len(), 1);
            }
            _ => panic!("expected ForLoop"),
        }
    }

    #[test]
    fn generic_var_decl() {
        let program =
            parse_source("meta { vector<double> samples = drums.arraySamples(); }").unwrap();
        let stmts = &program.meta.unwrap().statements;
        match &stmts[0] {
            Statement::VarDecl(decl) => {
                assert_eq!(decl.name, "samples");
                match &decl.type_name {
                    TypeName::Generic { name, type_param } => {
                        assert_eq!(name, "vector");
                        assert_eq!(type_param, "double");
                    }
                    _ => panic!("expected Generic type"),
                }
            }
            _ => panic!("expected VarDecl"),
        }
    }

    #[test]
    fn return_statement() {
        let program = parse_source("constructor { return; }").unwrap();
        let stmts = &program.constructor.unwrap().statements;
        assert!(matches!(stmts[0], Statement::Return(..)));
    }

    #[test]
    fn play_function_call() {
        let program = parse_source("realtime { play(drums); }").unwrap();
        let stmts = &program.realtime.unwrap().statements;
        match &stmts[0] {
            Statement::ExprStmt(Expr::FunctionCall(call)) => {
                assert_eq!(call.name, "play");
                assert_eq!(call.args.len(), 1);
            }
            _ => panic!("expected play FunctionCall"),
        }
    }

    #[test]
    fn full_program_structure() {
        let source = r#"
use std::audio
use std::io
use std::effects

constructor {
    sound drums = load("drums.wav");
}

meta {
    println << "hi";
}

realtime {
    drums.play();
}
"#;
        let program = parse_source(source).unwrap();
        assert_eq!(program.uses.len(), 3);
        assert!(program.constructor.is_some());
        assert!(program.meta.is_some());
        assert!(program.realtime.is_some());
    }

    #[test]
    fn duplicate_constructor_error() {
        let result = parse_source("constructor {} constructor {}");
        assert!(result.is_err());
        let err = result.unwrap_err();
        assert!(err.message.contains("duplicate"));
    }

    #[test]
    fn unexpected_token_error() {
        let result = parse_source("foobar }");
        assert!(result.is_err());
    }

    #[test]
    fn levenshtein_distance() {
        assert_eq!(levenshtein("play", "plya"), 2);
        assert_eq!(levenshtein("sound", "sound"), 0);
        assert_eq!(levenshtein("abc", "xyz"), 3);
    }

    #[test]
    fn suggestion_for_typo() {
        let suggestion = Parser::suggest_identifier("plya");
        assert_eq!(suggestion, Some("play".to_string()));
    }

    #[test]
    fn no_suggestion_for_unrelated() {
        let suggestion = Parser::suggest_identifier("xyzabc");
        assert!(suggestion.is_none());
    }

    #[test]
    fn parse_demo_doni() {
        let source = std::fs::read_to_string("examples/demo.doni");
        if let Ok(source) = source {
            let tokens = Lexer::new(&source).tokenize();
            assert!(tokens.is_ok(), "lexer failed: {tokens:?}");
            let program = Parser::new(tokens.unwrap()).parse();
            assert!(program.is_ok(), "parser failed: {program:?}");
            let program = program.unwrap();
            assert_eq!(program.uses.len(), 3);
            assert!(program.constructor.is_some());
            assert!(program.meta.is_some());
            assert!(program.realtime.is_some());
        }
    }

    #[test]
    fn comments_are_skipped() {
        let program = parse_source("// comment\nconstructor {\n// another\n}").unwrap();
        assert!(program.constructor.is_some());
    }

    #[test]
    fn member_access_with_int() {
        let program = parse_source("realtime { play(navset.1); }").unwrap();
        let stmts = &program.realtime.unwrap().statements;
        match &stmts[0] {
            Statement::ExprStmt(Expr::FunctionCall(call)) => {
                assert!(matches!(call.args[0], Expr::MemberAccess(..)));
            }
            _ => panic!("expected FunctionCall with MemberAccess arg"),
        }
    }

    #[test]
    fn duplicate_meta_error() {
        let result = parse_source("meta {} meta {}");
        assert!(result.is_err());
        assert!(result.unwrap_err().message.contains("duplicate"));
    }

    #[test]
    fn duplicate_realtime_error() {
        let result = parse_source("realtime {} realtime {}");
        assert!(result.is_err());
        assert!(result.unwrap_err().message.contains("duplicate"));
    }

    #[test]
    fn skit_var_decl() {
        let program = parse_source("constructor { skit s = load(\"s.wav\"); }").unwrap();
        let stmts = &program.constructor.unwrap().statements;
        match &stmts[0] {
            Statement::VarDecl(decl) => {
                assert!(matches!(decl.type_name, TypeName::Skit));
                assert_eq!(decl.name, "s");
            }
            _ => panic!("expected VarDecl"),
        }
    }

    #[test]
    fn for_loop_no_qualifiers() {
        let program = parse_source("meta { for (item : items) { print << item; } }").unwrap();
        let stmts = &program.meta.unwrap().statements;
        match &stmts[0] {
            Statement::ForLoop(f) => {
                assert!(!f.binding.is_const);
                assert!(!f.binding.is_auto);
                assert!(!f.binding.is_ref);
            }
            _ => panic!("expected ForLoop"),
        }
    }

    #[test]
    fn for_loop_const_only() {
        let program = parse_source("meta { for (const item : items) { print << item; } }").unwrap();
        let stmts = &program.meta.unwrap().statements;
        match &stmts[0] {
            Statement::ForLoop(f) => {
                assert!(f.binding.is_const);
                assert!(!f.binding.is_auto);
                assert!(!f.binding.is_ref);
            }
            _ => panic!("expected ForLoop"),
        }
    }

    #[test]
    fn chained_member_access_int_then_method() {
        let program = parse_source("realtime { navset.1.bpm(); }").unwrap();
        let stmts = &program.realtime.unwrap().statements;
        match &stmts[0] {
            Statement::ExprStmt(Expr::MethodCall(call)) => {
                assert_eq!(call.method, "bpm");
                assert!(matches!(*call.object, Expr::MemberAccess(..)));
            }
            _ => panic!("expected MethodCall on MemberAccess"),
        }
    }

    #[test]
    fn method_chain_on_method() {
        let program = parse_source("realtime { drums.gain(1.0).reverb(0.5); }").unwrap();
        let stmts = &program.realtime.unwrap().statements;
        match &stmts[0] {
            Statement::ExprStmt(Expr::MethodCall(call)) => {
                assert_eq!(call.method, "reverb");
                assert!(matches!(*call.object, Expr::MethodCall(..)));
            }
            _ => panic!("expected chained MethodCall"),
        }
    }

    #[test]
    fn member_access_property() {
        let program = parse_source("meta { println << drums.name; }").unwrap();
        let stmts = &program.meta.unwrap().statements;
        match &stmts[0] {
            Statement::PrintLn(p) => {
                assert!(matches!(p.parts[0], Expr::MemberAccess(..)));
            }
            _ => panic!("expected PrintLn"),
        }
    }

    #[test]
    fn member_access_chain_property() {
        let program = parse_source("meta { println << drums.info.name; }").unwrap();
        let stmts = &program.meta.unwrap().statements;
        match &stmts[0] {
            Statement::PrintLn(p) => match &p.parts[0] {
                Expr::MemberAccess(access) => {
                    assert_eq!(access.member, "name");
                    assert!(matches!(*access.object, Expr::MemberAccess(..)));
                }
                _ => panic!("expected MemberAccess"),
            },
            _ => panic!("expected PrintLn"),
        }
    }

    #[test]
    fn identifier_function_call() {
        let program = parse_source("realtime { myFunc(1, 2); }").unwrap();
        let stmts = &program.realtime.unwrap().statements;
        match &stmts[0] {
            Statement::ExprStmt(Expr::FunctionCall(call)) => {
                assert_eq!(call.name, "myFunc");
                assert!(call.namespace.is_none());
                assert_eq!(call.args.len(), 2);
            }
            _ => panic!("expected FunctionCall"),
        }
    }

    #[test]
    fn expression_error_on_bad_token() {
        let result = parse_source("realtime { ; }");
        assert!(result.is_err());
        assert!(result.unwrap_err().message.contains("expected expression"));
    }

    #[test]
    fn load_direct_string() {
        let program = parse_source("constructor { sound x = load::\"file.wav\"; }").unwrap();
        let stmts = &program.constructor.unwrap().statements;
        match &stmts[0] {
            Statement::VarDecl(decl) => match &decl.initializer {
                Expr::FunctionCall(call) => {
                    assert_eq!(call.name, "load");
                    assert_eq!(call.args.len(), 1);
                }
                _ => panic!("expected FunctionCall"),
            },
            _ => panic!("expected VarDecl"),
        }
    }

    #[test]
    fn load_error_no_arg() {
        let result = parse_source("constructor { sound x = load:: ; }");
        assert!(result.is_err());
    }

    #[test]
    fn trailing_comma_in_args() {
        let program = parse_source("realtime { drums.reverb(0.5, 0.3,); }").unwrap();
        let stmts = &program.realtime.unwrap().statements;
        match &stmts[0] {
            Statement::ExprStmt(Expr::MethodCall(call)) => {
                assert_eq!(call.args.len(), 2);
            }
            _ => panic!("expected MethodCall"),
        }
    }

    #[test]
    fn expect_wrong_token_error() {
        let result = parse_source("constructor (");
        assert!(result.is_err());
    }

    #[test]
    fn identifier_expected_error_with_suggestion() {
        // 'return' is keyword not identifier, triggers expect_identifier error
        // suggest_identifier("return") finds "return" at distance 0
        let result = parse_source("use return");
        assert!(result.is_err());
        let err = result.unwrap_err();
        assert!(err.suggestions.iter().any(|s| s.message.contains("return")));
    }

    #[test]
    fn identifier_expected_error_no_suggestion() {
        // IntLiteral has no close match in suggest_identifier
        let result = parse_source("constructor { sound 42 = load(\"f\"); }");
        assert!(result.is_err());
        let err = result.unwrap_err();
        assert_eq!(err.suggestions.len(), 0);
    }

    #[test]
    fn print_without_endl() {
        let program = parse_source("meta { print << drums; }").unwrap();
        let stmts = &program.meta.unwrap().statements;
        match &stmts[0] {
            Statement::PrintLn(p) => {
                assert_eq!(p.keyword, "print");
                assert_eq!(p.parts.len(), 1);
            }
            _ => panic!("expected PrintLn"),
        }
    }

    #[test]
    fn load_without_namespace() {
        let program = parse_source("constructor { sound x = load(\"file.wav\"); }").unwrap();
        let stmts = &program.constructor.unwrap().statements;
        match &stmts[0] {
            Statement::VarDecl(decl) => match &decl.initializer {
                Expr::FunctionCall(call) => {
                    assert_eq!(call.namespace, Some("std::os".to_string()));
                }
                _ => panic!("expected FunctionCall"),
            },
            _ => panic!("expected VarDecl"),
        }
    }

    #[test]
    fn int_literal_expr() {
        let program = parse_source("realtime { drums.gain(42); }").unwrap();
        let stmts = &program.realtime.unwrap().statements;
        match &stmts[0] {
            Statement::ExprStmt(Expr::MethodCall(call)) => {
                assert!(matches!(call.args[0], Expr::IntLiteral(42, ..)));
            }
            _ => panic!("expected MethodCall"),
        }
    }

    #[test]
    fn float_literal_expr() {
        let program = parse_source("realtime { drums.gain(1.5); }").unwrap();
        let stmts = &program.realtime.unwrap().statements;
        match &stmts[0] {
            Statement::ExprStmt(Expr::MethodCall(call)) => match &call.args[0] {
                Expr::FloatLiteral(v, _) => assert!((v - 1.5).abs() < f64::EPSILON),
                _ => panic!("expected FloatLiteral"),
            },
            _ => panic!("expected MethodCall"),
        }
    }

    #[test]
    fn identifier_as_expression() {
        let program = parse_source("realtime { drums; }").unwrap();
        let stmts = &program.realtime.unwrap().statements;
        assert!(matches!(
            stmts[0],
            Statement::ExprStmt(Expr::Identifier(..))
        ));
    }

    #[test]
    fn trailing_comment_before_eof() {
        let program = parse_source("constructor {}\n// trailing comment").unwrap();
        assert!(program.constructor.is_some());
    }

    #[test]
    fn return_without_semicolon() {
        let program = parse_source("constructor { return }").unwrap();
        let stmts = &program.constructor.unwrap().statements;
        assert!(matches!(stmts[0], Statement::Return(..)));
    }

    #[test]
    fn var_decl_without_semicolon() {
        let program = parse_source("constructor { sound x = load(\"f.wav\") }").unwrap();
        let stmts = &program.constructor.unwrap().statements;
        assert!(matches!(stmts[0], Statement::VarDecl(..)));
    }

    #[test]
    fn for_loop_body_with_comments() {
        let program =
            parse_source("meta { for (item : items) {\n// comment\nprint << item;\n} }").unwrap();
        let stmts = &program.meta.unwrap().statements;
        match &stmts[0] {
            Statement::ForLoop(f) => assert_eq!(f.body.len(), 1),
            _ => panic!("expected ForLoop"),
        }
    }

    #[test]
    fn expect_identifier_or_keyword_fallthrough() {
        // 'for' is a keyword not in expect_identifier_or_keyword match arms
        // triggers fallthrough to expect_identifier which fails
        let result = parse_source("realtime { drums.for(); }");
        assert!(result.is_err());
    }

    #[test]
    fn println_no_parts() {
        let program = parse_source("meta { println; }").unwrap();
        let stmts = &program.meta.unwrap().statements;
        match &stmts[0] {
            Statement::PrintLn(p) => assert_eq!(p.parts.len(), 0),
            _ => panic!("expected PrintLn"),
        }
    }

    #[test]
    fn meta_with_parens_and_return_type() {
        let program = parse_source("meta () -> meta {}").unwrap();
        assert!(program.meta.is_some());
        assert_eq!(program.meta.unwrap().kind, BlockKind::Meta);
    }

    #[test]
    fn realtime_with_parens_and_return_type() {
        let program = parse_source("realtime () -> music {}").unwrap();
        assert!(program.realtime.is_some());
        assert_eq!(program.realtime.unwrap().kind, BlockKind::Realtime);
    }

    #[test]
    fn keyword_as_member_access_sound() {
        // 'sound' keyword used as member name after dot
        let program = parse_source("realtime { drums.sound; }").unwrap();
        let stmts = &program.realtime.unwrap().statements;
        match &stmts[0] {
            Statement::ExprStmt(Expr::MemberAccess(a)) => assert_eq!(a.member, "sound"),
            _ => panic!("expected MemberAccess"),
        }
    }

    #[test]
    fn keyword_as_member_access_skit() {
        let program = parse_source("realtime { drums.skit; }").unwrap();
        let stmts = &program.realtime.unwrap().statements;
        match &stmts[0] {
            Statement::ExprStmt(Expr::MemberAccess(a)) => assert_eq!(a.member, "skit"),
            _ => panic!("expected MemberAccess"),
        }
    }

    #[test]
    fn keyword_as_method_play() {
        let program = parse_source("realtime { drums.play(); }").unwrap();
        let stmts = &program.realtime.unwrap().statements;
        match &stmts[0] {
            Statement::ExprStmt(Expr::MethodCall(c)) => assert_eq!(c.method, "play"),
            _ => panic!("expected MethodCall"),
        }
    }

    #[test]
    fn keyword_as_method_load() {
        let program = parse_source("realtime { drums.load(); }").unwrap();
        let stmts = &program.realtime.unwrap().statements;
        match &stmts[0] {
            Statement::ExprStmt(Expr::MethodCall(c)) => assert_eq!(c.method, "load"),
            _ => panic!("expected MethodCall"),
        }
    }

    #[test]
    fn keyword_as_member_init() {
        let program = parse_source("realtime { drums.init; }").unwrap();
        let stmts = &program.realtime.unwrap().statements;
        match &stmts[0] {
            Statement::ExprStmt(Expr::MemberAccess(a)) => assert_eq!(a.member, "init"),
            _ => panic!("expected MemberAccess"),
        }
    }

    #[test]
    fn keyword_as_member_music() {
        let program = parse_source("realtime { drums.music; }").unwrap();
        let stmts = &program.realtime.unwrap().statements;
        match &stmts[0] {
            Statement::ExprStmt(Expr::MemberAccess(a)) => assert_eq!(a.member, "music"),
            _ => panic!("expected MemberAccess"),
        }
    }

    #[test]
    fn keyword_as_member_meta() {
        let program = parse_source("realtime { drums.meta; }").unwrap();
        let stmts = &program.realtime.unwrap().statements;
        match &stmts[0] {
            Statement::ExprStmt(Expr::MemberAccess(a)) => assert_eq!(a.member, "meta"),
            _ => panic!("expected MemberAccess"),
        }
    }

    #[test]
    fn use_std_path() {
        // 'std' keyword used as first segment of use path
        let program = parse_source("use std::audio").unwrap();
        assert_eq!(program.uses[0].path, vec!["std", "audio"]);
    }

    #[test]
    fn use_keyword_in_path() {
        // Keywords after :: in use path go through expect_identifier_or_keyword
        let program = parse_source("use std::sound").unwrap();
        assert_eq!(program.uses[0].path, vec!["std", "sound"]);
    }

    #[test]
    fn use_keyword_meta_in_path() {
        let program = parse_source("use std::meta").unwrap();
        assert_eq!(program.uses[0].path, vec!["std", "meta"]);
    }

    #[test]
    fn for_loop_eof_in_body() {
        // Unterminated for loop body — hits EOF before RightBrace
        let result = parse_source("meta { for (item : items) { print << item;");
        assert!(result.is_err());
    }

    #[test]
    fn block_eof_before_close() {
        // Block hits EOF without closing brace
        let result = parse_source("constructor { sound x = load(\"f\")");
        assert!(result.is_err());
    }

    #[test]
    fn multiple_uses_and_blocks() {
        let source = r#"
use std::audio
use std::effects
use std::io

constructor () -> init {
    sound drums = load("drums.wav");
    skit melody = load("melody.wav");
}

meta () -> meta {
    println << drums.name;
}

realtime () -> music {
    play(drums);
}
"#;
        let program = parse_source(source).unwrap();
        assert_eq!(program.uses.len(), 3);
        assert!(program.constructor.is_some());
        assert!(program.meta.is_some());
        assert!(program.realtime.is_some());
    }

    #[test]
    fn generic_var_decl_without_semicolon() {
        let program =
            parse_source("meta { vector<double> samples = drums.arraySamples() }").unwrap();
        let stmts = &program.meta.unwrap().statements;
        assert!(matches!(stmts[0], Statement::VarDecl(..)));
    }

    #[test]
    fn empty_args_function_call() {
        let program = parse_source("realtime { drums.stop(); }").unwrap();
        let stmts = &program.realtime.unwrap().statements;
        match &stmts[0] {
            Statement::ExprStmt(Expr::MethodCall(c)) => assert_eq!(c.args.len(), 0),
            _ => panic!("expected MethodCall"),
        }
    }

    #[test]
    fn multiple_statements_in_block() {
        let program =
            parse_source("realtime {\n  drums.gain(1.0);\n  drums.play();\n  melody.play();\n}")
                .unwrap();
        let stmts = &program.realtime.unwrap().statements;
        assert_eq!(stmts.len(), 3);
    }

    #[test]
    fn error_location_reported() {
        let result = parse_source("constructor { ; }");
        let err = result.unwrap_err();
        assert!(err.location.is_some());
        let loc = err.location.unwrap();
        assert!(loc.line > 0);
        assert!(loc.column > 0);
    }

    #[test]
    fn for_loop_comment_before_closing_brace() {
        // Comment is last thing before }, skip_comments then check RightBrace -> break
        let program =
            parse_source("meta { for (item : items) {\nprint << item;\n// trailing\n} }").unwrap();
        let stmts = &program.meta.unwrap().statements;
        match &stmts[0] {
            Statement::ForLoop(f) => assert_eq!(f.body.len(), 1),
            _ => panic!("expected ForLoop"),
        }
    }

    #[test]
    fn block_comment_before_closing_brace() {
        // Comment is last thing in block before }
        let program = parse_source("constructor {\nsound x = load(\"f\");\n// end\n}").unwrap();
        assert!(program.constructor.is_some());
    }

    #[test]
    fn only_comments_in_program() {
        // Program with only comments — exercises skip_comments at top level
        let program = parse_source("// just a comment\n// another one").unwrap();
        assert!(program.constructor.is_none());
        assert!(program.meta.is_none());
        assert!(program.realtime.is_none());
    }

    fn token(kind: TokenKind, lexeme: &str) -> Token {
        Token {
            kind,
            lexeme: lexeme.to_string(),
            span: Span {
                start: 0,
                end: lexeme.len(),
                line: 1,
                column: 1,
            },
        }
    }

    #[test]
    fn block_signature_with_return_type() {
        let program = parse_source("constructor() -> init {\n}\nmeta() {\n}").unwrap();
        assert!(program.constructor.is_some());
        assert!(program.meta.is_some());
    }

    #[test]
    fn println_with_semicolon() {
        let program = parse_source("meta {\n    println << 1;\n}").unwrap();
        assert_eq!(program.meta.unwrap().statements.len(), 1);
    }

    #[test]
    fn var_decl_without_type_is_an_error() {
        let mut parser = Parser::new(vec![
            token(TokenKind::Identifier, "x"),
            token(TokenKind::Eof, ""),
        ]);
        let err = parser.parse_var_decl().unwrap_err();
        assert!(err.message.contains("expected type name"));
    }

    #[test]
    fn integer_overflow_is_an_error() {
        let err = parse_source("meta {\n    println << 99999999999999999999\n}").unwrap_err();
        assert!(err.message.contains("invalid integer"));
    }

    #[test]
    fn malformed_float_token_is_an_error() {
        let mut parser = Parser::new(vec![
            token(TokenKind::FloatLiteral, "1.x"),
            token(TokenKind::Eof, ""),
        ]);
        let err = parser.parse_expr().unwrap_err();
        assert!(err.message.contains("invalid float"));
    }

    #[test]
    fn advance_past_end_stays_at_end() {
        let mut parser = Parser::new(vec![token(TokenKind::Eof, "")]);
        parser.advance();
        parser.advance();
        assert!(parser.is_at_end());
    }

    #[test]
    fn deep_nesting_returns_error_instead_of_stack_overflow() {
        let depth = MAX_EXPR_DEPTH + 1;
        let open = "(".repeat(depth);
        let close = ")".repeat(depth);
        let source = format!("constructor {{ println << {open}1{close}; }}");
        let err = parse_source(&source).unwrap_err();
        assert!(
            err.message.contains("nesting is too deep"),
            "expected depth error, got: {}",
            err.message
        );
    }

    #[test]
    fn nesting_below_limit_succeeds() {
        let open = "(".repeat(20);
        let close = ")".repeat(20);
        let source = format!("constructor {{ println << {open}1{close}; }}");
        parse_source(&source).unwrap();
    }
}
