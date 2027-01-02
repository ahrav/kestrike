# 2027-01-02. A lost volume's replacement goes on only behind a current survey that admits the loss

Each step of the zone loop that moves a shard toward a replacement volume
(the attach record, the attach request, the spare's name and the flip)
follows a survey that admits the loss: `plan::evidenced` is the one guard of
`ZoneLoop::created` in `crates/kestrike/src/failover/zone_loop/replace.rs`.
A mark of an earlier loss stands in place of that reading on no tick. This is
the rule that `docs/storage-assumptions.md` stated ahead of 2026-12-20.

**What ends.** On 2026-12-20 the loop that sent a detach for its loss fence
began to take the run of lost readings that the receipt's fence mark holds as
the loss itself (`ZoneLoop::loss_kept`), on a complete survey of whatever
content. So a volume that came back healthy behind the detach still lost its
shard, which went on over an empty volume, and a restarted loop answered the
same survey with a wait. The naming, the flip and the steps ahead of them lose
that reading. Its reason had gone before it:
a detached volume may list no status value, and since the loop reads a volume
in state `error` as lost under every status, a volume that is still lost
reads so in each later survey. No build outside the tests writes the mark, so
in each of them the reading had no effect yet.

**What stays of that change.** The kept loss still stops two things, and moves
none. Beside another impaired volume it makes the correlated hold due, which
halts the deploy gate, and the deploy phase counts the waiting step as a
designation, so no restart is admitted beside a shard whose volume stands
detached. Nothing else holds a wave off there. The barrier of a hold behind a
detach stays (HOLD-BARRIER, `Reconciler::latch`), and so do the mark's other
uses: a restarted loop and a peer alarm `Fence` at once behind a detach that
another run sent, and an overdue loss fence that sent none leaves the shard to
the takeover's fence (`ZoneLoop::lapse`).

**What ends the wait.** Behind the detach the loop alarms `Fence` on each
survey that does not read the loss. Where the volume reads available, the two
rules of 2026-12-25 and 2026-12-26 end it with no act of a person: the attempt
is withdrawn past three settle times and the loss run, and the shard's next
standby takes over on its own volume. Where the volume reads lost again, the
flip follows two clean listings. Under a correlated hold a person's release
comes first, as ahead of this change.

<!-- figures: simulated failover::zone_loop::tests::replace::barrier::order::closure::withdrawal::a_volume_that_came_back_has_its_next_owner_870_s_behind_the_flip_of_a_lost_one -->
**The price.** A shard whose volume came back stays without an owner 870 s
longer. On the loop's double at the default times the withdrawal comes 920 s
behind the loss and the new tenure 1,560 s behind it, where the flip of a
volume that stays lost comes at 690 s.

It buys every object that the volume holds: on the fleet's history the shard
served all seven of its objects from its own volume, and behind the flip none
of them from an empty one. The bound of three settle times stays as the rule
of 2026-12-25 has it, since a shorter one would let a volume that reads lost
and healthy in turn spend the shard's attempts.

**The limit.** A detached volume that lists no status value in another state
than `error`, or that a person deleted ahead of the flip, reads neither lost
nor available. The flip and the withdrawal both wait under the alarm until the
volume lists a value or a person acts, and no command of this tree ends that
wait. Over the deleted volume the loop waited ahead of this change too, since
it flips behind two clean listings of the volume and a deleted one has none.
What a person can do today is step 5 of
`docs/runbooks/failover/RB-correlated-hold.md`: list the volume with its state
and its status checks, open the case with the provider where it reads `error`,
wait for its first check where it reads available, and take the decision to
give it up to the zone's owner. He should delete no lost volume ahead of the
flip, and the runbook says so.

**Two roads read no loss of the volume and stay as they were:** behind a
sealed exit, and behind an unfenced exit whose owner's host is lost on a
complete view.

This turns three places of earlier entries in `docs/DECISIONS.md`. Of the
entry of 2026-12-26 that opens "Format 2 of the replacement receipt comes in
two builds", two of the three rules that wait for the build that writes the
mark still wait for it, the immediate alarm and the lapse; the first, a flip
on loss evidence kept after the loop's own detach, comes with no build. Of the
entry of 2026-12-29 on the fence mark's confirmation in step 2 of
`docs/runbooks/failover/RB-activation.md`, the confirmation stays, for those
two. Its sentence on a missing mark names a wait over a volume with no status
value: a build that writes the mark now waits there as well.
