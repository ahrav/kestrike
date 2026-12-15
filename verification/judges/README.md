# kestrike-judges

The library of the verification contract's judges. A judge decides one row
of `verification/ledger.json` per run: it runs one cargo test on a fresh
scratch copy of the tree, decides the outcome from the tool's recorded
output, and writes one receipt. This crate holds the parts every lane's
judge shares: the phase runner, the verdict on libtest's lines, the strict
reads of the ledger and the project file, and the receipt's paths.

## Outcomes

| Exit | Outcome | When |
| --- | --- | --- |
| 0 | `credited` | `test PATH ... ok` once in the binary of P's `Running` line, `test result: ok. 1 passed; 0 failed` there, `0 passed; 0 failed` in each other binary, no line that starts `not run:` in P's binary's block, which holds what `--show-output` prints under `---- PATH stdout ----`, and cargo's exit 0 |
| 1 | `mismatch` | `test PATH ... FAILED`, named by its `panicked at` place and message; an unmet witness: no binary of P ran, P's binary ran no test `PATH`, `test PATH ... ignored`, or a `not run:` line; a test of another binary passed or failed |
| 2 | `tool-failure` | a refusal; a version that differs from its pin; a failed probe or build; output outside libtest's forms; a child ended by a signal the judge did not send, other than SIGKILL; a fault of the judge |
| 3 | `incomplete` | a deadline (124), the judge's SIGINT (130) or SIGTERM (143), a child or P's test binary ended by a SIGKILL the judge did not send (137) |

`verdict::libtest` pairs the k-th `Running` line of cargo's standard error
with the k-th block of libtest's standard output, from its `running N tests`
line to its `test result:` line. A binary of P is the one whose file is
`<stem>-<16 hex digits>`.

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

## The ledger, the project file and the receipt

`ledger::row` reads the one row whose `id` is the row id: no row, several
rows, a row with no string `id`, and a row with no string `judge` are
refused. A JSON key that occurs twice in an object and trailing text are
refused. `ledger::pins` reads the one `tools` list of
`verification/project.yaml`, each item `- <name> <version>`, and refuses a
repeated tool, another item form and a wanted tool with no pin. A read
refuses what is no regular file, a FIFO included, and a file of more than
64 MiB.

`receipt::target` takes a receipt path `FILE` that must not exist and
whose directory must lie outside the root; `receipt::reserve` makes
`FILE.evidence/` at mode 0700, which fails where any entry stands at that
name. `receipt::publish` writes the receipt beside `FILE`, syncs it, then
links it to `FILE`, which fails where `FILE` exists.

## Checks

The crate stands in a workspace of its own, with its own `Cargo.lock`, so no
job of the root workspace builds it. Run its cases with

```sh
cargo test --locked --manifest-path verification/judges/Cargo.toml --target-dir <outside the tree>
cargo clippy --locked --manifest-path verification/judges/Cargo.toml --all-targets --target-dir <outside the tree> -- -D warnings
rustfmt --edition 2024 --check verification/judges/src/*.rs
```

The cases run no cargo test of the repository: the verdict cases decide
recorded libtest output, and the phase cases run `sh` stand-ins.
