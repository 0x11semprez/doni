//! Static analysis for the `realtime` block.
//!
//! Code inside `realtime {}` runs on the audio thread. The checker
//! forbids anything that could block or allocate: file I/O, heap-growing
//! containers (vectors), and string operations. Only fixed-size types
//! (`int`, `float`, `buffer`, `ring_buffer`) are allowed so the audio callback
//! stays lock-free and allocation-free.

use crate::error::{DoniError, ErrorKind};
use crate::parser::ast::{
    BlockKind, CForLoop, DeclType, Expr, FunctionDecl, IfStmt, Program, Statement, SwitchStmt,
    TypedDecl, WhileLoop,
};
use std::collections::{HashMap, HashSet};

/// I/O functions that are forbidden in the realtime block.
const IO_FUNCTIONS: &[&str] = &["load", "save", "info"];

/// Walk the realtime block and return any violations found.
pub fn check_realtime(program: &Program) -> Vec<DoniError> {
    let realtime = match &program.realtime {
        Some(block) if block.kind == BlockKind::Realtime => block,
        _ => return Vec::new(),
    };

    let functions = collect_functions(program);
    let mut errors = Vec::new();
    let mut visited = HashSet::new();

    check_statements(
        &realtime.statements,
        &functions,
        &mut visited,
        &mut errors,
        &[],
    );
    errors
}

fn collect_functions(program: &Program) -> HashMap<String, &FunctionDecl> {
    let mut map = HashMap::new();
    for stmt in &program.top_level {
        if let Statement::Function(func) = stmt {
            map.insert(func.name.clone(), func);
        }
    }
    map
}

fn check_statements(
    stmts: &[Statement],
    functions: &HashMap<String, &FunctionDecl>,
    visited: &mut HashSet<String>,
    errors: &mut Vec<DoniError>,
    call_chain: &[String],
) {
    for stmt in stmts {
        check_statement(stmt, functions, visited, errors, call_chain);
    }
}

fn check_statement(
    stmt: &Statement,
    functions: &HashMap<String, &FunctionDecl>,
    visited: &mut HashSet<String>,
    errors: &mut Vec<DoniError>,
    call_chain: &[String],
) {
    match stmt {
        Statement::PrintLn(p) => {
            errors.push(make_error(
                &p.span,
                "realtime block must not use print or println (I/O)",
                call_chain,
            ));
        }
        Statement::VarDecl(decl) => {
            check_expr(&decl.initializer, functions, visited, errors, call_chain);
        }
        Statement::TypedDecl(decl) => {
            check_typed_decl(decl, functions, visited, errors, call_chain);
        }
        Statement::ExprStmt(expr) | Statement::ReturnValue(expr, _) => {
            check_expr(expr, functions, visited, errors, call_chain);
        }
        Statement::ForLoop(f) => {
            check_expr(&f.iterable, functions, visited, errors, call_chain);
            check_statements(&f.body, functions, visited, errors, call_chain);
        }
        Statement::CFor(cf) => {
            check_cfor(cf, functions, visited, errors, call_chain);
        }
        Statement::While(w) => {
            check_while(w, errors, call_chain);
        }
        Statement::If(if_stmt) => {
            check_if(if_stmt, functions, visited, errors, call_chain);
        }
        Statement::Switch(sw) => {
            check_switch(sw, functions, visited, errors, call_chain);
        }
        Statement::Return(_) | Statement::Function(_) => {}
    }
}

fn check_typed_decl(
    decl: &TypedDecl,
    functions: &HashMap<String, &FunctionDecl>,
    visited: &mut HashSet<String>,
    errors: &mut Vec<DoniError>,
    call_chain: &[String],
) {
    let heap_label = match &decl.ty {
        DeclType::String => Some("string"),
        DeclType::Vector(_) => Some("vector"),
        _ => None,
    };
    if let Some(label) = heap_label {
        errors.push(make_error(
            &decl.span,
            &format!("realtime block must not declare {label} (heap allocation)"),
            call_chain,
        ));
    }
    if let Some(init) = &decl.initializer {
        check_expr(init, functions, visited, errors, call_chain);
    }
}

fn check_while(w: &WhileLoop, errors: &mut Vec<DoniError>, call_chain: &[String]) {
    errors.push(make_error(
        &w.span,
        "realtime block must not use while loops (unbounded iteration)",
        call_chain,
    ));
}

fn check_cfor(
    cf: &CForLoop,
    functions: &HashMap<String, &FunctionDecl>,
    visited: &mut HashSet<String>,
    errors: &mut Vec<DoniError>,
    call_chain: &[String],
) {
    cf.init
        .as_ref()
        .inspect(|init| check_statement(init, functions, visited, errors, call_chain));
    cf.condition
        .as_ref()
        .inspect(|cond| check_expr(cond, functions, visited, errors, call_chain));
    cf.step
        .as_ref()
        .inspect(|step| check_expr(step, functions, visited, errors, call_chain));
    check_statements(&cf.body, functions, visited, errors, call_chain);
}

fn check_if(
    if_stmt: &IfStmt,
    functions: &HashMap<String, &FunctionDecl>,
    visited: &mut HashSet<String>,
    errors: &mut Vec<DoniError>,
    call_chain: &[String],
) {
    for branch in &if_stmt.branches {
        check_expr(&branch.condition, functions, visited, errors, call_chain);
        check_statements(&branch.body, functions, visited, errors, call_chain);
    }
    if_stmt
        .else_body
        .as_ref()
        .inspect(|body| check_statements(body, functions, visited, errors, call_chain));
}

fn check_switch(
    sw: &SwitchStmt,
    functions: &HashMap<String, &FunctionDecl>,
    visited: &mut HashSet<String>,
    errors: &mut Vec<DoniError>,
    call_chain: &[String],
) {
    check_expr(&sw.subject, functions, visited, errors, call_chain);
    for arm in &sw.arms {
        check_statements(&arm.body, functions, visited, errors, call_chain);
    }
}

fn check_expr(
    expr: &Expr,
    functions: &HashMap<String, &FunctionDecl>,
    visited: &mut HashSet<String>,
    errors: &mut Vec<DoniError>,
    call_chain: &[String],
) {
    match expr {
        Expr::FunctionCall(call) => {
            if IO_FUNCTIONS.contains(&call.name.as_str()) {
                errors.push(make_error(
                    &call.span,
                    &format!("realtime block must not call {}() (file I/O)", call.name),
                    call_chain,
                ));
            }
            for arg in &call.args {
                check_expr(arg, functions, visited, errors, call_chain);
            }
            if let Some(func) = functions.get(&call.name)
                && !visited.contains(&call.name)
            {
                visited.insert(call.name.clone());
                let mut chain = call_chain.to_vec();
                chain.push(call.name.clone());
                check_statements(&func.body, functions, visited, errors, &chain);
            }
        }
        Expr::MethodCall(call) => {
            check_expr(&call.object, functions, visited, errors, call_chain);
            for arg in &call.args {
                check_expr(arg, functions, visited, errors, call_chain);
            }
        }
        Expr::MemberAccess(m) => {
            check_expr(&m.object, functions, visited, errors, call_chain);
        }
        Expr::ErrorPropagate(inner, _) => {
            check_expr(inner, functions, visited, errors, call_chain);
        }
        Expr::Binary(b) => {
            check_expr(&b.left, functions, visited, errors, call_chain);
            check_expr(&b.right, functions, visited, errors, call_chain);
        }
        Expr::Unary(u) => {
            check_expr(&u.operand, functions, visited, errors, call_chain);
        }
        Expr::Assign(a) => {
            check_expr(&a.target, functions, visited, errors, call_chain);
            check_expr(&a.value, functions, visited, errors, call_chain);
        }
        Expr::Index(i) => {
            check_expr(&i.object, functions, visited, errors, call_chain);
            check_expr(&i.index, functions, visited, errors, call_chain);
        }
        Expr::IncDec(i) => {
            check_expr(&i.target, functions, visited, errors, call_chain);
        }
        Expr::List(items, _) => {
            for item in items {
                check_expr(item, functions, visited, errors, call_chain);
            }
        }
        Expr::StringLiteral(..)
        | Expr::IntLiteral(..)
        | Expr::FloatLiteral(..)
        | Expr::Identifier(..) => {}
    }
}

fn make_error(span: &crate::lexer::Span, message: &str, call_chain: &[String]) -> DoniError {
    let full_message = if call_chain.is_empty() {
        message.to_string()
    } else {
        format!("{message} (called from: {})", call_chain.join(" -> "))
    };
    DoniError::new(ErrorKind::Runtime, full_message).with_location(crate::error::SourceLocation {
        line: span.line,
        column: span.column,
        file: None,
        source_line: None,
    })
}

#[cfg(test)]
#[cfg_attr(coverage_nightly, coverage(off))]
#[allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::semicolon_inside_block
)]
mod tests {
    use super::*;
    use crate::lexer::Lexer;
    use crate::parser::parse::Parser;

    fn parse(source: &str) -> Program {
        let tokens = Lexer::new(source).tokenize().unwrap();
        Parser::new(tokens).parse().unwrap()
    }

    fn check(source: &str) -> Vec<DoniError> {
        check_realtime(&parse(source))
    }

    // --- Passing programs ---

    #[test]
    fn empty_realtime_passes() {
        assert!(check("realtime {}").is_empty());
    }

    #[test]
    fn no_realtime_passes() {
        assert!(check("constructor {}").is_empty());
    }

    #[test]
    fn method_calls_pass() {
        let src =
            "realtime {\n    drums.play();\n    drums.gain(1.4);\n    drums.reverb(0.6, 0.3);\n}";
        assert!(check(src).is_empty());
    }

    #[test]
    fn for_loop_passes() {
        let src = "realtime {\n    for (int i = 0; i < 10;) {\n        drums.gain(0.5);\n    }\n}";
        assert!(check(src).is_empty());
    }

    #[test]
    fn if_else_passes() {
        let src = "realtime {\n    if (bpm > 120) {\n        drums.gain(1.0);\n    } e {\n        drums.gain(0.5);\n    }\n}";
        assert!(check(src).is_empty());
    }

    #[test]
    fn switch_passes() {
        let src = "realtime {\n    switch (mode) {\n        case 1:\n            drums.gain(1.0);\n        default:\n            drums.gain(0.5);\n    }\n}";
        assert!(check(src).is_empty());
    }

    #[test]
    fn int_decl_passes() {
        let src = "realtime {\n    int x = 42;\n}";
        assert!(check(src).is_empty());
    }

    #[test]
    fn float_decl_passes() {
        let src = "realtime {\n    float g = 0.8;\n}";
        assert!(check(src).is_empty());
    }

    #[test]
    fn safe_function_call_passes() {
        let src = "void applyGain() {\n    drums.gain(1.0);\n}\nrealtime {\n    applyGain();\n}";
        assert!(check(src).is_empty());
    }

    // --- Failing programs: I/O ---

    #[test]
    fn load_in_realtime_fails() {
        let errs = check("realtime {\n    sound s = load(\"a.wav\");\n}");
        assert_eq!(errs.len(), 1);
        assert!(errs[0].message.contains("load()"));
        assert!(errs[0].message.contains("file I/O"));
    }

    #[test]
    fn info_in_realtime_fails() {
        let errs = check("realtime {\n    info(drums);\n}");
        assert_eq!(errs.len(), 1);
        assert!(errs[0].message.contains("info()"));
    }

    // --- Failing programs: heap allocation ---

    #[test]
    fn vector_in_realtime_fails() {
        let errs = check("realtime {\n    vector<double> samples = {0.1};\n}");
        assert_eq!(errs.len(), 1);
        assert!(errs[0].message.contains("vector"));
        assert!(errs[0].message.contains("heap allocation"));
    }

    #[test]
    fn string_in_realtime_fails() {
        let errs = check("realtime {\n    string name = \"test\";\n}");
        assert_eq!(errs.len(), 1);
        assert!(errs[0].message.contains("string"));
        assert!(errs[0].message.contains("heap allocation"));
    }

    // --- Failing programs: print ---

    #[test]
    fn println_in_realtime_fails() {
        let errs = check("realtime {\n    println << \"hello\";\n}");
        assert_eq!(errs.len(), 1);
        assert!(errs[0].message.contains("print"));
        assert!(errs[0].message.contains("I/O"));
    }

    #[test]
    fn print_in_realtime_fails() {
        let errs = check("realtime {\n    print << \"hello\";\n}");
        assert_eq!(errs.len(), 1);
        assert!(errs[0].message.contains("print"));
    }

    // --- Failing programs: while loops ---

    #[test]
    fn while_in_realtime_fails() {
        let errs = check("realtime {\n    while (x > 0) {\n        x--;\n    }\n}");
        assert_eq!(errs.len(), 1);
        assert!(errs[0].message.contains("while"));
        assert!(errs[0].message.contains("unbounded"));
    }

    // --- Transitive checks through functions ---

    #[test]
    fn load_in_called_function_fails() {
        let src = "void loadTrack() {\n    sound s = load(\"a.wav\");\n}\nrealtime {\n    loadTrack();\n}";
        let errs = check(src);
        assert_eq!(errs.len(), 1);
        assert!(errs[0].message.contains("load()"));
        assert!(errs[0].message.contains("called from: loadTrack"));
    }

    #[test]
    fn print_two_functions_deep_fails() {
        let src = "void inner() {\n    println << \"debug\";\n}\nvoid outer() {\n    inner();\n}\nrealtime {\n    outer();\n}";
        let errs = check(src);
        assert_eq!(errs.len(), 1);
        assert!(errs[0].message.contains("print"));
        assert!(errs[0].message.contains("outer -> inner"));
    }

    // --- Multiple errors ---

    #[test]
    fn multiple_violations_all_reported() {
        let src = "realtime {\n    println << \"debug\";\n    sound s = load(\"a.wav\");\n    while (true) {}\n}";
        let errs = check(src);
        assert_eq!(errs.len(), 3);
    }

    // --- Examples pass ---

    #[test]
    fn thread_example_passes() {
        let src = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/thread.doni"),
        )
        .unwrap();
        assert!(check(&src).is_empty());
    }

    #[test]
    fn demo_example_passes() {
        let src = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/demo.doni"),
        )
        .unwrap();
        assert!(check(&src).is_empty());
    }

    // --- Coverage: for-each loop (Statement::ForLoop) ---

    #[test]
    fn for_each_loop_passes() {
        let src = "realtime {\n    for (auto& s : tracks) {\n        s.play();\n    }\n}";
        assert!(check(src).is_empty());
    }

    // --- Coverage: C-style for with step ---

    #[test]
    fn cfor_with_step_passes() {
        let src =
            "realtime {\n    for (int i = 0; i < 8; i++) {\n        drums.gain(0.5);\n    }\n}";
        assert!(check(src).is_empty());
    }

    #[test]
    fn cfor_init_checked() {
        let src = "realtime {\n    for (string s = \"x\"; true;) {\n        int x = 1;\n    }\n}";
        let errs = check(src);
        assert_eq!(errs.len(), 1);
        assert!(errs[0].message.contains("string"));
    }

    #[test]
    fn cfor_condition_checked() {
        let src =
            "realtime {\n    for (int i = 0; load(\"a.wav\"); i++) {\n        int x = 1;\n    }\n}";
        let errs = check(src);
        assert!(errs.iter().any(|e| e.message.contains("load()")));
    }

    #[test]
    fn cfor_step_checked() {
        let src = "realtime {\n    for (int i = 0; i < 8; load(\"a.wav\")) {\n        int x = 1;\n    }\n}";
        let errs = check(src);
        assert!(errs.iter().any(|e| e.message.contains("load()")));
    }

    #[test]
    fn cfor_body_violation_detected() {
        let src = "realtime {\n    for (int i = 0; i < 8; i++) {\n        println << i;\n    }\n}";
        let errs = check(src);
        assert_eq!(errs.len(), 1);
        assert!(errs[0].message.contains("print"));
    }

    // --- Coverage: return statement ---

    #[test]
    fn return_in_called_function_passes() {
        let src = "int getGain() {\n    return;\n}\nrealtime {\n    getGain();\n}";
        assert!(check(src).is_empty());
    }

    // --- Coverage: typed decl without initializer (line 115) ---

    #[test]
    fn typed_decl_without_init_passes() {
        let src = "realtime {\n    int x;\n}";
        assert!(check(src).is_empty());
    }

    // --- Coverage: else body in if (line 170) ---

    #[test]
    fn if_else_body_checked() {
        let src = "realtime {\n    if (x > 0) {\n        drums.play();\n    } e {\n        load(\"a.wav\");\n    }\n}";
        let errs = check(src);
        assert_eq!(errs.len(), 1);
        assert!(errs[0].message.contains("load()"));
    }

    // --- Coverage: MemberAccess (line 221) ---

    #[test]
    fn member_access_passes() {
        let src = "realtime {\n    int x = drums.bpm;\n}";
        assert!(check(src).is_empty());
    }

    // --- Coverage: ErrorPropagate (line 224) ---

    #[test]
    fn error_propagate_passes() {
        let src = "realtime {\n    drums.play()??;\n}";
        assert!(check(src).is_empty());
    }

    // --- Coverage: Unary (line 231) ---

    #[test]
    fn unary_expr_passes() {
        let src = "realtime {\n    int x = -1;\n}";
        assert!(check(src).is_empty());
    }

    // --- Coverage: Assign (lines 234-235) ---

    #[test]
    fn assign_expr_passes() {
        let src = "realtime {\n    gain = 0.5;\n}";
        assert!(check(src).is_empty());
    }

    // --- Coverage: Index (lines 238-239) ---

    #[test]
    fn index_expr_passes() {
        let src = "realtime {\n    int x = buf[0];\n}";
        assert!(check(src).is_empty());
    }
}
