# 2027-01-01. The selector takes a Cargo test command, and each name behind it, as Cargo and the test executable run them

`bash scripts/tool.sh select-tests check` takes each test path of
`scripts/rust-lane.sh` with the command that runs it. `cargo_test` of
`crates/kestrike-tools/src/selector/check.rs` reads the command. Each part
below is one change, and quotes the words that it replaces in the entry of
2026-12-21 under "Tests" in [Decisions](../DECISIONS.md) that opens
"`bash scripts/tool.sh select-tests check` judges each path". That entry
stays as written. The runs that the reasons cite are of Cargo 1.99.0 on a
package of a few empty tests, on an aarch64 Linux host.

**A flag is no value of `-p`, `--package` or `--test`, and `--doc` stands
beside no other target.** The reader takes no command in which one of these
three options has a value that opens with `-`, as in `-p --workspace --lib`
and `--lib --test --no-run`, and none with `--doc` beside `--lib`,
`--benches`, `--tests`, `--all-targets` or a `--test`. A path on such a line
is one that no command explains. This narrows the entry's words "names the
package, once, by a bare name of ASCII letters, digits, `-` and `_`", and the
same words on a `--test` value in the decision of 2026-12-31 on
[`--benches` and a plain `--test` target](2026-12-31-1704-benches-and-plain-test-target.md).
Reason: Cargo ends each of these commands with an error and runs no test,
and a name on such a line answered for its keeper.

One limit stands. A plain line of the lane's `step` form that holds `--doc`
beside `--tests` or a `--test` is a documentation step to `documented`, which
asks for the text `--lib` alone. Its path gets no credit and no refusal, and
Cargo ends the step with its error.

**The test executable's `-Z` and an option without its value run no test.**
The reader takes no command that holds `-Z` behind its `--`, also as `--Z`,
glued to its value or in a group of short options as `-qZ`, and none whose
last word is an option that takes a value, as in `--exact NAME --skip`. The
entry counts `-Z` among the options that take the next word as their value:
"(`--skip`, `--logfile`, `--test-threads`, `--color`, `--format`,
`--shuffle-seed`, `-Z`)". That list now ends ahead of `-Z`. Reason: the test
executable prints "the option `Z` is only accepted on the nightly compiler"
for each spelling and each value, and "Argument to option 'skip' missing" for
the other form, and runs no test. Both lines answered for a keeper.

One limit stands. A test executable that a nightly toolchain built takes
`-Z unstable-options` and runs its tests. The reader keeps no toolchain word
of a command and refuses `-Z` on every line, so the author of such a line
sees a refusal.
