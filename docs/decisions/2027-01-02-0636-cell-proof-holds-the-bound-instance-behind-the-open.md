# 2027-01-02. The cell's proof of a quiet controller holds its function to the bound instance behind the open, and asks the record against the identity table under the lock of its address

The measuring cell's start under a mark of the running boot, `proved` of
`crates/kestrike/src/storage/device/spdk/hardware_tests/cell/binding/proof.rs`,
reaches its controller through `Bound::on`, as the owner's start does.
Behind the open of the device file the host's instance mark at the
recorded address is read again. The registers that the device file opens
are read and written only behind a look that shows the bound mark. A
function that took the address between the claim and that open, where
the open succeeds, and a mark that cannot be read behind it, are refused
at step 3 with `Unopened::Exchanged`, with nothing written and the mark
kept. Where the open itself fails, the proof ends at step 3 by that
open's own line, with no look, nothing written and the mark kept.

The look stands behind the open of the device file alone. The function's
`config` is opened by the address with no look, so the configuration space
that the shape step reads ahead of the device file's open can be another
function's. The proof writes nothing there. A function that took the
address ahead of the shape ends the proof at the first step that fails: at
its shape, at the open of its device file by that open's own line, and at
the look only where both passed.

`Bound` and `Unexchanged` stand in
`crates/kestrike/src/storage/device/spdk/unexchanged.rs`. The test build,
the lab build and the build of the feature `measure` compile that file
and the variant `Unopened::Exchanged` of
`crates/kestrike/src/native/device_file.rs`. The two types stood in
`marked_start.rs`, which the cell's binary does not build, so the look
would have reached the cell's cases and not the cell. One wrapper serves
both starts. Its fields are its own: `Bound::to` names the recorded
function, and `Unexchanged::bound` reads the address and the mark for the
owner's certificate. A borrowed controller is a controller
(`impl Controller for &C` in the same file), so `proved` keeps its
signature and its callers. `controller` is the function at the record's
address, which `proved` holds to it by no check of its own.

Where the claim of the controller's address succeeds, under its lock and
ahead of the hugepage counts and of any call of the controller, `proved`
holds the record to the driver's identity table by `listed` of
`unexchanged.rs`, which asks `recorded_identity`. A record whose kind and
PCI pair have no row, or whose serial breaks its row's rule, is refused
with the lock given back, no call of the controller and the mark kept. The
claim's own refusals stand ahead of the record's: a function of another
pair at the recorded address ends by the line that names the pair read,
whatever the record holds, as it did before. Under a bind's lock of the
address the start ends by the lock's line, and the next start reads the
record.

The owner's start, `under_mark` of `marked_start.rs`, holds the same rule
by the same function: behind its bound claim and ahead of each network
function's claim and of every proof, a record that `listed` refuses ends
the start with the mark kept.

The question stands in `proved` and not in `standing`, the admission of
every command of the cell: there it would change the line of each command
over such a record, and here it changes the marked start alone.

Four limits stay. The open of the device file is made on whatever function
stands at the address, and the kernel can try a reset of that function at
the open; the look stands behind that open and undoes nothing of it. The
configuration space of a function that took the address ahead of the
shape is read. A function that takes the address behind the proof's close
and ahead of the start's own claim meets that claim with the mark lifted:
the claim refuses it, and no case runs that under a mark. A function that
takes the address behind that second claim is not seen by it, since the
environment is given an address and no open file of the function.

The invariant: under a mark of the running boot the proof reads and
writes the registers that the device file opens, and makes its
certificate, only behind a look that shows the instance the record's bind
bound, and only for a record that the driver's identity table lists.

Reason: the proof's one write disables a controller, and its last step
removes a killed owner's mark. The claim read the instance once, under
the lock of the address, which pins no function, and the proof then
opened the device file by the address anew. A controller that took the
address between the two was read and could be disabled, and the first
owner's mark went. The owner's start went on to its proofs over a record
that the driver's own identity table refuses.

The entry of 2026-12-29 under "Process supervision" in
[the decisions](../DECISIONS.md), which opens "Under a mark of the running
boot an owner's start removes the mark behind one certificate", names the
wrapper's file as it stood on that day. This entry says where the wrapper
stands from this change on.
