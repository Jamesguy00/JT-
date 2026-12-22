# Migration notes

On 17 December 2026 the surface became Seal. Older spellings such as `let`, `fn`, `print`, and `//` are not JT-.

| Earlier | Seal |
| --- | --- |
| `let` | `hold` |
| `fn` | `task` |
| `print` | `show` |
| `if` | `ask` |
| `while` | `repeat while` |
| `//` | `note` |

`examples/sample.tiny` is a program in the hosted tiny language. It is not JT-, and it keeps `let` and `//`.

A file that used to `import` now uses `open`. A package name comes from `jt.pkg`.
