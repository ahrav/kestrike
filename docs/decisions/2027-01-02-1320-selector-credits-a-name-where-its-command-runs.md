# 2027-01-02. The selector credits a name only behind words that leave its command as the check reads it

`bash scripts/tool.sh select-tests check` takes each test path of
`scripts/rust-lane.sh` with the command that runs it. `runs`, `cargo_test`,
`holds_cargo` and `script_names` of
`crates/kestrike-tools/src/selector/check.rs` read the command. Each part
below is one change. It quotes the words that it replaces in the decision
of 2027-01-01 that takes a command
[as Cargo runs it](2027-01-01-0335-selector-reads-a-command-as-cargo-runs-it.md)
or in the one of the same day on
[what the lane reads](2027-01-01-0130-selector-reads-what-the-lane-reads.md).
Both stay as written. No line of the lane script has a form that a part
refuses, and each name that the check credited there keeps its credit. The
runs that the reasons cite are of Bash 5.2, GNU `env` and Cargo 1.99.0 on
an aarch64 Linux host.

**An assignment to a variable of the compiler's flags gives no credit.**
The first decision lets a command stand behind "assignments" and behind
"`env` with options `-u NAME` and assignments". The reader now takes no
command on a line where a word ahead of `cargo` assigns a variable whose
name ends in `RUSTFLAGS`: as the line's own assignment, as `env`'s, and
as the operand of a command ahead of it that sets the variable for the
commands behind, as `export RUSTFLAGS=...;`. Cargo takes flags for the
compiler from variables of that ending: `RUSTFLAGS`,
`CARGO_ENCODED_RUSTFLAGS`, `CARGO_BUILD_RUSTFLAGS` and
`CARGO_TARGET_<TRIPLE>_RUSTFLAGS`. Reason:
`RUSTFLAGS='--cfg loom' cargo test -p kestrike --lib -- --exact NAME`
builds the Loom build, which leaves whole modules out. Where NAME's module
is one of them, the test executable finds no test of that name and passes,
and the name answered for its keeper by the lists of the ordinary build.
Under each of the four variables, a package whose one test stands under a
`cfg` that the flag turns off ran no test and passed.
The entry of 2026-12-21 refuses the same flags behind `--config`.

What passes as before: every other assignment, one of Cargo's own settings
among them, as `CARGO_TERM_COLOR=never`, and `env -u RUSTFLAGS`, which
takes flags away. The rule holds for a command written out on a line. An
array of a documentation step can hold such an assignment, as the lane's
`lab_rustdoc` does, and stays a Cargo command to `holds_cargo`: a
documentation case's path earns no credit.

Two limits stand. The reader judges a line alone, so it sees no flag that
an earlier line exports, as the ThreadSanitizer step's
`export RUSTFLAGS`. And it knows no other variable that changes what Cargo
builds or runs, as `CARGO_BUILD_TARGET`, `RUSTC_WRAPPER` and a target's
runner.

**A command behind a word that Bash never passes gives no credit.** The
first decision says that `runs` "reads the words behind the last operator
ahead of `cargo`". It still does, and it now takes no command on a line
whose words ahead of `cargo` hold the command `false` ahead of a `&&`, or
`true` or `:` ahead of a `||`. That command is the first word that is no
assignment between the operator and the `;`, `&` or `|` ahead of it,
whatever operands it has. A `&` or `|` of a redirection, as in `2>&1`,
ends no command. Reason: Bash runs nothing behind `false &&`, and the name
on such a line answered for its keeper.

What passes as before: a command behind `true &&`, behind `false ||` and
behind every other command that an operator ends. The rule is one for the
whole line, so `false && x; cargo test ...` is refused though Bash reaches
the command: its author sees the refusal. One limit stands. The check
knows these three words and follows no group. It credits a line behind a
command that always fails or always passes under another name, as
`! true &&` and `exit 0;`, and behind a group, as `{ false; } &&`.

**The operands of `env` are read options first.** The first decision takes
"`env` with options `-u NAME` and assignments", in any order. The second
says of an array that holds a Cargo command: "Ahead of that end stand an
`env` and its operands alone: options `-u NAME`, quoted variables and
assignments." Both readers now take the options `-u NAME` first and the
other operands behind them. Reason: GNU `env` ends its options at the
first operand that is none. Of `env FLAG=on -u RUSTFLAGS cargo test ...`
it takes `-u` for the command's name, fails and starts no Cargo. The name
on such a line answered for its keeper, and an array of that order stood
as a Cargo command in a documentation step. The lane's array
`lab_rustdoc` holds its options first and stands as a Cargo command as
before.

**A value of `--test-threads` is a positive number.** The first decision
lists `--test-threads` among the options of the test executable that take
the next word as their value. The reader now takes no command in which
that value, the next word or one joined with `=`, is no positive number as
the test executable parses one: digits with an optional `+` ahead of them,
above zero. Reason: the test executable ends with an error at `auto` and
at `0` and runs no test. The lane ends red on such a line, so no test went
unrun in silence; the check no longer credits a line that runs nothing.

**The positive case is held to the run that has to pass it.** The first
decision holds a declared name "to the tests that its command runs by
their `#[ignore]` attributes". A name of `TSAN_POSITIVE` is now also held
to the words of that run. The step hands the elements of `TSAN_FILTERS` to
the run as filters and the value of `TSAN_CONTROL` behind `--skip`, with
no `--exact`, so the run holds a test whose name holds a filter's text and
does not hold the skip's. The check credits the positive case where an
element of a declaration of the filters that counts is held in its name,
and the value of such a declaration of the control is not. Every other
positive case answers for no keeper and is a problem by its variable:
`scripts/rust-lane.sh declares NAME as TSAN_POSITIVE`, then
`, and no filter of TSAN_FILTERS takes it` or
`, and the skip of TSAN_CONTROL leaves it out`, then
`: the step's run holds no test of that name`. Reason: the step requires
the passing line of the positive case of that run, and
`select-tests sections` refuses a run without it. The lane ends red there
as well; the check credited a name that no run holds.

Three limits stand. The check reads the elements that a declaration
counts, so a positive case that only a filter behind an expansion takes is
refused. An element with no text is no filter to the check, though the
test executable takes every test by it. And a control whose declaration
the check does not count leaves nothing out.

**An addition to one element is no addition to the list.** The first
decision refuses "each `=` behind an earlier one" of a declared name and
counts an assignment with `+` as an addition; the second says: "An
addition with `+=` ahead of the dispatch keeps its credit." That holds now
for an assignment that adds to its variable as a whole: `+=` with no
subscript, which on a list opens a list, as `TSAN_FILTERS+=(`. Behind an
earlier assignment of the name the check refuses every other one as a
second `=`: one to an element, with `=` or `+=`, as
`TSAN_FILTERS[i[0]=0]+=x`, and a `+=` of a plain value to a list, as
`TSAN_FILTERS+=x`. Reason: Bash adds the text to one element. Of
`TSAN_FILTERS=(NAME)` and either line it keeps `NAMEx`, and the check
credited `NAME`. An addition to a plain value with no subscript,
`TSAN_POSITIVE+=x`, stays as the first decision left it.

**An array is a Cargo command only by a bare `NAME=(` at its one
assignment.** The second decision says: "The script assigns the array
once, comments left out, by a list that ends in `cargo`, in
`cargo "+$NAME"` or in another such array." `holds_cargo` counts the
places of an assignment by a pattern that also finds an element's
assignment, an addition and a `[` behind the name that it cannot read. The
one place now has to be the name, `=` and the list's `(`. Reason: of
`read -r docword rest <<< 'echo docword[(cargo)]'` the pattern took
`docword[` for an assignment and `(cargo)` for its list. Bash fills
`docword` with `echo`, so `step a deadline 1m "${docword[@]}" test --doc
PATH` prints its words, and the path stood unread as a documentation
case's. An array that the script only adds to, as `NAME+=(cargo)`, is no
command either. One limit stands: the pattern reads the code as text, so a
`NAME=(` inside quotes is an assignment to it.
