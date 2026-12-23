//! Autocompletion: keywords, stdlib functions, user variables, and
//! sound file paths from the working directory.

use std::path::{Path, PathBuf};

use tower_lsp::lsp_types::{CompletionItem, CompletionItemKind, InsertTextFormat};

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

/// Methods available on a `sound` value, with a short description.
const SOUND_METHODS: &[(&str, &str, &str)] = &[
    ("play", "play()", "start playback"),
    ("stop", "stop()", "stop playback"),
    ("gain", "gain(${1:0.8})", "set volume (0.0 to 1.0)"),
    ("volume", "volume(${1:0.8})", "set volume (0.0 to 1.0)"),
    ("reverb", "reverb(${1:0.3})", "reverb wet mix"),
    ("delay", "delay(${1:0.25})", "delay time in seconds"),
    ("bpm", "bpm()", "tempo estimate"),
    ("key", "key()", "musical key"),
    ("duration", "duration()", "length in seconds"),
    ("sampleRate", "sampleRate()", "frames per second"),
    ("channels", "channels()", "channel count"),
    ("numSamples", "numSamples()", "number of samples"),
    (
        "arraySamples",
        "arraySamples()",
        "samples as a vector<double>",
    ),
    ("peak", "peak()", "peak amplitude"),
    ("rms", "rms()", "RMS level"),
    ("name", "name", "file the sound was loaded from"),
];

/// Snippets offered at the start of a statement: label, body, description.
const SNIPPETS: &[(&str, &str, &str)] = &[
    (
        "constructor",
        "constructor {\n\t$0\n}",
        "block run once on the file I/O thread",
    ),
    (
        "realtime",
        "realtime {\n\t$0\n}",
        "block run on the audio thread",
    ),
    (
        "meta",
        "meta {\n\t$0\n}",
        "block run on the interpreter thread",
    ),
    (
        "use",
        "use std::${1|audio,io,effects,math|}",
        "import a standard module",
    ),
    (
        "sound",
        "sound ${1:name} = load(\"${2:file.wav}\")",
        "load a sound from a file",
    ),
    (
        "load",
        "load(\"${1:file.wav}\")",
        "load a sound from a file",
    ),
    (
        "for",
        "for (const auto& ${1:x} : ${2:xs}) {\n\t$0\n}",
        "loop over a vector",
    ),
    ("println", "println << $0", "print a line"),
];

/// Audio file extensions offered inside `load("...")`.
const AUDIO_EXTENSIONS: &[&str] = &["wav", "mp3", "flac", "ogg", "aiff", "aif", "m4a", "caf"];

/// What the cursor is in front of, deciding which completions make sense.
#[derive(Debug, PartialEq, Eq)]
enum Context<'a> {
    /// Inside the string of `load("…`, with the path typed so far.
    LoadPath(&'a str),
    /// Right after `name.`.
    Member,
    /// Anywhere else.
    General,
}

fn context_at(line_before_cursor: &str) -> Context<'_> {
    if let Some(open) = line_before_cursor.rfind("load(\"") {
        let typed = &line_before_cursor[open + "load(\"".len()..];
        if !typed.contains('"') {
            return Context::LoadPath(typed);
        }
    }
    let word_start = line_before_cursor
        .rfind(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .map_or(0, |i| i + 1);
    if line_before_cursor[..word_start].ends_with('.') {
        Context::Member
    } else {
        Context::General
    }
}

/// Completions at a 0-based `line`/`character` (UTF-16 code units) of
/// `source`. `base_dir` is the document's directory, used to complete
/// file paths in `load("...")`.
pub fn complete(
    source: &str,
    line: u32,
    character: u32,
    base_dir: Option<&Path>,
    program: Option<&Program>,
) -> Vec<CompletionItem> {
    let text = source.lines().nth(line as usize).unwrap_or("");
    let cut = utf16_offset_to_byte(text, character);
    match context_at(&text[..cut]) {
        Context::LoadPath(typed) => path_completions(base_dir, typed),
        Context::Member => member_completions(),
        Context::General => {
            let mut items = snippet_completions();
            items.extend(build_completions(program));
            items
        }
    }
}

fn snippet(label: &str, body: &str, detail: &str, kind: CompletionItemKind) -> CompletionItem {
    CompletionItem {
        label: label.to_string(),
        kind: Some(kind),
        detail: Some(detail.to_string()),
        insert_text: Some(body.to_string()),
        insert_text_format: Some(InsertTextFormat::SNIPPET),
        ..CompletionItem::default()
    }
}

fn snippet_completions() -> Vec<CompletionItem> {
    SNIPPETS
        .iter()
        .map(|(label, body, detail)| snippet(label, body, detail, CompletionItemKind::SNIPPET))
        .collect()
}

fn member_completions() -> Vec<CompletionItem> {
    SOUND_METHODS
        .iter()
        .map(|(label, body, detail)| snippet(label, body, detail, CompletionItemKind::METHOD))
        .collect()
}

/// Directories and audio files under `base_dir` matching the typed path.
/// `typed` may contain directories (`samples/dr`); only its last part is
/// filtered.
fn path_completions(base_dir: Option<&Path>, typed: &str) -> Vec<CompletionItem> {
    let (dir_part, _) = typed.rsplit_once('/').unwrap_or(("", typed));
    let dir: PathBuf = if Path::new(dir_part).is_absolute() {
        PathBuf::from(dir_part)
    } else {
        base_dir
            .map_or_else(PathBuf::new, Path::to_path_buf)
            .join(dir_part)
    };
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };

    let mut items: Vec<CompletionItem> = entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            if name.starts_with('.') {
                return None;
            }
            let is_dir = entry.file_type().ok()?.is_dir();
            let is_audio = Path::new(&name)
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| AUDIO_EXTENSIONS.contains(&e.to_ascii_lowercase().as_str()));
            (is_dir || is_audio).then(|| CompletionItem {
                label: if is_dir { format!("{name}/") } else { name },
                kind: Some(if is_dir {
                    CompletionItemKind::FOLDER
                } else {
                    CompletionItemKind::FILE
                }),
                ..CompletionItem::default()
            })
        })
        .collect();
    items.sort_by(|a, b| a.label.cmp(&b.label));
    items
}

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
    let col = utf16_offset_to_byte(target_line, character);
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

/// Convert a 0-based UTF-16 code-unit offset into a byte offset within `line`.
/// Returns `line.len()` when the offset lands past the end.
fn utf16_offset_to_byte(line: &str, utf16_col: u32) -> usize {
    let mut utf16_units = 0u32;
    for (byte_idx, ch) in line.char_indices() {
        if utf16_units >= utf16_col {
            return byte_idx;
        }
        utf16_units += ch.len_utf16() as u32;
    }
    line.len()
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
    fn context_detection() {
        assert_eq!(
            context_at("    sound a = load(\"sa"),
            Context::LoadPath("sa")
        );
        assert_eq!(
            context_at("    sound a = load(\"a.wav\")"),
            Context::General
        );
        assert_eq!(context_at("    kick.pl"), Context::Member);
        assert_eq!(context_at("    kick."), Context::Member);
        assert_eq!(context_at("    kick"), Context::General);
    }

    #[test]
    fn general_completions_start_with_snippets() {
        let items = complete("meta {\n    \n}", 1, 4, None, None);
        let ctor = items.iter().find(|i| i.label == "constructor").unwrap();
        assert_eq!(ctor.insert_text_format, Some(InsertTextFormat::SNIPPET));
        assert!(ctor.insert_text.as_deref().unwrap().contains("$0"));
        assert!(
            items
                .iter()
                .any(|i| i.kind == Some(CompletionItemKind::KEYWORD))
        );
    }

    #[test]
    fn member_completions_after_dot() {
        let items = complete("realtime {\n    kick.\n}", 1, 9, None, None);
        assert!(
            items
                .iter()
                .all(|i| i.kind == Some(CompletionItemKind::METHOD))
        );
        assert!(items.iter().any(|i| i.label == "play"));
    }

    #[test]
    fn path_completions_list_audio_files_and_dirs() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("samples")).unwrap();
        std::fs::create_dir(dir.path().join(".git")).unwrap();
        std::fs::write(dir.path().join("kick.WAV"), b"").unwrap();
        std::fs::write(dir.path().join("notes.txt"), b"").unwrap();
        std::fs::write(dir.path().join("samples").join("snare.flac"), b"").unwrap();

        let src = "constructor {\n    sound k = load(\"\n}";
        let labels: Vec<String> = complete(src, 1, 20, Some(dir.path()), None)
            .into_iter()
            .map(|i| i.label)
            .collect();
        assert_eq!(labels, ["kick.WAV", "samples/"]);

        let src = "constructor {\n    sound k = load(\"samples/sn\n}";
        let items = complete(src, 1, 30, Some(dir.path()), None);
        assert_eq!(items[0].label, "snare.flac");
        assert_eq!(items[0].kind, Some(CompletionItemKind::FILE));

        let abs = format!(
            "constructor {{\n    sound k = load(\"{}/\n}}",
            dir.path().display()
        );
        let col = abs.lines().nth(1).unwrap().chars().count() as u32;
        assert_eq!(complete(&abs, 1, col, None, None).len(), 2);
    }

    #[test]
    fn path_completions_in_missing_dir_are_empty() {
        let src = "constructor {\n    sound k = load(\"nope/\n}";
        assert_eq!(complete(src, 1, 25, None, None).len(), 0);
    }

    #[test]
    fn cursor_past_line_end_uses_whole_line() {
        let items = complete("kick.", 0, 99, None, None);
        assert!(items.iter().any(|i| i.label == "rms"));
        assert_ne!(complete("", 5, 0, None, None).len(), 0);
    }

    #[test]
    fn utf16_offset_to_byte_ascii() {
        assert_eq!(utf16_offset_to_byte("hello", 0), 0);
        assert_eq!(utf16_offset_to_byte("hello", 3), 3);
        assert_eq!(utf16_offset_to_byte("hello", 99), 5);
    }

    #[test]
    fn utf16_offset_to_byte_multibyte() {
        // 'é' is U+00E9: 2 bytes in UTF-8, 1 UTF-16 code unit
        let line = "éfoo";
        assert_eq!(utf16_offset_to_byte(line, 0), 0);
        assert_eq!(utf16_offset_to_byte(line, 1), 2); // past 'é'
        assert_eq!(utf16_offset_to_byte(line, 2), 3); // past 'f'
    }

    #[test]
    fn utf16_offset_to_byte_surrogate_pair() {
        // U+1F3B5 (musical note): 4 bytes UTF-8, 2 UTF-16 code units
        let line = "\u{1F3B5}foo";
        assert_eq!(utf16_offset_to_byte(line, 0), 0);
        assert_eq!(utf16_offset_to_byte(line, 2), 4); // past emoji
        assert_eq!(utf16_offset_to_byte(line, 3), 5); // past 'f'
    }

    #[test]
    fn identifier_at_position_after_multibyte() {
        // 'é' = 1 UTF-16 unit, 2 UTF-8 bytes
        let source = "é kick";
        // UTF-16 offsets: é=0, ' '=1, k=2, i=3, c=4, k=5
        assert_eq!(
            identifier_at_position(source, 0, 2),
            Some("kick".to_string())
        );
    }

    #[test]
    fn identifier_at_position_after_surrogate_pair() {
        // U+1F3B5 = 2 UTF-16 units, 4 UTF-8 bytes
        let source = "\u{1F3B5} kick";
        // UTF-16 offsets: emoji=0..1, ' '=2, k=3
        assert_eq!(
            identifier_at_position(source, 0, 3),
            Some("kick".to_string())
        );
    }

    #[test]
    fn complete_after_multibyte_prefix() {
        // cursor right after 'é.' in UTF-16 = column 2
        let items = complete("é.play", 0, 2, None, None);
        assert!(items.iter().any(|i| i.label == "play"));
    }

    #[test]
    fn identifier_at_end_of_line() {
        assert_eq!(
            identifier_at_position("a kick", 0, 5),
            Some("kick".to_string())
        );
    }
}
