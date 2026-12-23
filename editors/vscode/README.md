# JT- for VS Code

This extension starts `jtminus lsp` and connects `.jtm` files to it. Completion, go to definition, hover, and diagnostics come from that server.

1. Install `jtminus` so the `jtminus` command is on your PATH.
2. In VS Code, run **Extensions: Install from Location** and choose this `editors/vscode` folder.
3. Open a `.jtm` file. Type a name and use completion, or jump to its definition.

The server reads the open buffer. Save the file before you run `jtminus run`.
