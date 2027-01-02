# 2027-01-02. Every reader of a function's capability list takes one strict reading, and every read of Device Status stands between two of them

`crates/kestrike/src/native/pci.rs` holds one rule for a function's
capability list, `Command::shape`: one sample of the status word that is not
all ones, the list read to its end with each place read once, one PCI Express
capability in it and no second, its Device Capabilities (offset plus 4 to 7)
and its Device Status (plus `0x0a` to `0x0b`) whole below `0x100`, no other
entry of the list beginning in the span from plus 2 to plus `0x0b`, no entry
ahead of the capability declaring a length that runs into that span, and
Device Capabilities that are not all ones. The walk that ended at the first
PCI Express entry is gone.

Every reader answers for a function which that reading turns away as it
answered for one that shows no PCI Express capability. A port's open
(`Function::over`) keeps no reset bit, so `Function::reset` refuses. The wait
for Transactions Pending (`Command::no_request_pending`) ends `Unsupported`, in
words that say what was read: that kind says that nothing was shown, never
that nothing is pending, and each caller holds what it held on a wait that
ran out. Both proofs (`storage/device/spdk/quiet.rs`, `quiet_port.rs`) end at
their shape step, in those words.

Every read of Device Status stands between two readings (`Command::between`).
The wait makes the reading, polls Device Status of the capability that the
reading gave, and makes the reading again, which has to give the same
capability with the same reset bit. Where the caller judged the function's
shape earlier and acted on it, as each proof does at its shape step, both
readings have to give that answer: both proofs read through `Shown`, which
keeps the place and the bit of its shape step, the bit clear for the
controller's proof and set for the network function's.

Reason: a word of all ones, a word past the 256 bytes a capability list
spans, a word that the list gives to another entry and a word at a place the
list has left are no answer of the function. The walk that ended at the first
PCI Express entry took each for one: a port's stop, the stop of a refused
start and the reset of a network function then read "no request pending"
there and gave the function's memory back, and the network function's proof
read "can be reset" there and opened the device file.

This replaces, in the entry of 2027-01-02 on two rules for a function's shape
([the file](2027-01-02-0315-two-rules-for-a-function-s-shape.md)), the
sentence that `pci.rs` holds two rules and the paragraph that leaves the
other readers their answers: that question is decided here. The strict rule
of that entry stands, with two refusals more, and the controller's proof
keeps every refusal it had; Device Capabilities of all ones, which it refused
as a set bit, it now refuses in words of their own. The entries of
[Decisions](../DECISIONS.md) of 2026-12-29 that opens "A sequence of nine
steps resets an ENA network function" and of 2026-12-26 that opens "A stop of
a network function counts as shown only where" stand: where they say that a
function which lists no PCI Express capability is held as one whose request
stays pending, a function that the reading turns away is held so too.

Choices made with it:

- A port keeps the reset bit of its open and no place. Its waits make both
  readings themselves, and `Function::reset` writes the kernel's `reset`
  file, which names no place. A port's later waits are not held to the shape
  its open read: a function that did not answer at the open and reads whole
  at the stop is shown stopped by the stop's own readings.
- A neighbour's length is judged where the list declares it: a
  vendor-specific capability and Advanced Features hold it in the byte behind
  their header. An entry of another id declares no length in the list, and
  how far it runs is not judged.

Limits: these are separate reads of a live function. A list that changes and
changes back between two readings, around one read of Device Status, is seen
by neither, and no read of these registers shows it. The claim is no wider
than that the function's list led to the word on both sides of the read.
