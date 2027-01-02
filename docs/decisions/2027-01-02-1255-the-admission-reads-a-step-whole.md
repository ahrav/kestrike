# 2027-01-02. The receipt admission reads a credit step whole: a job credits by one line of its step's `run`, and starts the credit command also where the lines of a `run` hold the words as one text

`workflow_jobs` of `crates/kestrike-tools/src/verify_receipts/catalog.rs`
gives two answers for each job of the workflow. `credit` says that the job
credits its lane, and the gate's structure check asks it of each job that a
record names. `starts_credit` says that a step of the job starts the credit
command, and `verify-receipts admit` refuses as `uncovered-lane` a job that
starts it and that no record names. This is a change to what the tool
checks, under the entry of 2026-11-27 on what a port keeps.

This changes two sentences of the entry of [Decisions](../DECISIONS.md) of
2026-12-24 that opens "`verify-receipts admit` refuses as `uncovered-lane`
a lane that no record names where a step of its job starts the credit
command". Every other sentence of that entry stands.

**Both of that entry's tests stand, and each has a second test behind it.**
A step's line that holds the words `verify-receipts credit` counts as
before, on every line of the step. A job credits where that entry says so
and the first test below says so as well. A job starts the credit command
where that entry says so or the second test below says so. So no job that
was turned away is admitted.

**For the job that has to credit, one line of its step's `run` holds the
words.** That entry says that "`credit`, the credit words under the one
exact text `if: always()`, stays what the gate's structure check reads".
`credit` now also asks, once the step is read whole, that one line of the
value of the step's `run` holds the words and that the value stands in one
of three forms: a text that stands whole on the key's line, less a comment
behind a blank and `#`; a literal block; or a folded block. The block's
first line gives its indent, and a line less deep than that is none of the
block. The key is `run` with blanks or none ahead of its colon, behind the
step's opening or at the indent of the step's keys.
NOT KEPT: a step named `Explain verify-receipts credit` under
`if: always()` whose `run` prints a line, in a job that a record names; the
admission refuses the job's structure, "lacks a verify-receipts credit step
under if: always()". The same holds for the words in a comment of the
workflow, in the value of another key, and in a `run` of another form: a
text that goes on over deeper lines, a value that opens behind its key's
line, a block header that states an indent, a tag, an anchor and a flow
value. Case
`verify_receipts::catalog_tests::each_form_of_a_credit_step_credits_by_one_line_of_its_run_and_starts_by_the_run_as_one_text`.
Reason: a step's name, a comment or the value of another key credited a job
whose step runs no credit command.

**For the job that must not credit, the lines of a step's `run` count as
one text.** That entry has `workflow_jobs` record "whether any step of a
job holds the credit words (`starts_credit`)". `starts_credit` also holds
where the text behind the colon of a step's `run` and each deeper line that
follows hold the words once each run of blanks, line ends and shell
continuations counts as one blank. In a literal block, a value that `|`
opens, a line end ends a command: it is no blank unless a shell
continuation stands ahead of it. The test knows no other form of a value
and searches once, behind the step's last line. Reason: a credit command
written over two lines, in a folded block, behind a shell continuation or
in a text that goes on, stood on no line, so a lane with no record passed.
A form that hides the words altogether, as an alias, an expression, a quote
inside the command or a script of its own, is not seen by this test, as it
was not seen before, and no such form is turned away for being unknown.

**A job that starts the credit command and declares no module is an
uncovered lane.** `Catalog::refusals` refuses it by the job's name, "the
credited lane <job> declares no module for a record to name; its credit
step would credit nothing". It passes over the jobs `asan` and `qemu`, as
before. Reason: the check asked a record of each declared lane, so a keyed
job whose declaration names no profile was checked for nothing. Case
`verify_receipts::catalog_tests::a_crediting_job_whose_declaration_names_no_profile_is_an_uncovered_lane`.

What a caller sees: the refusals keep their codes and their words, and the
one new reason is that of a job with no module. Each credit command of the
repository's workflow stands whole on one line of its step's `run`, on the
key's line or in a folded block, so its admission does not change.

Limits. The reader reads lines, no YAML and no shell. A line of a `run`
that prints the words, or holds them behind a `#` of the script, counts as
the command. Two kinds of text read as a started command though a shell
starts none there, and the reading of each line by itself admitted both.
One: under `>-`, a line that ends in `verify-receipts` and a next line that
opens with `credit` and is deeper, or stands behind an empty line; the fold
keeps that line end, so a shell runs two commands. Two: `verify-receipts\`
at a line's end and `credit` at the start of the next, in a literal block
where that line is no deeper, or between double quotes; the two halves join
into one word. The step's condition is read as before, by the text
`if: always()` in a line of the step. A step that only prints and is named like
the credit command, in a job that no record names, stays turned away. A
step written at another indent than six blanks, `- ` and keys at eight, as
a flow mapping, with a quoted key or with a merge is read by its lines
alone, as before.
