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
entry there the wipe found no `mappings`, passed, and removed the last
trace of a record that can name a device the host still holds bound.

The wipe takes the owner lock as every command of the cell does, and no
taking of another kind is written. Each taking sweeps the staging files of
an owner's records, and the cell's lock returns a record parked at
`cell-discard` to `mappings` where the record decodes and no entry stands
at `mappings`. The wipe takes the
lock ahead of its checks, so a wipe that then refuses can have removed
such a staging file and moved that record. The words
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
