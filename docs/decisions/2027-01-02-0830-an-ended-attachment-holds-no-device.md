# 2027-01-02. A process whose own attachment reads ended or gone holds no device

**The rule (ENDED-HOLDS-NOTHING).** A process whose own attachment entry on its volume's record reads ended
or gone holds no device. It is kept at four places of the lab owner program `kestrike-owner run` and of the
host library under it:

- **At a start.** The start reads its role and its own entry ahead of its device claim, through the file
  store's one client, behind that client's open and ahead of the lay of the boot's mark (`unattached::ahead`
  in `crates/kestrike/src/host/unattached.rs`, called in
  `crates/kestrike-aws/src/bin/kestrike-owner/run/start.rs`). Where the entry reads ended or gone, or where
  the records give the host no tenure and no live entry, it lays no mark, claims no device, attaches no
  controller and brings up no port. It waits (`run/ahead.rs`): one read of its records a view period, the
  incarnation's entryless `Starting` status on its status pipe each status period, and one line on each of
  its two streams as it begins. It ends stopped on a stop request, as a rerun where the records give it a
  live entry or a tenure over an entry that is not ended, and with the store cycle's status where its
  client's tally names an end.
- **In a sequence.** A restart or a single-reach sequence that reads the entry ended at its own read refuses
  `Local::Ended`. The incarnation's driver runs no park behind that refusal (`unattached::refused`, the
  park's guard in `incarnate`): the caller's stop stands as ahead of every park, the incarnation returns, and
  the release detaches what the stop proved stopped.
- **In a park,** whichever exit asked for it. Each role read of the driver's park looks at the entry ahead of
  every other judgment and ends the park where it reads ended or gone (`parked` in
  `crates/kestrike/src/host/incarnation.rs`).
- **In a serving tenure,** as before this decision: the owner's poll withdraws at the read that shows it
  (`own_ended` in `crates/kestrike/src/failover/poll.rs`), and the tenure ends through its teardown, the stop
  and the release.

**Reason.** A former owner whose entry the zone had ended, so that a standby could take the shard, started
again, claimed its device and attached its controller ahead of its records, read the ended entry and parked
with the controller stopped and still attached. The provider's list keeps an attachment until the process
lets the device go, the fence's mark waits for lists without it, the takeover for the mark and the park for
the takeover. Where the volume had left the host, each later start ended at its claim, ahead of every
record, and the next followed it with no end.

**No order of a stop and of a release changes.** Nothing is detached ahead of its proven stop. A stop that
stays unproven holds the process as before, with the same words.

**The status of a start that waits is no health and no claim.** It is the `Starting` status of its
incarnation, with no tenure and no entry. A host agent renews its silence clock at an incarnation's first
status alone where the phase is `Starting` (`renews` in `crates/kestrike/src/host/agent.rs`), so it reads
the process as it read the park before: silent past the restart grace, and the host unhealthy, while the
last synced record names the host owner beside a standby on another host, and healthy in every other state
of the records. A report seals no entry of it, so the zone's loop reads no owner that serves, no standby
that waits and no request from it. The zone's loop counts a host unhealthy from its reports' health bit
alone, and ends that count at one healthy report (`accepted` in
`crates/kestrike/src/failover/zone_loop/evidence.rs`; `unhealthy` in `zone_loop/plan.rs`), so it plans for
the host what it plans for any other from the sync that names the successor: a new entry, an attach, a
standby's place. The case
`the_status_of_a_start_that_holds_no_device_is_no_health_and_no_claim_to_its_host_s_agent` of
`host::incarnation` holds the three readings. A status has no field that names a cause without an entry: the cause
stands in the run's lines and in no report.

**The order against the boot's mark.** The marks' admission stands ahead of the store's client
(`bind::admitted`), the read behind the client's open, and the lay of the start's mark behind a read that
names no cause. A start that waits, and one that a signal ends inside its wait, leaves no mark. A start that
ends in the mappings, the assignment or the store's open lays none either, where it laid and lifted one
before. The three orders that moved for every start, the mappings, the assignment and the store's client
ahead of the lay, turn no start away that passed, and let none pass that was turned away: each of them
judges what it judged, with its words, and the marks' admission refuses ahead of them what the lay's guard
refused. The sixty-one cases of `crates/kestrike-aws/src/bin/kestrike-owner/run/tests.rs` stand as they
stood and pass over the new order, the cases of each start that is turned away among them; three hold a
part more, and the one that reads the order of the start's source reads the moved lines.

**The exits.** No kind of exit is added. The sequence's refusal keeps its exit, `Exit::Refused` over
`Local::Ended`, which asks for a park by its kind and gets none from the driver; the park and the wait leave
as `Rerun::RoleChanged`, and a wait whose read fails on a withdrawn client or ends its store cycle as
`Rerun::Records`. The run ends each at status 3, or at status 9 behind the cycle's end, and its last line
names the cause where a read of the process showed it: the sequence's refusal and the start's read ahead. A
park that left on changed records says "records or role changed; its own entry may read ended or gone",
since its exit is the one of every changed record. A kind of its own needs one line in
`crates/kestrike/src/storage/device/spdk/hardware_tests/gated/owner_refused_tests.rs`, whose match names
every kind of `Rerun`, and waits for that file.

**The bound, by its parts,** from the write of the ended entry to the free device:

- At a start that begins behind the write: no part, since the start claims nothing.
- In a sequence: the time to the sequence's own read of the volume record, which no number of the tree
  bounds beyond the deadlines of its device steps; the stop's patience of 30 s for the controller's proof
  (`PATIENCE` in `run/stage.rs`); the release, whose teardown the plan bounds at 60 s (`Plan::dataplane`).
- In a park: one view period of the word, one second (`PARK_US` in `run/tenure.rs`), and the role read behind
  it; the stop stands ahead of the park; the release as above.
- In a serving tenure: the owner's poll, one read of the volume record a view period of the configuration
  inside the serving window; the teardown's drain of 30 s at the most (`PATIENCE_US` in `run/tenure.rs`); the
  stop and the release as above.
- No number of the tree bounds a request of the lab's file store, which states no request deadline, and a
  stop that stays unproven has no bound: the process keeps its custody.

**Not kept, each with its case.**

- A park over a live attachment entry of its own holds its controller and its port, each stopped and still
  attached, until the park ends. `Exit::parks` in `crates/kestrike/src/host/exit.rs` and
  `docs/runbooks/failover/RB-attach-slots.md` say that a parked process holds no device; each now says this
  case directly behind that sentence.
- A standing mark of this boot over a recorded function that has left the host ends each start as before,
  with the same words: nobody calls a departed function quiet, and no rule of the mark moves. The case is a
  process that a signal ended between its lay and its release, behind which the volume left the host.
- A parked owner's request to retire is stated no longer once the park ends over its own ended entry. The
  park's last status comes back with the incarnation's end, the supervisor hands it over once where the cell
  had not taken it, the agent seals its entry while that receipt is fresh, and the next start states none
  (the fourth kind of `a_park_of_each_kind_ends_at_the_role_read_that_shows_its_own_entry_ended`, and the
  case of the status above).
  Behind a takeover the request is void by ROLE-BOUND (`crates/kestrike/src/failover/poll.rs`), and the new
  owner's own sequence states its own: a bring-up that ends short of `Live` with the request builds its
  status from its own custody (`short_request_status`, called in `ended_short` of
  `crates/kestrike/src/host/serve.rs`). Behind a new attachment entry of this host its own next incarnation
  states it: `begin` builds a fresh acquisition's request from its own end (`fresh_request_status`, called
  in `begin` of `crates/kestrike/src/host/incarnation.rs`). Where the record keeps naming the host owner over its ended entry and
  no standby takes over, nobody states it again: the alarm row `owner-attach-ended` of
  `crates/kestrike/src/failover/report/alarms.json` counts such a shard, a ticket, and `shard-unserved`
  pages once nobody serves it past the zone's bound (`ZoneBounds::unserved_us`); the report that sealed the
  entry is the last that carries it.
- The wait of a start has no end of its own on one road, as the park before it: a record that keeps naming
  the host owner beside a standby that never takes over. The host then reads unhealthy as before. Two
  alarm rows tell of it: `owner-attach-ended`, of the class `paging-rule`, a ticket on the route
  `recovery`, at the third status in a row that counts a shard whose record names an owner over an ended
  or gone entry; and `shard-unserved`, of the class `protocol-event`, a page on the route `ownership`,
  once nobody has served the shard for longer than `ZoneBounds::unserved_us`.
- A device that leaves in the middle of a start while its entry still reads live, since the zone has not
  written the end yet, ends that start at its claim, its attach or its bring-up with status 1 and its
  cause, and the next start reads the live entry and claims again: the starts go round at the
  supervisor's backoff, each with that end, until the zone's write of the ended entry, behind which the
  next start waits. No number of the tree bounds that write from the device's leave, and no rule of this
  decision stops the row ahead of it.
- The fleet's histories (`crates/kestrike/src/net/takeover_history_tests/fleet/`) step `begin` and the plain
  wait of `serve::wait` themselves. They model an ended target as a park that judges its role alone, as
  before this decision, and hold no model of the wait of a start: the rule is held where the process runs,
  so no row of a fleet history counts as its proof. With the rule inside the restart's exit, and then
  inside the plain wait, fleet cases failed, each over a target that started in a row where no model of a
  waiting start stood, which is why the guard stands in the driver. The cases that run `incarnate` itself
  over an ended entry are `a_restart_over_its_own_ended_entry_ends_behind_its_stop_with_no_park` and
  `a_park_of_each_kind_ends_at_the_role_read_that_shows_its_own_entry_ended` of `host::incarnation`.
- A standby that waits with its controller is run by no build. Under this rule such a wait ends over an
  ended entry of its own as a park does, and the change that brings the wait meets the rule there.

**What an operator sees change.** A lab owner whose attachment entry reads ended or gone, and one that the
records give neither a tenure nor a live entry, runs on under its supervisor with the phase `Starting` and
the line `waiting: the start holds no device: ...` in the supervisor's record, where it parked over its
controller, ended at status 7 or ended at status 1 in a row. An owner whose entry ends under its park ends
at status 3 where it stayed parked. The starts that a refused mark, a refused configuration, the mappings or
the assignment ended end as before, with the same words.

This narrows, for a start of the lab owner alone, the sentence of the order of a start in
`crates/kestrike-aws/src/bin/kestrike-owner/run/start.rs` that placed the mappings, the assignment and the
store's client under the mark's rule: they stand behind the marks' admission and ahead of the lay.

It narrows as well the entry of 2026-12-25 in [Decisions](../DECISIONS.md) that opens "The lab build's
`run` runs no standby's wait": a host that the records name standby, or in no role, ends its run at status 7
over a live attachment entry of its own, and waits with no device where it holds none or an ended one. The
read ahead of the claim stands ahead of the `Starting` status of a start that goes on, as the store client's
open does: STARTING-ORDER is `begin`'s, whose own role read follows its status as before.
