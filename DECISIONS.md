# Decisions

Choices that later work should not reopen. Each one follows the recommendation in the roadmap: one `int` and one `float` for learners, traits when shared behaviour arrives, copying until a memory design is required, and no macros until a program needs them.

## Numbers

There is one `int`, a 64-bit integer, and one `float`, a 64-bit float. Overflow of an `int` is a runtime error. Mixed arithmetic promotes the integer and yields a float. `int(value)` is the explicit conversion and truncates a float toward zero. `floor`, `ceil`, and `round` return `int`. `sqrt`, `pow`, `sin`, `cos`, `log`, and `exp` return `float`. `pi()` and `e()` are the constants. A float result that is not finite is a runtime error, so a program does not see `NaN` or infinity.

## Mutability and memory

Assignment replaces a binding, an index, or a field. There is no separate `mut` keyword. Values are copied, including captures and function arguments, so two names do not share storage. The type checker does not track borrows or lifetimes. A value is dropped when nothing refers to its copy.

## Macros

The language has no macros and no attributes. A program says what it does in ordinary functions.

## Values and collections

A named function is a value of its function type. A generic function or a generic closure stays generic until a call or an expected `fn(...) -> R` type fixes the type parameters. `value.method` is that method with the receiver already bound. Built-ins such as `print` are not values.

`<`, `<=`, `>`, and `>=` on strings use Unicode scalar order, the same order as Rust's `str`.

A map literal is `map{ key: value, ... }`. Pairs stay in source order. A repeated key keeps its first position and takes the later value. `map{}` is empty and needs a type annotation. `for name in map` binds each key in that order. Values are read with `get`.

## Imports

An import path is relative to the importing file. A path that names a file is that file. A path with no extension tries `path.jtm` and then `path/mod.jtm`. There is no package search path yet. Calls to imported functions check the parameter and return types from the imported signature.

## Surface syntax

The spelling of the language is open. `docs/SYNTAX-PROPOSAL.md` gives three directions: Seal, Ribbon, and Toggle. The recommendation written there is Seal. It is not locked. Numbers, copying, and the lack of macros stay as written above, whichever spelling is chosen.

## Editor

`jtminus lsp` completes names that are visible at the cursor and jumps to a definition in the same file. A name brought in from another file can be completed. Its definition is not in this buffer, so go to definition has no location for it.
