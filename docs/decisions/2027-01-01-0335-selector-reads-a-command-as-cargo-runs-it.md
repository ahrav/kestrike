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

**Each name of a command is judged by its own place.** The reader dropped a
whole command for one of its words. Now `cargo_test` carries the command's
skips, and `script_names` decides each name:

- a word behind `--skip` is no name, as before;
- a word behind another option that takes a value is that option's value, and
  a path there is one that no command explains;
- a name that a skip of the same command leaves out gives no credit and no
  refusal: under `--exact` a name that equals the skip's value, and else one
  that holds it, a keeper's module whole also closed with `::`. A filter that
  ends inside a module's name is asked as it stands: `storage::churn` beside
  `--skip churn::` opens the tests of `storage::churn_tests::`, which that
  skip leaves in, so it is refused like any filter that its skip does not
  hold;
- every other name keeps the reach of its command.

This ends three reasons of the entry to take no command: "such an option
other than `--skip` directly ahead of a word that holds `::`", "a `--skip`
whose value equals a name of the same command or is held in one", and, "where
the command has no `--exact`, is held in the name closed with `::`". Reason:
of `--exact A B --skip B` the test executable runs `A`, of
`--exact A --skip TEXT` it runs `A` where `TEXT` is a part of that name, and
`--logfile FILE A` runs `A`; each such line was refused.

Two refusals stay. A word that opens with `--skip=` leaves the command
untaken, in the entry's words. A filter beside a `--skip` and no `--exact` is
one that no command explains, by the decision of 2026-12-31 that
[refuses what it cannot place](2026-12-31-1600-selector-refuses-what-it-cannot-place.md),
where no skip holds it.

That decision also takes a command and its names ahead of a `#` that Bash can
take for a comment's start. Bash hands on the words behind a `#` that is
text, as in `NAME \ # --skip NAME`, where the escaped blank and the `#` are
one word. So the reader takes the command ahead of such a `#` only where the
words behind it change nothing of its reading.
A comment there that holds the word `--skip` or `--ignored` is refused with
the line's names.

**A Cargo command counts only behind words that run it.** The entry says that
the reader "starts at the first word `cargo` and takes no word ahead of it",
that it "tells a `cargo` that the shell runs from an operand in no other
way", and names as its third limit that it "takes no word ahead of `cargo`".
All three end. `runs` reads the words behind the last operator ahead of
`cargo`, each of them text alone, in this order: assignments, the script's
`step` or `judged` with a name, its `deadline` with a limit, and `env` with
options `-u NAME` and assignments. Each part can be left out. Reason:
`printf -v recipe '%s ' cargo test ... NAME` formats a text and runs nothing,
`env -u cargo test ... NAME` runs the program `test`, `echo x >& cargo ...
NAME` writes a file `cargo`, and each gave the
name's keeper a witness. A test of each word for the ones that print was not
taken: any program can take the words for its own.

The lane script hands no test's name to a command in another form, so each
other word is refused by the name that the command holds, also one that
would run it, as `exec`, `then` and an array ahead of `cargo`. The reader
still judges each line alone. It sees no `printf` that an earlier line leaves
open with a backslash, no here-document, and no list of a variable outside
`DECLARED` that goes on over several lines.

**A path that no command explains is refused as such, whichever target builds
it.** The entry says that such a path "is read as a placement in the
library's target: the rule of its tree refuses it where that target builds no
test at or below it, and where the target builds one, the path is refused as
one that no command explains". The second refusal now holds for both, and the
path joins no set that a tree's rule reads. The decision of 2026-12-31 on a
[litmus entry](2026-12-31-1658-litmus-entry-first-field.md) says the same of a
path in a label, "where the library's target builds a test at or below it";
that condition ends with it. Reason: on
`--test failover_unit -- --logfile PATH` with a test of `host` the check said
that a lane runs the test in the library's target and that `failover_unit`
builds it. The line names `failover_unit`, and its author looked for a wrong
target where the word is no name at all. Such a line was refused before as
well; the reason that the check prints changes.

**A declared name is held to the tests that its command runs by their
`#[ignore]` attributes.** Each row of `DECLARED` carries the mode of its
command, as a command written out on a line does: the litmus list runs the
ignored tests alone, and the filters, the positive case and the control of
the ThreadSanitizer step run none. The frame is no name that a command runs.
A plain test in the litmus list and an ignored one in the three others are
refused with the sentence of such a name on a command line. This adds to the
entry's words on a row, "Each row gives its names the package and the targets
of the command that runs them." Reason: the litmus step hands its names on
under `--ignored --exact`, so a plain test there runs nothing, and the name
answered for its keeper.

The ignored tests are the ids of the registry's `ordinary` rows, and no
source is read for the attribute. So a right name in the litmus list is
judged by the registry's row of its test, and that row answers for the
test's keeper by itself: no line shows a credit that the list alone gives.
The replay constant carries its mode since the decision of 2026-12-31 that
[refuses what it cannot place](2026-12-31-1600-selector-refuses-what-it-cannot-place.md).

**A second `=` is refused in every form that the code shows.** The decision
of this day on [what the lane reads](2027-01-01-0130-selector-reads-what-the-lane-reads.md)
refuses "an assignment with `=` behind an earlier declaration of the same
name". The check saw one only where it could read the second assignment as a
declaration. It now counts the assignments of a declared name in the code of
each line outside the lists, by the pattern that `holds_cargo` uses, and
refuses each `=` behind an earlier one: with a `;` glued behind the value,
with another variable's value, as a plain value or an index of a list, behind
another command of its line, and behind an addition on the same line. The
pattern reads an index with one pair of brackets inside it, as
`TSAN_FILTERS[${#TSAN_FILTERS[@]}-1]=x`, and takes a `[` behind the name
that opens no index it can read for an assignment with `=`. Reason:
Bash takes the new value in each form, and the lane then reads a value other
than the one that the check credits. The pattern asks for a line's start, a
blank or an operator ahead of the name. So an assignment that holds for one
command alone, as `env TSAN_POSITIVE=x`, is refused as well, and its author
sees it. An addition to a plain value, `TSAN_POSITIVE+=x`, is not: the lane
finds no test of the longer name and ends red. That decision also names
`declare` and `local` among what the check does not see; an assignment behind
either is seen now.

**A list whose close the check cannot follow is refused by its variable's
name.** The same decision says that a list with a line ahead of its close
that "leaves a quote or a backslash open, or that holds a `#` of which the
check cannot tell a comment from text, declares nothing". Its elements could
then stand on a line that reads as a `cargo test` command and answer for a
keeper. Such a list and one that the script leaves open take one sentence,
that the script opens the list and shows this check no close of it. The check
cannot tell where such a list ends, so it reads no later line of the script
as a command or a declaration, and each path there is refused as one that no
command explains.
