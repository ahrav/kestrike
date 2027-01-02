# 2027-01-02. Every reader of a function's capability list makes first what `main` made there, and one strict reading and one read more stand behind it and can only refuse

One rule holds every reader of a function's PCI Express capability in
`crates/kestrike/src/native/pci.rs`: what the reader made on `main` comes
first, unchanged and at its own moment, and every further read stands behind
it and can only refuse. So each answer "nothing pending", and each reset bit
that admits a reset or an open, is one that `main` gives at the same moment.

The orders, with O for the older act (`Command::no_request_pending`: the
walk that ends at the first PCI Express entry and, at once behind it, the
wait on Device Status there), S for the strict reading of the whole list
(`Command::shape`), W for the wait at the place a proof judged, L for one
last read of Device Status, and J for the place that a proof's shape step
judged:

- A clear of bus mastering, a stop that only reads and a reset's read-back
  (`Command::no_request_pending_shown`): O, S, L. S has to give the place at
  which O polled, and L has to read clear.
- Each wait of the proof that resets a network function
  (`Command::no_request_pending_as`): O, whose walk has to give J ahead of
  its first poll; then S, W, S, each S with the judged answer; then L.
- Step 7 of the proof of a quiet controller: S, W, S first, as `main` makes
  them; then O at J, S and L.
- The reset bit at a port's open and at the network proof's shape step: the
  older reading (the walk and the read of Device Capabilities behind it),
  then S twice. At the controller's shape step: S, and S once more. All of
  them have to give one place and one bit.

O stands as `main` has it, and `Command::older` alone calls it. The place at
which it polls, and the place a proof judged, pass between that caller and
O's wait through one cell of `Command`, so that O takes no argument and
gives no value, as before. The cases' own reader, `Function::request_pending`,
makes its older walk and one read, then S and L; it is the one reader of
Device Status that does not go through `Command::older`.

S refuses what it refused, and more. An entry ahead of the capability may
reach none of the capability's bytes from its first on, header and pointer
among them. A length that the list declares has to hold the three bytes that
declare it. Power management (8 bytes), MSI (10, 14, 20 or 24 by its control
word) and MSI-X (12) have the length that their layout gives. A place the
reading has read is refused ahead of a second read of its header. The length
of an entry of any other id is not judged: AGP (`0x02`, `0x0e`), vital
product data (`0x03`), slot identification (`0x04`), CompactPCI (`0x06`,
`0x0b`), PCI-X (`0x07`), HyperTransport (`0x08`), the debug port (`0x0a`),
hot-plug (`0x0c`), the bridge subsystem id (`0x0d`), the secure device
(`0x0f`), SATA (`0x12`), Enhanced Allocation (`0x14`) and the flattening
portal bridge (`0x15`). No device at rest whose list the new lengths turn
away is known to this change; the repository keeps no list read from a
device, and the fixtures' lists pass.

Only a wait whose polls ran out says that Transactions Pending stayed set
through it. A read of `config` that failed says which read it was and keeps
its kind; a list that leads elsewhere says so, with both places; a last read
that shows the bit set says that.

Reason: a change that put a reading of the list ahead of the older poll
moved that poll, and a history that the older code refused then passed. New
reads that stand behind the older act cannot do that.

At step 7 no order of reads keeps both the moment of the code ahead of the
strict reading and the moment of today's `main`. On one clock, a read one
tick and the list two fixed images, the older code polls at tick 4, while
`main`'s first reading still reads at ticks 4 and 5 and its wait's first
poll stands at tick 6; one read stands at one tick, so an order makes the
older poll at its moment or the rest of `main`'s reading at its moment, not
both. The order here keeps `main`'s: everything behind the three can only
refuse, so each history that step 7 passes is one that `main` passes today.
Its price, in a model of two fixed images and none to three moves of the
list: 708 histories of three moves in which the code ahead of the strict
reading refused at its own moment and step 7 passes. `main` passes each of
them today. For the shared readers, the two waits of the network proof and
the reset bit, no history exists in which `main` refuses and the reader
passes: their first act is `main`'s own. For the controller that holds from
this order on.

Limits, by the moves of the list that a wrong answer takes, a move being one
stretch in which the list leads elsewhere, with the function's bit set
throughout, in the same model: `main` takes one; a shared reader two; a wait
of the network proof and step 7 three; the reset bit at a port's open and at
the network proof's shape step three, at the controller's two. The model
also holds 15 histories of one move in which the older reading of the reset
bit reads the function's own bit and a strict reading made in its place
reads another's; that is why the older reading stands first there. Two
inputs no count of that model covers. A list that is rewritten while a
reading walks it can lead the walk over an entry that no longer belongs to
it: the reading reads the pointer to an entry X on the way to the capability
at K, the list then takes another way to K, and X, no longer linked, points
to J; the reading follows the pointer it read, finds the capability's id,
its end and its bits at J, and gives J, though the list never led there
again. No read here sees that. And a move that begins and ends inside a
pause of one act: the model of step 7's orders plays it; for the other
readers it needs no count, since their first act is `main`'s own and a move
that no read of theirs meets changes no answer of theirs.

A proof ends where the older walk gives another place than J, ahead of that
walk's first poll. A list that moved for good is so refused once: the start
ends with the mark standing, and the next start's proof reads the shape
anew and holds its waits to what it reads then.

This is the successor of the entry of 2027-01-02 on two rules for a
function's shape
([the file](2027-01-02-0315-two-rules-for-a-function-s-shape.md)), which
stands as it was written. Of it these end: the sentence that `pci.rs` holds
two rules, since every reader takes the strict one behind its older act; the
paragraph that leaves the other readers their answers; step 7's order as the
whole of the step, since the older act, a reading and a last read now stand
behind its three; and its limit, in whose place the counts above stand. The
entries of [Decisions](../DECISIONS.md) of 2026-12-29 that opens "A sequence
of nine steps resets an ENA network function" and of 2026-12-26 that opens
"A stop of a network function counts as shown only where" stand: Transactions
Pending is read last again, and a function that the reading turns away is
held as one whose request stays pending.
