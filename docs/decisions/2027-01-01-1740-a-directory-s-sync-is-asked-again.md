# 2027-01-01. Behind the sync of a directory the file system is asked twice more, and the answer of each call counts

A record that is written, removed or read as absent is confirmed by three
calls in a row: the sync of the record's directory, the setting of a
modification time to now, and one more sync. The last two go to the file
that the record's writer still holds open (`sync_named` of
`crates/kestrike/src/bind/record_step.rs`). Where there is no such file they
go to the directory itself (`sync_entries` beside it): behind a removal,
behind a name that is absent, and behind a file that an earlier run wrote.
An error of any of the three is an unconfirmed sync, with the meaning that a
failed directory sync had at that place before.

The invariant: no caller is told that a record stands, or that it is gone,
where the next boot can show the former state.

Reason: the sync of a directory can succeed over an entry that the file
system lost. Where a write of its journal fails, XFS shuts down and ext4
aborts its journal, and neither keeps what was not yet written. The sync of
a directory whose inode waits for no write can then still return 0.
No single further call tells the loss on both file systems. On ext4 the last
sync tells it and the setting of the time does not. On XFS the setting of
the time tells it, and the last sync can succeed again. So each answer is
taken, and a caller that took the last one alone would pass over the loss on
XFS.

What the choice rests on: one count, on one kernel for each of the two file
systems, with one writer and a disk in memory whose writes were made to
fail. In each try that lost a name one of the three calls failed, also where
the directory's own time was set. One more `fstat` in their place told each
loss on XFS and none on ext4, and a second sync of the directory alone
passed over some.

A file's sync goes through the descriptor that wrote it. In the same count
a sync through a descriptor that was opened behind the write succeeded over
a lost block in some tries, and through the writer's own in none. One place
syncs the file of an earlier process through a descriptor of its own: the
reload of a watermark log of format 2. It stays as it was, with no further
call, since nothing is told on that answer: the reload answers behind the
new file of format 3, which its own descriptor wrote and which takes the
three calls. A crash ahead of that file leaves the old one with what was
durable in it.

A directory that a start made keeps its own descriptor: its parent is synced,
and then the made directory's time is set and it is synced. The parent can
belong to another user, and only its owner or root can set its time.

What it costs: each confirmed write, removal and absence makes one change of
an inode and one sync more. Every one of them is on a path of a start, a
bind, a release, an enrollment, a published status or a replaced watermark.
A raise of a mark in place has no directory in it and is as it was. A bind
or a release that finds no record in the directory of another owner now sets
that directory's time, so it refuses such a directory on a read-only mount.
Only a directory's owner or root can set its time: the bind requires root,
and every other directory is the process's own.

Not shown: a device that loses a block and reports no error, a real drive,
direct writes, a file that grows by its write, and x86-64. For a directory
that a start made, the count did not set the time of the made directory. The
files that are written in place keep their one data sync, each through the
descriptor that wrote: the raise of a mark, and a slot of the soak's store.

Left as they were: `HeldDirectory::sync` itself, whose one caller in the
product, the publication of `status.json`, asks the two calls behind it; and
the record files of the cell's and the gated exercises that call a sync of
their own.

Rejected:

- Writing the bytes of a format 2 log back over it ahead of its sync. The
  build writes no byte of that format, and the write would rest on
  SECTOR-ATOMIC of `docs/storage-assumptions.md` for an answer that nobody
  takes.
- One `fstat` behind the sync. It is no cure on ext4.
- The two further calls inside `sync_in`, for every caller. They would go to
  the directory in the place of the written file, and a writer would then
  ask the directory where it holds the file that it wrote.
- A look at the entry behind the sync, which the boot mark makes. It reads
  what the kernel holds in memory, and that shows the lost entry.
