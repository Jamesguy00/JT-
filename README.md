# JT-

JT- is a small programming language. Milestone 0.1 is a tree-walk interpreter with a lexer, a Pratt parser, name resolution, and evaluation. Source files use the `.jtm` extension.

Static type checking is not in this milestone. Name resolution already replaces names with symbol ids, which is the seam a type checker can use next.

## Layout

| Crate | Role |
| --- | --- |
| `jtminus-syntax` | Spans, lexer, arena-backed AST, parser, diagnostics |
| `jtminus-resolve` | Lexical scopes and name resolution |
| `jtminus-eval` | Tree-walk interpreter |
| `jtminus-cli` | `jtminus` binary and REPL |

## Language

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

Literals are 64-bit integers, floats (`1.5`), `true`, `false`, arrays (`[1, 2]`), and double-quoted strings (`\n`, `\t`, `\"`, `\\`, and `{expr}` interpolation). `//` comments run to the end of the line. Types are `int`, `float`, `bool`, `str`, `unit`, `[T]`, and `fn(A) -> R`. Annotations are optional; unannotated names are inferred. `let` binds a name, assignment updates a variable or an array index, and `{ ... }` is a block expression. `if`, `while`, and `for` control flow. `break` and `continue` apply to loops. A function returns its last expression, or `return expr;`. `print` writes one value and a newline. `len`, `push`, `abs`, `min`, `max`, `str`, `int`, and `assert` are built in. `struct` and `enum` define data, `match` takes it apart, and `?` returns `None` or `Err` early. Closures are `fn` expressions, items may take type parameters, and `import "file.jtm";` loads another file. The full grammar is in `SPEC.md`.

## Commands

```bash
cargo run -p jtminus-cli -- run examples/arithmetic.jtm
cargo run -p jtminus-cli -- run examples/fibonacci.jtm
cargo run -p jtminus-cli
```

With no arguments, `jtminus` starts a REPL. The prompt is `> `.

## Checks

```bash
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```
