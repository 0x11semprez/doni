//! Operator semantics on runtime values.
//!
//! Ints and floats mix as in C++: if either side is a float the result is a
//! float. Int arithmetic is checked, so overflow, division by zero and modulo
//! by zero are runtime errors at the operator instead of a panic.

use crate::error::{DoniError, ErrorCode, ErrorKind, SourceLocation};
use crate::interpreter::value::Value;
use crate::lexer::Span;
use crate::parser::ast::{BinaryOp, UnaryOp};
use std::cmp::Ordering;

/// A number pulled out of a value, keeping int and float apart.
#[derive(Debug, Clone, Copy)]
enum Num {
    Int(i64),
    Float(f64),
}

impl Num {
    const fn of(value: &Value) -> Option<Self> {
        match value {
            Value::Int(i) => Some(Self::Int(*i)),
            Value::Float(f) => Some(Self::Float(*f)),
            _ => None,
        }
    }

    const fn to_f64(self) -> f64 {
        match self {
            Self::Int(i) => i as f64,
            Self::Float(f) => f,
        }
    }
}

/// Source text of an operator, for error messages.
const fn symbol(op: BinaryOp) -> &'static str {
    match op {
        BinaryOp::Add => "+",
        BinaryOp::Sub => "-",
        BinaryOp::Mul => "*",
        BinaryOp::Div => "/",
        BinaryOp::Rem => "%",
        BinaryOp::Eq => "==",
        BinaryOp::Ne => "!=",
        BinaryOp::Lt => "<",
        BinaryOp::Gt => ">",
        BinaryOp::Le => "<=",
        BinaryOp::Ge => ">=",
        BinaryOp::And => "&&",
        BinaryOp::Or => "||",
    }
}

fn error(span: &Span, message: impl Into<String>) -> DoniError {
    DoniError::new(ErrorKind::Runtime, message).with_location(SourceLocation {
        line: span.line,
        column: span.column,
        file: None,
        source_line: None,
    })
}

fn type_error(span: &Span, message: String) -> DoniError {
    error(span, message).with_code(ErrorCode::E003)
}

/// Truth value of a condition: a bool, or a number compared against zero.
pub fn truthy(value: &Value, span: &Span) -> Result<bool, DoniError> {
    match value {
        Value::Bool(b) => Ok(*b),
        Value::Int(i) => Ok(*i != 0),
        Value::Float(f) => Ok(*f != 0.0),
        other => Err(type_error(
            span,
            format!("expected Bool, got {}", other.type_name()),
        )),
    }
}

/// Result of `&&` or `||` when the left side alone decides it.
pub fn short_circuit(op: BinaryOp, left: &Value, span: &Span) -> Result<Option<Value>, DoniError> {
    let decided = match op {
        BinaryOp::And => !truthy(left, span)?,
        BinaryOp::Or => truthy(left, span)?,
        _ => false,
    };
    Ok(decided.then(|| Value::Bool(op == BinaryOp::Or)))
}

/// Apply a binary operator. `span` points at the operator.
pub fn binary(op: BinaryOp, left: &Value, right: &Value, span: &Span) -> Result<Value, DoniError> {
    match op {
        BinaryOp::And => Ok(Value::Bool(truthy(left, span)? && truthy(right, span)?)),
        BinaryOp::Or => Ok(Value::Bool(truthy(left, span)? || truthy(right, span)?)),
        BinaryOp::Eq | BinaryOp::Ne | BinaryOp::Lt | BinaryOp::Gt | BinaryOp::Le | BinaryOp::Ge => {
            let ordering = compare(op, left, right, span)?;
            Ok(Value::Bool(holds(op, ordering)))
        }
        BinaryOp::Add | BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Div | BinaryOp::Rem => {
            arithmetic(op, left, right, span)
        }
    }
}

/// Apply a prefix operator. `span` points at the operator.
pub fn unary(op: UnaryOp, operand: &Value, span: &Span) -> Result<Value, DoniError> {
    match (op, operand) {
        (UnaryOp::Not, value) => Ok(Value::Bool(!truthy(value, span)?)),
        (UnaryOp::Neg, Value::Int(i)) => i
            .checked_neg()
            .map(Value::Int)
            .ok_or_else(|| error(span, "integer overflow in '-'")),
        (UnaryOp::Neg, Value::Float(f)) => Ok(Value::Float(-f)),
        (UnaryOp::Neg, other) => Err(type_error(
            span,
            format!("cannot apply '-' to {}", other.type_name()),
        )),
    }
}

/// Read `object[index]`. `span` points at `[`.
pub fn index(object: &Value, index: &Value, span: &Span) -> Result<Value, DoniError> {
    let items = items_of(object, span)?;
    let slot = slot(index, items.len(), span)?;
    Ok(items.get(slot).cloned().unwrap_or(Value::Void))
}

/// Write `object[index] = value`. `span` points at `[`.
pub fn set_index(
    object: &mut Value,
    index: &Value,
    value: Value,
    span: &Span,
) -> Result<(), DoniError> {
    let Value::Set { items, .. } = object else {
        return Err(type_error(
            span,
            format!("cannot index {}", object.type_name()),
        ));
    };
    let slot = slot(index, items.len(), span)?;
    items.get_mut(slot).map_or(Ok(()), |item| {
        *item = value;
        Ok(())
    })
}

fn items_of<'a>(object: &'a Value, span: &Span) -> Result<&'a [Value], DoniError> {
    match object {
        Value::Set { items, .. } => Ok(items),
        other => Err(type_error(
            span,
            format!("cannot index {}", other.type_name()),
        )),
    }
}

/// Turn an index value into a position, checking it is whole and in bounds.
fn slot(index: &Value, len: usize, span: &Span) -> Result<usize, DoniError> {
    let position = match index {
        Value::Int(i) => usize::try_from(*i).ok(),
        Value::Float(f) if f.fract() == 0.0 && *f >= 0.0 && *f < len as f64 => Some(*f as usize),
        Value::Float(f) if f.fract() != 0.0 || !f.is_finite() => {
            return Err(type_error(
                span,
                format!("index must be a whole number, got {f}"),
            ));
        }
        Value::Float(_) => None,
        other => {
            return Err(type_error(
                span,
                format!("index must be Int, got {}", other.type_name()),
            ));
        }
    };
    position
        .filter(|&p| p < len)
        .ok_or_else(|| error(span, format!("index {index} out of bounds (length {len})")))
}

fn compare(
    op: BinaryOp,
    left: &Value,
    right: &Value,
    span: &Span,
) -> Result<Option<Ordering>, DoniError> {
    let ordering = match (left, right) {
        (Value::Int(a), Value::Int(b)) => Some(a.cmp(b)),
        (Value::String(a), Value::String(b)) => Some(a.cmp(b)),
        (Value::Bool(a), Value::Bool(b)) if matches!(op, BinaryOp::Eq | BinaryOp::Ne) => {
            Some(a.cmp(b))
        }
        _ => match (Num::of(left), Num::of(right)) {
            (Some(a), Some(b)) => a.to_f64().partial_cmp(&b.to_f64()),
            _ => return Err(mismatch(op, left, right, span)),
        },
    };
    Ok(ordering)
}

fn holds(op: BinaryOp, ordering: Option<Ordering>) -> bool {
    use Ordering::{Equal, Greater, Less};

    match op {
        BinaryOp::Ne => ordering != Some(Equal),
        BinaryOp::Lt => ordering == Some(Less),
        BinaryOp::Gt => ordering == Some(Greater),
        BinaryOp::Le => matches!(ordering, Some(Less | Equal)),
        BinaryOp::Ge => matches!(ordering, Some(Greater | Equal)),
        _ => ordering == Some(Equal),
    }
}

fn arithmetic(op: BinaryOp, left: &Value, right: &Value, span: &Span) -> Result<Value, DoniError> {
    if let (BinaryOp::Add, Value::String(a), Value::String(b)) = (op, left, right) {
        return Ok(Value::String(format!("{a}{b}")));
    }
    match (Num::of(left), Num::of(right)) {
        (Some(Num::Int(a)), Some(Num::Int(b))) => int_arithmetic(op, a, b, span),
        (Some(a), Some(b)) => float_arithmetic(op, a.to_f64(), b.to_f64(), span),
        _ => Err(mismatch(op, left, right, span)),
    }
}

fn int_arithmetic(op: BinaryOp, a: i64, b: i64, span: &Span) -> Result<Value, DoniError> {
    if b == 0 && matches!(op, BinaryOp::Div | BinaryOp::Rem) {
        return Err(divide_by_zero(op, span));
    }
    let result = match op {
        BinaryOp::Add => a.checked_add(b),
        BinaryOp::Sub => a.checked_sub(b),
        BinaryOp::Mul => a.checked_mul(b),
        BinaryOp::Div => a.checked_div(b),
        _ => a.checked_rem(b),
    };
    result
        .map(Value::Int)
        .ok_or_else(|| error(span, format!("integer overflow in '{}'", symbol(op))))
}

fn float_arithmetic(op: BinaryOp, a: f64, b: f64, span: &Span) -> Result<Value, DoniError> {
    if b == 0.0 && matches!(op, BinaryOp::Div | BinaryOp::Rem) {
        return Err(divide_by_zero(op, span));
    }
    let result = match op {
        BinaryOp::Add => a + b,
        BinaryOp::Sub => a - b,
        BinaryOp::Mul => a * b,
        BinaryOp::Div => a / b,
        _ => a % b,
    };
    Ok(Value::Float(result))
}

fn divide_by_zero(op: BinaryOp, span: &Span) -> DoniError {
    let what = if op == BinaryOp::Div {
        "division"
    } else {
        "modulo"
    };
    error(span, format!("{what} by zero"))
}

fn mismatch(op: BinaryOp, left: &Value, right: &Value, span: &Span) -> DoniError {
    type_error(
        span,
        format!(
            "cannot apply '{}' to {} and {}",
            symbol(op),
            left.type_name(),
            right.type_name()
        ),
    )
}

#[cfg(test)]
#[cfg_attr(coverage_nightly, coverage(off))]
#[allow(clippy::unwrap_used, clippy::needless_pass_by_value)]
mod tests {
    use super::*;

    fn span() -> Span {
        Span {
            start: 0,
            end: 1,
            line: 3,
            column: 7,
        }
    }

    fn bin(op: BinaryOp, a: Value, b: Value) -> Result<Value, DoniError> {
        binary(op, &a, &b, &span())
    }

    fn show(result: Result<Value, DoniError>) -> String {
        match result {
            Ok(v) => format!("{}:{v}", v.type_name()),
            Err(e) => format!("error:{}", e.message),
        }
    }

    #[test]
    fn int_arithmetic_stays_int() {
        assert_eq!(
            show(bin(BinaryOp::Add, Value::Int(2), Value::Int(3))),
            "Int:5"
        );
        assert_eq!(
            show(bin(BinaryOp::Sub, Value::Int(2), Value::Int(3))),
            "Int:-1"
        );
        assert_eq!(
            show(bin(BinaryOp::Mul, Value::Int(4), Value::Int(3))),
            "Int:12"
        );
        assert_eq!(
            show(bin(BinaryOp::Div, Value::Int(7), Value::Int(2))),
            "Int:3"
        );
        assert_eq!(
            show(bin(BinaryOp::Rem, Value::Int(7), Value::Int(2))),
            "Int:1"
        );
    }

    #[test]
    fn int_and_float_mix_to_float() {
        assert_eq!(
            show(bin(BinaryOp::Add, Value::Int(1), Value::Float(0.5))),
            "Float:1.5"
        );
        assert_eq!(
            show(bin(BinaryOp::Sub, Value::Float(1.5), Value::Int(1))),
            "Float:0.5"
        );
        assert_eq!(
            show(bin(BinaryOp::Mul, Value::Float(0.5), Value::Int(4))),
            "Float:2"
        );
        assert_eq!(
            show(bin(BinaryOp::Div, Value::Int(1), Value::Float(4.0))),
            "Float:0.25"
        );
        assert_eq!(
            show(bin(BinaryOp::Rem, Value::Float(7.5), Value::Int(2))),
            "Float:1.5"
        );
    }

    #[test]
    fn division_and_modulo_by_zero() {
        assert_eq!(
            show(bin(BinaryOp::Div, Value::Int(1), Value::Int(0))),
            "error:division by zero"
        );
        assert_eq!(
            show(bin(BinaryOp::Rem, Value::Int(1), Value::Int(0))),
            "error:modulo by zero"
        );
        assert_eq!(
            show(bin(BinaryOp::Div, Value::Float(1.0), Value::Float(0.0))),
            "error:division by zero"
        );
        assert_eq!(
            show(bin(BinaryOp::Rem, Value::Int(1), Value::Float(0.0))),
            "error:modulo by zero"
        );
        let err = bin(BinaryOp::Div, Value::Int(1), Value::Int(0)).unwrap_err();
        let loc = err.location.unwrap();
        assert_eq!((loc.line, loc.column), (3, 7));
    }

    #[test]
    fn int_overflow_is_an_error() {
        assert_eq!(
            show(bin(BinaryOp::Add, Value::Int(i64::MAX), Value::Int(1))),
            "error:integer overflow in '+'"
        );
        assert!(bin(BinaryOp::Sub, Value::Int(i64::MIN), Value::Int(1)).is_err());
        assert!(bin(BinaryOp::Mul, Value::Int(i64::MAX), Value::Int(2)).is_err());
        assert!(bin(BinaryOp::Div, Value::Int(i64::MIN), Value::Int(-1)).is_err());
        assert!(bin(BinaryOp::Rem, Value::Int(i64::MIN), Value::Int(-1)).is_err());
        assert!(unary(UnaryOp::Neg, &Value::Int(i64::MIN), &span()).is_err());
    }

    #[test]
    fn string_concat_and_type_errors() {
        let s = |x: &str| Value::String(x.to_string());
        assert_eq!(show(bin(BinaryOp::Add, s("a"), s("b"))), "String:ab");
        let err = bin(BinaryOp::Mul, s("a"), Value::Int(2)).unwrap_err();
        assert_eq!(err.message, "cannot apply '*' to String and Int");
        assert_eq!(err.code, Some(ErrorCode::E003));
        assert!(bin(BinaryOp::Sub, s("a"), s("b")).is_err());
        assert!(bin(BinaryOp::Lt, s("a"), Value::Int(1)).is_err());
        assert!(bin(BinaryOp::Lt, Value::Bool(true), Value::Bool(false)).is_err());
    }

    #[test]
    fn comparisons() {
        let cases = [
            (BinaryOp::Eq, 1, 1, true),
            (BinaryOp::Ne, 1, 1, false),
            (BinaryOp::Lt, 1, 2, true),
            (BinaryOp::Gt, 1, 2, false),
            (BinaryOp::Le, 2, 2, true),
            (BinaryOp::Ge, 1, 2, false),
        ];
        for (op, a, b, want) in cases {
            assert_eq!(
                show(bin(op, Value::Int(a), Value::Int(b))),
                format!("Bool:{want}")
            );
        }
        assert_eq!(
            show(bin(BinaryOp::Eq, Value::Int(2), Value::Float(2.0))),
            "Bool:true"
        );
        assert_eq!(
            show(bin(
                BinaryOp::Eq,
                Value::Float(f64::NAN),
                Value::Float(f64::NAN)
            )),
            "Bool:false"
        );
        assert_eq!(
            show(bin(BinaryOp::Ne, Value::Float(f64::NAN), Value::Float(1.0))),
            "Bool:true"
        );
        let s = |x: &str| Value::String(x.to_string());
        assert_eq!(show(bin(BinaryOp::Lt, s("abc"), s("abd"))), "Bool:true");
        assert_eq!(show(bin(BinaryOp::Eq, s("x"), s("x"))), "Bool:true");
        assert_eq!(
            show(bin(BinaryOp::Ne, Value::Bool(true), Value::Bool(false))),
            "Bool:true"
        );
    }

    #[test]
    fn logic_and_truthiness() {
        assert_eq!(
            show(bin(BinaryOp::And, Value::Bool(true), Value::Int(0))),
            "Bool:false"
        );
        assert_eq!(
            show(bin(BinaryOp::Or, Value::Float(0.0), Value::Int(3))),
            "Bool:true"
        );
        assert!(
            bin(
                BinaryOp::And,
                Value::String(String::new()),
                Value::Bool(true)
            )
            .is_err()
        );
        assert_eq!(
            show(unary(UnaryOp::Not, &Value::Bool(true), &span())),
            "Bool:false"
        );
        let decided = short_circuit(BinaryOp::And, &Value::Bool(false), &span()).unwrap();
        assert!(matches!(decided, Some(Value::Bool(false))));
        let decided = short_circuit(BinaryOp::Or, &Value::Bool(true), &span()).unwrap();
        assert!(matches!(decided, Some(Value::Bool(true))));
        assert!(
            short_circuit(BinaryOp::Or, &Value::Bool(false), &span())
                .unwrap()
                .is_none()
        );
        assert!(
            short_circuit(BinaryOp::Add, &Value::Int(1), &span())
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn every_operator_has_a_symbol() {
        let ops = [
            BinaryOp::Add,
            BinaryOp::Sub,
            BinaryOp::Mul,
            BinaryOp::Div,
            BinaryOp::Rem,
            BinaryOp::Eq,
            BinaryOp::Ne,
            BinaryOp::Lt,
            BinaryOp::Gt,
            BinaryOp::Le,
            BinaryOp::Ge,
            BinaryOp::And,
            BinaryOp::Or,
        ];
        let symbols: Vec<_> = ops.into_iter().map(symbol).collect();
        assert_eq!(
            symbols,
            [
                "+", "-", "*", "/", "%", "==", "!=", "<", ">", "<=", ">=", "&&", "||"
            ]
        );
    }

    #[test]
    fn negation() {
        assert_eq!(show(unary(UnaryOp::Neg, &Value::Int(3), &span())), "Int:-3");
        assert_eq!(
            show(unary(UnaryOp::Neg, &Value::Float(0.3), &span())),
            "Float:-0.3"
        );
        assert_eq!(
            show(unary(UnaryOp::Neg, &Value::Void, &span())),
            "error:cannot apply '-' to Void"
        );
    }

    fn list() -> Value {
        Value::Set {
            name: "xs".to_string(),
            items: vec![Value::Int(10), Value::Int(20), Value::Int(30)],
        }
    }

    #[test]
    fn indexing() {
        let at = |i: Value| show(index(&list(), &i, &span()));
        assert_eq!(at(Value::Int(1)), "Int:20");
        assert_eq!(at(Value::Float(2.0)), "Int:30");
        assert_eq!(
            at(Value::Float(2.5)),
            "error:index must be a whole number, got 2.5"
        );
        assert_eq!(
            at(Value::Float(f64::INFINITY)),
            "error:index must be a whole number, got inf"
        );
        assert_eq!(
            at(Value::Float(3.0)),
            "error:index 3 out of bounds (length 3)"
        );
        assert_eq!(
            at(Value::Float(-1.0)),
            "error:index -1 out of bounds (length 3)"
        );
        assert_eq!(
            at(Value::Int(-1)),
            "error:index -1 out of bounds (length 3)"
        );
        assert_eq!(at(Value::Int(3)), "error:index 3 out of bounds (length 3)");
        assert_eq!(at(Value::Bool(true)), "error:index must be Int, got Bool");
        assert_eq!(
            show(index(&Value::Int(1), &Value::Int(0), &span())),
            "error:cannot index Int"
        );
    }

    #[test]
    fn index_assignment() {
        let mut xs = list();
        set_index(&mut xs, &Value::Int(0), Value::Int(5), &span()).unwrap();
        assert_eq!(show(index(&xs, &Value::Int(0), &span())), "Int:5");
        assert!(set_index(&mut xs, &Value::Int(9), Value::Int(5), &span()).is_err());
        let mut n = Value::Int(1);
        assert!(set_index(&mut n, &Value::Int(0), Value::Int(5), &span()).is_err());
    }

    // --- Whole programs through the interpreter ---

    use crate::interpreter::{Interpreter, VecSink};
    use crate::lexer::Lexer;
    use crate::parser::ast::{AssignExpr, Block, BlockKind, Expr, IndexExpr, Program, Statement};
    use crate::parser::parse::Parser;

    fn run(body: &str) -> Result<Vec<String>, DoniError> {
        let source = format!("meta {{\n{body}\n}}");
        let tokens = Lexer::new(&source).tokenize()?;
        let program = Parser::new(tokens).parse()?;
        let mut interp = Interpreter::new(VecSink::default());
        interp.run(&program)?;
        Ok(interp.output().lines.clone())
    }

    fn print(expr: &str) -> String {
        run(&format!("println << {expr};")).unwrap().concat()
    }

    #[test]
    fn evaluates_expressions() {
        assert_eq!(print("1 + 2 * 3"), "7\n");
        assert_eq!(print("(1 + 2) * 3"), "9\n");
        assert_eq!(print("10 - 4 - 3"), "3\n");
        assert_eq!(print("7 / 2 + 7 % 2"), "4\n");
        assert_eq!(print("1 + 0.5"), "1.5\n");
        assert_eq!(print("-2 * -3"), "6\n");
        assert_eq!(print("3 > 2 && !(1 == 2) || 0"), "true\n");
        assert_eq!(print("\"abc\" < \"abd\""), "true\n");
        assert_eq!(print("\"dj\" + \"set\""), "djset\n");
        assert_eq!(print("{1, 2, 3}[1] + {0.5, -0.25}[1]"), "1.75\n");
    }

    #[test]
    fn logic_short_circuits() {
        assert_eq!(print("0 && missing"), "false\n");
        assert_eq!(print("1 || missing"), "true\n");
        assert!(run("println << 1 && missing;").is_err());
    }

    #[test]
    fn assignment_and_compound_assignment() {
        let out = run("vector<int> xs = {1, 2, 3};\n\
             println << (xs[0] = 5);\n\
             xs[1] += 10;\n\
             xs[2.0]++;\n\
             println << xs[0] << \" \" << xs[1] << \" \" << xs[2];")
        .unwrap();
        assert_eq!(out, ["5\n", "5 12 4\n"]);
    }

    #[test]
    fn increment_returns_old_value() {
        let out = run("vector<int> i = {0};\n\
             println << i[0]++;\n\
             println << i[0];\n\
             println << i[0]--;\n\
             println << i[0];")
        .unwrap();
        assert_eq!(out, ["0\n", "1\n", "1\n", "0\n"]);
    }

    #[test]
    fn variable_assignment() {
        let out = run("int xs = 1;\n\
             xs = 2;\n\
             xs *= 3;\n\
             xs /= 2;\n\
             xs -= 1;\n\
             println << xs;\n\
             println << xs++;\n\
             println << xs;")
        .unwrap();
        assert_eq!(out, ["2\n", "2\n", "3\n"]);
    }

    #[test]
    fn runtime_errors_point_at_the_operator() {
        let err = run("println << \"a\" * 2;").unwrap_err();
        assert_eq!(err.message, "cannot apply '*' to String and Int");
        let loc = err.location.unwrap();
        assert_eq!((loc.line, loc.column), (2, 16));

        let err = run("println << 1 / 0;").unwrap_err();
        assert_eq!(err.message, "division by zero");
        assert_eq!(err.location.unwrap().column, 14);

        let err = run("println << 1 % 0;").unwrap_err();
        assert_eq!(err.message, "modulo by zero");

        assert!(run("println << 9223372036854775807 + 1;").is_err());
        assert!(run("println << -\"a\";").is_err());
        assert!(run("println << {1}[5];").is_err());
        assert!(run("println << {1}[0.5];").is_err());
    }

    #[test]
    fn assigning_undefined_or_bad_targets_fails() {
        let err = run("y = 1;").unwrap_err();
        assert_eq!(err.message, "undefined variable 'y'");
        assert_eq!(err.location.unwrap().line, 2);
        assert!(run("y[0] = 1;").is_err());
        assert!(run("y++;").is_err());
        assert!(run("vector<int> xs = {1};\nxs[\"a\"] = 1;").is_err());
        assert!(run("vector<int> xs = {1};\nxs += \"a\";").is_err());
        assert!(run("vector<int> xs = {1};\nxs = 1 / 0;").is_err());
        assert!(run("vector<int> xs = {\"a\"};\nxs[0]++;").is_err());
        assert!(run("println << {1, 1 / 0};").is_err());
        assert!(run("println << {1}[1 / 0];").is_err());
        assert!(run("println << (1 / 0)[0];").is_err());
        assert!(run("println << -(1 / 0);").is_err());
        assert!(run("println << (1 / 0) + 1;").is_err());
        assert!(run("println << 1 + 1 / 0;").is_err());
        assert!(run("println << \"a\" && 1;").is_err());
        assert!(run("vector<int> xs = {1};\nxs[1 / 0] = 1;").is_err());
    }

    fn run_program(target: Expr) -> Result<Value, DoniError> {
        let program = Program {
            uses: Vec::new(),
            constructor: None,
            meta: Some(Block {
                kind: BlockKind::Meta,
                statements: vec![Statement::ExprStmt(Expr::Assign(AssignExpr {
                    target: Box::new(target),
                    op: None,
                    value: Box::new(Expr::IntLiteral(1, span())),
                    span: span(),
                }))],
                span: span(),
            }),
            realtime: None,
            span: span(),
            top_level: Vec::new(),
        };
        Interpreter::new(VecSink::default()).run(&program)
    }

    #[test]
    fn interpreter_rejects_targets_the_parser_never_builds() {
        let err = run_program(Expr::IntLiteral(1, span())).unwrap_err();
        assert_eq!(err.message, "cannot assign to this expression");
        let nested = Expr::Index(IndexExpr {
            object: Box::new(Expr::IntLiteral(1, span())),
            index: Box::new(Expr::IntLiteral(0, span())),
            span: span(),
        });
        assert!(run_program(nested).is_err());
    }

    proptest::proptest! {
        #[test]
        fn add_then_subtract_gives_back_int(a in i64::from(i32::MIN)..=i64::from(i32::MAX), b in i64::from(i32::MIN)..=i64::from(i32::MAX)) {
            let sum = bin(BinaryOp::Add, Value::Int(a), Value::Int(b)).unwrap();
            let back = bin(BinaryOp::Sub, sum, Value::Int(b)).unwrap();
            proptest::prop_assert!(matches!(back, Value::Int(x) if x == a));
        }
    }
}
