# Contributing

JT- is MIT licensed. See `LICENSE`.

## Before a change

Read `SPEC.md` for the language that runs today, `ROADMAP.md` for what is done, and `DECISIONS.md` for choices that are already locked. A change to syntax, a standard-library name, or an error message needs a matching note in `SPEC.md`. A choice the language leaves open goes in `DECISIONS.md`.

## Checks

From the repository root:

```bash
cargo fmt --all
cargo clippy --all-targets --locked -- -D warnings
cargo test --workspace --locked
```

Every `examples/*.jtm` file should keep running, except `examples/error.jtm`, which is supposed to fail with division by zero. `examples/sample.tiny` is a program for the hosted language in `examples/tiny.jtm`.

CI runs the same checks on Linux, macOS, and Windows.

## Versioning

`CHANGELOG.md` records each release. After 1.0.0, a program that runs on 1.0 keeps the same result on later 1.x releases. A breaking change waits for the next major version.

## Pull requests

Keep a change small enough to review. Say what changed and how you checked it. Do not commit secrets, model keys, or generated release archives.
