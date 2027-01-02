# 2027-01-02. The cell's proof of a quiet controller holds its function to the bound instance behind the open, and asks the record against the identity table under the lock of its address

The measuring cell's start under a mark of the running boot, `proved` of
`crates/kestrike/src/storage/device/spdk/hardware_tests/cell/binding/proof.rs`,
reaches its controller through `Bound::on`, as the owner's start does.
Behind the open of the device file the host's instance mark at the
recorded address is read again. A function that took the address between
the claim and that open is refused at step 3 with `Unopened::Exchanged`,
ahead of the first read of a register and of any write, with the mark
kept.

`Bound` and `Unexchanged` stand in
`crates/kestrike/src/storage/device/spdk/unexchanged.rs`. The test build,
the lab build and the build of the feature `measure` compile that file
and the variant `Unopened::Exchanged` of
`crates/kestrike/src/native/device_file.rs`. The two types stood in
`marked_start.rs`, which the cell's binary does not build, so the look
would have reached the cell's cases and not the cell. One wrapper serves
both starts. A borrowed controller is a controller
(`impl Controller for &C` in the same file), so `proved` keeps its
signature and its callers.

Behind the claim of the controller's address and under its lock, ahead
of the hugepage counts and of any call of the controller, `proved` holds
the record to the driver's identity table by `recorded_identity`. A record
whose kind and PCI pair have no row, or whose serial breaks its row's
rule, is refused with the lock given back, no call of the controller and
the mark kept. The claim's own refusals stand ahead of the record's: a
function of another pair at the recorded address ends by the line that
names the pair read, whatever the record holds, as it did before. Under a
bind's lock of the address the start ends by the lock's line, and the
next start reads the record.

The question stands in `proved` and not in `standing`, the admission of
every command of the cell: there it would change the line of each command
over such a record, and here it changes the marked start alone.

A limit stays. The open itself is made on whatever function stands at the
address, and the kernel can try a reset of that function at the open. The
look stands behind that open and undoes nothing of it.

The invariant: under a mark of the running boot the proof reads a register
of, writes to and certifies only the function whose instance the record's
bind bound, and only for a record the driver's identity table lists.

Reason: the proof's one write disables a controller, and its last step
removes a killed owner's mark. The claim read the instance once, under
the lock of the address, which pins no function, and the proof then
opened the device file by the address anew. A controller that took the
address between the two was read and could be disabled, and the first
owner's mark went.

The entry of 2026-12-29 under "Process supervision" in
[the decisions](../DECISIONS.md), which opens "Under a mark of the running
boot an owner's start removes the mark behind one certificate", names the
wrapper's file as it stood on that day. This entry says where the wrapper
stands from this change on.
