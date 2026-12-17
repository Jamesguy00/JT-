# JT+

JT+ is a small programming language. This repository is the compiler: a lexer, a parser, a resolver and type checker, and a tree-walk interpreter.

The core crates are separate from the `jtplus` binary so a formatter or language server can reuse the parser and resolver later. Programs are stored in arenas of `Vec`s and addressed with typed integer ids (expressions, statements, spans, and symbols), so the pipeline does not thread lifetimes through the AST.

LLVM is not part of the toolchain. [`TreeWalkBackend`](crates/jtplus-eval/src/lib.rs) is the execution backend. A bytecode VM or a Cranelift backend can implement the same `Backend` trait later.

## Layout

| Crate | Role |
| --- | --- |
| `jtplus-span` | Byte spans and line maps |
| `jtplus-diag` | Diagnostic rendering |
| `jtplus-syntax` | Lexer and parser |
| `jtplus-resolve` | Names, types, and the lowered HIR |
| `jtplus-eval` | Tree-walk interpreter |
| `jtplus-cli` | `jtplus` binary |

## Language

```jt
fn main() {
  let name = "JT+";
  print("hello, " + name);
}

fn add(a: int, b: int) -> int {
  return a + b;
}
```

Types are `int`, `bool`, and `string`. `let` bindings are mutable. `if`, `else`, and `while` are statements. `print` writes one value and a newline. `main` takes no parameters and returns nothing or an `int` exit code in `0..=255`.

## Commands

```bash
cargo run -p jtplus-cli -- run examples/hello.jt
cargo run -p jtplus-cli -- check examples/hello.jt
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

The Rust toolchain is pinned in `rust-toolchain.toml`.
