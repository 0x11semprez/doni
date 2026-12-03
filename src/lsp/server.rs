use std::collections::HashMap;
use std::sync::Mutex;

use tower_lsp::jsonrpc::Result;
use tower_lsp::lsp_types::{
    CompletionOptions, CompletionParams, CompletionResponse, DidChangeTextDocumentParams,
    DidOpenTextDocumentParams, DidSaveTextDocumentParams, DocumentFormattingParams,
    GotoDefinitionParams, GotoDefinitionResponse, Hover, HoverContents, HoverParams,
    HoverProviderCapability, InitializeParams, InitializeResult, InitializedParams, Location,
    MarkupContent, MarkupKind, MessageType, OneOf, Position, Range, ServerCapabilities,
    TextDocumentSyncCapability, TextDocumentSyncKind, TextEdit, Url,
};
use tower_lsp::{Client, LanguageServer};

use crate::lexer::Lexer;
use crate::parser::ast::Program;
use crate::parser::parse::Parser;

use super::completions;
use super::diagnostics;

struct DocumentState {
    source: String,
    program: Option<Program>,
}

#[derive(Debug)]
pub struct DoniLanguageServer {
    client: Client,
    documents: Mutex<HashMap<Url, DocumentState>>,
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

        if let Ok(mut docs) = self.documents.lock() {
            docs.insert(
                uri.clone(),
                DocumentState {
                    source: text,
                    program,
                },
            );
        }

        self.client.publish_diagnostics(uri, diags, None).await;
    }
}

#[tower_lsp::async_trait]
#[allow(clippy::future_not_send)]
impl LanguageServer for DoniLanguageServer {
    async fn initialize(&self, _: InitializeParams) -> Result<InitializeResult> {
        Ok(InitializeResult {
            capabilities: ServerCapabilities {
                text_document_sync: Some(TextDocumentSyncCapability::Kind(
                    TextDocumentSyncKind::FULL,
                )),
                completion_provider: Some(CompletionOptions {
                    trigger_characters: Some(vec![".".to_string(), ":".to_string()]),
                    ..CompletionOptions::default()
                }),
                hover_provider: Some(HoverProviderCapability::Simple(true)),
                definition_provider: Some(OneOf::Left(true)),
                document_formatting_provider: Some(OneOf::Left(true)),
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
            self.analyze_document(uri, text).await;
        }
    }

    async fn completion(&self, params: CompletionParams) -> Result<Option<CompletionResponse>> {
        let uri = &params.text_document_position.text_document.uri;
        let program = self
            .documents
            .lock()
            .ok()
            .and_then(|docs| docs.get(uri).and_then(|d| d.program.clone()));
        let items = completions::build_completions(program.as_ref());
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
        assert!(edits.is_empty());
    }

    #[test]
    fn formatting_skips_unlexable_source() {
        assert!(formatting_edits("meta { 1 - 2 }").is_none());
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
}
