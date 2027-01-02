# 2027-01-02. A case states its start form's value from the start commit's code, and names a write of the start form by its bytes

A case of `crates/kestrike/src/storage/device/spdk/hardware_tests/cell/` that
holds a value for the start form alone states that value from the start
commit's own code. Its comment names the function of the start commit that
gives the value. Where the value is a place or a count, the comment gives the
working, from that function's rule and from the numbers of the case's own
shape, and the value stands in the case as a literal. No value is taken from
what a run in a start tree printed: such a run confirms a value that the code
gave, and gives none.

A case in which the start form writes to the device where the head form does
not names that write by its bytes. It states which bytes of the medium change,
as a range worked out from the start commit's rule for the place, what those
bytes hold afterwards, and that every other byte of the medium is as it was
ahead of the write. A count of accepted commands is a number from the same
rule, and no statement that the count grew.

Reason. The start form of the cell is the baseline of a compared pair, so what
it writes stands under a compared figure. Three cases of `owner_tests.rs`
asked of the start form only that the medium changed behind a fill that a warm
tenure refuses, and that the count of accepted writes grew. A start form that
wrote the fill's record to another block, or wrote it twice, passed all three,
and no other case read where that write went. A value copied from a run asks
the start tree to repeat what it did once. It asks nothing of what the start
commit's code promises, and a case that was split into two forms has to ask
as much of the older form as that code promises.

What the three cases hold with this change, in the start form:
`the_owner_file_is_removed_ahead_of_the_first_device_write`,
`the_owner_file_s_removal_is_synced_ahead_of_the_first_accepted_write` and
`the_authorization_s_revocation_is_synced_ahead_of_the_cold_attach_and_the_first_accepted_write`.
The start commit's warm tenure writes the whole record of its fill of key 13
and refuses the fill at its publication (`WritableFill::publish`). The record
lies in bytes 1,466,368 to 1,667,072 of the medium, by the extent allocator's
fit rule (`ExtentAllocator::reserve`) and the charge of a record
(`AllocationLayout::units`) over the shape's prefix of 52 units and the 306
units of the twelve fills ahead. It is 212 bytes of header, as
`storage/record/header.rs` of the start commit lays it out, the 200,256 bytes
of the key's pattern and zeros to the end of its last unit, and it takes 13
write commands, one for each segment that `WritableFill::receive` submits. The
cases compare every byte outside that range with the medium's image ahead of
the fill and report the first offset that differs. Where the fill ends in an
error ahead of its claim, and for the invalidation beside it, they ask the
same count and the same image as before.

One word of the header is held to a range and to no literal: its allocation
word names the lowest free slot of the key's placement window
(`free::window_of`), or the first free slot behind a full window, and that
slot differs from one storage to the next. The cases ask a slot of the pool
and the slot's first incarnation.

The cases whose start form's value stays name the start commit's function in
their comments: the lines of the install tick in `warm.rs`, the volume that
reads a device's loss at a submit alone (`Volume::poll_storage_turn`, `lost`),
the read that ends at its first failed check (`verify` of `volume/tick.rs`,
`Volume::read_drained`), and the start form's binding file, which plans no
start.

Not covered: `phases_tests.rs` holds two SHA-256 values of an ungated run's
samples for the start form. They are digests of a run's rows and state no
write to a device; no line of the start commit gives them, and they are
decided apart.

What a pass of these cases leaves unestablished: they hold the one fill of
their own shape on the simulated device, in the two builds of a start tree,
and say nothing of a start form's writes under another shape or on a real
device.
