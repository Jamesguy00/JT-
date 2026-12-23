# Decisions

Choices that later work should not reopen. Each one follows the recommendation in the roadmap: one `int` and one `float` for learners, traits when shared behaviour arrives, copying until a memory design is required, and no macros until a program needs them.

## Numbers

There is one 64-bit integer and one 64-bit float. On the page they are `whole` and `real`. Overflow of a `whole` is a runtime error. Mixed arithmetic promotes the integer and yields a `real`. `whole(value)` is the explicit conversion and truncates a real toward zero. `floor`, `ceil`, and `round` return `whole`. `sqrt`, `pow`, `sin`, `cos`, `log`, and `exp` return `real`. `pi()` and `e()` are the constants. A real result that is not finite is a runtime error, so a program does not see `NaN` or infinity.

## Mutability and memory

Assignment replaces a binding, an index, or a field. There is no separate `mut` keyword. Values are copied, including captures and function arguments, so two names do not share storage. The type checker does not track borrows or lifetimes. A value is dropped when nothing refers to its copy.

## Macros

The language has no macros and no attributes. A program says what it does in ordinary functions.

## Values and collections

A named task is a value of its task type. A generic task or a generic closure stays generic until a call or an expected `task(...) R` type fixes the type parameters. `value's method` is that task with the receiver already bound. Built-ins such as `show` are not values.

`<`, `<=`, `>`, and `>=` on text use Unicode scalar order.

A table literal is `table[key: value, ...]`. Pairs stay in source order. A repeated key keeps its first position and takes the later value. `table[]` is empty and needs a type annotation. `each name in table` binds each key in that order. Values are read with `get`.

## Imports

An import path is relative to the importing file. A path that names a file is that file. A path with no extension tries `path.jtm` and then `path/mod.jtm`. If those files are missing and the name has no slash, the nearest `jt.pkg` may name a dependency. The dependency path is relative to that `jt.pkg`, and the opened file is the dependency's `main` line, or `main.jtm`. Calls to imported functions check the parameter and return types from the imported signature.

## Surface syntax

On 17 December 2026 James chose **Seal**, the recommended direction in `docs/SYNTAX-PROPOSAL.md`. Ribbon and Toggle are not part of the language. A sentence ends with `.`. A block ends with `.name`, as in `.ask` or `.fib`. Comments start with `note`. Bindings use `hold` and `redo`. Tasks use `task` and `yield`. Conditions use `ask`. Loops use `repeat` and `each`, with `skip` and `leave`. Products are `form`s and sums are `choice`s. Matching is `pick` / `case`. Early return from `maybe` or `outcome` is `or back`. Fields use `'s`. Lists are `list[...]` and tables are `table[...]`. The flag values are `yes` and `no`. Types are `whole`, `real`, `flag`, `text`, `none`, `list of T`, `table of K to V`, `maybe of T`, and `outcome of T, E`. `shared` marks a name an opener can see. A file that marks at least one name publishes only those names. A file that marks none publishes every name it defines, so a small program does not have to think about exports. `sharing` narrows one `open` to a listed subset. Numbers, copying, and the lack of macros stay as written above.

## Promises

On 17 December 2026 the core language took the Seal proposal. Shared behaviour is a `promise` of task signatures and a `fulfill` that supplies those tasks for one form. A constraint is `T: Show`, or `T: Show + Next` when a type parameter needs several. The compiler does not monomorphize: one task body serves every instantiation, and a promise call is dispatched from the value's form name. Iteration is the promise `Next`, whose `next` task returns `maybe of pair of T, Self`, so a copied cursor can hand back the next one. `pair of A, B` and `pair[a, b]` are the two-value product, read with `'s first` and `'s second`. A custom failure is `error Name.`, which is a choice, and `fail expr.` returns `stuck of expr`. `fail` does not require the failure type to be an `error`, because file tasks already return `outcome of text, text`.

## Standard library

Library names are English verbs, the same style as `split`, `join`, and `read`. Seal stays in the keywords and the sentences. A user binding may hide a built-in name. `bytes` and `set of T` are types. A set literal is `set[a, b]`. Lists stand in for stacks, queues, deques, and heaps: `push` and `pop` are the stack, `enqueue` and `dequeue` are the queue, and `heap_push` and `heap_pop` keep a binary heap in a list. Time zones are UTC and fixed offsets such as `+07:00`, not a full zone database. Patterns are a documented subset: literals, `.`, `*`, `+`, `?`, anchors, classes, `\d`, `\w`, and `\s`. `capture` returns the whole match. `read_chunk` reads a slice of a file. Logging writes to standard error so `show` stays on standard output. `jtminus run file.jtm -- args` passes those arguments to `args()`. `halt(code)` sets the process status.

## Editor

`jtminus lsp` completes names that are visible at the cursor, jumps to a definition in the same file, and highlights keywords, comments, strings, numbers, and calls. A name brought in from another file can be completed. Its definition is not in this buffer, so go to definition has no location for it.

## Tooling

A project is a directory with `jt.pkg`. Packages are local paths, not a registry. `jtminus lint` reports an unused `hold` as a warning and exits with status 1. Documentation is the `note` lines immediately above a task. Debugging prints a call trace. The playground listens only on `127.0.0.1`.

## Execution

Error codes are stable catalog ids. `jtminus explain` prints one. Beginner mode is the environment variable `JTMINUS_BEGINNER`, so ordinary output stays short. A syntax check also tries each `hold`, `redo`, `show`, and `yield` line on its own, so one file can show several of those mistakes.

## Apps

JSON is text. `to_json` writes a value and `json_get` reads a dotted path. Network handles are whole numbers in a process table, because both engines rebuild the host on every call. HTTP servers listen on `127.0.0.1`. TLS checks the server certificate against the public roots. The hosted model is whatever `JTMINUS_MODEL_URL` names; the key stays in `JTMINUS_MODEL_KEY` and is not written into a program. SQLite is the local database. Postgres is the server database, without TLS in this stage. A migration is a SQL script passed to `db_exec`. The graphical interface for 1.0 is a page served by the HTTP helpers. A native widget toolkit is not part of 1.0. The Wasm build keeps the same names and returns `stuck` for sockets and databases.

Programs run on the bytecode VM. The tree walk stays as the reference. A JIT and native code are not part of this stage: the language is still changing, and both engines must keep the same results and the same 64-frame limit. Values stay copied. `docs/PERFORMANCE.md` records the comparison. The Wasm build is `wasm32-wasip1`.

## 1.0

On 23 December 2026 the language version became 1.0.0. Versions follow Semantic Versioning. A program that runs on 1.0.0 keeps the same result on every later 1.x release. New syntax, new calls, and new commands may land in 1.x when existing programs keep working. A breaking change waits for 2.0.0. The Rust bytecode VM stays the reference engine. `CHANGELOG.md` is the release record. `CONTRIBUTING.md` is the change guide. `LICENSE` is MIT.

## Self-host

The Rust bytecode VM stays the reference engine. `examples/selfhost.jtm` is a compiler written in JT- for the subset that file uses: tasks, `hold`, `redo`, `show`, `yield`, `ask`, `repeat`, `each`, lists, text, forms, `pick`, and the calls it names. `jtminus run examples/selfhost.jtm -- arithmetic.jtm` runs that file on the JT- VM. The CLI test compares the printed result with the Rust engine. A bootstrap runs `examples/selfhost.jtm` on its own source and must print `42` twice. The self-hosted compiler does not replace the Rust engine for the full language, the standard library, or tooling.

Values are still copied. Lists, text, forms, tables, sets, and bytes share storage until one copy is written, and a write copies first, so two names still do not share a mutation. That keeps the self-hosted compiler practical on a large file.
