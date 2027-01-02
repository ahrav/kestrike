# 2027-01-02. A case that the hardware lane read by half keeps what the lane read, and a failed line there disproves

The hardware lane reads a case's two transcripts each for itself
(`after_case` of `crates/kestrike-tools/src/hardware_run/case.rs`). Where
it cannot read one of them, the role fails by the sentence that names
that transcript, as before, and the case's entry holds `transcripts`: an
object with `stdout` and `stderr`, each the `test result:` lines of that
stream where the lane read it and a null where it did not. The entry
still holds none of `summary`, `executed`, `witness_counts`,
`missing_witnesses` and `closed`.

The fault controller's scan for a failed test (`read_receipt` of
`crates/kestrike-tools/src/fis_controller/finish.rs`) reads the lines
under `transcripts` beside those of `summary`. An uncredited receipt of
the launch whose case printed `test result: FAILED` on a stream the lane
read is DISPROVEN by `the case's lane receipt is uncredited and its test
failed`, whatever the lane could not read of the other stream.

Reason: the lane returned at the first transcript it could not read,
ahead of storing any line. A case whose readable stream held a failed
summary then ended INCONCLUSIVE, by `its test's result was not read`,
and with standard output unread the lane never opened standard error.
An earlier form of the lane took an unread stream for an empty one,
stored every summary line it found, and the controller disproved on a
failed one. That form also passed a case whose unread stream could hold
the failure; the lane refuses that since the entry of 2026-12-30 in
[Decisions](../DECISIONS.md) that opens "The hardware lane's tools make
four reads of a run's files", and it still does.

What stays as it was:

- An unread transcript fails the role ahead of every verdict, the kill's
  and the stop's among them, and a transcript that is too long or is
  another file than the one the lane made is unread.
- The member is no summary. An entry with `transcripts` and no `summary`
  is one whose result the lane did not read: a passing line under the
  stream it read says nothing of the other, and the controller's reason
  for such a receipt is that the result was not read.
- The lane records nothing of a file it did not read: the unread stream
  stands as a null.
- The controller holds an uncredited receipt to the launch's four names
  ahead of the scan, so the failed line of another launch's receipt
  disproves nothing.

The controller reads the member only in the lane's form. A `transcripts`
that is no object, that holds a member under another name than `stdout`
or `stderr`, or whose lines are no array of texts, makes the receipt
unreadable, as a `summary` that is no array does. So does the member in
a receipt that claims credit: the lane stores it only in the entry of a
role it fails, and the judge of a credited receipt is not asked.

No recorded row changes: no row of
`crates/kestrike-tools/src/hardware_run/case_recorded.json` arranges a
transcript that the lane cannot read.

The cases: `hardware_run::case::tests::a_failed_line_on_standard_output_is_stored_where_standard_error_cannot_be_read`
and `hardware_run::case::tests::a_failed_line_on_standard_error_is_stored_where_standard_output_cannot_be_read`
for the lane, and
`fis_controller::finish::a_failed_line_read_beside_an_unread_transcript_disproves`
for the controller.
