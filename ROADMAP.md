# JT- roadmap

JT- is a general-purpose language: readable enough to learn from, and complete enough for real programs. Completeness means types, functions, control flow, modules, error handling, collections, strings, file I/O, a useful standard library, a REPL, and tooling to run files and tests. The sections below separate what the interpreter already does from what is still to build. `README.md` states the same goal for readers. `SPEC.md` describes only the language that runs today.

## Done

- [x] M0.1 — Tree-walk core: literals, operators, `let`, assignment, blocks, `if`, `while`, functions, `return`, `print`, name resolution, diagnostics, REPL.
- [x] M0.2 — Static types and core data: `int`, `float`, `bool`, `str`, `unit`, arrays, function types, local inference, `for`, `break`, `continue`, string index/slice/interpolation, array literals and index assignment.
- [x] M0.3 — Structs, enums, and pattern matching. `struct` fields and methods, `enum` payloads, `Option<T>`, `Result<T, E>`, exhaustive `match` with guards, and `?`.
- [x] M0.4 — Closures, generics, and modules. Anonymous `fn` values capture by value, functions and algebraic types take type parameters, and `import` loads a file once and rejects cycles.
- [x] M0.5 — A first standard library. `len`, `abs`, `min`, `max`, `push`, `str`, `int`, and `assert` sit beside `print`. `examples/sieve.jtm` finds primes.
- [x] Teaching errors. Every diagnostic keeps its reason and adds a `help:` line with one concrete fix. A type parameter is printed by its name, so `x + 1` inside `fn bad<T>(x: T)` says `cannot add T and int`.
- [x] Files. `read`, `write`, and `lines` return `Result`. A missing file is `Err`, which a program can `match`. `examples/files.jtm` reads `examples/math.jtm`.
- [x] Strings and maps. `split`, `join`, `contains`, `trim`, and `Map<K, V>` with `map`, `insert`, `get`, and `keys`. `examples/words.jtm` counts words.
- [x] Tooling commands. `jtminus check` type-checks a file and its imports without running them. `jtminus test` runs every `fn test_...()` and continues after a failure. `jtminus fmt` rewrites a file in a stable layout and keeps `//` comments. `examples/tests.jtm` is a small suite.
- [x] Bytecode VM. `jtminus run`, the REPL, and `jtminus test` execute compiled bytecode. Differential tests compare it with the tree walk on every example and on the 64-frame limit.
- [x] Language server. `jtminus lsp` speaks JSON-RPC on standard input. It publishes the diagnostics from `jtminus check`, including the `help:` line, and answers hover on an error.
- [x] A hosted language. `examples/tiny.jtm` interprets numbers, `+ - * /`, parentheses, names, `let`, and `//` comments. Names are a `Map`. `examples/tiny_run.jtm` reads `examples/sample.tiny` and prints `64`. `jtminus test examples/tiny.jtm` runs the suite.
- [x] Install without Rust. `install.sh` checks `SHA256SUMS` and installs to `/usr/local/bin` or `~/.local/bin`. A version tag builds macOS arm64, macOS x86_64, Linux x86_64, Linux arm64, and Windows x86_64. `Formula/jtminus.rb` is the Homebrew tap. `jtminus --version`, `jtminus update`, and `jtminus uninstall` are commands. `LICENSE` is MIT. `.github/workflows/ci.yml` checks format, clippy, and tests on macOS and Linux.

That is a typed language with files, strings, maps, tests, formatting, a bytecode runtime, an editor connection, a second language written in JT-, and an installer. The JT- compiler itself is still the Rust code in this repository. macOS builds are not signed or notarized.

## Still to build

Work proceeds in this order. Each item should land with tests and an update to `SPEC.md`. Phase 0 is done when a new Mac user can install `jtminus` with one command, run `jtminus --version`, and every item in this list is done.

1. **Everyday language gaps.** Named functions and methods as values. Closures with their own type parameters. Ordering for strings. Map literals and `for` over a map. Import paths beyond one relative file, with argument types checked across imports. Completion and go to definition in `jtminus lsp`.
2. **Core language.** Traits, generic constraints, iterators, modules with visibility, a custom error type, and the number, mutability, memory, and macro decisions written in `SPEC.md` and `DECISIONS.md`.
3. **Standard library, tooling, performance, and the learner book.**
4. **Apps.** JSON, HTTP, and a sample chat service that streams replies from a hosted model API.
5. **Self-host the JT- compiler.** A program written in JT- that reads JT- source, checked against the Rust engine. `examples/tiny.jtm` is the first hosted language. The compiler remains the Rust crates until that proof passes.
6. **A 1.0 release** with a stability promise, docs, and CI on macOS, Linux, and Windows.

## Design decisions

- The pipeline is parse, resolve names, type-check, then execute. `TypeChecker` is the type-checking seam. `Backend` is the execution seam: the tree-walk interpreter is the reference, and the bytecode VM matches it.
- Names are resolved to slots before types are checked. Inference is local and monomorphic: unannotated `let` bindings and parameters take their type from the expressions that use them. `print` and `str` accept any type.
- Values are copied, including captures. The type checker does not track borrows or lifetimes. Methods and named functions are not values; a closure wraps a named function when it must be passed.
- Diagnostics carry a byte span, a source line with carets, and a `help:` sentence. Runtime failures stay structured (`division by zero`, overflow, index bounds, call-stack overflow, `assertion failed`, `invalid integer`) and use the same renderer.
- Existing tests stay. A program that used to fail at run time with a type error fails at type-check time instead, and the test must still require that message and a span.
- Integer ranges `start..end` exist so `for` has a useful iterator. They are exclusive at the end. Arrays and strings are also iterable.
- One operand of a numeric operator may be an integer when the other is a float. The integer is promoted and the result is a float. No other implicit conversions.
- Call depth is 64 frames because the tree walk uses the native stack. A VM must enforce the same limit.
- The standard library is part of the language. Programs should be able to handle files, strings, and maps without a helper written in another language.
- `import` stays a path relative to the importing file until a library search path has a real need. Cycles are errors. A file runs once.

## Grammar summary (M0.1)

```
program   = { function | statement } [expr]
function  = "fn" ident "(" [ident {"," ident}] ")" block
statement = "let" ident "=" expr ";"
          | ident "=" expr ";"
          | "while" expr block
          | "return" expr ";"
          | expr ";"
block     = "{" { statement } [expr] "}"
expr      = logical-or
```

Operators, literals, and `if` / `else` are specified in `SPEC.md`.

## M0.2 additions

```
type      = "fn" "(" [type {"," type}] ")" "->" type
          | "[" type "]"
          | "int" | "float" | "bool" | "str" | "unit"
          | "(" type ")"
let       = "let" ident [":" type] "=" expr ";"
function  = "fn" ident "(" [param {"," param}] ")" ["->" type] block
param     = ident [":" type]
statement = "for" ident "in" expr block
          | "break" ";"
          | "continue" ";"
          | lvalue "=" expr ";"
lvalue    = ident { "[" expr "]" }
postfix   = expr "(" [expr {"," expr}] ")"
          | expr "[" expr "]"
          | expr "[" [expr] ".." [expr] "]"
range     = expr ".." expr
atom      = float | "[" [expr {"," expr}] "]" | interpolated-string
```

`for`, `break`, and `continue` apply to `while` and `for`. A `break` or `continue` outside a loop is a static error. Float literals have digits on both sides of the dot (`1.0`). `"...{expr}..."` is string interpolation; `{{` and `}}` are literal braces. Indexing a string yields a one-character string. Indexing or slicing an array yields an element or a new array. Array indexes and struct fields may be assigned.

## M0.3 grammar

```
struct = "struct" ident "{" field {"," field} [","] method* "}"
field = ident ":" type
method = "fn" ident "(" ["self" {"," param}] ")" ["->" type] block
enum = "enum" ident "{" variant {"," variant} [","] "}"
variant = ident ["(" type {"," type} ")"]
type += ident "<" type {"," type} ">"
expr += "match" expr "{" arm* "}" | construct | struct-lit | postfix "." ident | postfix "?"
arm = pattern ["if" expr] "=>" expr [","]
construct = [ident "::"] ident ["(" expr {"," expr} ")"]
struct-lit = ident "{" [field-init {"," field-init}] "}"
field-init = ident [":" expr]
pattern = "_" | literal | ident | construct-pat | struct-pat
```

`Option<T>` is `Some(T)` or `None`. `Result<T, E>` is `Ok(T)` or `Err(E)`. Those four constructors are built in. `?` unwraps `Some` or `Ok` and returns the `None` or `Err` from the enclosing function, which must return the same outer type and the same error type. `match` is exhaustive: an unguarded binding or `_` covers everything, and every enum variant must be covered by an unguarded pattern. A guard does not count as covering. Methods take `self` by value. Field assignment updates a struct the same way index assignment updates an array.

## M0.4 additions

```
closure = "fn" "(" [param {"," param}] ")" ["->" type] block
generic = ident "<" ident {"," ident} ">"
import  = "import" string ";"
```

A closure is a value of function type. It copies every outer binding it reads. `return` inside a closure returns from the closure. `fn id<T>(x: T) -> T` and `struct Box<T>` / `enum List<T>` are generic. A use supplies or infers the type arguments. `import "other.jtm";` loads that file relative to the importer, runs it once, and publishes its names. Importing a file already on the load stack is `import cycle`.

## M0.5 standard library

`len`, `abs`, `min`, `max`, `push`, `str`, `int`, and `assert` are built in next to `print`. `push` returns a new array. `int` truncates a float toward zero and parses a decimal string. `examples/sieve.jtm` builds the primes below 30 with those operations.

## Known limitations

These are the present gaps. The build order is in "Still to build".

- A method is not itself a value. A named function is not a value either; wrap it in a closure to pass it.
- Closures do not take their own type parameters.
- A map is a value built with `map` and `insert`. It is not a literal, and `for` walks `keys(map)` rather than the map itself.
- `jtminus run` uses the bytecode VM. The tree walk stays in the tests that compare the two. `jtminus lsp` publishes diagnostics and hover text. Completion and go to definition are still to build. `jtminus fmt` keeps `//` comments that sit outside strings and reprints the rest in a stable layout.
- A struct field is resolved from the value's known shape. Annotate a `let` when the value comes back from `Result`, as `examples/tiny.jtm` does with `let step: Step`.
- The JT- compiler and virtual machine are the Rust crates. `examples/tiny.jtm` is a separate interpreter that those crates run.
- A chunk that prints and then fails still prints. Bindings from that chunk are discarded.
- The REPL prints `> ` before each read, including once more when input ends.
