# 2026-12-31. Give the deploy controller its contract, and build it in the lab alone

This file is the contract of the deploy controller, the open work that the
rollout runbooks name O-12. It is a text. Nothing is built by it, nothing is
activated, and no step of a runbook closes on it. The controller is built
behind it in parts (clause 5), each in the lab alone. It narrows one entry
of [Decisions](../DECISIONS.md), by the words of 7.1.

How to read it. The eight clauses hold numbered sub-clauses. Each sub-clause
states its **Rule**; what it **Rests on**, a rule of the gate, a condition of
[the deploy controller's guide](../agents/deploy-controller.md) or a sentence
of a runbook; what breaks **Without it**; and the **Case** that will show it,
with the part of clause 5 that brings that case. A case that stands on this
tree is named by its function; a case that a part owes is described. A
sub-clause marked **For the judges** rests on a choice for which the tree
gives no ground: it lists the options weighed and the one taken.

Words. "The guide" is `docs/agents/deploy-controller.md`, and "condition 7"
is the seventh entry of its section "What a controller has to show". "The
gate" is the deploy gate (`crates/kestrike/src/failover/rollout/gate.rs`)
and "the loop" the zone's loop with its deploy phase
(`crates/kestrike/src/failover/zone_loop/deploy.rs`). The runbooks are
[RB-wave](../runbooks/failover/RB-wave.md),
[RB-rollback](../runbooks/failover/RB-rollback.md),
[RB-emergency-stop](../runbooks/failover/RB-emergency-stop.md) and
[RB-activation](../runbooks/failover/RB-activation.md). A lab build is a
build under the lab cfg `kestrike_lab`, which no shipped binary is.

## Four terms that bind this contract and every part behind it

1. **Each part is a unit.** A part of clause 5 lands as one change of its
   own, read whole a second time by a reader who did not write it, with the
   checks that `AGENTS.md` and `docs/agents/` name for its files green.
2. **The lab alone.** The controller is built and tried in the lab alone. It
   activates nothing and touches no host in service. No part gives
   `StandbyGate` a constructor outside the crate's tests and the lab cfg
   (STANDBY-GATE in `crates/kestrike/src/failover/reconcile.rs`), and no
   part wires a shipped binary to `ZoneLoop::open_deploy`,
   `ZoneLoop::rebuild_deploy`, `ZoneLoop::command` or `ZoneLoop::actuate`.
3. **The two-person step stays.** Step 13 of RB-activation stays as it is.
   Its persons decide and sign, and no program does either.
4. **The result stays not met.** The result that the runbooks' marks
   `TBD - BLOCKS EXECUTION` stand for stays not met until a shipped service
   runs behind that step. No part takes a mark off a runbook (clause 6).

## Clause 1. Who may send which order

A rule of this clause cites the branches of a runbook's step as they stand
and adds only what the controller itself does. It names no person and
changes no approval, check or hold of a step.

**1.1 One program holds the zone's loop. For the judges.**
*Rule.* The controller is the one program that holds a zone's `ZoneLoop` in
its own process, built under `Controller::Serves`, and it alone calls
`open_deploy`, `rebuild_deploy`, `command` and `actuate` on it. While a
controller serves a zone no other program actuates a loop of that zone, and
an end of the controller's process is an end of that loop and of its gate.
*Rests on.* `ZoneLoop::command` is a call on the loop's value, one command a
call, and `open_deploy` and `actuate` take the `StandbyGate`; the gate's
caps hold for one gate a zone, so "one controller per zone serializes
admissions" (SERIAL in `gate.rs`); RB-wave assumes a controller that is
"serial per zone".
*Which program runs the zone's loop.* Today the reconciler service builds a
loop for its zone under `Controller::Absent`, ticks it and publishes its
status. It opens no deploy phase and calls no actuation (7.4), and its
report source answers `Unreachable` for every host (`NoReports` in
`crates/kestrike-reconciler/src/sources.rs`), so its status holds no gate
reading and no host's report. The runbooks read the status of the active
reconciler unit's run (`run.invocation`, RB-emergency-stop step 2). Beside
a controller's loop a zone would have two published statuses, of which the
controller's alone holds the gate. In the lab the controller publishes into
a state directory of its own; which run a fleet's procedures read is the
shipped service's to settle with its unit. The entry of 2026-12-11 in
Decisions that opens "The zone loop's configuration states whether a deploy
controller serves the loop" says that "the change that gives the service a
controller adds the field", and fixes no shape.
*A second loop of the zone that holds no gate.* The caps stay safe: such a
loop admits no planned action (SERIAL). Under `Controller::Absent` it reads
the known empty set of moves until an `open_deploy` reaches it, and none of
the gate's holds: SERVED and TRANSFER-HOLDS-RECORDS in
`zone_loop/deploy.rs` bind the loop that holds the gate, and the entry of
2026-12-11 says that they fence "no other reconciler". A loop that calls
no `actuate` changes nothing. One that actuates could give a new role to a
host under the controller's move, or a designation to a shard whose
transfer the gate holds, and neither value of the configuration keeps such
a program out.
*Without it.* Two callers of one loop have no one order in which the
admissions that `ZoneLoop::deployed` returns are stored ahead of their
sends (LOGGED-FIRST), and no one mint of the orders of 3.6.
*Options.* (a) One process, as the rule states. (b) A controller apart from
the loop's service, with a wire between them: the loop and its status
outlive a restart of the controller, and the wire owes an authentication
and a rule for a lost answer of its own, on which the tree fixes nothing.
(c) A controller task inside the one service that owns the loop, which
restarts while the loop runs: no wire, but a task that finds its phase open
meets every rule of RB-wave step 3 on such a controller and on an outcome
that a survey displaced, and each needs its case. Taken: (a), which rules
those cases out (7.5).
*What (a) costs.* Each end of the controller's process ends the zone's
actuation until a successor has opened and rebuilt its phase, with a wave
or with none (SERVED): no new reservation, designation or attach start, no
step of a replacement and no flip is carried out for that time. A standby
that is already named still takes over by its own write on the shard
record (`crates/kestrike/src/failover/arbiter.rs`), which no loop makes.
*Open ground.* The tree settles a second loop that calls no `actuate`. It
does not settle one that actuates beside the controller's, and the fleet
harness refuses a wave under two reconcilers ahead of any draw. The case
that would show it is that shape admitted in the harness, judged by two
readings: no host under a standing move gains a role, and no owner and its
standby are in flight together. This contract rules the shape out and owes
no such case.
*Case.* Part 1: a loop built under `Controller::Absent` refuses the open
`Unserved`, and the controller ends there with the refusal entered and no
send; under `Controller::Serves` the same open succeeds. No case shows that
no other program actuates: that is the matter of 1.12.

**1.2 Which step orders each command.**
*Rule.* Each command but `HostMove` and `HostMoved` goes out only on an
order of a step and a branch that the table names, under that branch's own
persons, checks and holds as its runbook states them. The controller
originates `HostMove` and `HostMoved` alone, and of its own it sends
another command again only as the same command under the same order or
identity (3.2).

| Command | The steps whose branches order it | What the controller adds |
| --- | --- | --- |
| `Start` | RB-wave step 2: a first color, a later color, a renewal, and the first color again on a gate that holds no wave. RB-wave step 6: the `Start` of its replacement batch. RB-rollback step 2: each `Start` that renews a held rollback. | 1.6, 1.7 |
| `Rollback` | RB-rollback step 2, and step 3 for a later color | 1.6 |
| `Resume` | RB-wave step 6; RB-rollback step 3 | 1.7 |
| `Abandon` | RB-wave step 7; RB-emergency-stop step 2, under a stop | 1.8 |
| `Handoff` | RB-handoff step 2, and each runbook that sends through it | 1.10 |
| `HostMove`, `HostMoved` | The controller, under RB-wave step 3 and RB-rollback step 3 | 1.9 |
| `Removed` | RB-wave step 8; under a stop, the one that RB-wave step 4's order asks for | 1.10 |

*Rests on.* The row Decision authority of each runbook; the rule of the
runbooks' README that every mutating act is a step of a procedure, under
that step's approvals; the Precondition of RB-wave step 2, by which a
`Start` that renews a held rollback "is a send of" RB-rollback step 2
"under that step's approval", and by which step 6 governs the `Start` of
its replacement batch; RB-wave's rule on a lost reply: "No command goes
out again under a new order from `gate.state` and `gate.reason` alone".
*Without it.* A `Resume` that a program decides clears whatever halt is
latched when it runs, and a `Start` sent under the wrong step passes that
step's approval by.
*Case.* Part 4: over generated histories no command but a `HostMove` or a
`HostMoved` reaches the queue without an order entry (1.3) whose step and
branch the table gives for it, and an entry that names them is queued. The
case holds names: that two persons stand behind two names is shown by no
case.

**1.3 An order reaches the controller as an entry of its record.**
*Rule.* A person's order is one entry of the record (2.1) that names the
command, the step and the branch that license it, the release, the
direction and the color where the command has them, the persons that the
branch asks for, and the readings that the branch's checks and target
proof ask for; the controller queues a command only from such an entry.
The contract fixes the entry and not the surface that writes it: in the
lab that surface is a word of the lab program (part 12), run on the lab
host by the user that owns the controller's state, and in a shipped
service it belongs, with how the service knows a person, to that
service's change under RB-activation.
*Rests on.* RB-wave's row Required access, which marks the controller's
command path and its authentication; the README's two-person rule, by
which requester and approver are "each named in the evidence".
*Without it.* The record cannot show under which step, for which release
and color, and on whose word a command went out.
*Case.* Part 4: an entry whose branch asks for an approver and names none,
or names the requester, queues nothing, and one that names both is queued.
The case holds names and no persons.

**1.4 What stands ahead of every send.**
*Rule.* The controller passes a command to `ZoneLoop::command`, or starts a
host's restart outside the gate, only where four things hold: no stop of
dispatch stands, but for what 4.4 lets out under one; the zone's deploy
record names its own start (1.5); its record holds a successful rebuild of
the open phase and behind it no rebuild that the gate refused or whose
result the record lacks (3.8); and the command's entry is written (2.3).
*Rests on.* The rebuild rule of RB-wave step 3, as step 7's Precondition
restates it: the controller "sends no command and moves no host outside the
gate until its record holds a successful rebuild"; SERVED in
`zone_loop/deploy.rs`; ORDERED in `gate.rs`, by which a gate that has
completed no rebuild answers an order above the one it holds `rebuilding`
and records no decision.
*Without it.* A host's restart starts while the loop still reads every host
as under a move, or a command takes a place of the queue on a gate that
decides nothing.
*Case.* Part 4: with the record's last rebuild refused, or its result
missing, each order is refused at the controller and no call reaches the
loop; behind a successful rebuild the same order is queued. Part 9: the
same pair for the start of a host's restart.

**1.5 The holder's record gives a stop on observed displacement.**
*Rule.* The zone's deploy record (2.2) names one reserved start, which the
controller writes ahead of `ZoneLoop::open_deploy` and never uses twice;
it enters the open's result apart, as succeeded, refused or unknown, and
sends nothing on a reservation whose open it has not entered as succeeded.
It reads the record ahead of each `ZoneLoop::command` and each
`ZoneLoop::actuate`, and where it reads another start than its own it
makes no further call and ends.
*What the read gives.* A stop on observed displacement, and no more. A
holder that read its own start can still send the requests of the one
actuation it has entered, behind a successor's write. What keeps a second
sender out is the matter of 1.12.
*Rests on.* Condition 1; the second part of the entry of 2026-12-28 under
"Failover rollout" in [Decisions](../DECISIONS.md) that opens "The first
shipped service that opens a deploy phase brings three parts in the same
change"; SEQUENCE in `zone_loop/deploy.rs`; `OpenRefusal`, by which a
first open can be refused with the reservation already written.
*Without it.* A displaced holder goes on admitting and sending for as long
as its process runs.
*Case.* Part 1: a holder that reads another start makes no further call,
and one that reads its own goes on. A reservation whose open was refused
sends nothing, and the next reservation lies above it.

**1.6 `Start` and `Rollback`.**
*Rule.* The controller queues a `Start` or a `Rollback` only behind the
pre-send sequence of the step that orders it, as that step states it, each
check entered with its reading; where a check fails it takes that step's
failure branch as it stands, the stop of dispatch and the block of an
installed or possibly queued wave included. Of its own it adds three
things: the checks of condition 6 that the gate does not make; an
`until_us` minted on the clock of the run that will decide the command,
ahead of that run's newest `observed_us` by every tick the command can
wait and one tick more, and no further above it than the longest life the
phase was opened under; and, from an entered decision to return, no
`Start` of the release that the return leaves.
*Rests on.* The Precondition, the Target proof and the Action of RB-wave
step 2 and of RB-rollback step 2; the entry of 2026-12-25 in Decisions
that opens "The rollout runbooks stop a wave at a failed pre-send check
wherever a `Start` or a `Rollback` of the release is installed or can
still be queued"; conditions 6, 8 and 11; RB-rollback step 2, by which an
end that only passes the newest `observed_us` "proves nothing";
`Gate::start_head` and `Bounds::new`.
*Without it.* The gate accepts eight of the faults a person can make: a
color is left on its build behind `Done`, or the wave halts at the first
fresh report. A failed check that is only entered leaves an installed wave
admitting. An end minted on another run's clock admits for a time that
nobody chose.
*Case.* Part 6: one case for each of the eight accepted faults, for a
first `Start` whose configuration digest or policy number differs from its
descriptor, and for a swap of two rows that the gate's own comparison
passes: the gate takes the command and the controller refuses the order.
Two controls fail a check that refuses everything: a well-formed release
is queued, and so is the planned empty wave of RB-wave step 2's Target
proof. Part 4: the controller mints an end from no status of another run
and none short of the margin, and refuses a `Start` of the left release
behind a decision to return, which no case of this tree holds today.

**1.7 `Resume`.**
*Rule.* The controller queues a `Resume` only from an order by RB-wave
step 6 or RB-rollback step 3, under that step's branches as they stand. Of
its own it keeps, for each open that named `Predecessor::Unread`, a debt
that stands until the gate newly accepts a `Resume` or installs a
`Rollback`, and while a debt stands it queues neither a `Resume` nor a
`Rollback` that would install unless the order's entry holds, for each
debt, the two reads of RB-wave step 5 as that step judges them.
*The replacement batch.* The controller queues the `Resume` and the `Start`
of step 6's batch only under that step's conditions as they stand, both
entries in one write and with no actuation between the two calls, and
ahead of the first call it shows from its record that the second can meet
none of the queue's refusals. Where the second call is refused all the
same, it calls no `ZoneLoop::actuate`, enters the refusal and ends its
process, so that the `Resume` alone in the queue reaches no deploy phase.
*Rests on.* Conditions 5 and 14; the Precondition of RB-wave step 6, by
which step 5's Evidence holds both reads "for each `Unread` open that owes
them", with no change of owner left unexplained and no alarm left without
its record of a repair; the Precondition of RB-rollback step 2, by which
the two reads go ahead of each `Rollback` that would install; ORDERED, by
which a copy reads the first answer and clears nothing;
`ZoneLoop::command`, which takes one command a call, can refuse the second
`Closed`, `Full`, `Oversized` or `Ahead`, and withdraws nothing.
*Without it.* A halt whose cause nobody read is cleared, for one lost gate
or for an earlier one. Or the `Resume` is decided with no `Start` behind
it, and the gate stands under the installed release with no halt.
*Case.* Part 5: behind two opens that named `Unread`, of which the first
gate was lost ahead of its rebuild, an order whose entry holds the reads
of one debt queues nothing, one that holds both is queued, and a copy's
replayed `Accepted` ends no debt. Part 4: with the queue one place short
the controller queues neither command of the batch, and with the second
call refused no actuation follows the first.

**1.8 `Abandon`, and what one on a live host needs.**
*Rule.* The controller queues an `Abandon` on one of two paths, each under
its step's branches as they stand: RB-wave step 7, each of whose five
proofs names its own reads, and RB-emergency-stop step 2 under a stop,
which asks for its own conditions and for no proof of step 7. Of its own
it adds that the id stands in the gate's own list of unreleased actions at
a reading behind the gate's latest tick (4.1), with the target that the
step verified, and on the stop's path that its record holds a decision or
an entered refusal for every command it sent ahead of the stop.
*On a live host.* By RB-wave step 7 the order holds one of proofs 2 to 5
by that proof's own reads and, for a transfer, the account of the
transfer's write under every proof, proof 1 included. An `Abandon` under
proof 2, and one for a handoff whose owner reports
`restarting-transfer-refused` and stays live, stay blocked as that step
marks them. By RB-emergency-stop step 2 the order holds the stop, the
decisions of the earlier sends, the verified id and target, and the proof
that the authorization has ended or that the gate holds no wave; the
accounts of the requests that can still run follow in its step 4.
*Rests on.* The Precondition, the Target proof and the Action of RB-wave
step 7; steps 2 and 4 of RB-emergency-stop; `Command::Abandon` in
`gate.rs`: "A request already delivered for it may still reach its owner."
*Without it.* An `Abandon` ends its action and recalls no request, so an
abandon on no proof leaves a request that can still run on a live owner
with no account of it.
*Case.* Part 7: on each path an order that meets the path's entry is
queued, and one is refused for each thing the entry can lack: an id that
the list does not hold; on step 7's path the reads that the entered proof
names, a read at another tenure than the action's among them; on the
stop's path a command sent ahead of the stop with neither decision nor
refusal.

**1.9 A host's move outside the gate.**
*Rule.* The controller moves a host under the branches of RB-wave step 3
and RB-rollback step 3 as they stand, the stop and the partial rollout of
a failed check and of a withheld move included. Of its own it mints a
move's identity above every identity it minted for that host, and after a
refusal `unknown` a new one above the host's last ended one; it reads the
decision of the first `HostMove` of each host that is left, and not its
queueing alone, ahead of the `Start` or `Rollback` of the release's next
color; and it sends `HostMoved` by itself, under the move's identity,
once the move has ended or the host's restart is proved never to have
begun, under a stop and under a held or halted gate as well; a move
whose restart it cannot place stays standing.
*What stays unproved.* The listing that shows a move current with no
refusal is the last read ahead of the host's restart and a reading at one
tick: an owner can begin a roll behind it. The preconditions that the gate
holds in part, and the seven that condition 7 leaves to the controller,
are each made whole ahead of the restart; a second reading at the move's
end is no evidence that a fact held throughout (4.3).
*Rests on.* Condition 7; the controller's rules of RB-wave step 3 in the
guide and that step's Retry or reconcile; OUTSIDE in `gate.rs`; RB-wave's
rule on a lost reply, by which a gate in a new process holds no ended
identity, so that no copy of a `HostMove` follows its `HostMoved`.
*Without it.* A host is moved on a stale report or under a refused move,
or a move that has ended stays standing and holds the gate at `Held` with
`store`.
*Case.* Part 9: a host's restart starts behind an `Accepted` decision and
a current listing with no refusal, and starts behind neither a queued
`HostMove` with no decision nor a listed refusal; a `HostMoved` goes out
under a halted gate. Part 8 comes first: on the loop's view no first
`HostMove` can be accepted today, and one that passes the gate's other
checks reads `inventory`
(`a_host_move_is_refused_on_the_loop_s_view_which_reads_the_directory_s_shards_alone`
in `crates/kestrike/src/failover/zone_loop_tests/deploy.rs`).

**1.10 `Handoff` and `Removed`.**
*Rule.* The controller queues a `Handoff` only from an order by RB-handoff
step 2 and a `Removed` only from an order by RB-wave step 8, each under
its step's branches as they stand; a hold of 4.6 withholds a `Handoff` and
no `Removed`. Of its own it keeps the `Handoff`'s id in the entry, queues
no second `Handoff` of a shard while an earlier entry of that shard stands
with no account, enters the admitted action's target as the gate chose it,
and sends a `Removed` under the directory revision that its author read,
with the gate's kept owners and members read ahead of a second send.
*Limits.* The gate takes a handoff's target from the record at the tick
that admits it, and a handoff that has to reach one named standby stays
blocked as RB-handoff step 2 marks it. A copy reads the first admission
only on a gate that holds the receipt: a retained row can answer with its
retry's action, and a successor's gate can hold no receipt.
*Rests on.* RECEIPTS and REMOVED in `gate.rs`; RB-handoff's steps on the
target, the directory lock and a submission with no account; the
Precondition, the Target proof and the Retry or reconcile of RB-wave
step 8.
*Without it.* A second submission asks for a second transfer of one shard,
and a `Removed` that goes out twice on no reading can end a baseline that
a later tick needed.
*Case.* Part 4: a first `Handoff` order is queued and its admitted target
entered; a second for the same shard, with the first unaccounted, queues
nothing. A `Removed` ordered at one revision is queued under that revision
where the loop's directory already reads a later one.

**1.11 The assumption that RB-wave states of the controller.**
*Rule.* The controller is serial per zone (1.1, 1.12) and honors held and
halted states: while its last reading shows the gate `Held` or `Halted` it
originates no `HostMove` and queues only what a step orders for that
state, and the `HostMoved` of 1.9 still goes out. It pins the color map by
the tree's rule on a read that a step binds to a `directory_version`: the
colors and the shard list that a send's checks read are the ones the wave
runs under, across an edit of `version` and `zone_hold` alone that the
record holds by its two install lines, and across no other edit (4.3).
*Rests on.* RB-wave's code section: "The controller (O-12, assumed):
serial per zone, pins the color map, and honors held and halted states";
the entry of 2026-12-26 in Decisions that opens "A read that a rollout
step binds to a `directory_version` stays in force across an edit of the
directory in which the `version` and `zone_hold` alone differ", whose
invariant is that "the shard list and the hosts' colors that the read
judged are the ones the wave runs under".
*Without it.* A wave runs under colors that no check read, since a
directory's succession allows a host another color; and by the runbook's
own word a controller that issues in parallel within a zone stops the
wave's rehearsal.
*Case.* Part 6: the entry of a `Start` holds the `directory_version` of
its checks. Part 10: an edit that gives a host another color ends the
read, and the controller queues no further `Start` or `Rollback` of the
release on it; an edit of `version` and `zone_hold` alone, held by its two
install lines, keeps the read. Part 9: under `Held` or `Halted` no
`HostMove` originates, and a `HostMoved` goes out.

**1.12 What keeps a second sender out. For the judges.**
*Rule.* A zone has one host for its controller at a time. The controller
holds that host's exclusive lock on its state directory for its life, so a
successor on the host starts only behind the end of the earlier process,
and a controller on another host starts only on a person's order whose
entry holds the proof that the earlier host's process has ended.
*Why the read of 1.5 does not do it.* A holder reads its own start and
enters an actuation. A second controller writes a later start at the next
version, opens, rebuilds and sends. The first, paused ahead of one
request's send, then sends it. The store's exact-version write covers the
record and no send, and a tenure refuses a lower sequence only once it has
seen a higher one, and behind its answers `Repeat` and `Consumed`
(ONE-OPERATION in `crates/kestrike/src/failover/planned/request.rs`).
*Rests on.* Condition 1, by which the controller "shows what keeps a
second one out"; ONE-WRITER in `crates/kestrike-reconciler/src/state.rs`,
by which a `State` holds "its exclusive `flock` for its life, so one
process at a time uses a state directory"; the runbooks' parameters, which
name one `{reconciler_host}` for a zone.
*Options.* (a) Exclusion ahead of succession, as the rule states: the
lock on one host, and across hosts a person's proof that the earlier
process has ended. Its cost: no succession across hosts without a person,
so a lost host leaves the zone under the cost of 1.1 until that proof.
(b) A fence at each recipient: a host refuses a request whose start lies
below the zone's reserved start. The tree holds the sequence's high-water
mark of one tenure and no more; a whole fence has every host learn the
reserved start ahead of acting on a request, which changes the request's
rule on every host and in every build, outside the controller. (c) The
limit of 1.5 kept, with its harm bounded. A displaced holder sends at most
the requests of the one actuation it has entered. Each is of an action
whose row stood in the record that the successor read, since an admission
that the displaced holder makes behind the successor's write never commits
(2.4) and so is never sent; the successor's gate counts each such action
in its flight, so its caps hold. The bound does not prevent a request that
reaches its owner while the successor's gate stands halted, nor the plan's
steps of that one actuation. Taken: (a). (b) is no part of a controller,
and (c) leaves a send that no standing gate of the zone found deliverable.
*Without it.* Two gates of one zone each admit under their own caps, and
the host of a shard's owner and the host of its standby are in flight
together.
*Case.* Under (a), part 1: a second controller of the zone on the lab
host makes no call while the first holds the lock. The proof across hosts
is a person's, and no case shows it. Until the judges have ruled this
clause, clause 5 credits condition 1 to no part.

## Clause 2. What the controller writes, and where

**2.1 The record and the action log.**
*Rule.* The controller writes two things: the record, which holds an entry
for each call it makes on the loop (an open, a rebuild, a command, an
actuation), each result and each outcome it read, each order (1.3) and
each hold (4.2); and the action log, which holds each action that the gate
admitted and has not released, under the admission time the gate returned
it with.
*Rests on.* RB-wave's row Required access: the controller's record "of the
loop's calls, which step 3 reads for each open, rebuild, command,
`ZoneLoop::actuate` and outcome, with the entries written ahead of a call
and the results behind it"; LOGGED-FIRST.
*Without it.* Steps 3, 5 and 7 of RB-wave have nothing to read of a gate
that is gone, and a successor counts no request in transit.
*Case.* Part 3: behind an end of the process at any point of a generated
history, the record holds each call that a trace of the loop's calls shows,
with its result where the call returned. The trace is the harness's own
and not the ended process's.

**2.2 The place: one record of the store for each zone. For the judges.**
*Rule.* The record, the log, the reserved start of 1.5 and the greatest
start that the zone has reserved stand in one record of the store for each
zone, the zone's deploy record, under a key of its own: the controller
creates it where it is absent and writes it by exact-version writes from
then on, each write naming its writer's start and an attempt. A write that
the store refuses for its condition, or answers unknown or throttled, is
settled by a read that shows that attempt committed or another value in
its place, and until it is settled the controller sends nothing.
*A store that cannot be written.* The controller sends nothing and calls
no `ZoneLoop::actuate` (2.3). The plan's steps and the deploy phase share
that call, so for that time the loop carries out no step of its plan: no
reservation, no designation and no step of a replacement. A standby that
is already named still takes over by itself (1.1). The record shows it by
what it lacks: no actuation stands behind its last committed entry.
*The value's bound.* A store class accepts a value of 400 KiB at most
(`ITEM_LIMIT`). The gate bounds a log's rows (`RebuildError::Length`) and
no bytes, and a release's descriptor can hold a format set for each host.
So the controller budgets ahead of an admission and not at the write: it
reserves no start for a zone whose stored owners do not fit, and it queues
a `Start` or a `Rollback` only where the value fits at that wave's worst
case, with every member's restart kept and the release's descriptor
entered. Whether a zone at the directory's bounds fits one record is not
shown here; part 2 states the bound that it shows.
*Rests on.* The entry of 2026-12-28 named in 1.5, which puts the admitted
action and the zone's start time in the store and leaves open "which record
holds an action"; condition 10; the store-class contract
(`crates/kestrike/src/storage/store/contract.rs`): a class gives
"linearizable reads and conditional writes on one record", every write is
"a create or an exact-version compare-and-swap of a whole value", and a
write answered unknown or throttled may have committed
(UNKNOWN-MAY-COMMIT, THROTTLED-MAY-COMMIT).
*What the tree leaves open.* The entry fixes the store for the action and
for the start time. No rule names a place for the record of the loop's
calls.
*Options.* (a) One record of the store a zone for the start, the log and
the record. (b) The start and the log in the store, the record of calls in
a file of the controller's host: the record is lost with the host, and the
tick's entry is two writes in two places. (c) One record of the store an
action: the tick's rows and the ends that the same reading shows cannot be
one write, since the store commits one record a write. (d) The rows in
records of their own that never change, named by one head record whose
exact-version write is the one commit: no bound of one record on the log,
at the price of more reads at a start and a rule for a record that no head
names. Taken: (a), within the bound above; (d) is the way on for a zone
that the bound of part 2 does not hold, by a decision of its own.
*Without it.* A successor on another host reads no record, and two writers
interleave their entries.
*Case.* Part 1: of two controllers that propose a start at one version of
the record, one write commits and the other's holder sends nothing. A
write answered unknown that committed is found by its attempt, and one
that did not commit is not taken for committed. With a store that refuses
every write, no `ZoneLoop::actuate` is called.

**2.3 An entry ahead of each call, and the result behind it.**
*Rule.* The controller commits the entry of each `open_deploy`, each
`rebuild_deploy`, each command and each `ZoneLoop::actuate` ahead of the
call, and enters behind the call what it returned and, for a command, the
decision it read (3.1). One write between two actuations can hold the
result of the one and the entry of the next.
*Replaces.* The rule that the guide holds under step 3 of RB-wave, by
which the record "writes ahead each `Resume` and each `Rollback` and no
`Start`".
*Rests on.* RB-wave's row Required access, as 2.1 quotes it; the
controller's rules of RB-wave step 3 in the guide on a `Resume`, a
`Rollback` and a rebuild written ahead of the call; RB-wave step 2, which
marks as O-12's the proof that the record holds every send.
*Without it.* A command that reached the gate with no entry lets a halt
that it cleared read as the lost gate's cause. An actuation with no entry
can have decided a command, ended a row or sent an earlier admission with
nothing in the record to show it.
*Case.* Parts 3 and 4: over generated histories with the process ended at
every point, between a write and its call and between a call and the write
of its result, the record holds an entry for each call that a trace of the
loop's calls and of the sink's sends shows.

**2.4 The tick's reading in one write, ahead of the next actuation.**
*Rule.* Behind each `ZoneLoop::actuate` that ran a deploy phase, and ahead
of the loop's next survey, the controller reads `ZoneLoop::deployed` and
`ZoneLoop::unreleased` together. Ahead of the next `ZoneLoop::actuate` it
commits in one write, with that actuation's entry (2.3): each row of the
read whole, by its id and under the admission time the gate gave it; for
each logged row that the read holds no more, what the record can show of
its end; and the outcome's entry (2.6).
*A row's end.* A row leaves the read released on its evidence, abandoned,
ended by an install of another release, ended by its owner's own move past
the admitted tenure, or with its host or its shard. The controller marks
which, by the outcome and by the read of a row's end that part 2 brings
(4.1). Where it cannot show which, it marks the end unknown and keeps the
row.
*When a row leaves the log.* A handoff leaves at its release. A wave's
restart stays, a verified one included, until the release's last color
reads `Done`; it leaves earlier at the admission of a later action of its
shard, at the install of another release unless it is unreleased or inside
the spacing, and with its host or its shard. An abandoned action stays,
marked abandoned, until an outcome lists it among the abandoned no more. A
row whose end is unknown stays until 3.4 settles it.
*What it costs.* One write of the zone's record for each actuation, and no
actuation while that write cannot commit (2.2).
*Rests on.* Conditions 2, 9, 10 and 12; LOGGED-FIRST; the entry of
2026-12-25 in Decisions that opens "The zone loop gives its caller the open
gate's unreleased actions"; the log's rules of RB-wave step 3 in the
guide; `Gate::logged`, which gives a row as the gate holds it now, under
its logged time.
*Without it.* A successor whose log is short of an action whose copy left
restarts the shard a second time. A log that keeps two unreleased rows of
one shard under different predecessors is refused `Predecessor`. A row
stored as it was admitted misses what a later tick set on it, and a
restart rebuilt from it can pass a halt that its load owed.
*Case.* Part 2, in the fleet harness, with two cuts: the controller ends
ahead of an admission's send, and behind a delivery whose write is held
back. In each the successor's wave finishes behind its clearance, and no
shard completes two restarts of the release. A controller that writes
behind the send fails the first cut, and one that never actuates fails
both. The loop's half stands:
`a_request_leaves_only_on_a_tick_after_the_one_whose_outcome_returned_its_admission`
in `crates/kestrike/src/failover/zone_loop_tests/deploy.rs`.

**2.5 The gate's record has no stored form. For the judges.**
*Rule.* Nothing of `Handover` is stored: a controller in a new process
holds its log, its standing moves and its entries, and gives its rebuild
no record (3.5). Within one process the controller keeps the last reading
that `ZoneLoop::handover` gave, taken with the same tick's rows as one
reading, and gives it whole, with the log of that reading, to each rebuild
behind a reopen of its own phase until one succeeds (3.9).
*Rests on.* Condition 3, which allows a controller either to write a
stored form "with a reader that refuses every value no gate returns" or to
open the new phase with `Predecessor::Unread` and give it the log;
conditions 4, 10, 12 and 13, each of which binds a controller where it
hands a record on.
*Options.* (a) A stored form of the gate's whole state, written by the
first parts: the private state of a module that changes with each rule of
the gate becomes a format with a reader to hold to it. (b) None, ever,
which rules out what condition 3 allows. (c) None under this contract,
with its cost stated, and a stored form left to a later decision that
names its reader. (d) A stored form written at an end in order alone: it
spares the write at every tick, needs the reader of (a) and a proof that
the value is the gate's last state, and serves no crash. Taken: (c).
*What (c) costs.* Each end of the controller's process, an end in order
included, leaves a gate with the presumed halt and with none of the lost
gate's wave, verified rows, timings and last answer. The way on is the
persons' reads and the two-person `Resume` of RB-wave steps 5 and 6, and
then what RB-wave step 2 orders for a gate that holds no wave (3.7). A
shard of a color whose finished restart the log lacks can be restarted
again, which is why 2.4 keeps a wave's restarts. Part 3's case of 3.5
shows that each successor holds the presumed halt.
*Without it.* A record and a log of two ticks restore a state that the lost
gate was not in.
*Case.* Part 3: a controller in a new process gives its rebuild an empty
record, also where the ended process read a record at its last tick: no
stored value holds that reading. Part 11: the pair at a reopen (3.9). The
gate's half stands in
`crates/kestrike/src/failover/rollout_tests/handover.rs`.

**2.6 What the record holds of the gate's readings.**
*Rule.* With each tick's write the record holds, bound to that tick and
its phase: the outcome, with its state, its reason, each decision by its
command's entry and the abandoned actions whose end no tick has read; each
shard's recorded owner and tenure where it changed; the standing moves and
each host's highest minted identity; the descriptor and the authorization
of each command that the record shows installed, and each color read
`Done`; and the store client's alarm as the loop's status carried it. Of
all this the gate takes back the log and the standing moves, at a rebuild,
and nothing else.
*What it is evidence of.* The stored reading is the last committed one.
The lost gate can have ticked behind it, so the record says which tick it
holds and stands for no later state. An `Accepted` alone shows no install:
the record shows one by the decision together with the release that the
status then names.
*Rests on.* Condition 5, whose two reads compare each shard's owner and
tenure with what the lost gate held and read the lost process's last
report of its store client's alarm; the Evidence of RB-wave step 3, which
keeps the lost gate's last state; condition 6, which reads the
controller's record of the installed release's descriptor.
*Without it.* The two reads of RB-wave step 5 cannot be made behind an end
of the process, and that step then allows no `Resume` and no `Rollback`
that would install: a presumed halt has no way on.
*Case.* Part 5: behind an end of the process at any tick, the stored
owners, tenures and alarm are those of the last committed reading and
carry its tick. A shard whose owner changed since with no transfer of the
log shows in the print, and so does a stored alarm where no owner changed.

**2.7 The stored form follows the rules for formats.**
*Rule.* The zone's deploy record carries its version, and its reader
refuses a version outside its reads and a value that no writer of that
version writes, two rows of one id that differ among them. While tests and
lab builds alone write it, it is no format of the fleet and takes no
family of the gate's format table; the change that ships the first service
that writes it gives it one.
*A choice of this contract.* The tree asks a reader that refuses what no
writer returns of a stored form of the gate's record (condition 3). It
asks nothing of a record of the controller's own; this contract asks the
same reader of it.
*Rests on.* FLEET-READ in
`crates/kestrike/src/failover/rollout/formats.rs`, by which a family is a
format that one build of the fleet reads from another, and a lab build is
no build of the fleet; BREAKS-WRITTEN in
`crates/kestrike/src/failover/rollout_tests/landed.rs`, which records a
step once a family of the table has one that `compatible` refuses; the
second term, under which no default build holds a line of the controller
(7.4).
*Without it.* A successor of another build reads a record it cannot judge
and opens over a log it decoded wrongly; or a default build declares a
format that it neither reads nor writes.
*Case.* Part 1: a valid value reads back as it was written, and the reader
refuses a version outside its reads, a value cut short or lengthened, and
two rows of one id that differ.

## Clause 3. A lost answer, and the controller's own restart

**3.1 A decision is read behind the phase that decides it.**
*Rule.* The controller reads a command's decision from
`ZoneLoop::deployed` behind the first actuation that ran a deploy phase
with the command in the queue, by the command's place among the commands
that its record shows queued for that phase, and enters it with that tick.
An outcome that holds no decision, and the earlier outcome that still
stands behind an actuation the loop discarded, decide nothing: the
commands still wait.
*Rests on.* `TickOutcome::decisions` in `gate.rs`, "the command decisions
in order"; the text of `ZoneLoop::deployed`, by which the outcome behind a
survey whose zone view failed holds no decision "while the queued commands
still wait"; `Discard` in `crates/kestrike/src/failover/zone_loop/actuate.rs`,
which a refused actuation returns ahead of any effect.
*Without it.* The `Accepted` of one command is entered as another's, or
the decision of an earlier tick is entered a second time for a command
that still waits.
*Case.* Part 4: three commands queued over two ticks, with a tick that
holds no decision and an actuation that the loop discarded between them,
and each entry takes its own decision once.

**3.2 A send whose answer does not come.**
*Rule.* A command whose entry holds no decision counts as waiting in the
loop's queue, as a precaution; one that `ZoneLoop::command` refused, with
the refusal entered, was never queued. The controller sends a command
again only as the identical command, its order and its `until_us`
included, behind the checks and the target proof of its step read again,
and it mints no new order for an answer that it lost.
*What a copy reads.* The first answer, only where the original is the
gate's highest decided command. A copy whose original never arrived is
decided for the first time. A copy that reads `overtaken` says nothing of
the original: the controller then reads the gate back (4.1) and escalates.
*Rests on.* RB-wave's rule on a command whose reply is lost; the end of
RB-wave step 2, by which a command with no decision read "counts as
waiting in the loop's queue"; ORDERED in `gate.rs`.
*Without it.* A `Start` sent again under a new order installs over a newer
install, and a `Resume` under a new order clears a halt that latched since.
*Case.* Part 4: an identical copy installs nothing and clears no halt
where the original was decided, and is decided once where the original
never arrived. A controller that sends no copy fails, and so does one that
mints a new order for it. The gate's half stands:
`a_late_copy_of_a_start_a_rollback_or_a_resume_installs_nothing_and_clears_no_halt`
in `crates/kestrike/src/failover/rollout_tests/order.rs`.

**3.3 The controller stops between the write and the send.**
*Rule.* The successor reads an entry with no result. That cut sent
nothing, but the record does not tell it from the cut of 3.4, so the
successor takes the entry by 3.4 and rules nothing out by the missing
result.
*Rests on.* 2.3; the entry of 2026-12-18 in Decisions that opens "The
rollout controller replays a rebuild log at most once": a command whose
decision the record does not hold can have been decided.
*Without it.* The successor reads the lost gate's last entered halt as its
cause where a `Resume` behind that entry had cleared it.
*Case.* Part 4: the process ends behind each entry and ahead of its call.
The successor takes the entry by 3.4, and the harness's trace shows that
no call was made.

**3.4 The controller stops between the send and the answer.**
*Rule.* The successor takes each command entered with no decision as one
that the lost gate can have decided, by its kind:

- A `Resume`, or a `Rollback`: it can have cleared a halt, so the lost
  gate's cause reads unknown (3.7).
- A `Start` or a `Rollback`: it can have installed, so each logged restart
  of another release id of which the record shows no copy is possibly
  ended.
- An `Abandon`: its action is possibly ended.
- The first `HostMove` of a move: the host's restart did not begin (1.9).
  The successor still gives the move to its rebuild as standing, and ends
  it by `HostMoved` once it has shown that the restart never began. A copy
  of a `HostMove` whose move was accepted before leaves that move standing.
- A `HostMoved`: it went out behind the move's end (1.9), so the successor
  gives that move to no rebuild.
- A `Handoff`: the successor sends that id again by itself in no case. A
  new order by RB-handoff reads the tenure and the target again.
- A `Removed`: it goes out again by 1.10 alone, behind its reads.

*A row that can have ended.* The successor gives its rebuild every logged
row, the possibly ended ones and those whose end is unknown (2.4)
included, as the complete input that RB-wave step 3 asks of a replay. It
sends again, as the same command, the `Abandon` of each row that the
record holds abandoned and whose end no outcome showed, so that the row
keeps its place in the flight and the end of its request is still read.
While a possibly ended row stands unsettled, by the action's evidence or
by an `Abandon` under its step's proofs that the gate accepts, the
controller queues neither a `Resume` nor a `Rollback` that would install.
An `Abandon` that the gate refuses settles nothing.
*Rests on.* The same entry of 2026-12-18; the rebuild rule of RB-wave
step 3 and its passage on the actions that a rebuild restores; the
Expected invariant of RB-wave step 7, by which a successor without the
abandon restores the logged row unverified and sends the action again;
step 4 of RB-emergency-stop; `Gate::start`, by which an install of another
release id ends each restart of which the gate attempted no copy.
*Without it.* A successor delivers a request that the lost gate had ended,
or drops an abandoned action's place in the flight while its request can
still run.
*Case.* Part 4: for each kind of command, the process ends behind the
decision and ahead of its write, and the harness's trace holds the
decision that the record lacks. Part 7: a row that the lost gate held
abandoned is abandoned again on the successor's gate ahead of any
`Resume`, and a refused `Abandon` leaves the `Resume` barred.

**3.5 A successor takes the zone.**
*Rule.* A controller that starts where the zone's deploy record stands
reserves a start strictly above the greatest that the record holds (1.5),
opens its phase with `Predecessor::Unread`, and rebuilds the gate from the
stored log, the standing moves and no record, ahead of any command and any
move; it passes `Predecessor::Read` only where its own create of the
record shows that the zone never reserved a start. Where it cannot read
the record or cannot reserve such a start, and where the guard of RB-wave
step 3 on a volume of a shard that the directory omits holds an open back,
it opens no phase and escalates.
*Narrower than the call.* `Predecessor::Read` also fits a successor that
holds a reading taken behind the earlier loop's last actuation. Under 2.5
no such reading crosses a process, so this contract passes `Read` at a
zone's first open alone (7.5).
*Rests on.* Conditions 3, 4, 8 and 16; SEQUENCE and PREDECESSOR in
`zone_loop/deploy.rs`; the entry of 2026-12-25 in Decisions that opens "A
controller tells the open of a deploy phase whether it read the gate before
it"; the passages of RB-wave step 3 on the order at the controller's start.
*Without it.* A request of a phase opened at or below an earlier number is
refused by a tenure that saw a higher sequence, and a late copy of an old
command is decided as a new one. A `Read` open over a gate that stood
takes no halt of it.
*Case.* Part 3: over generated histories each successor reserves above
every earlier start and passes `Read` at the zone's first open alone.
Part 3, in the fleet harness: a controller ends over a gate that holds an
unreleased transfer, which a gate with no wave can deliver. Behind the
successor's `Unread` open no copy of that action leaves ahead of a
person's `Resume`, and one leaves behind it; behind a `Read` open, which
the case forces, a copy leaves at once. The case counts copies of actions
and no cancel. This is the fault that condition 16 says no case runs
whole.

**3.6 Orders rise over the controller's restarts.**
*Rule.* The controller mints each order as the start of the phase it sends
to and a counter from 1 that rises with each command it mints under that
start, entered with the command (2.3). A command that the gate refused
goes out again only on a new order of its step, under a new counter; a
copy keeps its counter (3.2); and a successor sends no command of an
earlier phase.
*Rests on.* Condition 8; ORDERED in `gate.rs`; `CommandRefusal::Ahead`.
*Without it.* A command minted at or below the gate's highest decided
order reads `overtaken`, and a lost answer sent again under a new counter
can apply its command twice.
*Case.* Part 4: the orders that the controller mints rise strictly over
ends of the process, and a copy keeps its order. A controller that gives a
copy a new counter fails.

**3.7 A halt that a successor takes.**
*Rule.* The gate of a successor holds the presumed halt `halted`, and each
open that named `Unread` owes the two reads of RB-wave step 5, as that
step states them, ahead of a `Resume` and ahead of a `Rollback` that would
install (1.7). The controller prints what the stored record holds for
those reads, each with the tick it was read at: the lost gate's last
entered state and reason, each `Resume` and `Rollback` entered with no
decision, each shard's stored owner and tenure beside the record's now,
the log's transfers, and the lost process's last entered alarm of its
store client.
*Behind the clearance.* What goes out then is what RB-wave step 2 and
RB-rollback step 2 order for a gate that holds no wave, by their branches:
the `Start` of a restored restart's release, a `Rollback` where that
release is a rollback's, or neither. The controller sends none of them by
itself.
*Rests on.* Conditions 3 and 5; steps 5 and 6 of RB-wave and the
Precondition of RB-rollback step 2; `Gate::presume`.
*Without it.* A successor admits and delivers under a halt that its
predecessor latched and that its own gate does not hold.
*Case.* Part 5: behind an end of the process over a gate halted
`takeover`, the print names the shard whose owner changed; behind an end
with the store client's alarm entered and no owner changed, it names the
alarm; and with either read missing from the order's entry the `Resume`
is barred. The gate's half stands:
`a_presumed_halt_refuses_each_admission_until_a_resume_or_a_rollback_that_installs`
in `crates/kestrike/src/failover/rollout_tests/presumed.rs`.

**3.8 The replay of a log.**
*Rule.* The controller rebuilds and replays under the rebuild rule and the
replay rule of RB-wave step 3 and RB-rollback step 3 as they stand, their
branches on a refusal `Length` or `Unfit` and on an escalation's answer
included. Of its own it enters each rebuild ahead of its call with its
phase and the log it gives, counts the attempts by phase and log, takes a
missing result as it takes a refusal, and sends a gate whose last rebuild
succeeded no rebuild but the one behind a reopen.
*Rests on.* The entry of 2026-12-18 named in 3.3; condition 13.
*Without it.* A later rebuild of a gate that stands seeded restores a row
that had left it, and a rebuild sent again at each unknown result has no
end.
*Case.* Part 3: a log that the gate refuses goes once more at most, a
rebuild whose result the record lacks ends that allowance as a refusal
does, and no command follows either.

**3.9 A reopen.**
*Rule.* The controller reopens its phase only on an order by RB-wave
step 3 or RB-rollback step 3, under that step's rules as they stand: the
reading that counts, the precondition on the loop's queue, a start
strictly above the phase's, and the rebuild behind it. To that rebuild it
gives the record and the log of one reading (2.5), and its log there
leaves out no unreleased row whose end the step's persons have not
approved. Until the part that brings the reopen has landed the controller
reopens no phase, and a step that asks for a reopen escalates.
*What the gate does with the pair.* Over a gate with no halt the new gate
takes the record once, at its first rebuild that succeeds, so behind a
refused rebuild the same pair goes again. Over a latched halt the gate
keeps its state, takes no record, and ends each unreleased row that the
log leaves out as an `Abandon` ends it. Where `ZoneLoop::handover` gives
no reading, the controller keeps the last one it was given.
*Rests on.* The rules of RB-wave step 3 and RB-rollback step 3 on a
reopen; conditions 10, 12 and 13; `OpenRefusal::Stale` and
`OpenRefusal::Queued`; `Gate::succeeding`.
*Without it.* A record and a log of two ticks meet at the rebuild, or the
log leaves out a row that nobody approved to end, and the gate refuses the
rebuild `Conflict` or ends an action as an `Abandon` would.
*Case.* Part 11: over generated histories the record and the log at a
reopen's rebuild are of one reading and the log names only rows that the
record holds; behind a refused rebuild the same pair goes again; and over
a latched halt a log that leaves out an unreleased row with no approval
entered is not sent.

## Clause 4. What the controller reads back, and what it may hold

**4.1 The readback of the gate's state.**
*Rule.* The loop gives its caller, as reads with no effect, what the
runbooks read of the open gate: each command's decision with its detail
and the admitted and abandoned actions (`ZoneLoop::deployed`), the
unreleased actions with their targets (`ZoneLoop::unreleased`), and beside
them the gate's host moves, its recorded owners, the members of its wave
and each row's progress. The controller takes each read behind the gate's
latest tick and ahead of the loop's next actuation, enters what a step
asked for, prints it by one word in a stated form, and sends no command
and no rebuild to learn a state.
*Rests on.* RB-wave's row Required access, which marks the read of each
command's decision, of the gate's unreleased actions with their targets,
of its host moves (`Gate::host_moves`) and of its kept owners
(`Gate::kept`); the read of the held wave (`Gate::members`) that RB-wave
step 2 marks; the entry of 2026-12-25 named in 2.4, which gave the loop's
caller the unreleased actions; the controller's rule of step 3: "It sends
no command and no rebuild as a probe".
*What the tree holds today.* `ZoneLoop` gives its caller `deployed`,
`unreleased`, `rebuilt` and `handover`, whose value no caller can read.
The host moves, the recorded owners, the members and a row's progress are
reads of `Gate` that the loop gives to the crate's tests alone. Part 5
adds them to the loop. The whole handover that the row also marks has no
printed form under 2.5; the owners, the members, the moves and the rows
stand in its place.
*Without it.* A lost answer cannot be read, and the target proof of an
`Abandon`, the action's id in the gate's list, has no source.
*Case.* Part 5: over generated histories each read equals the gate's own,
and a history with the reads taken gives the outcomes of the same history
without them.

**4.2 The hold. For the judges.**
*Rule.* Ahead of the last read of the facts that a sending step checks,
the controller enters a hold that names the step, the facts and the end
that the step states for it; it sends only while that entry stands, and it
enters the hold's end at that stated end and not before. The entry is the
controller's whole part: what keeps another program from a run against the
store, an attach of a device of the zone or a write of a named format
while the hold stands belongs to the deployment, and this contract defines
none of it.
*Rests on.* RB-wave step 2: "A controller's hold, taken before the last
read of the two lists ahead of a send and standing until the end this
action states for it", which the step marks; condition 7, which counts the
hold among the preconditions of a move that the controller alone holds.
*Options.* (a) The controller enters the hold, and its enforcement stays
the deployment's and stays marked. (b) The tree gains an enforcement: a
mark that every build of the fleet reads ahead of a run, an attach and a
write, which is a rule among all builds and a family of its own. (c) No
hold in the contract, and each send that waits on one stays blocked with
nothing entered. No rule of the tree asks for (b), and (c) leaves the
order of the hold and the read unshown. Taken: (a).
*Without it.* The read of the two lists "excludes no later writer": a
build that the checks ruled out starts between the read and the send.
*Case.* Part 10, against a double of the deployment: an order whose hold is
not entered ahead of its last read queues nothing, and no end of a hold is
entered ahead of the step's end. That a deployment keeps a build out of a
fleet is shown by no lab build.

**4.3 Evidence that a checked fact stayed true.**
*Rule.* For a fact that a step binds to a reading, a `directory_version`
with its shard list, the two lists of builds or a host's report, the
controller takes the reading again at the step's stated end and enters
both. Where the two differ by more than the tree's rule for that reading
allows, it enters the difference, sends nothing further of that step and
escalates as the step's Deviation states.
*Rests on.* Condition 7, which asks for "the evidence that the
`directory_version` and the shard list of that read stay in force until
the move has ended"; the entry of 2026-12-26 in Decisions that opens "A
read that a rollout step binds to a `directory_version` stays in force
across an edit of the directory in which the `version` and `zone_hold`
alone differ".
*Without it.* A step's evidence holds one reading, and a host is moved
under a directory that changed behind it.
*Case.* Part 10: an edit that changes the shard list between the two
readings ends the step with the difference entered, and an edit of
`version` and `zone_hold` alone does not.

**4.4 The stop and the resume of dispatch.**
*Rule.* A stop is one entry of the zone's record, for every color, from
which the controller originates nothing, mints no authorization and queues
no `Start`, `Rollback`, `Handoff`, `HostMove`, `Resume` or `Abandon`,
while the loop's surveys and actuations run on. Three things still go out:
the `HostMoved` of a move that has ended, a `Removed` ordered by RB-wave
step 8, and the abandons that RB-emergency-stop step 2 orders through the
stop's own word; the resume is one entry on a person's order, behind the
accounts of RB-emergency-stop step 4.
*Beside it.* The controller prints whether a stop stands and each command
entered with no decision at the stop, and a successor starts under a stop
that the record holds.
*Rests on.* RB-emergency-stop step 1, its Action, its Expected invariant
and its Rollback or roll-forward; the entry of 2026-12-25 named in 2.4, by
which a loop that runs no actuation carries out no step of its plan.
*Without it.* "A stop that leaves one of those commands able to go out is
no stop"; and a stop that ended the loop's actuation would give a shard
that lost its owner no host.
*Case.* Part 7: over generated histories with a stop entered at any point,
no command of the six kinds reaches the queue behind the entry, a command
queued ahead of it is listed with no decision, and the plan's steps go on.

**4.5 The contract adds no command to the gate.**
*Rule.* The controller uses the eight commands as the gate has them: it
suspends no installed wave at the gate, cancels no request, stops no
owner's instance and closes no traffic. Each of those acts waits for a
change of the gate or of the deployment, which is a decision of its own.
*Rests on.* RB-wave's code section: "The gate's commands hold no halt and
no suspension (`Command`)"; steps 3 and 4 of RB-emergency-stop, which mark
the close of traffic and the stop of an owner's instance.
*Without it.* A part grows the gate's commands under a contract that rules
the controller alone.
*Case.* Part 4's case of 1.2: nothing but the eight commands reaches the
queue. Clause 6 names the marks that wait for those acts.

**4.6 A hold on handoffs onto a host.**
*Rule.* A hold on a host is one entry of the record, from which the
controller queues no `Handoff` for a shard whose record names that host
standby, until the entry of its end on a person's order. The hold is
shared and names no drain; the controller prints the holds that stand,
and a successor starts under them.
*Rests on.* RB-handoff step 5, the first check of its Precondition, which
marks the controller's hold "that keeps such handoffs unsent for the whole
draining state, and its readback".
*Without it.* The gate accepts a `draining` target, so a `Handoff` sent
behind the drain's checks makes the drained host an owner.
*Case.* Part 7: with a hold entered, an order of a `Handoff` whose shard's
record names the held host standby queues nothing.
*Limit.* The gate takes a handoff's target from the record at the tick
that admits it, so a standby named between the controller's check and
that tick passes the hold. The controller reads the admitted action's
target, enters it and escalates.

## Clause 5. The parts, in the order they are built

Each part is one unit under the four terms. A later part builds on the
earlier ones. Parts 1 to 11 are code of the cache crate with its cases,
which run in the crate's test builds; part 12 alone is a program. A case
"in the fleet harness" stands under
`crates/kestrike/src/net/takeover_history_tests/fleet/` and drives the
controller's own code in the place of the harness's model of a controller
(CONTROLLER in `waves.rs`).

1. **The home and the zone's deploy record.** The controller's module
   (7.4); the record's key in the store's contract, its version, its
   writer and its refusing reader; the write of a phase's start and the
   read ahead of each send. Carries 1.1, 1.5, 2.2 and 2.7. Shows condition
   1, by the fleet case of 1.5. Unshown behind it: the requests of the one
   actuation that 1.5's limit names, and a store other than the harness's
   double.
2. **The action log ahead of the send.** The read behind each actuation
   and the one write ahead of the next, the rules by which a row leaves,
   and the record's bound. Carries 2.1 and 2.4. Shows condition 2, by the
   fleet case of 2.4; condition 9, by a fleet case in which a wave's
   restart, a handoff of the same shard and an end of the controller leave
   a successor that latches no `takeover` for that shard; condition 12, by
   the case that every rebuild from the stored log is taken. Unshown: a
   write that a store service answers unknown.
3. **Opens, rebuilds and the successor.** The entries of an open and a
   rebuild, the successor's open with no record, and the one replay.
   Carries 2.3, 2.5, 3.5 and 3.8. Shows conditions 3 and 4, by the cases
   of 2.5 and 3.5, and condition 16, by the fleet case of 3.5. Unshown: a
   stored form of the gate's record, and a reopen (part 11).
4. **Commands.** The order entry, what stands ahead of a send, the entry
   ahead of each command, the decision's read, the copy, the two stops of
   3.3 and 3.4, the orders, the authorization's end and the repair batch.
   Carries 1.2, 1.3, 1.4, 1.10, 2.3, 3.1 to 3.4, 3.6 and 4.5, and of 1.6
   and 1.7 the end, the return and the batch. Shows conditions 8, 11 and
   14, by the cases of 3.6, 1.6 and 1.7. Unshown: who a person is, beyond
   the user of the lab host.
5. **The readback, and the halt a successor takes.** The loop's reads, the
   record's readings, and the print of what RB-wave step 5 reads. Carries
   2.6, 3.7 and 4.1, and of 1.7 the two reads. Shows condition 5, by the
   cases of 2.6 and 3.7. Unshown: a production surface that prints a read,
   and the grade and the latch of a row, which the gate publishes to
   nobody.
6. **The checks ahead of a `Start` and a `Rollback`.** The checks of
   condition 6, over a release as clause 8 cites it, and the color map of
   1.11. Carries 1.6. Shows condition 6, by one case for each accepted
   fault. Unshown: every read that step 11 of RB-activation marks, the
   read that binds a running process to its file among them.
7. **The stop, the resume and the abandons.** Carries 1.8, 4.4 and 4.6,
   and of 3.4 the abandon. Shows none of the sixteen conditions: it holds
   the rules of RB-emergency-stop step 1, of RB-wave step 7 and of the
   hold of RB-handoff step 5. Unshown: the two forms of an `Abandon` that
   1.8 withholds, the end of an abandoned action's request, and a handoff
   whose target the record named behind the hold's check.
8. **The verified inventory in the loop's view.** The survey builds the
   inventory of the zone's shard records that a first `HostMove` is
   accepted on. Carries the premise of 1.9. Shows, of condition 7, that a
   first `HostMove` through the loop is decided on its preconditions and
   no longer reads `inventory` in every case. Unshown: the inventory's
   read against a store service at a zone's size.
9. **A host's move.** The identity, the order of the first `HostMove`, the
   start of the host's restart and the `HostMoved`. Carries 1.9 and, of
   1.11, the held and halted states. Shows, of the seven preconditions
   that condition 7 leaves to the controller, four:
   the fresh report of the moved host, the two lists of builds read again,
   the record of the format comparison and the check of the deployment.
   Unshown: a restart of a host outside the lab, and the format comparison
   record and the deployment evidence of RB-activation step 11, which the
   cases read as doubles.
10. **The hold, and the evidence of checked facts.** Carries 4.2 and 4.3.
    Shows two more of the seven, the hold and the evidence that the
    `directory_version` and the shard list stay in force, by the cases of
    4.2 and 4.3. The seventh, that no other writer gives the host a shard
    before its restart ends, holds for the controller's own loop by the
    standing move (SERVED); for every other writer it is the deployment's,
    and no lab build shows it.
11. **The reopen.** The order of a reopen, the reading that counts, the
    queue's precondition and the rebuild behind it with the record of one
    reading. Carries 3.9 and the second half of 2.5. Shows conditions 10,
    12 and 13 for a record that is handed on, by the case of 3.9. Unshown:
    a record that crosses a process, which 2.5 gives no form.
12. **The lab program.** One program of a lab build that holds one zone's
    loop and the controller on the lab host, with its words for an order,
    the stop, the abandons and the reads. It makes its `StandbyGate` by
    the lab constructor and runs on the host that built it (BUILT-HERE in
    `crates/kestrike/src/host/built_here.rs`). Carries the surface of 1.3
    and the second term. Shows no further condition: it is where parts 1
    to 11 are tried together. Unshown: everything that a shipped service
    shows behind step 13 of RB-activation.

Each condition of the guide, with its part:

| Condition | Part | The case |
| --- | --- | --- |
| 1. One gate acts for each zone | 1 | Fleet harness: two controllers of one zone on two releases |
| 2. An admitted action is stored ahead of its send | 2 | Fleet harness: the controller ends between an admission and its send |
| 3. The gate's record has no stored form | 3 | A successor passes no record, opens `Unread`, and its gate delivers no restored restart ahead of the first color's `Start` |
| 4. A record is as fresh as the controller's last read of it | 3 | `Read` is passed at the zone's first open alone |
| 5. A successor takes a halt, and a `Resume` reads no cause | 5 | The two reads come from the stored record, and no `Resume` is queued without them |
| 6. The checks ahead of a `Start` and a `Rollback` | 6 | One case for each of the eight accepted faults |
| 7. The preconditions of a host's move that the gate does not hold | 8, 9, 10 | The inventory; four preconditions by the move's cases; the hold and the evidence by the cases of 4.2 and 4.3; the seventh for the controller's own loop alone |
| 8. Orders rise over the controller's own restarts | 4 | Orders rise strictly over ends of the process; no `Start` of the left release |
| 9. A successor takes the record, and a log that goes alone holds one tenure a shard | 2 | Fleet harness: a restart, a handoff of its shard, an end of the controller |
| 10. The record and the tick's admissions go in one write | 2, 11 | The tick's rows and marks are one write; at a reopen the record and the log are of one reading |
| 11. An authorization's end is minted on the clock of the gate that decides it | 4 | No end is minted from a status of another run |
| 12. The log beside a record names only rows that the record holds | 2, 11 | Every rebuild from the stored log is taken; at a reopen the log names only rows that the record holds |
| 13. A gate takes a record once | 3, 11 | A successor in a new process passes no record; at a reopen the record is given once |
| 14. A `Resume` and the `Start` of a repair release are queued together, or neither | 4 | With the queue one place short, neither is queued |
| 15. A released restart does not prove a warm load of the admitted set | none | See below |
| 16. Behind an open that named its predecessor read, the log goes alone only over a record with no halt | 3 | Fleet harness: a successor behind a halted gate sends nothing ahead of a person's `Resume` |

Condition 15 has no part. The gate's release of a restart does not tell a
warm load of the admitted set from a warm load of a checkpoint that the
tenure saved itself, and the host's own record of its recovery, which
would, is not carried across a process end on this tree. No part of a
controller can show it. The rule this contract takes from the condition is
that the controller counts no released restart as warm.

## Clause 6. What a lab build can and cannot take off the runbooks' marks

**6.1 No lab build takes a mark off.**
*Rule.* A mark `TBD - BLOCKS EXECUTION` is a stop for a person who runs a
procedure on a fleet, and it leaves a sentence only once a shipped service
runs behind step 13 of RB-activation and gives that person the command or
the read. A ruled contract changes the words of a sentence that calls the
contract open or the owner's, and a lab build shows the form of a command
or a read beside the mark; neither takes the mark off.
*Rests on.* The README of the runbooks: a "command no production binary
provides reads `TBD - BLOCKS EXECUTION`", and a lab build is no shipped
binary; the fourth term.
*Without it.* A person runs a step of a production runbook on the word of
a program that has run on a lab host alone.
*Case.* None of a part. The cases that hold the runbooks' words
(`cargo test -p kestrike-tools --test tools -- readiness_words`) hold each
marked sentence as it stands.

**6.2 The marked places, by what each waits for.** The places are those of
RB-wave, RB-rollback and RB-emergency-stop that wait for the controller. A
marked place of another runbook that waits for the same thing, as the
handoff command's access and the controller's hold of RB-handoff step 5,
falls under the row of the command path.

| What the place waits for | Where | A ruled contract | A lab build |
| --- | --- | --- | --- |
| A contract: the sentence calls it open, or the owner's | RB-wave's code section on a host that owns no shard; the Action of RB-emergency-stop step 1; the README's Parameters | Changes the sentence, which then cites this file (7.3). The mark stays. | Changes nothing. |
| The command path, its authentication and a send | RB-wave's Required access; "The send" of RB-wave steps 2 and 6; the Action of steps 7 and 8; the repair batch of step 6; `{controller_stop}` and `{controller_abandon}` in RB-emergency-stop steps 1 and 2 | No change. | Parts 4, 7 and 12 show the entry, the order of write and send and the words. The mark stays until a shipped service. A person's authentication is shown by no lab build (1.3). |
| A read of the gate: a decision, the unreleased actions, the host moves, the kept owners, the members | RB-wave's Required access and Verification; its steps 2, 3, 4, 5, 7 and 8; RB-emergency-stop steps 1, 2 and 4 | The sentence that asks for the gate's "whole handover" changes: 2.5 gives it no printed form, and 4.1 names what stands in its place. Each mark stays. | Part 5 shows each read's form. The mark stays until a shipped service prints the read. |
| The controller's record of the loop's calls and of its sends | RB-wave's Required access; the passages of step 3 that read the record; the end of step 2 and of RB-rollback step 2 | The sentence that the record writes no `Start` ahead of its call changes with 2.3 (7.5). Each mark stays. | Parts 3, 4 and 11 show the record. The mark stays until a shipped service. |
| The hold, and the evidence that a checked fact stays true | The Action of RB-wave step 2; RB-wave step 3 and RB-rollback step 3 on a host's move | No change. | Part 10 shows the entry and its order. The enforcement on other programs: never by a lab build. |
| The acceptance of a host's move through the loop | RB-wave step 3; RB-rollback step 3 | No change. | Parts 8 and 9 show it on the lab's loop. The mark stays until a shipped service. |
| The evidence that a loop's configuration names the controller | RB-wave step 3 | No change. | Never by a lab build: the mark waits for the field of the service's configuration and for the status member that the change of the first shipped controller brings. |
| An act of the gate that no command gives: a suspension of an installed wave with its readback, an `Abandon` refused once the proved operation is replaced, the grade and the latch of a row | RB-wave's Outcome, Required access and Verification; the Action of step 7; the code at step 6 | No change. | Never by a lab build: no part changes the gate's commands (4.5). |
| An act of the deployment: the stop of an owner's instance or process, the close of writable traffic, a listing of volumes by shard | RB-emergency-stop steps 3 and 4; RB-wave steps 8 and 9 | No change. | Never by a lab build. |
| A read of a build or of a release: the format comparison record, the release's listed sets, the running build | RB-wave's Required access and steps 1, 2 and 4 | No change: these wait for step 11 of RB-activation (clause 8). | Never by a lab build of the controller. |

## Clause 7. What the contract changes in the tree when it lands

This file changes no other file. The list below is for a later change,
which 7.2, 7.3 and 7.5 bind to the README's rule for a change of a
runbook: a changed step, or a changed part of the guide under a step,
raises its runbook's revision, and a sentence moves with the rows of the
word tables that hold it.

**7.1 The entry of 2026-12-28 is narrowed for a lab build.** The entry
under "Failover rollout" that opens "The first shipped service that opens
a deploy phase brings three parts in the same change, and none of them is
built ahead of that service" keeps its demand on that service: the first
shipped service that opens a deploy phase ships with the three parts and
shows them behind step 13 of RB-activation, whether its change builds
them or takes them as the parts of clause 5 left them. Its clause that
none of the three is built ahead of that service is narrowed. Behind this
contract the three parts are built ahead of that service, in the lab
alone, as parts 1 and 2 of clause 5 with their cases of the fleet
harness. The entry's reason is kept: a form
chosen with no contract is a guess that the controller's builder carries
or replaces. The entry names what that guess would fix, and this contract
fixes each: which record holds an action (2.2), which writer puts it there
on which tick (2.4), and how a send reads the zone's open phase (1.5). The
reason stands for every build that has no ruled contract to build to, and
for a form that a part would choose beyond these clauses.

**7.2 The guide.** Four sentences of
`docs/agents/deploy-controller.md` change beside those of 7.5. "The
controller's contract is open work" becomes a sentence that names this
file, with the marks left as they are. The document is no longer "for
whoever writes that contract": it is for whoever builds a part. The
sentence that each rule of a step is "a statement of the runbook that the
controller's contract has to take up or replace" names 7.5 as the list of
what this contract replaces. Condition 6's last sentence, by which the
file form of a release "is the contract's to define", names the unit of
clause 8 in the contract's place.

**7.3 The sentences that say the owner gives the contract.** The tree
holds four, and each takes this file in the owner's place: in Decisions,
the entry of 2026-12-25 that opens "A controller tells the open of a
deploy phase whether it read the gate before it" ("a proposal for the
controller's contract, which the owner gives (O-12)"), whose proposal 3.5
takes up in the narrower form that passes `Read` at a zone's first open
alone; RB-wave's code section ("O-12 leaves the controller's contract to
the owner"); the Action of RB-emergency-stop step 1 ("until the owner
fixes the controller's contract (O-12)"); and the README's Parameters
("fixes the controller's contract"). An entry of Decisions keeps its
bytes: a later decision states the change.

**7.4 Where the controller's code lives. For the judges.**
*Rule.* The controller's code is a module of the cache crate, which part 1
creates at `crates/kestrike/src/failover/controller/`, beside the gate and
the loop it drives. The lab program of part 12 stands outside
`crates/kestrike-reconciler`, and part 12 enters its sources in the
crate's list of lab sources (`LAB_SOURCES` in
`crates/kestrike/src/gates_closed_tests.rs`). No source of the reconciler
service names `open_deploy`, `rebuild_deploy`, `command` or `actuate`, so
`the_service_opens_no_deploy_phase_and_calls_no_actuation`
(`crates/kestrike-reconciler/src/status_tests.rs`) stays green, and the
service keeps `Controller::Absent`
(`crates/kestrike-reconciler/src/config.rs`).
*Which configuration compiles it.* The module is declared once, under
`cfg(any(test, kestrike_lab))`, as `crates/kestrike/src/bind/mod.rs`
declares the supervisor's shell, and each other line of a part stands
under that predicate or under the lab cfg: the record's key in the store's
contract, the loop's reads of part 5 and the survey's inventory of part 8
among them. No default build compiles a line of the controller, so none
holds a controller ahead of step 13 of RB-activation, and no part has to
compile in a default build.
*Rests on.* The fleet harness stands in the cache crate's tests and has to
drive the controller's own code; STANDBY-GATE, by which a case makes its
`StandbyGate` by the test constructor and a program by the lab
constructor alone; the reconciler's case.
*Options.* (a) A module of the cache crate, under the test configuration
and the lab cfg alone. (b) The same module, with the record's key, the
loop's reads and the survey's inventory compiled in every build: fewer
lines under a cfg, but a default build would hold the controller's record
and the loop's inventory ahead of the two-person step. (c) A crate of its
own, whose cases could make no `StandbyGate` outside a lab build and which
the fleet harness could not depend on. (d) The tools crate, which holds
the repository's tools and no part of the fleet. Taken: (a).
*Without it.* The case of the reconciler fails, or the histories of
conditions 1 and 2 are shown on a model of the controller and not on its
code.
*Case.* The reconciler's case, as it stands; part 1 runs it.

**7.5 The sentences that this contract replaces, and the cases it rules
out.** Each row names a place, the sentence by the words that open it or
that it holds, and the clause. A replaced sentence takes the clause's
rule. A sentence whose case is ruled out stays for a controller of another
shape, and the later change says beside it that this contract rules the
case out.

| Place | The sentence | Clause | What happens |
| --- | --- | --- | --- |
| The guide, step 3 of RB-wave, Action | "The record writes ahead each `Resume` and each `Rollback` and no `Start`" | 2.3 | Replaced: every command is written ahead of its call |
| RB-wave step 2, Action; RB-rollback step 2, Action | "the record writes no `Start` ahead of its call", in the sentence on a record of the controller's sends that cannot rule a command out | 2.3 | Replaced |
| The guide, step 3 of RB-wave, Action | "That record and that log are one reading, which the controller writes in one write"; "The entry is one write with the `ZoneLoop::handover` reading taken at the same place" | 2.4, 2.5 | Replaced: the log's rows and marks are one write, and the gate's record is kept and never written |
| The guide, condition 4; RB-wave step 3, Action, "So the controller tells the open what it holds of the gate before it"; the entry of 2026-12-25 named in 7.3 | `Read` where a record and a reading of `ZoneLoop::deployed` were both taken behind the earlier loop's last actuation | 3.5 | Replaced: `Read` at a zone's first open alone, since no record crosses a process |
| RB-wave step 3, Evidence | "For a successor opened `Read`" | 3.5 | Ruled out but for a zone's first open, which has no earlier gate |
| The guide, condition 5; RB-wave step 5, Action, last paragraph, with its Timeout and Evidence | Each shard's owner read against the lost gate's last `ZoneLoop::handover` reading | 2.6 | Replaced: behind an end of the process the stored owners stand in that reading's place |
| RB-wave, Required access | "its kept owners and its whole handover" | 4.1 | Replaced: the owners, the members, the moves and the rows |
| RB-wave step 3, Action; RB-rollback step 3, Action | "A controller that restarts and finds the loop's phase still open"; "The controller makes that choice from its own record"; "The controller reads whether the phase is open from its own record" | 1.1 | Ruled out: the controller's end is the loop's end, and the phase it finds is the one it opened |
| The guide, step 3 of RB-wave, Action; RB-wave step 3, Action; RB-rollback step 3, Action | "A read taken behind a later `ZoneLoop::actuate` can lack an action of the displaced phase"; "Where a survey displaced the outcome"; "Where the deploy phase of the next `ZoneLoop::actuate` displaced it"; "Behind such an outcome the controller reads the gate's unreleased actions"; "Behind an outcome that a survey or the deploy phase" | 2.4 | Ruled out: the controller reads each outcome ahead of the loop's next survey, so none is displaced unread |
| RB-emergency-stop step 1, Action | An `Abandon` that the controller "sends by itself" | 1.2 | Ruled out: each `Abandon` stands on an order entry, which that step's read of the controller's log then reads |
| The guide, step 1 of RB-emergency-stop, Action | "The controller is outside this repository" | 7.4 | Changes with part 1, not with this file |

**7.6 What does not change.** No mark leaves a runbook (clause 6).
RB-activation keeps every word. The reconciler's configuration takes no
field for a controller until a shipped service brings it.

## Clause 8. What the contract leaves to others, and cites

**8.1 A change of the report schema.** How a build that writes another
report schema than a zone's readers accept rolls out, readers first, is a
rule of its own decision file. This contract cites that rule by its file's
name once the file stands, and until then by step 10 of RB-activation,
which asks for it. The checks of 1.6 read reports under that rule and
restate none of it.

**8.2 What a release is.** A release is what step 11 of RB-activation
records: a descriptor whose entry lists the format set that its artifact
declares, with its format comparison record and its deployment evidence.
The stored form of a release, with the reader that refuses a faulty one,
is held by another unit. Part 6 reads a release through that reader and
defines no form.

**8.3 The decision to ship.** Step 13 of RB-activation decides whether a
service that opens a deploy phase ships, and its two persons sign. This
contract gives that step no input but the cases of its parts.

**8.4 What a shipped service brings.** The surface by which a person's
order reaches the controller, and how it knows the person (1.3); the
field of the service's configuration that names the controller, and the
status member that tells a closed phase from a loop that no controller
serves; the enforcement of a hold (4.2); and each change of the gate's
commands (4.5). Each is a decision of its own.

**8.5 The wave's values.** The caps and the times of a wave, the longest
life of an authorization among them, are parameters of the operator file
(`{wave_hosts}` to `{wave_authorization_us}` in RB-wave). The controller
opens its phase under the values it is given and chooses none.
