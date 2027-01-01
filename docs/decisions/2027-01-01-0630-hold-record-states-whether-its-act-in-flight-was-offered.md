# The hold's record states whether its act in flight was offered, and an invalidation that was not excuses no miss

2027-01-01 06:30 UTC. Test code alone.

**The fault.** The gated owner's serving turn polls its wire first and lets the
channel hand the wire a new act behind that poll, in one turn (`Serving::settled`
of `gated/owner.rs`). So an act can stand in flight with no frame sent until
the next turn's poll. Where the owner parks at a held instant on that turn, its
record `cell-instant.<ordinal>` names the act in `in_flight`. `in_flight` of
`gated/crash.rs` read such a record of an invalidation as an act that the cache
may have applied, and excused the miss of a fill that the recovery owes. The
cache never saw that invalidation, so the miss is a loss.

**The record.** `Flight`, the record's member for the act in flight, takes the
member `offered`: whether the act's first frame went to the client's engine by
the record's turn, as `Stage::offered` of `gated/ops.rs` knows it, a frame of
an invalidation or a fill's PUT. It comes by way of the wire's `Counts`, which
take the same word; no second count of acts is made. The owner's record takes a
form number of its own, 2, as the armed record has one: a record of the former
form, which stated no such member, is refused as one of another form, with an
act in flight and with none.

**The reading.** A hold's record of the start whose session wrote the
pattern's last ledger row that names the pattern's first invalidation with no
row in flight, counts as many acknowledged acts as that session has rows and
states `offered` false rules the invalidation out, as an idle record does: a
miss of that key's owed fill fails the cycle with `check:missed-fill`. With
`offered` true the miss is excused as before. The rule names the session that
parked: the record is that of a write's hold, behind which the owner served no
further turn, so what it states of the act is what stood when the kill came. A
hold at an instant of the capture pass parks nobody and its owner serves on
behind its record; an interrupted start at such an instant keeps its cycle no
result, by the rule that stood, where no failure stands ahead of that rule: a
hit with other bytes, a standing `check:1` or `check:2` and a miss that an
earlier recovery's record carries and that fails there fail the cycle first.
Every other branch of
`in_flight` stays: an answer to an ask, a record of another session and an
absent record leave the invalidation in flight, a record that names another
act in flight or counts that invalidation as acknowledged too is no result,
and the limit on an act that the wire took and ended with no acknowledgment
stands as the function's doc states it.

**Reason.** The excuse rests on one thing: the cache may have applied an
invalidation whose acknowledgment the kill cost. An act of which no frame left
the wire cannot have been applied, and the owner's own record can say so.

**Limits.** The word states what the wire handed to the client's engine, not
what the cache received: a frame that was offered and lost on the link reads
`offered` true, and its miss stays excused. The word dates no intake: it is
false from the turn that took the act until a frame of it goes out, also where
the client's engine had no room for the frame on a later turn. The case that
reads `offered`
false from a wire runs the wire's calls in the turn's order over a wire with
no session and the tenure's hook by hand; the record of an invalidation whose
frame was offered is read from an owner's own record in the pass's case of an
invalidation that the owner took.
