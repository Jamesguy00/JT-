# Syntax proposal

James asked for a surface that is JT-'s own: readable, able to grow into a full language, and not a dialect of Python, Rust, or another existing language. This document gives three directions. It does not change the compiler. The binary still runs today's syntax until one direction is chosen and the parser, formatter, examples, docs, and tests are moved over.

The meanings stay as they are in `DECISIONS.md`: one integer, one float, copied values, traits when shared behaviour is needed, and no macros. Only the spelling changes. Arithmetic uses `+`, `-`, `*`, and `/` in all three directions, because those signs are the numbers themselves, not a borrowed keyword set.

Each direction has its own keywords and its own block punctuation. A program in one direction should not be mistakable for a program in another, or for a program in a mainstream language, at a glance.

**Recommendation: Seal.** A learner can read a Seal program aloud. A block ends by repeating its name (`.fib`), so a missing closer can name the block it belongs to. New features are new clauses (`promise`, `fulfill`, `open`) rather than new brackets. Ribbon is the choice if shorter programs matter more than reading aloud. Toggle is the choice if every closer should be a full word.

## What every direction has to cover

- A comment form.
- Bindings, and a later assignment to an existing binding.
- Functions, with and without a result type.
- Names for the built-in types, lists, maps, optional values, and outcomes.
- A product type (today's struct) and a sum type (today's enum).
- Pattern matching.
- A failure value that a function can return early.
- Loops over a condition and over a collection.
- Imports of a whole file and of selected names.
- The same three programs: hello, fibonacci, and a word count that reads a file, fills a map, and handles a missing file.

Types may be left off a binding when the right-hand side already has a type. A parameter and a function result are written down.

---

## Seal (recommended)

A Seal program is a sequence of sentences. A sentence ends with a period. A block is a clause: it opens with a keyword and ends with a period glued to the clause's name, as in `.fib` or `.ask`. The glued period is the signature of the language. There are no braces and no indentation rule.

### Words and marks

| Role | Spelling |
| --- | --- |
| Comment to end of line | `note` |
| New binding | `hold` |
| Replace a binding | `redo` |
| Function | `task` … `.name` |
| Return from a task | `yield` |
| Condition | `ask` … `.ask`, with `else` |
| Loop while | `repeat while` … `.repeat` |
| Loop over | `each` … `.each` |
| Skip to next item | `skip` |
| Leave a loop | `leave` |
| Product type | `form` … `.Name` |
| Sum type | `choice` … `.Name` |
| Match | `pick` … `.pick` |
| Early failure | `or back` |
| Import | `open` |
| Export | `shared` in front of `task`, `form`, or `choice` |
| Show a value | `show` |
| Field | `point's x` (apostrophe-s, no space) |
| Integer, float, bool, text, unit | `whole`, `real`, `flag`, `text`, `none` |
| List, map, optional, outcome | `list of`, `table of K to V`, `maybe of`, `outcome of T, E` |
| Optional cases | `got`, `miss` |
| Outcome cases | `done`, `stuck` |

A statement period has a space or a line break before any following word: `show "hello".` A closer has no space: `.hello` is not valid as a closer name unless a clause is named hello; the token is period immediately followed by a letter. A float always has digits on both sides of its dot (`1.5`), so `1.` is the integer `1` and a statement period. `point's x` is one field access. A quote string uses `"`, so the apostrophe is free.

`or back` is a postfix on a `maybe` or an `outcome`. It means: if this is `miss` or `stuck`, leave the current task with that value.

### Hello

```
note Say hello.
show "hello".
```

### Fibonacci

```
note Tenth fibonacci number.

task fib (n: whole) whole.
  ask n < 2.
    yield n.
  else.
    yield fib(n - 1) + fib(n - 2).
  .ask
.fib

show fib(10).
```

### Forms, choices, and matching

```
form Point.
  slot x: whole.
  slot y: whole.
  task moved (self, dx: whole) Point.
    yield Point with x: self's x + dx, y: self's y.
  .moved
.Point

choice Step.
  arm Halt.
  arm Walk of whole.
.Step

task steps (move: Step) whole.
  pick move.
    case Halt.
      yield 0.
    case Walk of n.
      yield n.
  .pick
.steps
```

### Word count

This is the third sample. It reads a file, skips blank words, stores counts in a table, and reports either the number of distinct words or why the file could not be read.

```
note Count distinct words in a text file.
note A missing file is a stuck outcome, not a crash.

open "text.jtm" sharing trim, split.

task blank (word: text) flag.
  yield word == "".
.blank

task tally (path: text) outcome of whole, text.
  hold raw = read(path) or back.
  hold words = split(trim(raw), " ").
  hold counts: table of text to whole = table[].
  each word in words.
    ask blank(word).
      skip.
    .ask
    pick get(counts, word).
      case got of n.
        redo counts = put(counts, word, n + 1).
      case miss.
        redo counts = put(counts, word, 1).
    .pick
  .each
  yield done of len(keys(counts)).
.tally

pick tally("notes.txt").
  case done of total.
    show total.
  case stuck of reason.
    show reason.
.pick
```

### Learnability

Two habits cover the page. A sentence ends with a period. A block named `ask`, `each`, or `fib` ends with `.ask`, `.each`, or `.fib`. A reader can hear the structure. The cost is more words than a symbol-heavy language, and `'s` for fields has to be taught once.

### How it grows

Shared behaviour is a `promise`, fulfilled for one type:

```
promise Show.
  task show (self) text.
.Show

fulfill Show for Point.
  task show (self) text.
    yield "point".
  .show
.Show

shared task present <T: Show> (value: T) text.
  yield value's show().
.present
```

An iterator is a `promise Next <T>` whose `task next` yields `outcome of T, Self` or a pair clause once pairs exist. `each` already walks lists, text, ranges, and tables; a type that fulfills `Next` becomes walkable too. A file exports only `shared` names. `open "pkg" sharing tally.` brings in one of them. `open "pkg".` brings in every shared name. A private task stays in the file and can still be called from that file.

---

## Ribbon

Ribbon is the compact direction. A block is wrapped in `<|` and `|>`, two marks that do not appear in C-family languages. The first word of a declaration says what it is. Indentation is optional and is not part of the grammar. Comparison stays `<` and `>`. The fences are always the two-character tokens `<|` and `|>`, so they never split into a comparison plus a bar.

Type parameters use square brackets, not angle brackets, so `<` has no second job: `define id [T] (x is T) gives T`.

### Words and marks

| Role | Spelling |
| --- | --- |
| Comment to end of line | `%%` |
| New binding | `keep` |
| Replace a binding | `<-` |
| Function | `define` … `gives` … `<\|` … `\|>` |
| Return | `give` |
| Condition | `if` … `<\|` … `\|> else <\|` … `\|>` |
| Loop while | `repeat` … `<\|` … `\|>` |
| Loop over | `over` … `<\|` … `\|>` |
| Skip / leave | `next`, `break` |
| Product type | `shape` |
| Sum type | `kind` |
| Match | `fit` |
| Early failure | `take x from expr else give stuck` |
| Import | `use` |
| Export | `shared` before `define`, `shape`, or `kind` |
| Show a value | `show` |
| Field | `self:x` (colon, no space) |
| Types | `whole`, `real`, `flag`, `text`, `none` |
| List, map, optional, outcome | `list whole`, `table text to whole`, `maybe`, `outcome whole or text` |
| Optional cases | `got`, `miss` |
| Outcome cases | `done`, `stuck` |

`self:x` is a field only when the colon has no space on either side. A type is written with `is`, so a colon is not a type mark. A constructor uses equals for named slots: `Point(x = 1, y = 2)`.

### Hello

```
%% Say hello.
show "hello"
```

### Fibonacci

```
%% Tenth fibonacci number.
define fib (n is whole) gives whole <|
  if n < 2 <|
    give n
  |> else <|
    give fib(n - 1) + fib(n - 2)
  |>
|>

show fib(10)
```

### Shapes, kinds, and matching

```
shape Point <|
  has x is whole
  has y is whole
  define moved (self, dx is whole) gives Point <|
    give Point(x = self:x + dx, y = self:y)
  |>
|>

kind Step <|
  Halt
  Walk of whole
|>

define steps (move is Step) gives whole <|
  fit move <|
    Halt -> give 0
    Walk of n -> give n
  |>
|>
```

### Word count

```
%% Count distinct words in a text file.
%% A missing file is a stuck outcome, not a crash.

use "text.jtm" take trim, split

define blank (word is text) gives flag <|
  give word == ""
|>

define tally (path is text) gives outcome whole or text <|
  take raw from read(path) else give stuck
  keep words = split(trim(raw), " ")
  keep counts is table text to whole = table[]
  over word in words <|
    if blank(word) <|
      next
    |>
    fit get(counts, word) <|
      got of n -> counts <- put(counts, word, n + 1)
      miss -> counts <- put(counts, word, 1)
    |>
  |>
  give done of len(keys(counts))
|>

fit tally("notes.txt") <|
  done of total -> show total
  stuck of reason -> show reason
|>
```

### Learnability

The fences are the new habit. Once `<|` means "open" and `|>` means "close", `if`, `repeat`, and `define` all work the same way. Programs are shorter than Seal. The cost is that the fences must be memorised, and a missing `|>` is a symbol rather than a name. `take … from … else give stuck` is a sentence inside a compact language, which is deliberate: failure should be visible.

### How it grows

```
promise Show <|
  define show (self) gives text
|>

fulfill Show for Point <|
  define show (self) gives text <|
    give "point"
  |>
|>

shared define present [T is Show] (value is T) gives text <|
  give value:show()
|>
```

`use "pkg" take tally` is a selective import. `use "pkg"` takes every `shared` name. A `promise Next [T]` with `define next (self) gives maybe (T, Self)` is what `over` looks for after lists, text, ranges, and tables. Pairs, written `(a, b)`, are part of this growth and use parentheses, which Ribbon does not use as blocks.

---

## Toggle

Toggle is the explicit direction. Every opener has a closer made by gluing `un` to the front of that opener: `func` ends at `unfunc`, `branch` ends at `unbranch`. The closer is one keyword, not two words. A space in `un func` is a parse error, which keeps `un` from being an ordinary name prefix. Indentation is ignored.

This direction spends the most ink. It is the one to pick if a program should still be obvious after it has grown traits, modules, and several nested matches.

### Words and marks

| Role | Spelling |
| --- | --- |
| Comment to end of line | `..` |
| New binding | `keep` |
| Replace a binding | `set` |
| Function | `func` … `unfunc` |
| Parameters and result | `in`, `out` |
| Return | `back` |
| Condition | `branch` … `yes` / `no` … `unbranch` |
| Loop while | `while` … `unwhile` |
| Loop over | `loop` … `unloop` |
| Skip / leave | `onward`, `quit` |
| Product type | `record` … `unrecord` |
| Sum type | `variant` … `unvariant` |
| Match | `case` … `uncase` |
| Early failure | `else back` after a call |
| Import | `use` … `only` |
| Export | `open` in front of `func`, `record`, or `variant` |
| Show a value | `say` |
| Field | `self~x` |
| Types | `whole`, `real`, `flag`, `text`, `none` |
| List, map, optional, outcome | `list-of whole`, `map-of text whole`, `option-of`, `result-of whole text` |
| Optional cases | `have`, `empty` |
| Outcome cases | `pass`, `fail` |

`..` starts a comment, so a range is `from 0 to n`, not `0..n`. `self~x` is a field. `~` is not used for anything else.

### Hello

```
.. Say hello.
say "hello"
```

### Fibonacci

```
.. Tenth fibonacci number.
func fib
  in n whole
  out whole
  body
    branch n < 2
      yes
        back n
      no
        back fib(n - 1) + fib(n - 2)
    unbranch
  unbody
unfunc

say fib(10)
```

### Records, variants, and matching

```
record Point
  field x whole
  field y whole
  func moved
    in self
    in dx whole
    out Point
    body
      back Point x (self~x + dx) y self~y
    unbody
  unfunc
unrecord

variant Step
  tag Halt
  tag Walk whole
unvariant

func steps
  in move Step
  out whole
  body
    case move
      Halt
        back 0
      Walk n
        back n
    uncase
  unbody
unfunc
```

### Word count

```
.. Count distinct words in a text file.
.. A missing file is a fail result, not a crash.

use "text.jtm" only trim, split

func blank
  in word text
  out flag
  body
    back word == ""
  unbody
unfunc

func tally
  in path text
  out result-of whole text
  body
    keep raw read(path) else back
    keep words split(trim(raw), " ")
    keep counts map-of text whole
    loop word words
      branch blank(word)
        yes
          onward
      unbranch
      case get(counts, word)
        have n
          set counts put(counts, word, n + 1)
        empty
          set counts put(counts, word, 1)
      uncase
    unloop
    back pass len(keys(counts))
  unbody
unfunc

case tally("notes.txt")
  pass total
    say total
  fail reason
    say reason
uncase
```

### Learnability

There is one closing rule, and the closer says what it closes, in a full word. A beginner can match `func` to `unfunc` without learning a symbol. The cost is line count. Fibonacci is twice as tall as the Ribbon version. Nested `branch` and `case` stay readable because each `un` line is a landmark, and they get tiring to type.

### How it grows

```
promise Show
  func show
    in self
    out text
  unfunc
unpromise

fulfill Show Point
  func show
    in self
    out text
    body
      back "point"
    unbody
  unfunc
unfulfill

open func present
  type T Show
  in value T
  out text
  body
    back value~show()
  unbody
unfunc
```

`use "pkg" only tally` imports one open name. `use "pkg"` imports every `open` name. `loop` walks a value that fulfills `promise Next`, whose `func onward` returns `option-of` a pair of the item and the next walker. The `un` rule means a new form, such as `channel` / `unchannel` later, does not need a new bracket.

---

## Side by side

| | Seal | Ribbon | Toggle |
| --- | --- | --- | --- |
| Look | Sentences and named closers | Short headers and `<\| \|>` fences | Labeled blocks and `un` closers |
| Hello | `show "hello".` | `show "hello"` | `say "hello"` |
| Block closer | `.fib`, `.ask` | `\|>` | `unfunc`, `unbranch` |
| Binding | `hold n: whole = 1.` | `keep n is whole = 1` | `keep n whole` |
| Failure | `or back` | `take x from e else give stuck` | `else back` |
| Best at | Reading and teaching | Writing a lot, once the fences are familiar | Large nested programs |
| Typing cost | Medium | Low | High |

Hello and fibonacci, in the same order:

Seal

```
show "hello".
```

```
task fib (n: whole) whole.
  ask n < 2.
    yield n.
  else.
    yield fib(n - 1) + fib(n - 2).
  .ask
.fib
```

Ribbon

```
show "hello"
```

```
define fib (n is whole) gives whole <|
  if n < 2 <|
    give n
  |> else <|
    give fib(n - 1) + fib(n - 2)
  |>
|>
```

Toggle

```
say "hello"
```

```
func fib
  in n whole
  out whole
  body
    branch n < 2
      yes
        back n
      no
        back fib(n - 1) + fib(n - 2)
    unbranch
  unbody
unfunc
```

## Why Seal

Seal is the one to migrate to if the language should feel like its own thing to a new reader and still have room for traits, bounds, iterators, and modules. The closer carries the name of the block, which gives the parser a hard boundary and gives an error message something specific to point at. Ribbon is the right switch if the fences feel clearer after reading the samples. Toggle is the right switch if the `un` words feel clearer than `.ask`.

Today's `fn`, `let`, `struct`, `enum`, `match`, and `import` stay in the compiler until that choice is made.
