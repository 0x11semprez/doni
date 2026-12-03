// Starts doni-lsp for .doni files. The server provides diagnostics,
// completion, hover, go to definition, formatting, and semantic tokens that
// color code by the thread it runs on.

const vscode = require("vscode");
const { LanguageClient } = require("vscode-languageclient/node");

let client;

function activate(context) {
  const command = vscode.workspace.getConfiguration("doni").get("lsp.path", "doni-lsp");
  client = new LanguageClient(
    "doni",
    "Doni",
    { command },
    { documentSelector: [{ scheme: "file", language: "doni" }] }
  );
  context.subscriptions.push(client);
  return client.start();
}

function deactivate() {
  return client ? client.stop() : undefined;
}

module.exports = { activate, deactivate };
