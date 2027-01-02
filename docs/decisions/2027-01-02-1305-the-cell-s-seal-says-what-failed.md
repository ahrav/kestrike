# 2027-01-02. The cell's seal says what it failed to take away, and the two readers of a unit's record can be told how its command ended

A measure of the cell writes `cell-record`, which holds its exit. Where a
publication of that record fails the command exits 1, and a record that reads
exit 0 can stay at the name all the same: the seal's own first one, or one
that stood there ahead of it. `sealed` and `sealed_by` of
`crates/kestrike/src/storage/device/spdk/hardware_tests/cell/measure.rs` take
away what they took before, under the same limits, and now say on the error
stream, each in one line that opens with `measure: cell-record: `:

- each removal that failed, with the error's kind. The line names the record's
  name, or the name aside where the record stands there. Where the unlink ran
  and the directory's sync behind it failed, it says that the record is
  unlinked and can be back behind a power cut;
- a directory sync of the seal's own publication that failed ahead of a
  replacement, the replaced publication's or the first one's;
- an entry that stands at the name behind a retirement with no failed removal,
  another writer's among them. This covers a rename that was made and then
  returned an error: the writer hands no file back there, so the seal tries no
  removal of that record.

The publication hands the failed sync back beside the replacement:
`write_kept_answered` of `crates/kestrike/src/bind/mappings.rs` returns the
kind of the failed sync as a third member beside the file and the answer, and
the replacement's error of `state::published` carries it. No other writer of
that file returns anything else than before.

`measure-host judge` takes `--ended EXIT=SHA256` for each unit, and the cell's
`merge` takes `KESTRIKE_CELL_ENDED`: the exit status of the unit's own command
and the digest of the record it printed. Given, a unit whose record reads exit
0 is refused where the command exited otherwise or printed another record. Left
out, both read the record as before, and their usage texts say that exit 0 in a
record does not prove that the command exited 0. `measure-host run` starts its
owners itself, reads their exits and takes no figure where one is not 0, so it
passes nothing.

Reason: a record that a failed seal left reads as one of a run that passed.
The command's own exit and its `RECORD` line tell the two apart, and the caller
that started the command can keep both. The two words are
optional because a call that lacks them was right before and would otherwise
end as a usage fault. No mark is written beside the record: a file system that
fails the removal can fail the mark as well. The seal still removes no entry by
its bytes or by its name alone, since such an entry can be another writer's.

This replaces two clauses of the entry of 2026-12-20 in
[Decisions](../DECISIONS.md) that opens "The cell's seal writes nothing over an
entry": that a failed removal is followed by "no line said", and that the seal
"says no line for the earlier failure" of a directory sync. The rest of that
entry stands.

Limits: the lines say what can stand and not what does, since the seal reads
the exit of no entry. A seal without the owner lock looks at nothing and says
nothing of an entry at the name. A process that ends between the publication
and its last line says nothing. The removal of a failed publication's samples
drops its failures as before.

Cases: `a_seal_says_each_failed_removal_of_its_retirement_and_where_the_record_then_stands`,
`a_seal_says_a_failed_directory_sync_of_its_own_publication_ahead_of_a_replacement` and
`a_seal_whose_first_rename_is_made_and_returns_an_error_leaves_no_record_of_exit_0_unsaid`
in `cell/measure_steps_tests.rs`,
`a_unit_s_record_of_exit_0_is_held_to_its_command_s_exit_and_printed_record_where_the_caller_states_them`
in `cell/merge_tests.rs`, and
`a_record_of_exit_0_is_held_to_its_command_s_exit_and_printed_record_where_the_call_states_them`
in `crates/kestrike-tools/tests/measure_host.rs`.
