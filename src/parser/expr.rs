//! Operator tables for expression parsing.
//!
//! Precedence follows C, from loosest to tightest: assignment, `||`, `&&`,
//! `== !=`, `< > <= >=`, `+ -`, `* / %`, prefix `- !`, then postfix
//! `[]`, `++`, `--`, calls and member access. Binary operators are left
//! associative; assignment is right associative.

use crate::lexer::TokenKind;
use crate::parser::ast::{BinaryOp, Expr, UnaryOp};

/// Binary operator for a token and its binding power (higher binds tighter).
pub(super) const fn binary_op(kind: &TokenKind) -> Option<(BinaryOp, u8)> {
    use TokenKind as K;

    let entry = match kind {
        K::OrOr => (BinaryOp::Or, 1),
        K::AndAnd => (BinaryOp::And, 2),
        K::EqualEqual => (BinaryOp::Eq, 3),
        K::BangEqual => (BinaryOp::Ne, 3),
        K::LessThan => (BinaryOp::Lt, 4),
        K::GreaterThan => (BinaryOp::Gt, 4),
        K::LessEqual => (BinaryOp::Le, 4),
        K::GreaterEqual => (BinaryOp::Ge, 4),
        K::Plus => (BinaryOp::Add, 5),
        K::Minus => (BinaryOp::Sub, 5),
        K::Star => (BinaryOp::Mul, 6),
        K::Slash => (BinaryOp::Div, 6),
        K::Percent => (BinaryOp::Rem, 6),
        _ => return None,
    };
    Some(entry)
}

/// Assignment token: `Some(None)` for `=`, `Some(Some(op))` for `op=`.
#[allow(clippy::option_option)]
pub(super) const fn assign_op(kind: &TokenKind) -> Option<Option<BinaryOp>> {
    use TokenKind as K;

    match kind {
        K::Equals => Some(None),
        K::PlusEqual => Some(Some(BinaryOp::Add)),
        K::MinusEqual => Some(Some(BinaryOp::Sub)),
        K::StarEqual => Some(Some(BinaryOp::Mul)),
        K::SlashEqual => Some(Some(BinaryOp::Div)),
        _ => None,
    }
}

/// Prefix operator for a token.
pub(super) const fn unary_op(kind: &TokenKind) -> Option<UnaryOp> {
    match kind {
        TokenKind::Minus => Some(UnaryOp::Neg),
        TokenKind::Bang => Some(UnaryOp::Not),
        _ => None,
    }
}

/// Whether `expr` can be assigned to: a variable or an element of one.
pub(super) fn is_place(expr: &Expr) -> bool {
    match expr {
        Expr::Identifier(..) => true,
        Expr::Index(index) => matches!(*index.object, Expr::Identifier(..)),
        _ => false,
    }
}

#[cfg(test)]
#[cfg_attr(coverage_nightly, coverage(off))]
#[allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::needless_pass_by_value
)]
mod tests {
    use super::*;
    use crate::error::DoniError;
    use crate::formatter::format_source;
    use crate::lexer::Lexer;
    use crate::parser::ast::Statement;
    use crate::parser::parse::Parser;
    use proptest::prelude::*;

    fn parse_meta(body: &str) -> Result<Vec<Statement>, DoniError> {
        let tokens = Lexer::new(&format!("meta {{\n{body}\n}}")).tokenize()?;
        Ok(Parser::new(tokens).parse()?.meta.unwrap().statements)
    }

    fn expr_of(stmt: &Statement) -> &Expr {
        match stmt {
            Statement::ExprStmt(e) => e,
            Statement::PrintLn(p) => &p.parts[0],
            other => panic!("not an expression: {other:?}"),
        }
    }

    /// Span-free rendering of an expression, fully parenthesized.
    fn sexpr(expr: &Expr) -> String {
        match expr {
            Expr::IntLiteral(i, _) => i.to_string(),
            Expr::FloatLiteral(f, _) => format!("{f:?}"),
            Expr::StringLiteral(s, _) => format!("{s:?}"),
            Expr::Identifier(n, _) => n.clone(),
            Expr::Binary(b) => format!("({:?} {} {})", b.op, sexpr(&b.left), sexpr(&b.right)),
            Expr::Unary(u) => format!("({:?} {})", u.op, sexpr(&u.operand)),
            Expr::Assign(a) => format!("(= {:?} {} {})", a.op, sexpr(&a.target), sexpr(&a.value)),
            Expr::Index(i) => format!("([] {} {})", sexpr(&i.object), sexpr(&i.index)),
            Expr::IncDec(i) => format!(
                "({} {})",
                if i.increment { "++" } else { "--" },
                sexpr(&i.target)
            ),
            Expr::List(items, _) => {
                let parts: Vec<_> = items.iter().map(sexpr).collect();
                format!("{{{}}}", parts.join(" "))
            }
            Expr::MethodCall(m) => format!("(.{} {})", m.method, sexpr(&m.object)),
            other => format!("{other:?}"),
        }
    }

    fn tree(source: &str) -> String {
        let stmts = parse_meta(source).unwrap();
        sexpr(expr_of(&stmts[0]))
    }

    #[test]
    fn multiplicative_binds_tighter_than_additive() {
        let (_, mul) = binary_op(&TokenKind::Star).unwrap();
        let (_, add) = binary_op(&TokenKind::Plus).unwrap();
        assert!(mul > add);
    }

    #[test]
    fn non_operators() {
        assert!(binary_op(&TokenKind::Comma).is_none());
        assert!(binary_op(&TokenKind::ShiftLeft).is_none());
        assert!(assign_op(&TokenKind::Plus).is_none());
        assert!(unary_op(&TokenKind::Plus).is_none());
        assert_eq!(assign_op(&TokenKind::Equals), Some(None));
    }

    #[test]
    fn precedence_table() {
        let cases = [
            ("1 + 2 * 3", "(Add 1 (Mul 2 3))"),
            ("a - b - c", "(Sub (Sub a b) c)"),
            ("!a && b || c", "(Or (And (Not a) b) c)"),
            ("-x * y", "(Mul (Neg x) y)"),
            ("(1 + 2) * 3", "(Mul (Add 1 2) 3)"),
            ("a < b == c >= d", "(Eq (Lt a b) (Ge c d))"),
            ("a || b && c", "(Or a (And b c))"),
            ("a != b % 2", "(Ne a (Rem b 2))"),
            ("a > b <= c / d", "(Le (Gt a b) (Div c d))"),
            ("x = y = 1 + 2", "(= None x (= None y (Add 1 2)))"),
            ("- -x", "(Neg (Neg x))"),
        ];
        for (source, want) in cases {
            assert_eq!(tree(&format!("{source};")), want, "{source}");
        }
    }

    #[test]
    fn snapshot_per_operator() {
        let cases = [
            ("x += 1", "(= Some(Add) x 1)"),
            ("x -= 1", "(= Some(Sub) x 1)"),
            ("x *= 2", "(= Some(Mul) x 2)"),
            ("x /= 2", "(= Some(Div) x 2)"),
            ("x++", "(++ x)"),
            ("xs[i]--", "(-- ([] xs i))"),
            ("xs[i - 1] = 0.5", "(= None ([] xs (Sub i 1)) 0.5)"),
            ("{0.1, -0.3, 2,}", "{0.1 (Neg 0.3) 2}"),
            ("{}", "{}"),
            ("s.arraySamples()[0]", "([] (.arraySamples s) 0)"),
        ];
        for (source, want) in cases {
            assert_eq!(tree(&format!("{source};")), want, "{source}");
        }
    }

    #[test]
    fn println_stops_at_shift_left() {
        let stmts = parse_meta("println << 1 + 2 << a < b << endl;").unwrap();
        let Statement::PrintLn(p) = &stmts[0] else {
            panic!("expected println")
        };
        let parts: Vec<_> = p.parts.iter().map(sexpr).collect();
        assert_eq!(parts, ["(Add 1 2)", "(Lt a b)"]);
    }

    #[test]
    fn generic_declaration_with_initializer_list() {
        let stmts = parse_meta("vector<double> xs = {0.1, 0.5, -0.3};").unwrap();
        let Statement::TypedDecl(decl) = &stmts[0] else {
            panic!("expected declaration")
        };
        assert_eq!(
            sexpr(decl.initializer.as_ref().unwrap()),
            "{0.1 0.5 (Neg 0.3)}"
        );
    }

    #[test]
    fn invalid_targets_are_rejected() {
        let err = parse_meta("1 = 2;").unwrap_err();
        assert_eq!(err.message, "cannot assign to this expression");
        assert_eq!(err.location.unwrap().column, 3);
        let err = parse_meta("(a + b)++;").unwrap_err();
        assert_eq!(err.message, "cannot apply '++' to this expression");
        assert!(parse_meta("f()[0] = 1;").is_err());
    }

    #[test]
    fn unclosed_groups_are_errors() {
        assert!(parse_meta("(1 + 2;").is_err());
        assert!(parse_meta("xs[1;").is_err());
        assert!(parse_meta("x = {1, 2").is_err());
        assert!(parse_meta("x = 1 +").is_err());
    }

    #[test]
    fn is_place_accepts_variables_and_elements() {
        let stmts = parse_meta("x; xs[0]; f()[0]; 1;").unwrap();
        let places: Vec<_> = stmts.iter().map(|s| is_place(expr_of(s))).collect();
        assert_eq!(places, [true, true, false, false]);
    }

    fn arb_expr() -> impl Strategy<Value = String> {
        let leaf = prop_oneof![
            (0i64..1000).prop_map(|i| i.to_string()),
            (0u32..1000).prop_map(|i| format!("{i}.5")),
            "[a-z]{1,3}".prop_filter("not a keyword", |s| TokenKind::keyword_from_str(s)
                .is_none()),
        ];
        leaf.prop_recursive(4, 32, 4, |inner| {
            let ops = prop_oneof![
                Just("+"),
                Just("-"),
                Just("*"),
                Just("/"),
                Just("%"),
                Just("=="),
                Just("!="),
                Just("<"),
                Just(">"),
                Just("<="),
                Just(">="),
                Just("&&"),
                Just("||"),
            ];
            prop_oneof![
                (inner.clone(), ops, inner.clone()).prop_map(|(a, op, b)| format!("{a} {op} {b}")),
                inner.clone().prop_map(|a| format!("- {a}")),
                inner.clone().prop_map(|a| format!("!{a}")),
                inner.clone().prop_map(|a| format!("({a})")),
                (inner.clone(), inner).prop_map(|(a, b)| format!("xs[{a}] + {{{b}, - {a}}}[0]")),
            ]
        })
    }

    proptest! {
        #[test]
        fn parse_format_parse_is_stable(source in arb_expr()) {
            let program = format!("meta {{\nprintln << {source};\nx = {source};\n}}\n");
            let formatted = format_source(&program).unwrap();
            let before = parse_meta_program(&program);
            let after = parse_meta_program(&formatted);
            prop_assert_eq!(before, after);
        }
    }

    fn parse_meta_program(source: &str) -> Vec<String> {
        let tokens = Lexer::new(source).tokenize().unwrap();
        let program = Parser::new(tokens).parse().unwrap();
        program
            .meta
            .unwrap()
            .statements
            .iter()
            .map(|s| sexpr(expr_of(s)))
            .collect()
    }
}
