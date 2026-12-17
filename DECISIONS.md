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

An import path is relative to the importing file. A path that names a file is that file. A path with no extension tries `path.jtm` and then `path/mod.jtm`. There is no package search path yet. Calls to imported functions check the parameter and return types from the imported signature.

## Surface syntax

On 17 December 2026 James chose **Seal**, the recommended direction in `docs/SYNTAX-PROPOSAL.md`. Ribbon and Toggle are not part of the language. A sentence ends with `.`. A block ends with `.name`, as in `.ask` or `.fib`. Comments start with `note`. Bindings use `hold` and `redo`. Tasks use `task` and `yield`. Conditions use `ask`. Loops use `repeat` and `each`, with `skip` and `leave`. Products are `form`s and sums are `choice`s. Matching is `pick` / `case`. Early return from `maybe` or `outcome` is `or back`. Fields use `'s`. Lists are `list[...]` and tables are `table[...]`. The flag values are `yes` and `no`. Types are `whole`, `real`, `flag`, `text`, `none`, `list of T`, `table of K to V`, `maybe of T`, and `outcome of T, E`. `shared` marks a name an opener can see. A file that marks at least one name publishes only those names. A file that marks none publishes every name it defines, so a small program does not have to think about exports. `sharing` narrows one `open` to a listed subset. Numbers, copying, and the lack of macros stay as written above.

## Editor

`jtminus lsp` completes names that are visible at the cursor, jumps to a definition in the same file, and highlights keywords, comments, strings, numbers, and calls. A name brought in from another file can be completed. Its definition is not in this buffer, so go to definition has no location for it.
