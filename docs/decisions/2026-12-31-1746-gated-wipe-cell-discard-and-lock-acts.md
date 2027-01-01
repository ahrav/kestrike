# 2026-12-31. The gated cell's wipe refuses beside an entry at `cell-discard`, and its texts say what a taking of the owner lock does ahead of its checks

This adds to the entry of 2026-12-26 in [Decisions](../DECISIONS.md) that
opens "The gated cycle's step `wipe` is a command", and to
[the decision of this day on a mark at an aside name](2026-12-31-1258-gated-wipe-judges-aside-marks.md).

The wipe confirms the handback of an earlier cycle's device by two names.
It refuses beside a `mappings` entry, as before, and beside any entry at
`cell-discard`, by `discard_vacant` of
`crates/kestrike/src/storage/device/spdk/hardware_tests/cell/binding.rs`,
which the cell's device probe, its release and its read of a standing
binding ask under the owner lock. It
refuses as well where that name does not read. Reason: a discard parks
the mappings record at `cell-discard`, and the cell's taking of the owner
lock returns it to `mappings` only where it decodes. Over every other
entry there the wipe, where `mappings` was absent and the other checks
passed, removed the last trace of a record that can name a device the
host still holds bound.

The device of an earlier cycle is confirmed handed back by a `stop` of the
cell that ended with 0, or by a state directory that holds neither a
mappings record nor an entry at `cell-discard`. Beside an entry at
`cell-discard` the wipe tells a sentence of its own, in the place of the
cell's sentence for that entry, which tells its reader to move the entry
to a free name and to run the command again. The wipe's sentence names
the entry and says that the device of an earlier cycle is not confirmed
handed back; that the entry is evidence and is kept; that the cell's
`stop` confirms nothing beside it, since with no mappings record it ends
with 1 or 2 there and never with 0, whatever its read of the volume's
block node gives; that the handback is read on
the host ahead of a retry and ahead of a detach of the volume, by the
volume's controller on the kernel's `nvme` driver and by the volume's
block node with its serial; and that behind that reading alone, and with
no command of the cell running, the operator sets the entry aside at a
free name outside the state directory and keeps it.
Reason: behind a moved entry both names were free, the wipe passed, and
nothing was shown of the device. The wipe tells the sentence only where
no entry stands at `mappings`, since its look at `mappings` stands first.
A `stop` of the cell beside the entry does one of four things, by what
its read of a standing binding finds behind its own taking of the owner
lock, which first tries to return a parked record that decodes where no
mappings file stands. With no
mappings file its read of a standing binding refuses at `cell-discard`;
it still reads the volume's block node and ends with 1, or with 2 where
it refuses ahead of its release, and never with 0. Over a mappings
record of an earlier boot it does not look at `cell-discard`: it reads
the volume's block node and can end with 0, 1 or 2. Over a mappings
record of the running boot its release refuses at `cell-discard`, and it
ends with 1 or 2. Over a mappings entry that it refuses, one that does
not read or a record of another instance, it asks no release, reads the
volume's block node and ends with 1, or with 2 where it refuses ahead of
that. `QUIET` of
`crates/kestrike/src/storage/device/spdk/hardware_tests/gated/authority.rs`,
the words that each reason naming a wipe prints for what a wipe waits
for, and `at_rest` of `gated/replace.rs` beside it, the look of the
gated commands at a cell at rest, still name the mappings record alone,
and both are left to a change of their own.

The wipe takes the owner lock as every command of the cell does, and no
taking of another kind is written. Each taking sweeps the staging files of
an owner's records, and the cell's lock tries to return a record parked at
`cell-discard` to `mappings` where the record decodes and no entry stands
at `mappings`; where the directory's sync behind that rename fails, the
name has changed and the taking returns the error. The wipe takes the
lock ahead of its checks, so a wipe that then refuses can have removed
such a staging file and moved that record, and it names an active unit
ahead of either answer on the two names. The words
`wipe removed nothing`, and "removes nothing" in the entry of 2026-12-26,
are of the wipe's own removal. `removed` of the line `WIPED` counts the
entries that left the directory by the wipe, those that its removal took
and each staging file that its own taking swept: the number that an
operator reads is the number of entries that left, and a wipe that
refuses prints no `WIPED`, so no line names a file that its taking swept.
Reason: every command that takes the lock sweeps a staging file, so no
reader can rest on one that a refused wipe left, and a taking of a third
kind would be a new mechanism in the module that fences an owner, for a
sentence of a test command's guide.

The wipe judges the mark once, by `OwnerLock::unmarked_boot`. It no longer
reads the mark's own name through the cell's `marked` ahead of that
judgment, as the decision of this day on a mark at an aside name describes
it: the judgment reads that name as well, and `marked` turns away no entry
that it admits. For a mark at its own name the wipe now prints the bind
module's refusal behind `a custody mark stands: `, which opens with the
entry's name. Reason: two judgments of one entry can come apart, and one
refusal names the entry at either kind of name. The wipe's checks and its
removal are no one act against a writer that holds neither lock of the
directory: the look that went narrowed one window for such a writer and
closed none, and `crates/kestrike/src/bind/boot_mark.rs` states that miss
for every admission.
