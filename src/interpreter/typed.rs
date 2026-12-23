//! Typed declarations, references, checked writes and container methods.

use super::{CommandSink, Interpreter, runtime_error};
use crate::error::{DoniError, ErrorCode};
use crate::interpreter::types;
use crate::interpreter::value::Value;
use crate::lexer::Span;
use crate::parser::ast::{DeclType, Expr, MethodCall, TypedDecl};

impl<S: CommandSink> Interpreter<S> {
    pub(super) fn eval_typed_decl(&mut self, decl: &TypedDecl) -> Result<Value, DoniError> {
        if decl.is_ref {
            return self.eval_ref_decl(decl);
        }
        let value = match &decl.initializer {
            Some(expr) => self.eval_expr(expr)?,
            None => types::default_value(&decl.ty),
        };
        let ty = match decl.ty {
            DeclType::Auto => types::deduce(&value),
            _ => Some(decl.ty.clone()),
        };
        let value = match &ty {
            Some(ty) => types::convert(ty, value).map_err(|m| type_error(decl, m))?,
            None => value,
        };
        self.env
            .define_typed(decl.name.clone(), value, ty, decl.is_const);
        Ok(Value::Void)
    }

    fn eval_ref_decl(&mut self, decl: &TypedDecl) -> Result<Value, DoniError> {
        let Some(init @ Expr::Identifier(target, _)) = &decl.initializer else {
            return Err(type_error(
                decl,
                format!("reference '{}' must refer to a variable", decl.name),
            ));
        };
        if *target == decl.name {
            return Err(type_error(
                decl,
                format!("reference '{target}' cannot refer to itself"),
            ));
        }
        let value = self.eval_expr(init)?;
        let (target_ty, writable) = self.env.binding(target).unwrap_or((None, true));
        if !writable && !decl.is_const {
            return Err(type_error(
                decl,
                format!("'{target}' is const: use 'const auto& {}'", decl.name),
            ));
        }
        let fits = match (&decl.ty, &target_ty) {
            (DeclType::Auto, _) => true,
            (ty, Some(target_ty)) => ty == target_ty,
            (ty, None) => types::matches(ty, &value),
        };
        if !fits {
            let found =
                target_ty.map_or_else(|| value.type_name().to_string(), |t| types::label(&t));
            return Err(type_error(
                decl,
                format!(
                    "cannot bind {}& '{}' to {found} '{target}'",
                    types::label(&decl.ty),
                    decl.name
                ),
            ));
        }
        self.env
            .define_alias(decl.name.clone(), target, decl.is_const);
        Ok(Value::Void)
    }

    /// Check that `name` can be written and convert `value` to its declared
    /// type, or to its element type when `element` is set. `const` refuses.
    pub(super) fn checked_store(
        &self,
        name: &str,
        name_span: &Span,
        span: &Span,
        value: Value,
        element: bool,
    ) -> Result<Value, DoniError> {
        let ty = match self.env.binding(name) {
            None => {
                return Err(runtime_error(
                    name_span,
                    format!("undefined variable '{name}'"),
                ));
            }
            Some((_, false)) => {
                return Err(
                    runtime_error(span, format!("cannot assign to '{name}': it is const"))
                        .with_code(ErrorCode::E003),
                );
            }
            Some((ty, true)) => ty,
        };
        let ty = if element {
            ty.as_ref().and_then(types::element)
        } else {
            ty.as_ref()
        };
        match ty {
            Some(ty) => types::convert(ty, value)
                .map_err(|m| runtime_error(span, m).with_code(ErrorCode::E003)),
            None => Ok(value),
        }
    }

    /// `push`, `size` and `capacity` on a container variable.
    /// Returns `None` when the call is not one of them.
    pub(super) fn container_method(
        &mut self,
        call: &MethodCall,
    ) -> Option<Result<Value, DoniError>> {
        let Expr::Identifier(name, _) = call.object.as_ref() else {
            return None;
        };
        let (len, capacity) = match self.env.get(name) {
            Ok(Value::Set { items, .. }) => (items.len(), items.len()),
            Ok(Value::RingBuffer { items, capacity }) => (items.len(), *capacity),
            Ok(Value::Buffer { items, capacity }) => (items.len(), *capacity),
            _ => return None,
        };
        match call.method.as_str() {
            "push" => Some(self.container_push(name, call)),
            "size" => Some(Ok(Value::Int(i64::try_from(len).unwrap_or(i64::MAX)))),
            "capacity" => Some(Ok(Value::Int(i64::try_from(capacity).unwrap_or(i64::MAX)))),
            _ => None,
        }
    }

    fn container_push(&mut self, name: &str, call: &MethodCall) -> Result<Value, DoniError> {
        let [arg] = call.args.as_slice() else {
            return Err(runtime_error(
                &call.span,
                format!("push() takes 1 argument, got {}", call.args.len()),
            ));
        };
        let item = self.eval_expr(arg)?;
        let item = self.checked_store(name, &call.span, &call.span, item, true)?;
        let container = self.env.get_mut(name)?;
        types::push(container, item).map_err(|m| runtime_error(&call.span, m))?;
        Ok(Value::Void)
    }
}

fn type_error(decl: &TypedDecl, message: String) -> DoniError {
    runtime_error(&decl.span, message).with_code(ErrorCode::E003)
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
    use crate::interpreter::{Interpreter, VecSink};
    use crate::lexer::Lexer;
    use crate::parser::parse::Parser;

    /// Run `body` in a constructor block and return the printed lines.
    fn run(body: &str) -> Result<Vec<String>, DoniError> {
        let src = format!("constructor {{\n{body}\n}}");
        let tokens = Lexer::new(&src).tokenize().unwrap();
        let program = Parser::new(tokens).parse().unwrap();
        let mut interp = Interpreter::new(VecSink::default());
        interp.run(&program)?;
        Ok(interp.output().lines.clone())
    }

    fn out(body: &str) -> Vec<String> {
        run(body).unwrap()
    }

    fn err(body: &str) -> DoniError {
        run(body).unwrap_err()
    }

    #[test]
    fn default_values_per_type() {
        let lines = out(concat!(
            "int a; float b; double c; llint d; llfloat e2; string f; string_view g;\n",
            "vector<int> h; ring_buffer<float> i; buffer<double> j;\n",
            "println << a << \",\" << b << \",\" << c << \",\" << d << \",\" << e2",
            " << \",\" << f << g << \",\" << h.size() << \",\" << i << \",\" << j.capacity()"
        ));
        assert_eq!(lines, vec!["0,0,0,0,0,,0,[],1024\n"]);
    }

    #[test]
    fn float_is_f32_double_is_f64() {
        let lines = out(concat!(
            "float f = 0.1; double d = 0.1; llfloat l = 0.1;\n",
            "println << f\nprintln << d\nprintln << l"
        ));
        assert_eq!(lines, vec!["0.10000000149011612\n", "0.1\n", "0.1\n"]);
    }

    #[test]
    fn int_goes_into_double_as_float() {
        let lines = out("double d = 3; float f = 2;\nd = 4\nprintln << d << \" \" << f");
        assert_eq!(lines, vec!["4 2\n"]);
    }

    #[test]
    fn rejected_initializers_point_at_declaration() {
        let e = err("\nint x = \"hello\";");
        assert!(e.message.contains("cannot store String in int"));
        let loc = e.location.unwrap();
        assert_eq!((loc.line, loc.column), (3, 1));
        assert!(
            err("string s = 1;")
                .message
                .contains("cannot store Int in string")
        );
        assert!(
            err("int i = 1.5;")
                .message
                .contains("cannot store Float in int")
        );
        assert!(
            err("vector<int> w;\nw = 4")
                .message
                .contains("cannot store Int")
        );
    }

    #[test]
    fn int_overflow_is_an_error() {
        out("int a = 2147483647; llint b = 9223372036854775807;");
        let e = err("int a = 2147483648;");
        assert!(e.message.contains("overflows int"));
        assert!(
            err("int a = 0;\na = 2147483648")
                .message
                .contains("overflows int")
        );
    }

    #[test]
    fn auto_deduces_from_initializer() {
        let lines = out(concat!(
            "auto x = 42; auto g = 0.1; auto s = \"hi\"; auto big = 9223372036854775807;\n",
            "println << x << \" \" << g << \" \" << s << \" \" << big\n",
            "x = 7\nprintln << x"
        ));
        assert_eq!(
            lines,
            vec!["42 0.10000000149011612 hi 9223372036854775807\n", "7\n"]
        );
        assert!(
            err("auto x = 1;\nx = \"no\"")
                .message
                .contains("cannot store String in int")
        );
        // Values without a primitive type keep no declared type.
        out("vector<double> xs = 4;\nvector<int> v;\nauto w = v;\nw = \"free\"");
    }

    #[test]
    fn const_cannot_be_assigned_again() {
        let e = err("const float pi = 3.14;\n  pi = 3");
        assert!(e.message.contains("cannot assign to 'pi': it is const"));
        let loc = e.location.unwrap();
        assert_eq!((loc.line, loc.column), (3, 6));
        let lines = out("const float pi = 0.5;\nprintln << pi");
        assert_eq!(lines, vec!["0.5\n"]);
    }

    #[test]
    fn reference_shares_the_value() {
        let lines = out(concat!(
            "float volume = 0.75;\nfloat& volRef = volume;\n",
            "volRef = 0.5\nprintln << volume\nvolume = 0.25\nprintln << volRef"
        ));
        assert_eq!(lines, vec!["0.5\n", "0.25\n"]);
        let lines = out("int a = 1;\nauto& r = a;\nint& rr = r;\nrr = 9\nprintln << a");
        assert_eq!(lines, vec!["9\n"]);
    }

    #[test]
    fn const_reference_is_read_only() {
        let lines =
            out("string_view label = \"reverb\";\nconst auto& ref = label;\nprintln << ref");
        assert_eq!(lines, vec!["reverb\n"]);
        let e = err("string label = \"a\";\nconst auto& ref = label;\nref = \"b\"");
        assert!(e.message.contains("it is const"));
        assert!(
            err("const int c = 1;\nint& r = c;")
                .message
                .contains("'c' is const")
        );
        out("const int c = 1;\nconst int& r = c;");
    }

    #[test]
    fn reference_type_is_checked() {
        let e = err("float v = 1.0;\ndouble& r = v;");
        assert!(e.message.contains("cannot bind double& 'r' to float 'v'"));
        let e = err("vector<double> xs = 4;\nstring& r = xs;");
        assert!(e.message.contains("cannot bind string& 'r' to Int 'xs'"));
        out("vector<double> xs = 4;\nint& r = xs;");
        assert!(
            err("int& r = 5;")
                .message
                .contains("must refer to a variable")
        );
        assert!(
            err("int r = 1;\nint& r = r;")
                .message
                .contains("cannot refer to itself")
        );
        assert!(err("int& r = nope;").message.contains("undefined variable"));
    }

    #[test]
    fn ring_buffer_overwrites_oldest() {
        let lines = out(concat!(
            "ring_buffer<int, 3> rb;\nrb.push(1)\nrb.push(2)\nrb.push(3)\nrb.push(4)\n",
            "println << rb << \" \" << rb.size() << \" \" << rb.capacity()"
        ));
        assert_eq!(lines, vec!["[2, 3, 4] 3 3\n"]);
    }

    #[test]
    fn buffer_write_past_end_is_an_error() {
        let lines =
            out("buffer<float, 2> b;\nb.push(1)\nb.push(0.5)\nprintln << b << \" \" << b.size()");
        assert_eq!(lines, vec!["[1, 0.5] 2\n"]);
        let e = err("buffer<float, 1> b;\nb.push(1)\nb.push(2)");
        assert!(e.message.contains("buffer is full (1 elements)"));
        assert!(e.location.is_some());
    }

    #[test]
    fn vector_grows_and_checks_elements() {
        let lines = out(
            "vector<int> v;\nv.push(1)\nv.push(2)\nprintln << v.size() << \" \" << v.capacity()",
        );
        assert_eq!(lines, vec!["2 2\n"]);
        assert!(
            err("vector<int> v;\nv.push(\"x\")")
                .message
                .contains("cannot store String in int")
        );
        assert!(
            err("vector<int> v;\nv.push()")
                .message
                .contains("push() takes 1 argument")
        );
        assert!(
            err("vector<int> v;\nv.push(nope)")
                .message
                .contains("undefined")
        );
        assert!(
            err("const vector<int> v = w;")
                .message
                .contains("undefined")
        );
    }

    #[test]
    fn container_methods_fall_through() {
        assert!(
            err("vector<int> v;\nv.clear()")
                .message
                .contains("unknown method 'clear'")
        );
        assert!(
            err("int i = 1;\ni.push(2)")
                .message
                .contains("unknown method 'push'")
        );
        assert!(
            err("\"s\".push(2)")
                .message
                .contains("unknown method 'push'")
        );
    }

    #[test]
    fn initializer_lists_are_checked() {
        let lines = out(concat!(
            "vector<double> xs = {1, 0.5};\nring_buffer<int, 2> rb = {1, 2, 3};\n",
            "println << xs[0] << \" \" << xs.size() << \" \" << rb"
        ));
        assert_eq!(lines, vec!["1 2 [2, 3]\n"]);
        assert!(
            err("vector<int> xs = {1, \"a\"};")
                .message
                .contains("cannot store String in int")
        );
        assert!(
            err("buffer<int, 1> b = {1, 2};")
                .message
                .contains("do not fit")
        );
    }

    #[test]
    fn operators_respect_declared_types() {
        assert!(
            err("int i = 2147483647;\ni++;")
                .message
                .contains("overflows int")
        );
        assert!(
            err("int i = 2147483647;\ni += 1;")
                .message
                .contains("overflows int")
        );
        let lines =
            out("llint l = 2147483647;\nl++;\nfloat f = 0;\nf += 0.1;\nprintln << l << \" \" << f");
        assert_eq!(lines, vec!["2147483648 0.10000000149011612\n"]);
        assert!(
            err("const int c = 1;\nc += 1;")
                .message
                .contains("it is const")
        );
        assert!(
            err("const int c = 1;\nc++;")
                .message
                .contains("it is const")
        );
    }

    #[test]
    fn element_writes_are_checked() {
        let lines = out("vector<float> xs = {0, 0};\nxs[1] = 0.1;\nprintln << xs[1]");
        assert_eq!(lines, vec!["0.10000000149011612\n"]);
        assert!(
            err("vector<int> xs = {0};\nxs[0] = \"a\";")
                .message
                .contains("cannot store String in int")
        );
        assert!(
            err("const vector<int> xs = {0};\nxs[0] = 1;")
                .message
                .contains("it is const")
        );
        assert!(
            err("nope[0] = 1;")
                .message
                .contains("undefined variable 'nope'")
        );
        let lines = out("vector<double> xs = 4;\nxs = \"untyped\";\nprintln << xs");
        assert_eq!(lines, vec!["untyped\n"]);
        assert!(
            err("const vector<int> v = {};\nv.push(1)")
                .message
                .contains("it is const")
        );
    }

    #[test]
    fn assignment_to_undefined_errors() {
        assert!(err("x = 1").message.contains("undefined variable 'x'"));
        assert!(
            err("int x = 1;\nx = nope")
                .message
                .contains("undefined variable 'nope'")
        );
    }
}
