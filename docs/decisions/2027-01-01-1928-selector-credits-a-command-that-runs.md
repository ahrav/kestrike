# 2027-01-01. The selector credits a name written out on a line only where the line is one command of the lane's form

`bash scripts/tool.sh select-tests check` takes each test path of
`scripts/rust-lane.sh` with the command that the path is handed to. Each part
below is one rule of `crates/kestrike-tools/src/selector/check.rs` that turns.
It quotes the words that it replaces in two decisions of this day, the one on
[what the lane reads](2027-01-01-0130-selector-reads-what-the-lane-reads.md)
and the one on
[a command as Cargo runs it](2027-01-01-0335-selector-reads-a-command-as-cargo-runs-it.md).
Both stay as written. The check proves no run: it refuses forms in which a
name answered for its keeper and no test of it ran. It prints nothing on
today's lane script, and no credit there comes from a command written
out on a line: each of the ten paths of `storage` and `host` that the check
reads stands in a declaration. The runs that the reasons cite are of Cargo
1.99.0 on a package of two empty tests, of Bash 5.2 and of GNU `env` 8.32, on
an aarch64 Linux host.

**The whole line is one command of the lane's form.** The decision on a
command reads "the words behind the last operator ahead of `cargo`, each of
them text alone, in this order: assignments, the script's `step` or `judged`
with a name, its `deadline` with a limit, and `env` with options `-u NAME` and
assignments". A name written out on a line now answers for its keeper only
where the line, its comment left out, holds these words and no other: `step`
with a name and, behind it, `deadline` with a limit; one `env` with options
`-u NAME` and then assignments; and `cargo test` with its words to the line's
end. Each part ahead of `cargo` can be left out. An operator, a parenthesis, a
brace or a redirection anywhere on the line gives the name away. So does any
other word ahead, an assignment with no `env`, `judged` and a `deadline` with
no `step` among them; a line that an earlier one carries on into by a
backslash, an open quote, a list's open parenthesis, `&&`, `||` or a pipe; and
a line in a here-document, which opens no declaration either. Such a name is
one that no command explains.

Reason: the check listed the words that end a credit, and each form that the
list lacked kept one. `X=1;RUSTFLAGS='--cfg loom'; export RUSTFLAGS; cargo
test ... NAME` builds the package without the module of `NAME`, and nothing
runs of `false && { :; cargo test ... NAME` with its `}` on the next line, nor
of the same command in the text of a here-document. This ends three limits of
that decision, "no `printf` that an earlier line leaves open with a backslash",
"no here-document" and "no list of a variable outside `DECLARED` that goes on
over several lines", and its reading of a command ahead of a `#` that Bash
can take for a comment's start: a line that leaves that open holds a mark of
the shell.

The rule refuses lines that Bash runs, as `true && cargo test ... NAME`,
`FLAG=on cargo test ... NAME` and one with its output sent to a file. Each
refusal names the test, and the cure is a line of its own for the command.

**A build variable that `env` sets ends the credit.** The check takes no
command where an assignment of `env` gives a value to a variable whose name
holds `RUSTFLAGS`, or opens with `RUSTC` or `CARGO_`. Two kinds keep the
credit, `CARGO_TARGET_DIR` and a profile's values, `CARGO_PROFILE_*`, but for a
profile's `RUSTFLAGS`: they say where the build stands and how it is compiled.
The rule goes by the name and reads no value. Reason:
`env RUSTFLAGS='--cfg loom' cargo test ... --exact NAME` runs no test and
passes.

**Each `env` reads its options ahead of its assignments.** The same decision
takes them in any order, and the decision on the lane takes an array's `env`
with its operands so. The options of an `env` now stand first in both, also
where an array ends in another one. Reason: GNU `env` ends its options at the
first assignment. Of `env FLAG=on -u RUSTFLAGS cargo test ...` it looks for a
program `-u`, finds none and exits 127.

**A list of `DECLARED` grows by `+=(` alone, and no element of it opens with
an index.** The decision on a command refuses "each `=` behind an earlier one"
and passed `TSAN_FILTERS[0]+=x` and `TSAN_FILTERS+=x` as additions. Each
assignment to such a list behind an earlier one is now refused as a second
`=` is, but for `+=(`. In `=(` and in `+=(` an element that opens with an
index is refused by the list's name. Reason: behind `TSAN_FILTERS=(NAME)` the
first two leave the one element `NAMEx`, and `TSAN_FILTERS+=([0]=index::)`
leaves `index::` in the place of `NAME`, while the check credited `NAME`. An
addition to a plain value stays as that decision has it, unrefused: the lane
finds no test of the longer name and ends red.

**An array is a command only by a bare `NAME=(` at its one assignment.** The
decision on the lane says that "the script assigns the array once, comments left
out, by a list that ends in `cargo`". `holds_cargo` counted a `[` behind the
name as that assignment and took a parenthesis behind it for the list. Reason:
behind `read -r docword rest <<< 'echo docword[(cargo)]'` the array holds
`echo`, and the check read the path of a step that runs it as a documentation
case's. An array whose one assignment is `NAME+=(cargo)` is refused as well,
though Bash fills it.

**The test executable takes a positive `--test-threads`, and each option but
`--skip` once.** The decision on a command takes the next word as the value of
an option that has one and asks nothing of it. `cargo_test` now takes no
command whose `--test-threads` is 0, no number or nothing, and none with an
option behind its `--` that stands twice, as `--test-threads=1
--test-threads 2`. Reason: the test executable prints that the argument must
be a number above 0, or "Option 'test-threads' given more than once", and runs
no test.

**The positive case is a test that the filters' run takes.** The decision on
the lane credits `TSAN_POSITIVE` by its own row alone. `script_names` now holds
its name to the two other rows of that run: a filter of `TSAN_FILTERS` has to
stand in it, as the test executable matches a filter, and the value of
`TSAN_CONTROL`, which the run hands to `--skip`, must not, whether that value
is a test's path or not. A positive case that the run leaves out takes a
sentence of its own and answers for no keeper, and neither does a control of
the same name. Reason: the lane requires that test's passing line of the run
and ends red there, ahead of the control's own run.

**What the check leaves unread.** These limits stand beside those of the two
decisions.

- It reads the line and not its place: a line in a function that no lane
  calls, behind an `exit` or in an arm that Bash passes over earns its credit.
- It reads no variable that the lane's shell inherits, exports or unsets, as a
  `CARGO_ENCODED_RUSTFLAGS` whose removal by `env -u` uncovers another flag, no
  name behind `-u`, no value of a profile, which Cargo can refuse, and no
  `PATH` by which Bash finds another `cargo`.
- It asks no source for a test's whole name under `--exact`. A name that no
  test has, as `NAME::9`, answers for the keeper of its module. The walk that
  asks the sources for a filter's tests does not settle it: of `NAME::9` in
  `storage::churn_tests` it answers that the module holds a form it does not
  read.
- It asks for no value of the test executable's other options, takes an option
  that it does not know, and does not ask whether an option of Cargo stands
  twice. The test executable and Cargo refuse such a command.
- It follows no `read` that fills an array, and no order between an array and
  the one that it ends in, so the path of a documentation step behind such an
  array can stay unread.
- It takes a `<<` in quotes or in arithmetic for a here-document's operator.
  Where no line ends that document, each later name on a line is refused.
- It takes the name of a declared variable in quoted text, as
  `printf '%s\n' 'example TSAN_FILTERS[0]+=x'`, for a second assignment, and
  the author of such a line sees the refusal.
- It compares the filters that it reads as paths of `storage` or `host`. One
  of another form, as `gate::`, takes no positive case for it.
