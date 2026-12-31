# 2026-12-31. Put seven choices on the deploy controller to a sitting, ahead of its rules

This file asks a sitting of three judges to decide seven matters on the
deploy controller, the open work that the rollout runbooks name O-12. It
stands by itself. It decides nothing: for each matter it gives the
question, each option with its ground in the tree, its cost and what two
reads of a draft found against it, what follows for the rules, a proposal
marked as one, and what no lab build can show.

**What is asked.** For each of the seven matters, one option, or the
matter sent back with what is missing.

**What is not asked.** No approval of a rule of the draft contract, no
activation, no signature under a step of a runbook, and no mark
`TBD - BLOCKS EXECUTION` taken off a runbook.

**The draft.** The file
`2026-12-31-2020-deploy-controller-contract.md` of this directory is a
draft that two reads found not ready. Its rules are written behind these
choices, clause by clause.

**Four terms bind every option**, in the draft's words:

1. **Each part is a unit.** A part lands as one change of its own, read
   whole a second time by a reader who did not write it, with the checks
   that `AGENTS.md` and `docs/agents/` name for its files green.
2. **The lab alone.** The controller is built and tried in the lab alone.
   It activates nothing and touches no host in service. No part gives
   `StandbyGate` a constructor outside the crate's tests and the lab cfg,
   and no part wires a shipped binary to `ZoneLoop::open_deploy`,
   `ZoneLoop::rebuild_deploy`, `ZoneLoop::command` or `ZoneLoop::actuate`.
3. **The two-person step stays.** Step 13 of RB-activation stays as it is.
   Its persons decide and sign, and no program does either.
4. **The result stays not met.** The result that the runbooks' marks stand
   for stays not met until a shipped service runs behind that step. No
   part and no lab build takes a mark off a runbook.

**How a claim is marked.** Each finding of a read is a claim with the
lines it names: `held`, the line was opened for this file and the claim
stands on it; `not as read`, it was opened and says otherwise; `not
opened`, it was not opened, so the claim is the read's alone. Lines are
those of the tree at commit `ee668ea730581ffad1986498405fe467c025e94c`.

**Short names.** G is `docs/agents/deploy-controller.md`, and "condition 3"
is the third entry of its section "What a controller has to show". D is
`docs/DECISIONS.md`. W, R, E, H and A are RB-wave, RB-rollback,
RB-emergency-stop, RB-handoff and RB-activation under
`docs/runbooks/failover/`, and README is that directory's. Under
`crates/kestrike/src/`: gate is `failover/rollout/gate.rs`, loop is
`failover/zone_loop/deploy.rs`, store is `storage/store/contract.rs`. svc
is `crates/kestrike-reconciler/src/`. A lab build is a build under the lab
cfg `kestrike_lab`, which no shipped binary is.

## A. One process, or several

**The question.** A deploy controller sends the gate its commands through
`ZoneLoop::command`, opens and rebuilds the loop's deploy phase and keeps a
record and a log (G:3). Does the controller hold the zone's loop in its
own process, or does it stand apart from the program that holds it? The
tree forces the question: `ZoneLoop::command` is a call on the loop's
value, one command a call (loop:501-523), `open_deploy` and `actuate`
take the `StandbyGate` (loop:375-382), the gate's caps hold for one gate a
zone (gate:149-152), and the reconciler service, which runs the zone's
loop today, builds it under `Controller::Absent`
(svc `config.rs`:596-600).

**(a) One process.** The controller holds the loop and alone makes its
four calls; its end is the loop's end and the gate's.
*Ground.* The calls and the gate above; W:476 assumes a controller that
is "serial per zone".
*Cost.* Each end of the process, an end in order included, loses the
queue of commands and the gate's record, which has no stored form (G:36),
and stops the loop's actuation until a successor has opened and rebuilt:
no new role, no step of a replacement and no flip for that time, with a
wave or with none. A standby that is already named still takes over by
its own write (`failover/arbiter.rs`:1-5). The controller's process then
publishes the status that the procedures read. A first shipped service
owes the field of its configuration (D:1605) and the unit whose run the
procedures read. A person owes nothing new.
*Found against it.* The service's loop reads no host report today and
holds no gate reading, so beside it two statuses stand and only one holds
the gate (svc `sources.rs`:33-38: held). What stops is new roles and
flips, not a named standby's takeover, a write whose result was unknown
or another reconciler (D:1605: held). Neither value of the configuration
keeps a foreign program from actuating (loop:90-100: held).

**(b) A controller apart, with a wire to the loop's service.**
*Ground.* None for the wire: the tree names no path, no authentication
and no form for it (W:12 marks the command path and its authentication).
*Cost.* The loop, its status and its gate outlive a restart of the
controller. The wire owes an authentication and a rule for a lost answer
of its own (W:469-474 gives that rule for a call, not for a wire). Every
rule of W step 3 on a controller that finds its phase open then binds. A
first shipped service owes the wire's review as a format between builds.
*Found against it.* It owes authentication and lost-answer handling
(W:12, W:469-474: held).

**(c) A controller task inside the one service that owns the loop.**
*Ground.* The reconciler's case fails a service source that names the
four calls and tells its writer what the change must bring
(svc `status_tests.rs`:1509-1551), so the tree expects that shape for a
shipped service.
*Cost.* No wire. The task can restart beside a live gate, so the rules of
W step 3 on such a controller and on an outcome that a survey displaced
bind, and the log needs one owner that outlives the task (G:28).
*Found against it.* It needs a continuing owner of the log (G:28: held;
W:1388-1395: opened at 1390 alone).

**What follows.** Under (a) the rules on a controller that restarts
beside an open phase, and on a displaced outcome, are ruled out. Under
(b) or (c) they are taken up, each with its case.
**Proposal.** (a), with its cost stated as above.
**No lab build can show** that no other program actuates a loop of the
zone in a fleet, or which unit's status a fleet's procedures read.

## F. What keeps a second sender out

**The question.** The gate's caps and its rule that keeps an owner's host
apart from its standby's hold inside one gate, and no loop refuses a
second loop of its zone in another process (G:20). The controller has to
show what keeps a second one out. The standing entry of 2026-12-28 asks
for a record of the zone's open phase that each phase reads ahead of each
send (D:1937). Is that read enough, and if not, what is?

**Why a read alone is not enough.** A holder reads its own start and
enters an actuation. A second controller writes a later start at the next
version of the record, opens, rebuilds and sends. The first, paused ahead
of one request's send, then sends it. The store's exact-version write
covers the record and no send (store:4-8, 67-72: held). A tenure refuses
a lower sequence only once it has seen a higher one
(`failover/planned/request.rs`:367-371, 401-412: held). The fleet harness
refuses a wave under two reconcilers ahead of any draw, so no case of the
tree runs the shape (`net/takeover_history_tests/fleet/wave_tests.rs`
:1156-1164: held).

**(a) Exclusion ahead of succession: one host and one lock.** A zone has
one host for its controller, and the controller holds an exclusive lock
there for its life. A start on another host is blocked until a reviewed
procedure exists that proves the earlier process ended.
*Ground.* The reconciler's state directory: a `State` holds "its
exclusive `flock` for its life, so one process at a time uses a state
directory" (svc `state.rs`:2-3); the parameters name one
`{reconciler_host}` for a zone (README:1660).
*Cost.* A lost host leaves the zone with no actuation (matter A's cost)
until a controller starts elsewhere, and no runbook gives a person the
order to start one there today, so that wait has no bound. The lock
excludes on one host alone. A first shipped service owes the procedure
for a start on another host, with its proof and its review.
*Found against it.* The lock is on a directory and not on a zone: a
second state directory on the same host meets no barrier (svc
`state.rs`:2-3: held). `{reconciler_host}` names a place and no person
who decides (README:1660, 1673: held). The procedures that govern a
reconciler's start on a lost host ask for a stop, a lasting hold and two
persons, and none governs a controller's (`docs/agents/reconciler.md`
and RB-control-plane, as the read cites them: not opened). A process
that cannot be reached is not shown ended, so the wait can last without
end (not opened). A proof that the earlier process ended excludes
neither a restart of it by its service manager nor two successors that
cite the same end (reasoned from the lock's reach: held).

**(b) A fence at each recipient.** A host refuses a request whose start
lies below the zone's reserved start.
*Ground.* The sequence's high-water mark of one tenure
(`failover/planned/request.rs`:25-28).
*Cost.* Every host has to learn the reserved start ahead of acting on a
request: a change of the request's rule in every build, outside the
controller, and a host that cannot learn it refuses work. A first shipped
service owes that change and its rollout.
*Found against it.* A refusal prevents acceptance and not the send, and
it covers no accepted work, none of the plan's own calls and no restart
of a host outside the gate (G:24 and loop:5-7: held;
`failover/zone_loop/actuate.rs`:21-33: not opened).

**(c) The read kept, with its harm bounded.** A displaced holder sends at
most the requests of the one actuation it has entered, each of an action
whose row stood in the record that the successor read.
*Ground.* The entry of 2026-12-28 asks for the read and no more (D:1937);
an admission is returned on one tick and sent on a later one (loop:23-26).
*Cost.* Exclusion is given up: a request can reach its owner while the
successor's gate stands halted.
*Found against it.* That a row was logged fences no restart outside the
gate, no call of the plan and no cancel (loop:602-641: not opened). The
successor's gate counts the logged rows, verified restarts of the wave
among them, which the log keeps until the last color reads `Done`
(G:38, G:152: held); that is the gate's accounting and no proof of a cap
on the fleet (gate:2475-2489, 5571-5573: opened at 2465-2488 alone).

**What follows.** Under (a) the read of the record stays as a stop on
observed displacement beside the lock, and condition 1 stays unshown
across hosts. Under (b) a rule of the hosts is written outside this
contract. Under (c) condition 1 is not met and the text says so.
**Proposal.** (a), only in this form: one host and one lock, the zone
bound to one state directory so that a second directory is no second
lock, and a start on another host blocked, with no person's order added
by the contract, until a reviewed procedure exists.
**No lab build can show** exclusion across hosts, or the end of a process
that cannot be reached.

## B. The place of the record

**The question.** The controller writes a record of the loop's calls and
a log of admitted actions (W:12; loop:23-26). The standing entry puts the
admitted action and the zone's start in the store and leaves open "which
record holds an action" (D:1937). Where do the record and the log stand,
and what is one write?

**(a) One record of the store for each zone.** The start, the log and the
record are one value, created once and then written by exact-version
writes.
*Ground.* A store class gives conditional writes "on one record", each a
create or an exact-version write of a whole value (store:4-8, 67-72), so
one record is the only form in which a tick's entry is one commit.
*Cost.* The whole value is written at each tick. While it cannot be
written the controller calls no actuation, and the plan's steps and the
deploy phase share that call (loop:1-3), so the loop gives no new role
for that time. A store class accepts a value of 400 KiB at most, less
beside other attributes (store:87-89); the gate bounds rows and not bytes
(gate:1630-1639), and a queued release can hold a format set for each
host (loop:511-517). A first shipped service owes the bound shown at its
zone's size and the principal that may write the key.
*Found against it.* A read taken ahead of a pending write settles
nothing: a write answered unknown or throttled may commit behind it, so
each write needs an attempt of its own, and the version and the value
read back (store:10-15, 187-195: held;
`storage/store/client/again_tests.rs`:119-145: not opened). Ticks that
admit nothing, handoffs and retries grow the value with no `Start`, so
the budget has to hold the whole next step, and fit at the directory's
bounds is not shown (store:87-89, gate:1630-1639: held). The write fences
no send (matter F).

**(b) The start and the log in the store, the record of calls in a host
file.** *Cost.* The record is lost with the host, and a tick's entry is
two writes in two places. *Found against it.* The same (reasoned: held).

**(c) One record of the store for each action.** *Cost.* The store
commits one record a write, and `write_all` gives each element one
attempt of its own (store:214-224), so a tick's rows are no one commit.
*Found against it.* The same (store:214-224: held).

**(d) Rows in records of their own, named by one head record** whose
exact-version write is the one commit. *Cost.* Staging writes ahead of
the head, more reads at a start, a bounded index and the reclaiming of
rows that no head names; no bound of one record on the log. *Found
against it.* Those costs (reasoned: held).

**What follows.** (a) and (d) give a tick's write one rule in two
layouts; (b) and (c) change what a successor can know of a lost process.
**Proposal.** (a) for a zone whose worst case is shown to fit one record,
with each write settled by its attempt, version and value; (d) where it
does not fit.
**No lab build can show** a store service's unknown and throttled
answers under load, or fit at a fleet's size.

## C. A stored form of the gate's record

**The question.** `Gate::handover` returns the gate's whole decision
state in one private field with no stored form (G:36; gate:1919), so a
controller in a new process holds its log alone unless it writes that
form. Condition 10 asks that the record and the tick's admissions go in
one write (G:93). Does the contract write a stored form, and when?

**(a) A stored form now, written with each tick's admissions.**
*Ground.* G:36 allows it "with a reader that refuses every value no gate
returns"; G:93 and D:1779 ask for the one write; the standing entry
prefers it to a `Start` behind each loss (D:1937).
*Cost.* The private state of the gate becomes a format, held in step
with every change of the gate, and its bytes share the bound of matter B.
A record one tick old still restores an action that a command has ended
since (G:44), so the cut between a decision and the write stays. A
first shipped service meets the entry's first part by it.
*Found against it.* A codec costs its validation and its upkeep (G:36:
held).

**(b) None, ever.** *Cost.* As (c), with no way back. *Found against it.*
It differs from (c) for later work alone (reasoned: held).

**(c) None under this contract: every start is a rebuild from the log.**
*Ground.* G:36 allows a new phase opened `Predecessor::Unread` with the
log.
*Cost.* Each end of the process, an end in order included, loses the
wave, the progress times, the last answer, the recorded owners, the
verified and abandoned rows and the counts of ended owners. The gate
starts under the presumed halt, and each open that named `Unread` owes
the two reads of W step 5 ahead of a two-person `Resume`; where a read
cannot be made no `Resume` goes out and the wait has no bound (W:1899,
W:1902).
A first shipped service owes the first color's `Start` behind each loss
(D:1937).
*Found against it.* A rebuild restores each logged row unverified, so a
row that a command had ended comes back live (gate:2465-2488: held). W
lets the log go alone only where it names "none that a command ended",
and orders otherwise no further rebuild and an escalation (W:1390:
held). A stop between a command's decision and the tick's write leaves
such a row, so that cut ends with the phase in its rebuild wait, where
the loop gives no new role, until a person settles it. An abandoned row
that leaves the log loses its place in the flight while its request can
still run, and its absence from a later gate's list proves no end
(gate:2630-2646, E:352-358: held). An install can forget verified rows
that were sent (gate:4783-4802: not opened). A reopen over a gate that
never rebuilt keeps the halt and the order and none of the readings
(gate:2014-2030: held).

**(d) A stored form at an end in order alone.** *Cost.* The reader of (a)
and a proof that the value is the gate's last state; it serves no crash.
*Found against it.* The same (reasoned: held).

**What follows.** Under (a) conditions 4, 10, 12, 13 and 16 bind every
start. Under (c) every start names its predecessor unread, the log's
rules carry the weight, and a rule is owed on a row that a command can
have ended.
**Proposal.** (c), only in this form: a rebuild goes out only on a log
that the record shows to hold no row that a command ended or can have
ended, and otherwise the controller sends none and escalates, as W:1390
orders; an abandoned row stays in the record as evidence, apart from the
rebuild's input, until its request's end is read. Where a start that
waits for a person at every end is too dear for a shipped service, the
option is (a).
**No lab build can show** how often a fleet's controller ends, or what a
person's clearance costs there.

## D. The hold

**The question.** W step 2 marks "A controller's hold, taken before the
last read of the two lists ahead of a send and standing until the end
this action states for it", on runs, attaches and writes of builds that
the step's checks rule out (W:1178-1199). Condition 7 counts that hold
among what the controller alone holds for a host's move (G:71). The tree
names no means by which a controller stops another program. What is the
controller's part?

**(a) The controller enters the hold with its scope and the step's
proofs, and the deployment enforces it.**
*Ground.* W:1178-1199; G:71.
*Cost.* A send of a shipped service stays blocked wherever the step's
proof cannot be had. A first shipped service owes the enforcement and
its proof. A person owes nothing new.
*Found against it.* An entry made in time is not the hold. The step asks
that each named write admitted ahead of the hold had ended ahead of the
read (W:1197-1199: held), counts a hold as properly ended in stated
branches, and does not rule out all earlier work (W:1210-1234, W:1313,
W:1928, R:1165-1175, R:1337: not opened).

**(b) An enforcement in the tree, which every build reads ahead of a
run, an attach and a write.** *Ground.* None. *Cost.* A rule among all
builds, with a change of every build and its rollout. *Found against it.*
It changes the fleet's builds (reasoned: held).

**(c) A receipt of the deployment that the hold stands, read by the
controller.** *Ground.* None: a second read found no such receipt in the
procedures or the gate (not opened beyond the lines above). *Cost.* The
deployment has to give a receipt that is scoped and current.

**(d) No hold in the contract.** *Cost.* Each send that waits on a hold
stays blocked, the lab's own among them. *Found against it.* The same
(reasoned: held).

**What follows.** Under (a) a clause states the entry's scope, proofs
and ends as the step gives them. Under (c) a reader of the receipt is a
part. Under (d) the parts send nothing that a hold guards.
**Proposal.** (a).
**No lab build can show** the enforcement, or that a build which the
checks ruled out stays out of a fleet.

## The narrowing of the standing entry of 2026-12-28

**The question.** The entry reads: "The first shipped service that opens
a deploy phase brings three parts in the same change, and none of them is
built ahead of that service: the admitted action in the store ahead of
its send, one record for each zone with the start time of its open deploy
phase, and the two histories as cases of the fleet harness" (D:1937). Its
reason: while the controller's contract is open, "a form chosen today is
a guess that the controller's builder then carries or replaces". A lab
build behind a ruled contract builds those forms ahead. May it?

**(a) Narrow the clause on building ahead, and keep every demand on the
first shipped service.** That service still ships with the stored start,
the read ahead of each send, the admitted action stored ahead of its
send, both histories as cases that fail without them, and the gate's
record stored with the action or the first color's `Start` behind each
loss.
*Ground.* The entry's own reason, which a ruled contract answers.
*Cost.* A form built in the lab can need rework when a service ships,
and the choices of matters F, B and C fix what the entry held open.
*Found against the draft's words.* They let a choice on a second sender
stand in for the entry's second part, which is a lost requirement and no
change of timing (D:1937, G:24, G:32: held). The entry withholds three
things and not every part of a build (D:1937: held).

**(b) No narrowing.** The entry stands whole: the contract is a text, and
no part is built until a service ships. *Cost.* The forms are first
chosen in the change that ships, and no case of the fleet harness shows
either history before it.

**(c) Narrow, and let the choice of matter F replace the entry's second
part.** *Cost.* A requirement of a standing decision is dropped, which is
a vote of its own. *Found against it.* As under (a) (held).

**What follows.** Under (a) the three things are built in the lab, each
as a part. Under (b) the parts are a plan that nobody builds.
**Proposal.** (a), for the three things the entry withholds and no
further, with nothing put in a requirement's place.
**No lab build can show** that a shipped service brings the three parts.

## E. The home of the code, and which configuration compiles it

**The question.** The code has to stand where the fleet harness can
drive it, where the reconciler's case stays green (svc
`status_tests.rs`:1509-1551), and where no default build holds it ahead
of step 13. `StandbyGate` has a constructor for tests and one for the
lab cfg (`failover/reconcile.rs`:969-985).

**(a) A module of the cache crate, under the test configuration and the
lab cfg alone, each added line under that predicate.**
*Ground.* The constructors above; the gate and the loop stand under a
64-bit Linux guard that the module shares (`failover/mod.rs`:69-70,
92-93); the fleet harness stands in that crate's tests.
*Cost.* Lines under a cfg inside files that every build compiles, each
to be listed among the crate's lab sources. A test build's loop and
survey hold items that a default build's lack. An inventory in the
loop's view reopens the measured cost of the gate's scans for a host cap
in the thousands (D:1932).
*Found against it.* The list of lab sources admits library files of the
crate and the sources of the owner's program alone
(`gates_closed_tests.rs`:388-391: held; 392-428, 2102-2121: not opened).
A lab program made as a new word of the owner's lab build would make
false RB-activation's sentence that the build "answers fourteen words"
and its list of who calls the lab constructors (A:40-41 and
`crates/kestrike-aws/src/bin/kestrike-owner/main.rs`:17-28: held). The
reconciler's case reads its own crate alone and would pass a module that
every build compiles (svc `status_tests.rs`:1509-1535: held). The
inventory's cost is open by its own entry (D:1932: held).

**(b) The same module, with the record's key, the loop's reads and the
survey's inventory compiled in every build.** *Cost.* A default build
holds the controller's record and the loop's inventory ahead of step 13.
*Found against it.* It widens what is compiled and activates nothing
(reasoned: held).

**(c) A crate of its own.** *Cost.* `open_deploy` takes a `StandbyGate`
(loop:375-382), a crate outside has no test constructor, and the fleet
harness cannot depend on it. *Found against it.* It loses that
constructor and not every test (loop:375-382: held).
**(d) The tools crate.** *Cost.* It holds no harness of the fleet.

**What follows.** Under (a) each part lists its lines under the cfg, and
part of the first unit is a case that a default build compiles none.
**Proposal.** (a), with the lab program left out of the parts until an
entry for it keeps RB-activation's sentence true and that runbook
unchanged.
**No lab build can show** what the build of a shipped service compiles.
