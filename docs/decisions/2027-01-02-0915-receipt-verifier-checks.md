# 2027-01-02. Changes to what the receipt verifier checks

Each part below is one change to what `verify-receipts` checks, under the
entry of 2026-11-27 on what a port keeps, and says
which entry of [the decision record](../DECISIONS.md) it changes. Every
entry named here stays as written. Where the code does not keep a sentence
of one, the part says so under the words NOT KEPT, with one input, what the
code does on it and the case that holds it.

## A receipt's place

This changes the entry of 2026-12-24 that opens "`verify-receipts row`
takes its receipt's place behind its own words and tells the closed
directories by their identity as well as by their names".

**An identity has three answers.** Item (2) of that entry holds a place
outside the closed directories "by the resolved names, as before, and by
the device and the inode of the place, of its directory and of each
directory above it". `told` of
`crates/kestrike-tools/src/verify_receipts/row_receipt.rs` reads an
identity as read, as absent or as not read. An entry that does not stand,
as a place that holds no file yet or a closed directory that was not made,
is passed over. Every other failed read ends the placement as the system's
fault with the path that failed, ahead of every removal: in `above`, in
`holds`, in `holder`, which `placed_by` and `Place::enclosed` share and
which compares every resolved name ahead of the first identity, and in
`Place::led`, which reads each identity once through the placement's
reader. At the run's end the same faults leave no receipt, and a closed
name that does not resolve is one of them. Reason: a failed read was taken
for a directory that is not above the place and for a closed directory
that holds nothing, so under a second mount of the lane's evidence one
failed read let the placement remove a file of the evidence.

**A removal that fails is said.** Item (1) of that entry says that a run
that takes the place and ends at a later step "leaves no file there, as
before". The removal at the run's end is the one that stood.
NOT KEPT: a receipt's directory that lets no entry be removed once the
receipt stands at its name; the run ends at exit 2 and its refusal says
that the file was not removed, with the path as it was given
(`Place::kept`); case
`verify_receipts::row_receipt_tests::a_receipt_that_cannot_be_removed_again_is_said_with_the_path_as_given`.
Reason: the removal's result was dropped, and the refusal said that the
run leaves no receipt.

What a caller sees: a place whose side, or a closed directory, holds an
entry whose identity cannot be read is exit 2 with the system's error and
the path, and its file stays.

Limits. The two of that entry stand: a second mount of a directory below a
closed one, and a mount that gives the tree a device of its own, are not
seen. The placement judges the place ahead of its open of the receipt's
directory, so a directory that comes to stand at that name between the
judgment and the open is the one the run holds and clears. The run reads
nothing between its clearing of the place and the receipt's move, so a
file that another writer puts at the name there is replaced by the
receipt, and removed with it where the run then ends without one.

## A row over a run whose test failed

A new rule of `verify-receipts row`. The entry of 2026-12-26 that opens
"Credit refuses a completed workspace receipt whose peak record holds a
row of a listed process that did not end at exit 0" stays as written and
is kept whole: `credit` and `aggregate` refuse such a receipt as before,
and `unrun` names the first such row and its end.

**The row judge passes that one refusal over where the failed tests are
the record's only gap.** `Workspace::own_outcome` of
`crates/kestrike-tools/src/verify_receipts/row_workspace.rs` names it as
a fifth beside the four refusals of the two files that a lane stopped at
its suite's judgment never wrote. `Workspace::passed_over` names those
four as before, word for word, and the fifth is named only in a run of
which the arm passes one of them over: so under the same conditions, a
receipt that reads completed, whose saved report is not credited, and that
binds no digest of `contract.txt` or of `lab-test.txt`. `failed_tests_exit` of
`peak.rs` looks once at the rows of the bound record beside the `Running`
lines of the bound run log and says yes where each row names an executable
that the log starts as often as the record holds a row of it, each started
executable has a row, and each row that did not end as `exit 0` ended by
an exit status, stands once for an executable that the log starts once,
under a target that the log starts once and that holds a failed name. The
failed names are the ones that the receipt's derivation read: `derived` of
`receipt.rs` hands on the targets under which the selection judge's
summaries hold a failed name, which are the names of each program's
outcome file where the evidence holds such files and the console's where
it holds none, and `command::judged` keeps them beside the names passed.
Reason: a test binary with a failed test ends with a status other than 0,
so a row whose own test failed ended as a tool failure, exit 2, with the
process's diagnostic in the place of the suite's reason.

**A saved report that states no verdict passes nothing over.**
`Arm::unstated` of `row.rs` is asked once for a row's verdict. The
workspace arm answers yes where the report that the receipt binds is no
object whose `credited` is a truth value. `verdict` then passes over no
refusal: not `selection-refused`, `raw-failed` or `zero-executions`, not
the four of the two unwritten files and not the exit of a failed test's
process. The first refusal that stands decides, and the row is a tool
failure. Reason: the receipt's derivation reads such a report as not
credited and fills the member in, so a run that no judge of the suite
turned down was read as one that stopped at its suite's judgment.

What a caller sees: over a run whose only fault is a failed test, the row
that selects the failed test is a mismatch, exit 1, by that test, and a
row that selects a passed test is exit 2 with the suite's saved reason.
Every other row of the record stays a tool failure: of a process that a
signal ended, of a second program or a second run of one target, of a row
that the log does not name and of a started executable with no row.

Limits. Where two rows could be meant, nothing is passed over. A run
whose selection judgment gave no summaries names no failed target, so
nothing is passed over for it: that holds for evidence with an outcome
file of a program that no `Running` line starts and with two outcome files
of one program, which the selection judge refuses. The refusal that
decides a tool failure names the first row that did not exit 0, as
`credit` gives it, also where another gap of the record stands behind it.
A report that states `credited` twice is read by its last statement.

## The admission's reading of a credit step

This changes the entry of 2026-12-24 that opens "`verify-receipts admit`
refuses as `uncovered-lane` a lane that no record names where a step of
its job starts the credit command".

**For the job that must not credit, more is turned away and nothing
less.** That entry has `workflow_jobs` of
`crates/kestrike-tools/src/verify_receipts/catalog.rs` record "whether any
step of a job holds the credit words (`starts_credit`)". That stands: the
words count on every line of a step, its name and a comment among them.
`starts_credit` also holds where the lines of a folded `run`, read as the
one line they are, hold the words, and where a step's `run` is written in
a form that can bring a command the reader does not see: a quoted value,
one that goes on over deeper lines or opens behind its key's line, a
block header that states an indent, a tag, an anchor, an alias and a flow
value. Reason: a credit command folded over two lines stood on no line,
so a lane with no record passed.

**For the job that has to credit, the words count in its step's `run`.**
That entry says that "`credit`, the credit words under the one exact text
`if: always()`, stays what the gate's structure check reads". `credit` now
holds where one line of the step's `run` holds the words, in a form that
`Step::read` knows, and a line of the step holds `if: always()`: a text on
the key's line, less a comment behind a blank and `#`, a line of a literal
block, or a line of a folded block. The key is `run` with blanks or none
ahead of its colon, as the step's first key or a later one.
NOT KEPT: a step named `verify-receipts credit` under `if: always()` whose
`run` is `true`, in a job that a record names; the admission refuses the
job's structure, "lacks a verify-receipts credit step under if: always()";
case
`verify_receipts::catalog_tests::each_form_of_a_credit_step_gets_the_answer_that_turns_away_where_the_reader_does_not_know`.
Reason: a step's name, a comment or a value of another key credited a job
whose step runs no credit command.

**A job that starts the credit command and declares no module is an
uncovered lane.** `Catalog::refusals` refuses it by the job's name, "the
credited lane <job> declares no module for a record to name; its credit
step would credit nothing". Reason: the check asked a record of each
declared lane, so a keyed job whose declaration names no profile was
checked for nothing.

What a caller sees: each answer is the one that turns a workflow away
where the reader does not know. The repository's workflow states each
credit command on the line of its `run` or on the first line of a folded
block, so its admission does not change.

Limits. The reader reads lines, no YAML and no shell: a line of a `run`
that prints the words, or holds them behind a `#` of the script, counts as
the command, and a step that is written at another indent than six blanks,
`- ` and keys at eight, as a flow mapping or an alias, with a quoted key
or with a merge is read by its lines alone, as before. A step that only
prints and is named like the credit command, in a job that no record
names, stays turned away.
