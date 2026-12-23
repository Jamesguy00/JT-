# JT- language specification

This document matches the language implemented by the tests and the `jtminus` binary. The surface spelling is Seal, chosen on 17 December 2026. `README.md` states the language goal, and `ROADMAP.md` lists what is done and what is still to build.

JT- 1.0 is the language in this document. A program that runs on 1.0.0 keeps the same result on every later 1.x release. A change that would alter that result waits for 2.0.0. `CHANGELOG.md` records each release. `jtminus --version` prints the version.

## Source

A program is a sequence of top-level tasks, forms, choices, and `open` items, then sentences. A sentence is a statement or a value. Files use the `.jtm` extension and UTF-8.

Whitespace is ignored. A comment starts with the word `note` and runs to the end of the line. `//` is an error: comments start with `note`.

A sentence that is a value ends with `.`. A clause (`ask`, `do`, `pick`, `task`, `repeat`, `each`, `form`, `choice`) closes with `.name` and does not take an extra period. A value sitting immediately before a closer, `else`, `case`, or the end of the file is the result of that block, with or without a period. A value before another sentence still needs a period.

## Lexical grammar

```
ident   = (letter | "_") (letter | digit | "_")*
whole   = digit+
real    = digit+ "." digit+
text    = '"' { text-piece } '"'
```

A text piece is an escape (`\n`, `\r`, `\t`, `\"`, `\\`), a literal character other than `"`, `\`, or newline, a doubled brace (`{{` or `}}`), or an interpolation `{ expr }`. An unknown escape, a raw newline, or an unclosed quote is an error. An integer that does not fit in `i64` is an error. `1.` is the integer `1` and a sentence period. `1..2` is an integer, `..`, and an integer. `1.5` is a real. `.name` with no space is a closer. A bare `.` is a period. `'s` is a field.

Keywords include `task`, `hold`, `redo`, `yield`, `ask`, `else`, `repeat`, `while`, `each`, `in`, `skip`, `leave`, `form`, `choice`, `pick`, `open`, `shared`, `show`, `slot`, `arm`, `case`, `of`, `with`, `sharing`, `do`, `when`, `yes`, `no`, `or`, `back`, `to`, `whole`, `real`, `flag`, `text`, `none`, `list`, `table`, `maybe`, `outcome`, `got`, `miss`, `done`, `stuck`, `promise`, `fulfill`, `for`, `error`, `fail`, `pair`, `set`, and `bytes`. A type word, `show`, and `skip` or `leave` when they are not followed by `.`, can also be a name. `note` always starts a comment.

## Types

```
type = "task" [ "<" ident {"," ident} ">" ] "(" [type {"," type}] ")" type
     | "list" "of" type
     | "table" "of" type "to" type
     | "maybe" "of" type
     | "outcome" "of" type "," type
     | "pair" "of" type "," type
     | "set" "of" type
     | "whole" | "real" | "flag" | "text" | "bytes" | "none"
     | name [ "of" type {"," type} ]
     | "(" type ")"
```

A range is the type of `start..end`. It is not written as an annotation. `maybe of T` is `got of value` or `miss`. `outcome of T, E` is `done of value` or `stuck of value`. A form or choice name is a type after it is declared. Annotations are optional. A `hold` without a type takes the type of its initializer. A parameter or result without a type is inferred from the task body and from call sites. Every task is declared before its body is checked, so recursion type-checks. A type variable that is still free at the end of the chunk becomes `none`, except the element type of an empty list, which is the error `cannot infer element type`. An unknown annotation name is `unknown type`.

`show` accepts one value of any type and returns `none`.

There is one integer type and one real type. Integer and real mix in `+`, `-`, `*`, `/`, and the ordered comparisons. The integer is promoted and the result is a real. A real result that is not finite is a runtime error. `%` accepts only integers. No other implicit conversions. `==` and `!=` require both sides to be the same type. They accept `whole`, `real`, `flag`, `text`, `none`, lists, forms, choices, `maybe`, and `outcome`. `&&` and `||` require `flag`. `+` also concatenates two texts. `<`, `<=`, `>`, and `>=` also compare two texts by Unicode scalar value, so `"a" < "b"` and `"app" < "apple"`.

An `ask` with `else` has the type of both branches, which must match. An `ask` without `else` has type `none`, and its body must have type `none`. A `do` block's type is its trailing value, or `none`. `repeat` requires a `flag` condition. `each` accepts a list (the binding is the element), text (the binding is `text`), a range (the binding is `whole`), a table (the binding is the key, in insertion order), or a form that fulfills `Next` (the binding is that promise's element). `pair of A, B` is the type of `pair[a, b]`. `pair's first` and `pair's second` read the two values. `set of T` is the type of `set[a, b]`. A set keeps one copy of each member. `each` walks a set in display order. `bytes` is a sequence of bytes. `len` counts list items, set members, text characters, or bytes.

Type errors are static. They name the span of the offending expression and are rendered with the source line, carets, and a `help:` line that says one way to fix the problem. A type parameter is printed by its name, such as `T`. A chunk that fails to type-check does not run.

## Expressions

Precedence, tightest first. Infix operators are left-associative.

| Level | Forms |
| --- | --- |
| primary | literals, `yes`, `no`, names, `(expr)`, `do.` body `.do`, `list[expr, ...]`, `table[key: value, ...]`, `"...{expr}..."` |
| postfix | calls, `[index]`, `[start..end]`, `[start..]`, `[..end]`, `'s` name, `or back` |
| unary | `-`, `!` |
| product | `*`, `/`, `%` |
| sum | `+`, `-` |
| range | `..` (exclusive end) |
| comparison | `<`, `<=`, `>`, `>=` |
| equality | `==`, `!=` |
| and | `&&` |
| or | `\|\|` |

`&&` and `||` evaluate the right side only when the left side does not decide the result. `/` and `%` by zero, and integer overflow, are runtime errors. A text index or slice counts Unicode scalar values, not bytes, and returns text. A list index returns the element. A list slice returns a new list. An index or slice outside the value is the runtime error `index out of bounds`. Interpolation converts each hole with the same display form as `show` and yields text.

`-` accepts `whole` or `real`. `!` accepts `flag`. A table literal lists pairs in source order. A repeated key keeps its place and takes the later value. `table[]` needs a type, as in `hold m: table of text to whole = table[].`. A named task is a value of its task type, and a generic task stays generic until it is called. `value's method` without a call is that task with `value` already bound. Built-in names such as `show` are not values. `or` is not an operator. `or back` is the early failure form.

## Statements

```
hold name [: type] = expr.
redo lvalue = expr.
repeat while expr. body .repeat
each name in expr. body .each
skip.
leave.
yield expr.
show expr.
```

An lvalue is a name followed by indexes or `'s` fields. Only list indexes and form fields may be assigned. `skip` and `leave` are valid inside `repeat` or `each`, including nested blocks, and not inside a task declared there. `each` binds its name for the body only. `hold` resolves its initializer before the new name is bound. A second binding of the same name in one block is an error. An inner block may shadow an outer name. `skip.` and `leave.` are those statements only when the next token is a period, so a task may be named `skip`.

`ask expr.` body `else.` body `.ask` is an expression. `else ask` nests another condition. `do.` body `.do` is a block expression. `fail expr.` returns `stuck of expr` from the enclosing task. That task's result must be an `outcome`, and `expr` must match the failure type. The failure type does not have to be an `error`.

## Promises, pairs, and errors

```
promise Show.
  task show (self) text.
.Show

fulfill Show for Point.
  task show (self) text.
    "point".
  .show
.Show

promise Next <T>.
  task next (self) maybe of pair of T, Self.
.Next

error Problem.
  arm Missing of text.
.Problem
```

A promise lists task signatures. Each one starts with `self` and has no body. `fulfill Name for Form.` supplies those tasks for one form. `fulfill Next of whole for Count.` passes the promise's type arguments. The closer is the promise name. A missing task, an unknown promise, or an unknown form is an error. A call `value's show()` uses the fulfill for the value's form. Inside `task present <T: Show>`, the same call is checked against the promise, and a call with a form that does not fulfill `Show` is `does not fulfill Show`.

`Next` is the iterator promise. `each` on a form that fulfills it calls `next`. `got of pair[item, next]` binds `item` and continues from `next`. `miss` stops. Copying means the task returns the next cursor instead of updating the caller's value.

`pair[left, right]` builds `pair of A, B`. `'s first` and `'s second` read it.

`error Name.` is a choice written for the failure side of an outcome. `fail Problem's Missing of "gone".` is `yield stuck of` that value.

## Forms, choices, and pick

```
form Name.
  slot field: type.
  task method (self, ...) type.
    body
  .method
.Name

choice Name.
  arm Variant.
  arm Variant of type.
.Name
```

A form value is `Name with field: expr`. A field is `value's field`, and a method call is `value's method(args)`. `value's method` without arguments is a task value that already holds `value`. `self` is the receiver and is passed by value. `redo value's field = expr` updates that field. A field and a method cannot share a name. `self` belongs on a form task.

A choice value is `Name's Variant` or `Name's Variant of args`. `got of value`, `miss`, `done of value`, and `stuck of value` build `maybe` and `outcome`.

```
pick expr.
  case pattern when expr.
    body
  case pattern.
    body
.pick
```

Patterns are `_`, a binding, a literal, `yes`, `no`, `Name's Variant of patterns`, `got of` / `miss` / `done of` / `stuck of`, and `Name with field`. A `when` guard that is not `yes` tries the next arm. An unguarded `_` or binding covers every remaining value. Otherwise every arm of a choice, `maybe`, or `outcome` must be covered, and `flag` must cover `yes` and `no`. A missing case is `non-exhaustive match`.

`expr or back` unwraps `got` or `done`. `miss` or `stuck` yields from the enclosing task. The task must result in `maybe` or `outcome`, and an `outcome` failure type must match.

## Closures, generics, and open

`task (params) result.` body `.task` is a closure. Its type is `task(...) result`. `task <T> (x: T) T.` body `.task` is a generic closure. It copies the outer bindings it reads, so later assignments to those bindings do not change the closure. `yield` leaves the closure, not the task that created it.

```
task name <T, U> (params) type.
  body
.name
form Name <T>.
choice Name <T>.
```

`T` and `U` are type parameters. A call or a literal infers them, and an annotation such as `Box of whole` states them. A generic name used without arguments is an error. Inside the generic item, a type parameter does not unify with a concrete type on its own. `task present <T: Show> (value: T)` requires `T` to fulfill `Show`. Several promises use `+`, as in `T: Show + Next`. A form or choice type parameter does not take a promise.

```
open "path".
open "path" sharing a, b.
```

`open` is a top-level item. The path is relative to the file that contains it. A path with no extension also tries `path.jtm` and then `path/mod.jtm`. If none of those files exist and the name has no slash, `open` looks in the nearest `jt.pkg` for a `depend` line with that name and loads the dependency's `main` file. The opened file is type-checked and run once. Calls check the opened task's parameter and result types. A file already on the open stack is an `import cycle`. `shared` may stand in front of `task`, `form`, `choice`, `error`, or `promise`. When a file marks at least one name `shared`, an opener sees only those names. When it marks none, the opener sees every name that file defines. `open "path" sharing a, b.` keeps only those names, and a name that is not published is `` `a` is not shared by `path` ``. A name the opener does not see is an undefined variable. The opened file itself can still call its private names.

## Standard library

These names exist before any program runs. They are not values.

| Call | Result |
| --- | --- |
| `show value.` | Writes `value` and a newline. Returns `none`. `show` is also a statement. |
| `len(value)` | Length of a list or set, characters in text, or bytes. |
| `abs(number)` | Absolute value. The result has the same numeric type. |
| `floor(number)`, `ceil(number)`, `round(number)` | A `whole`. `round` uses half away from zero. A whole input is unchanged. A result outside the whole range is `integer overflow`. |
| `sqrt(number)` | A `real`. A negative input is `square root of a negative number`. |
| `pow(base, exponent)` | A `real`. Both arguments are numbers. |
| `sin(number)`, `cos(number)`, `log(number)`, `exp(number)` | A `real`. `log` is the natural logarithm and rejects a non-positive input. |
| `pi()`, `e()` | The constants, as `real`. |
| `min(a, b)`, `max(a, b)` | The smaller or larger number. A whole paired with a real promotes to real. |
| `push(list, value)` | A new list with `value` appended. |
| `text(value)` | The display text of any value. |
| `whole(value)` | A whole from a whole, a real truncated toward zero, or a decimal text. Text that is not an integer is `invalid integer`. A real outside the whole range is `integer overflow`. |
| `assert(condition)` | Returns `none` when `condition` is `yes`. A `no` condition is `assertion failed`. |
| `read(path)` | `outcome of text, text`. `done` is the file text. `stuck` is why the file could not be read. |
| `lines(path)` | `outcome of list of text, text`. `done` is the lines of the file. A final empty line after a trailing newline is omitted. An empty file is `list[]`. |
| `split(text, sep)` | A list of texts. An empty separator splits into characters. |
| `join(parts, sep)` | Joins a list of texts with `sep`. An empty list joins to `""`. |
| `contains(text, part)` | `yes` when `part` occurs in `text`. |
| `trim(text)` | `text` with whitespace removed from both ends. |
| `put(table, key, value)` | A new table. A key already present keeps its place and takes the new value. |
| `get(table, key)` | `got of value` or `miss`. |
| `keys(table)` | The keys in insertion order. |
| `write(path, text)` | `outcome of none, text`. `done` means the file was written. `stuck` is why it could not be written. |
| `replace(text, from, to)` | `text` with every `from` replaced by `to`. |
| `starts(text, prefix)`, `ends(text, suffix)` | `yes` when the text starts or ends with that piece. |
| `find(text, part)` | `got of` the character index, or `miss`. |
| `repeat(text, n)`, `pad(text, width)`, `pad_left(text, width)` | Repeated text, or text padded with spaces to `width`. |
| `lower(text)`, `upper(text)` | Lowercase or uppercase text. |
| `pop(list)` | `got of pair[last, rest]`, or `miss` when the list is empty. |
| `insert(list, index, value)`, `remove(list, index)` | A new list. An index outside the list is a runtime error. |
| `reverse(list)`, `sort(list)`, `unique(list)`, `flatten(lists)` | A new list. `sort` accepts whole, real, or text of one type. |
| `sort_by(list, order)` | A new list. `order` is a task of two items that returns a negative whole when the first item comes first. |
| `index_of(list, value)` | `got of` the index, or `miss`. |
| `has(list or set, value)` | `yes` when the value is present. |
| `enqueue`, `dequeue`, `push_front`, `pop_front` | Queue and deque operations on a list. `pop` is the stack pop. |
| `heap_push(list, value)`, `heap_pop(list)` | A binary heap stored in a list. The smallest item comes out first. |
| `drop(table, key)`, `has_key(table, key)`, `values(table)`, `entries(table)`, `merge(left, right)` | Table updates and views. `merge` keeps the left position and takes the right value. `entries` is a list of pairs. |
| `include(set, value)`, `exclude(set, value)`, `union`, `intersect`, `differ`, `members(set)` | Set updates. `members` returns the members as a list. |
| `gcd(a, b)`, `clamp(value, low, high)` | Greatest common divisor, and a value limited to the range. |
| `seed(n)`, `random()`, `random_whole(low, high)` | A seedable generator. `random` is a real from 0 up to but not including 1. `random_whole` includes both ends. |
| `now()`, `sleep(ms)`, `stamp(ms)`, `stamp_in(ms, zone)`, `parse_stamp(text)` | Milliseconds since 1970, a pause, and ISO-8601 stamps. `zone` is `Z` or a fixed offset such as `+07:00`. |
| `exists(path)`, `delete(path)`, `rename(from, to)`, `copy(from, to)`, `list_dir(path)`, `make_dir(path)`, `meta(path)` | File and directory operations. `list_dir` returns sorted names. `meta` is `pair[size, is_dir]`. Failures are `stuck`. |
| `append(path, text)`, `read_bytes(path)`, `write_bytes(path, bytes)`, `read_chunk(path, offset, count)` | Append text, read or write bytes, and read a slice of a file. |
| `temp_file()`, `temp_dir()` | `outcome of text, text` naming a new temporary file or directory. |
| `join_path(a, b)`, `parent(path)`, `file_name(path)`, `extension(path)`, `absolute(path)`, `normalize_path(path)` | Path pieces. `absolute` is an outcome. |
| `args()`, `input()`, `shout(value)` | Arguments after the file name, one line of standard input (`miss` at the end), and a line on standard error. |
| `env(name)` | `got of` the environment value, or `miss`. |
| `run(program, args)` | `outcome of pair of whole, pair of text, text`: exit code, standard output, and standard error. |
| `halt(code)` | Stops the program. `jtminus run` exits with that status. |
| `log_line(level, message)` | Writes `level: message` to standard error. |
| `assert_eq(left, right)` | Passes when the values are equal. A failure prints both values. |
| `matches(text, pattern)`, `capture(text, pattern)` | A pattern of literals, `.`, `*`, `+`, `?`, `^`, `$`, `[...]`, `\d`, `\w`, and `\s`. `capture` returns the first whole match. |
| `csv(text)`, `to_csv(rows)` | CSV rows. A quoted field may contain a comma, a quote, or a newline. |
| `bytes(text)`, `utf8(bytes)`, `hex(bytes)`, `unhex(text)`, `base64(bytes)`, `unbase64(text)` | Bytes and their text encodings. |
| `sha256(bytes)` | The SHA-256 digest as lowercase hex. |
| `gzip(bytes)`, `gunzip(bytes)` | Gzip compression. A failure is `stuck`. |
| `to_json(value)` | JSON text for a whole, real, flag, text, none, list, table with text keys, or maybe. |
| `json_get(text, path)` | `outcome of text, text`. The path is dotted. A list index is a decimal segment. |
| `tcp_listen(port)`, `tcp_accept(id)`, `tcp_connect(host, port)`, `tcp_send(id, text)`, `tcp_recv(id)`, `tcp_close(id)` | Local TCP. A handle is a `whole`. Failures are `stuck`. |
| `http_get(url)`, `http_post(url, body)` | `outcome of text, text`. `done` is JSON with `status` and `body`. `https` uses TLS. |
| `http_serve(port)`, `http_next(id)`, `http_path(id)`, `http_method(id)`, `http_body(id)`, `http_reply(id, status, body)` | A small HTTP server on `127.0.0.1`. |
| `http_open(url)`, `http_chunk(id)`, `sse_next(id)` | A streaming response. `sse_next` returns the next `data:` event, or empty text at the end. |
| `tls_connect(host, port)`, `tls_send`, `tls_recv`, `tls_close` | A TLS client that checks the server certificate. |
| `ws_connect(url)`, `ws_accept(request)`, `ws_send`, `ws_recv`, `ws_close` | WebSocket text frames. |
| `db_open(path)`, `db_exec(id, sql)`, `db_query(id, sql)`, `db_close(id)` | SQLite. `db_query` returns a JSON list of rows. `db_exec` can run several statements. |
| `pg_open(url)`, `pg_exec`, `pg_query`, `pg_close` | Postgres without TLS. A missing server is `stuck`. |
| `model_reply(prompt)`, `model_stream(prompt)` | Calls `JTMINUS_MODEL_URL` with `JTMINUS_MODEL_KEY`. Read a stream with `sse_next`. `examples/chat.jtm` joins the streamed pieces into one reply. |
| `hmac(key, data)`, `random_bytes(n)`, `secret_hash(password, salt)`, `secret_ok(password, salt, hash)` | HMAC-SHA256, random bytes, and a salted password hash. |
| `config_read(path)` | `outcome of text, text`. `done` is a JSON object of `key=value` lines. |
| `job_push(text)`, `job_pop()` | An in-memory job list. `job_pop` is `miss` when the list is empty. |
| `screen_clear()`, `screen_at(row, col, text)` | Terminal drawing with ANSI escapes. |

A relative path is resolved from the file that is running. In the REPL it is resolved from the current directory. An absolute path is used as written.

## Tasks

```
task name (param, ...) [type].
  body
.name
param = name [: type]
```

Tasks are top-level and visible throughout the chunk, including their own bodies. A task name used as a value has the task's type. A nested `task name` is a syntax error. A nested `task (params)` is a closure. Duplicate parameters are errors. Calls pass arguments by value and must match the parameter count, including calls through a task value and calls to a task opened from another file. `yield expr.` leaves the task. Otherwise the body value is the result. `yield` outside a task is an error. The call stack is limited to 64 frames.

## Names and failures

The calls in the standard library table are built in. A user binding may hide a built-in name. Any other missing name is an undefined variable. Task names and built-ins are not assignment targets. A built-in cannot be passed as a value. A task name can.

A chunk that fails to parse, resolve, type-check, or run does not keep the bindings it introduced. Output that was already printed stays.

## Programs and the REPL

`jtminus run file.jtm` compiles the chunk to bytecode and executes it. Arguments after the file, or after `--`, are the list `args()` returns. The final value is not printed. The bytecode runner agrees with the tree-walk interpreter, including a call stack of 64 frames. `show` writes the display form and a newline. `jtminus check file.jtm` type-checks that file and the files it opens, and does not run them. Errors include a code such as `E0101`, the file name, line, column, source line, carets, and a `help:` line. A file can report more than one error. `jtminus explain E0101` prints the catalog entry. `JTMINUS_BEGINNER=1` prints that entry after the error. The process exits with status 1.

`jtminus test file.jtm` runs the file, then calls each task whose name starts with `test_` and that takes no parameters. A filter keeps only names that contain it. A name that starts with `test_skip_` is printed as `skip` and is not called. When the file defines `task setup ().`, that task runs before each test. A task such as `task test_add (n: whole).` is reported as `a test takes no arguments` and is not called. `assert` is the usual check. One failure does not skip the remaining tests. The command prints `ok name` or `fail name`, then `N passed, M failed`. It exits with status 1 when any test fails or the file itself fails to type-check. A file with no `test_` tasks prints `0 tests` and exits with status 0. Tasks named `test_` in an opened file are not part of this run. The file's top level runs as setup, so a test file should not print there.

`jtminus fmt file.jtm` parses the file and writes it back in a stable layout: two-space indents, spaces around operators, and a trailing newline. `note` comments that are outside strings are kept. Running `jtminus fmt` again does not change the file. A syntax error is printed and the file is left as it was.

`jtminus new name` creates `name/jt.pkg` and `name/main.jtm`. `jt.pkg` is a line file: `name`, `main`, and zero or more `depend alias path` lines. `jtminus add path` appends a `depend` line whose alias is the last part of the path. `jtminus build` type-checks the `main` file of the `jt.pkg` in the current directory. `jtminus lint file.jtm` type-checks the file, then warns when a `hold` name appears only once. `jtminus doc file.jtm` prints each task and the `note` lines just above it. `jtminus debug file.jtm` runs the file and prints `trace name` on standard error when a task is called. `jtminus playground` serves a page on `127.0.0.1:7373` that runs a program and shows what it printed. The VS Code extension in `editors/vscode` starts `jtminus lsp`. `jtminus bench` times Fibonacci, a counting loop, and a list build on the bytecode VM and the tree walk. The same interpreter also builds for `wasm32-wasip1`.

`jtminus lsp` reads Language Server Protocol messages from standard input. Each message is `Content-Length: N` and then N bytes of JSON. The server answers `initialize` with full-document sync, hover, completion, go to definition, and semantic tokens. It publishes `textDocument/publishDiagnostics` when a document opens or changes, and answers `textDocument/hover` when the cursor is on an error. The diagnostic message is the same sentence `jtminus check` prints, followed by `help:` and the fix. Semantic tokens paint keywords, `note` comments, text, numbers, and calls. `shutdown` then `exit` ends the process. A request the server does not handle returns a null result.

With no arguments, `jtminus` reads entries from standard input. The prompt is `> `. An entry may span lines until strings and brackets are closed and the parser accepts the text. A finished mistake is complete, so the REPL shows the error. A non-`none` value is printed. Bindings and tasks survive across entries.

Display forms: integers in decimal, reals in their decimal form, `yes` and `no`, text contents, `none`, lists as `list[1, 2, 3]`, sets as `set[1, 2]`, bytes as `bytes` followed by hex, tables as `table[k: v]`, forms as `Name with field: value`, `got of` / `miss` / `done of` / `stuck of`, other choices as `Name's Variant of value`, tasks as `task`, and ranges as `0..10`.

## Self-hosted compiler

`examples/selfhost.jtm` is a JT- program that lexes, parses, checks calls, compiles bytecode, and runs that bytecode. With no arguments it runs `show 20 + 22.` and `show 6 * 7.` and prints `42` twice. `jtminus run examples/selfhost.jtm -- file.jtm` reads `file.jtm` beside the compiler and runs it on that VM. The subset is tasks, `hold`, `redo`, `show`, `yield`, `ask`, `repeat`, `each`, `skip`, `leave`, lists, slices, text, forms, `pick`, and the calls the file implements, including `len`, `push`, `text`, `whole`, `contains`, `read`, and `args`. `&&` and `||` stop at the first side that decides the result. A string literal accepts `\n`, `\t`, `\r`, `\\`, and `\"`. The Rust engine remains the reference for the full language. Running the compiler on `examples/selfhost.jtm` itself prints the same two lines.
