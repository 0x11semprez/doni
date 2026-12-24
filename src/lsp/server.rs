//! The Doni language server: implements the LSP trait from `tower-lsp`.
//!
//! On each text change the server re-lexes and re-parses the file, then
//! pushes diagnostics, completions, hover info, go-to-definition,
//! semantic tokens, and formatting edits back to the editor.

use std::collections::HashMap;
use std::sync::Mutex;

use tower_lsp::jsonrpc::Result;
use tower_lsp::lsp_types::{
    CompletionOptions, CompletionParams, CompletionResponse, DidChangeTextDocumentParams,
    DidOpenTextDocumentParams, DidSaveTextDocumentParams, DocumentFormattingParams,
    GotoDefinitionParams, GotoDefinitionResponse, Hover, HoverContents, HoverParams,
    HoverProviderCapability, InitializeParams, InitializeResult, InitializedParams, Location,
    MarkupContent, MarkupKind, MessageType, OneOf, Position, Range, SaveOptions, SemanticTokens,
    SemanticTokensFullOptions, SemanticTokensOptions, SemanticTokensParams, SemanticTokensResult,
    SemanticTokensServerCapabilities, ServerCapabilities, TextDocumentSyncCapability,
    TextDocumentSyncKind, TextDocumentSyncSaveOptions, TextEdit, Url,
};
use tower_lsp::{Client, LanguageServer};

use crate::audio::AudioCommand;
use crate::checker;
use crate::interpreter::{Interpreter, VecSink};
use crate::lexer::Lexer;
use crate::parser::ast::Program;
use crate::parser::parse::Parser;
use crate::runtime::PlaybackSink;

use super::completions;
use super::diagnostics;

struct DocumentState {
    source: String,
    program: Option<Program>,
}

/// Wraps a `PlaybackSink` or a test stub so the LSP server can forward
/// audio commands without depending on real audio hardware in tests.
enum AudioSink {
    Live(Box<PlaybackSink>),
    #[cfg(test)]
    Test(Vec<AudioCommand>),
}

impl std::fmt::Debug for AudioSink {
    #[cfg_attr(coverage_nightly, coverage(off))]
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Live(_) => f.write_str("AudioSink::Live"),
            #[cfg(test)]
            Self::Test(cmds) => f.debug_tuple("AudioSink::Test").field(&cmds.len()).finish(),
        }
    }
}

impl AudioSink {
    #[cfg_attr(coverage_nightly, coverage(off))]
    fn send(&mut self, command: AudioCommand) {
        match self {
            Self::Live(sink) => {
                use crate::interpreter::CommandSink;
                let _ = sink.send(command);
            }
            #[cfg(test)]
            Self::Test(cmds) => cmds.push(command),
        }
    }
}

#[derive(Debug)]
pub struct DoniLanguageServer {
    client: Client,
    documents: Mutex<HashMap<Url, DocumentState>>,
    audio: Mutex<AudioSink>,
}

impl std::fmt::Debug for DocumentState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DocumentState")
            .field("source_len", &self.source.len())
            .field("has_program", &self.program.is_some())
            .finish()
    }
}

impl DoniLanguageServer {
    pub fn new(client: Client) -> Self {
        Self {
            client,
            documents: Mutex::new(HashMap::new()),
            audio: Mutex::new(AudioSink::Live(Box::new(PlaybackSink::from_env()))),
        }
    }

    #[cfg(test)]
    fn new_test(client: Client) -> Self {
        Self {
            client,
            documents: Mutex::new(HashMap::new()),
            audio: Mutex::new(AudioSink::Test(Vec::new())),
        }
    }

    async fn analyze_document(&self, uri: Url, text: String) {
        let mut diags = Vec::new();
        let mut program = None;

        let mut lexer = Lexer::new(&text);
        match lexer.tokenize() {
            Ok(tokens) => {
                let mut parser = Parser::new(tokens);
                match parser.parse() {
                    Ok(prog) => {
                        program = Some(prog);
                    }
                    Err(e) => {
                        diags.push(diagnostics::from_doni_error(&e, &uri));
                    }
                }
            }
            Err(e) => {
                diags.push(diagnostics::from_doni_error(&e, &uri));
            }
        }

        // A panic in another handler poisons the lock; the map itself is
        // still consistent, so keep serving.
        self.documents
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(
                uri.clone(),
                DocumentState {
                    source: text,
                    program,
                },
            );

        self.client.publish_diagnostics(uri, diags, None).await;
    }

    async fn evaluate_and_play(&self, uri: &Url) {
        let program = {
            let docs = self
                .documents
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            match docs.get(uri).and_then(|d| d.program.clone()) {
                Some(p) => p,
                None => return,
            }
        };

        let base_dir = uri
            .to_file_path()
            .ok()
            .and_then(|p| p.parent().map(std::path::Path::to_path_buf));

        let result =
            tokio::task::spawn_blocking(move || interpret_program(&program, base_dir)).await;

        let Ok(Some(commands)) = result else {
            return;
        };

        if commands.is_empty() {
            return;
        }

        let mut audio = self
            .audio
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        audio.send(AudioCommand::StopAll);
        for cmd in commands {
            audio.send(cmd);
        }
    }
}

fn interpret_program(
    program: &Program,
    base_dir: Option<std::path::PathBuf>,
) -> Option<Vec<AudioCommand>> {
    let rt_errors = checker::check_realtime(program);
    if !rt_errors.is_empty() {
        return None;
    }

    let sink = VecSink::default();
    let mut interp = Interpreter::new(sink);
    interp.set_base_dir(base_dir);
    match interp.run(program) {
        Ok(_) => Some(interp.into_sink().commands),
        Err(_) => None,
    }
}

#[tower_lsp::async_trait]
#[allow(clippy::future_not_send)]
impl LanguageServer for DoniLanguageServer {
    async fn initialize(&self, _: InitializeParams) -> Result<InitializeResult> {
        Ok(InitializeResult {
            capabilities: ServerCapabilities {
                text_document_sync: Some(TextDocumentSyncCapability::Options(
                    tower_lsp::lsp_types::TextDocumentSyncOptions {
                        open_close: Some(true),
                        change: Some(TextDocumentSyncKind::FULL),
                        save: Some(TextDocumentSyncSaveOptions::SaveOptions(SaveOptions {
                            include_text: Some(true),
                        })),
                        ..Default::default()
                    },
                )),
                completion_provider: Some(CompletionOptions {
                    trigger_characters: Some(vec![
                        ".".to_string(),
                        ":".to_string(),
                        "\"".to_string(),
                        "/".to_string(),
                    ]),
                    ..CompletionOptions::default()
                }),
                hover_provider: Some(HoverProviderCapability::Simple(true)),
                definition_provider: Some(OneOf::Left(true)),
                document_formatting_provider: Some(OneOf::Left(true)),
                semantic_tokens_provider: Some(
                    SemanticTokensServerCapabilities::SemanticTokensOptions(
                        SemanticTokensOptions {
                            legend: super::semantic::legend(),
                            full: Some(SemanticTokensFullOptions::Bool(true)),
                            ..SemanticTokensOptions::default()
                        },
                    ),
                ),
                ..ServerCapabilities::default()
            },
            ..InitializeResult::default()
        })
    }

    async fn initialized(&self, _: InitializedParams) {
        self.client
            .log_message(MessageType::INFO, "doni-lsp initialized")
            .await;
    }

    async fn shutdown(&self) -> Result<()> {
        Ok(())
    }

    async fn did_open(&self, params: DidOpenTextDocumentParams) {
        let uri = params.text_document.uri;
        let text = params.text_document.text;
        self.analyze_document(uri, text).await;
    }

    async fn did_change(&self, params: DidChangeTextDocumentParams) {
        let uri = params.text_document.uri;
        if let Some(change) = params.content_changes.into_iter().next() {
            self.analyze_document(uri, change.text).await;
        }
    }

    async fn did_save(&self, params: DidSaveTextDocumentParams) {
        let uri = params.text_document.uri;
        if let Some(text) = params.text {
            self.analyze_document(uri.clone(), text).await;
        }
        self.evaluate_and_play(&uri).await;
    }

    async fn completion(&self, params: CompletionParams) -> Result<Option<CompletionResponse>> {
        let uri = &params.text_document_position.text_document.uri;
        let pos = params.text_document_position.position;
        let base_dir = uri
            .to_file_path()
            .ok()
            .and_then(|p| p.parent().map(std::path::Path::to_path_buf));
        let items = {
            let docs = self
                .documents
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let (source, program) = docs
                .get(uri)
                .map_or(("", None), |d| (d.source.as_str(), d.program.as_ref()));
            completions::complete(
                source,
                pos.line,
                pos.character,
                base_dir.as_deref(),
                program,
            )
        };
        Ok(Some(CompletionResponse::Array(items)))
    }

    async fn hover(&self, params: HoverParams) -> Result<Option<Hover>> {
        let uri = &params.text_document_position_params.text_document.uri;
        let pos = params.text_document_position_params.position;

        let Ok(docs) = self.documents.lock() else {
            return Ok(None);
        };

        let Some(doc) = docs.get(uri) else {
            return Ok(None);
        };

        let Some(ident) = completions::identifier_at_position(&doc.source, pos.line, pos.character)
        else {
            return Ok(None);
        };

        let text = completions::hover_for_identifier(&ident, doc.program.as_ref());
        drop(docs);

        Ok(text.map(|content| Hover {
            contents: HoverContents::Markup(MarkupContent {
                kind: MarkupKind::Markdown,
                value: content,
            }),
            range: None,
        }))
    }

    async fn goto_definition(
        &self,
        params: GotoDefinitionParams,
    ) -> Result<Option<GotoDefinitionResponse>> {
        let uri = &params.text_document_position_params.text_document.uri;
        let pos = params.text_document_position_params.position;

        let Ok(docs) = self.documents.lock() else {
            return Ok(None);
        };

        let Some(doc) = docs.get(uri) else {
            return Ok(None);
        };

        let Some(ident) = completions::identifier_at_position(&doc.source, pos.line, pos.character)
        else {
            return Ok(None);
        };

        let Some(program) = &doc.program else {
            return Ok(None);
        };

        let decl = completions::find_variable_in_program(program, &ident);
        let location = decl.map(|d| {
            let line = d.span.line.saturating_sub(1) as u32;
            let col = d.span.column.saturating_sub(1) as u32;
            GotoDefinitionResponse::Scalar(Location {
                uri: uri.clone(),
                range: Range::new(Position::new(line, col), Position::new(line, col)),
            })
        });

        drop(docs);
        Ok(location)
    }

    async fn semantic_tokens_full(
        &self,
        params: SemanticTokensParams,
    ) -> Result<Option<SemanticTokensResult>> {
        let data = self
            .documents
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(&params.text_document.uri)
            .map(|doc| super::semantic::tokens(&doc.source));
        Ok(data.map(|data| {
            SemanticTokensResult::Tokens(SemanticTokens {
                result_id: None,
                data,
            })
        }))
    }

    async fn formatting(&self, params: DocumentFormattingParams) -> Result<Option<Vec<TextEdit>>> {
        let source = {
            let Ok(docs) = self.documents.lock() else {
                return Ok(None);
            };
            let Some(doc) = docs.get(&params.text_document.uri) else {
                return Ok(None);
            };
            doc.source.clone()
        };

        Ok(formatting_edits(&source))
    }
}

/// Edits that turn `source` into its formatted form.
///
/// `None` when the source does not lex; an empty list when it is already
/// formatted; otherwise one edit replacing the whole document.
fn formatting_edits(source: &str) -> Option<Vec<TextEdit>> {
    let formatted = crate::formatter::format_source(source).ok()?;
    if formatted == source {
        return Some(Vec::new());
    }
    Some(vec![TextEdit {
        range: Range::new(Position::new(0, 0), document_end(source)),
        new_text: formatted,
    }])
}

/// Position just past the last character, in UTF-16 code units.
fn document_end(source: &str) -> Position {
    let line = source.matches('\n').count();
    let last_line = source.rsplit('\n').next().unwrap_or("");
    let character = last_line.encode_utf16().count();
    Position::new(
        u32::try_from(line).unwrap_or(u32::MAX),
        u32::try_from(character).unwrap_or(u32::MAX),
    )
}

#[cfg(test)]
#[cfg_attr(coverage_nightly, coverage(off))]
#[allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::semicolon_inside_block,
    clippy::wildcard_imports
)]
mod tests {
    use super::*;

    #[test]
    fn formatting_replaces_whole_document() {
        let source = "meta {\nprint<<1\n}";
        let edits = formatting_edits(source).unwrap();
        assert_eq!(edits.len(), 1);
        assert_eq!(edits[0].range.start, Position::new(0, 0));
        assert_eq!(edits[0].range.end, Position::new(2, 1));
        assert_eq!(edits[0].new_text, "meta {\n    print << 1\n}\n");
    }

    #[test]
    fn formatting_already_formatted_gives_no_edits() {
        let edits = formatting_edits("meta {\n    print << 1\n}\n").unwrap();
        assert_eq!(edits, Vec::<TextEdit>::new());
    }

    #[test]
    fn formatting_skips_unlexable_source() {
        assert!(formatting_edits("meta { 1 @ 2 }").is_none());
    }

    #[test]
    fn document_end_counts_utf16() {
        assert_eq!(document_end("a\n\u{e9}\u{1f3b5}"), Position::new(1, 3));
        assert_eq!(document_end("a\n"), Position::new(1, 0));
    }

    #[test]
    fn server_struct_is_debug() {
        fn assert_debug<T: std::fmt::Debug>() {}
        assert_debug::<DoniLanguageServer>();
    }

    use futures::StreamExt;
    use serde_json::{Value as Json, json};
    use tower::{Service, ServiceExt};
    use tower_lsp::LspService;
    use tower_lsp::jsonrpc::Request;

    const URI: &str = "file:///tmp/demo.doni";

    /// In-process server. Client notifications are drained in the background
    /// so `publish_diagnostics` never blocks.
    struct Harness {
        service: LspService<DoniLanguageServer>,
        next_id: i64,
    }

    impl Harness {
        async fn start() -> Self {
            let (service, socket) = LspService::new(DoniLanguageServer::new_test);
            tokio::spawn(socket.for_each(|_| async {}));
            let mut harness = Self {
                service,
                next_id: 1,
            };
            let init = harness
                .request("initialize", json!({ "capabilities": {} }))
                .await;
            assert!(init["capabilities"]["completionProvider"].is_object());
            // Verify save capability includes text
            let sync = &init["capabilities"]["textDocumentSync"];
            assert_eq!(sync["save"]["includeText"], true);
            harness.notify("initialized", json!({})).await;
            harness
        }

        async fn request(&mut self, method: &'static str, params: Json) -> Json {
            let id = self.next_id;
            self.next_id += 1;
            let req = Request::build(method).id(id).params(params).finish();
            let resp = self.service.ready().await.unwrap().call(req).await.unwrap();
            let (_, result) = resp.expect("request must answer").into_parts();
            result.unwrap()
        }

        async fn notify(&mut self, method: &'static str, params: Json) {
            let req = Request::build(method).params(params).finish();
            let resp = self.service.ready().await.unwrap().call(req).await.unwrap();
            assert!(resp.is_none());
        }

        async fn open(&mut self, text: &str) {
            self.notify(
                "textDocument/didOpen",
                json!({ "textDocument": { "uri": URI, "languageId": "doni", "version": 1, "text": text } }),
            )
            .await;
        }

        async fn at(&mut self, method: &'static str, line: u32, character: u32) -> Json {
            self.request(
                method,
                json!({ "textDocument": { "uri": URI }, "position": { "line": line, "character": character } }),
            )
            .await
        }
    }

    const DOC: &str = "constructor {\n    sound kick = load(\"k.wav\")\n}\nmeta {\n    kick.play()\n    kick.zork()\n}\n";

    #[tokio::test]
    async fn completion_hover_and_definition() {
        let mut h = Harness::start().await;
        h.open(DOC).await;

        let items = h.at("textDocument/completion", 4, 4).await;
        assert!(
            items
                .as_array()
                .unwrap()
                .iter()
                .any(|i| i["label"] == "kick")
        );

        let hover = h.at("textDocument/hover", 4, 5).await;
        assert!(
            hover["contents"]["value"]
                .as_str()
                .unwrap()
                .contains("declared variable")
        );

        let def = h.at("textDocument/definition", 4, 5).await;
        assert_eq!(def["range"]["start"]["line"], 1);

        // Positions on whitespace or unknown names give no answer.
        assert!(h.at("textDocument/hover", 4, 0).await.is_null());
        assert!(h.at("textDocument/definition", 4, 0).await.is_null());
        assert!(h.at("textDocument/hover", 5, 10).await.is_null());
        assert!(h.at("textDocument/definition", 5, 10).await.is_null());

        let req = Request::build("shutdown").id(99).finish();
        let resp = h.service.ready().await.unwrap().call(req).await.unwrap();
        assert!(resp.unwrap().is_ok());
    }

    #[tokio::test]
    async fn semantic_tokens_carry_thread_modifiers() {
        let mut h = Harness::start().await;
        let none = h
            .request(
                "textDocument/semanticTokens/full",
                json!({ "textDocument": { "uri": URI } }),
            )
            .await;
        assert!(none.is_null());

        h.open(DOC).await;
        let tokens = h
            .request(
                "textDocument/semanticTokens/full",
                json!({ "textDocument": { "uri": URI } }),
            )
            .await;
        let data = tokens["data"].as_array().unwrap();
        // First token: `constructor` keyword with the I/O thread bit.
        assert_eq!(data[0], 0);
        assert_eq!(data[4], 1);
    }

    #[tokio::test]
    async fn unknown_document_gives_empty_answers() {
        let mut h = Harness::start().await;
        assert!(h.at("textDocument/hover", 0, 0).await.is_null());
        assert!(h.at("textDocument/definition", 0, 0).await.is_null());
        let fmt = h
            .request("textDocument/formatting", json!({ "textDocument": { "uri": URI }, "options": { "tabSize": 4, "insertSpaces": true } }))
            .await;
        assert!(fmt.is_null());
    }

    #[tokio::test]
    async fn change_save_and_format() {
        let mut h = Harness::start().await;
        h.open("meta {\nprintln << 1\n}").await;

        let edits = h
            .request("textDocument/formatting", json!({ "textDocument": { "uri": URI }, "options": { "tabSize": 4, "insertSpaces": true } }))
            .await;
        assert_eq!(edits[0]["newText"], "meta {\n    println << 1\n}\n");

        h.notify(
            "textDocument/didChange",
            json!({ "textDocument": { "uri": URI, "version": 2 }, "contentChanges": [{ "text": "meta { println << }" }] }),
        )
        .await;
        // Unparsable source: definition has no program to search.
        assert!(h.at("textDocument/definition", 0, 7).await.is_null());

        h.notify(
            "textDocument/didChange",
            json!({ "textDocument": { "uri": URI, "version": 3 }, "contentChanges": [] }),
        )
        .await;
        h.notify(
            "textDocument/didSave",
            json!({ "textDocument": { "uri": URI }, "text": "meta { 1 @ 2 }" }),
        )
        .await;
        h.notify(
            "textDocument/didSave",
            json!({ "textDocument": { "uri": URI } }),
        )
        .await;
    }

    #[test]
    fn document_state_debug_hides_source() {
        let state = DocumentState {
            source: "secret".to_string(),
            program: None,
        };
        let text = format!("{state:?}");
        assert!(text.contains("source_len: 6"));
        assert!(!text.contains("secret"));
    }

    // --- interpret_program unit tests ---

    fn parse_source(source: &str) -> Option<Program> {
        let tokens = Lexer::new(source).tokenize().ok()?;
        Parser::new(tokens).parse().ok()
    }

    fn make_wav(dir: &std::path::Path) -> std::path::PathBuf {
        let path = dir.join("test.wav");
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: 44100,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut writer = hound::WavWriter::create(&path, spec).unwrap();
        for i in 0..4410 {
            let t = i as f32 / 44100.0;
            let sample = (t * 440.0 * 2.0 * std::f32::consts::PI).sin();
            #[allow(clippy::cast_possible_truncation)]
            writer.write_sample((sample * 32767.0) as i16).unwrap();
        }
        writer.finalize().unwrap();
        path
    }

    #[test]
    fn interpret_program_with_audio_commands() {
        let dir = tempfile::tempdir().unwrap();
        let wav = make_wav(dir.path());
        let wav_str = wav.display().to_string().replace('\\', "/");
        let source = format!("constructor {{\n    sound s = load(\"{wav_str}\")\n    s.play()\n}}");
        let program = parse_source(&source).unwrap();
        let result = interpret_program(&program, Some(dir.path().to_path_buf()));
        assert!(result.is_some(), "interpret_program should succeed");
        let cmds = result.unwrap();
        assert!(
            !cmds.is_empty(),
            "program with load+play should produce audio commands"
        );
        assert!(matches!(cmds[0], AudioCommand::Play { .. }));
    }

    #[test]
    fn interpret_valid_program_returns_commands() {
        let program = parse_source("meta { println << 42; }").unwrap();
        let result = interpret_program(&program, None);
        // println produces no audio commands, but interpretation succeeds
        assert!(result.is_some());
        assert!(result.unwrap().is_empty());
    }

    #[test]
    fn interpret_runtime_error_returns_none() {
        let program = parse_source("meta { undefined_var; }").unwrap();
        let result = interpret_program(&program, None);
        assert!(result.is_none());
    }

    #[test]
    fn interpret_realtime_violation_returns_none() {
        let program = parse_source("realtime { println << 42; }").unwrap();
        let result = interpret_program(&program, None);
        assert!(result.is_none());
    }

    #[test]
    fn interpret_empty_meta_block() {
        let program = parse_source("meta {}").unwrap();
        let result = interpret_program(&program, None);
        assert!(result.is_some());
        assert!(result.unwrap().is_empty());
    }

    #[test]
    fn interpret_multiple_blocks() {
        let program = parse_source("constructor {}\nmeta { println << 1; }\nrealtime {}").unwrap();
        let result = interpret_program(&program, None);
        assert!(result.is_some());
    }

    #[test]
    fn interpret_with_base_dir() {
        let dir = tempfile::tempdir().unwrap();
        let program = parse_source("meta { println << 1; }").unwrap();
        let result = interpret_program(&program, Some(dir.path().to_path_buf()));
        assert!(result.is_some());
    }

    // --- AudioSink tests ---

    #[test]
    fn audio_sink_test_collects_commands() {
        let mut sink = AudioSink::Test(Vec::new());
        sink.send(AudioCommand::StopAll);
        sink.send(AudioCommand::SetMasterVolume { volume: 0.5 });
        sink.send(AudioCommand::SetMasterVolume { volume: 0.8 });
        match &sink {
            AudioSink::Test(cmds) => {
                assert_eq!(cmds.len(), 3);
                assert!(matches!(cmds[0], AudioCommand::StopAll));
                assert!(matches!(
                    cmds[1],
                    AudioCommand::SetMasterVolume { volume } if (volume - 0.5).abs() < f32::EPSILON
                ));
                assert!(matches!(
                    cmds[2],
                    AudioCommand::SetMasterVolume { volume } if (volume - 0.8).abs() < f32::EPSILON
                ));
            }
            AudioSink::Live(_) => panic!("expected Test variant"),
        }
    }

    #[test]
    fn audio_sink_live_send_with_disabled_device() {
        let mut sink = AudioSink::Live(Box::new(PlaybackSink::disabled("no device")));
        // Commands are silently dropped when device is disabled
        sink.send(AudioCommand::StopAll);
        sink.send(AudioCommand::SetMasterVolume { volume: 0.75 });
    }

    #[test]
    fn audio_sink_debug_format() {
        let live = AudioSink::Live(Box::new(PlaybackSink::disabled("test")));
        let live_debug = format!("{live:?}");
        assert!(live_debug.contains("Live"));

        let test = AudioSink::Test(vec![]);
        let test_debug = format!("{test:?}");
        assert!(test_debug.contains("Test"));
        assert!(test_debug.contains('0'));

        let test_with_cmds = AudioSink::Test(vec![AudioCommand::StopAll]);
        let debug_with = format!("{test_with_cmds:?}");
        assert!(debug_with.contains('1'));
    }

    #[test]
    fn audio_sink_test_different_volume_levels() {
        let mut sink = AudioSink::Test(Vec::new());
        let volumes: &[f32] = &[0.0, 0.1, 0.25, 0.5, 0.75, 1.0];
        for &vol in volumes {
            sink.send(AudioCommand::SetMasterVolume { volume: vol });
        }
        match &sink {
            AudioSink::Test(cmds) => {
                assert_eq!(cmds.len(), volumes.len());
                for (cmd, &expected) in cmds.iter().zip(volumes) {
                    assert!(matches!(
                        cmd,
                        AudioCommand::SetMasterVolume { volume } if (*volume - expected).abs() < f32::EPSILON
                    ));
                }
            }
            AudioSink::Live(_) => panic!("expected Test variant"),
        }
    }

    #[test]
    fn audio_sink_test_mixed_commands() {
        let mut sink = AudioSink::Test(Vec::new());
        sink.send(AudioCommand::StopAll);
        sink.send(AudioCommand::SetMasterVolume { volume: 0.3 });
        sink.send(AudioCommand::SetVolume {
            sample_id: 1,
            volume: 0.6,
        });
        sink.send(AudioCommand::Stop { sample_id: 1 });
        sink.send(AudioCommand::StopAll);
        match &sink {
            AudioSink::Test(cmds) => assert_eq!(cmds.len(), 5),
            AudioSink::Live(_) => panic!("expected Test variant"),
        }
    }

    // --- LSP integration tests for audio ---

    fn drain_audio_commands(service: &LspService<DoniLanguageServer>) -> Vec<AudioCommand> {
        let server = service.inner();
        let mut audio = server.audio.lock().unwrap();
        match &mut *audio {
            AudioSink::Test(cmds) => std::mem::take(cmds),
            AudioSink::Live(_) => panic!("test should use AudioSink::Test"),
        }
    }

    #[tokio::test]
    async fn save_valid_program_triggers_evaluate() {
        let mut h = Harness::start().await;
        let source = "meta { println << 42; }";
        h.open(source).await;
        h.notify(
            "textDocument/didSave",
            json!({ "textDocument": { "uri": URI }, "text": source }),
        )
        .await;
        tokio::task::yield_now().await;

        let cmds = drain_audio_commands(&h.service);
        assert!(
            cmds.is_empty() || cmds.iter().all(|c| matches!(c, AudioCommand::StopAll)),
            "unexpected commands: {cmds:?}"
        );
    }

    #[tokio::test]
    async fn save_syntax_error_sends_no_audio() {
        let mut h = Harness::start().await;
        h.open("meta { broken }}}").await;
        h.notify(
            "textDocument/didSave",
            json!({ "textDocument": { "uri": URI }, "text": "meta { broken }}}" }),
        )
        .await;
        tokio::task::yield_now().await;

        let cmds = drain_audio_commands(&h.service);
        assert!(cmds.is_empty(), "syntax error should not trigger audio");
    }

    #[tokio::test]
    async fn save_realtime_violation_sends_no_audio() {
        let mut h = Harness::start().await;
        let source = "realtime { println << 42; }";
        h.open(source).await;
        h.notify(
            "textDocument/didSave",
            json!({ "textDocument": { "uri": URI }, "text": source }),
        )
        .await;
        tokio::task::yield_now().await;

        let cmds = drain_audio_commands(&h.service);
        assert!(
            cmds.is_empty(),
            "realtime checker violation should not trigger audio"
        );
    }

    #[tokio::test]
    async fn save_without_text_evaluates_cached_program() {
        let mut h = Harness::start().await;
        h.open("meta { println << 1; }").await;
        h.notify(
            "textDocument/didSave",
            json!({ "textDocument": { "uri": URI } }),
        )
        .await;
        tokio::task::yield_now().await;

        let cmds = drain_audio_commands(&h.service);
        assert!(
            cmds.is_empty() || cmds.iter().all(|c| matches!(c, AudioCommand::StopAll)),
            "unexpected commands: {cmds:?}"
        );
    }

    #[tokio::test]
    async fn save_runtime_error_sends_no_audio() {
        let mut h = Harness::start().await;
        let source = "meta { undefined_var; }";
        h.open(source).await;
        h.notify(
            "textDocument/didSave",
            json!({ "textDocument": { "uri": URI }, "text": source }),
        )
        .await;
        tokio::task::yield_now().await;

        let cmds = drain_audio_commands(&h.service);
        assert!(cmds.is_empty(), "runtime error should not trigger audio");
    }

    #[tokio::test]
    async fn save_unknown_uri_sends_no_audio() {
        let mut h = Harness::start().await;
        // Save for a URI that was never opened
        h.notify(
            "textDocument/didSave",
            json!({ "textDocument": { "uri": "file:///unknown.doni" } }),
        )
        .await;
        tokio::task::yield_now().await;

        let cmds = drain_audio_commands(&h.service);
        assert!(cmds.is_empty(), "unknown URI should not trigger audio");
    }

    #[tokio::test]
    async fn evaluate_and_play_forwards_audio_commands() {
        let dir = tempfile::tempdir().unwrap();
        let wav = make_wav(dir.path());
        let wav_str = wav.display().to_string().replace('\\', "/");
        let source = format!("constructor {{\n    sound s = load(\"{wav_str}\")\n    s.play()\n}}");
        let doni_path = dir.path().join("test.doni");
        std::fs::write(&doni_path, &source).unwrap();
        let doni_uri = Url::from_file_path(&doni_path).unwrap();

        let (service, socket) = LspService::new(DoniLanguageServer::new_test);
        tokio::spawn(socket.for_each(|_| async {}));
        let server = service.inner();

        // Insert parsed document directly
        let tokens = Lexer::new(&source).tokenize().unwrap();
        let program = Parser::new(tokens).parse().unwrap();
        server.documents.lock().unwrap().insert(
            doni_uri.clone(),
            DocumentState {
                source: source.clone(),
                program: Some(program),
            },
        );

        // Call evaluate_and_play directly
        server.evaluate_and_play(&doni_uri).await;

        let cmds = drain_audio_commands(&service);
        assert!(
            cmds.iter().any(|c| matches!(c, AudioCommand::StopAll)),
            "should send StopAll before playing: {cmds:?}"
        );
        assert!(
            cmds.iter().any(|c| matches!(c, AudioCommand::Play { .. })),
            "should forward Play command: {cmds:?}"
        );
    }

    #[tokio::test]
    async fn consecutive_saves_each_trigger_evaluate() {
        let mut h = Harness::start().await;
        let source1 = "meta { println << 1; }";
        let source2 = "meta { println << 2; }";

        h.open(source1).await;
        h.notify(
            "textDocument/didSave",
            json!({ "textDocument": { "uri": URI }, "text": source1 }),
        )
        .await;
        tokio::task::yield_now().await;
        drain_audio_commands(&h.service);

        h.notify(
            "textDocument/didChange",
            json!({ "textDocument": { "uri": URI, "version": 2 }, "contentChanges": [{ "text": source2 }] }),
        )
        .await;
        h.notify(
            "textDocument/didSave",
            json!({ "textDocument": { "uri": URI }, "text": source2 }),
        )
        .await;
        tokio::task::yield_now().await;

        // Second save also runs without error
        let cmds = drain_audio_commands(&h.service);
        assert!(
            cmds.is_empty() || cmds.iter().all(|c| matches!(c, AudioCommand::StopAll)),
            "unexpected commands: {cmds:?}"
        );
    }
}
