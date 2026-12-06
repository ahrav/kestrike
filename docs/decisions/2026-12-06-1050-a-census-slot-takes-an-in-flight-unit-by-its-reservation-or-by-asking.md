A census slot takes an in-flight unit of `enroll_inflight_max` in two ways only: by its reservation, which
`Zone::admit` admits under the limit, and by asking. The loop keeps the slots that held a unit behind its last
survey that read a census: those the plan counted, and each reservation whose census write the loop committed
behind it (`plan::Memory::units`, at most the limit and the tick's exchanges, no store write). A slot whose
clauses hold (`Zone::holds_slot`) keeps its unit
where that list names it; every other such slot asks, and the slots that ask take the units the kept slots
leave, a fresh need first, then by shard, ahead of the tick's new starts. A slot that finds none free is not
counted, takes no `RecordAttach` and no `Attach`, and asks again on the next survey. A named standby whose
live entry is in the stuck set or past its bound fails its clause, asks for nothing and keeps its attach step:
the one slot with a step and no unit. The slot of a shard the survey did not read keeps the unit the list names
for it and asks for none, and a survey with no census leaves the list as it stands. Reason: every clause of
`Zone::holds_slot` was read anew on each survey, so a slot whose clause failed on one survey and held on a
later one had its unit again with nobody asking whether one was free, and the plan counted two units at a limit
of one by ten doors (the stuck set that lets go, a `Closed` bound that lifts, a repaired binding, a host that
reads lost and then live, a released entry, a drain taken back, an accepted displacing host, an unread shard, a
restart, a relisted shard). The rule is stated on the slot and not on the stuck set so that it holds all of
them. The list holds the slots with a unit and not the slots without one, because a list of returned slots
cannot tell a slot the loop has never read from one that holds, and a new loop, whose list is empty, must ask
every slot for the count to hold from its first survey; the price is that a start admitted ahead of a restart
can wait behind the slot that had given its unit away, until that slot enrolls or gives it away again
`attach_stuck_us` behind the new loop's first request or sighting of it. A mark in the census entry would
survive a restart, and was not taken: it is a format change of a versioned record and one more exact-version
write for each return. A kept slot past the limit asks as well, so the plan counts at most the limit whatever
list it is given. With that, the count on which an attach record waited behind the live attaches
(`attaching_now`) can never reach the limit for a slot that holds a unit, and the gate is removed with its
count of bare slots. The plan marks each slot's reading on its shard (`ShardPlan::unit`: absent, held or
waiting) and hands the free units out over the shards in place, in a function that only a survey with an
asking slot calls (`grant`), so the rule allocates nothing, and the survey
writes the counted slots alone, none where the plan counts no unit: a tick with no slot in flight runs no
instruction more than before the rule, and a plan in which slots ask makes no allocation more. A slot that
waits carries no blocker, as a start that waits for a unit carries none, and
a `Designate` is not withheld: it ends an enrollment and takes no unit. The wait of a slot behind a start
under a hold that stops no clock has no bound in the plan; its shard reads `enrolling` on every tick and counts
in `enrolling_past` once it has read so for longer than `attach_stuck_us`, the signal of the alarm
`enrolling-past-stuck-bound`, whose row in `RB-route-standby-capacity` now names the wait. The property stands
in the record `zone-loop-in-flight-units` with a harness over every history of four events on two shards.
A slot that holds a unit and whose host's attach the tick ends hands the unit to its shard's replacement,
whether it kept the unit or asked and took it in that plan: the replacement's start passes the limit and adds
no unit, so a shard is not charged twice for one enrollment. The plan notes an asking slot for this only where
the tick ends its host, so a plan with no such end allocates nothing more. `status.json` prints neither a
slot's reading nor the tick's steps, and its format stays as it is: the runbook's row has the operator read
`inflight` beside the limit, takes a document below the limit as one in which no slot waits, and leaves a
document at the limit undecided, each row read by its own phase. A field for the slot's reading was not taken,
because it changes the status format that every reader of `status.json` meets, and the alarm's signal does not
need it.
