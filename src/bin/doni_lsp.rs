//! Standalone binary for the Doni language server.
//!
//! Reads JSON-RPC messages from stdin, writes responses to stdout.
//! Editors launch this process when a `.doni` file is opened.

use doni::lsp::server::DoniLanguageServer;
use tower_lsp::{LspService, Server};

#[tokio::main(flavor = "current_thread")]
#[allow(clippy::print_stderr)]
async fn main() {
    let stdin = tokio::io::stdin();
    let stdout = tokio::io::stdout();

    let (service, socket) = LspService::new(DoniLanguageServer::new);
    Server::new(stdin, stdout, socket).serve(service).await;
}
