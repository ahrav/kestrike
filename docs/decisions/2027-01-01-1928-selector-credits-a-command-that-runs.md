# 2027-01-01. The selector credits a name only on a command that Bash runs in the build that its lists judge

`bash scripts/tool.sh select-tests check` takes each test path of
`scripts/rust-lane.sh` with the command that runs it. Each part below is one
rule of `crates/kestrike-tools/src/selector/check.rs` that turns. It quotes the
words that it replaces in two decisions of this day, the one on
[what the lane reads](2027-01-01-0130-selector-reads-what-the-lane-reads.md)
and the one on
[a command as Cargo runs it](2027-01-01-0335-selector-reads-a-command-as-cargo-runs-it.md).
Both stay as written. No line of the lane script has one of the refused forms.
The runs that the reasons cite are of Cargo 1.99.0 on a package of two empty
tests, of Bash 5.2 and of GNU `env` 8.32, on an aarch64 Linux host.

**An assignment of a build variable ahead of `cargo` ends the command's
credit.** The decision on a command lets "assignments" stand ahead of
`cargo`, alone and behind `env`, whatever they assign. `runs` now takes no
command where a word ahead of it on its line gives a value to a variable whose
name holds `RUSTFLAGS`, or opens with `RUSTC` or `CARGO_`. Two kinds keep the
credit, `CARGO_TARGET_DIR` and the values of a profile, `CARGO_PROFILE_*`:
they are what the options `--target-dir` and `--profile` give, and the check
takes a command with either. Reason: `RUSTFLAGS='--cfg loom' cargo test ...
--exact NAME` builds the package without the module of `NAME`, runs no test and
passes, and the name answered for its keeper.

The rule goes by the variable's name and reads no value, so a flag that leaves
every test in place is refused as well, and its author sees it. Three limits
stand. The check sees no variable that an earlier line of the script exports or
unsets. It does not ask `PATH`, by which Bash can find another `cargo`. And it
asks nothing of a documentation step, whose arrays give the lab's flags.

**A command behind `&&` or `||` gives no credit.** The same decision reads
"the words behind the last operator ahead of `cargo`" and asks nothing of that
operator. Behind `&&` Bash runs the command where the one ahead of it passes,
and behind `||` where it fails. `runs` now takes no command behind either, up
to the `;` or the single `&` that ends the list. A pipe ends none: Bash runs
nothing of `false && true | cargo test ... NAME`. Reason: of
`false && cargo test ... --exact NAME` nothing runs, and the name answered for
its keeper. The check asks no command for its status, so it refuses the name
behind `true &&` too, which Bash runs. One limit stands: an `exit` or a
`return` ahead of a `;` of the same line is not seen.

**`env` reads its options ahead of its assignments.** The same decision takes
"`env` with options `-u NAME` and assignments" in any order, and the decision
on the lane takes an array's `env` with its operands so. The options now stand
first in both, and in an array that another one ends in no option stands behind
an assignment of the outer list. Reason: GNU `env` ends its options at the
first assignment. Of `env FLAG=on -u RUSTFLAGS cargo test ...` it looks for a
program `-u`, finds none and exits 127.

**An addition to one element of a list is no addition to the list.** The
decision on a command refuses "each `=` behind an earlier one" and reads "an
index with one pair of brackets inside it", and with the index a `+` behind it,
so it passed `TSAN_FILTERS[0]+=x` as an addition. Of a list of `DECLARED` only
`+=(` is one now. Each other assignment behind an earlier one is refused as a
second `=` is: `+=` behind an index, and `+=` with no parenthesis, which Bash
adds to the first element. The pattern reads no index any more and counts each
`[` behind the name. Reason: behind `TSAN_FILTERS=(NAME)` each of
`TSAN_FILTERS[i[0]=0]+=x` and `TSAN_FILTERS+=x` leaves the one element `NAMEx`,
and the check credited `NAME`. An addition to a plain value stays as that
decision has it, unrefused: the lane finds no test of the longer name and ends
red.

**An array is a command only by a bare `NAME=(` at its one assignment.** The
decision on the lane says that "the script assigns the array once, comments left
out, by a list that ends in `cargo`". `holds_cargo` counted a `[` behind the
name as that assignment and took a parenthesis behind it for the list. The one
assignment now has to be `NAME=(`. Reason: behind
`read -r docword rest <<< 'echo docword[(cargo)]'` the array holds `echo`, and
the check read the path of a step that runs it as a documentation case's. An
array whose one assignment is `NAME+=(cargo)` is refused as well, though Bash
fills it.

**A value of `--test-threads` is a positive number.** The decision on a command
takes the next word as the value of an option that has one and asks nothing of
it. `cargo_test` now takes no command whose `--test-threads` has a value that
the test executable refuses, glued to the option or as the next word: 0, no
number, or nothing. Reason: of `--exact NAME --test-threads=auto` the test
executable prints that the argument must be a number above 0 and runs no test.
The values of the other options are still not asked.

**The positive case is a test that the filters' run takes.** The decision on
the lane credits `TSAN_POSITIVE` by its own row alone. `script_names` now holds
its name to the two other rows of that run: a filter of `TSAN_FILTERS` has to
stand in it, as the test executable matches a filter, and the name of
`TSAN_CONTROL`, which the run hands to `--skip`, must not. A positive case that
the run leaves out takes a sentence of its own and answers for no keeper.
Reason: the lane requires that test's passing line of the run, so the lane ends
red there, while the check credited the name. The check compares the filters
that it reads as paths of `storage` or `host`. A filter of another form, as
`gate::`, takes no positive case for it, and the author of such a list sees the
refusal.
