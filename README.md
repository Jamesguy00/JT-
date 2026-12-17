# JT-

JT- is a general-purpose programming language. A learner should be able to read a program and understand an error the first time they see it. A programmer should be able to write real programs in JT- alone: typed functions, collections, strings, files, errors, modules, a REPL, and a way to run files and tests.

The tree-walk interpreter in this repository is the start of that language. `SPEC.md` describes what runs today. `ROADMAP.md` lists what is done and what is still to build.

## Goal

- **Readable syntax.** Programs use `fn`, `let`, `if`, `for`, `struct`, and `match`. Types may be written down, and short programs can leave them to inference.
- **Errors that teach.** A message names the line, says what went wrong, and suggests a concrete fix.
- **A complete toolbox.** Types, functions, control flow, modules, error handling, collections, strings, file I/O, a standard library, a REPL, and commands for running files and tests.
- **Check first, then run.** Type errors are reported before a program runs. Values are copied. The type checker tracks types, not borrows or lifetimes.

## What works today

- Types: `int`, `float`, `bool`, `str`, `unit`, arrays, function types, structs, enums, `Option<T>`, `Result<T, E>`, and generic functions, structs, and enums.
- Control flow: `if`, `while`, `for`, `break`, `continue`, exhaustive `match`, and `?`.
- Functions, methods, and closures that capture by value.
- `import "file.jtm";`, loaded once, with cycles rejected.
- Built-ins: `print`, `len`, `abs`, `min`, `max`, `push`, `str`, `int`, `assert`, `read`, `write`, `lines`, `split`, `join`, `contains`, `trim`, `map`, `insert`, `get`, and `keys`. File failures are `Result` values. `Map<K, V>` keeps keys in insertion order.
- `jtminus run file.jtm`, `jtminus check`, `jtminus test`, `jtminus fmt`, and `jtminus lsp`. A REPL starts when `jtminus` is given no arguments. `jtminus test` runs every `fn test_...()` and keeps going after a failure. `jtminus lsp` publishes those same diagnostics to an editor and answers a hover on the error.
- A bytecode VM runs programs. It agrees with the tree-walk interpreter, including the 64-frame call limit.
- Diagnostics that show the file, line, column, the source line, and a `help:` line with one way to fix the error. Type parameters appear by name.

## Still to build

These are the gaps between the interpreter and the language above. The order is the build order.

1. **A larger program, then self-hosting.** A substantial JT- program that uses files, maps, and tests. Self-hosting the implementation follows that program.

The next piece of work is a larger program written in JT-.

## A first program

```jtm
fn fib(n) {
  if n <= 1 {
    n
  } else {
    fib(n - 1) + fib(n - 2)
  }
}

print(fib(10));
```

`examples/fibonacci.jtm` is that program. `examples/sieve.jtm` builds the primes below 30 with arrays, `push`, and `len`. `examples/shapes.jtm`, `examples/result.jtm`, and `examples/option.jtm` show structs, enums, and `?`.

## Commands

```bash
cargo run -p jtminus-cli -- run examples/arithmetic.jtm
cargo run -p jtminus-cli -- check examples/words.jtm
cargo run -p jtminus-cli -- test examples/tests.jtm
cargo run -p jtminus-cli -- fmt examples/tests.jtm
cargo run -p jtminus-cli -- lsp
cargo run -p jtminus-cli
```

With no arguments, `jtminus` starts a REPL. The prompt is `> `.

## Layout

| Crate | Role |
| --- | --- |
| `jtminus-syntax` | Spans, lexer, arena-backed AST, parser, diagnostics |
| `jtminus-resolve` | Names and the type checker |
| `jtminus-eval` | Bytecode VM and the tree-walk reference |
| `jtminus-cli` | `jtminus` binary, REPL, and language server |

## Checks

```bash
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```
