# JT- language specification

This document matches the language implemented by the tests and the `jtminus` binary. Milestone 0.5 is the latest implemented slice. `README.md` states the language goal, and `ROADMAP.md` lists what is done and what is still to build.

## Source

A program is a sequence of top-level functions and statements, optionally ending in an expression. Files use the `.jtm` extension and UTF-8.

Whitespace is ignored. A comment starts with `//` and runs to the end of the line.

## Lexical grammar

```
ident   = (letter | "_") (letter | digit | "_")*
int     = digit+
float   = digit+ "." digit+
string  = '"' { string-piece } '"'
```

A string piece is an escape (`\n`, `\t`, `\"`, `\\`), a literal character other than `"`, `\`, or newline, a doubled brace (`{{` or `}}`), or an interpolation `{ expr }`. The expression inside braces uses the expression grammar, including nested strings. An unknown escape, a raw newline, or an unclosed quote is an error. An integer that does not fit in `i64` is an error. `1.` is not a float. `1..2` is an integer, `..`, and an integer.

Keywords: `fn`, `let`, `return`, `if`, `else`, `while`, `for`, `in`, `break`, `continue`, `struct`, `enum`, `match`, `import`, `true`, `false`.

## Types

```
type = "fn" "(" [type {"," type}] ")" "->" type
     | "[" type "]"
     | "int" | "float" | "bool" | "str" | "unit"
     | "(" type ")"
```

`range` is the type of `start..end`. It is not written as an annotation. `Option<T>`, `Result<T, E>`, and `Map<K, V>` are built in. A struct or enum name is a type after it is declared. Annotations are optional. A `let` without a type takes the type of its initializer. A parameter or result without a type is inferred from the function body and from call sites. Every function is declared before its body is checked, so recursion type-checks. A type variable that is still free at the end of the chunk becomes `unit`, except the element type of an empty array, which is the error `cannot infer element type`. An unknown annotation name is `unknown type`.

`print` accepts one value of any type and returns `unit`.

There is one integer type and one float type. Integer and float mix in `+`, `-`, `*`, `/`, and the ordered comparisons. The integer is promoted and the result is a float. A float result that is not finite is a runtime error. `%` accepts only integers. No other implicit conversions. `==` and `!=` require both sides to be the same type. They accept `int`, `float`, `bool`, `str`, `unit`, arrays, structs, enums, `Option`, and `Result`. `&&` and `||` require `bool`. `+` also concatenates two strings. `<`, `<=`, `>`, and `>=` also compare two strings by Unicode scalar value, so `"a" < "b"` and `"app" < "apple"`.

An `if` with `else` has the type of both branches, which must match. An `if` without `else` has type `unit`, and its then-branch must have type `unit`. A block's type is its trailing expression, or `unit`. `while` requires a `bool` condition. `for` accepts an array (the binding is the element), a string (the binding is `str`), a range (the binding is `int`), or a map (the binding is the key, in insertion order).

Type errors are static. They name the span of the offending expression and are rendered with the source line, carets, and a `help:` line that says one way to fix the problem. A type parameter is printed by its name, such as `T`. A chunk that fails to type-check does not run.

## Expressions

Precedence, tightest first. Infix operators are left-associative.

| Level | Forms |
| --- | --- |
| primary | literals, names, `(expr)`, `{ block }`, `[expr, ...]`, `map{ key: value, ... }`, `"...{expr}..."` |
| postfix | calls, `[index]`, `[start..end]`, `[start..]`, `[..end]`, `[..]` |
| unary | `-`, `!` |
| product | `*`, `/`, `%` |
| sum | `+`, `-` |
| range | `..` (exclusive end) |
| comparison | `<`, `<=`, `>`, `>=` |
| equality | `==`, `!=` |
| and | `&&` |
| or | `\|\|` |

`&&` and `||` evaluate the right side only when the left side does not decide the result. `/` and `%` by zero, and integer overflow, are runtime errors. A string index or slice counts Unicode scalar values, not bytes, and returns a string. An array index returns the element. An array slice returns a new array. An index or slice outside the value is the runtime error `index out of bounds`. Interpolation converts each hole with the same display form as `print` and yields a string.

`-` accepts `int` or `float`. `!` accepts `bool`. A map literal lists pairs in source order. A repeated key keeps its place and takes the later value. `map{}` needs a type, as in `let m: Map<str, int> = map{};`. A named function is a value of its function type, and a generic function stays generic until it is called. `value.method` without a call is that method with `value` already bound. Built-in names such as `print` are not values.

## Statements

```
let name [: type] = expr;
lvalue = expr;
while expr { block }
for name in expr { block }
break;
continue;
return expr;
```

An lvalue is a name followed by zero or more `[expr]` indexes. Only array indexes may be assigned. `break` and `continue` are valid inside the body of a `while` or `for`, including nested blocks, and not inside a function declared there. `for` binds its name for the body only. The iterator is resolved outside that binding. `let` resolves its initializer before the new name is bound. A second binding of the same name in one block is an error. An inner block may shadow an outer name.

`if expr { block } else { block }` and `else if` are expressions. A block may end in an expression, which is its value. `if` and block expressions may omit a semicolon when another statement follows. Other expression statements need a semicolon unless they are the value of the enclosing block or program.

## Structs, enums, and match

```
struct Name { field: type, ... fn method(self, ...) -> type { block } }
enum Name { Variant, Variant(type, ...), }
```

A struct value is `Name { field: expr, shorthand }`. A field is `value.field`, and a method call is `value.method(args)`. `value.method` without arguments is a function value that already holds `value`. `self` is the receiver and is passed by value. Assigning `value.field = expr` updates that field. A field and a method cannot share a name.

An enum value is `Name::Variant` or `Name::Variant(args)`. `Some(value)`, `None`, `Ok(value)`, and `Err(value)` build `Option` and `Result`.

```
match expr {
  pattern if expr => expr,
  pattern => expr,
}
```

Patterns are `_`, a binding, a literal, `Name::Variant(patterns)`, `Some` / `None` / `Ok` / `Err`, and `Name { field, field: pattern }`. A guard that is not true tries the next arm. An unguarded `_` or binding covers every remaining value. Otherwise every variant of an enum, `Option`, or `Result` must be covered, and `bool` must cover `true` and `false`. A missing case is `non-exhaustive match`.

`expr?` unwraps `Some` or `Ok`. `None` or `Err` returns from the enclosing function. The function must return `Option` or `Result`, and a `Result` error type must match.

## Closures, generics, and imports

`fn (params) { block }` is a closure. Its type is `fn(...) -> R`. `fn<T>(x: T) -> T { x }` is a generic closure. It copies the outer bindings it reads, so later assignments to those bindings do not change the closure. `return` leaves the closure, not the function that created it.

```
fn name<T, U>(params) -> type { block }
struct Name<T> { field: type, ... }
enum Name<T> { Variant(type), ... }
```

`T` and `U` are type parameters. A call or a literal infers them, and an annotation such as `Box<int>` states them. A generic name used without arguments is an error. Inside the generic item, a type parameter does not unify with a concrete type on its own.

`import "path.jtm";` is a top-level item. The path is relative to the file that contains the import. A path with no extension also tries `path.jtm` and then `path/mod.jtm`. The imported file is type-checked and run once, and its functions, structs, and enums become visible. Calls check the imported function's parameter and return types. A file already on the import stack is an `import cycle`.

## Standard library

These names exist before any program runs. They are not values.

| Call | Result |
| --- | --- |
| `print(value)` | Writes `value` and a newline. Returns `unit`. |
| `len(value)` | Length of an array, or the number of characters in a string. |
| `abs(number)` | Absolute value. The result has the same numeric type. |
| `floor(number)`, `ceil(number)`, `round(number)` | An `int`. `round` uses half away from zero. An int input is unchanged. A result outside the int range is `integer overflow`. |
| `sqrt(number)` | A `float`. A negative input is `square root of a negative number`. |
| `pow(base, exponent)` | A `float`. Both arguments are numbers. |
| `sin(number)`, `cos(number)`, `log(number)`, `exp(number)` | A `float`. `log` is the natural logarithm and rejects a non-positive input. |
| `pi()`, `e()` | The constants, as `float`. |
| `min(a, b)`, `max(a, b)` | The smaller or larger number. An int paired with a float promotes to float. |
| `push(array, value)` | A new array with `value` appended. |
| `str(value)` | The display text of any value. |
| `int(value)` | An int from an int, a float truncated toward zero, or a decimal string. A string that is not an integer is `invalid integer`. A float outside the int range is `integer overflow`. |
| `assert(condition)` | Returns `unit` when `condition` is true. A false condition is `assertion failed`. |
| `read(path)` | `Result<str, str>`. `Ok` is the file text. `Err` is why the file could not be read. |
| `lines(path)` | `Result<[str], str>`. `Ok` is the lines of the file. A final empty line after a trailing newline is omitted. An empty file is `[]`. |
| `split(text, sep)` | An array of strings. An empty separator splits into characters. |
| `join(parts, sep)` | Joins an array of strings with `sep`. An empty array joins to `""`. |
| `contains(text, part)` | `true` when `part` occurs in `text`. |
| `trim(text)` | `text` with whitespace removed from both ends. |
| `map()` | An empty `Map`. The key and value types come from later `insert` calls or from an annotation such as `Map<str, int>`. |
| `insert(map, key, value)` | A new map. A key already present keeps its place and takes the new value. |
| `get(map, key)` | `Some(value)` or `None`. |
| `keys(map)` | The keys in insertion order. |
| `write(path, text)` | `Result<unit, str>`. `Ok` means the file was written. `Err` is why it could not be written. |

A relative path is resolved from the file that is running. In the REPL it is resolved from the current directory. An absolute path is used as written.

## Functions

```
fn name(param, ...) [-> type] { block }
param = name [: type]
```

Functions are top-level and visible throughout the chunk, including their own bodies. A function name used as a value has the function's type. A nested `fn name` is a syntax error. A nested `fn (params)` is a closure. Duplicate parameters are errors. Calls pass arguments by value and must match the parameter count, including calls through a function value and calls to a function imported from another file. `return expr;` leaves the function. Otherwise the body value is the result. `return` outside a function is an error. The call stack is limited to 64 frames.

## Names and failures

`print`, `len`, `abs`, `min`, `max`, `push`, `str`, `int`, and `assert` are built in. Any other missing name is an undefined variable. Function names and built-ins are not assignment targets. A built-in cannot be passed as a value. A function name can.

A chunk that fails to parse, resolve, type-check, or run does not keep the bindings it introduced. Output that was already printed stays.

## Programs and the REPL

`jtminus run file.jtm` compiles the chunk to bytecode and executes it. The final value is not printed. The bytecode runner agrees with the tree-walk interpreter, including a call stack of 64 frames. `print` writes the display form and a newline. `jtminus check file.jtm` type-checks that file and the files it imports, and does not run them. Errors include the file name, line, column, source line, carets, and a `help:` line. The process exits with status 1.

`jtminus test file.jtm` runs the file, then calls each function whose name starts with `test_` and that takes no parameters. A function such as `fn test_add(n: int)` is reported as `a test takes no arguments` and is not called. `assert` is the usual check. One failure does not skip the remaining tests. The command prints `ok name` or `fail name`, then `N passed, M failed`. It exits with status 1 when any test fails or the file itself fails to type-check. A file with no `test_` functions prints `0 tests` and exits with status 0. Functions named `test_` in an imported file are not part of this run. The file's top level runs as setup, so a test file should not print there.

`jtminus fmt file.jtm` parses the file and writes it back in a stable layout: two-space indents, spaces around operators, and a trailing newline. `//` comments that are outside strings are kept. Running `jtminus fmt` again does not change the file. A syntax error is printed and the file is left as it was.

`jtminus lsp` reads Language Server Protocol messages from standard input. Each message is `Content-Length: N` and then N bytes of JSON. The server answers `initialize` with full-document sync and hover, publishes `textDocument/publishDiagnostics` when a document opens or changes, and answers `textDocument/hover` when the cursor is on an error. The diagnostic message is the same sentence `jtminus check` prints, followed by `help:` and the fix. `shutdown` then `exit` ends the process. A request the server does not handle returns a null result.

With no arguments, `jtminus` reads entries from standard input. The prompt is `> `. An entry may span lines until braces, parentheses, and strings are closed. A non-unit value is printed. Bindings and functions survive across entries.

Display forms: integers in decimal, floats in their decimal form, `true` and `false`, string contents, `()`, arrays as `[1, 2, 3]`, and ranges as `0..10`.
