# A wave, for the person on call: each act of RB-wave by what `status.json` shows

A prototype of the outside seat `outside-use-rollout`. It changes nothing in
[RB-wave](../../runbooks/failover/RB-wave.md) and states no rule of its own. Each line gives an act that a
step of RB-wave gives its reader, under the state and reason that `gate` in `status.json` shows, and the step
linked at each heading holds the rule, the code's behavior and the controller's part. Where this page and the
runbook differ, the runbook is right. RB-wave's header rows (Global abort, Required access, Decision authority)
stand as they are and are not repeated here.

**The words between double quotes are RB-wave's own**, cut from the sentence whose id stands on the same line,
with a link read as its text. Everything outside the quotes joins them and names where to go. A check
compares each quoted span with its sentence, so a quoted act cannot drift from the runbook unseen.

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
| any state, and a `Start` is due | [4](#4-before-a-start) |
| any state, and a check ahead of a send failed while a wave is installed | [5](#5-a-check-ahead-of-a-send-fails-while-a-wave-is-installed) |

## 1. `Halted`

[Step 5][s5], then [step 6][s6]. The precondition is "`gate.state` `Halted` (`wave-halted` pages)" and the
target proof "`gate.reason`" (W5-pre-001, W5-tp-001, W3-dev-002): "read the reason" (W5-001).

| `gate.reason` | The act | Ids |
| --- | --- | --- |
| `restart-refused` | "open RB-blocker for the host". The reason "also names a retirement request or a hold on the shard of a restart that read basic evidence and not yet full evidence, and a held restart on the shard of a watched action, a handoff's outgoing owner included: open RB-unknown-write". To find the hold, "read the owner's host report entry of each watched action's shard". "Where that entry reads `entries.phase` held with `entries.recovery.store` `refused`, check `bump` and next `hold`, the restart holds on a bump that was not sent", and "its procedure is the store hold in the place of RB-unknown-write". Then the resume below. | W5-001, W5-002, W5-004 |
| `withdrawal` | No act in the text: step 5 names the reason alone. The resume below holds step 6's precondition and its roll-forward. | W5-004 |
| `load-damage` | No act in the text: step 5 names the reason alone. The resume below holds step 6's precondition and its roll-forward. | W5-004 |
| `takeover` | "escalate". One case has a procedure: "a handoff's target holds the shard by a takeover: RB-handoff step 4's Deviation". | W5-004 |
| `replacement-held` | "RB-correlated-hold". "Where that write did not commit and the other volume recovered, the row still reads `Replacing` and the receipt `held: false`: RB-correlated-hold step 2 then stops with nothing to release, and step 6 applies once no row reads `ReplacementHeld` and no other volume of the zone reads impaired or lost". | W5-004, W5-005 |
| `store-regression` | "the store guide `RB-route-store`". Then the resume below. | W5-005 |
| `digest` | No act in the text: step 5 names the reason alone. The resume below holds step 6's precondition and its roll-forward. | W5-005 |
| `incompatible` | No act in the text: step 5 names the reason alone. The resume below holds step 6's precondition and its roll-forward. | W5-005 |
| `progress-unverified` | "for every `progress-unverified`, read the reports and the attachment listings as step 4 reads them for `inventory` and escalate each entry found at once as step 4 escalates it; the read neither shows nor rules out a withheld delivery, and a found entry releases no action of the halted gate". The gate's "readback of that verdict is `TBD - BLOCKS EXECUTION`" `[b]`. Also "for every `progress-unverified` read `Gate::host_moves` as well" `[q]`. Then the resume below, whose precondition asks that the halting action "reads verified or was abandoned", or the abandon of [6](#6-an-abandon) under its proof. Where the action neither reads verified nor fits a proof, as for a copy that its owner refused, the text has no act that ends the halt: step 7 ends at "Where no proof holds, do not abandon: escalate to `{escalation_owner}`". | W5-005, W6-pre-001, W7-tp-024 |
| `resumed-twice` | Step 5 names the reason alone. Step 6's Deviation: "abandon the retry by step 7 under its `resumed-twice` proof, then roll back" `[c]`. For a handoff's retry "no release is at fault and no rollback follows": "Its case ends at the abandon of the retry by step 7 and an approved `Resume` after it". | W5-005, W6-dev-003, W6-dev-004, W6-dev-005 |

On a tick that the gate refuses at the bound of its kept owners, "a `Resume` reads `Refused` with `inventory`
and leaves the halt: read the command's decision, not the state, and clear the bound first" `[c]` (W4-093).

### The resume

[Step 6][s6], two persons.

- **Only behind a repaired cause** `[c]`: "step 5's cause is repaired, so the halt does not latch again in the
  same tick: an unreleased action that halted the gate reads verified or was abandoned; a restart that halted
  it after its basic evidence shows its fault cleared or reads full evidence (an `Abandon` does not release
  it)", the checks and reads below pass, and "`{approver}` agrees" (W6-pre-001). The target proof:
  "`gate.state` `Halted` with the reason step 5 diagnosed, read now" (W6-tp-001).
- The roll-forward of step 6 is "RB-rollback" (W6-rf-001). "Where the installed release's fault stands, a
  `Resume` latches again in its own tick: repair the cause first (step 5) or roll back" (W2-dev-008).
- "A `Resume` behind a halt with no wave installed takes neither those two checks nor that read nor that
  stop" (W6-017). With a wave installed, "apply step 1's format comparison record check and the current
  deployment check of step 2's Action to the installed release" `[b]` (W6-001). "Where either check fails or
  cannot be completed, send no `Resume`, leave the halt latched, move no host of the color outside the gate
  and escalate to `{escalation_owner}`" (W6-002). "The read below and the stop it can call for are made in
  both cases" (W6-003).
- "Then, before the `Resume`, where a wave is installed, read step 1's two lists again and apply its stops to
  the installed release's target" `[b]` (W6-005), with "the read of every shard row's shard record and step
  1's stored-format stop for the same target" `[b]` (W6-006, W6-011). "Record the `directory_version` and the
  shard list of the shard record read" (W6-007). The read "counts only while the hold of step 2's action is
  shown to stand" `[c]` (W6-004, W6-009).
- "Where a list cannot be read or a stop holds, send no `Resume`, leave the halt latched and escalate to
  `{escalation_owner}`" (W6-010). "The stop below applies in two cases and in no other: that read could not
  read a list or met a stop, or an abandoned restart of the installed wave holds none of the proofs of
  RB-emergency-stop step 4" (W6-012). "In either case send no `Resume` and, with the halt left latched, stop
  the installed wave by RB-emergency-stop" `[c]`, "and record each host the wave restarted toward the target"
  (W6-013). Otherwise "the stop does not apply" (W6-014).
- "The current deployment check is then made again last" `[b]`: "where it fails or its evidence cannot be
  shown, send no `Resume`, leave the halt latched, move no host of the color outside the gate and escalate to
  `{escalation_owner}`" (W6-015).
- "Behind that check the `Resume` goes out alone, with no `Start` of another release id in its batch" `[c]`
  (W6-016, W2-dev-007). "The send: `TBD - BLOCKS EXECUTION`" (W6-018). The timeout is "two ticks" (W6-to-001).
- "the gate reads `Halted` again with the same reason: the cause still stands; return to step 5"
  (W6-dev-001). "a lost reply: do not resend" (W6-retry-001). "If the original `Resume` applied and
  `gate.state` reads `Halted` again, even with the same reason, it is a new halt: return to step 5 for a new
  diagnosis and approval" (W6-retry-002).
- For a `Start` under a halt: "a `Start` is refused while a halt is latched; clear it by step 6 and send the
  `Start` behind the decision of that `Resume`" `[c]` (W2-dev-006).

## 2. `Held`

[Step 4][s4], read-only. The precondition is "`gate.state` `Held`" and the target proof "`gate.reason`"
(W4-pre-001, W4-tp-001, W3-dev-001): "read the reason" (W4-001). For every reason:

- "None of these calls for `Resume`" (W4-063).
- "Whenever a wave admits nothing, read `Gate::host_moves`, whatever reason stands" `[q]` (W4-007).
- The timeout is "`{wave_hold_alarm_us}`", and "the hold outlasts the bound: escalate" (W4-to-001, W4-dev-001).

| `gate.reason` | The act | Ids |
| --- | --- | --- |
| `enrolling`, `standby-in-flight`, `owner-in-flight`, `stale`, `headroom`, `placement`, `owner-not-serving`, `hosts`, `resumed` | Wait: these "clear by themselves once their input clears". | W4-002 |
| `roll` | Wait: it is one of those that "clear by themselves once their input clears". At the bound: "For `roll`, name in the escalation the owner whose entry reads the flag, with what the `handoff-due` row read on it". | W4-002, W4-dev-002 |
| `no-standby` | Wait, as above. But "A `no-standby` for a host that owns a shard of `Instance` or `Attached` reach has no input that clears: step 1's Deviation names the act", which is "Record the host and the shard row and escalate to `{escalation_owner}`". | W4-002, W4-009, W1-dev-008 |
| `store` | Wait, as above, and "fix the input by its own runbook (RB-store-degraded, RB-control-plane)". Beside a standing move outside the gate: "That hold ends at the `HostMoved` of each standing move (step 3); where the controller cannot send it, as for a move that a successor's rebuild restored, record the hosts under a move and escalate to `{escalation_owner}`" `[c]`. | W4-002, W4-064, W4-004 |
| `control-plane` | Wait, as above, and "fix the input by its own runbook (RB-store-degraded, RB-control-plane)". | W4-002, W4-064 |
| `rebuilding` | "`rebuilding` from warm-up or a host with no report" is one of those that "clear by themselves once their input clears". "`rebuilding` from a gate that has not yet taken the controller's action log (after `open_deploy` or a refused rebuild) clears only when `ZoneLoop::rebuild_deploy` succeeds; refer it to the controller's owner". | W4-002, W4-062 |
| `authorization` | It clears only at "an accepted `Start` or `Rollback` of the installed release for the wave's color or a later one, or of another release id once no unreleased action of another release stands" `[c]`. "Each such send goes through step 2, or for a `Rollback` through RB-rollback step 2" `[b]`. "Behind an abandoned canary the way forward is the replacement's `Start` under a current authorization for that release, through step 2, or a `Rollback` of another release id, which RB-rollback step 2 alone governs; a renewal of the installed release admits nothing". And "a repeat of the installed release and authorization, read `Accepted` and leave the installed authorization, so the hold stays". | W4-065, W4-066, W4-067, W4-068, W2-014, W2-pre-003 |
| `moved` | "A `moved` that stands because the tick holds no record of the canary's shard clears by itself once a tick holds the record again: step 7's proof 3 fails for it, so do not abandon". Otherwise "`moved` clears when another release id replaces the canary's release, after an `Abandon` of the canary when it is still unreleased (step 7; until then the gate refuses the other release `busy`), or, for a resumed action whose record moved, by an `Abandon` of that action (step 7)" `[c]`: each abandon by [6](#6-an-abandon) under its proof. With every listed shard of the color done: "record the shard and its owner, escalate, and restart the shard by the `Start` of another release id through step 2" `[c]`. | W4-070, W4-069, W4-097, W2-dev-003 |
| `busy` | "It clears by itself when that other action is released on its evidence". "Which action holds the host, and so which of the two cases stands, reads from the gate's action list (its readback: `TBD - BLOCKS EXECUTION`)" `[c]`. Where both resumed in place: "Step 7 holds no proof for an abandon of either: escalate". At the bound: "For `busy`, name the host and each unreleased action that holds it" `[c]`, and "the escalation then says when that timeout ends". | W4-073, W4-076, W4-077, W4-dev-003, W4-dev-004 |
| `inventory` | "Read the report the loop holds of each of the zone's hosts, fresh or stale, a host the directory retired included, for an entry whose `entries.shard` the directory's shard list lacks and whose `entries.volume_state` reads neither `retired` nor `deleted`, and read the attachments of each volume such an entry names". Then: "This step only reads and escalates, at once for `inventory`", and "the way on is `{escalation_owner}`'s". See below. | W4-025, W4-029 |

### `inventory`, behind the escalation

- In the escalation: "For `inventory`, name the host, the shard, `entries.volume`, `entries.volume_state`,
  `entries.role` and `entries.serving` of each entry the read found" and "where the read found no entry, say
  so" (W4-dev-005). A report that no longer advances: "name that host in the escalation" (W4-026). "a read
  that finds no such entry rules out none of the second, third and fourth causes, and the escalation then
  records `inventory` with no entry found" (W4-027).
- A shard listed again while a wave is installed, in one order. "First the stop by RB-emergency-stop and that
  runbook's step 4 account of each action abandoned in the zone, with the zone's dispatch stopped and the
  directory unchanged until the account is whole" `[c]`. "Then the directory change, and the document that
  reads the amended `directory_version`". "Then the end of the controller's stop" `[c]`. "Only then the
  `Start`, through step 2" `[c]`: "of the stopped release where no action stands abandoned in the zone and
  every re-listed shard's owner is a host of the installed color or of a color the release has yet to run,
  and of another release id otherwise" (W4-079..082, W4-086). A re-listed shard on a host of a color recorded
  done: "record the host and the shard and escalate, as step 3 states for a host that gained a shard behind
  `Done`, and restart it by the `Start` of another release id" `[c]` (W4-087).
- The end of a volume's attachment: "The detach is `{escalation_owner}`'s act, by a procedure of its own, and
  this step shows its end by two reads, each kept as evidence" (W4-032). "Read 1, the role: read the report
  the loop holds of each zone host, fresh or stale, a host the directory retired included" (W4-033). "Read 1
  closes only where one of those reports lists the volume and none lists it with `entries.role` `owner` and
  `entries.serving` `serving`" (W4-034). "Read 1 does not close while the gate holds the volume's name and no
  held report lists the volume" `[c]`, and "The escalation then records read 1 as open, and the detach route
  stays closed for that volume" (W4-035, W4-036). "Read 2, the control plane" is the volume's `Attachments`
  list from the instance listing (W4-037). "Until that readback exists no tick confirms the end for this
  host" (W4-039). "Record with reads 1 and 2 that the gate's confirmation is unread; the escalation stays open
  until `{escalation_owner}` closes it on those two reads" (W4-040). "The bound is `{detach_wait}`" (W4-041).
- The gate's names past their bound: "until that read exists, send no reopen behind this cause and escalate"
  `[b]` (W4-020), and "until it exists, read every shard the directory omitted on any tick of the old gate"
  `[b]` (W4-021).
- The two further causes, an omitted member of a finished color and more omitted recorded owners than the
  gate keeps: "Escalate both at once, as above" (W4-095). On a tick refused at that bound, "read the command's
  decision, not the state, and clear the bound first" `[c]` (W4-093).
- A shard that left the zone for good: [7](#7-a-shards-removal).
- With no wave installed, a refused handoff "starts again at RB-handoff step 1 under a fresh lock and target
  proof", and an admitted one whose retry the gate refuses "starts nothing again" `[c]` (W4-030, W4-pre-003,
  W4-pre-004).

## 3. `Admitting` and `Verifying`

[Step 3][s3], read-only. "read `gate` in `status.json`, or `zones.gate.state` and `zones.gate.reason` in the
sealed status, each tick, and each admitted host's report: `entries.exit.status`, `entries.recovery`, the
digest it reports" (W3-001); the target proof is "the zone's `gate`" (W3-tp-001). Behind a `Start`,
"`gate.state` moves to `Admitting`, then `Verifying`; the first admission is the canary" (W2-inv-001).
`Held`: [2](#2-held). `Halted`: [1](#1-halted) (W3-dev-001, W3-dev-002). A `Start` that is due waits:
[4](#4-before-a-start) asks "`gate.state` `Idle` or `Done`" ahead of it (W1-inv-001). The rest of step 3 is
the controller's, and [8](#8-ends-that-only-the-controller-reaches) lists the acts it leaves a person.

## 4. Before a `Start`

[Step 1][s1], read-only, then [step 2][s2]. "For a `Start` sent while `gate.state` reads `Idle` or `Done`,
step 1: the first `Start` of a release, and a `Start` for a later color of a finished wave" (W2-pre-002).
Step 1's invariant is "no hold, every source complete, `client` `Admitted`, no shard `ReplacementHeld`,
`RetirementRequested` or blocked on a host hold, `gate.state` `Idle` or `Done`", and "any of these fails: do
not start" (W1-inv-001, W1-dev-001). So while `gate.state` reads anything else, no `Start` goes out under
step 1: "read again later" (W1-retry-001).

1. In hand `[b]`: "a release to deploy and the format set it lists for the target", its format comparison
   record, a planned rollback's record, and the two lists of builds (W1-pre-001). The target proof is "the
   zone `{zone_name}` and the color" (W1-tp-001).
2. "first read the format comparison record and the release descriptor: `TBD - BLOCKS EXECUTION`" `[b]`
   (W1-001). "If either read is incomplete or unavailable, if the record does not match the release id,
   target digest and whole format list entry by entry, or if the record does not show that every listed set
   matched its artifact in every format family, stop with the current artifact in place and send no `Start`"
   (W1-002).
3. "Record the plan's answer either way, and where the plan gives none or cannot be read, stop the same way"
   `[b]` (W1-004). "Where it names one, make the same check of that rollback's release against its own format
   comparison record" `[b]` (W1-006..008). "Where that record is missing or does not pass, one of those sets
   is missing or a family fails in either direction, stop the same way" (W1-009).
4. "Then read the two lists of the precondition" `[b]` (W1-010). "Where either list cannot be read, the wave
   ends here with the current artifact in place and no start sent" (W1-011). Where a build of a list declares
   writes of volume format 4, of shard record format 4 or of recovery block version `0x8005` outside the read
   range the target's set declares, "the wave ends here the same way" (W1-012, W1-013, W1-015).
5. Read `status.json`: "`holds`, `complete`, `client`, `gate`, and the shard rows" (W1-016), against the
   invariant above.
6. "In the descriptor checked above, find one distinct format set for the target and for each digest a fresh
   host of the zone reports" `[b]` (W1-017).
7. "Read the shard record of every shard row before the start", and "note each record's format, reach,
   attempt count and label" (W1-019). "list every `shard#` key of the table to its last page" (W1-021). "A
   listing that fails or stops short of its last page counts as a record that cannot be read" (W1-022). An
   absence that a consistent read and the census both show: "record that absence" (W1-023). "a missing record
   under a census slot and a census that cannot be read count as a record that cannot be read" (W1-024); the
   census slot reads from "`kestrike-record 'standbys#<zone>'`" (W1-025). "Where a shard record or its format
   cannot be read, the wave ends here the same way" (W1-030). Where a stored format lies outside the read
   range the target's set declares, the wave ends here as well `[b]` (W1-020, W1-027).
8. "Where the rollout plan names a rollback release, apply RB-rollback step 1's two history-list stops and
   its stop on retained shard format 4 to that rollback's artifact as well" `[b]` (W1-032).
9. For a host that owns a shard of `Instance` or `Attached` reach: "Record the host and the shard row and
   escalate to `{escalation_owner}` before the start" (W1-dev-008). "A retained format-4 shard record of single
   reach at attempt zero that carries a pending or committed label: do not start, and escalate to
   `{escalation_owner}` with the record" (W1-dev-011).

Where a wave of the release is installed, as at `Done` ahead of a later color, a stop of step 1 does not end
there: "each end it gives on the record, on its two lists or on a retained shard record is taken by step 2's
end, whose rule for that wave applies first" (W1-038), and that end is
[5](#5-a-check-ahead-of-a-send-fails-while-a-wave-is-installed).

Then the send, [step 2][s2]:

1. "before any send, apply step 1's format comparison record check to the release this send carries" `[b]`
   (W2-001). "Confirm that the current deployment revision, listed hosts, reported digests, process builds,
   the build each supervisor would start, the build of this zone's reconciler service and each reconciler
   executable its deployment can start match the deployment evidence of RB-activation step 11" `[b]`, and
   repeat the checks where they differ (W2-002, W2-004). "If either check fails or cannot be completed, take
   the end below" (W2-005), which is [5](#5-a-check-ahead-of-a-send-fails-while-a-wave-is-installed) where a
   wave is installed.
2. "Then, before each send of a `Start`, the first included, read step 1's two lists again and apply its
   stops on those lists" `[b]` (W2-006, W2-007). "read again the shard record of every shard row of the
   current directory and apply step 1's stored-format stop to the target of the release this send carries"
   `[b]` (W2-008). "A record that cannot be read, or a shard row that read did not reach, withholds the send"
   (W2-009). "Record the `directory_version` and the shard list of the shard record read" (W2-010). "Where a
   list changed and `gate.state` reads `Idle` or `Done`, return to step 1" `[b]` (W2-013).
3. "Where that evidence cannot be shown, withhold the send and take the end below" `[c]` (W2-012). Two proofs
   are blocked, and for each "without it, do not send" `[b]` (W2-055, W2-058). "Record that end" of the
   controller's hold (W2-066).
4. "Last, behind the reads of the two lists and any return to step 1, make the current deployment check again
   for the command about to be sent" `[b]` (W2-074). "Where the controller's evidence that the checked
   deployment holds through the tick that decides the command cannot be shown, withhold the send and take
   this step's end" `[c]` (W2-075).
5. The target proof `[c]`: "the authorization names `{zone_name}` and the wave's color, its target is the
   release's target digest, its `until_us` lies above the gate's clock, on which the controller mints it, and
   the release's color order holds that color and names each color once" (W2-tp-001, W2-pre-005).
6. "Queue a command only once every check of this Action has passed" `[c]` (W2-076). "The send: `TBD - BLOCKS
   EXECUTION`" (W2-077). The timeout is "two ticks" (W2-to-001), and the expected reading
   [3](#3-admitting-and-verifying)'s.
7. The decision `[c]`. "the command's decision reads `Refused` with `digest` or `incompatible`: the release
   is refused before any restart; stop" (W2-dev-001). With `busy`: "release it on its evidence or by step 7,
   then send again behind the action's read of the two lists and its other pre-send checks" (W2-dev-003).
   With `halted`: [the resume](#the-resume) first. With `authorization`, "`rebuilding`, `store` or `order`: correct the named
   input and send again behind the Action's pre-send checks" (W2-dev-009). "The state does not move: read the
   command's decision before a resend" (W2-dev-010). "Repeat the pre-send checks for each `Start` sent again;
   one wave per zone" (W2-retry-002).
8. A `Start` of another release id goes out only by the entries step 2's Precondition names `[c]`: behind an
   abandoned canary, or "behind that step's account of each action abandoned in the zone" where
   RB-emergency-stop step 4 governs it, or "behind step 4's stop where no action stands abandoned and a
   re-listed shard's owner is a host of a color the stopped release recorded done" (W2-pre-003, W2-pre-007,
   W2-pre-008).

## 5. A check ahead of a send fails while a wave is installed

[Step 2][s2]'s end, whatever state the wave reads. A check that cannot be completed counts as failed. A stop
of step 1 under an installed wave comes here too: "this step's end applies with its rule for that wave, ahead
of step 1's own end, which stops no wave" (W2-018).

- "If a pre-send check fails, withhold the pending send and take this end: record the check and why it
  failed" (W2-019).
- "stop its dispatch at once by step 1 of RB-emergency-stop, and record each host it restarted toward the
  target" `[c]` (W2-020). "First, run RB-emergency-stop's step 1 at once, under its own precondition and
  approval" `[c]` (W2-033). "this step licenses no stop of actuation" (W2-029).
- "Second, escalate to `{escalation_owner}` at once, waiting for no readback of that step and for no read
  below, with the failed check, the `until_us` last read, each command sent before the stop whose decision is
  unread and each host the wave restarted, and report each unknown as unknown" (W2-034).
- "Third, hold the block" (W2-036). "go on to no later step of this runbook and to no step of
  RB-emergency-stop behind its step 1, send no `Abandon`, and take from RB-emergency-stop's step 2 two reads
  alone, of the decision of each command sent before the stop and of `observed_us` against `until_us`" `[c]`
  (W2-037). "That bar stands to the exit below whatever state the wave reads, a `Halted` or a `Done` included"
  (W2-039).
- "The block has one exit: RB-emergency-stop's step 2 reads `observed_us` at or above the `until_us` of the
  authorization the gate holds, in a document of that authorization's run of the loop" `[b]`, "with the
  decision of every command sent before the stop read and the dispatch stop standing" `[c]` (W2-040). "while
  a decision is unread or the document's run is unproved the exit is not shown, the block stands and the
  escalation stays open" (W2-041). The bound is "the remaining life of the authorization the gate holds plus
  one tick", and "where the reading is not had by then" the block stands (W2-to-002, W2-to-003).
- Behind the exit: "record that it ran to its authorization's end and was not suspended", "keep the
  escalation open, and go on in RB-emergency-stop from its step 2's abandons to its end" `[c]` (W2-042).
- "Where that end is met with the installed wave at `Done`, as on a return ahead of a later color, send no
  rollout command and move no host" (W2-045). "So enter RB-emergency-stop for the installed release also where
  no host is in flight" `[c]` (W2-047). "that readback is `TBD - BLOCKS EXECUTION`, and where it cannot be
  shown the procedure is not ended and the operator escalates" `[c]` (W2-048). "In either case record the
  read, the stop it met and each host the wave restarted toward the target, keep the hold below to its end,
  and move no host of the color outside the gate" (W2-049).

## 6. An abandon

[Step 7][s7], irreversible, two persons. The act is blocked `[c]`, and so is every read that names the action.

- **Only for one of four cases, each under its proof** `[c]`: "an unreleased action whose host will not report
  again; or a resumed action that holds the gate `Held` with `moved`; or an unreleased canary whose shard
  record names another owner or another generation than the canary's", "or a retry that halted the gate
  `resumed-twice`; `{approver}` checked the target proof" (W7-pre-001).
- The target proof `[c]`: "the action's id in the gate's action list (its readback: `TBD - BLOCKS EXECUTION`);
  for an action its retry replaced, the `Abandon` releases the retry, so the proof names the retry's operation
  id" (W7-tp-001). Then one proof, read now:
  1. "The host's instance reads terminated, or stopped with hibernation ruled out" (W7-tp-003).
  2. For a resumed action under a `moved` hold, the owner's report "names the action's operation id in
     `entries.exit.operation` with a status `resumed-*`" (W7-tp-005). "Under any other status, or a report
     that does not name the operation, the proof fails: do not abandon" (W7-tp-007). Then a shard-record read
     "names another owner, generation or attempt counter than the action's, or, for a transfer, another
     standby than its target" (W7-tp-008). "A record at the action's own `(owner, g, E)` that names another
     standby is a proof only together with the report read" (W7-tp-009).
  3. For an unreleased canary whose record moved, a shard-record read "names another owner or another
     generation than the canary's" (W7-tp-010). "An attempt counter that alone differs is no proof"
     (W7-tp-011).
  4. For a retry under a `resumed-twice` halt, the owner's report "names the retry's operation id in
     `entries.exit.operation` with a status `resumed-*`" (W7-tp-012). "Under any other status, or a report
     that does not name the retry, the proof fails: do not abandon" (W7-tp-013).
- "For a transfer, the proof also accounts for the transfer write its former owner may have submitted"
  (W7-tp-014). "Before the abandon, show that write committed, refused or fenced" by a later shard-record
  read (W7-tp-015); "A record at or below the action's tenure is no proof" (W7-tp-016). "Or the owner's
  report names the transfer's operation id in `entries.exit.operation` with `restarting-transfer-refused`"
  (W7-tp-018). Each report read "counts only from the former owner's entry for the action's shard whose
  `entries.tenure` stands at the action's tenure" (W7-tp-019). "Proof 1 shows nothing of such a write: for a
  transfer it counts only together with one of those reads" (W7-tp-021). "Where none shows the write
  committed, refused or fenced, do not abandon: escalate to `{escalation_owner}`" (W7-tp-022).
- "A missing record or the `moved` label alone is no proof" (W7-tp-023). "Where no proof holds, do not
  abandon: escalate to `{escalation_owner}`" (W7-tp-024).
- The `Abandon` of that id `[c]`: "`TBD - BLOCKS EXECUTION`" (W7-001). "An `Abandon` of a resumed action under
  proof 2, and its lost-reply resend, is also `TBD - BLOCKS EXECUTION`" (W7-003). The timeout is "two ticks"
  (W7-to-001). "a lost reply: read the target proof again and, while it holds, send the `Abandon` of the same
  id again" `[c]` (W7-retry-001).
- Behind it `[c]`: "the canary was abandoned: go forward only by a `Start` or `Rollback` of another release
  id" (W7-dev-001, W7-rf-001). "Send that `Start` through step 2 and that `Rollback` through RB-rollback step
  2" (W7-dev-002). "Where the wave is halted, the replacement's `Start` goes behind the installed release's
  `Resume`, which goes out first and alone" (W7-dev-003). "A `Rollback` of another release id waits for no
  `Resume`" (W7-dev-004). "Where the wave reads `Held` with `authorization`, the replacement's `Start` stands
  under step 4's precondition" (W7-dev-005).

## 7. A shard's removal

[Step 8][s8], irreversible, two persons. The act is blocked `[c]`.

- Before it: "the shard left the zone for good and the directory omits it: `{escalation_owner}` recorded the
  change that removed it" (W8-pre-001). "The gate's list of kept owners names the shard (`Gate::kept`; its
  readback is `TBD - BLOCKS EXECUTION`), or step 4 read `Held` with `inventory` over it" `[c]` (W8-pre-002).
  "No action of the gate stands unreleased on the shard: settle or abandon it first (step 7)" `[q]`
  (W8-pre-003). "`{approver}` checked the target proof" (W8-pre-004). "A shard the directory will list again
  takes step 4's route and no removal" (W8-pre-005).
- "three reads, made now by `{oncall}` and again by `{approver}`" (W8-tp-001). One: the `directory_version`
  of the latest `status.json`, "whose `shards` hold no row of the shard, read twice a tick apart with the
  same version" (W8-tp-002). Two: every listed host holds a fresh report, "and no report holds an entry of
  the shard whose `entries.volume_state` reads neither `retired` nor `deleted`" (W8-tp-004), and "the volume
  listing shows no volume of the shard attached to any listed host's instance" `[b]` (W8-tp-005). Three:
  "For each host the directory reads retired, two checks, and both hold" (W8-tp-007). "The report check: the
  last report the loop holds for that host holds no such entry, or for each such entry a listed host's fresh
  report reads that entry's volume `retired` or `deleted` under the shard" (W8-tp-008). "The instance check:
  the retired host's instance reads terminated, as step 7's proof 1 reads it, or the volume listing shows no
  volume of the shard attached to the retired host's instance" (W8-tp-009). "So the instance check is the
  operator's for every retired host" (W8-tp-011).
- The `Removed` `[c]`: "`TBD - BLOCKS EXECUTION`" (W8-001). The timeout is "the decision of the tick that
  takes the command" `[c]` (W8-to-001).
- The decision `[c]`. "`unknown`: the directory stands at another version or lists the shard" (W8-dev-001):
  "Read proof 1 again and make a new record under the version read; never resend the earlier command"
  (W8-dev-002). "`stale`: a listed host holds no fresh report; repeat the three reads once it does"
  (W8-dev-003). "`inventory`: the gate holds a name of a volume of the shard, or its names passed their
  bound" (W8-dev-004). "In a listed host's fresh report that lists the volume as able to hold a role the
  shard has not left the zone: send no removal and escalate to `{escalation_owner}`" (W8-dev-005). A name
  from a retired host's last report or an earlier tick: "repeat the reads once one does" (W8-dev-006). "Where
  no listed host reports the volume, no report can read it so, and the way on is `TBD - BLOCKS EXECUTION`, so
  escalate" `[b]` (W8-dev-007). "Where step 4 read the names past their bound, no removal is accepted on this
  gate: escalate, and repeat the reads on the gate that replaces it, once step 4's proof for that reopen
  exists" (W8-dev-008). "`busy`: an action of the gate stands unreleased on the shard; settle or abandon it by
  step 7, then repeat the reads" (W8-dev-009). "`rebuilding`: the gate has not rebuilt; wait for
  `ZoneLoop::rebuild_deploy`" (W8-dev-010).
- "behind a lost reply, read the list of kept owners before any resend" `[c]` (W8-retry-001).

## 8. Ends that only the controller reaches

[Step 3][s3]. The tree ships no controller, and a person cannot see these ends in `status.json`. Each is
`[c]`.

- Ahead of each move of a host outside the gate: "read step 1's two lists again and apply its stops to the
  target" (W3-006), with every stored shard record and every shard row's record (W3-008, W3-009). "Record
  the `directory_version` and the shard list of the shard record read" (W3-010). "each such move has four
  more preconditions, taken in this order" (W3-016). "Last of all, read again that the host still owns no
  shard, and hold that reading through the move" (W3-026).
- A move's read meets a stop: "keep the hold, stop the wave's dispatch at once by step 1 of
  RB-emergency-stop, escalate to `{escalation_owner}` at once, and record the stop it met" (W3-014). A move
  ends at a failed check: "stop its dispatch at once by step 1 of RB-emergency-stop, also where it reads
  `Done` and no host is in flight, record each host it restarted toward the target, keep the hold of step 2's
  action to its end and escalate to `{escalation_owner}` at once" (W3-018). Then "go on to no later step of
  this runbook and to no step of RB-emergency-stop behind its step 1, send no `Abandon`" (W3-020), and "The
  block stands, whatever state the wave reads, to the one exit of step 2's end" (W3-021), which is
  [5](#5-a-check-ahead-of-a-send-fails-while-a-wave-is-installed).
- A host kept in place past the timeout: "record the move as withheld and the rollout as partial, with the
  host and the digest it last reported or that none could be read, and escalate to `{escalation_owner}`"
  (W3-024). A `HostMove` refused for one progress bound: "record the move as withheld and the rollout as
  partial, with the host and the refusal's reason, and escalate to `{escalation_owner}`" (W3-036). An accepted
  move never shown current: "record the rollout as partial, with the host, the move's identity, that first
  reading and the last one, each with the time of its tick, and escalate to `{escalation_owner}`" (W3-043).
  Where the restart's beginning cannot be established: "record the host and escalate to `{escalation_owner}`"
  (W3-067).
- A host of a color recorded done that gained a shard: "record the host and the shard it gained and escalate
  to `{escalation_owner}`" (W3-072). "a handoff of the shard by RB-handoff, under that runbook's own checks,
  is the escalation owner's other path" (W3-080). "read the admitted action's target, and where it is another
  standby than the one read here, the path ends there and the escalation stands, with that target recorded"
  (W3-082). "Where the admitted handoff ends with no transfer, at a refusal, an `Abandon` or an outcome
  unresolved at RB-handoff's bound, the path ends there the same way" (W3-083).
- A lost gate: "record the lost halt and escalate to `{escalation_owner}`" (W3-093). "Record the lost gate's
  last published state and any halt its record holds, where one exists, as evidence of the lost gate"
  (W3-103). A counted reading of `Halted` ahead of a reopen: "Record the halt and escalate to
  `{escalation_owner}`" (W3-156). A loop that refuses the open: "Record the refusal and refer the loop's
  configuration to `{escalation_owner}`" (W3-171).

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
