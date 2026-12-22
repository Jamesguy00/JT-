# The JT- Book

JT- is a language for writing a program you can read out loud. A sentence ends with `.`. A block ends with the name of the thing it closes.

## Hello

```
show "hello".
```

```bash
jtminus run hello.jtm
```

## Names

```
hold n = 2.
show n + 3.
```

`hold` binds a name. `redo` changes it. Types are optional on a short program: `whole`, `real`, `flag`, and `text`.

## Tasks

```
task double (n).
  n * 2
.double

show double(4).
```

The last value in a task is the result. `yield` returns early.

## Choices

```
ask n > 0.
  show "yes".
else.
  show "no".
.ask
```

`repeat while` and `each` are the loops. `skip.` continues. `leave.` stops.

## Errors

A failed check prints the line, a caret, and a `help:` line. `jtminus explain E0101` explains an undefined name. Set `JTMINUS_BEGINNER=1` to print that explanation with the error.

## Next

- `docs/REFERENCE.md` lists the language.
- `docs/GALLERY.md` points at the examples.
- `exercises/` are checked by `jtminus test`.
- `docs/PROJECTS.md` is a longer build.
