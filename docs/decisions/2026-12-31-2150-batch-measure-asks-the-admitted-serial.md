# 2026-12-31. The batch measure asks the serial of the volume that its caller admitted

The batch measure
(`crates/kestrike/src/storage/device/spdk/hardware_tests/batch/`) asks
`KESTRIKE_CELL_ADMITTED_SERIAL`, the serial of the volume that its
caller admitted. It compares that serial with the serial that the
device's node shows, or with the serial of this boot's mappings record
where the volume is bound, and refuses another volume with exit 2,
ahead of the identity record and the bind. Each caller sets the
variable, also one that states a count of hits: unset, and as the empty
word, it is refused by its name with exit 2. Its value is the kernel's
spelling of the serial, with no hyphen (`vol0123456789abcdef0`).

Reason: the command zeroes the head of the volume that it binds, and
nothing else in its call says which volume was meant.

This replaces no decision. The entry of 2026-12-26 in
[Decisions](../DECISIONS.md) on the variable stands as written: the
cell's measure command keeps it optional and compares nothing where it
is unset, but for a run of the shipped owner on an `ebs` volume, which
refuses to start without it.
