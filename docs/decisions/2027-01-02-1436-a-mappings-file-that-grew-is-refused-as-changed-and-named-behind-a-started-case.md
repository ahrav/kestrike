# 2027-01-02. A mappings file whose read gives another count than its descriptor reported is refused as changed, and a file past the limit behind a started case is always named

Two sentences of the record
`hardware-lane-refuses-a-mappings-file-past-the-byte-limit-or-changed-under-its-read`
stand in their earlier words again, and three changes of the lane keep
them.

`source_bytes` of `crates/kestrike-tools/src/hardware_host/launch.rs`
answers a read that returns more bytes than the format's limit, behind a
reported size within the limit, with a third refusal,
`MappingsRefusal::Grown`. Its words are
`changed while it was read and is longer than <limit> bytes`. Before, that
read was refused as too long alone, so a file whose descriptor reported
exactly the limit and whose read gave one byte more was not told as
changed. A file whose descriptor reports more than the limit is refused
as too long and is not read, as before, and a read within the limit of
another count than the reported one is refused as changed, as before.
Every read of another count than the reported one now names the change.

`Execution::run_case` of `crates/kestrike-tools/src/hardware_run/case.rs`
reads the mappings file again behind every case whose child started. It
tells such a case by the handles that the lane keeps of the case's two
transcripts from the child's start to the read behind the case. Before,
it read again only where the supervision of the case returned no error,
so a started case whose supervision ended with an error recorded nothing
of the file behind its run.

Where that second read refuses the file, the role's first failure names
the file and the cause: as that failure where none stands, and behind the
earlier sentence, after `; `, where one does (`Execution::fail_beside` of
`crates/kestrike-tools/src/hardware_run/role.rs` and `Lane::fail_beside`
of `crates/kestrike-tools/src/hardware_run/lane.rs`). Before, an earlier
failure kept its place alone, and the file and the cause stood nowhere
in the receipt but for the word `refused` of the case's entry.

Reason: the earlier sentences say that a read of one byte more or one
byte fewer than the reported size is refused as changed, and that behind
a case that started a file refused as too long fails the case with the
file and the cause named. The later words held each only under a
condition, the count within the limit, the supervision without an error
and no earlier failure. An operator who reads a role's first failure
behind a failed supervision needs both sentences: the earlier one says
why the role failed, and the file's says that the mappings file was
extended while the case ran.

What a caller sees: a first failure can hold two sentences joined by
`; `, the earlier one first. The entry of a started case whose
supervision ended with an error now holds `mappings_after`, and
`mappings_unread` where the read gave no digest. No such case appends an
exit event, so the judge's reads of the exit event's word are as they
were.
