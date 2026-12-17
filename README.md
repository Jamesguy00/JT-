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

Literals are 64-bit integers, `true`, `false`, and double-quoted strings (`\n`, `\t`, `\"`, `\\`). `//` comments run to the end of the line. `let` binds a name, assignment updates it, and `{ ... }` is a block expression. `if` and `while` control flow. A function returns its last expression, or `return expr;`. `print` writes one value and a newline.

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
