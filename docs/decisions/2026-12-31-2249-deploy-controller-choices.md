# 2026-12-31. Put seven choices on the deploy controller to a sitting, ahead of its rules

This file asks a sitting of three judges to decide seven matters on the deploy
controller, the open work that the rollout runbooks name O-12. It stands by
itself. It decides nothing: for each matter it gives the question, each option
with its ground in the tree, its cost and what the reads found against it, what
follows for the rules, a proposal marked as one, and what no lab build can
show.

**What is asked.** For each matter, one option, or the matter sent back with
what is missing. The rulings have to fit together, so they are asked in the
order A, F, B, C, each read with the consequences of those before it, and then
D, the narrowing and E.

**What is not asked.** No approval of a rule of the draft contract, no
activation, no signature under a step of a runbook, no order to start a
program, and no mark `TBD - BLOCKS EXECUTION` taken off a runbook.

**The draft.** The file `2026-12-31-2020-deploy-controller-contract.md` of this
directory is a draft that two reads found not ready. Its rules are written
behind these choices, clause by clause.

**Four terms bind every option:**

1. **Each part is a unit.** A part lands as one change of its own, read whole a
   second time by a reader who did not write it, with the checks that
   `AGENTS.md` and `docs/agents/` name for its files green.
2. **The lab alone.** The controller is built and tried in the lab alone. It
   activates nothing and touches no host in service. No part gives
   `StandbyGate` a constructor outside the crate's tests and the lab cfg, and
   no part wires a shipped binary to `ZoneLoop::open_deploy`,
   `ZoneLoop::rebuild_deploy`, `ZoneLoop::command` or `ZoneLoop::actuate`. The
   cfg is not the whole of it. RB-activation's three conditions bind each lab
   build (A:57-63: held): "A setter of the cfg built it", which no marker
   proves (`host/gate.rs`:17-23: held); "Every artifact of the build stays on
   the test host that built it and runs there alone"; and "None is shipped,
   released or enabled as a production artifact". A build "that does not meet
   all three, or is not known to meet them, is moved, released and run
   nowhere".
3. **The two-person step stays.** Step 13 of RB-activation stays as it is:
   "`{escalation_owner}` approves; `{approver}` checks each step's evidence"
   (A:13: held), and no program does either. A part may revise what a candidate
   procedure names ahead of that signature. It gives no leave to execute, and a
   service that runs proves no fact that a step asks for.
4. **The result stays not met.** The result that the runbooks' marks stand for
   stays not met until a shipped service runs behind that step. No part and no
   lab build takes a mark off a runbook.

**How a claim is marked.** `held`: the line was opened for this file and the
claim stands on it. `reasoned`: the claim follows from held lines beside it.
`not as read`: the line was opened and says otherwise, with what it says. `not
opened`: the claim is a read's alone. Lines are those of the tree at commit
`ee668ea730581ffad1986498405fe467c025e94c`.

**Short names.** G is `docs/agents/deploy-controller.md`, and "condition 3" is
the third entry of its section "What a controller has to show". K is
`docs/agents/reconciler.md`. D is `docs/DECISIONS.md`. W, R, E, A and P are
RB-wave, RB-rollback, RB-emergency-stop, RB-activation and RB-control-plane
under `docs/runbooks/failover/`, and README is that directory's. Under
`crates/kestrike/src/`: gate is `failover/rollout/gate.rs`, loop is
`failover/zone_loop/deploy.rs`, X is `failover/zone_loop/actuate.rs`, req is
`failover/planned/request.rs`, takeover is `failover/takeover.rs`, store is
`storage/store/contract.rs`. svc is `crates/kestrike-reconciler/src/`. A lab
build is a build under the lab cfg `kestrike_lab`, which no shipped binary is.

**Words.** A survey is the loop's read of the zone with its plan, and an
actuation is the call that carries out the plan's steps and then ticks the
gate. A command is queued by `ZoneLoop::command` and decided by a later tick; a
request is sent by an actuation and accepted or refused by its owner. A color
is a group of hosts, and `Start` is the command that installs a release's wave
for one color. The reserved start is the `started_s` that an open phase's
requests carry. A tenure is one owner's holding of a shard at one generation
and attempt. The record is the controller's journal of its calls and their
results, the log is its list of admitted actions, and a handover is the gate's
private state as `ZoneLoop::handover` returns it. The zone's directory lists
hosts, shards and local disks; a state directory is a directory of one host.

## A. One process, or several

**The question.** A deploy controller sends the gate its commands through
`ZoneLoop::command`, opens and rebuilds the loop's deploy phase and keeps a
record and a log (G:3). Does the controller hold the zone's loop in its own
process, or does it stand apart from the program that holds it? The tree forces
the question: `ZoneLoop::command` is a call on the loop's value, one command a
call (loop:501-523), `open_deploy` and `actuate` take the `StandbyGate`
(loop:375-382, X:1189-1195), the gate's caps hold for one gate a zone
(gate:149-152), and the reconciler service, which runs the zone's loop today,
builds it under `Controller::Absent` (svc `config.rs`:596-600). Those lines
show serial admissions and today's loop; they prescribe no shape.

**(a) One process.** The controller holds the zone's one loop and alone makes
its four calls; its end is the loop's end and the gate's.
*Ground.* The calls and the gate above.
*Cost.* "One reconciler runs in a zone at a time", and "nothing that is built
refuses a second one" (P:991-992: held), so this process is the zone's
reconciler, no service's loop runs beside it, and the lab keeps its status and
its series apart from a service's. Up to three times follow each end of the
process, an end in order included. While no process runs, no step of the plan
is carried out at all. A named standby takes over only where its predecessor is
already fenced and its own write of the shard succeeds, and only the loop
writes that mark (takeover:48-58: held), so the shards of a host lost in that
time can stay unserved. While the successor's phase waits for its rebuild, the
loop reads every host as under a move and gives no new role and no
replacement's flip (loop:90-94: held). Behind a rebuild the roles go on
(loop:101-104: held); the gate stands under the presumed halt of matter C where
its open named the predecessor unread (loop:427-429: held), as behind every
crash and behind every end that leaves no record of the gate's last state
(W:1399: held), which the tree gives no stored form today. The queue of
commands is lost for certain; what the gate recovers is matter C's. A first
shipped service owes the field of its configuration (D:1605), the one unit and
run whose status the procedures read, and a status that tells a closed phase
from a loop that no controller serves (G:211: held). The option gives no person
a new authority, and it leaves persons the stops of matter C.
*Found against it.* Coupled lives rule out a restart beside a live gate and not
a displaced outcome: one loop shows the displacement
(`failover/zone_loop_tests/deploy.rs`:9847-9852: held), so under every option
the outcome is read ahead of the next survey and logged ahead of the next
actuation (loop:531-532: held). Neither value of the configuration keeps a
foreign program from actuating (loop:90-100: held).

**(b) A controller apart, with a wire to the loop's service.**
*Ground.* None for the wire: the tree names no path, no authentication and no
form for it (W:12 marks the command path and its authentication: held).
*Cost.* The loop, its status and its gate outlive a restart of the controller.
The wire owes an authentication and a rule for a lost answer, which can mean a
command queued and not yet decided, and the command's identity and order and
the reconciliation, on which W:469-474's leave to send again depends (held).
The builds at its two ends can differ, so it is a format between builds. The
rules of W step 3 on a controller that finds its phase open bind: it keeps the
live gate and sends no probe (W:1413-1414, W:1394-1395: held). A service that
outlives its caller actuates on only with a continuing owner of the log or a
handoff of it; otherwise the plan waits here too (G:28: held).
*Found against it.* Those costs (reasoned).

**(c) A controller task inside the one service that owns the loop.**
*Ground.* None that favors it: the reconciler's case scans that service's
sources and names what a change owes if one of them calls the loop (svc
`status_tests.rs`:1509-1551: held).
*Cost.* No wire. The task can restart beside a live gate, so the rules of W
step 3 bind as under (b), and the log needs one owner that outlives the task
(G:28: held).
*Found against it.* The same (reasoned).

Every shape owes the operator's path to the controller (W:12: held).

**What follows.** Under (a) the rules on a controller that restarts beside an
open phase fall away, and the rule on a displaced outcome stays. Under (b) or
(c) both are taken up, each with its case. Under every option the judges weigh
two waits apart: how long a zone may go with no step of its plan, and how long
a wave may wait for a clearance.
**Proposal.** (a), with its cost as stated.
**No lab build can show** that no other program actuates a loop of the zone in
a fleet, or which unit's status a fleet's procedures read.

## F. What keeps a second sender out

**The question.** The gate's caps and its rule that keeps an owner's host apart
from its standby's hold inside one gate, and no loop refuses a second loop of
its zone in another process (G:20). The controller has to show what keeps a
second one out. The standing entry of 2026-12-28 asks for a record of the
zone's open phase that each phase reads ahead of each send (D:1937). Is that
read enough, and if not, what is?

**Why a read alone is not enough.** A holder reads its own start and enters an
actuation. A second controller writes a later start at the next version of the
record, opens, rebuilds and sends. The first, paused ahead of one request's
send, then sends it. The store's exact-version write covers the record and no
send (store:4-8, 67-72: held). A tenure refuses a request of an operation it
has not accepted at or below the highest sequence it has seen, and so only once
the later start has reached it (req:362-372, 398-413: held). The fleet harness
refuses a wave or a planned handoff under two reconcilers ahead of any draw
(`net/takeover_history_tests/fleet/wave_tests.rs`:1156-1164: held), so no case
of the fleet runs the shape.

**The read stays under every option.** The entry asks for it ahead of each send
(D:1937, G:24: held), and one actuation sends many requests (loop:614-641:
held), so one read ahead of an actuation is not that rule. A reserved start is
no open phase either: an open can be refused (loop:373-382, 404-417: held), and
a reservation alone licenses no send.

**(a) Exclusion ahead of succession: one host, one lock, one loop.** A zone is
pinned to one host and one state directory. The controller holds that
directory's exclusive lock for its life and runs one loop. A start anywhere
else is blocked until a reviewed procedure exists.
*Ground.* The reconciler's state directory: a `State` holds "its exclusive
`flock` for its life, so one process at a time uses a state directory" (svc
`state.rs`:2-3: held).
*Cost.* Three premises carry it, and each has to fail closed. One acting loop:
nothing keeps a process from building two loops of a zone, and two gates exceed
a cap (`failover/zone_loop/mod.rs`:190-198,
`failover/rollout_tests/gate.rs`:4303-4326: held). One lock identity: the lock
is on a device and an inode, so a directory put anew at the locked name is
another lock (svc `state.rs`:176-186, 199-211: held), and the premise is an
identity that is recorded and checked at every start. One pin: a second host
cannot learn from its own lock that the zone is assigned elsewhere, so the pin
is a premise of the deployment, which the controller reads and without which it
starts nothing (reasoned). A lost host leaves the zone with matter A's cost
until a start elsewhere, for which no runbook gives an order, so that wait has
no bound. A request already sent can still arrive (loop:27-30: held).
*Found against it.* `{reconciler_host}` names a place and no person who decides
(README:1660: held). The procedures for a reconciler that takes a zone over on
another host ask for the former unit stopped and disabled or its host shown
gone, a census of that host and, where the former host is gone, two persons
(K:5689-5694, 5762-5765, 6015-6018: held); a start beside a unit that gives no
answer is barred (P:990-1005: held). They say of the lock that it "keeps no
second host's loop off the zone" (K:5691-5692: held), and none of them governs
a controller. A transfer has to bar a relaunch by the service manager, which
starts a unit again after a signal (K:5930-5934: held), and has to choose one
heir; a proof that the former process ended does neither (reasoned).

**A choice inside (a).** Whether the reviewed procedure for a start on another
host is a condition of the first part, or of the first shipped service.

**(b) A fence at each recipient.** A host refuses a request whose start lies
below the zone's reserved start.
*Ground.* A tenure's high-water mark (req:25-28: held).
*Cost.* Every host learns the reserved start ahead of accepting: a change of
every build with its rollout, the acceptance ordered against the cutover, a
host that cannot learn the start refusing, and builds that accept without the
rule kept out.
*Found against it.* A refusal stops an acceptance and no send. Two senders
remain, so (b) alone does not meet condition 1. It covers no work already
accepted, no call of the plan, which a provider can run late (X:32-33: held),
and no move of a host outside the gate (W:280-281: held). A start sampled ahead
of an acceptance can itself be stale (reasoned).

**(c) The read kept, with its harm bounded.** A displaced holder sends at most
the logged requests of the one actuation it has entered.
*Ground.* The entry asks for the read and no more (D:1937: held); an admission
is returned on one tick and sent on a later one (loop:23-26).
*Cost.* Exclusion is given up: a request can reach its owner while the
successor's gate stands halted.
*Found against it.* The bound holds for logged copies alone. Cancels are made
from the gate's abandoned rows and sent apart (loop:623-642: held); calls of
the plan and moves outside the gate follow no log (X:32-33, W:280-281: held). A
bare rebuild returns the distinct kept restarts of two hosts unverified, so at
a cap of one both can count as in flight (gate:2465-2488, 5561-5573: held):
that is a count and not two restarts, and it is no cap on the fleet. A wave's
restart can leave the log ahead of the last color's `Done` (G:152: held).

**The pairs of A and F: what can still send.** Each line is reasoned from svc
`state.rs`:176-211, req:367-371, loop:501-523 and loop:602-642, all held.

| Pair | What can still send |
| --- | --- |
| A (a), F (a) | A second loop inside the locked process, unless the premise of one loop holds; nothing on another host while the pin holds. |
| A (a), F (b) | Both loops send; a recipient's refusal stops a stale acceptance, not pending work and not the plan's calls. |
| A (a), F (c) | The former loop sends the logged copies of the actuation it entered; its next read of a later start stops it. |
| A (b), F (a) | A lock on the caller locks no actuator and drains no wire; the loop's service has to order its callers and settle late calls. |
| A (b), F (b) | A recipient refuses a stale start; it cannot tell an old caller's command that the live loop sends under its current start. |
| A (b), F (c) | A caller's read bounds nothing queued in the service; the read and the log's order have to hold at the loop, which sends. |
| A (c), F (a) | The service's lock outlives a task's restart and excludes no sibling task; submission is handed to one task. |
| A (c), F (b) | Where the gate survives, both tasks' commands use one phase and one start, and a host's check cannot tell them apart. |
| A (c), F (c) | Calls are serial, and a command that the former task queued can still be decided; a read excludes no second service. |

**What follows.** Under every option the read ahead of each send stays. Under
(a) condition 1 rests on the three premises and stays unshown across hosts.
Under (b) a rule of the hosts is written outside this contract, and (b) alone
does not meet condition 1. Under (c) condition 1 is not met and the text says
so.
**Proposal.** (a), in the form the reads leave it: one host, one checked lock
and one acting loop as premises that fail closed, the read kept ahead of each
send, no person's order added, and a start on another host blocked until a
reviewed procedure exists, which the first shipped service owes.
**No lab build can show** exclusion across hosts, the end of a process that
cannot be reached, or that a deployment keeps the pin.

## B. The place of the record

**The question.** The controller writes a record of the loop's calls and a log
of admitted actions (W:12; loop:23-26). The standing entry puts the admitted
action and the zone's start in the store and leaves open "which record holds an
action" (D:1937). Where do the record and the log stand, and what is one write?
The store has no key for a zone's record today (store:24-35: held), so each
option that uses the store adds one to its contract.

**(a) One record of the store for each zone.** The start, the log and the
record are one value, created once and then written by exact-version writes.
*Ground.* A store class gives conditional writes "on one record", each a create
or an exact-version write of a whole value (store:4-8, 67-72), so one record is
the only form in which a tick's entry is one commit.
*Cost.* The whole value is written at each tick. While it cannot be written the
controller calls no actuation, and the plan's steps share that call (loop:1-3):
no new role for that time, though requests already sent run on, and an outage
of every write also stops a named standby's own write (takeover:55-59: held).
The record holds more than admissions. Ahead of each call that can end an
action or install a wave (a `Start`, a `Rollback`, an `Abandon`, a deciding
actuation, a rebuild with the rows it leaves out) it holds the intent, and
behind it the result and the rows that changed, at a tick that admits nothing
as well (W:12: held). Otherwise a stop on either side of an `Abandon`'s
decision leaves one and the same record for a live row and an ended one
(reasoned from loop:501-523, 602-603, gate:4250-4265, held); an open intent
lets a successor refuse, and it replays nothing. An intent ahead of a `Start`
is new: today "The record writes ahead each `Resume` and each `Rollback` and no
`Start`" (G:150, W:1117: held), a limit that stands unless a ruling changes it.
The ceiling is 400 KiB less the record's other attributes (store:87-89: held).
The gate bounds rows and not bytes (gate:1630-1639: held), and a release alone
can carry a format set for each of its hosts (loop:511-517: held). The budget
has to hold the whole next step: idle ticks, retries, unresolved evidence and
matter C's stored form. With no rule on what leaves the record, a small zone's
fills as well. A first shipped service owes the key, the principal that may
write it, the bound at its zone's size and the rule on what leaves.
*Found against it.* A read taken beside a pending write settles nothing: a
throttled write can have committed, and the client then answers unknown
(store:10-15, 187-195; `storage/store/client/again_tests.rs`:119-145: held, a
case of the client and none of a controller). So each write carries an attempt
of its own, unique among contenders at equal starts, and is settled only by
that attempt with the expected version and the whole value read back, or by a
fence on the pending write; otherwise nothing is sent. A record absent from a
store instance that was restored proves no first open (store:264-269: held):
where the highest earlier start is unknown the phase stays closed and the
controller escalates (W:1393-1394: held). Fit at the directory's bounds is not
shown.

**(b) The start and the log in the store, the record in a host file.**
*Cost.* Fewer store writes, and a file outlives its process. The record's one
copy is lost with its host, and with it the proof that W:1390 asks of the
record. A tick's entry is two commits, which can disagree on one host as well.
*Found against it.* The same (reasoned).

**(c) One record of the store for each action.** *Cost.* The rows of other
actions are not rewritten. The store commits one record a write, and
`write_all` gives each element an attempt of its own (store:214-224: held), so
a tick is no one commit, and the zone's start and the calls that admitted
nothing need a place of their own. It needs the whole tick reconciled, or no
rebuild and an escalation. *Found against it.* The same (reasoned).

**(d) Rows staged in records of their own, published by one head.** A row is
written once and never changed, and the head's exact-version write is the one
visible commit. *Cost.* Several writes for one commit. Staged rows that no head
names are kept from readers and reclaimed with care, and the store's contract
has no scan and no delete (store:187-224: held). Each row and the head's index
are bounded apart, so an entry too large for one record is not cured by (d)
alone. *Found against it.* The same (reasoned).

**A choice inside B.** For which zone the record's fit is shown before a part
is built, the lab's zone or the directory's bounds, and by which part.
**What follows.** (a) and (d) give a tick's write one rule in two layouts; (b)
and (c) change what a successor can know of a lost process. Every layout
carries the same duties on intent, result and changed rows.
**Proposal.** (a) for a zone whose worst case is shown to fit one record with
its budget: for the lab's zone by the first part that writes the record, for
the directory's bounds by the first shipped service; (d) where it does not fit.
**No lab build can show** a store service's unknown and throttled answers under
load, a fleet's workload, or fit at a fleet's size.

## C. A stored form of the gate's record

**The question.** `Gate::handover` returns the gate's whole decision state in
one private field with no stored form (G:36; gate:1919), so a controller in a
new process holds its log alone unless it writes that form. Condition 10 asks
that the record and the tick's admissions go in one write (G:93). Does the
contract write a stored form, and when? The matter is the loss of the gate's
process. A first open that is proved the zone's first names its predecessor
`Read`, a caller beside a live gate under A (b) or (c) keeps that gate, and a
reopen inside one loop takes the state the gate keeps (gate:2014-2030: held).

**(a) A stored form now, written with each tick's admissions.**
*Ground.* G:36 allows it "with a reader that refuses every value no gate
returns"; G:93 and D:1779 ask for the one write; the standing entry asks for it
"or its controller sends that `Start` behind each such loss" (D:1937: held).
*Cost.* The gate's private state becomes a format with a strict reader and its
upkeep, and its bytes share matter B's budget. The stored form alone is not the
entry's first part: the admission stands ahead of its send in storage that a
successor reads. A record one tick old still restores an action that a command
has ended since (G:44: held), so the rules state the record's freshness, its
matching ids and times, and that the first rebuild that succeeds consumes it.
Whether the last stored record can stand for the handover reading that W step 5
compares owners with is a substitution that a ruling has to name: it can be
older than the lost gate's last state.
*Found against it.* The codec's validation and upkeep (G:36: held).

**(b) None, ever.** *Cost.* As (c), and a later stored form is ruled out.
*Found against it.* It differs from (c) for later work alone (reasoned).

**(c) None under this contract: each loss of the gate's process is followed by
a rebuild from the log.**
*Ground.* G:36 allows a new phase opened `Predecessor::Unread` with the log
(held).
*Cost.* The option keeps W steps 3 and 5, and the steps of R that read them,
with every branch. Three of those branches carry its price.
First, W lets the log go in with no record only on two tests together: "only
where the log names each action that the lost gate can still have in flight and
none that a command ended", and behind an open that passed `Read` only where
the record holds no halt (W:1390: held). An empty log meets the second test and
does not by itself prove the first. Where the record shows neither that way nor
the way by the record, "the controller sends no further rebuild, leaves the
phase in its rebuild wait and escalates" (W:1390: held). So the record of
matter B has to prove both tests ahead of the rebuild, on histories it accounts
for, and a cut that it cannot tell apart ends in the rebuild wait, where the
loop gives no new role.
Second, each open that named its predecessor unread owes two reads ahead of a
`Resume` and ahead of a `Rollback` that would install (W:1899, W:1918, R:992:
held). W says of this tree: "A loop in a new process meets this stop on this
tree, since its controller holds no `ZoneLoop::handover` reading of the lost
gate", and "the stop stands" (W:1899: held). The wait for either read "has no
bound here", and "time that passes releases no stop" (W:1902: held). Under (c)
with A (a), then, each end of the process ends at that stop, until a ruling
names what stands for the reading.
Third, the gate behind a bare rebuild holds no wave. The way on is the branch
of W and R that fits each restored row, the first color's `Start` behind such a
loss among them (D:1937: held); a gate that was idle or held handoffs alone
needs none (reasoned).
Lost with the process besides: the wave, the progress times, the last answer,
the recorded owners, the verified and abandoned rows and the counts of ended
owners.
*Found against it.* A rebuild restores each newly logged row unverified, skips
a repeat and can leave a retry's parent `Replaced` (gate:2465-2525: held). An
abandoned row whose request can still run goes in neither as live nor out as
finished: a list kept beside the gate charges nothing to the heir's flight and
makes none of its cancels (gate:2630-2646, loop:623-642: held), and its absence
from a later gate's list proves no end (E:352-358: held). A rebuild can end a
row that its log leaves out, with no tick (gate:2411-2419, W:1390: held). An
install under another release id ends the evidence of verified restarts, and
the gate drops them past their spacing (gate:4771-4802: held).

**(d) A stored form at an end in order alone.** *Cost.* The reader of (a), and
a proof that the value is the gate's last state with no actuation behind it. It
serves no crash, and between its writes it does not give the one write of G:93.
It makes an end in order cheaper than a crash, and (a) gains from the same last
write. *Found against it.* The same (reasoned).

**What follows.** Under (a) the rules bind the stored pair of record and
admissions at every loss. Under (b), under (c), and under (d) between its
writes, condition 10's pair is not met and the text says so. Under every option
a ruling is owed on what stands for the lost gate's reading, or both ways out
stay barred where the two reads of W step 5 are owed.
**Proposal.** The matter goes back with one thing missing: what may stand for
the lost gate's handover reading in W step 5's comparison. Until that is ruled,
(c) stands only in this form: both tests of W:1390 proved from the record ahead
of a rebuild, otherwise no rebuild and an escalation, and no `Resume` and no
installing `Rollback` behind a loss. That suits a lab build and no shipped
service. For a first shipped service the proposal is (a), with (d)'s write at
an end in order.
**No lab build can show** how often a fleet's controller ends, or what a
person's clearance costs there.

## D. The hold

**The question.** W step 2 marks "A controller's hold, taken before the last
read of the two lists ahead of a send and standing until the end this action
states for it", on runs, attaches and writes of builds that the step's checks
rule out (W:1178-1199). Condition 7 counts that hold among what the controller
alone holds for a host's move (G:71). The tree names no means by which a
controller stops another program. What is the controller's part?

**(a) The controller enters the hold with its scope and the step's proofs, and
the deployment enforces it.**
*Ground.* W:1178-1199; G:71.
*Cost.* The option keeps the hold of W step 2, and the reads of it in W and R,
with every branch (W:1193-1234, W:1313, W:1928, R:1337: held): what the hold
names, which earlier writes must have ended, which earlier runs and attaches
may stand in the list as read, its ends, and its part on format-4 writes past
them. A build can read ahead of the hold and be admitted behind it, so the
enforcement reaches through admission and covers builds that are old or outside
the deployment (reasoned). Each proof that the step marks `TBD - BLOCKS
EXECUTION` stays one, and "without it, do not send" (W:1213, W:1219: held).
Where a proof is lost the act is withheld and the hold is not said to have
ended; what becomes of a wave already installed is the step's to say, and the
option changes none of it. A first shipped service owes the enforcer: the tree
names a step's actors and no enforcer of a hold (W:12, W:1178-1199: held). The
option gives no person a new authority.
*Found against it.* An entry made in time is not the hold (W:1197-1199: held).
A hold shown to have ended as the step states "counts as standing for that read
and that move" (W:1313: held), and earlier runs and attaches can stand in the
list (W:1216-1219: held), so a rule that every earlier work disqualifies is
wider than the step.

**(b) An enforcement in the tree, which every build reads ahead of a run, an
attach and a write.** *Ground.* None. *Cost.* A rule among all builds, with a
change of every build and its rollout. *Found against it.* It changes the
fleet's builds (reasoned).

**(c) A receipt of the deployment that the hold stands, read by the
controller.** *Ground.* None: G names no receipt, W none of a hold, and the
gate's receipt is a handoff's (gate:4764-4766: held). *Cost.* A receipt needs
an enforcer behind it, an issuer and a time for which it is valid. It can be
the evidence of (a) without (b)'s change of every build.

**(d) No hold in the contract.** *Cost.* Each send that a hold guards stays
blocked, the lab's guarded path among them; other work does not.
*Found against it.* The same (reasoned).

**What follows.** Under (a) a clause names the step and keeps its branches.
Under (c) a reader of the receipt is a part. Under (d) the parts send nothing
that a hold guards.
**Proposal.** (a), with the enforcer named as a duty of the first shipped
service.
**No lab build can show** the enforcement, or that a build which the checks
ruled out stays out of a fleet.

## The narrowing of the standing entry of 2026-12-28

**The question.** The entry reads: "The first shipped service that opens a
deploy phase brings three parts in the same change, and none of them is built
ahead of that service: the admitted action in the store ahead of its send, one
record for each zone with the start time of its open deploy phase, and the two
histories as cases of the fleet harness" (D:1937). Its reason: while the
controller's contract is open, "a form chosen today is a guess that the
controller's builder then carries or replaces". A lab build behind a ruled
contract builds those forms ahead. May it? The entry withholds these three
things and no other work: a lab part that only reads what the loop already
returns is not barred by it (loop:525-532: held). The two histories are these.
Under two gates the hosts of a shard's owner and of its standby are in flight
together (G:20-22: held). And a successor whose log is short of an action whose
copy left "restarts the shard a second time" (D:1937: held).

**(a) Narrow the clause on building ahead, and keep every demand on the first
shipped service.** Behind a ruled contract, and in the lab alone, the three may
be built early. The first shipped service still brings all three in one change:
the admitted action stored ahead of its send; the stored start, which each
phase reads ahead of each send, a phase that reads a later start than its own
sending nothing; the gate's record stored with the action, or the first color's
`Start` behind each such loss; and both histories as cases of the fleet harness
that fail without the parts, for which the harness's refusal of two reconcilers
ahead of a draw is lifted
(`net/takeover_history_tests/fleet/wave_tests.rs`:1156-1164: held).
*Ground.* The entry's own reason, which a ruled contract answers.
*Cost.* A form built in the lab can need rework when a service ships, and the
choices of matters F, B and C fix what the entry held open.
*Found against the draft's words.* They let a choice on a second sender stand
in for the entry's second part, which is a lost requirement and no change of
timing (D:1937, G:24, G:32: held).

**(b) No narrowing.** The entry stands whole: none of the three is built until
a service ships. It freezes no other lab work; a freeze of every part is a
choice apart, which the draft made and no ruling has. *Cost.* The three forms
are first chosen in the change that ships, and no case of the fleet harness
shows either history before it.

**(c) Narrow, and let the choice of matter F replace the entry's second part.**
*Cost.* It drops the read ahead of each send and the case that fails without
it: a requirement of a standing decision, which is a vote of its own. *Found
against it.* As under (a) (held).

**What follows.** Under (a) the three are built in the lab, each as a part.
Under (b) the other parts can still be built. The entry keeps its bytes under
each: the maintainer records the date, the reason and the clause that is
superseded in a decision file of its own, and that record needs no vote.
**Proposal.** (a), for the three things the entry withholds and no further,
with nothing put in a requirement's place.
**No lab build can show** that a shipped service brings the three parts.

## E. The home of the code, and which configuration compiles it

**The question.** The code has to stand where the fleet harness can drive it,
where the reconciler's case stays green (svc `status_tests.rs`:1509-1551), and
where no default build holds it ahead of step 13. `StandbyGate` has a
constructor for tests and one for the lab cfg
(`failover/reconcile.rs`:969-985).

**(a) A module of the cache crate, under `any(test, kestrike_lab)` and the
64-bit Linux guard alone.**
*Ground.* The constructors above; the guard that the module shares
(`failover/mod.rs`:69-70, 92-93); the fleet harness, which stands in that
crate's tests.
*Cost.* Each file that spells the cfg is listed among the crate's lab sources,
and each key, read and inventory is pinned under the predicate as it is
introduced: a case on the first module shows nothing of a later item. A test
build's loop holds items that a default build's lacks. An inventory of every
shard record of the zone in the loop's view, which the loop sets false today
(loop:818-820: held), reopens the measured cost of the gate's scans (D:1932:
held), in whichever home.
*Found against it.* The list admits library files of the crate and sources of
the owner's program alone, and an unlisted file that spells the cfg fails
(`gates_closed_tests.rs`:388-391, 2104-2121: held). A lab program made as a new
word of the owner's lab build makes false RB-activation's sentence that the
build "answers fourteen words" (A:40-41 and
`crates/kestrike-aws/src/bin/kestrike-owner/main.rs`:17-28: held). The
reconciler's case reads its own crate alone (svc `status_tests.rs`:1509-1535:
held).

**(b) The same module, with inert support compiled in every build.** Only
support that acts on nothing is arguable here: the record's key and its codec,
not the controller. *Cost.* Fewer splits by cfg; a default build holds the key
ahead of step 13, and a key that is compiled is no record that is stored.
*Found against it.* It widens what is compiled and activates nothing
(reasoned).

**(c) A crate of its own.** *Cost.* `open_deploy` takes a `StandbyGate`
(loop:375-382: held), and a crate outside has no test constructor
(`failover/reconcile.rs`:969-985: held). It can test operations that are
injected, so the price is an adapter and no ban on tests; the fleet harness
stays private to the cache crate. *Found against it.* The same (reasoned).

**(d) The tools crate.** *Cost.* It holds no fleet harness and depends on no
cache crate (`crates/kestrike-tools/Cargo.toml`: held).

**(e) Beside (a), a lab driver program of its own.** *Cost.* A reviewed change
of the rule on lab sources and of the lab lane
(`scripts/rust-lane.sh`:1738-1745: held). A new caller of the lab constructor
outside a case still has to leave true RB-activation's list of who calls it
(A:40-41: held), and that such an entry exists is not shown. Without a driver
the parts lose the integrated run and keep the fleet's cases.

**What follows.** Under (a) each part lists its files under the cfg, and part
of the first unit is a case that a default build compiles none of them.
**Proposal.** (a), with no lab program among the parts until an entry under (e)
keeps both of RB-activation's sentences true and that runbook unchanged.
**No lab build can show** what the build of a shipped service compiles.
