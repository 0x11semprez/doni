//! Evaluation of control flow: `if` / `el` / `e`, `switch`, `while`, the
//! C-style `for`, plus `.index()` and `.size()`. A child module of `eval`,
//! so it shares the interpreter internals.

use super::{CommandSink, Interpreter, runtime_error};
use crate::error::DoniError;
use crate::interpreter::value::Value;
use crate::lexer::Span;
use crate::parser::ast::{CForLoop, Expr, IfStmt, MethodCall, Statement, SwitchStmt, WhileLoop};

/// Hidden variable holding the position of a range-based `for` element.
/// A `.` can never appear in a Doni name, so it cannot clash.
pub(super) fn index_key(name: &str) -> String {
    format!("{name}.index")
}

/// A condition holds when it is a non-zero number.
fn truthy(value: &Value, span: &Span) -> Result<bool, DoniError> {
    match value {
        Value::Bool(b) => Ok(*b),
        Value::Int(i) => Ok(*i != 0),
        Value::Float(f) => Ok(*f != 0.0),
        other => Err(runtime_error(
            span,
            format!(
                "condition must be a bool or a number, got {}",
                other.type_name()
            ),
        )),
    }
}

/// Whether a `case` value matches the `switch` subject.
#[allow(clippy::float_cmp)]
fn switch_matches(subject: &Value, case: &Value) -> bool {
    match (subject, case) {
        (Value::Int(a), Value::Int(b)) => a == b,
        (Value::String(a), Value::String(b)) => a == b,
        _ => match (subject.as_float(), case.as_float()) {
            (Some(a), Some(b)) => a == b,
            _ => false,
        },
    }
}

impl<S: CommandSink> Interpreter<S> {
    /// Run `body` in its own scope.
    pub(super) fn run_body(&mut self, body: &[Statement]) -> Result<(), DoniError> {
        self.env.push_scope();
        let result = self.run_statements(body);
        self.env.pop_scope()?;
        result
    }

    fn run_statements(&mut self, body: &[Statement]) -> Result<(), DoniError> {
        for stmt in body {
            self.eval_statement(stmt)?;
            if self.is_returning() {
                break;
            }
        }
        Ok(())
    }

    fn condition(&mut self, expr: &Expr, span: &Span) -> Result<bool, DoniError> {
        let value = self.eval_expr(expr)?;
        truthy(&value, span)
    }

    pub(super) fn eval_if(&mut self, stmt: &IfStmt) -> Result<Value, DoniError> {
        for branch in &stmt.branches {
            if self.condition(&branch.condition, &stmt.span)? {
                self.run_body(&branch.body)?;
                return Ok(Value::Void);
            }
        }
        if let Some(body) = &stmt.else_body {
            self.run_body(body)?;
        }
        Ok(Value::Void)
    }

    pub(super) fn eval_switch(&mut self, stmt: &SwitchStmt) -> Result<Value, DoniError> {
        let subject = self.eval_expr(&stmt.subject)?;
        for arm in &stmt.arms {
            for case in &arm.values {
                let value = self.eval_expr(case)?;
                if switch_matches(&subject, &value) {
                    self.run_body(&arm.body)?;
                    return Ok(Value::Void);
                }
            }
        }
        if let Some(arm) = stmt.arms.iter().find(|arm| arm.is_default) {
            self.run_body(&arm.body)?;
        }
        Ok(Value::Void)
    }

    pub(super) fn eval_while(&mut self, stmt: &WhileLoop) -> Result<Value, DoniError> {
        while self.condition(&stmt.condition, &stmt.span)? {
            self.run_body(&stmt.body)?;
            if self.is_returning() {
                break;
            }
        }
        Ok(Value::Void)
    }

    /// The loop variable lives in a scope around the whole loop, so it is
    /// gone once the loop ends.
    pub(super) fn eval_c_for(&mut self, stmt: &CForLoop) -> Result<Value, DoniError> {
        self.env.push_scope();
        let result = self.run_c_for(stmt);
        self.env.pop_scope()?;
        result.map(|()| Value::Void)
    }

    fn run_c_for(&mut self, stmt: &CForLoop) -> Result<(), DoniError> {
        if let Some(init) = &stmt.init {
            self.eval_statement(init)?;
        }
        loop {
            if let Some(condition) = &stmt.condition
                && !self.condition(condition, &stmt.span)?
            {
                return Ok(());
            }
            self.run_body(&stmt.body)?;
            if self.is_returning() {
                return Ok(());
            }
            if let Some(step) = &stmt.step {
                self.eval_expr(step)?;
            }
        }
    }

    /// `x.index()`: position of `x` in the range-based `for` that binds it.
    pub(super) fn method_index(&self, call: &MethodCall) -> Result<Value, DoniError> {
        if let Expr::Identifier(name, _) = call.object.as_ref()
            && let Ok(index) = self.env.get(&index_key(name))
        {
            return Ok(index.clone());
        }
        Err(runtime_error(
            &call.span,
            "index() only works on the variable of a range-based for",
        ))
    }

    /// `v.size()`: number of elements of a vector.
    pub(super) fn method_size(object: &Value, call: &MethodCall) -> Result<Value, DoniError> {
        match object {
            Value::Set { items, .. } => {
                Ok(Value::Int(i64::try_from(items.len()).unwrap_or(i64::MAX)))
            }
            other => Err(runtime_error(
                &call.span,
                format!("size() needs a vector, got {}", other.type_name()),
            )),
        }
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
    use super::*;
    use crate::interpreter::VecSink;
    use crate::lexer::Lexer;
    use crate::parser::parse::Parser;

    fn span() -> Span {
        Span {
            start: 0,
            end: 0,
            line: 3,
            column: 5,
        }
    }

    /// Run `body` inside `meta`. Returns the output lines and the error, if any.
    fn run(body: &str) -> (Vec<String>, Option<DoniError>) {
        let source = format!("constructor {{\n{body}\n}}");
        let tokens = Lexer::new(&source).tokenize().unwrap();
        let program = Parser::new(tokens).parse().unwrap();
        let mut interp = Interpreter::new(VecSink::default());
        let err = interp.run(&program).err();
        assert_eq!(interp.env.depth(), 1, "scopes leaked");
        (interp.output().lines.clone(), err)
    }

    fn out(body: &str) -> Vec<String> {
        let (lines, err) = run(body);
        assert!(err.is_none(), "{err:?}");
        lines
    }

    fn fail(body: &str) -> (Vec<String>, String) {
        let (lines, err) = run(body);
        (lines, err.expect("expected an error").to_string())
    }

    #[test]
    fn truthy_numbers() {
        assert!(truthy(&Value::Bool(true), &span()).unwrap());
        assert!(!truthy(&Value::Bool(false), &span()).unwrap());
        assert!(truthy(&Value::Int(3), &span()).unwrap());
        assert!(!truthy(&Value::Int(0), &span()).unwrap());
        assert!(truthy(&Value::Float(0.5), &span()).unwrap());
        assert!(!truthy(&Value::Float(0.0), &span()).unwrap());
        let err = truthy(&Value::String("x".into()), &span()).unwrap_err();
        assert!(err.to_string().contains("got String"));
        assert_eq!(err.location.unwrap().line, 3);
    }

    #[test]
    fn switch_matching_rules() {
        assert!(switch_matches(&Value::Int(4), &Value::Int(4)));
        assert!(!switch_matches(&Value::Int(4), &Value::Int(8)));
        assert!(switch_matches(&Value::Float(4.0), &Value::Int(4)));
        assert!(!switch_matches(&Value::Float(4.5), &Value::Int(4)));
        assert!(switch_matches(
            &Value::String("a".into()),
            &Value::String("a".into())
        ));
        assert!(!switch_matches(&Value::String("4".into()), &Value::Int(4)));
        assert!(!switch_matches(&Value::Void, &Value::Void));
    }

    #[test]
    fn index_key_cannot_be_a_name() {
        assert_eq!(index_key("x"), "x.index");
    }

    #[test]
    fn if_branches() {
        assert_eq!(out("if (1) { println << \"a\"; }"), ["a\n"]);
        assert_eq!(out("if (0) { println << \"a\"; }"), Vec::<String>::new());
        assert_eq!(
            out("if (0.0) { println << \"a\"; } e { println << \"b\"; }"),
            ["b\n"]
        );
        let chain = |a: &str, b: &str| {
            out(&format!(
                "if ({a}) {{ println << \"if\"; }} el ({b}) {{ println << \"el\"; }} e {{ println << \"e\"; }}"
            ))
        };
        assert_eq!(chain("1", "1"), ["if\n"]);
        assert_eq!(chain("0", "2.5"), ["el\n"]);
        assert_eq!(chain("0", "0"), ["e\n"]);
    }

    /// Run `body` in `meta` after loading a 3-sample WAV as `s`.
    fn out_with_sound(body: &str) -> Vec<String> {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("three.wav");
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: 8000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut writer = hound::WavWriter::create(&path, spec).unwrap();
        for v in [0_i16, 16384, 0] {
            writer.write_sample(v).unwrap();
        }
        writer.finalize().unwrap();
        out(&format!(
            "sound s = load(\"{}\");\nvector<double> xs = s.arraySamples();\n{body}",
            path.display().to_string().replace('\\', "/")
        ))
    }

    #[test]
    fn conditions_on_variables_and_builtins() {
        let body = "if (s.numSamples()) { println << \"has samples\"; }
            if (xs.size()) { println << xs.size(); }
            for (const auto& x : xs) { if (x) { println << \"loud\"; } e { println << \"quiet\"; } }";
        assert_eq!(
            out_with_sound(body),
            ["has samples\n", "3\n", "quiet\n", "loud\n", "quiet\n"]
        );
    }

    #[test]
    fn index_in_nested_loops() {
        let body = "for (const auto& a : xs) {
                for (const auto& b : xs) { println << a.index() << b.index(); }
            }";
        let lines = out_with_sound(body);
        assert_eq!(lines.len(), 9);
        assert_eq!(lines[0], "00\n");
        assert_eq!(lines[5], "12\n");
        assert_eq!(lines[8], "22\n");
    }

    #[test]
    fn index_of_shadowed_binding_is_innermost() {
        let body = "for (const auto& x : xs) { switch (x.index()) { case 1:
                for (const auto& x : xs) { println << x.index(); } } }";
        assert_eq!(out_with_sound(body), ["0\n", "1\n", "2\n"]);
    }

    #[test]
    fn nested_if() {
        let body = "if (1) { if (0) { println << \"x\"; } e { println << \"inner\"; } }";
        assert_eq!(out(body), ["inner\n"]);
    }

    #[test]
    fn if_bad_condition_errors() {
        let (_, msg) = fail("if (\"yes\") { }");
        assert!(msg.contains("condition must be a bool or a number"));
        let (_, msg) = fail("if (nope) { }");
        assert!(msg.contains("undefined variable"));
    }

    #[test]
    fn bodies_have_their_own_scope() {
        let (_, msg) = fail("if (1) { vector<int> v = 1; } println << v;");
        assert!(msg.contains("undefined variable 'v'"));
        let (_, msg) = fail("switch (1) { case 1: vector<int> v = 1; } println << v;");
        assert!(msg.contains("undefined variable 'v'"));
    }

    #[test]
    fn switch_cases() {
        let sw = |subject: &str| {
            out(&format!(
                "switch ({subject}) {{
                    case 4:
                    case 8:
                        println << \"short\";
                    case 16:
                        println << \"long\";
                    case \"x\":
                        println << \"string\";
                    default:
                        println << \"free\";
                }}"
            ))
        };
        assert_eq!(sw("8"), ["short\n"]);
        assert_eq!(sw("4"), ["short\n"]);
        assert_eq!(sw("16"), ["long\n"]);
        assert_eq!(sw("\"x\""), ["string\n"]);
        assert_eq!(sw("3"), ["free\n"]);
        assert_eq!(sw("16.0"), ["long\n"]);
    }

    #[test]
    fn switch_without_default_and_no_match() {
        assert_eq!(
            out("switch (1) { case 2: println << \"x\"; }"),
            Vec::<String>::new()
        );
    }

    #[test]
    fn switch_default_first_only_runs_without_match() {
        let body = "switch (2) { default: println << \"d\"; case 2: println << \"two\"; }";
        assert_eq!(out(body), ["two\n"]);
    }

    #[test]
    fn switch_errors() {
        let (_, msg) = fail("switch (nope) { }");
        assert!(msg.contains("undefined variable"));
        let (_, msg) = fail("switch (1) { case nope: }");
        assert!(msg.contains("undefined variable"));
        let (_, msg) = fail("switch (1) { case 1: nope; }");
        assert!(msg.contains("undefined variable"));
        let (_, msg) = fail("switch (1) { default: nope; }");
        assert!(msg.contains("undefined variable"));
    }

    #[test]
    fn while_zero_iterations() {
        assert_eq!(out("while (0) { println << \"x\"; }"), Vec::<String>::new());
        assert_eq!(
            out("while (1 > 2) { println << \"x\"; }"),
            Vec::<String>::new()
        );
    }

    #[test]
    fn while_many_iterations_with_body_changing_condition() {
        assert_eq!(
            out("int n = 3; while (n > 0) { println << n; n--; }"),
            ["3\n", "2\n", "1\n"]
        );
    }

    #[test]
    fn while_body_error_stops_loop_and_pops_scope() {
        let (lines, msg) = fail("while (1) { println << \"once\"; nope; }");
        assert_eq!(lines, ["once\n"]);
        assert!(msg.contains("undefined variable"));
    }

    #[test]
    fn c_for_zero_iterations_and_variable_gone() {
        assert_eq!(
            out("for (int i = 0; i < 0;) { println << i; }"),
            Vec::<String>::new()
        );
        let (_, msg) = fail("for (int i = 0; i < 3;) { } println << i;");
        assert!(msg.contains("undefined variable 'i'"));
    }

    #[test]
    fn c_for_without_step_counts_up() {
        assert_eq!(
            out("for (int i = 0; i < 3;) { println << i; }"),
            ["0\n", "1\n", "2\n"]
        );
        assert_eq!(
            out("for (double x = 0.5; x < 2;) { println << x; }"),
            ["0.5\n", "1.5\n"]
        );
    }

    #[test]
    fn c_for_with_step_and_empty_body() {
        assert_eq!(
            out("for (int i = 0; i < 6; i += 2) { println << i; }"),
            ["0\n", "2\n", "4\n"]
        );
        assert_eq!(
            out("int n = 0; for (int i = 0; i < 4; i++) { } println << n;"),
            ["0\n"]
        );
        assert_eq!(
            out("int n = 0; for (; n < 2; n++) { println << n; }"),
            ["0\n", "1\n"]
        );
    }

    #[test]
    fn c_for_variable_is_typed() {
        let (_, msg) = fail("for (int i = \"a\"; i < 3;) { }");
        assert!(msg.contains("int"), "{msg}");
        // `int` is 32 bits: the implicit step overflows past its maximum.
        let (lines, msg) = fail("for (int i = 2147483646; 1;) { println << i; }");
        assert_eq!(lines, ["2147483646\n", "2147483647\n"]);
        assert!(msg.contains("overflow"), "{msg}");
    }

    #[test]
    fn c_for_without_init_or_condition() {
        let (lines, msg) = fail("for (;;) { println << \"x\"; nope; }");
        assert_eq!(lines, ["x\n"]);
        assert!(msg.contains("nope"));
    }

    #[test]
    fn c_for_errors_in_header() {
        let (_, msg) = fail("for (int i = nope; 1;) { }");
        assert!(msg.contains("nope"));
        let (_, msg) = fail("for (nope; 1;) { }");
        assert!(msg.contains("nope"));
        let (_, msg) = fail("for (int i = 0; \"s\";) { }");
        assert!(msg.contains("condition must be"));
        let (lines, msg) = fail("for (int i = 0; 1; nope) { println << i; }");
        assert_eq!(lines, ["0\n"]);
        assert!(msg.contains("undefined variable 'nope'"));
    }

    #[test]
    fn c_for_statement_init_has_no_implicit_step() {
        let (lines, msg) = fail("for (vector<int> v = 7; 1;) { println << v; v.size(); }");
        assert_eq!(lines, ["7\n"]);
        assert!(msg.contains("size() needs a vector"));
    }

    #[test]
    fn c_for_without_step_or_counter_relies_on_body() {
        assert_eq!(
            out("int n = 0; for (; n < 2;) { println << n; n++; }"),
            ["0\n", "1\n"]
        );
    }

    #[test]
    fn indexing_undefined_vector_points_at_name() {
        let (_, msg) = fail("println << nope[0];");
        assert!(msg.contains("undefined variable 'nope'"));
    }

    #[test]
    fn nested_c_for() {
        let body = "for (int i = 0; i < 2;) { for (int j = 0; j < 2;) { println << i << j; } }";
        assert_eq!(out(body), ["00\n", "01\n", "10\n", "11\n"]);
    }

    #[test]
    fn size_on_non_vector_errors() {
        let (_, msg) = fail("for (int i = 1; 1;) { println << i.size(); }");
        assert!(msg.contains("size() needs a vector, got Int"));
    }

    #[test]
    fn index_on_non_identifier_errors() {
        let mut interp = Interpreter::new(VecSink::default());
        let call = MethodCall {
            object: Box::new(Expr::IntLiteral(1, span())),
            method: "index".into(),
            args: vec![],
            span: span(),
        };
        let msg = interp.method_index(&call).unwrap_err().to_string();
        assert!(msg.contains("index() only works"));
        let size = Interpreter::<VecSink>::method_size(
            &Value::Set {
                name: "v".into(),
                items: vec![Value::Int(1), Value::Int(2)],
            },
            &call,
        )
        .unwrap();
        assert!(matches!(size, Value::Int(2)));
        interp.reset();
    }
}
