//! Error handling: `.panic()`, `??.expect("msg")` and bare `??`.
//!
//! A failing expression gives `Err(DoniError)`. `??` marks that error as
//! propagated (`DoniError::propagated`) and passes it up the `Result` chain,
//! so a function call can later catch it and return it to its caller. At the
//! top level or in `constructor` nothing catches it, so the program stops
//! before the music starts. `.panic()` and `.expect()` handle the error of
//! their receiver right where they are called.

use crate::error::{DoniError, ErrorKind, SourceLocation};
use crate::interpreter::value::Value;
use crate::lexer::Span;
use crate::parser::ast::MethodCall;

/// Returns true if `method` handles the error of its receiver.
pub(super) fn is_handler(method: &str) -> bool {
    matches!(method, "panic" | "expect")
}

/// Mark `error` as passed on by the `??` at `span`.
pub(super) fn propagate(mut error: DoniError, span: &Span) -> DoniError {
    if !error.propagated {
        error.propagated = true;
        error = error.with_related(location(span), "error passed on by '??' here");
    }
    error
}

/// Run `.panic()` or `.expect()` on the result of its receiver.
///
/// A good value goes through unchanged. An error stops the program:
/// `.panic()` keeps the original error, `.expect(msg)` reports `msg` with
/// the original error as its cause.
pub(super) fn handle(
    receiver: Result<Value, DoniError>,
    args: &[Value],
    call: &MethodCall,
) -> Result<Value, DoniError> {
    let message = match call.method.as_str() {
        "panic" => {
            if !args.is_empty() {
                return Err(error_at(&call.span, "panic() takes no arguments"));
            }
            None
        }
        _ => match args {
            [Value::String(text)] => Some(text.as_str()),
            _ => {
                return Err(error_at(
                    &call.span,
                    "expect() requires one string argument: the message to show",
                ));
            }
        },
    };

    receiver.map_err(|cause| match message {
        None => {
            let mut error = cause.with_context("stopped by .panic()");
            error.propagated = false;
            error
        }
        Some(text) => error_at(
            &call.span,
            format!("{text}\n  caused by: {}", cause.message),
        ),
    })
}

fn location(span: &Span) -> SourceLocation {
    SourceLocation {
        line: span.line,
        column: span.column,
        file: None,
        source_line: None,
    }
}

fn error_at(span: &Span, message: impl Into<String>) -> DoniError {
    DoniError::new(ErrorKind::Runtime, message).with_location(location(span))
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
    use crate::parser::ast::Expr;

    fn span(line: usize, column: usize) -> Span {
        Span {
            start: 0,
            end: 0,
            line,
            column,
        }
    }

    fn call(method: &str) -> MethodCall {
        MethodCall {
            object: Box::new(Expr::IntLiteral(1, span(1, 1))),
            method: method.to_string(),
            args: Vec::new(),
            span: span(2, 7),
        }
    }

    fn load_error() -> DoniError {
        DoniError::new(ErrorKind::Runtime, "failed to load 'x.wav'")
            .with_location(location(&span(2, 3)))
    }

    #[test]
    fn handlers_are_panic_and_expect() {
        assert!(is_handler("panic"));
        assert!(is_handler("expect"));
        assert!(!is_handler("play"));
    }

    #[test]
    fn propagate_marks_once() {
        let error = propagate(load_error(), &span(2, 9));
        assert!(error.propagated);
        assert_eq!(error.related.len(), 1);
        assert_eq!(error.related[0].location.column, 9);
        let again = propagate(error, &span(5, 1));
        assert_eq!(again.related.len(), 1);
    }

    #[test]
    fn good_value_goes_through() {
        let value = handle(Ok(Value::Int(4)), &[], &call("panic")).unwrap();
        assert!(matches!(value, Value::Int(4)));
        let msg = [Value::String("m".into())];
        let value = handle(Ok(Value::Int(5)), &msg, &call("expect")).unwrap();
        assert!(matches!(value, Value::Int(5)));
    }

    #[test]
    fn panic_keeps_original_error() {
        let cause = propagate(load_error(), &span(2, 9));
        let error = handle(Err(cause), &[], &call("panic")).unwrap_err();
        assert_eq!(error.message, "failed to load 'x.wav'");
        assert_eq!(error.location.unwrap().column, 3);
        assert!(!error.propagated);
        assert_eq!(error.context, vec!["stopped by .panic()".to_string()]);
    }

    #[test]
    fn panic_with_arguments_errors() {
        let error = handle(Ok(Value::Void), &[Value::Int(1)], &call("panic")).unwrap_err();
        assert!(error.message.contains("panic() takes no arguments"));
    }

    #[test]
    fn expect_shows_message_then_cause_then_location() {
        let msg = [Value::String("the file didn't load".into())];
        let error = handle(Err(load_error()), &msg, &call("expect")).unwrap_err();
        assert!(!error.propagated);
        let text = format!("{error}");
        let message = text.find("the file didn't load").unwrap();
        let cause = text.find("caused by: failed to load 'x.wav'").unwrap();
        let place = text.find("<repl>:2:7").unwrap();
        assert!(message < cause && cause < place);
    }

    #[test]
    fn expect_needs_one_string() {
        for args in [vec![], vec![Value::Int(1)]] {
            let error = handle(Ok(Value::Void), &args, &call("expect")).unwrap_err();
            assert!(error.message.contains("expect() requires one string"));
            assert_eq!(error.location.unwrap().line, 2);
        }
    }

    // --- Through the interpreter ---

    use crate::interpreter::{Interpreter, VecSink};
    use crate::lexer::Lexer;
    use crate::parser::parse::Parser;

    fn run(source: &str) -> Result<Vec<String>, DoniError> {
        let tokens = Lexer::new(source).tokenize().unwrap();
        let program = Parser::new(tokens).parse().unwrap();
        let mut interp = Interpreter::new(VecSink::default());
        interp.run(&program)?;
        Ok(interp.output().lines.clone())
    }

    /// A valid WAV, a file in the wrong format, and a missing file.
    fn files() -> (tempfile::TempDir, String, String, String) {
        let dir = tempfile::tempdir().unwrap();
        let good = dir.path().join("good.wav");
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: 8000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut writer = hound::WavWriter::create(&good, spec).unwrap();
        for _ in 0..8 {
            writer.write_sample(0_i16).unwrap();
        }
        writer.finalize().unwrap();
        let bad = dir.path().join("bad.wav");
        std::fs::write(&bad, "not audio").unwrap();
        let missing = dir.path().join("missing.wav");
        let show = |p: &std::path::Path| p.display().to_string().replace('\\', "/");
        (dir, show(&good), show(&bad), show(&missing))
    }

    fn program(load: &str) -> String {
        format!(
            "use std::io\nconstructor {{\n    sound s = {load};\n}}\nmeta {{\n    println << s.name << endl;\n}}\n"
        )
    }

    #[test]
    fn valid_file_passes_all_three_forms() {
        let (_dir, good, _, _) = files();
        for form in [
            format!("load(\"{good}\").panic()"),
            format!("load(\"{good}\")??.expect(\"no\")"),
            format!("load(\"{good}\")??"),
        ] {
            let lines = run(&program(&form)).unwrap();
            assert_eq!(lines, vec![good.clone()]);
        }
    }

    #[test]
    fn failing_file_stops_constructor() {
        let (_dir, _, bad, missing) = files();
        for path in [bad, missing] {
            let error = run(&program(&format!("load(\"{path}\").panic()"))).unwrap_err();
            assert!(error.message.contains("failed to load"));
            assert!(error.context.contains(&"stopped by .panic()".to_string()));
            assert_eq!(error.location.unwrap().line, 3);

            let source = program(&format!(
                "load(\"{path}\")??.expect(\"the file didn't load\")"
            ));
            let error = run(&source).unwrap_err();
            assert!(
                error
                    .message
                    .starts_with("the file didn't load\n  caused by: failed to load")
            );
            assert!(!error.propagated);

            let error = run(&program(&format!("load(\"{path}\")??"))).unwrap_err();
            assert!(error.propagated);
            assert!(error.message.contains("failed to load"));
            assert_eq!(error.related[0].label, "error passed on by '??' here");
        }
    }

    #[test]
    fn expect_without_question_marks_also_handles() {
        let (_dir, _, _, missing) = files();
        let source = program(&format!("load(\"{missing}\").expect(\"gone\")"));
        assert!(run(&source).unwrap_err().message.starts_with("gone"));
    }

    #[test]
    fn bad_expect_argument_is_reported() {
        let error = run("meta { 1.expect(nosuch) }").unwrap_err();
        assert!(error.message.contains("nosuch"));
    }
}
