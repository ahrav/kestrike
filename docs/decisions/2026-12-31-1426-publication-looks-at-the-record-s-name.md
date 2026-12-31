# 2026-12-31. A publication looks at the record's name itself, and no cell writer removes or overwrites another writer's entry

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
seal's first record, which can read exit 0. Behind a first publication whose
error reads neither as a replacement nor as a staging conflict the seal
publishes its amended record.

**The ready line.** The served outcome behind a failed directory sync rests on
the writer's look and on the publication's own look behind it, which reads
another file at the ready name as a replacement.

**The merge and the batch record.** `retired` of `cell/merge.rs` removes the
merge's record and its samples file only as the files that its own publications
handed back, by device and inode. Another writer's entry at either name stays,
and the merge names it on standard error and in the printed refusal. Ahead of
each write of its record behind the first the merge looks at the name and
writes nothing over an entry that is none of its files (`vacant_or_held` and
`discard`). Where that look finds such an entry or fails, it hands the record
to `publish` no further. Where an entry stands at the name and no write handed
a file back, the record's state is unknown and the samples file stays, unless
the entry reads back as the exit 1 line that the merge prepared last.
`published` of `batch/record.rs` rolls a failed publication back by the file it
handed back; its rule of the line's bytes is gone. Each of the two removes
through `state::unlinked` and makes one further sync of the directory where it
was handed a file and removed none.

Reason: the writer's look runs ahead of the directory sync, so an entry that
took the name between the two was reported as a failed sync, and the seal then
wrote over it. A removal by name, or by the line's bytes, took a file that
another writer had put there.

What a reader sees: a file that is seen to be another writer's, by a compare
with a file that the writer holds, is neither removed nor written over. This is
no guard against a writer that moves between the look and the act: an entry
that takes the name between the comparison and the removal, or between the look
and the write, is not seen, and an amended publication replaces it. Each of the
three writers holds the directory's owner lock, so such a writer is a process
that does not take it. A publication whose unlock of the written file fails
behind its rename hands no file back, so neither the merge nor the batch record
removes the record that then stands. The rows of `cell/measure.rs`,
`cell/state.rs` and `cell/merge.rs` are recorded again in
`workload-ebs.json` and in its copy
`campaign-perf/bench/workload.json`. Callers of the publication that keep an
arm of their own are the boundary record, the reading's report, the trip
record, and the gated owner's successor record and status record; the list is
not the whole one.
