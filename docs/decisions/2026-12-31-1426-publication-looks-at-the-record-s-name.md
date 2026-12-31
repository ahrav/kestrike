# 2026-12-31. A publication looks at the record's name itself, and the seal, the merge and the batch record leave an entry that they see to be another writer's

This file replaces in part three entries of [Decisions](../DECISIONS.md): the
entry of 2026-12-11 that opens "Behind a publication that a foreign staging
entry or a replaced record refused, the merge hands `cell-record` to `publish`
no further", the entry of 2026-12-14 that opens "Behind a failed publication of
its final ready line, the owner takes its announcement as made in one state
alone", and the entry of 2026-12-20 that opens "The cell's seal writes nothing
over an entry, and takes an entry from the record's name only while that name
holds a file of the seal". Where this file and one of them differ, this file
holds. Paths are under
`crates/kestrike/src/storage/device/spdk/hardware_tests/`. The file says what
was decided and why. The code of `cell/state.rs`, `cell/measure.rs`,
`cell/merge.rs`, `cell/commands.rs` and `batch/record.rs` holds each case with
its errors.

**The publication's look.** Wherever a record writer hands the written file
back, the publication looks at the record's name itself. It compares the entry
there with that file by device and inode, and it follows no link. It reports
another entry as a replacement, also in the place of a failed directory sync's
error and also where the bytes are equal. An absent name and a look that fails
are no replacement.

**What rests on that look.** The seal, the merge and the batch record choose an
entry that they unlink by the files that they hold, compared by device and
inode, and by no line's bytes. An entry that one of them reads as none of its
files is not unlinked, and it does not write over an entry that it has read so.
Such an entry can end at another name: a removal takes the entry aside ahead of
its second compare, and the way back can fail. Behind the final ready line and a
failed directory sync, the owner in the head form serves only where the writer
found its own file at the name, the publication reports no replacement and the
owner reads the line back.

Reason: the writer's look runs ahead of the directory sync. An entry that took
the name between the two was reported as a failed sync, and the seal then wrote
over it. A removal by the name, or by the line's bytes, took a file that
another writer had put there.

**What this does not give.**

- A compare and the act behind it are separate steps on a name. A writer that
  moves between them can go unseen: its entry can be removed, replaced, or read
  as this writer's. The seal, the merge and the batch record each hold the
  directory's owner lock, so such a writer is a process that does not take it.
- Where no write handed a file back, the merge has nothing to compare an entry
  with, and a write of it can replace a regular file at the name.
- A record that stands at the name shows no success of the merge. One that a
  failed merge left there can read exit 0.
- Other callers of the publication keep their own rules for a replacement, and
  this file decides nothing for them.
