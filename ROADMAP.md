# JT- roadmap

JT- is a general-purpose language: readable enough to learn from, and complete enough for real programs. Completeness means types, functions, control flow, modules, error handling, collections, strings, file I/O, a useful standard library, a REPL, and tooling to run files and tests. The sections below separate what the interpreter already does from what is still to build. `README.md` states the same goal for readers. `SPEC.md` describes only the language that runs today.

## Done

- [x] M0.1 — Tree-walk core: literals, operators, `let`, assignment, blocks, `if`, `while`, functions, `return`, `print`, name resolution, diagnostics, REPL.
- [x] M0.2 — Static types and core data: `int`, `float`, `bool`, `str`, `unit`, arrays, function types, local inference, `for`, `break`, `continue`, string index/slice/interpolation, array literals and index assignment.
- [x] M0.3 — Structs, enums, and pattern matching. `struct` fields and methods, `enum` payloads, `Option<T>`, `Result<T, E>`, exhaustive `match` with guards, and `?`.
- [x] M0.4 — Closures, generics, and modules. Anonymous `fn` values capture by value, functions and algebraic types take type parameters, and `import` loads a file once and rejects cycles.
- [x] M0.5 — A first standard library. `len`, `abs`, `min`, `max`, `push`, `str`, `int`, and `assert` sit beside `print`. `examples/sieve.jtm` finds primes.
- [x] Teaching errors. Every diagnostic keeps its reason and adds a `help:` line with one concrete fix. A type parameter is printed by its name, so `x + 1` inside `task bad <T> (x: T)` says `cannot add T and whole`.
- [x] Files. `read`, `write`, and `lines` return `Result`. A missing file is `Err`, which a program can `match`. `examples/files.jtm` reads `examples/math.jtm`.
- [x] Strings and maps. `split`, `join`, `contains`, `trim`, and `Map<K, V>` with `map`, `insert`, `get`, and `keys`. `examples/words.jtm` counts words.
- [x] Tooling commands. `jtminus check` type-checks a file and its imports without running them. `jtminus test` runs every `fn test_...()` and continues after a failure. `jtminus fmt` rewrites a file in a stable layout and keeps `//` comments. `examples/tests.jtm` is a small suite.
- [x] Bytecode VM. `jtminus run`, the REPL, and `jtminus test` execute compiled bytecode. Differential tests compare it with the tree walk on every example and on the 64-frame limit.
- [x] Language server. `jtminus lsp` speaks JSON-RPC on standard input. It publishes the diagnostics from `jtminus check`, including the `help:` line, and answers hover on an error.
- [x] A hosted language. `examples/tiny.jtm` interprets numbers, `+ - * /`, parentheses, names, `let`, and `//` comments. Names are a `Map`. `examples/tiny_run.jtm` reads `examples/sample.tiny` and prints `64`. `jtminus test examples/tiny.jtm` runs the suite.
- [x] Install without Rust. `install.sh` checks `SHA256SUMS` and installs to `/usr/local/bin` or `~/.local/bin`. A version tag builds macOS arm64, macOS x86_64, Linux x86_64, Linux arm64, and Windows x86_64. `Formula/jtminus.rb` is the Homebrew tap. `jtminus --version`, `jtminus update`, and `jtminus uninstall` are commands. `LICENSE` is MIT. `.github/workflows/ci.yml` checks format, clippy, and tests on Linux, macOS, and Windows.
- [x] Everyday language. A task name and a method are values. A closure may take type parameters. Text compares with `<`, `<=`, `>`, and `>=`. `table[key: value]` is a literal, and `each` walks a table's keys. `open "pkg"` loads `pkg.jtm` or `pkg/mod.jtm`, and calls check opened parameter types. `jtminus lsp` completes names, jumps to definitions, and highlights tokens.
- [x] Seal, chosen on 17 December 2026. The surface is `task`, `hold`, `ask`, `each`, `form`, `choice`, `pick`, and `note`. `SPEC.md` describes that spelling. A file that marks a name `shared` publishes only its shared names. `sharing` narrows one `open`.
- [x] Core language. `promise` and `fulfill` name shared behaviour. `task present <T: Show>` requires that promise. `each` walks a form that fulfills `Next`. `pair[a, b]` is a two-value product. `error` and `fail` name a custom failure. `examples/promises.jtm` runs all four.
- [x] Standard library. Strings, lists, tables, sets, bytes, files, paths, arguments, standard input, processes, logging, tests, patterns, CSV, encodings, SHA-256, and gzip. `examples/tool.jtm` reads arguments and standard input, walks files, logs, and has tests. `examples/library.jtm` prints a short tour.
- [x] Tooling. `jtminus new` creates a project, `jtminus add` records a local package, `open` loads that package, `jtminus build`, `fmt`, `lint`, `test`, and `doc` cover the edit loop, `jtminus debug` traces calls, `jtminus playground` runs a program in the browser, and `editors/vscode` starts the language server for completion and go to definition.
- [x] Performance. `jtminus bench` runs in CI, the bytecode VM no longer copies each instruction, values stay copied, the execution choice is the bytecode VM rather than a JIT or native code, and the interpreter builds for `wasm32-wasip1`. `docs/PERFORMANCE.md` records the comparison.
- [x] Learner experience. Errors carry codes, `jtminus explain` prints the catalog, a file can report more than one error, unused bindings are warnings, `JTMINUS_BEGINNER` adds the explanation, and `docs/BOOK.md`, `docs/REFERENCE.md`, `docs/GALLERY.md`, `docs/PROJECTS.md`, `docs/MIGRATION.md`, and `exercises/` are in the tree.
- [x] Apps. JSON, TCP, TLS, HTTP, streaming, WebSockets, SQLite, Postgres, a hosted-model client, and `examples/chat.jtm`. The graphical interface is a served page. `Dockerfile` builds the interpreter.
- [x] Self-host. `examples/selfhost.jtm` lexes, parses, checks, compiles, and runs a JT- subset. The CLI compares that compiler with the Rust engine on `arithmetic.jtm`, `fibonacci.jtm`, `loops.jtm`, and `arrays.jtm`. Running the compiler on its own source prints `42` twice, and a second run prints the same text. The Rust bytecode VM stays the reference engine.
- [x] Ecosystem and 1.0. The version is 1.0.0. `CHANGELOG.md` records the release and the stability promise. `SPEC.md` describes the language. `CONTRIBUTING.md` is the change guide. `LICENSE` is MIT. CI checks Linux, macOS, and Windows.

That is a typed language with files, strings, maps, tests, formatting, a bytecode runtime, an editor connection, a second language written in JT-, a compiler written in JT-, and a 1.0 stability promise. macOS builds are not signed or notarized.

## Still to build

The 1.0 language is in this repository. Later work can add a signed macOS build, a native window toolkit, and a compiler that covers the full language. Those are outside 1.0.

## Design decisions

- The pipeline is parse, resolve names, type-check, then execute. `TypeChecker` is the type-checking seam. `Backend` is the execution seam: the tree-walk interpreter is the reference, and the bytecode VM matches it.
- Names are resolved to slots before types are checked. Inference is local and monomorphic: unannotated `hold` bindings and parameters take their type from the expressions that use them. `show` and `text` accept any type.
- Values are copied, including captures. The type checker does not track borrows or lifetimes. A named function and a bound method are values. A built-in is not.
- Diagnostics carry a byte span, a source line with carets, and a `help:` sentence. Runtime failures stay structured (`division by zero`, overflow, index bounds, call-stack overflow, `assertion failed`, `invalid integer`) and use the same renderer.
- Existing tests stay. A program that used to fail at run time with a type error fails at type-check time instead, and the test must still require that message and a span.
- Integer ranges `start..end` exist so `each` has a useful iterator. They are exclusive at the end. Lists and text are also iterable.
- One operand of a numeric operator may be an integer when the other is a float. The integer is promoted and the result is a float. No other implicit conversions.
- Call depth is 64 frames because the tree walk uses the native stack. A VM must enforce the same limit.
- The standard library is part of the language. Programs should be able to handle files, strings, and maps without a helper written in another language.
- `open` looks beside the opening file, then at a package named in the nearest `jt.pkg`. Cycles are errors. A file runs once.

## Grammar

The current grammar is Seal. `SPEC.md` is the full description. The shape a learner meets first:

```
program  = { task | form | choice | error | promise | fulfill | open } { sentence }
task     = "task" name [ "<" name [":" promise] ">" ] "(" [param {"," param}] ")" [type] "." body "." name
hold     = "hold" name [":" type] "=" expr "."
ask      = "ask" expr "." body [ "else" "." body ] ".ask"
repeat   = "repeat" "while" expr "." body ".repeat"
each     = "each" name "in" expr "." body ".each"
form     = "form" name "." { "slot" name ":" type "." | method } "." name
choice   = "choice" name "." { "arm" name [ "of" type ] "." } "." name
pick     = "pick" expr "." { "case" pattern [ "when" expr ] "." body } ".pick"
open     = "open" text [ "sharing" name {"," name} ] "."
type     = "whole" | "real" | "flag" | "text" | "none"
         | "list" "of" type | "table" "of" type "to" type
         | "maybe" "of" type | "outcome" "of" type "," type
         | "pair" "of" type "," type
         | "set" "of" type
         | "task" "(" [type {"," type}] ")" type
```

`skip.` and `leave.` belong inside `repeat` and `each`. `yield` leaves a task. `fail expr.` leaves a task with `stuck of expr`. `or back` leaves a task early from `miss` or `stuck`. `show expr.` prints. Comments start with `note`.

`promise Show.` lists tasks. `fulfill Show for Point.` supplies them. `T: Show` requires the promise. A form that fulfills `Next` can be the subject of `each`. `pair[left, right]` reads `'s first` and `'s second`. `error Name.` is a choice meant for the failure side of an outcome.

`maybe of T` is `got of value` or `miss`. `outcome of T, E` is `done of value` or `stuck of value`. `pick` is exhaustive. A method takes `self` by value. `redo value's field = expr` updates a field.

A closure is `task (params) type.` body `.task`. It copies every outer binding it reads. `task id <T> (x: T) T.` and `form Box <T>.` / `choice List <T>.` are generic. `open "other.jtm".` loads that file relative to the opener, runs it once, and publishes its names. Opening a file already on the load stack is `import cycle`.

`len`, `abs`, `min`, `max`, `push`, `text`, `whole`, and `assert` sit beside `show`. `push` returns a new list. `whole` truncates a real toward zero and parses decimal text. `examples/sieve.jtm` builds the primes below 30 with those operations.

## Known limitations

These are the present gaps. The build order is in "Still to build".

- `shared` is the visibility rule. `or back` only unwraps `maybe` and `outcome`. A promise method is a call, `value's show()`, not a task value.
- `jtminus run` uses the bytecode VM. The tree walk stays in the tests that compare the two. `jtminus lsp` completes names, jumps to definitions in the same file, and highlights Seal tokens. `jtminus fmt` keeps `note` comments that sit outside strings and reprints the rest in a stable layout.
- A form field is resolved from the value's known shape. Annotate a `hold` when the value comes back from `outcome`, as `examples/tiny.jtm` does with `hold step: Step`.
- The Rust bytecode VM is the reference engine. `examples/selfhost.jtm` compiles a documented subset. `examples/tiny.jtm` is a separate interpreter that the Rust crates run.
- A chunk that prints and then fails still prints. Bindings from that chunk are discarded.
- The REPL prints `> ` before each read, including once more when input ends.
