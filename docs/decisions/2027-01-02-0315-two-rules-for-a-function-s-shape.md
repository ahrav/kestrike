# 2027-01-02. The proof of a quiet controller reads a function's whole capability list by a strict rule, at step 2 and again on both sides of step 7's wait

`crates/kestrike/src/native/pci.rs` holds two rules for a function's
capability list. The proof of a quiet controller
(`storage/device/spdk/quiet.rs`) takes the strict one, through `Shown`: one
sample of the status word that is not all ones, the list read to its end
with each place read once, one PCI Express capability in it and no second,
its Device Capabilities (offset plus 4 to 7) and its Device Status (plus
`0x0a` to `0x0b`) whole below `0x100`, and no other entry of the list
beginning in the span from plus 2 to plus `0x0b`. Step 2 makes that reading.

Step 7 keeps the condition it has had whole: Transactions Pending read
clear. The list is a condition on top of it. Behind the command register
step 7 makes step 2's reading again, waits on Device Status of the capability
that step 2 judged, pauses once more behind the read that shows the bit
clear, makes the reading a last time, and reads Device Status there once
more, which has to read clear again. It goes on only where both readings
lead to that capability with the reset bit clear, and never at another place.

Reason: the proof goes on only behind a reset bit that reads clear, opens
the device file behind it, where the kernel may attempt a reset, and lifts
the mark behind Transactions Pending read clear. A word that is no field of
the capability can read clear in both, and a place that was judged once does
not show that the function's list still leads there.

The other readers keep `Command::flr` and `Command::no_request_pending` and
every answer they have today, because this change does not touch them: the
network function's proof (`quiet_port.rs`), a port's open and stop,
`shown_stopped` of `native/dataplane.rs` and the resets of
`native/ena_reset.rs`. Whether those answers stand is decided apart. The
entries of [Decisions](../DECISIONS.md) of 2026-12-29 that opens "A sequence
of nine steps resets an ENA network function" and of 2026-12-26 that opens
"A stop of a network function counts as shown only where" stand unchanged.

What this closes: step 7 found the capability by a walk of its own under the
looser rule, so a list that read otherwise behind step 3's open led it to
another word than the one step 2 had judged, and step 2's walk ended at the
PCI Express entry, so an entry behind it that began inside the span was
never read. Each refusal says what was read, and a `const` block of
`quiet_tests.rs` fails the build where a host's controller gives a bare
`Command`.

Limits: these are separate reads of a live function. One change of the list
and its change back is caught at whatever instant of step 7 it comes; two
such changes inside the step are not. The reading holds an entry against the
span by the place at which it begins and takes no entry's length, so a
neighbour whose declared length reaches over the registers is not seen.
