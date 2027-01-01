# 2026-12-31. The receipt table takes every final ACK time but the last, and a held slot no longer marks the time

The receipt table of the client's namespace, `Wires` of
`crates/kestrike/src/net/client_namespace.rs`, keeps one word for each
wire slot, `ack_at`: the time at which the slot's final ACK becomes
due, and `u64::MAX` where none waits. Two things change.

The mark of a held slot goes. Bit 63 of the word marked a slot that a
later request holds. Nothing read the mark. `kept`, the bitmap beside
the word, already tells a waiting final ACK whose slot a later request
holds from one whose slot is free. The word had three kinds of reader.
`hold`, `release` and `unwait` compared it with `u64::MAX`. `ripen`
masked the mark off. `waiting` compared the times themselves, to rank
the free slots of a peer for its next admission, and it read the word
only of a slot in `kept` that no request holds and no refusal marks: a
slot that a later request holds has left `kept`, so no held slot's
word reached that comparison. `hold` now
takes the slot out of `kept` and leaves the word, `release` puts the
slot back and leaves the word, and `ripen` reads the word as the time.

`Wires::wait` holds the time to `u64::MAX - 1` (`LAST_ACK_US`), the
one bound that the empty word asks for.
`ClientNamespace::leave_received`, where the time enters the
namespace, states it.

What stood: three times collided with the word's two other meanings. A
time of `u64::MAX`, which the fetch core schedules for a GET that
completes within one gap wait of the clock's last value, read as an
empty slot: the wait was counted and never ended, and no tick made the
ACK due. A time from 2^63 on lost bit 63 where the table read it, so a
later final ACK became due with an earlier one. A time of 2^63 - 1
read as an empty slot once a later request held the slot.

The outcome now, for the table's clock: a wait is counted once while
it stands, and the first tick at or behind its time ends it and makes
its final ACK due, once. For each time up to `u64::MAX - 1` no earlier
tick does. A wait whose time is `u64::MAX` is never read as empty and
never lost: the tick of `u64::MAX - 1` ends it, one microsecond ahead
of its time.

The clock is one of the ways a wait ends, and the others stand as they
were. A wait ends early with its ACK due where a further request of
the peer is admitted while the receipt's own request still holds its
wire slot, and where a DATA frame that names the ended request arrives
while the table retains the receipt. No other frame of the ended
request ends the wait or changes the GET's outcome: a PARKED or an
ERROR that names a completed GET reaches the fetch core, which decides
nothing of a GET that is decided. While the completed GET still
stands in the request table, an ERROR of request pressure that names
it marks its wire slot as refused, and the peer's next admission reads
the mark: it passes over the slot while another is free and unmarked.
Once the GET is retired such an ERROR routes to no request and marks
nothing. The client's close ends every wait with its ACK due, by a
tick it forces at `u64::MAX`: that is the teardown, and no timer's
expiry.

A wait ends with no ACK due where a later request on the slot is
handed out: at the hand-out of a later GET's first GET frame, or
where a transport call reaches the first control frame of a later
upload. Either drops the receipt. A later GET that is cancelled ahead
of its first GET frame hands out a CANCEL, and the receipt stays. A
wait also ends with no ACK due where the fetch core ends a session's
requests: at the session's end, and where the shard route no longer
binds the session's tenure while the session stays. That cleanup
clears every wait of the namespace, those of another peer among them;
the engine's client runs one peer. While the table retains the receipt it outlives
the wait, so a later DATA frame of the owner that names it makes the
final ACK due again: the table gives a wait one due time under the
clock, and promises no count of ACKs for a GET and no delivery.

The hand-out of a first GET frame comes ahead of the transport's take.
Where that call then returns `Ok(0)`, the GET is put back and the
receipt is gone all the same; a final ACK of that receipt
that the same call carried is not put back either, since its identity
went with the receipt. So the guarantee that a final ACK becomes due
at its time while a later request holds its wire slot holds where
that request's first GET frame was not handed out and put back. That
stood before this change and stands behind it; the change that drops
the receipt once the transport has taken the GET cures it.

The time the table stores is a deadline, and the tick that reads it
can come later. The ACK becomes due at the first tick at or behind the
stored time, whatever that tick's own time is, and at no tick ahead of
it.

The invariant: while its wait stands, a final ACK is counted exactly
once, and the table's clock makes it due once, at the first tick at or
behind its own time and at no earlier one. The one exception is stated
where the time enters.

Two orders change with the mark, at times no clock reaches. Both are
the order the table's texts already stated.

The first is the order of an admission. `waiting` ranks the free wire
slots of a peer whose receipts wait by their times, and the request it
admits takes the first: that slot gives the request its wire ID, and
its first hand-out, a GET's or an upload's as above, drops that slot's
receipt. `release`
cleared bit 63 of the word also for the request that had left the
receipt, so a time from 2^63 on stood in the word without that bit
once its own request gave the slot up, and ranked ahead of every time
below 2^63 that was greater than its remainder. Of two free slots
whose final ACKs are due a hundred microseconds short of 2^63 and a
hundred behind it, the next request took the second; it now takes the
first, the one that has waited longest. No tick stands between the
two orders: the next wire ID and the receipt that the hand-out drops
differ.

The second is what an admission does to a final ACK left at
`u64::MAX`. `wait` stored that time as the empty word and set the
slot's bit in `kept`, and `hold` cleared the bit only for a word that
was not empty. So the slot stayed in `kept` under the later request
that took it, and the admission read it as a receipt whose own request
still holds its slot: it made the old final ACK due at once, and left
the wait counted. The time is now kept as `u64::MAX - 1`, `hold` takes
the slot out of `kept`, and the final ACK waits as every other does
under a later request: until its time, or until that request's first
hand-out, a GET's or an upload's as above, drops its receipt.

Reason: the two forms were a final ACK's presence kept apart from its
time, as the slot timers of `crates/kestrike/src/net/slot_index.rs`
keep a timer's, or the range stated at the interface and checked where
a time enters. The first needs a bitmap in the table of every peer, so
`Wires::charge`, and with it the bytes a namespace charges its
caller's budget, would grow by one word for each 64 wire slots of each
peer. That is a number a caller's budget reads, paid in every table
for times no clock reaches. The choice of the second form was ruled in
the owner's place. It keeps the table's one word a slot and its
charge.

Within the second form the smallest statement was built first: one
bound at 2^63 - 2 that left the mark in place. Measured on the
completion's path it did not meet the criterion fixed for it, so it
did not land. The form that lands takes the mark's two writes of the
word off the paths of an admission and a release, and adds one
comparison where a completion leaves its receipt. It also gives more:
only one time, and no longer half the clock's range, is held to
another. It was measured twice. By the criterion of its first measure
it read not met, on a workload whose timing loop the compiler had
shaped differently in the two programs. A measure whose loop has one
shape in every program, by the same criterion, decided the landing and
read met; that such a measure decides was ruled in the owner's place.

No number or counter that a hosted caller reads changes. No clock in
microseconds comes near the times this decision is about: 2^63
microseconds are over two hundred thousand years.

Four cases hold it. In
`crates/kestrike/src/net/client_namespace_tests.rs`,
`a_final_ack_becomes_due_once_at_its_time_or_at_the_receipt_table_s_last_time`
leaves final ACKs at `u64::MAX`, at two distinct times above 2^63, at
2^63 - 1, at `u64::MAX - 1` and at 700 microseconds, and requires
each to be counted once and to become due once at the time its row
names, with its receipt still in the table, and
`a_final_ack_outlives_a_later_request_released_ahead_of_its_first_hand_over`
requires the same of a final ACK whose slot a later request took and
gave back ahead of the hand-over of its first frame. That case
requires that the slot stays out of `kept` while it is held and comes
back into `kept` at the release, and it makes the table read the
held slot's word at a tick, once while the later request holds the
slot and once behind its release.
`a_final_ack_becomes_due_at_its_time_while_a_later_request_holds_its_wire_slot`
crosses the time while the later request still holds the slot: the
old final ACK is due at that tick, once, with its receipt, ahead of
the later request's first GET frame. It then runs twice. With no
other wait, the release of the later request must bring back no
identity and no deadline, and the peer's next request must take the
free slot below. With a receipt of a second peer waiting, so that the
table still counts a wait, the case reads that wait's deadline and no
due identity ahead of the release and again ahead of the closing tick;
the release must leave the slot out of `kept`, the peer's next request
must take the free slot below it, and the closing tick, which reads
every word, must make the second peer's ACK due alone, with its
receipt. In
`crates/kestrike/src/net/fetch_tests.rs`,
`a_get_completed_at_the_clock_s_last_values_sends_its_final_ack_once`
completes a GET a hundred microseconds short of the clock's last value
and requires its final ACK at the tick of `u64::MAX - 1`, at no
earlier tick, and once. The cases reject the table as it stood, the
table without the bound, the bound beside the mark, a `hold` that
leaves a held slot in `kept`, a `release` that does not put it
back, a tick that makes an ACK due only for a slot in `kept`, a
`release` that puts back a slot whose receipt has no time left, and a
tick that leaves a held slot's time in its word.

The case of the admission's order,
`the_next_request_takes_the_free_wire_slot_whose_receipt_waits_longest`,
gains the row of the two times on the two sides of 2^63 and requires
the slot of the earlier one first. It rejects the old order, and a
table that strips bit 63 only where it ranks the slots.

This replaces no decision.
