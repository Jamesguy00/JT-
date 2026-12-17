# Decisions

Choices that later work should not reopen. Each one follows the recommendation in the roadmap: one `int` and one `float` for learners, traits when shared behaviour arrives, copying until a memory design is required, and no macros until a program needs them.

## Values and collections

A named function is a value of its function type. A generic function or a generic closure stays generic until a call or an expected `fn(...) -> R` type fixes the type parameters. `value.method` is that method with the receiver already bound. Built-ins such as `print` are not values.

`<`, `<=`, `>`, and `>=` on strings use Unicode scalar order, the same order as Rust's `str`.

A map literal is `map{ key: value, ... }`. Pairs stay in source order. A repeated key keeps its first position and takes the later value. `map{}` is empty and needs a type annotation. `for name in map` binds each key in that order. Values are read with `get`.

## Imports

An import path is relative to the importing file. A path that names a file is that file. A path with no extension tries `path.jtm` and then `path/mod.jtm`. There is no package search path yet. Calls to imported functions check the parameter and return types from the imported signature.

## Editor

`jtminus lsp` completes names that are visible at the cursor and jumps to a definition in the same file. A name brought in from another file can be completed. Its definition is not in this buffer, so go to definition has no location for it.
