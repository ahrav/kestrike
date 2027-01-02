# 2027-01-01. Behind the sync of a directory the file system is asked twice more, and the answer of each call counts

A record that is written, removed or read as absent is confirmed by three
calls in a row: the sync of the record's directory, a request to set a
modification time to now, and one more sync. The last two go to the file that
the record's writer still holds open (`sync_named` of
`crates/kestrike/src/bind/record_step.rs`). Behind a removal, behind a name
that is absent, and for a file that its writer closed, they go to the
directory itself (`sync_entries` beside it). An error of any of the three is
an unconfirmed sync, with the meaning that a failed directory sync had at that
place before.

No act needs more free descriptors at once than it did with one sync. So three
writers close their file behind its own sync, and ask the directory: the
publication of `status.json` and its seal, the exclusive create by which a
failed release makes its hold anew, and the C program's record. An install
over a standing file keeps the copy of the former one open beside the new
file, and gives back the descriptor of its candidate ahead of them. A case
under a bound on descriptors holds the publication, the exclusive create and
the install.

The invariant: a caller is told that a publication or a removal succeeded
durably only where none of the three calls failed. A report that an entry was
observed at a name is no such confirmation: the probe of a hold takes whatever
stands at the name for a hold, and a refused install names the copy that it
made. The documentation of `sync_named` states the rule for a caller, and how
far it confirms what stands.

Reason: the sync of a directory can succeed over an entry that the file
system lost. Where a write of its journal fails, XFS shuts down and ext4
aborts its journal, and neither keeps what was not yet written. The sync of
a directory whose inode waits for no write can then still return 0.

What the choice rests on: one count, on one kernel for each of the two file
systems, with one writer and a disk in memory whose writes were made to
fail. In each try of it that lost a name, one of the three calls failed, also
where the directory's own time was set. On ext4 it was the last sync that
failed, and on XFS the setting of the time, behind which the last sync could
succeed again. So each answer is taken. One `fstat` in their place failed
over each loss on XFS and over none on ext4, and a second sync of the
directory alone passed over some.

A file's sync goes through the descriptor that wrote it. In the same count a
sync through a descriptor that was opened behind the write succeeded over a
lost block in some tries, and through the writer's own in none. A writer that
closed its file has synced its bytes ahead of that, and the directory answers
for the name. These places sync a file through a descriptor of their own, and
none of them takes a success as the proof of a write:

- The reload of a watermark log of format 2 syncs the log that it converts.
  It does not rewrite it. That first sync can refuse the conversion, and its
  success proves nothing of the earlier write. The reload answers behind the
  new file of format 3, which its own descriptor wrote and which takes the
  three calls. Where both the old bytes and its name were durable, a crash ahead
  of that file leaves the old one; otherwise the former writer's own crash
  outcomes still apply.
- The soak's store syncs a record's slots ahead of its read of them
  (`current` of `crates/kestrike/src/soak/store.rs`): in `load`,
  `read_settled`, the check of a record that stands in `write`, for a create
  as for an exact write, the look at a staged copy in `cleared`, and the
  reset's look in `unguarded`. Ahead of a settled answer, and ahead of an
  update that matches, a record that the store has not settled is written
  again, whole or its slot, and synced through the descriptor that wrote it.
  A condition that fails at the look at the standing record writes no slot. A
  create that is refused only as it publishes can have written its staged
  copy, and it replaces no standing record. No such answer says that the
  record is on the disk.

For a level that `prepare_state_dir` or `make_state_dir` makes and hands to
`named` of `crates/kestrike/src/bind/binder.rs`, the parent is synced, and
then the directory found at the checked open is asked, opened for reading as a
directory with no link followed. The parent can belong to another user. Where
a call fails they try to remove the directory, and a next call makes it again
only where the clean-up worked and the name is still free. Where the level
remains, the success of a next call over the standing directory is no retry of
the failed sync. One way leads around `named`: where each level stood at the
look of `prepare_state_dir`, it asks for the whole path to be made all the
same, and a level that is gone by then is made there with none of the three
calls behind it.

The C program follows the same rule by its own calls. It closes the descriptor
that wrote a record ahead of the rename, and a close that reports a lost write
keeps the name from standing. Behind the rename the three calls go to the
state directory that it holds. A failure there can stand over a name that is
visible already, and the name's presence acknowledges nothing. A name that
could not be taken away behind a failure is named on standard error, for the
`ready` record behind the stop of its start, by one attempt: a stream that
shows no room gets no word, since the program holds the lock for which a
`stop` beside it waits. The write itself has no bound where the stream shows
room and can still block, as a file on a frozen file system does.

A key or an assignment that `init` finds and keeps asks its directory's sync
alone, as before. That directory can belong to root, or stand on a mount
that is read-only for good, as a mounted secret does, and the further calls
would refuse each start of a healthy host there. The run that wrote the file
asks all three. So a second run over a file whose first write was reported
as failed does not show that its name is kept.

What it costs: each confirmed write, removal and absence makes one request for
a change of an inode and one sync more, for each directory step that confirms
a publication, a removal or an absence. A record's reader that compares the
file's times over its two reads (`contents` of
`crates/kestrike-tools/src/fis_controller/mappings.rs`) can meet the change
and refuse with `EBUSY`. A raise of a mark in place has no directory in it and
is as it was. A bind or a release that finds no record in the directory of
another owner asks for that directory's time to be set. That wants a mount
that can be written, and a caller who owns the directory or has `CAP_FOWNER`.

Not shown: a device that loses a block and reports no error, a real drive,
direct writes, a file that grows by its write, x86-64, and a made directory
in the place of the written file.

Left as they were:

- `HeldDirectory::sync`, whose one caller in the product, the publication of
  `status.json`, asks the two calls behind it.
- The supervisor's page exchange, which takes a request as placed once it is
  visible to its peer, whatever the directory's sync says behind the rename.
  The next incarnation clears the exchange.
- A plain release, with no volume and no record named, over a state directory
  with neither a lock file nor a record, which finds nothing to release by its
  lookups and asks no sync.
- One record's confirmed sync in the soak's store, which settles each name
  that waited for the directory's sync. The count wrote one record at a time.
- The record files of the cell's and the gated exercises that call a sync of
  their own, and the writers outside the cache, the store's client and the
  reconciler: the tools, the monitor's history and the simulation hosts.

Rejected:

- One `fstat` behind the sync. It failed over no loss on ext4.
- Writing the bytes of a format 2 log back over it ahead of its sync. The
  new watermark images are encoded in format 3, and a converting reload does
  not rewrite its format 2 source. The staging sweep may write an existing
  log's bytes back in place, including format 2, before removing a marked
  stage. Here the write would rest on SECTOR-ATOMIC of
  `docs/storage-assumptions.md` for a success that proves nothing.
- The two further calls inside `sync_in`, for every caller. They would go to
  the directory in the place of the written file, and a writer would then
  ask the directory where it holds the file that it wrote.
- A look at the entry behind the sync, which the boot mark makes. It reads
  what the kernel holds in memory, and that can still show the lost entry.
