# Performance

Measured on 22 December 2026 with the release build of this branch. Times move from machine to machine. `jtminus bench` prints the same three cases on the bytecode VM and the tree walk. The Fibonacci case is `fib(16)` so the tree walk stays inside the Windows debug stack.

## Decision

JT- stays on an optimizing bytecode VM. A JIT and a native compiler are later options. The language is still changing, the tree walk remains the reference, and a second code generator would have to match every diagnostic. Values are still copied, which is the Phase 1 memory decision.

The VM no longer copies each instruction before it runs it, and it reads the call-trace flag once. On this machine that moved release `fib(28)` from about 249 ms to about 194 ms.

## Comparisons

| Program | Bytecode | Tree walk | CPython 3 |
| --- | --- | --- | --- |
| `fib(16)` via `jtminus bench` | see `jtminus bench` | see `jtminus bench` | |
| `fib(24)` | 28.2 ms | 55.1 ms | |
| `fib(28)` | 194 ms | | 29.7 ms |
| 200000-step `repeat` | 29.5 ms | 51.7 ms | |
| 20000 `push` calls | 3.7 ms | 6.0 ms | |

The bytecode VM is about twice as fast as the tree walk on these cases. CPython is still faster on recursive Fibonacci.

## Wasm

```bash
rustup target add wasm32-wasip1
cargo build -p jtminus-cli --release --target wasm32-wasip1
wasmtime --dir . target/wasm32-wasip1/release/jtminus.wasm run hello.jtm
```

That build printed `hello` under Wasmtime 52. CI builds the same target on Linux, macOS, and Windows.
