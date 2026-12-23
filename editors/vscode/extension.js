const vscode = require("vscode");
const { spawn } = require("child_process");

function activate(context) {
  const client = new JtminusClient();
  client.start();
  context.subscriptions.push({ dispose: () => client.stop() });
}

function deactivate() {}

class JtminusClient {
  start() {
    this.child = spawn("jtminus", ["lsp"], { stdio: ["pipe", "pipe", "inherit"] });
    this.buffer = Buffer.alloc(0);
    this.pending = new Map();
    this.nextId = 1;
    this.child.stdout.on("data", (chunk) => this.onData(chunk));
    this.request("initialize", { capabilities: {} }).then(() => {
      this.notify("initialized", {});
    });
    vscode.workspace.onDidOpenTextDocument((doc) => this.open(doc));
    vscode.workspace.onDidChangeTextDocument((event) => this.change(event.document));
    vscode.workspace.textDocuments.forEach((doc) => this.open(doc));
    vscode.languages.registerCompletionItemProvider("jtminus", {
      provideCompletionItems: async (doc, position) => {
        const result = await this.request("textDocument/completion", {
          textDocument: { uri: doc.uri.toString() },
          position: { line: position.line, character: position.character },
        });
        const items = Array.isArray(result) ? result : [];
        return items.map((item) => new vscode.CompletionItem(item.label));
      },
    });
    vscode.languages.registerDefinitionProvider("jtminus", {
      provideDefinition: async (doc, position) => {
        const result = await this.request("textDocument/definition", {
          textDocument: { uri: doc.uri.toString() },
          position: { line: position.line, character: position.character },
        });
        if (!result || !result.range) {
          return null;
        }
        const range = result.range;
        return new vscode.Location(
          doc.uri,
          new vscode.Range(
            range.start.line,
            range.start.character,
            range.end.line,
            range.end.character,
          ),
        );
      },
    });
  }

  open(doc) {
    if (doc.languageId !== "jtminus") {
      return;
    }
    this.notify("textDocument/didOpen", {
      textDocument: {
        uri: doc.uri.toString(),
        languageId: "jtminus",
        version: doc.version,
        text: doc.getText(),
      },
    });
  }

  change(doc) {
    if (doc.languageId !== "jtminus") {
      return;
    }
    this.notify("textDocument/didChange", {
      textDocument: { uri: doc.uri.toString(), version: doc.version },
      contentChanges: [{ text: doc.getText() }],
    });
  }

  request(method, params) {
    const id = this.nextId++;
    this.send({ jsonrpc: "2.0", id, method, params });
    return new Promise((resolve) => this.pending.set(id, resolve));
  }

  notify(method, params) {
    this.send({ jsonrpc: "2.0", method, params });
  }

  send(message) {
    const body = JSON.stringify(message);
    this.child.stdin.write(`Content-Length: ${Buffer.byteLength(body)}\r\n\r\n${body}`);
  }

  onData(chunk) {
    this.buffer = Buffer.concat([this.buffer, chunk]);
    while (true) {
      const split = this.buffer.indexOf("\r\n\r\n");
      if (split < 0) {
        return;
      }
      const header = this.buffer.slice(0, split).toString();
      const match = /Content-Length: (\d+)/.exec(header);
      if (!match) {
        return;
      }
      const length = Number(match[1]);
      const start = split + 4;
      if (this.buffer.length < start + length) {
        return;
      }
      const body = this.buffer.slice(start, start + length).toString();
      this.buffer = this.buffer.slice(start + length);
      const message = JSON.parse(body);
      if (message.id && this.pending.has(message.id)) {
        this.pending.get(message.id)(message.result);
        this.pending.delete(message.id);
      } else if (message.method === "textDocument/publishDiagnostics") {
        const uri = vscode.Uri.parse(message.params.uri);
        const diagnostics = (message.params.diagnostics || []).map((item) => {
          const range = new vscode.Range(
            item.range.start.line,
            item.range.start.character,
            item.range.end.line,
            item.range.end.character,
          );
          return new vscode.Diagnostic(range, item.message);
        });
        if (!this.collection) {
          this.collection = vscode.languages.createDiagnosticCollection("jtminus");
        }
        this.collection.set(uri, diagnostics);
      }
    }
  }

  stop() {
    if (this.child) {
      this.child.kill();
    }
  }
}

module.exports = { activate, deactivate };
