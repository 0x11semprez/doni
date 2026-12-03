use std::collections::HashMap;
use std::sync::Mutex;

use tower_lsp::jsonrpc::Result;
use tower_lsp::lsp_types::{
    CompletionOptions, CompletionParams, CompletionResponse, DidChangeTextDocumentParams,
    DidOpenTextDocumentParams, DidSaveTextDocumentParams, GotoDefinitionParams,
    GotoDefinitionResponse, Hover, HoverContents, HoverParams, HoverProviderCapability,
    InitializeParams, InitializeResult, InitializedParams, Location, MarkupContent, MarkupKind,
    MessageType, OneOf, Position, Range, ServerCapabilities, TextDocumentSyncCapability,
    TextDocumentSyncKind, Url,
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
    fn server_struct_is_debug() {
        fn assert_debug<T: std::fmt::Debug>() {}
        assert_debug::<DoniLanguageServer>();
    }
}
