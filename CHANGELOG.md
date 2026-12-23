# Changelog

JT- follows [Semantic Versioning](https://semver.org/). The version is the one `jtminus --version` prints.

## 1.0.0 - 23 December 2026

First stable release.

A program that runs on 1.0.0 keeps the same result on every later 1.x release. A change that would alter that result waits for 2.0.0. New syntax, new standard-library calls, and new commands may land in a 1.x release when existing programs keep working.

### Language

- Seal spelling: `task`, `hold`, `redo`, `ask`, `repeat`, `each`, `form`, `choice`, `pick`, and `note`.
- Types: `whole`, `real`, `flag`, `text`, `bytes`, `none`, lists, sets, tables, `maybe`, `outcome`, and `pair`.
- Promises, generics, modules, custom errors, and copied values.
- Call depth is 64 frames.

### Runtime and tools

- Bytecode VM, with the tree walk as the reference.
- `jtminus` runs, checks, tests, formats, lints, documents, and debugs a file. It also starts a REPL, a playground, and a language server.
- Standard library for files, text, JSON, HTTP, databases, and a hosted model client.
- `examples/selfhost.jtm` is a JT- compiler for a documented subset. The Rust engine stays the reference for the full language.

### Platforms

- CI checks format, clippy, and tests on Linux, macOS, and Windows.
- Release builds cover macOS, Linux, and Windows. macOS builds are not signed or notarized.
