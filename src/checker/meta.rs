//! Static analysis for the `meta` block.
//!
//! The meta block is for analysis-only code: BPM detection, key analysis,
//! metadata queries. No audio-mutating calls (play, stop, gain, effects)
//! or I/O (load, save) are allowed. This checker walks the AST inside
//! `meta {}` and reports violations before the program runs.

use crate::error::DoniError;
use crate::parser::ast::{
    BlockKind, CForLoop, Expr, FunctionDecl, IfStmt, Program, Statement, SwitchStmt,
};
use std::collections::{HashMap, HashSet};

/// Methods that mutate audio state; forbidden in the meta block.
const MUTATING_METHODS: &[&str] = &["play", "stop", "gain", "volume", "reverb", "delay", "eq"];
/// I/O functions; forbidden in the meta block.
const IO_FUNCTIONS: &[&str] = &["load", "save"];

/// Walk the meta block and return any violations found.
pub fn check_meta(program: &Program) -> Vec<DoniError> {
    let meta = match &program.meta {
        Some(block) if block.kind == BlockKind::Meta => block,
        _ => return Vec::new(),
    };

    let functions = collect_functions(program);
    let mut errors = Vec::new();
    let mut visited = HashSet::new();

    check_statements(&meta.statements, &functions, &mut visited, &mut errors, &[]);
    errors
}

#[cfg_attr(coverage_nightly, coverage(off))]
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
            for expr in &p.parts {
                check_expr(expr, functions, visited, errors, call_chain);
            }
        }
        Statement::VarDecl(decl) => {
            check_expr(&decl.initializer, functions, visited, errors, call_chain);
        }
        Statement::TypedDecl(decl) => {
            if let Some(init) = &decl.initializer {
                check_expr(init, functions, visited, errors, call_chain);
            }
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
            check_expr(&w.condition, functions, visited, errors, call_chain);
            check_statements(&w.body, functions, visited, errors, call_chain);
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
                    &format!("meta block must not call {}() (file I/O)", call.name),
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
            if MUTATING_METHODS.contains(&call.method.as_str()) {
                errors.push(make_error(
                    &call.span,
                    &format!(
                        "meta block must not call {}() (mutates audio state)",
                        call.method
                    ),
                    call_chain,
                ));
            }
            check_expr(&call.object, functions, visited, errors, call_chain);
            for arg in &call.args {
                check_expr(arg, functions, visited, errors, call_chain);
            }
        }
        Expr::Binary(bin) => {
            check_expr(&bin.left, functions, visited, errors, call_chain);
            check_expr(&bin.right, functions, visited, errors, call_chain);
        }
        Expr::Unary(un) => {
            check_expr(&un.operand, functions, visited, errors, call_chain);
        }
        Expr::Assign(a) => {
            check_expr(&a.target, functions, visited, errors, call_chain);
            check_expr(&a.value, functions, visited, errors, call_chain);
        }
        Expr::Index(idx) => {
            check_expr(&idx.object, functions, visited, errors, call_chain);
            check_expr(&idx.index, functions, visited, errors, call_chain);
        }
        Expr::ErrorPropagate(inner, _) => {
            check_expr(inner, functions, visited, errors, call_chain);
        }
        Expr::MemberAccess(m) => {
            check_expr(&m.object, functions, visited, errors, call_chain);
        }
        Expr::List(items, _) => {
            for item in items {
                check_expr(item, functions, visited, errors, call_chain);
            }
        }
        Expr::IncDec(i) => {
            check_expr(&i.target, functions, visited, errors, call_chain);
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
        format!("{message} (via {})", call_chain.join(" -> "))
    };
    DoniError::new(crate::error::ErrorKind::Runtime, full_message).with_location(
        crate::error::SourceLocation {
            line: span.line,
            column: span.column,
            file: None,
            source_line: None,
        },
    )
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

    fn check(source: &str) -> Vec<DoniError> {
        let tokens = Lexer::new(source).tokenize().unwrap();
        let program = Parser::new(tokens).parse().unwrap();
        check_meta(&program)
    }

    // --- Allowed in meta ---

    #[test]
    fn allows_println() {
        assert!(check("meta { println << \"hello\"; }").is_empty());
    }

    #[test]
    fn allows_analysis_methods() {
        assert!(check("meta { drums.bpm(); drums.key(); drums.duration(); }").is_empty());
    }

    #[test]
    fn allows_local_variables() {
        assert!(check("meta { int x = 1; float y = 2.0; string s = \"hi\"; }").is_empty());
    }

    #[test]
    fn allows_println_with_analysis() {
        assert!(check("meta { println << drums.bpm(); }").is_empty());
    }

    #[test]
    fn allows_if_else() {
        assert!(check("meta { if (true) { println << 1; } e { println << 2; } }").is_empty());
    }

    #[test]
    fn allows_for_loop() {
        assert!(check("meta { for (int i = 0; i < 8; i++) { println << i; } }").is_empty());
    }

    #[test]
    fn allows_for_each() {
        assert!(check("meta { for (auto& s : tracks) { println << s; } }").is_empty());
    }

    #[test]
    fn allows_switch() {
        assert!(
            check("meta { switch (mode) { case 1: println << 1; default: println << 0; } }")
                .is_empty()
        );
    }

    #[test]
    fn allows_while() {
        assert!(check("meta { while (true) { println << 1; } }").is_empty());
    }

    #[test]
    fn no_meta_block_no_errors() {
        assert!(check("constructor { int x = 1; }").is_empty());
    }

    // --- Forbidden in meta ---

    #[test]
    fn rejects_play() {
        let errors = check("meta { drums.play(); }");
        assert_eq!(errors.len(), 1);
        assert!(errors[0].message.contains("play()"));
        assert!(errors[0].message.contains("mutates audio"));
    }

    #[test]
    fn rejects_stop() {
        let errors = check("meta { drums.stop(); }");
        assert_eq!(errors.len(), 1);
        assert!(errors[0].message.contains("stop()"));
    }

    #[test]
    fn rejects_gain() {
        let errors = check("meta { drums.gain(0.5); }");
        assert_eq!(errors.len(), 1);
        assert!(errors[0].message.contains("gain()"));
    }

    #[test]
    fn rejects_volume() {
        let errors = check("meta { drums.volume(0.8); }");
        assert_eq!(errors.len(), 1);
        assert!(errors[0].message.contains("volume()"));
    }

    #[test]
    fn rejects_reverb() {
        let errors = check("meta { drums.reverb(0.3); }");
        assert_eq!(errors.len(), 1);
        assert!(errors[0].message.contains("reverb()"));
    }

    #[test]
    fn rejects_delay() {
        let errors = check("meta { drums.delay(0.5); }");
        assert_eq!(errors.len(), 1);
        assert!(errors[0].message.contains("delay()"));
    }

    #[test]
    fn rejects_eq() {
        let errors = check("meta { drums.eq(1000.0, 2.0); }");
        assert_eq!(errors.len(), 1);
        assert!(errors[0].message.contains("eq()"));
    }

    #[test]
    fn rejects_load() {
        let errors = check("meta { load(\"file.wav\"); }");
        assert_eq!(errors.len(), 1);
        assert!(errors[0].message.contains("load()"));
        assert!(errors[0].message.contains("file I/O"));
    }

    #[test]
    fn rejects_save() {
        let errors = check("meta { save(\"file.wav\"); }");
        assert_eq!(errors.len(), 1);
        assert!(errors[0].message.contains("save()"));
    }

    #[test]
    fn rejects_multiple_violations() {
        let errors = check("meta { drums.play(); drums.gain(1.0); load(\"x\"); }");
        assert_eq!(errors.len(), 3);
    }

    #[test]
    fn rejects_mutating_inside_if() {
        let errors = check("meta { if (true) { drums.play(); } }");
        assert_eq!(errors.len(), 1);
    }

    #[test]
    fn rejects_mutating_inside_else() {
        let errors = check("meta { if (false) { println << 1; } e { drums.play(); } }");
        assert_eq!(errors.len(), 1);
    }

    #[test]
    fn rejects_mutating_inside_for() {
        let errors = check("meta { for (int i = 0; i < 8; i++) { drums.play(); } }");
        assert_eq!(errors.len(), 1);
    }

    #[test]
    fn rejects_mutating_inside_foreach() {
        let errors = check("meta { for (auto& s : tracks) { drums.play(); } }");
        assert_eq!(errors.len(), 1);
    }

    #[test]
    fn rejects_mutating_inside_switch() {
        let errors =
            check("meta { switch (mode) { case 1: drums.play(); default: drums.stop(); } }");
        assert_eq!(errors.len(), 2);
    }

    #[test]
    fn rejects_mutating_inside_while() {
        let errors = check("meta { while (true) { drums.play(); } }");
        assert_eq!(errors.len(), 1);
    }

    // --- Transitive checks ---

    #[test]
    fn rejects_transitive_play() {
        let errors = check("void doPlay() { drums.play(); }\nmeta { doPlay(); }");
        assert_eq!(errors.len(), 1);
        assert!(errors[0].message.contains("via doPlay"));
    }

    #[test]
    fn rejects_transitive_load() {
        let errors = check("void loadSample() { load(\"x\"); }\nmeta { loadSample(); }");
        assert_eq!(errors.len(), 1);
        assert!(errors[0].message.contains("via loadSample"));
    }

    // --- Examples pass ---

    #[test]
    fn all_examples_pass_meta_check() {
        let examples_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("examples");
        for entry in std::fs::read_dir(examples_dir).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_some_and(|e| e == "doni") {
                let source = std::fs::read_to_string(&path).unwrap();
                let tokens = Lexer::new(&source).tokenize().unwrap();
                let program = Parser::new(tokens).parse().unwrap();
                let errors = check_meta(&program);
                assert!(errors.is_empty(), "{}: {:?}", path.display(), errors);
            }
        }
    }

    // --- Edge cases ---

    #[test]
    fn method_on_analysis_result_ok() {
        assert!(check("meta { println << drums.numSamples(); }").is_empty());
    }

    #[test]
    fn binary_expr_checked() {
        let errors = check("meta { int x = drums.play() + 1; }");
        assert_eq!(errors.len(), 1);
    }

    #[test]
    fn unary_expr_checked() {
        assert!(check("meta { int x = -1; }").is_empty());
    }

    #[test]
    fn assign_expr_checked() {
        let errors = check("meta { int x = 0; x = drums.play(); }");
        assert_eq!(errors.len(), 1);
    }

    #[test]
    fn index_expr_checked() {
        assert!(check("meta { int x = arr[0]; }").is_empty());
    }

    #[test]
    fn member_access_checked() {
        assert!(check("meta { int x = obj.field; }").is_empty());
    }

    #[test]
    fn list_items_checked() {
        let errors = check("meta { auto v = {drums.play(), 1}; }");
        assert_eq!(errors.len(), 1);
    }

    #[test]
    fn return_statement_ok() {
        assert!(check("meta { return; }").is_empty());
    }

    #[test]
    fn return_value_checked() {
        let errors = check("meta { return drums.play(); }");
        assert_eq!(errors.len(), 1);
    }

    #[test]
    fn cfor_init_checked() {
        let errors = check("meta { for (drums.play(); true; 1) { println << 1; } }");
        assert_eq!(errors.len(), 1);
    }

    #[test]
    fn cfor_condition_checked() {
        assert!(check("meta { for (int i = 0; i < 8; i++) { println << 1; } }").is_empty());
    }

    #[test]
    fn cfor_step_checked() {
        assert!(check("meta { for (int i = 0; i < 8; i++) { println << 1; } }").is_empty());
    }

    #[test]
    fn typed_decl_without_initializer_passes() {
        assert!(check("meta { int x; }").is_empty());
    }

    #[test]
    fn incdec_target_checked() {
        let errors = check("meta { arr[drums.play()]++; }");
        assert_eq!(errors.len(), 1);
        assert!(errors[0].message.contains("play()"));
    }

    #[test]
    fn incdec_plain_identifier_ok() {
        assert!(check("meta { int i = 0; i++; }").is_empty());
    }

    #[test]
    fn collect_functions_builds_map() {
        let src = "void helper() { println << 1; }\nmeta { helper(); }";
        assert!(check(src).is_empty());
    }
}
