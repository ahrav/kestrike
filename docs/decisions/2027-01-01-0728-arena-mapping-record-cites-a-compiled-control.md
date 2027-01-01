# 2027-01-01. The record of the arena's IOMMU mapping cites a compiled control in the place of a disposable source patch

`iommu-mapping-covers-the-whole-arena` named, as the reason it had no
control, a source patch that ran once on one commit and that no tree
holds: the registration mapped one backing page of three. The record now
names `negative_control_a_container_mapping_of_only_the_first_page` of
`crates/kestrike/src/native/registration_tests.rs`, which runs with every
suite. The body of the record's own cases takes the recording container.
The cases give it one that records what it is asked to map, and the
control gives it one that records the first page alone and has to fail at
the assertion on the mapping's length.

This changes the entry of 2026-12-29 in [Decisions](../DECISIONS.md) that
opens "Device-layer records cite controls that do not require changing the
device layer's existing files", for this record and for its test file
alone. The production sources stay as they are, as that entry asks.

The control shortens the mapping in the container, and the patch shortened
it in `ArenaRegistration::map`. Both leave the same short range for the
assertion to read. A record that names a control takes no `no_control`
member, so the patch's reading leaves the record.

The body ends the registration and releases the arena ahead of the
assertions on the mapping, so the control's panic leaves neither behind.
