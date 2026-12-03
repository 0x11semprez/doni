use tower_lsp::lsp_types::{CompletionItem, CompletionItemKind};

use crate::lexer::TokenKind;
use crate::parser::ast::{Block, Program, Statement};
use crate::stdlib;

/// All Doni keywords that can appear as completions.
const KEYWORDS: &[&str] = &[
    "use",
    "std",
    "constructor",
    "realtime",
    "meta",
    "sound",
    "skit",
    "return",
    "play",
    "load",
    "cout",
    "endl",
    "init",
    "music",
    "mut",
    "for",
    "const",
    "auto",
    "actual",
    "static",
    "set",
];

/// Built-in effect names available in Doni.
const EFFECTS: &[&str] = &["gain", "delay", "reverb", "eq"];

/// Build the full completion list for a given document state.
pub fn build_completions(program: Option<&Program>) -> Vec<CompletionItem> {
    let mut items = Vec::with_capacity(64);

    for kw in KEYWORDS {
        items.push(CompletionItem {
            label: (*kw).to_string(),
            kind: Some(CompletionItemKind::KEYWORD),
            detail: Some("keyword".to_string()),
            ..CompletionItem::default()
        });
    }

    for name in stdlib::all_names() {
        items.push(CompletionItem {
            label: name.to_string(),
            kind: Some(CompletionItemKind::FUNCTION),
            detail: Some("stdlib function".to_string()),
            ..CompletionItem::default()
        });
    }

    for effect in EFFECTS {
        items.push(CompletionItem {
            label: (*effect).to_string(),
            kind: Some(CompletionItemKind::CLASS),
            detail: Some("built-in effect".to_string()),
            ..CompletionItem::default()
        });
    }

    if let Some(prog) = program {
        collect_variables_from_program(prog, &mut items);
    }

    items
}

fn collect_variables_from_program(program: &Program, items: &mut Vec<CompletionItem>) {
    for block in [&program.constructor, &program.meta, &program.realtime]
        .into_iter()
        .flatten()
    {
        collect_variables_from_block(block, items);
    }
}

fn collect_variables_from_block(block: &Block, items: &mut Vec<CompletionItem>) {
    for stmt in &block.statements {
        if let Statement::VarDecl(decl) = stmt {
            items.push(CompletionItem {
                label: decl.name.clone(),
                kind: Some(CompletionItemKind::VARIABLE),
                detail: Some(format!("variable ({})", type_name_str(&decl.type_name))),
                ..CompletionItem::default()
            });
        }
    }
}

fn type_name_str(tn: &crate::parser::ast::TypeName) -> String {
    match tn {
        crate::parser::ast::TypeName::Sound => "sound".to_string(),
        crate::parser::ast::TypeName::Skit => "skit".to_string(),
        crate::parser::ast::TypeName::Generic { name, type_param } => {
            format!("{name}<{type_param}>")
        }
    }
}

/// Build hover text for an identifier at the given position.
/// Returns `None` if no useful information is available.
pub fn hover_for_identifier(name: &str, program: Option<&Program>) -> Option<String> {
    if TokenKind::keyword_from_str(name).is_some() {
        return Some(format!("**{name}** — Doni keyword"));
    }

    if stdlib::is_stdlib(name) {
        return Some(format!("**{name}** — stdlib function"));
    }

    if EFFECTS.contains(&name) {
        return Some(format!("**{name}** — built-in audio effect"));
    }

    if let Some(decl) = program.and_then(|prog| find_variable_in_program(prog, name)) {
        return Some(format!(
            "**{name}**: {} — declared variable",
            type_name_str(&decl.type_name)
        ));
    }

    None
}

/// Find a variable declaration in the program by name.
pub fn find_variable_in_program<'a>(
    program: &'a Program,
    name: &str,
) -> Option<&'a crate::parser::ast::VarDecl> {
    for block in [&program.constructor, &program.meta, &program.realtime]
        .into_iter()
        .flatten()
    {
        for stmt in &block.statements {
            if let Statement::VarDecl(decl) = stmt
                && decl.name == name
            {
                return Some(decl);
            }
        }
    }
    None
}

/// Extract the identifier name at a given 0-based line/column from the source text.
pub fn identifier_at_position(source: &str, line: u32, character: u32) -> Option<String> {
    let target_line = source.lines().nth(line as usize)?;
    let col = character as usize;
    if col >= target_line.len() {
        return None;
    }

    let bytes = target_line.as_bytes();
    if bytes.get(col).is_some_and(|&b| !is_ident_char(b)) {
        return None;
    }

    // `col` itself is an identifier character, so the scan finds at least it.
    let start = (0..=col)
        .rev()
        .take_while(|&i| bytes.get(i).is_some_and(|&b| is_ident_char(b)))
        .last()
        .unwrap_or(col);
    let end = (col..bytes.len())
        .take_while(|&i| bytes.get(i).is_some_and(|&b| is_ident_char(b)))
        .last()
        .unwrap_or(col)
        + 1;

    target_line
        .get(start..end)
        .filter(|w| !w.is_empty())
        .map(str::to_string)
}

fn is_ident_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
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

    #[test]
    fn completions_include_keywords() {
        let items = build_completions(None);
        let labels: Vec<&str> = items.iter().map(|i| i.label.as_str()).collect();
        assert!(labels.contains(&"constructor"));
        assert!(labels.contains(&"realtime"));
        assert!(labels.contains(&"meta"));
        assert!(labels.contains(&"for"));
    }

    #[test]
    fn completions_include_stdlib() {
        let items = build_completions(None);
        let labels: Vec<&str> = items.iter().map(|i| i.label.as_str()).collect();
        assert!(labels.contains(&"abs"));
        assert!(labels.contains(&"load"));
    }

    #[test]
    fn completions_include_effects() {
        let items = build_completions(None);
        let labels: Vec<&str> = items.iter().map(|i| i.label.as_str()).collect();
        assert!(labels.contains(&"reverb"));
        assert!(labels.contains(&"delay"));
        assert!(labels.contains(&"eq"));
        assert!(labels.contains(&"gain"));
    }

    #[test]
    fn hover_keyword() {
        let result = hover_for_identifier("constructor", None);
        assert!(result.is_some());
        assert!(result.unwrap().contains("keyword"));
    }

    #[test]
    fn hover_stdlib() {
        let result = hover_for_identifier("abs", None);
        assert!(result.is_some());
        assert!(result.unwrap().contains("stdlib"));
    }

    #[test]
    fn hover_effect() {
        let result = hover_for_identifier("reverb", None);
        assert!(result.is_some());
        assert!(result.unwrap().contains("effect"));
    }

    #[test]
    fn hover_unknown() {
        let result = hover_for_identifier("xyzzy_unknown", None);
        assert!(result.is_none());
    }

    #[test]
    fn identifier_at_position_basic() {
        let source = "sound kick = load(\"kick.wav\");";
        assert_eq!(
            identifier_at_position(source, 0, 0),
            Some("sound".to_string())
        );
        assert_eq!(
            identifier_at_position(source, 0, 6),
            Some("kick".to_string())
        );
    }

    #[test]
    fn identifier_at_position_non_ident() {
        let source = "x = 42;";
        assert_eq!(identifier_at_position(source, 0, 2), None);
    }

    #[test]
    fn identifier_at_position_out_of_bounds() {
        let source = "x";
        assert_eq!(identifier_at_position(source, 0, 99), None);
        assert_eq!(identifier_at_position(source, 5, 0), None);
    }

    fn program(source: &str) -> Program {
        let tokens = crate::lexer::Lexer::new(source).tokenize().unwrap();
        crate::parser::parse::Parser::new(tokens).parse().unwrap()
    }

    const SOURCE: &str = "constructor {\n    sound kick = load(\"k.wav\")\n    skit beat = kick\n}\n\
        meta {\n    vector<double> xs = kick.arraySamples()\n    println << 1\n}\n\
        realtime {\n    sound snare = load(\"s.wav\")\n}\n";

    #[test]
    fn completions_include_variables_from_every_block() {
        let prog = program(SOURCE);
        let items = build_completions(Some(&prog));
        let vars: Vec<(&str, &str)> = items
            .iter()
            .filter(|i| i.kind == Some(CompletionItemKind::VARIABLE))
            .map(|i| (i.label.as_str(), i.detail.as_deref().unwrap()))
            .collect();
        assert_eq!(
            vars,
            [
                ("kick", "variable (sound)"),
                ("beat", "variable (skit)"),
                ("xs", "variable (vector<double>)"),
                ("snare", "variable (sound)"),
            ]
        );
    }

    #[test]
    fn hover_and_lookup_of_declared_variable() {
        let prog = program(SOURCE);
        let hover = hover_for_identifier("snare", Some(&prog)).unwrap();
        assert!(hover.contains("declared variable"));
        assert!(find_variable_in_program(&prog, "missing").is_none());
        assert!(hover_for_identifier("missing", Some(&prog)).is_none());
    }

    #[test]
    fn identifier_at_end_of_line() {
        assert_eq!(
            identifier_at_position("a kick", 0, 5),
            Some("kick".to_string())
        );
    }
}
