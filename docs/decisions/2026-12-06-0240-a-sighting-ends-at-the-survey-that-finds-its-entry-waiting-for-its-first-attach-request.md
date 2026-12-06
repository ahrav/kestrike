`ZoneLoop::stuck` ends the sighting of a live, unenrolled entry at a survey that reads the entry's shard and
finds it waiting for its first attach request: the census slot on the entry's own host at the record's target,
`Attach::of` not `Closed`, a volume record for which the attach step would send the request of the instance
the directory lists for the host (`requestable`), and a listing of the volume, read whole as the plan reads it,
that omits that instance. A survey that cannot read the listing, or that fails to read the shard, keeps the
sighting, and so does one that finds the slot at an earlier target than the record's or a record the attach
step refuses: one that accepts no census reservation, an entry bound to no instance or to another one, or
bindings that do not hold of the record as a whole. A survey that finds the entry waiting
under a listing that cannot tell, whatever a single row of it shows, also leaves the sighting unjudged: the
entry stays out of that survey's stuck set. Reason: a sighting stood until the entry left the record, so one made
while a shard had no census entry aged past `attach_stuck_us` and still counted as stuck on the tick after the
reservation. `Zone::holds_slot` then read no in-flight unit for a named standby's slot, the plan admitted another
shard's reservation, and the first attach request took the entry out of the stuck set again: two units in
flight at `enroll_inflight_max` 1. The other cures leave the stale reading in place for another reader of the
set: an exemption in `Zone::holds_slot` would keep `Zone::ends` ending a slot host whose slot returned to it,
and a drop at the reservation's write would miss a slot another loop moved. Ending the sighting where its
condition ends gives it the rule the displacement and listing clocks already keep, a run of surveys, and the
record `zone-loop-attach-reclaim` already states that such an entry waits for its first attach request. The
listing clause keeps a survey with no listing from ending a sighting it cannot judge. Such a survey judges the
entry stuck by that sighting no more than it ends it: with the listing of a named standby's volume unreadable
on the one survey behind its reservation, the aged sighting kept the entry in the stuck set, the slot returned
its unit, another shard started, and the next readable listing ended the sighting, the same two units by
another road. The unjudged sighting keeps the unit with the slot until a listing reads, which ends the sighting
or shows the instance; it stands in the sighting's own value, so the survey allocates nothing for it. The
survey asks the listing as the plan does, whole: a row that shows the instance beside an identifier that does
not parse, or in one of two rows that disagree, is a listing the plan cannot act on, and reading that row as a
show judged the sighting and returned the unit on the same road. The binding clause keeps the sighting of an
entry the loop will not request: the plan requests the instance the directory lists for the host, and the
attach step refuses an entry bound to no instance or to another one with no request time, so ending that
sighting, or leaving it unjudged, left a named standby's slot its unit for ever and a slot host outside the
record's roles no clock; such a standby now returns its unit at the bound, as before the rule. The survey
does not restate the attach step's conditions: each restatement came short of the step by one clause, the last
by the record-wide binding check. The step's preconditions for a request, as far as the volume record decides
them, stand in one function, `requestable`, which the step calls for its refusals and the survey for the
waiting state, and a test walks every refusal of its type. A table of the function's states, written from the
code by a seat that wrote none of its forms, holds each of these as a row with its test. The target clause keeps
the sighting where the plan requests no attach on the slot: an owner bump leaves the slot at the earlier target,
`Zone::enroll` then starts the shard anew through `Zone::choose` with the slot host as its one candidate, and
while `choose` refuses that host its entry gets no request time, so the sighting is the one clock that ends it;
the reservation writes the record's target ahead of the survey that ends the sighting, so the limit holds as
before. With the slot at the record's target the plan's next step for the entry is its attach request, and a
hold of the slot host that withholds the step, `DeviceFailureHold`, leaves the sighting ended with no request:
the entry waits for the hold's length, as an entry does there that no survey sighted. That is kept, because a
sighting left to age under the hold would return a named standby's in-flight unit and the request behind the
hold would take it back, which is the fault above. A slot host that is no named standby and whose slot returns
to it at the record's target after `attach_stuck_us` on another host now takes its attach request where the
plan ended its attach on the next tick.
