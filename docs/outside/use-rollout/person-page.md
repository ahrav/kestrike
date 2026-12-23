# A wave, for the person on call: each act of RB-wave by what `status.json` shows

A prototype of the outside seat `outside-use-rollout`. It changes nothing in
[RB-wave](../../runbooks/failover/RB-wave.md) and states no rule of its own. Each line repeats an act that a
step of RB-wave gives its reader, under the state and reason that `gate` in `status.json` shows, and the step
linked at each heading holds the rule, the code's behavior and the controller's part. Where this page and the
runbook differ, the runbook is right. RB-wave's header rows (Global abort, Required access, Decision authority)
stand as they are and are not repeated here.

**The ids.** `W4-002` is sentence 2 of step 4's Action, and `W4-dev-001` sentence 1 of step 4's Deviation
(`pre` Precondition, `tp` Target proof, `inv` Expected invariant, `to` Timeout, `retry` Retry or reconcile, `rf`
Rollback or roll-forward, `ev` Evidence). `W1-010..013` is a run of sentences. `person-page-sentences.tsv` beside
this page holds each sentence by its id, as cut from RB-wave at the base.

**The marks.** A line with no mark can be made today with `status.json`, the hosts' reports,
`kestrike-record`, the instance and store reads, or between people. A marked line needs something the tree
does not ship, so somebody else has to act first:

- `[c]` the controller: a send, a command's decision, the gate's action list, its moves, its kept owners.
- `[b]` a record or a program that RB-wave marks `TBD - BLOCKS EXECUTION`.
- `[q]` a reading of the gate that `status.json` does not print today.

RB-wave's README rule sends every `TBD - BLOCKS EXECUTION` to the contact of the runbook's Escalation row.

| `gate.state` | Go to |
| --- | --- |
| `Halted` (`wave-halted` pages) | [1](#1-halted) |
| `Held` | [2](#2-held) |
| `Admitting`, `Verifying` | [3](#3-admitting-and-verifying) |
| `Idle` with `no-wave`, or `Done`, and a `Start` is due | [4](#4-idle-or-done-before-a-start) |
| any state, and a check ahead of a send failed while a wave is installed | [5](#5-a-check-ahead-of-a-send-fails-while-a-wave-is-installed) |

## 1. `Halted`

[Step 5][s5], then [step 6][s6]. Read `gate.reason` (W5-001, W5-pre-001, W5-tp-001, W3-dev-002). A halted gate
admits nothing.

| `gate.reason` | The act | Ids |
| --- | --- | --- |
| `restart-refused` | Open RB-blocker for the host. It also names a retirement request or a hold on the shard of a watched action: open RB-unknown-write. To find the hold, read the owner's host report entry of each watched action's shard. An entry of phase held with `entries.recovery.store` `refused` is a restart held on a bump that was not sent: RB-blocker's store hold in the place of RB-unknown-write. Then the resume below. | W5-001, W5-002, W5-004 |
| `withdrawal` | No act in the text: step 5 names the reason alone. | W5-004 |
| `load-damage` | No act in the text: step 5 names the reason alone. | W5-004 |
| `takeover` | Escalate. Where a handoff's target holds the shard by a takeover: RB-handoff step 4's Deviation. | W5-004 |
| `replacement-held` | RB-correlated-hold. The resume below applies once no row reads `ReplacementHeld` and no other volume of the zone reads impaired or lost. | W5-004, W5-005 |
| `store-regression` | The store guide RB-route-store, then the resume below. | W5-005 |
| `digest` | No act in the text: step 5 names the reason alone. | W5-005 |
| `incompatible` | No act in the text: step 5 names the reason alone. | W5-005 |
| `progress-unverified` | Read the hosts' reports and the attachment listings as [2](#2-held) reads them for `inventory`, and escalate each entry found at once. The read neither shows nor rules out a withheld delivery. Read the gate's host moves as well `[q]`. Then the resume below once the halting action reads verified, or the abandon of [6](#6-an-abandon) under its proof. | W5-005, W6-pre-001 |
| `resumed-twice` | Step 5 names the reason alone. Step 6's Deviation: abandon the retry by [6](#6-an-abandon) under its `resumed-twice` proof `[c]`, then roll back (RB-rollback). For a handoff's retry no rollback follows: abandon the retry, then an approved `Resume`. | W5-005, W6-dev-003, W6-dev-005 |

On a tick that the gate refuses at the bound of its kept owners, a `Resume` reads `Refused` with `inventory` and
leaves the halt: read the command's decision, not the state, and clear the bound first `[c]` (W4-093).

### The resume

[Step 6][s6], two persons.

- **Only behind a repaired cause** `[c]`: an unreleased action that halted the gate reads verified or was
  abandoned; a restart that halted it behind its basic evidence shows its fault cleared or reads full evidence,
  and an `Abandon` does not release it; the checks and reads below pass; `{approver}` agrees (W6-pre-001).
  `gate.state` reads `Halted` with the reason step 5 diagnosed, read now (W6-tp-001).
- With a wave installed, ahead of the `Resume`: step 1's format comparison record check and step 2's current
  deployment check for the installed release `[b]` (W6-001). One fails or cannot be completed: send no
  `Resume`, leave the halt latched, move no host of the color outside the gate and escalate (W6-002).
- Then read step 1's two lists again, with every shard row's record and the stored-format stop `[b]` (W6-005,
  W6-006, W6-011), and record the `directory_version` and the shard list (W6-007). The read counts only while
  the hold of step 2's action and the controller's evidence are shown `[c]` (W6-004, W6-009).
- A list cannot be read or a stop holds: send no `Resume`, leave the halt latched and escalate (W6-010). In
  that case, or where an abandoned restart of the wave holds none of the proofs of RB-emergency-stop step 4:
  stop the installed wave by RB-emergency-stop `[c]` and record each host it restarted toward the target
  (W6-013).
- Last, the current deployment check again `[b]`. It fails: send no `Resume` and escalate (W6-015).
- The `Resume` goes out alone, with no `Start` of another release id in its batch `[c]` (W6-016, W6-018,
  W2-dev-007). Two ticks (W6-to-001).
- `Halted` again with the same reason: the cause still stands, return to step 5 (W6-dev-001). A lost reply: do
  not resend (W6-retry-001). `Halted` again behind a `Resume` that applied is a new halt: step 5 again, for a
  new diagnosis and approval (W6-retry-002).
- A `Start` that reads `Refused` with `halted`: clear the halt by this resume and send the `Start` behind its
  decision `[c]`. Where the installed release's fault stands, repair the cause first or roll back (W2-dev-006,
  W2-dev-008).

## 2. `Held`

[Step 4][s4], read-only. Read `gate.reason` (W4-001, W4-pre-001, W4-tp-001, W3-dev-001). For every reason:

- None of these calls for `Resume` (W4-063).
- Whenever a wave admits nothing, read the gate's host moves, whatever reason stands `[q]` (W4-007).
- The hold outlasts `{wave_hold_alarm_us}`: escalate (W4-to-001, W4-dev-001).

| `gate.reason` | The act | Ids |
| --- | --- | --- |
| `enrolling`, `standby-in-flight`, `owner-in-flight`, `stale`, `headroom`, `placement`, `owner-not-serving`, `hosts`, `resumed` | Wait: it clears by itself once its input clears. | W4-002 |
| `roll` | Wait: it clears by itself. At the bound, name in the escalation the owner whose entry reads the flag, with what the `handoff-due` row read on it. | W4-002, W4-dev-002 |
| `no-standby` | Wait: it clears by itself. For a host that owns a shard of `Instance` or `Attached` reach no input clears it: record the host and the shard row and escalate. | W4-002, W4-009, W1-dev-008 |
| `store` | Wait, and fix the store by RB-store-degraded. Beside a standing move outside the gate the hold ends at that move's `HostMoved` `[c]`; where the controller cannot send it, record the hosts under a move and escalate. | W4-002, W4-064, W4-004 |
| `control-plane` | Wait, and fix the input by RB-control-plane. | W4-002, W4-064 |
| `rebuilding` | From warm-up or a host with no report: wait. From a gate that has not taken the controller's action log: it clears only at a rebuild, so refer it to the controller's owner. | W4-002, W4-062 |
| `authorization` | An accepted `Start` or `Rollback` of the installed release under a current authorization `[c]`, through step 2 with its checks ahead of the send `[b]`, or RB-rollback step 2 for a `Rollback`. Behind an abandoned canary: the replacement's `Start` under a current authorization for that release, or a `Rollback` of another release id by RB-rollback step 2; a renewal of the installed release admits nothing. | W4-065, W4-066, W4-067, W2-014, W2-pre-003 |
| `moved` | Standing because the tick holds no record of the canary's shard: it clears by itself, do not abandon. An unreleased canary whose record moved: the `Abandon` of the canary by [6](#6-an-abandon) under its proof `[c]`, then another release id; until then the other release reads `busy`. A resumed action whose record moved: the `Abandon` of that action by [6](#6-an-abandon) under its proof `[c]`. With every listed shard of the color done: record the shard and its owner, escalate, and restart the shard by the `Start` of another release id through step 2 `[c]`. | W4-070, W4-069, W4-097, W2-dev-003 |
| `busy` | It clears by itself when the other action is released on its evidence. Which action holds the host reads from the gate's action list `[c]`. Where both actions resumed in place, step 7 holds no proof for an abandon of either: escalate. At the bound, name the host and each unreleased action that holds it, with each `entries.exit.status` `[c]`. | W4-073, W4-076, W4-077, W4-dev-003, W4-dev-004 |
| `inventory` | Read the report the loop holds of each zone host, fresh or stale, for an entry of a shard the directory omits whose `entries.volume_state` reads neither `retired` nor `deleted`, and read the attachments of each volume it names. Then escalate at once: this step only reads and escalates, and the way on is `{escalation_owner}`'s. See below. | W4-025, W4-029, W4-095 |

### `inventory`, behind the escalation

- In the escalation name the host, the shard, `entries.volume`, `entries.volume_state`, `entries.role` and
  `entries.serving` of each entry, each instance the attachment listing shows, and a naming host whose report
  no longer advances; where the read found no entry, say so, since that rules out no cause (W4-dev-005,
  W4-026, W4-027).
- A shard listed again while a wave is installed, in one order: first the stop by RB-emergency-stop and its
  step 4 account `[c]`, with the directory unchanged; then the directory change and the document that reads
  the amended `directory_version`; then the end of the controller's stop `[c]`; only then the `Start` through
  step 2 `[c]`, of the stopped release where no action stands abandoned and every re-listed shard's owner is a
  host of the installed color or of a color still to run, and of another release id otherwise (W4-079..082,
  W4-086). A re-listed shard on a host of a color recorded done: record the host and the shard, escalate, and
  restart it by the `Start` of another release id `[c]` (W4-087).
- The end of a volume's attachment: the detach is `{escalation_owner}`'s. Show its end by two reads kept as
  evidence. Read 1, the role, from each held report: it closes only where a report lists the volume and none
  lists it as a serving owner, and it stays open while the gate holds the volume's name and no held report
  lists the volume `[c]` (W4-032..036). Read 2, the volume's attachments from the instance listing (W4-037).
  No later tick's pair confirms the end: record that the gate's confirmation is unread, and the escalation
  stays open until `{escalation_owner}` closes it on the two reads or `{detach_wait}` passes (W4-039..041).
- The gate's names passed their bound: send no reopen until the read of every omitted shard's volumes exists,
  and escalate `[b]` (W4-020, W4-021).
- More omitted shards than the gate keeps, or an omitted member of a finished color: escalate both at once
  (W4-095). On a tick refused at the bound, read a command's decision, not the state `[c]` (W4-093).
- A shard that left the zone for good: [7](#7-a-shards-removal).
- With no wave installed, a handoff refused `inventory` starts again at RB-handoff step 1, and an admitted one
  waits for its retry `[c]` (W4-030, W4-pre-003, W4-pre-004).

## 3. `Admitting` and `Verifying`

[Step 3][s3], read-only. Read `gate` in `status.json` each tick, and each admitted host's report:
`entries.exit.status`, `entries.recovery`, the digest it reports (W3-001, W3-tp-001). Behind a `Start` the
state moves to `Admitting`, then `Verifying`, and the first admission is the canary (W2-inv-001). `Held`:
[2](#2-held). `Halted`: [1](#1-halted) (W3-dev-001, W3-dev-002). The rest of step 3 is the controller's:
[8](#8-ends-that-only-the-controller-reaches) lists the acts it leaves a person.

## 4. `Idle` or `Done`, before a `Start`

[Step 1][s1], read-only, then [step 2][s2]. A `Start` sent while `gate.state` reads `Idle` or `Done` stands
under step 1: the first `Start` of a release, and the `Start` of a later color of a finished wave (W2-pre-002).

1. Have in hand the release with the format set it lists for the target, its format comparison record, a
   planned rollback's record, and the two lists of builds `[b]` (W1-pre-001). The target proof is the zone and
   the color (W1-tp-001).
2. Read the format comparison record and the release descriptor `[b]`. A read is incomplete or the record does
   not match: stop with the current artifact in place and send no `Start` (W1-001, W1-002).
3. Record the rollout plan's answer on a planned rollback, and stop where it gives none `[b]`. Where it names
   one, check that rollback's release against its own record, and stop where that does not pass `[b]`
   (W1-004, W1-006..009).
4. Read the two lists `[b]`. The wave ends here where a list cannot be read, or where a build of a list
   declares writes of volume format 4, of shard record format 4 or of recovery block version `0x8005` outside
   the read range the target's set declares (W1-010..013, W1-015).
5. Read `status.json`: `holds`, `complete`, `client`, `gate` and the shard rows (W1-016). Expected: no hold,
   every source complete, `client` `Admitted`, no shard `ReplacementHeld`, `RetirementRequested` or blocked on
   a host hold, `gate.state` `Idle` or `Done`. One fails: do not start, and read again later (W1-inv-001,
   W1-dev-001, W1-retry-001).
6. In the descriptor find one distinct format set for the target and for each digest a fresh host reports
   `[b]` (W1-017).
7. Read the shard record of every shard row with `kestrike-record` and note its format, reach, attempt count
   and label (W1-019). List every `shard#` key of `{store_table}` to its last page and read each record's
   format; a listing that stops short, or a missing record under a census slot, counts as a record unread,
   and an absence that a consistent read and the census both show is recorded (W1-021..025). The wave ends
   here where a record or its format cannot be read (W1-030), or where a stored format lies outside the
   target's read range `[b]` (W1-020, W1-027).
8. Where the plan names a rollback release, apply RB-rollback step 1's three stops to that rollback's artifact
   `[b]` (W1-032).
9. A host that owns a shard of `Instance` or `Attached` reach: record the host and the shard row and escalate
   before the start (W1-dev-008). A retained format-4 shard record of single reach at attempt zero with a
   label: do not start, and escalate with the record (W1-dev-011).

Then the send, [step 2][s2]:

1. Ahead of every send: step 1's comparison record check for the release this send carries `[b]` (W2-001);
   the deployment against the deployment evidence of RB-activation step 11, and the repeated checks where it
   differs `[b]` (W2-002, W2-004, W2-005); step 1's two lists again with every stored shard record `[b]`
   (W2-006..008). An unread record withholds the send; record the `directory_version` and the shard list
   (W2-009, W2-010). A list changed at `Idle` or `Done`: back to step 1 `[b]` (W2-013).
2. The read counts only with the controller's evidence and hold; without the proofs the step names, do not
   send `[c]` `[b]` (W2-012, W2-055, W2-058). Record the hold's end (W2-066).
3. Last, the current deployment check again `[b]` (W2-074), with the controller's evidence that it holds through
   the deciding tick, or the send is withheld `[c]` (W2-075). Check the authorization: it names the zone
   and the wave's color, its target is the release's target, its `until_us` lies above the gate's clock, and
   the color order holds the color once `[c]` (W2-tp-001, W2-pre-005).
4. Queue the command only once every check has passed. The send is blocked `[c]` (W2-076, W2-077). Expected
   within two ticks: `Admitting`, then `Verifying` (W2-to-001, W2-inv-001).
5. The decision `[c]`. `Refused` with `digest` or `incompatible`: stop (W2-dev-001). With `busy`: release the
   other action on its evidence or by [6](#6-an-abandon), then send again behind the checks (W2-dev-003).
   With `halted`: [the resume](#the-resume) first (W2-dev-006). With `authorization`, `rebuilding`, `store` or
   `order`: correct the named input and send again behind the checks (W2-dev-009). The state does not move:
   read the decision before a resend, repeat the checks for each resend, one wave per zone (W2-dev-010,
   W2-retry-002).
6. A `Start` of another release id goes out only by the entries step 2's Precondition names: behind an
   abandoned canary, or behind a stop of the installed wave with RB-emergency-stop step 4's account of each
   abandoned action `[c]` (W2-pre-003, W2-pre-007, W2-pre-008).

## 5. A check ahead of a send fails while a wave is installed

[Step 2][s2]'s end, whatever state the wave reads. A check that cannot be completed counts as failed.

- Withhold the pending send and record the check and why it failed (W2-019).
- First, at once: stop the installed wave's dispatch by RB-emergency-stop step 1 `[c]`, and record each host
  the wave restarted toward the target (W2-020, W2-033). This step licenses no stop of actuation (W2-029).
- Second, at once and waiting for no readback: escalate with the failed check, the `until_us` last read, each
  command sent before the stop whose decision is unread and each restarted host, and report each unknown as
  unknown (W2-034).
- Third, hold the block (W2-036). While no readback shows the suspension the wave is not stopped: go on to no
  later step of RB-wave and to no step of RB-emergency-stop behind its step 1, send no `Abandon`, and take two
  reads alone from RB-emergency-stop step 2, the decision of each command sent before the stop and
  `observed_us` against `until_us` `[c]`, beside [3](#3-admitting-and-verifying)'s reads (W2-037). The bar
  stands whatever state the wave reads, `Halted` and `Done` included (W2-039).
- The block has one exit `[c]`: `observed_us` at or above the `until_us` of the authorization the gate holds,
  in a document of that authorization's run of the loop, with the decision of every earlier command read and
  the dispatch stop standing. While a decision is unread or the document's run is unproved, the block stands
  and the escalation stays open, also past the bound of the authorization's remaining life plus one tick
  (W2-040, W2-041, W2-to-002, W2-to-003).
- Behind the exit: record that the wave ran to its authorization's end, keep the escalation open, and go on
  in RB-emergency-stop from its step 2's abandons `[c]` (W2-042).
- Met at `Done`: send no rollout command and move no host (W2-045). Enter RB-emergency-stop for the installed
  release also where no host is in flight `[c]` (W2-047). The end is quiet only on a readback of the zone;
  where it cannot be shown, escalate `[c]` (W2-048). Record the read, the stop it met and each restarted
  host, keep the hold, and move no host of the color outside the gate (W2-049).

## 6. An abandon

[Step 7][s7], irreversible, two persons. The act is blocked `[c]`, and so is every read that names the action.

- **Only for one of four cases, each under its proof** `[c]`: an unreleased action whose host will not report
  again; a resumed action that holds the gate `Held` with `moved`; an unreleased canary whose shard record
  names another owner or another generation than the canary's; a retry that halted the gate `resumed-twice`.
  `{approver}` checked the target proof (W7-pre-001).
- The target proof `[c]`: the action's id in the gate's action list, and for an action its retry replaced the
  retry's operation id (W7-tp-001). Then one proof, read now:
  1. The host's instance reads terminated, or stopped with hibernation ruled out (W7-tp-003).
  2. For a resumed action under a `moved` hold: the owner's report names the action's operation id in
     `entries.exit.operation` with a status `resumed-*`, and under any other status do not abandon; then a
     shard-record read names another owner, generation or attempt counter than the action's, or for a transfer
     another standby than its target (W7-tp-005, W7-tp-007, W7-tp-008, W7-tp-009).
  3. For an unreleased canary whose record moved: a shard-record read names another owner or another
     generation than the canary's. An attempt counter that alone differs is no proof (W7-tp-010, W7-tp-011).
  4. For a retry under a `resumed-twice` halt: the owner's report names the retry's operation id with a status
     `resumed-*`, and under any other status do not abandon (W7-tp-012, W7-tp-013).
- For a transfer the proof also accounts for the transfer write: a shard-record read issued behind the
  proof's own reads names a tenure later than the action's, or the owner's report names the operation with
  `restarting-transfer-refused`. Each report read counts only from the former owner's entry at the action's
  tenure, and proof 1 counts for a transfer only with one of those reads. Where none shows the write
  committed, refused or fenced: do not abandon, escalate (W7-tp-014..016, W7-tp-018, W7-tp-019, W7-tp-021,
  W7-tp-022).
- A missing record or the `moved` label alone is no proof. Where no proof holds: do not abandon, escalate
  (W7-tp-023, W7-tp-024).
- The `Abandon` of that id `[c]`, blocked; for a resumed action under proof 2 it is blocked a second time,
  since the gate can admit the retry between the proof's read and the decision (W7-001, W7-003). Two ticks
  (W7-to-001). A lost reply: read the target proof again and, while it holds, send the `Abandon` of the same
  id again `[c]` (W7-retry-001).
- Behind an abandoned canary `[c]`: go forward only by a `Start` or a `Rollback` of another release id, the
  `Start` through step 2 and the `Rollback` through RB-rollback step 2 (W7-dev-001, W7-dev-002, W7-rf-001).
  Where the wave is halted, the replacement's `Start` goes behind the installed release's `Resume`, which
  goes out first and alone; a `Rollback` of another release id waits for no `Resume` (W7-dev-003,
  W7-dev-004). At `Held` with `authorization` the replacement's `Start` stands under step 4's precondition
  (W7-dev-005).

## 7. A shard's removal

[Step 8][s8], irreversible, two persons. The act is blocked `[c]`.

- Before it: the shard left the zone for good and `{escalation_owner}` recorded the change (W8-pre-001); the
  gate's list of kept owners names the shard `[c]`, or step 4 read `Held` with `inventory` over it
  (W8-pre-002); no action of the gate stands unreleased on the shard, so settle or abandon it first `[q]`
  (W8-pre-003); `{approver}` checked the target proof (W8-pre-004). A shard the directory will list again
  takes [2](#2-held)'s route and no removal (W8-pre-005).
- Three reads, made now by `{oncall}` and again by `{approver}` (W8-tp-001). One: the `directory_version` of
  the latest `status.json`, whose `shards` hold no row of the shard, read twice a tick apart (W8-tp-002).
  Two: every listed host holds a fresh report and none holds an entry of the shard whose
  `entries.volume_state` reads neither `retired` nor `deleted` (W8-tp-004), and the volume listing shows no
  volume of the shard attached to a listed host's instance `[b]` (W8-tp-005). Three, for each host the
  directory reads retired: the report check on its last held report, and the instance check, which is the
  operator's for every retired host (W8-tp-007..009, W8-tp-011).
- The `Removed` with the `directory_version` of read one `[c]` (W8-001). Its decision `[c]` (W8-to-001):
  `unknown`: read one again and make a new record under the version read, never resend the earlier command
  (W8-dev-001, W8-dev-002). `stale`: repeat the three reads once every listed host holds a fresh report
  (W8-dev-003). `inventory`: where a listed host's fresh report lists the volume as able to hold a role, send
  no removal and escalate; where the name is kept from a retired host's report or an earlier tick, repeat the
  reads once a fresh report reads the volume `retired` or `deleted`; where no listed host reports the volume,
  the way on is blocked, so escalate `[b]`; where the names passed their bound, escalate and repeat the reads
  on the gate that replaces this one (W8-dev-004..008). `busy`: settle or abandon the action by
  [6](#6-an-abandon), then repeat the reads (W8-dev-009). `rebuilding`: wait for the rebuild (W8-dev-010).
- Behind a lost reply read the list of kept owners before any resend `[c]` (W8-retry-001).

## 8. Ends that only the controller reaches

[Step 3][s3]. The tree ships no controller, and a person cannot see these ends in `status.json`. Each is
`[c]`.

- Ahead of each move of a host outside the gate: step 1's two lists and every shard row's record again, the
  `directory_version` and shard list recorded, four more preconditions in order, and last the reading that
  the host still owns no shard (W3-006, W3-008, W3-009, W3-010, W3-016, W3-026).
- A move's read meets a stop, or a move ends at a failed check, also at `Done`: keep the hold, stop the
  wave's dispatch by RB-emergency-stop step 1, escalate at once and record; then the block of
  [5](#5-a-check-ahead-of-a-send-fails-while-a-wave-is-installed) to its one exit (W3-014, W3-018, W3-020,
  W3-021).
- A host kept in place past the timeout, a `HostMove` refused for one progress bound, or an accepted move
  never shown current: record the move as withheld or the rollout as partial, and escalate (W3-024, W3-036,
  W3-043). Where the restart's beginning cannot be established: record the host and escalate (W3-067).
- A host of a color recorded done that gained a shard: record the host and the shard and escalate (W3-072).
  `{escalation_owner}`'s other path is a handoff by RB-handoff onto a standby on the target; read the admitted
  action's target, and where it is another standby, or the handoff ends with no transfer, the path ends and
  is recorded (W3-080, W3-082, W3-083).
- A lost gate: record the lost halt and escalate; record the lost gate's last published state, and the
  successor's phase stays closed (W3-093, W3-103). A counted reading of `Halted` ahead of a reopen: record
  the halt and escalate (W3-156). A loop that refuses the open: record the refusal and refer the loop's
  configuration to `{escalation_owner}` (W3-171).

## 9. Evidence

Keep what each step's Evidence field names: W1-ev-001..003, W2-ev-001..004, W3-ev-001..010 `[c]`,
W4-ev-001..003, W5-ev-001, W6-ev-001..002, W7-ev-001..007, W8-ev-001.

[s1]: ../../runbooks/failover/RB-wave.md#step-1-check-the-zone-before-the-wave
[s2]: ../../runbooks/failover/RB-wave.md#step-2-start-the-wave
[s3]: ../../runbooks/failover/RB-wave.md#step-3-watch-the-wave
[s4]: ../../runbooks/failover/RB-wave.md#step-4-a-held-wave
[s5]: ../../runbooks/failover/RB-wave.md#step-5-a-halted-wave
[s6]: ../../runbooks/failover/RB-wave.md#step-6-resume
[s7]: ../../runbooks/failover/RB-wave.md#step-7-abandon-an-action-that-will-not-produce-evidence
[s8]: ../../runbooks/failover/RB-wave.md#step-8-record-a-shards-removal-from-the-zone
