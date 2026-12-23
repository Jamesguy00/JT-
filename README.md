# JT-

JT- is a general-purpose programming language. A learner should be able to read a program and understand an error the first time they see it. A programmer should be able to write real programs in JT- alone: typed functions, collections, strings, files, errors, modules, a REPL, and a way to run files and tests.

## Getting started

Install `jtminus` with one command. Rust is not required.

```bash
curl -fsSL https://raw.githubusercontent.com/Jamesguy00/JT-/main/install.sh | sh
```

Save this as `hello.jtm`:

```jtm
show "hello".
```

Run it:

```bash
jtminus run hello.jtm
```

Start the REPL:

```bash
jtminus
```

The prompt is `> `. With no arguments, `jtminus` reads one entry at a time and prints a value that is not `none`.

Check the installed build:

```bash
jtminus --version
```

The installer downloads a release binary for macOS arm64, macOS x86_64, Linux x86_64, or Linux arm64, checks `SHA256SUMS`, and copies `jtminus` to `/usr/local/bin` when that directory is writable. Otherwise it uses `~/.local/bin` and prints the `export PATH=...` line to add. Pin a release with `JTMINUS_TAG=v1.0.0`. Install again, or run `jtminus update`, to move to a newer release.

```bash
jtminus update
jtminus uninstall
```

`jtminus uninstall` removes the binary when it is `~/.local/bin/jtminus` or `/usr/local/bin/jtminus`. From any other path it prints the `rm` command and leaves the file in place. The same two `rm` commands are the manual uninstall.

Windows builds are on the release page as `jtminus-<tag>-x86_64-pc-windows-msvc.tar.gz`, which contains `jtminus.exe`. macOS Gatekeeper can still warn until a release is signed with an Apple certificate. That certificate is not in this repository.

### Homebrew

```bash
brew tap Jamesguy00/JT- https://github.com/Jamesguy00/JT-
brew install jtminus
```

The formula is `Formula/jtminus.rb`. It points at the same release tarballs. `sha256` lines match `SHA256SUMS` after the release workflow records them.

### From source

From a clone of this repository:

```bash
cargo install --path crates/jtminus-cli
```

That builds the `jtminus` binary and installs it with Cargo. Use it on a machine that has no published build, or before the first release tag exists.

The one-line installer and Homebrew download assets from a GitHub Release. Those assets exist after this branch is on `main` and a version tag such as `v1.0.0` has been pushed. The tag starts `.github/workflows/release.yml`, which builds macOS arm64, macOS x86_64, Linux x86_64, Linux arm64, and Windows x86_64, uploads the tarballs and `SHA256SUMS`, and records the checksums in `Formula/jtminus.rb` on `main`. `.github/workflows/ci.yml` runs `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, and `cargo test` on Linux, macOS, and Windows. This repository is MIT licensed. See `LICENSE`. `CHANGELOG.md` records releases. `CONTRIBUTING.md` is the change guide. A program that runs on 1.0.0 keeps the same result on every later 1.x release.

`SPEC.md` describes what runs today. `ROADMAP.md` lists what is done and what is still to build.

## Goal

- **Readable syntax.** Programs use Seal: `task`, `hold`, `ask`, `each`, `form`, and `pick`. A sentence ends with `.` and a block ends with `.name`. Types may be written down, and short programs can leave them to inference.
- **Errors that teach.** A message names the line, says what went wrong, and suggests a concrete fix.
- **A complete toolbox.** Types, functions, control flow, modules, error handling, collections, strings, file I/O, a standard library, a REPL, and commands for running files and tests.
- **Check first, then run.** Type errors are reported before a program runs. Values are copied. The type checker tracks types, not borrows or lifetimes.

## What works today

- Types: `whole`, `real`, `flag`, `text`, `bytes`, `none`, lists, sets, task types, forms, choices, `maybe of T`, `outcome of T, E`, `pair of A, B`, and generic tasks, forms, and choices. `promise` / `fulfill` and `T: Show` share behaviour. `each` walks a form that fulfills `Next`. `error` and `fail` name a custom failure.
- Control flow: `ask`, `repeat`, `each`, `skip`, `leave`, exhaustive `pick`, and `or back`.
- Tasks, methods, and closures that capture by value. A task name and a bound method are values. A closure may take type parameters, as in `task <T> (x: T) T.` ... `.task`.
- `open "file.jtm".`, loaded once, with cycles rejected. A path without an extension also loads `name.jtm` or `name/mod.jtm`. A bare name can also load a package named in `jt.pkg`. Calls check the opened parameter types. A file that marks any name `shared` publishes only those names. `sharing` narrows one `open`.
- Built-ins cover strings, lists, tables, sets, bytes, files, paths, arguments, standard input, processes, logging, tests, patterns, CSV, encodings, SHA-256, gzip, JSON, TCP, TLS, HTTP, WebSockets, SQLite, and Postgres. `SPEC.md` lists each call. File failures are `outcome` values. `table of K to V` keeps keys in insertion order. `set[a, b]` is a set. Text compares with `<`, `<=`, `>`, and `>=`.
- `examples/apps.jtm` stores a row in SQLite. `examples/chat.jtm` serves a chat page. With `JTMINUS_MODEL_URL` set, a reply comes from that hosted model.
- `examples/tool.jtm` is a command-line tool written in JT-. It reads arguments and standard input, walks files, logs, and has tests. `examples/library.jtm` prints a short library tour.
- `jtminus run file.jtm`, `jtminus check`, `jtminus test`, `jtminus fmt`, `jtminus lint`, `jtminus doc`, `jtminus debug`, `jtminus new`, `jtminus add`, `jtminus build`, `jtminus playground`, and `jtminus lsp`. A REPL starts when `jtminus` is given no arguments. `jtminus test` runs every `task test_...` and keeps going after a failure. `jtminus lsp` publishes those same diagnostics, answers a hover on an error, completes names in scope, jumps to a definition, and highlights Seal tokens. The VS Code extension is `editors/vscode`.
- A bytecode VM runs programs. It agrees with the tree-walk interpreter, including the 64-frame call limit. `jtminus bench` times that VM against the tree walk. The interpreter also builds for `wasm32-wasip1`. `docs/PERFORMANCE.md` records the comparison.
- Diagnostics that show the file, line, column, the source line, and a `help:` line with one way to fix the error. Type parameters appear by name.
- `examples/tiny.jtm`, an interpreter for a small expression language, written in JT-. Names live in a map, source can come from a file, and `jtminus test examples/tiny.jtm` checks the suite. `jtminus run examples/tiny_run.jtm` prints `64`.

## Still to build

These are the gaps between this implementation and a language you would reach for the way you reach for Python or Rust. The order is the build order.

1. **Phase 7. Self-host the JT- compiler.** `examples/tiny.jtm` is a language that JT- runs. The compiler and virtual machine in this repository are still the Rust crates.
2. **Phase 8. A 1.0 release** with a stability promise, docs, and CI on macOS, Linux, and Windows.

The next piece of work is the self-hosted compiler in `ROADMAP.md`. Start with `docs/BOOK.md`.

## A first program

```jtm
task fib (n).
  ask n <= 1.
    n
  else.
    fib(n - 1) + fib(n - 2)
  .ask
.fib

show fib(10).
```

`examples/fibonacci.jtm` is that program. `examples/sieve.jtm` builds the primes below 30 with lists, `push`, and `len`. `examples/shapes.jtm`, `examples/result.jtm`, and `examples/option.jtm` show forms, choices, and `or back`. `examples/tiny.jtm` is a small language implemented in JT-, and `examples/sample.tiny` is a program in that hosted language. The hosted language still uses its own `let` and `//`. JT- itself does not.

## Commands

From a clone, Cargo runs the same binary while you work on JT-:

```bash
cargo run -p jtminus-cli -- run examples/arithmetic.jtm
cargo run -p jtminus-cli -- check examples/words.jtm
cargo run -p jtminus-cli -- test examples/tests.jtm
cargo run -p jtminus-cli -- fmt examples/tests.jtm
cargo run -p jtminus-cli -- lint examples/tests.jtm
cargo run -p jtminus-cli -- doc examples/fibonacci.jtm
cargo run -p jtminus-cli --release -- bench
cargo run -p jtminus-cli -- lsp
cargo run -p jtminus-cli -- test examples/tiny.jtm
cargo run -p jtminus-cli -- run examples/tiny_run.jtm
cargo run -p jtminus-cli --release -- run examples/selfhost.jtm -- arithmetic.jtm
cargo run -p jtminus-cli --release -- run examples/selfhost.jtm -- selfhost.jtm
cargo run -p jtminus-cli
```

With no arguments, `jtminus` starts a REPL. The prompt is `> `.

## Layout

| Crate | Role |
| --- | --- |
| `jtminus-syntax` | Spans, lexer, arena-backed AST, parser, diagnostics |
| `jtminus-resolve` | Names and the type checker |
| `jtminus-eval` | Bytecode VM and the tree-walk reference |
| `examples/selfhost.jtm` | JT- lexer, parser, checker, compiler, and VM |
| `jtminus-cli` | `jtminus` binary, REPL, and language server |

## Checks

```bash
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```
