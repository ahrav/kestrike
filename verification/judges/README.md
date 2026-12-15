# kestrike-judges

The library of the verification contract's judges. A judge decides one row
of `verification/ledger.json` per run: it runs one cargo test on a fresh
scratch copy of the tree, decides the outcome from the tool's recorded
output, and writes one receipt. This crate holds the parts every lane's
judge shares. This part holds the outcome types and the strict reads of the
ledger and the project file; the phase runner, the verdict on libtest's lines
and the receipt's paths stand beside them.

## The ledger and the project file

`ledger::Root` holds a checkout's root open, and `ledger::row` and
`ledger::pins` open their file beneath it: a path that an absolute name, a
`..` or a symbolic link would take out of the root is refused, as is a link
with an absolute target, and a relative link that stays beneath it is
followed. A descriptor 0 that `openat2` returns while descriptor 0 was open
before is refused and left open, and `openat2` is retried up to 8 times on
`EINTR` or `EAGAIN`. `ledger::row` reads the ledger of
schema 1 and the one row whose `id` is the row id: another schema, no row,
several rows, a row with no string `id`, and a row with no string `judge`
are refused. A JSON key that occurs twice in an object and trailing text are
refused. `ledger::pins` reads the one `tools:` block list of the project
file, each item `- <name> <version>` at the first item's indentation (a plain
name, and a version of one or more words, such as TLC's `2.0 2026-10-06`,
that opens with no YAML indicator and holds no `: `), and
refuses a top-level line that is no `<key>:` entry with a plain key of ASCII
letters, digits, `_`, `-` and `.`, an indentation of another character than
a space, a `tools` key with a value, a top-level quoted or flow value that
its line leaves open, a second `tools:` list, a repeated
tool, another item form, a tools item with a space character other than a
space or a tab, a line break other than a line feed (a carriage return but
the one that ends a line before its line feed, a
vertical tab, a form feed, U+001C to U+001E, U+0085, U+2028 and U+2029) and
a wanted tool with
no pin. A `#` opens a comment at a line's start or after a space or a tab,
and a line's end loses its spaces and tabs alone. A read refuses what is no
regular file, a FIFO included, and a file of more than 64 MiB; `ledger::row`,
`ledger::pins` and `ledger::json` refuse a document of more than 16 MiB
before they decode it, and `ledger::row` and `ledger::json` refuse a JSON
document of more than 1,048,576 values, nested ones included, as they
decode it.

## Checks

The crate stands in a workspace of its own, with its own `Cargo.lock`, so no
job of the root workspace builds it. Run its cases with

```sh
cargo test --locked --manifest-path verification/judges/Cargo.toml --target-dir <outside the tree>
cargo clippy --locked --manifest-path verification/judges/Cargo.toml --all-targets --target-dir <outside the tree> -- -D warnings
rustfmt --edition 2024 --check verification/judges/src/*.rs
```

The cases run no cargo test of the repository.
