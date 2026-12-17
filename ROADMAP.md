# JT- roadmap

JT- is a general-purpose language: readable enough to learn from, and complete enough for real programs. Completeness means types, functions, control flow, modules, error handling, collections, strings, file I/O, a useful standard library, a REPL, and tooling to run files and tests. The sections below separate what the interpreter already does from what is still to build. `README.md` states the same goal for readers. `SPEC.md` describes only the language that runs today.

## Done

- [x] M0.1 — Tree-walk core: literals, operators, `let`, assignment, blocks, `if`, `while`, functions, `return`, `print`, name resolution, diagnostics, REPL.
- [x] M0.2 — Static types and core data: `int`, `float`, `bool`, `str`, `unit`, arrays, function types, local inference, `for`, `break`, `continue`, string index/slice/interpolation, array literals and index assignment.
- [x] M0.3 — Structs, enums, and pattern matching. `struct` fields and methods, `enum` payloads, `Option<T>`, `Result<T, E>`, exhaustive `match` with guards, and `?`.
- [x] M0.4 — Closures, generics, and modules. Anonymous `fn` values capture by value, functions and algebraic types take type parameters, and `import` loads a file once and rejects cycles.
- [x] M0.5 — A first standard library. `len`, `abs`, `min`, `max`, `push`, `str`, `int`, and `assert` sit beside `print`. `examples/sieve.jtm` finds primes.

That is a typed interpreter for small programs. It is the foundation, not the finished language.

## Still to build

Work proceeds in this order. Each item should land with tests, an example, and an update to `SPEC.md`.

1. **Teaching errors.** Every parse, resolve, type, and runtime message should say what went wrong and one way to fix it. A generic parameter should be printed by name, so `x + 1` inside `fn bad<T>(x: T)` says that `T` is not a number, and shows an annotation or a concrete type that would work. Messages today are a span plus a short reason, such as `cannot add ? and int`.
2. **Files.** `read`, `write`, and line iteration, returning `Result` so a missing file is a value the program can `match`. Paths are explicit. Failures stay in the program instead of ending the process, except for `assert`.
3. **Strings and collections.** `split`, `join`, `contains`, `trim`, and a `map` type with lookup, insert, and key iteration. Arrays stay the sequence type; `push` keeps returning a new array.
4. **Tooling.** `jtminus check` type-checks a file and does not run it. `jtminus test` runs `test` functions and reports failures. `jtminus fmt` formats a file. The REPL keeps working across all three.
5. **A matching faster runtime.** A bytecode VM must agree with the tree walk on every example and test, including the 64-frame limit. Differential tests are part of this step.
6. **Editor support, then larger programs.** A small language server after `check` exists. A substantial program written in JT-, using files, maps, and tests, is the proof that the toolbox is enough. Self-hosting the implementation follows that program.

## Design decisions

- The pipeline is parse, resolve names, type-check, then execute. `TypeChecker` is the type-checking seam. `Backend` is the execution seam: the tree-walk interpreter is the reference, and a later bytecode VM must match it.
- Names are resolved to slots before types are checked. Inference is local and monomorphic: unannotated `let` bindings and parameters take their type from the expressions that use them. `print` and `str` accept any type.
- Values are copied, including captures. The type checker does not track borrows or lifetimes. Methods and named functions are not values; a closure wraps a named function when it must be passed.
- Diagnostics carry a byte span and render a source line with carets. New diagnostics also carry a fix sentence. Runtime failures stay structured (`division by zero`, overflow, index bounds, call-stack overflow, `assertion failed`, `invalid integer`) and use the same renderer.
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

- Error text names the problem and does not yet suggest a fix. A type parameter is rendered as `?`.
- A method is not itself a value. A named function is not a value either; wrap it in a closure to pass it.
- Closures do not take their own type parameters.
- There is no file I/O, no map type, and no string operations beyond index, slice, interpolation, `+`, `len`, and `str`.
- The only backend is the tree-walk interpreter.
- There is no formatter, check-only mode, test runner, or language server.
- A chunk that prints and then fails still prints. Bindings from that chunk are discarded.
- The REPL prints `> ` before each read, including once more when input ends.
