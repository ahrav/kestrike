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
`crates/kestrike/src/storage/device/spdk/hardware_tests/`.

**The publication's look.** Behind the return of a record writer that hands
the written file back, beside its success and beside an error that follows its
rename, the publication looks at the record's name itself. It compares the
device and inode of the entry there, with no link followed, with those of that
file. The start form's writer takes no look of its own. Where another writer's
entry took the name behind the writer's look and the directory sync failed, the
publication reports the replacement, also for a file of the record's own bytes.
It reports it in the failed sync's place. Where its look finds the name absent
or fails, it reports no replacement, withdraws none that the writer reported,
and an error of the writer stands. It takes no look behind an error that hands
no file back: one ahead of a completed rename and, in the head form, a failed
unlock of the written file.

**The seal.** The seal writes nothing over an entry that the publication
reports as a replacement. Behind a first publication the end's `unsynced` word
is then the replacement's kind and not the failed sync's, and behind an amended
one it stays the first publication's. The durable entry at the name can be the
seal's first record, which can read exit 0: where a directory sync of the seal
failed, and where the amended publication's staging name was a hard link of
the first record, since that publication changes nothing at the record's name
while the name still links the first record. Behind a first publication whose
error reads neither as a replacement nor as a staging conflict the seal
publishes its amended record.

**The ready line.** The served outcome behind a failed directory sync rests on
the writer's look and on the publication's own look behind it, which reads
another file at the ready name as a replacement. Another writer's entry with
the final bytes that takes the name behind the publication's look and ahead of
the owner's read is read as the owner's.

**The merge and the batch record.** `retired` of `cell/merge.rs` removes the
merge's record and its samples file only as the files that its own publications
handed back, by device and inode. Another writer's entry at either name stays,
and the merge names it on standard error and in the printed refusal. Ahead of
each write of its record behind the first the merge looks at the name and
writes nothing over an entry that is none of its files (`vacant_or_held` and
`discard`). Where no earlier write handed a file back, the merge has nothing
to compare the entry with, and its next write replaces a regular file at the
name. Where an earlier write of its record handed a file back and another
writer's entry stands at the name now, the merge leaves that entry, writes its
record no further and removes its own samples file. Where that look fails, it
hands the record to `publish` no further either. Where an entry stands at the
name and no write handed
a file back, the record's state is unknown and the samples file stays, unless
the entry reads back as the exit 1 line that the merge prepared last.
`published` of `batch/record.rs` rolls a failed publication back by the file it
handed back; its rule of the line's bytes is gone. Each of the two removes
through `state::unlinked`. `retired` makes one further sync of the directory
where it was handed a file, removed none of its files and no removal ended the
retirement: an ordinary error of a removal ends it with that error alone, and a
failed sync behind the return of an entry that a removal took aside stands in
the further sync's place. The batch record's rollback makes that sync where the
name was vacant or held another file.

Reason: the writer's look runs ahead of the directory sync, so an entry that
took the name between the two was reported as a failed sync, and the seal then
wrote over it. A removal by name, or by the line's bytes, took a file that
another writer had put there.

What a reader sees: a file that is seen to be another writer's, by a compare
with a file that the writer holds, is neither removed nor written over. This is
no guard against a writer that moves between the look and the act, and the two
intervals differ. A removal renames the entry aside to a name of its process,
compares it there a second time and unlinks it there. An entry that took the
name between the first comparison and that rename is taken aside with it and,
where the second comparison reads another file, renamed back to the name; the
name is vacant between the two renames, and where the return fails the entry
stands at the name aside. An entry that takes the name between the look and a
write is not seen, and it is replaced only where that write's rename runs.
Each of the
three writers holds the directory's owner lock, so such a writer is a process
that does not take it. A publication whose unlock of the written file fails
behind its rename hands no file back, so neither the merge nor the batch record
removes the record that then stands. That record can read exit 0, so its
presence shows no success of the merge. The rows of `cell/measure.rs`,
`cell/state.rs` and `cell/merge.rs` are recorded again in
`workload-ebs.json` and in its copy
`campaign-perf/bench/workload.json`. Callers of the publication that keep an
arm of their own are the boundary record, the reading's report, the trip
record, and the gated owner's successor record and status record; the list is
not the whole one.
