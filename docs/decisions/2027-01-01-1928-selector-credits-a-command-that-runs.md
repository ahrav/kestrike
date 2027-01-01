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
