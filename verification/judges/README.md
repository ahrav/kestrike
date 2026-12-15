# kestrike-judges

The library of the verification contract's judges. A judge decides one row
of `verification/ledger.json` per run: it runs one cargo test on a fresh
scratch copy of the tree, decides the outcome from the tool's recorded
output, and writes one receipt. This crate holds the parts every lane's
judge shares. This part holds the phase runner and the strict reads of the
ledger and the project file; the verdict on libtest's lines and the receipt's
paths stand beside them.

## Phases

`phase::run` starts one phase's program in a process group of its own, with
`stdin` closed and `stdout` and `stderr` copied into `<name>.out` and
`<name>.err`. It writes the group id into `<name>.pgid` and the phase's end
into `<name>.status`, one line of `exit N`, `signal N` (a signal the judge did
not send), `sent 124`, `sent 130`, `sent 143` or `unstarted`. The program gets
`PATH`, `HOME`, `TMPDIR`, `RUSTUP_HOME`, `CARGO_HOME` and
`SPDK_PKG_CONFIG_PATH` from the judge and the phase's own variables; every
other variable is cleared. Its child has a parent-death SIGKILL.

A phase's deadline is a count of whole seconds on `CLOCK_MONOTONIC`, the
clock of Rust's `Instant` on Linux, which stops while the host is suspended.
It runs from the spawn to the program's exit and the end of both its output
streams. On expiry, or once the judge's stop flag holds SIGINT or SIGTERM,
the phase sends SIGTERM to the group, SIGKILL to the group a grace of whole
seconds after that send, and records 124, 130 or 143. The program's exit is
observed with `WNOWAIT` and reaped after the last signal to its group, so
the group id stays the program's while the phase signals it.

## The ledger and the project file

`ledger::row` reads the one row whose `id` is the row id: no row, several
rows, a row with no string `id`, and a row with no string `judge` are
refused. A JSON key that occurs twice in an object and trailing text are
refused. `ledger::pins` reads the one `tools` list of
`verification/project.yaml`, each item `- <name> <version>`, and refuses a
repeated tool, another item form and a wanted tool with no pin. A read
refuses what is no regular file, a FIFO included, and a file of more than
64 MiB.

## Checks

The crate stands in a workspace of its own, with its own `Cargo.lock`, so no
job of the root workspace builds it. Run its cases with

```sh
cargo test --locked --manifest-path verification/judges/Cargo.toml --target-dir <outside the tree>
cargo clippy --locked --manifest-path verification/judges/Cargo.toml --all-targets --target-dir <outside the tree> -- -D warnings
rustfmt --edition 2024 --check verification/judges/src/*.rs
```

The cases run no cargo test of the repository: the phase cases run `sh`
stand-ins.
