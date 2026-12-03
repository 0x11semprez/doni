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
