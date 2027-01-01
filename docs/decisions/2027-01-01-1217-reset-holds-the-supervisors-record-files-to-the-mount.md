# 2027-01-01. A reset opens the supervisor's two record files held to the state directory's mount

`reset_files` of `crates/kestrike/src/bind/supervise/record.rs` opens
the names `supervisor` and `open` of the state directory by
`HeldDirectory::regular_placed`, which compares the mount ID of the
pinned entry with the held directory's. A file on another mount than
the state directory, as a file with one link that is mounted at either
name is, one whose mount ID the kernel does not report and one whose
mount does not read each refuse the reset, in the line of a record
file that does not open and with no file emptied. That line says that
the supervisor's files are checked ahead of the installed records'
removal and that
the store and the installed records are not reset, and does not say
that nothing is removed: the owners' locks have swept their
directories' staging names ahead of it. Both names pass the
comparison ahead of the first removal.

This replaces, in the entry of 2026-12-28 in
[Decisions](../DECISIONS.md) that opens "An owner's admission judges an
entry of the mark of the boot only as the held directory's own entry on
the directory's mount", the words "and a reset's open of the
supervisor's two files (`reset_files` in
`crates/kestrike/src/bind/supervise/record.rs`)" in its list of the
reads that compare the file they open with its pin, and not with the
directory's mount. The other two reads of that list stand as the entry
states them.

Reason: the look checked the entry's type, its count of names and the
kept files, and compared no mount. A regular file with one name that
was mounted at either name passed, and a reset then emptied it in
place: bytes that are no record of the state directory.

Limits:

- `Record::open` holds the supervisor's record alone to the mount,
  where it opens it for appending, and `Record::opened` replaces the
  open file by a rename. The reset's look is the one place that holds
  both names.
- The comparison is made once, at the look's open.
- Not established: a reset against a real file mounted over a record
  name. That takes the right to mount, which the cases do not ask for.

The runbook: `docs/runbooks/failover/RB-activation.md`, from revision
296 on, gives the act for this line, for the line of an owner's
directory on another mount than the root and for the line of an entry
at an owner's name beyond the configuration's count;
`docs/runbooks/failover/RB-hold-device.md`, from revision 133 on, gives
the act where the start that lifts a mark names an owner's directory on
another mount.

The case, of `crates/kestrike/src/bind/supervise/tests.rs`:
`a_reset_s_look_refuses_a_record_file_on_another_mount_than_the_state_directory`
asks the look under an answer of two mounts that differ and under a
mount that cannot be read, and with nothing scripted: the two refusals,
the record's bytes as they stood, and the record's file.
