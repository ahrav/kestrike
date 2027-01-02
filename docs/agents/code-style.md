# Code style

Read this before changing Rust code, as `AGENTS.md` directs. rustfmt, run on
every tracked Rust file with the edition in `rustfmt.toml`, and
`cargo clippy -- -D warnings` enforce formatting and lints; `AGENTS.md` holds
the commands. For everything this file does not state, follow the
[Rust API Guidelines](https://rust-lang.github.io/api-guidelines/) and the
[Google Rust style guide](https://google.github.io/styleguide/rustguide.html).

Project conventions:

- Protocol and identity values are newtypes (`Epoch(u32)`) so distinct
  concepts cannot be swapped.
- Library code returns `Result<T, E>` with a domain error enum. `panic!` and
  `unreachable!` mark invariants that correct code cannot violate; document the
  invariant at the site.
- A host program writes each line with `write!` or `writeln!` on a locked
  standard stream and decides what a failed write means at that site:
  `println!`, `eprintln!`, `print!` and `eprint!` panic where the stream
  refuses the write, which ends the program at status 101. A line that
  standard error refuses leaves the exit status as the program's table gives
  it. A report that standard output refuses never exits 0: the program
  writes one line that names the stream on standard error and exits at a
  nonzero status of its table. A case starts the program over `/dev/full`, a
  pipe whose reader has gone and a closed descriptor, and reads the status.
  A step that has to end where standard error takes no byte writes its
  diagnostics through a bounded writer in the place of the locked stream,
  as `complained` of `crates/kestrike/src/native/hosted.rs` does: the
  lines are a best effort that the step waits on once, for a stated time,
  with no promise of delivery and no second try, the status stands whether
  or not a line went out, and its cases hold a stalled stream, a full pipe
  whose reader is open, apart from a failed one and from one that is not
  there.
- Every module file opens with a `//!` comment stating its purpose and the
  invariants it owns. Protocol code names the invariant it upholds and cites
  the paper where the mapping is not obvious. `///` comments follow
  [the comment rules](comments.md).
- A new module with submodules uses `name/mod.rs`; extend an existing module in
  its current layout. [Design principles](design.md#module-organization) say
  what a `mod.rs` holds.
- Unit tests live in `#[cfg(test)]` modules: inline, in a sibling
  `<module>_tests.rs`, or in `<module>_tests/<case>/tests.rs`. Cross-module and
  multi-process tests live in `crates/<crate>/tests/`.
- A test is named for the property it asserts, with no `test_` prefix, and
  asserts that property directly. [`REVIEW.md`](../../REVIEW.md#tests-and-evidence)
  states what a test must reject to count as evidence.
- A new `#[test]` of the lab tests of `kestrike-owner` (`lab_tests.rs`, `run/tests.rs` and
  `supervise_tests.rs` under `crates/kestrike-aws/src/bin/kestrike-owner/`) adds its name to
  `LAB_CASES` of `scripts/rust-lane.sh` in the same change, at its place in the order of those files.
  A case of `rust_lane_text` compares the two lists.
