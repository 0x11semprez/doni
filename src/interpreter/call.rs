//! Top-level code and user functions: hoisting, calls, `return`,
//! `nodiscard` and `noexcept`.

use super::{CommandSink, Interpreter, runtime_error};
use crate::error::DoniError;
use crate::interpreter::types;
use crate::interpreter::value::Value;
use crate::lexer::Span;
use crate::parser::ast::{DeclType, Expr, FunctionCall, FunctionDecl, Param, SigType, Statement};
use std::collections::HashMap;
use std::sync::Arc;

/// Deepest chain of nested calls before the interpreter gives up. Keeps
/// runaway recursion from overflowing the native stack.
const MAX_CALL_DEPTH: usize = 64;

/// Functions declared in the program, by name, and the state of the
/// calls in progress.
#[derive(Debug, Default)]
pub(super) struct Functions {
    table: HashMap<String, Arc<FunctionDecl>>,
    depth: usize,
    /// Set by `return` until the enclosing function or block picks it up.
    returning: Option<(Value, Span)>,
}

/// How a function body finished.
enum Exit {
    /// Ran off the end of the body.
    End,
    /// Hit `return;` or `return expr;`.
    Return(Value, Span),
}

/// What a parameter is bound to for one call.
enum Binding {
    /// A copy of the argument, with its declared type.
    Value(Value, Option<DeclType>),
    /// A reference to the caller's variable with this name.
    Alias(String),
}

impl<S: CommandSink> Interpreter<S> {
    /// Run the statements written outside any block, in source order.
    ///
    /// Every function is known before the first statement runs, so a call
    /// can come before the declaration. When a name is declared again, the
    /// later declaration takes over from the point where it appears.
    pub(super) fn eval_top_level(&mut self, statements: &[Statement]) -> Result<Value, DoniError> {
        for stmt in statements {
            if let Statement::Function(decl) = stmt {
                self.functions
                    .table
                    .entry(decl.name.clone())
                    .or_insert_with(|| Arc::new(decl.clone()));
            }
        }
        self.run_until_return(statements)
    }

    /// Run statements in the current scope until one of them returns.
    /// Gives the returned value, or the value of the last statement.
    pub(super) fn run_until_return(
        &mut self,
        statements: &[Statement],
    ) -> Result<Value, DoniError> {
        let mut last = Value::Void;
        for stmt in statements {
            last = self.eval_statement(stmt)?;
            if let Some((value, _)) = self.functions.returning.take() {
                return Ok(value);
            }
        }
        Ok(last)
    }

    /// `return;` or `return expr;`: leave the enclosing function or block.
    /// Loops and branches stop as soon as `is_returning` is true.
    pub(super) fn eval_return(
        &mut self,
        value: Option<&Expr>,
        span: &Span,
    ) -> Result<Value, DoniError> {
        let value = match value {
            Some(expr) => self.eval_expr(expr)?,
            None => Value::Void,
        };
        self.functions.returning = Some((value.clone(), span.clone()));
        Ok(value)
    }

    /// Whether a `return` is on its way out of the enclosing function.
    pub(super) const fn is_returning(&self) -> bool {
        self.functions.returning.is_some()
    }

    /// Register a function under its name, replacing an older one.
    pub(super) fn declare_function(&mut self, decl: &FunctionDecl) -> Value {
        self.functions
            .table
            .insert(decl.name.clone(), Arc::new(decl.clone()));
        Value::Void
    }

    /// Evaluate an expression used as a statement. Calling a `nodiscard`
    /// function here throws its result away, which is an error.
    pub(super) fn eval_expr_stmt(&mut self, expr: &Expr) -> Result<Value, DoniError> {
        if let Expr::FunctionCall(call) = expr
            && self
                .functions
                .table
                .get(&call.name)
                .is_some_and(|f| f.nodiscard)
        {
            return Err(runtime_error(
                &call.span,
                format!(
                    "the result of nodiscard function '{}' is ignored; store or use it",
                    call.name
                ),
            ));
        }
        self.eval_expr(expr)
    }

    /// Call a function declared in the program.
    pub(super) fn call_user_function(&mut self, call: &FunctionCall) -> Result<Value, DoniError> {
        let Some(decl) = self.functions.table.get(&call.name).cloned() else {
            return Err(runtime_error(
                &call.span,
                format!("unknown function '{}'", call.name),
            ));
        };

        if call.args.len() != decl.params.len() {
            return Err(runtime_error(
                &call.span,
                format!(
                    "function '{}' expects {} argument(s), got {}",
                    decl.name,
                    decl.params.len(),
                    call.args.len()
                ),
            ));
        }

        let mut bindings = Vec::with_capacity(call.args.len());
        for (param, arg) in decl.params.iter().zip(&call.args) {
            bindings.push(self.bind_argument(&decl, param, arg, &call.span)?);
        }

        if self.functions.depth >= MAX_CALL_DEPTH {
            return Err(runtime_error(
                &call.span,
                format!(
                    "too many nested calls (more than {MAX_CALL_DEPTH}) in '{}'",
                    decl.name
                ),
            ));
        }

        self.env.enter_call();
        // References first: they look up the caller's variables by name.
        for (param, binding) in decl.params.iter().zip(&bindings) {
            if let Binding::Alias(target) = binding {
                self.env
                    .define_alias(param.name.clone(), target, param.type_ref.is_const);
            }
        }
        for (param, binding) in decl.params.iter().zip(bindings) {
            if let Binding::Value(value, ty) = binding {
                self.env
                    .define_typed(param.name.clone(), value, ty, param.type_ref.is_const);
            }
        }
        self.env.seal_call();

        self.functions.depth += 1;
        let exit = self.run_function(&decl.body);
        self.functions.depth -= 1;
        self.functions.returning = None;
        self.env.exit_call();

        let result = exit.and_then(|exit| check_return(&decl, exit));
        match result {
            Err(err) if decl.noexcept => Err(runtime_error(
                &call.span,
                format!(
                    "noexcept function '{}' broke its promise: {}",
                    decl.name, err.message
                ),
            )),
            other => other,
        }
    }

    /// Evaluate one argument and check it against its parameter.
    fn bind_argument(
        &mut self,
        decl: &FunctionDecl,
        param: &Param,
        arg: &Expr,
        span: &Span,
    ) -> Result<Binding, DoniError> {
        let kind = &param.type_ref.kind;
        if param.type_ref.is_ref {
            if let Expr::Identifier(target, _) = arg {
                let value = self.eval_expr(arg)?;
                let fits = match kind {
                    SigType::Decl(ty) => types::matches(ty, &value),
                    other => convert(other, value.clone()).is_ok(),
                };
                if !fits {
                    return Err(runtime_error(
                        span,
                        format!(
                            "cannot bind {}& '{}' of '{}' to {} '{target}'",
                            label(kind),
                            param.name,
                            decl.name,
                            value.type_name()
                        ),
                    ));
                }
                let writable = self.env.binding(target).is_none_or(|(_, w)| w);
                if !writable && !param.type_ref.is_const {
                    return Err(runtime_error(
                        span,
                        format!(
                            "'{target}' is const: parameter '{}' of '{}' must be const",
                            param.name, decl.name
                        ),
                    ));
                }
                return Ok(Binding::Alias(target.clone()));
            }
            if !param.type_ref.is_const {
                return Err(runtime_error(
                    span,
                    format!(
                        "reference parameter '{}' of '{}' needs a variable",
                        param.name, decl.name
                    ),
                ));
            }
        }
        let value = self.eval_expr(arg)?;
        let value = convert(kind, value).map_err(|m| {
            runtime_error(
                span,
                format!("argument '{}' of '{}': {m}", param.name, decl.name),
            )
        })?;
        let ty = match kind {
            SigType::Decl(DeclType::Auto) => types::deduce(&value),
            SigType::Decl(ty) => Some(ty.clone()),
            _ => None,
        };
        Ok(Binding::Value(value, ty))
    }

    fn run_function(&mut self, body: &[Statement]) -> Result<Exit, DoniError> {
        for stmt in body {
            self.eval_statement(stmt)?;
            if let Some((value, span)) = self.functions.returning.take() {
                return Ok(Exit::Return(value, span));
            }
        }
        Ok(Exit::End)
    }
}

/// Check how the body finished against the declared return type.
fn check_return(decl: &FunctionDecl, exit: Exit) -> Result<Value, DoniError> {
    let kind = &decl.return_type.kind;
    let is_void = *kind == SigType::Void;
    match exit {
        Exit::End | Exit::Return(Value::Void, _) if is_void => Ok(Value::Void),
        Exit::Return(value, span) if is_void => Err(runtime_error(
            &span,
            format!(
                "void function '{}' cannot return a value (got {})",
                decl.name,
                value.type_name()
            ),
        )),
        Exit::End | Exit::Return(Value::Void, _) => Err(runtime_error(
            &decl.span,
            format!(
                "function '{}' must return a value of type {}",
                decl.name,
                label(kind)
            ),
        )),
        Exit::Return(value, span) => convert(kind, value).map_err(|m| {
            runtime_error(
                &span,
                format!("function '{}' must return {}: {m}", decl.name, label(kind)),
            )
        }),
    }
}

/// Convert a value to a signature type, or explain why it does not fit.
fn convert(kind: &SigType, value: Value) -> Result<Value, String> {
    let fits = match kind {
        SigType::Decl(ty) => return types::convert(ty, value),
        SigType::Void => matches!(value, Value::Void),
        SigType::Sound => matches!(value, Value::Sound { .. }),
        SigType::Skit => matches!(value, Value::Sound { .. } | Value::Skit { .. }),
    };
    if fits {
        Ok(value)
    } else {
        Err(format!(
            "cannot store {} in {}",
            value.type_name(),
            label(kind)
        ))
    }
}

/// Name of a signature type as written in Doni source.
fn label(kind: &SigType) -> String {
    match kind {
        SigType::Void => "void".to_string(),
        SigType::Sound => "sound".to_string(),
        SigType::Skit => "skit".to_string(),
        SigType::Decl(ty) => types::label(ty),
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
    use crate::interpreter::eval::{Output, VecSink};
    use crate::lexer::Lexer;
    use crate::parser::parse::Parser;

    fn run(source: &str) -> Result<(Value, Output), DoniError> {
        let tokens = Lexer::new(source).tokenize().expect("lexer should succeed");
        let program = Parser::new(tokens).parse().expect("parser should succeed");
        let mut interp = Interpreter::new(VecSink::default());
        let value = interp.run(&program)?;
        Ok((value, interp.output().clone()))
    }

    fn lines(source: &str) -> Vec<String> {
        run(source).unwrap().1.lines
    }

    fn error(source: &str) -> DoniError {
        run(source).unwrap_err()
    }

    #[test]
    fn top_level_runs_before_constructor_in_order() {
        let out =
            lines("constructor { println << \"ctor\"; }\nprintln << \"one\";\nprintln << \"two\";");
        assert_eq!(out, ["one\n", "two\n", "ctor\n"]);
    }

    #[test]
    fn call_before_declaration() {
        let out = lines("greet(\"dj\");\nvoid greet(string who) { println << \"hi \" << who; }");
        assert_eq!(out, ["hi dj\n"]);
    }

    #[test]
    fn call_from_a_block() {
        let out = lines("int pick(int a, int b) { return b; }\nmeta { println << pick(1, 2); }");
        assert_eq!(out, ["2\n"]);
    }

    #[test]
    fn recursion_and_depth_limit() {
        let err = error("void down(int n) { down(n); }\ndown(1);");
        assert!(err.message.contains("too many nested calls"));
        assert!(err.location.is_some());
    }

    #[test]
    fn depth_limit_fits_a_one_megabyte_stack() {
        // Windows gives the main thread 1 MiB; the limit must trip first.
        let handle = std::thread::Builder::new()
            .stack_size(1024 * 1024)
            .spawn(|| error("void down(int n) { down(n); }\ndown(1);").message)
            .unwrap();
        assert!(handle.join().unwrap().contains("too many nested calls"));
    }

    #[test]
    fn recursion_returns_through_frames() {
        let out = lines(
            "int inner(int n) { return n; }\nint outer(int n) { return inner(n); }\nprintln << outer(7);",
        );
        assert_eq!(out, ["7\n"]);
    }

    #[test]
    fn wrong_argument_count() {
        let err = error("void f(int a) { }\nf();");
        assert!(err.message.contains("expects 1 argument(s), got 0"));
    }

    #[test]
    fn wrong_argument_type() {
        let err = error("void f(int a) { }\nf(\"x\");");
        assert!(
            err.message
                .contains("argument 'a' of 'f': cannot store String in int")
        );
    }

    #[test]
    fn argument_error_propagates() {
        let err = error("void f(int a) { }\nf(missing);");
        assert!(err.message.contains("undefined variable"));
    }

    #[test]
    fn locals_do_not_leak() {
        let err = error("void f(int a) { vector<int> local = a; }\nf(1);\nprintln << local;");
        assert!(err.message.contains("undefined variable 'local'"));
        let err = error("void f(int a) { }\nf(1);\nprintln << a;");
        assert!(err.message.contains("undefined variable 'a'"));
    }

    #[test]
    fn function_sees_globals_not_caller_locals() {
        let out = lines("void show() { println << g; }\nvector<int> g = 5;\nshow();");
        assert_eq!(out, ["5\n"]);
        let err = error("void g() { println << a; }\nvoid f(int a) { g(); }\nf(1);");
        assert!(err.message.contains("undefined variable 'a'"));
    }

    #[test]
    fn nodiscard_used_and_ignored() {
        let out = lines("nodiscard int one() { return 1; }\nprintln << one();");
        assert_eq!(out, ["1\n"]);
        let err = error("nodiscard int one() { return 1; }\none();");
        assert!(err.message.contains("nodiscard function 'one' is ignored"));
    }

    #[test]
    fn ignoring_plain_function_result_is_fine() {
        let out = lines("int one() { return 1; }\none();\nprintln << \"ok\";");
        assert_eq!(out, ["ok\n"]);
    }

    #[test]
    fn noexcept_reports_broken_promise() {
        let err = error("void f() noexcept { missing(); }\nf();");
        assert!(
            err.message
                .contains("noexcept function 'f' broke its promise")
        );
        assert!(err.message.contains("unknown function 'missing'"));
        let out = lines("void f() noexcept { println << \"fine\"; }\nf();");
        assert_eq!(out, ["fine\n"]);
    }

    #[test]
    fn plain_function_error_is_not_wrapped() {
        let err = error("void f() { missing(); }\nf();");
        assert!(!err.message.contains("promise"));
    }

    #[test]
    fn void_function_returning_value() {
        let err = error("void f() { return 1; }\nf();");
        assert!(
            err.message
                .contains("void function 'f' cannot return a value")
        );
        let out = lines("void f() { return; println << \"no\"; }\nf();\nprintln << \"yes\";");
        assert_eq!(out, ["yes\n"]);
    }

    #[test]
    fn typed_function_without_return() {
        let err = error("int f() { }\nf();");
        assert!(
            err.message
                .contains("function 'f' must return a value of type int")
        );
        let err = error("int f() { return; }\nf();");
        assert!(err.message.contains("must return a value"));
    }

    #[test]
    fn return_type_mismatch() {
        let err = error("int f() { return \"x\"; }\nf();");
        assert!(
            err.message
                .contains("function 'f' must return int: cannot store String in int")
        );
        let out = lines("auto f() { return \"x\"; }\nprintln << f();");
        assert_eq!(out, ["x\n"]);
    }

    #[test]
    fn return_value_error_propagates() {
        let err = error("int f() { return missing; }\nf();");
        assert!(err.message.contains("undefined variable"));
    }

    #[test]
    fn top_level_shadowing() {
        let out = lines(
            "void f() { println << \"first\"; }\nf();\nvoid f() { println << \"second\"; }\nf();",
        );
        assert_eq!(out, ["first\n", "second\n"]);
        let out = lines("vector<int> x = 1;\nvector<int> x = 2;\nprintln << x;");
        assert_eq!(out, ["2\n"]);
    }

    #[test]
    fn top_level_return_stops() {
        let (value, out) = run("println << 1;\nreturn 5;\nprintln << 2;").unwrap();
        assert_eq!(out.lines, ["1\n"]);
        assert!(matches!(value, Value::Int(5)));
        let (_, out) = run("return;\nprintln << 2;").unwrap();
        assert_eq!(out.lines, Vec::<String>::new());
    }

    #[test]
    fn block_return_value_stops_block() {
        let (value, out) = run("constructor { return 3; println << 1; }").unwrap();
        assert_eq!(out.lines, Vec::<String>::new());
        assert!(matches!(value, Value::Int(3)));
    }

    #[test]
    fn reset_forgets_functions() {
        let tokens = Lexer::new("void f() { }").tokenize().unwrap();
        let program = Parser::new(tokens).parse().unwrap();
        let mut interp = Interpreter::new(VecSink::default());
        interp.run(&program).unwrap();
        interp.reset();
        let tokens = Lexer::new("f();").tokenize().unwrap();
        let program = Parser::new(tokens).parse().unwrap();
        assert!(interp.run(&program).is_err());
    }

    #[test]
    fn typed_params_convert_arguments() {
        let out = lines("double half(double x) { return x / 2; }\nprintln << half(3);");
        assert_eq!(out, ["1.5\n"]);
        let out = lines("auto echo(auto x) { return x; }\nprintln << echo(\"hi\");");
        assert_eq!(out, ["hi\n"]);
        let err = error("void f(int a) { }\nf(3000000000);");
        assert!(err.message.contains("overflows int"));
        let err = error("int f(const int a) { a = 2; return a; }\nprintln << f(1);");
        assert!(err.message.contains("const"));
        let out = lines("void g() { }\nvoid f(void v) { println << v; }\nf(g());");
        assert_eq!(out, ["void\n"]);
        let out = lines("float f(int a) { return a; }\nprintln << f(2);");
        assert_eq!(out, ["2\n"]);
    }

    #[test]
    fn reference_params_write_through() {
        let out = lines(
            "void bump(int& n) { n = n + 1; }\nint x = 1;\nbump(x);\nbump(x);\nprintln << x;",
        );
        assert_eq!(out, ["3\n"]);
        let out = lines(
            "int read(const auto& v) { return v.size(); }\nvector<int> xs = {1, 2, 3};\nprintln << read(xs);",
        );
        assert_eq!(out, ["3\n"]);
        let out = lines("int twice(const int& n) { return n * 2; }\nprintln << twice(4);");
        assert_eq!(out, ["8\n"]);
    }

    #[test]
    fn reference_param_errors() {
        let err = error("void f(int& n) { }\nf(1);");
        assert!(
            err.message
                .contains("reference parameter 'n' of 'f' needs a variable")
        );
        let err = error("void f(int& n) { }\nstring s = \"x\";\nf(s);");
        assert!(
            err.message
                .contains("cannot bind int& 'n' of 'f' to String 's'")
        );
        let err = error("void f(int& n) { }\nconst int c = 1;\nf(c);");
        assert!(err.message.contains("'c' is const"));
        let err = error("void f(const int& n) { n = 2; }\nint x = 1;\nf(x);");
        assert!(err.message.contains("const"));
        let err = error("void f(sound& s) { }\nint x = 1;\nf(x);");
        assert!(err.message.contains("cannot bind sound&"));
        let err = error("void f(int& n) { }\nf(missing);");
        assert!(err.message.contains("undefined variable"));
    }

    #[test]
    fn return_leaves_loops_and_branches() {
        let out = lines(
            "int first(int limit) {\n\
             \x20   for (int i = 0; i < 10; i++) { if (i == limit) { return i; } }\n\
             \x20   return -1;\n\
             }\n\
             println << first(3);\n\
             println << first(20);",
        );
        assert_eq!(out, ["3\n", "-1\n"]);
        let out = lines(
            "int count() { int n = 0; while (1) { n++; if (n > 4) { return n; } } return 0; }\n\
             println << count();",
        );
        assert_eq!(out, ["5\n"]);
        let out = lines(
            "string name(int k) { switch (k) { case 1: return \"one\"; default: return \"many\"; } }\n\
             println << name(1) << name(2);",
        );
        assert_eq!(out, ["onemany\n"]);
        let out = lines(
            "int pick(vector<int> xs) { for (const auto& x : xs) { if (x > 1) { return x; } } return 0; }\n\
             println << pick({1, 2, 3});",
        );
        assert_eq!(out, ["2\n"]);
    }

    #[test]
    fn return_in_block_branch_stops_block() {
        let out = lines(
            "constructor { if (1) { return; } println << \"no\"; }\nmeta { println << \"meta\"; }",
        );
        assert_eq!(out, ["meta\n"]);
    }

    #[test]
    fn recursion_with_a_base_case() {
        let out = lines(
            "int fact(int n) { if (n <= 1) { return 1; } return n * fact(n - 1); }\nprintln << fact(5);",
        );
        assert_eq!(out, ["120\n"]);
    }

    #[test]
    fn convert_signature_kinds() {
        assert!(convert(&SigType::Void, Value::Void).is_ok());
        assert!(convert(&SigType::Void, Value::Int(1)).is_err());
        assert!(convert(&SigType::Sound, Value::Int(1)).is_err());
        assert!(convert(&SigType::Skit, Value::Skit { name: "k".into() }).is_ok());
        let err = convert(&SigType::Skit, Value::Int(1)).unwrap_err();
        assert_eq!(err, "cannot store Int in skit");
        assert!(matches!(
            convert(&SigType::Decl(DeclType::Double), Value::Int(2)),
            Ok(Value::Float(_))
        ));
        assert_eq!(label(&SigType::Sound), "sound");
        assert_eq!(label(&SigType::Decl(DeclType::Int)), "int");
    }
}
