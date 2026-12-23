# Language reference

`SPEC.md` is the full description of what runs. This page is the short map. The version is 1.0.0. `CHANGELOG.md` records the stability promise.

## Sentences

`hold`, `redo`, `show`, `ask`, `repeat`, `each`, `yield`, `fail`, `skip`, `leave`, `pick`.

## Types

`whole`, `real`, `flag`, `text`, `bytes`, `none`, `list of T`, `set of T`, `table of K to V`, `maybe of T`, `outcome of T, E`, `pair of A, B`.

## Items

`task`, `form`, `choice`, `error`, `promise`, `fulfill`, `open`.

## Commands

`run`, `check`, `test`, `fmt`, `lint`, `doc`, `debug`, `new`, `add`, `build`, `playground`, `bench`, `explain`, `lsp`.

## Diagnostics

Every error has a code. `E0001` syntax, `E0101` undefined name, `E0201` type, `E0301` division by zero, `E0302` overflow, `E0303` index, `E0401` file, `W0001` unused binding, `E0900` other.
