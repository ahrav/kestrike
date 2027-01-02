# RB-retirement: a host-raised retirement request

| Row | Content |
| --- | --- |
| Owner | `{runbook_owner}` |
| Revision | 135 |
| Status | DRAFT |
| Outcome | The request is served by one of two operator exits, or it stands with the volume, its generation and its records retained. Nothing is provisioned by this procedure. |
| Applies to / excludes | A serving owner's flip request (`entries.flip`), a restart or fresh acquisition that parked with a flip request (`Exit::Retire`), and a bring-up that parked short of `Live` with a request, of either origin: an authority that stands over a volume of another format (`entries.metadata` `foreign-format`, [RB-unsupported-volume](RB-blocker.md#a-volume-whose-stored-format-this-build-refuses)), or an authority that withdrew with a flip request ahead of `Live`, whose entry reads `entries.flip` true beside `entries.serving` `withdrawn`. Read the second origin by `entries.flip` true, and infer no cause from a label the entry does not carry. A fresh acquisition's request and a bring-up's are read from the entry their park publishes, and so is the request of a restart that went on to finish an interrupted first acquisition, which is a fresh acquisition's. The request of a restart's own sequence is read from no report entry: its incarnation hands the request to the caller of the driver ahead of its park, and the read of a kept handover is `TBD - BLOCKS EXECUTION` (step 1). A request whose active volume also reads lost is served here, and step 3 names its exit by the zone's list of impaired and lost volumes, except a `foreign-format` request that [RB-blocker step M1](RB-blocker.md#step-m1-recognise-the-refusal) holds, which step 3 holds at no exit with the volume retained. Only the recorded owner's entry for the active volume with `entries.tenure` matching the shard record's `(g, 2E)` at `E > 0` can put the shard in `RetirementRequested` (`assess` in `failover/zone_loop/plan.rs`). The plan reads `entries.flip` true or, on shared reach, `entries.metadata` `foreign-format` with `entries.serving` present and neither `withdrawn` nor `closed` ahead of the receipt and the volume's health. Without a requesting entry, the plan follows a pending replacement receipt, except an unheld one on shared reach beside an active volume that reads available while the shard record names no spare that awaits its flip (`resumes`, same file): that shard takes the state its own records give it, and its receipt keeps its replace step. If there is also no pending receipt, the usual loss checks can start replacement. Excludes a loss the reconciler judged from EC2 evidence with no retirement request beside it ([RB-correlated-hold](RB-correlated-hold.md)), a planned withdrawal, which keeps the volume for the shard's next tenure ([RB-blocker](RB-blocker.md#a-tenure-withdrawn-with-no-flip-request-and-no-hold) reads how it ends), and a single-reach open that ended `other-device` or `blank-device`, which parks with no request ([RB-blocker](RB-blocker.md#a-single-reach-device-that-is-not-the-recorded-one)). |
| Entry conditions | Alarm `retirement-requested` (a serving owner's reported `entries.flip`), alarm `retirement-by-format` (a parked owner entry that reads `entries.metadata` `foreign-format` beside `entries.ended` `retire` and `entries.flip` false), or a shard row whose state reads `RetirementRequested`; or alarm `fence-foreign` or `fence-overdue`, which opens step F1 of [a fence stopped with no flip committed](#a-fence-stopped-with-no-flip-committed) in place of step 1. Open step 1 on the `retirement-parked-fresh` ticket, even at `E = 0`, or on a separately reported owner entry with `entries.recovery.next` `flip` and `entries.ended` `retire`. For this volume and incarnation, a captured `Exit::Retire` or a captured parked status labelled `retire` opens the same read-only check without a report entry. Step 5's return opens that check, confirms no target and authorizes neither exit. The shipped host code supplies the `entries.recovery.next` `flip` and `entries.ended` `retire` entry for a fresh acquisition that parks before serving, and, at the bring-up's own tenure, the entry of a bring-up that parks short of `Live` with a request: `entries.metadata` `foreign-format` under an authority that stands, on shared reach, or `entries.flip` true under an authority that withdrew with a flip request. The park offers the status that carries the entry ahead of each of its waits, and a report carries the entry only while the host agent's last receipt of that status is within `STALE_US`, no later status of the volume has replaced it and the entry fits under the cap of 128 entries; a report without the entry does not show that the park ended. The planner reads the `foreign-format` label as a request only with `entries.serving` present and neither `withdrawn` nor `closed`, and it reads `entries.flip` true as a request; infer no cause from a label the entry does not carry. It supplies no entry for a restart whose own sequence parks before serving with the request: the restart's incarnation hands the request once to the caller of the driver, ahead of the park, and no host report carries it. A kept handover for this volume and incarnation opens the same read-only check; the command that reads one is `TBD - BLOCKS EXECUTION`, since no caller of the driver outside its test cases keeps a handover. |
| Global abort | A step would create a volume, release a hold or declare a loss without its two approvals. |
| Required access | `{report_viewer}`; `{state_dir}`; `{store_read_role}`, with the scan of `{store_table}` that step 5 runs; `{ec2_read_role}`; `{evidence_store}` and root on `{reconciler_host}`, for the read of which build runs ([a single-reach shard](#a-single-reach-shard)); `{directory_file}` on `{reconciler_host}` (a host's instance), for steps F1 and F2; for step 7's release, the Required access of [RB-bind-volume](RB-bind-volume.md) on the instance the detached attachment stood on, with `{stray_state_dir}` and each `{other_state_dir}` of that instance. For the `open` line that steps 1, 2 and 5 read: on a lab build, a shell on the owner's host as the user its supervisor runs under; on every other build that read is `TBD - BLOCKS EXECUTION`. The decoder `kestrike-record`, for each store record that this runbook decodes: built from `main`'s head and put on `PATH` as [reading a store record](README.md#reading-a-store-record) states, on a host that holds the native SPDK install the crate links. A host with no such install runs a copy of that build where it holds the shared libraries that section names; on a host that lacks one the read stops, as that section states. |
| Decision authority | `{oncall}` requests and `{approver}` approves steps 4, 5, 6, 7 and F2; step 7's approval covers its detach and no release, and `{oncall}` requests and `{approver}` approves step 7's release apart from it; `{oncall}` decides the rest. |
| Highest effect and overlays | IRREVERSIBLE, TWO-PERSON-REQUIRED (steps 4, 5, 6, 7 and F2) |
| Execution ownership | `{oncall}` executes; `{approver}` observes steps 4, 5, 6, 7 and F2. `{oncall}` runs step 7's release, and `{approver}` observes it. |
| Verification | Exit A: the owner passes [the serving check](README.md#the-serving-check) on the same volume and its entry reads `entries.flip` false. Exit B: the shard record names the spare active and the displaced volume reads retired. A stopped fence (step F1): the attachment listing omits the blocking instance, and the zone loop ends and detaches the entry of the owner and of every other displaced host of the volume record: the owner's then reads ended behind its mark, and another host's reads so too, or gone where it held no recorded pair. This shard's own records and listing decide: the counts of `fence-foreign` and `fence-overdue` are the zone's and can rise for another shard. A stale request (step 1): the shard record names a later tenure than the request's, and the shard row does not read `RetirementRequested`. A kept handover that a later run of the volume superseded (step 1) confirms no request: verify it as a request parked before service without an owner entry. A request that stands, at an act marked `TBD - BLOCKS EXECUTION` or at an escalation: the shard record and the volume record read as before, the owner entry still reads the request, and the escalation is acknowledged. For a request parked before service without an owner entry, keep the evidence in hand and verify instead that any records read are unchanged and the escalation is acknowledged. |
| Escalation | `{escalation_owner}`; `{escalation_provider}` for the zone's diagnosis of a lost active volume (step 3), for a detach the listing keeps (steps 7 and F2) and for a volume whose own row stays unreadable (step F1); `{escalation_store}` for a fresh acquisition whose store client withdrew and whose host reports no entry that reads `entries.watermark` (step 3). |
| Entry points | `retirement-by-format` (page); `retirement-requested` (page); `retirement-parked-fresh` (ticket, this slug); `fence-foreign` and `fence-overdue` (page), which open step F1; the blocker `RetirementRequested`; an owner entry that reads `entries.metadata` `foreign-format` while `entries.serving` reads a state other than `withdrawn` or `closed`, on which `retirement-by-format` pages once the park's entry reads `entries.phase` `parked`, `entries.ended` `retire` and `entries.flip` false, and which opens [RB-blocker](RB-blocker.md#step-1-find-the-blocked-shard) first, since its steps M1 and M2 come ahead of exit B (step 2); a separately reported owner entry with `entries.recovery.next` `flip` and `entries.ended` `retire`. The ticket row `shard-blocked` reads the zone count `zones.classes.blocked`, not those two fields. For the shard to count by the entry's `parked` phase, the shard's state must fix no class, the loop must not read the owner lost, and the recorded owner's fresh report must carry the entry for this shard and active volume at `E > 0` with `entries.tenure` equal to the record's `(g, 2E)` ([RB-blocker step 1](RB-blocker.md#step-1-find-the-blocked-shard)). A separately reported owner entry with `entries.recovery.next` `flip` and `entries.ended` `retire` opens step 1 even if its tenure is null or differs from the shard record's. In that case the entry joins no shard. Where the shard reads class `silent`, the ticket row `shard-silent` reads the zone count that includes it. Without an entry, open the same read-only check on a captured `Exit::Retire` or parked status labelled `retire` for this volume and incarnation. At `E = 0`, open step 1 on the ticket from a separate owner entry even when the shard reads class `fresh` and neither `retirement-requested` nor `shard-blocked` fires: `retirement-parked-fresh` reads that entry, `entries.ended` `retire` beside role `owner`, kind `fresh`, `next` `flip` and `entries.flip` false, on one report. A parked status labelled `retire` with no owner entry gives this ticket nothing to read. The ticket alone establishes neither `E = 0` nor a match to the shard record's tenure. It reads `next` `flip` so that the successor of the parked incarnation, which carries the label `retire` on its own entry, raises nothing once it acquires its tenure and requests nothing. The row reads the entry the report contract carries: the park of a fresh acquisition that ends with the request offers the status that carries that entry ahead of each of its waits, and a report carries the entry only while the host agent's last receipt of that status is within `STALE_US`, no later status of the volume has replaced it and the entry fits under the cap of 128 entries; a report without the entry does not show that the park ended. No production binary runs an owner process or a host agent on this tree, so the row fires in no deployment until a shipped build runs both ([reading a host report](README.md#reading-a-host-report)). A restart whose own sequence parks with the request publishes no entry, so no row reads it: a kept handover of its request for this volume and incarnation opens the same read-only check, and the command that reads one is `TBD - BLOCKS EXECUTION` (step 1). |
| Evidence | The report entry where the request has one, the shard and volume records and the approvals, in `{evidence_store}`. For a request with no entry, the capture or the kept handover that stood in for it, and a note of each of these that does not exist. |

## What the code does

A host asks for a retirement only on observed evidence or exhausted counters: a volume-record trigger, exhausted
session counters, a retained refusal, a root pair whose whole root another encoding version wrote
(STORED-FORMAT-RETIRES in `host/serve.rs`), or a Report that shows an unrecorded holder or registrant, a second own
record, a reservation of another type, or a count the recorded pairs cannot account for (`failover/restart.rs`;
`Cause::requests_flip` in `failover/serving.rs`). The process parks with the volume retained, and no automatic
step serves the request: the volume, its generation and its records stay as they are (`host/exit.rs`, D11,
HOST-LOSS-KEEPS-VOLUME). The reconciler admits a request only for the shard it was issued for, and only
while that shard's record still holds its `(g, owner, E)`, or `E + 1` for a request a recovering tenure raised
after its bump (STALE-REQUEST-REFUSED in `failover/retire.rs`). A request carries its issuing shard: the
admission of another shard refuses it `Stale`, and the flip and the spare retirement of another shard refuse it
before any store request, `Conflict` where the request is of the other role than the step serves and `Stale`
where it is of the step's own role, also where the two shard records hold one `(g, owner, E)` and name one
volume. A shard whose record states single reach (`Reach::Instance` or `Reach::Attached`) is
given no standby need and refused by the flip with `SingleReach`: exit B
does not apply to it, and `flip_for` returns `SingleReach` with no write. The volume-loss decision of the shared
path (`loss::decide`) retains such a shard, and a rule of its own (`loss::single_reach`) moves it, as the next
section states. A single-reach owner host's state
directory can also hold an `authority-unconfirmed-<hex>` file, the hold under which a restart loads no named
checkpoint:
it asks for no retirement, and [RB-blocker](RB-blocker.md#a-single-reach-sequence-that-refused) states its
release and its escalation.

### A single-reach shard

The operator's flip does not apply to a shard whose record states single reach: such a shard takes no spare, so
exit B has no volume to activate. Its generation changes by one rule and one write of their own. `single_reach` in
`failover/loss.rs` provisions generation `g + 1` on two forms of loss evidence, each built from the rows of the zone
loop's last survey (`ZoneLoop::evidence` in `failover/zone_loop/plan.rs`):

- the parked entry of the owner that the shard record names, at the record's `(g, 2E)`, with no `entries.serving` and no
  `entries.readiness` and with `entries.metadata` `other-device` or, under a committed label alone, `blank-device`, from a
  host that reads `Live` on a listing of instances that came in time, on `Instance` and `Attached` reach. Under a
  committed label the entry has also stood for `stopped_dwell_us`, 300 s by default, from the loop's first survey that
  reads it at that attempt. A report of that owner without it, a raised attempt and a new loop start the time again. Under a pending label or none the entry counts at once. On `Attached`
  reach the tick's listing of volumes is also whole and in time, and it shows the active volume, in another state than
  `error` or in `error` for the whole run below. A listing that failed, came late or leaves the volume out, and a run
  that is short, give no evidence, since the hold beside another impaired volume cannot be judged on them;
- a `terminated` row, on this tick's whole and timely listing, of the instance that the record's binding names or,
  at attempt 0, that the volume's one attach event names. On `Instance` reach it counts by itself. On `Attached`
  reach it counts only beside the active volume in state `error` on a run of complete listings and complete views as
  long as the loss run, whatever the volume's status reads.

Every other evidence retains the tenure, for however long it lasts: an instance that is `stopping`, `stopped` or
`shutting-down`, impaired checks, silence, absence from a listing, a listing that failed or came late, a retired
directory row, a terminated row of another instance, an entry of another attempt or of a host that no longer reads
`Live`, `slot-unreadable`, a record with no binding above attempt 0, and a volume in `error` by itself, since a guest
beside it can still answer from memory. On `Instance` reach the end of the instance moves the shard: in a build whose
gate is open the loop then replaces the lost disk by itself.
[Step I1 of RB-blocker](RB-blocker.md#step-i1-read-the-owners-instance) states the act, if any, for each state of the
instance. A person ends an instance by the first way of
[RB-blocker](RB-blocker.md#a-single-reach-device-that-is-not-the-recorded-one) alone, which holds its proofs and its
approvals: a host that is silent or whose processes are stopped is no reason for it. The receipt and the volume
records are the loop's to write: a person writes no mark and raises no attempt, and a displaced volume that the loop
does not retire goes by [RB-volume-unnamed](RB-volume-unnamed.md).

The evidence names the tenure it was built from: shard, generation, active volume, owner, attempt and whether the
label reads committed. The rule retains a shard record that differs in any of them. At the last generation a session
activates, evidence holds with no successor (`Exhausted`), and an operator diagnoses the shard.

The zone loop makes the change, and the shard's replacement receipt carries it (JUDGED-TENURE in
`failover/loss.rs`). Each write in `failover/reconcile.rs` names the version of the record that its step read, or
the absence of that record:

1. `Reconciler::claim` takes the evidence, judges it over the shard record and opens the receipt for `g + 1` with a
   mark: the owner, the attempt and whether the label reads committed. A mark that the shard record has passed is
   raised under fresh evidence alone.
2. `create_replacement` issues the attempt, creates the record of a listed disk with the shard's name and the
   displaced volume's layout, and records the disk in the receipt. It refuses `Conflict` for a stored record that
   names another shard or none, or that holds another layout, and the next call picks another disk. While another
   volume is impaired or lost it answers `Held` over an unreleased receipt and stores no hold, so the step goes on once
   that count reads 0. It records the disk ahead of the check of its listing: a caller that finds the receipt
   `Created` runs this step ahead of step 3.
3. `record_attach_bound` writes the disk's first attach event with the host, its era and its instance.
4. `Reconciler::supersede` reads the shard record, the receipt and the volume record, writes the volume record back
   and commits `(g + 1, V', host, E = 0)` at the version of its shard read. That write clears the label, the binding
   and the saved-state names and keeps the coverage pages.

Steps 2 to 4 take no evidence. Each compares the shard record that it reads with the mark and refuses `Stale` where
the two differ, so any loop finishes a claim, and a claim whose tenure has moved, or a receipt with no mark, drives
nothing until a tick's evidence writes the mark. A create or an attach past its comparison can still finish; the shard
write of step 4 names the version of the read that it compared. The loop sends the provider no create, no attach and
no detach, names no spare and flips nothing. It gives a
created disk up on one of four facts: its volume record reads retired; its host reads `Lost`; the list `disks` of the
directory file holds the shard's own lost disk and no longer the created one on its host; or, on `Instance` reach, this
tick's whole listing shows the instance of the disk's attach event `terminated`. `retire_created` then retires the disk,
and `abandon` opens the next attempt under the same mark. A list that holds neither disk gives nothing up. On every
other reading the replacement waits, and the shard's row names the wait
([RB-correlated-hold step L1](RB-correlated-hold.md#step-l1-watch-the-replacement-on-a-listed-disk)). The shard's row
reads the evidence and the marked receipt ahead of a retirement request that the owner's last report still carries.

Step 2 and `abandon` take the count of the zone's other impaired or lost volumes from their caller. Above 0, step 2
answers `Held` as stated there, and `abandon` opens the next attempt held, whose create the operator's release lets go
on. The zone loop passes both a count of 0, so in the loop another impaired or lost volume holds a replacement at the
claim alone.

A displaced volume whose record names the shard retires through `Reconciler::retire`, which writes the shard record
back at the version it read and then retires the volume. It refuses `Conflict` while the shard's receipt for the next
generation reads `Issued`, records the volume or can still adopt it. A volume whose record names no shard, as a
shard's first volume of an earlier build can, has no retire act in this build: `retire` refuses `ForeignVolume` for it. The operator
stops for that volume and escalates to `{escalation_owner}` with the volume record, as
[RB-volume-unnamed step 2](RB-volume-unnamed.md#step-2-find-the-shard-it-was-displaced-from) says.
A record that names the shard is no permission to retire: the shard and receipt checks, the approvals and the
command gate of [RB-volume-unnamed](RB-volume-unnamed.md) stay as they are. `retire_spare` refuses `SingleReach`,
since a shard of single reach takes no spare.

The volume counts as an unnamed volume of the zone on each tick that reads its record short of retired and
judges its listing impaired or lost, and the count lasts while the volume lists impaired or lost with its
record short of retired. On such a tick the count holds the loss of an `Attached` shard whose own volume stands in
`error`: `Reconciler::claim` opens its receipt held, or latches it, and the replacement waits for the release. The
rule reads the count for no other evidence, since the parked entry and the ended instance speak of one device. A loss
of a `Shared` shard on such a tick holds beside it.
[RB-correlated-hold step 4](RB-correlated-hold.md#step-4-release-the-hold) releases the hold of either shard, that of
the `Attached` one behind its step 2's comparison of the receipt's mark, where its
receipt reads `held: true`, behind that procedure's diagnosis. A row with no receipt or with an unheld receipt
takes [that guide's step 2](RB-correlated-hold.md#step-2-read-the-held-receipt), and a row that reads
`ReplacementExhausted` at the last generation takes its section
[an exhausted generation](RB-correlated-hold.md#an-exhausted-generation).

The pick of the disk chooses the successor's host: it goes over the listed disks of the shard's reach and takes the
one that this shard's create left, or else the first with no record that holds the layout on a host that can take the
role, the owner's own host last ([the zone's local disks](../../agents/reconciler.md#the-zones-local-disks)). It
reads no host's fencing bound (`intervals` of its host inputs, or 1 where that input reads 0). So a person who lists
a disk gives its host a bound at least as large as that of every earlier tenure of the shards that the disk can
serve: the successor fences the kept pages under its own bound, and a page that holds more intervals of one key than
that bound refuses its fence as malformed at each start ([RB-blocker](RB-blocker.md#a-coverage-fencing-refusal)). The
remedy for such a refusal is the host's setting; the page's bytes are valid and stay as they are.

The successor's first start formats and enrolls a device whose two root slots are invalid. A device that holds a
valid root, of generation `g` or of another enrollment, the device whose `other-device` outcome was the evidence
included, is refused at `g + 1` until its root slots are cleared: it ends `other-device` when its roots pass root
validation and reach the label comparison, and an earlier refusal of root validation keeps its own code. No step of this
guide clears them, and [RB-blocker](RB-blocker.md#a-single-reach-device-that-is-not-the-recorded-one) names the proofs
that a clear lacks.

No shipped build performs this change: the loop's actuation is behind `StandbyGate`, which no production build
constructs, and the reconciler service of this tree runs the survey alone. There the shard's row reads `Replacing`
or `ReplacementHeld` and no write follows. In every build an owner that meets `other-device` or `blank-device` parks
with that code ([RB-blocker](RB-blocker.md#a-single-reach-device-that-is-not-the-recorded-one)).

A build whose gate is open, here and on each page that links here, constructs `StandbyGate` for its loop and writes
receipt format 3, which a ceiling of its own holds back (`RECEIPT_JUDGED_WRITE_MAX`). No field of `status.json` shows
it: `gate` there is the deploy gate. Read the revision of the running process's file on `{reconciler_host}`, the first
line that `kestrike-reconciler --version` prints where the file at the unit's path and `/proc/PID/exe` of its process
have one SHA-256. Then look in `{evidence_store}` for the signed record of
[RB-activation step 13](RB-activation.md#step-13-decide) whose change opened both, which that revision holds, with no
later record that closed either. With no such record, or where one of the reads cannot be made, take the gate as closed.

### Step 1: Confirm the request

- **Effect:** READ-ONLY
- **Precondition:** one of the Entry conditions other than alarm `fence-foreign` or `fence-overdue` holds. Start the
  read-only target check without waiting for a page, a `RetirementRequested` shard row or a reported tenure. Do not
  take either exit on an entry point alone.
- **Target proof:** the alarm's series (host, shard, volume) and the shard record naming that host owner of that
  active volume at the request's `(g, E)`, or at `E + 1` for a recovering request. Two requests are recovering
  (`Refused::retirement` in `failover/fresh.rs`): a fresh acquisition's `bump` with store class `unknown`, and its
  `persist` of a retained refusal at `E = 0`. Every other request names its exact tenure. For a serving owner's
  request with no alarm, take the series from its report. Confirm the target only if `writer.boot` matches the writer
  boot known for the run under check and the record for `entries.shard` names `writer.host` as owner and
  `entries.volume` as the active volume, with `entries.tenure` equal to the record's `(g, 2E)`. Before service, use
  the Action's source for this request's target and hold the record of this incarnation's shard to the same
  comparison.
- **Action:** For a serving owner's request, read `entries.flip`, `entries.withdrawal`, `entries.role` and
  `entries.phase` ([reading a host report](README.md#reading-a-host-report)). Treat a captured `Exit::Retire` or
  parked status labelled `retire` as unread unless its source ties it to this owner, boot, volume and incarnation. For
  a request before service, four sources can give the request's `(g, owner, E)`, each under that source check: this
  incarnation's captured `Exit::Retire`; the `target` of a captured parked status labelled `retire`, where the capture
  holds that field; a kept handover, under the rules below; and a separate entry in hand that names this request's
  target. A captured status with no target confirms nothing, and a host report gives the entry of a parked status
  alone. A target that a source confirms opens no exit by itself. The
  command that shows an incarnation's exit text reads `TBD - BLOCKS EXECUTION`
  ([RB-blocker step 2](RB-blocker.md#step-2-read-the-owners-recovery-fields)).
  The command that shows an incarnation's `open` line is a lab build's alone: for an owner under
  `kestrike-owner supervise`, `cat <state>/open` on the owner's host as the owner's user, with `<state>` the
  directory that the `state` line of the volume's configuration file names, beside
  `kestrike-owner status --config <file>`, as
  [RB-blocker's line check](RB-blocker.md#a-record-read-failed-or-a-host-local-refusal) states it with what
  each reading of the file means and why the file stays absent over a mappings record of format 4. The file
  keeps the newest open line alone. On every other build, and for a
  line that a later child's line replaced, the command reads `TBD - BLOCKS EXECUTION`. Use a kept
  `open volume=<id> incarnation=<n> refused <cause>` line only if the capture shows one whole write by the incarnation
  driver through its final line feed, not a fragment joined to another write. Match the source of the capture to the
  owner host and the boot of the run under check. Match `<id>` and `<n>` to that run's volume and incarnation. The
  number orders that volume's runs only within that host boot. Read `<cause>` on a matching line for the sequence's
  refusal or the bring-up's open outcome before `Live`, not a withdrawal's cause. If no line passes all these checks,
  treat the line as unread. In that case make the target check below without it. If a fresh acquisition or a bring-up
  short of `Live` parks on that exit, its park offers, ahead of each of its waits, a parked status labelled `retire`
  that carries the request's entry and its target. A report carries that entry only while the host agent's last
  receipt of the status is within `STALE_US`, no later status of the volume has replaced it and the entry fits under
  the cap of 128 entries, so a report without the entry does not show that the park ended. A fresh acquisition whose
  `bump` got no reply parks on a `bump` refusal of store class `unknown` only where its own settlement of that reply
  ended at one of the four ends that step 3 of [RB-unknown-write](RB-unknown-write.md) lists: a read found another
  tenure than attempt 1 of the start's own, a read found records or a listing that a first acquisition refuses, the
  rounds or the 20 seconds ran out, or the host's store client withdrew. Where a `bump` of that start committed with
  no reply, its first or one the settlement sent again, and a later round reads attempt 1 of the start's own tenure
  in the record, the start leaves no request and no marker, and the host's next start finishes the acquisition.
  Where no later round reads the record, the settlement sends no further bump, and the acquisition parks over a
  record at `E = 1`.
  If the park's first role read returns the
  restart role, the park ends ahead of its first wait, after one offer of its status, and the entry may reach no
  report. A first read that fails on a usable store client, or that finds another shard's name on the volume,
  keeps the park and its entry. Whether the request is admitted is a separate rule (Target proof). The commit
  wrote `E = 1`: the request of a plain `bump` refusal with store class `unknown` is admitted there, on the same
  shard, generation, owner and active volume, and the request of that refusal inside `retention` names its exact
  tenure and is stale there (step 2). A fresh acquisition's
  entry names no tenure at any `E` and reads kind `fresh` with `next` `flip` and `entries.flip` false. A bring-up's
  names the bring-up's own tenure and reads its authority's state, its flip flag and its withdrawal beside
  `entries.metadata`. If the restart sequence itself parks on that exit, it publishes nothing after `Starting` unless
  the park's first role read finds another shard's name on the volume the shard record still names active with this
  host as owner. In that case the park offers a parked status labelled `retire` with no entry. The restart's
  incarnation hands its request once to
  the caller of the driver, ahead of the park: the host, the volume and shard, the run, the request's
  `(g, owner, E)`, the `(g, owner, E)` of the shard record its role read returned, the refusal's check and store
  class, `next` `flip` and the label `retire`. The handover is no status, and no host report carries it. Use a kept
  handover for this request's target only if its source ties it to this owner, boot, volume and incarnation and its
  run is the latest run of the volume. Any later run of the volume supersedes a kept handover, whether or not that
  run hands one over: where the evidence in hand does not show that the handover's run is the latest, the request
  stays unconfirmed. Where the evidence in hand shows a later run of the volume, a restart's captured `Exit::Retire`
  or captured parked status is superseded as well, and that later run is the one to check here. Where it shows none,
  record that the volume's latest run was not read. The incarnation number orders a volume's runs within one host boot
  alone, so
  do not order the
  runs of two boots by it; the read that shows a volume's latest run is `TBD - BLOCKS EXECUTION`. The handover's
  request is current while the shard record holds the handover's target `(g, owner, E)` with the same volume active:
  a restart's request names its exact tenure and takes no `E + 1`. The second `(g, owner, E)` of the handover records
  what the role read returned; hold the shard record against the target and not against that reading. The command
  that reads a kept handover is `TBD - BLOCKS EXECUTION`: every caller of the
  driver outside its test cases refuses the handover, and no supervisor that keeps one ships. One request of a
  restart goes by the park and by no handover: a restart that a volume record read again under another layout
  turned down parks on a status that carries the entry of its request, kind `restart` with the store class
  `successor` and `next` `flip`, and `restart-relaid` pages on it
  ([RB-blocker](RB-blocker.md#a-start-turned-down-by-a-record-it-read-again)). Read the shard record
  ([reading a store record](README.md#reading-a-store-record)). Treat the shard record as unread unless the evidence
  in hand shows that it names the shard of its key and the store's namespace and that the loop's store client admitted
  it on this read. Do the same for a record below the request's `(g, E)`. The restart's park supplies no entry for the
  request; without such an entry in the report, neither `retirement-requested` nor `retirement-parked-fresh`
  reads this request. `kestrike-record 'shard#<shard>'`, the decoder of that read, prints the record's shard,
  namespace, generation, active volume, owner and attempt in its `shard:`, `namespace:`, `generation:`, `active:`,
  `owner:` and `attempts:` lines. The tool refuses a record of another shard than its key's and compares the
  namespace with nothing. The namespace and the admission come from the loop's client, by the document of a tick
  that read this record behind the hand read. Keep the hand read's `ver:` line. As that read returns, read the
  baseline on `{reconciler_host}`, as part 5 of the section Editing the directory file of
  [the README](README.md) does: the count of `date -u +%s`, the
  unit's reply, and the `tick` and the `run.invocation` of the document in place. That section's rule for a
  document that follows an act of the operator's holds here, with the hand read in the place of its rename and
  with no lock, since this step changes no file: its baseline, its wait where the document in place is another
  process's, its document that counts, its deadline of three tick periods and its record of the clock, which
  orders no document. The document in place at the baseline is an earlier tick's and shows nothing of this
  read. Wait for a document that counts, whose `tick` reads two or more above the baseline `tick` under the
  baseline `InvocationID`, and read it whole and once
  ([reading the reconciler status](README.md#reading-the-reconciler-status)). Four readings of that document
  hold together. `client` is not `ClientWithdrawn`.
  `store_alarm` is `Clear`. The document holds this shard's row. The row's `state` is one
  of `Protected`, `Enrolling`, `NoCandidate`, `Closed`, `StandbyUnknown`, `StandbySilent`, `StandbyUnhealthy`,
  `OwnerUnknown`, `VolumeImpaired`, `LossUnconfirmed`, `Replacing`, `ReplacementHeld`, `ReplacementExhausted` or
  `RetirementRequested` ([step M2](RB-blocker.md#step-m2-list-the-reach) of RB-blocker states the client's rule),
  or it is `Initial` beside a hand read that prints `attempts: 0`.
  Each of these fourteen is a state the tick formed from the shard record it read
  (`plan` in `failover/zone_loop/plan.rs`). `Initial` is the state the tick forms from a record at `E = 0` that
  no earlier rule of the plan takes (`assess` in `failover/zone_loop/plan.rs`), as the record of a request that
  the Entry conditions open at `E = 0` reads, and it also stands where the store holds no record of the shard:
  the two hand reads tell the two apart, as below. A document with no row of the shard shows no read of its
  record, and no more does a row `Unobserved` under any `source`, `Directory` and `Succession` as well as
  `Store`. A tick that read this record still prints `Unobserved` with `source` `Store` where a later read it
  makes for the shard fails, as its read of the active volume's record. Where a document that counts lacks one
  of the four readings, read the next document inside the deadline, which answers such a row. The status names
  no version of the item, so read the shard record again behind the document that holds the four. The tick read
  the item between the two hand reads,
  and each replacement of an item raises its `ver` by one, as the store client's conditional write does: the
  tick read the record as decoded only where the second read's `ver:` line equals the first's. A row `Initial`
  counts only where both hand reads print `attempts: 0` under one `ver:`: a record of the shard then stood at
  `E = 0` on both sides of the tick's read. Where the two `ver:` lines
  differ, the record changed between the reads: make the pass once more from the hand read. Under another
  `InvocationID` the unit has started again, and the baseline orders none of its documents: make the pass once
  more from the hand read as well. A second pass that ends either way leaves the shard record unread. Keep the
  baseline, each document read behind it, whole, and both readings. If no document inside the deadline counts
  and holds the four readings, or if the record's fields are unread,
  take neither exit, retain the volume and escalate to `{escalation_owner}` with the evidence in hand. If no source of the list above gives the request's target, take the unconfirmed-request Deviation without
  waiting for the parked status. A host report carries the entry of a parked status and never its target. Include the shard record if read, any entry for
  this request, any kept handover or separate capture of the parked status for this volume and incarnation, and any refused `open` line
  that passes the line check above.
- **Expected invariant:** the record still holds the request's `(g, owner, E)`, or `E + 1` for a recovering
  request.
- **Timeout:** none for the reads. The Action's wait for a document that counts ends at the deadline it names.
- **Deviation:** For a known request target `(g, owner, E)`, from a source of the Action's list, stop as stale if the shard record names another
  generation, owner or active volume, or an attempt other than `E` or `E + 1`. At `E + 1`, stop as stale if the
  request's `E` is nonzero, as a restart's is; otherwise compare the evidence kept for this request (its entry or this incarnation's
  refused `open` line) with the two recovering cases in Target proof. Confirm the target there if the evidence shows
  either case. Stop as stale there if it shows an exact request. If the shard record is unread or the evidence at
  `E + 1` does not distinguish the classes, stop here with the request unconfirmed and the volume retained. Record the
  known target, the shard record if read and any evidence kept for this request. Escalate to `{escalation_owner}` and
  take neither exit. A kept handover whose run is not shown to be the volume's latest gives no known target: stop
  here the same way, with the handover among the evidence. `Retirement::admit` compares the shard, the target, the
  volume and the role of the request it is handed with the shard record (`failover/retire.rs`), and allows a
  recovering request at `E + 1`. It does not check where that target came from, so its result is no part of this
  proof. The entry carries no tenure, as the parked entry of a
  fresh acquisition at `E = 0` does, so it
  names no `(g, E)` to hold against the record, and no source of the Action's list gives the request's
  `(g, owner, E)` ([RB-blocker step 2](RB-blocker.md#step-2-read-the-owners-recovery-fields) names the read of the
  exit text and its
  blocked command): the request stands unconfirmed with the volume retained. Record the entry and the record, escalate
  to `{escalation_owner}` and take neither exit; the record's current target does not stand in for the request's. With
  neither target nor entry for this request, record the evidence listed in the Action instead.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** the entry and the record; where a target source of the Action's list stood in for the entry (a
  captured `Exit::Retire`, the target of a captured parked status or a kept handover), that capture or handover and
  the source that ties it to this owner, boot, volume and incarnation. Where step 1 confirmed the target without an
  owner entry, keep the shard record used for the comparison with that capture and its source. If that record was at
  `E + 1`, keep also the capture and source of the refused `open` line that passed the Action's line check and showed
  one of the two recovering cases. For the admission: the baseline, with the count of `date -u +%s` beside its time in
  UTC, each `status.json` document read behind it, whole, with the unit's reply read with it, and both readings of the
  record with their `ver:` lines.

### Step 2: Read the cause

- **Effect:** READ-ONLY
- **Precondition:** step 1.
- **Target proof:** the same entry, or the target source of step 1's list whose target step 1 confirmed against the
  shard record; a kept handover only where step 1 showed its run to be the latest run of the volume.
- **Action:** read the withdrawal label and the registrant and enumeration labels:
  - `entries.enumeration` `foreign` (an attachment record outside the admitted set, or an instance the client
    could not read) or `duplicate` (the own instance or an admitted peer's listed more than once): the ownership
    route's `enumeration-foreign`. After a full volume record shed a host's last gone entry, an attachment of that
    entry's instance that lands later than the settle premise allows is bound by no entry, the owner's poll
    asks to retire the volume on it (`Trigger::Attachment(Mismatch::Foreign(_))`), and the loop's detach of it
    needs a witness no entry gives: take exit B, then [step 7](#step-7-detach-a-stray-attachment-that-no-entry-binds).
  - `entries.registrants` `foreign-holder` or `foreign-registrant` (the ownership route's `registrant-foreign`).
    A serving owner's entry reads either label only on a Report that counts at most `owner.registrant_max`
    registrants. The driver withholds a Report above that count before the authority judges a row of it as
    another pair's, and the entry then reads `excess`, the bullet after the next, or `duplicate-own-record`
    where a row inside the bound carries the own host ID a second time or under another key. So a request
    under either label stands inside the bound, and the two part there. For a `foreign-registrant` request
    step 4's Action names the tenure that removes the registrant, once the volume record classes it as an ended
    attach's, the Report shows a type-2 reservation with this owner's pair the one holder, no key stands
    under two host IDs, and no row carries an all-zero host ID or a key whose epoch or incarnation is 0 or
    `0xFFFF_FFFF`. Where Report #1 refuses for type 1 or 3 to 6, one key under two host IDs, or an identity
    outside the codec, the restart stops ahead of its bump and the current request stands at step 3's escalation
    unless its loss rule applies. A `foreign-holder` request names a
    pair other than this
    owner's that holds the reservation, and that route does not open for it: step 4's first case starts from
    this owner's pair as the one holder, and the removal it rests on refuses a key under which a registrant
    holds (`EndedPreempt`). Such a request stands at step 3's escalation, under that step's rule for its
    holder.
  - `entries.registrants` `reservation-type` (the Report shows no type-2 reservation), `duplicate-own-record`
    (more than one entry carries the own host ID) or `not-holder` (the own entry is absent or does not hold),
    beside `entries.withdrawal` `report`: the Report no longer shows this owner as the one holder (`NotSole` in
    `failover/evidence.rs`). No alarm row reads these three labels; the request shows through
    `retirement-requested`.
  - `entries.registrants` `excess` after a failed takeover: the false sign
    [RB-unknown-write](RB-unknown-write.md#a-reading-that-looks-like-a-volume-fault) names. The volume shows no
    fault, so do not take exit B on it. Exit A does not serve it either: the registrant under the failed
    takeover's key is a registrant cause, which no operator act removes
    ([RB-hold-device](RB-hold-device.md#a-full-registrant-table), step F2), and step 3 sends it to its Deviation,
    where the request stands. No tenure removes it either. The label reads a count above
    `owner.registrant_max`, and the one removal the code has refuses a Report with such a count, whoever issues
    it (step 4's Action). This owner's restart refuses over the same table (step 5's Deviation), and a takeover
    refuses at its Report #1. So the request stands at step 3's escalation with no rule to end it by: the three
    questions that would give it an exit are open
    ([RB-activation step 6](RB-activation.md#step-6-registrant-room)).
  - `entries.withdrawal` `force-detach`, `attachment`, `modification`, `restart-check`, `exhausted`: the cause the
    label names. Nothing in the product sets the modification mark of a volume record: provisioning writes it
    absent (`provisioning` in `failover/reconcile.rs`), each later write keeps it as read, and outside test
    code the record's codec alone constructs its two values (`failover/records.rs`), so `modification` shows a
    record that a writer outside the product marked.
  - `entries.metadata` `foreign-format` while `entries.serving` reads a state other than `withdrawn` or `closed`, on a
    shard of shared reach: the
    bring-up refused a whole root of another encoding version, after the checks of its restart, takeover or fresh
    acquisition passed, so `entries.recovery.check` names no check. The zone loop reads the request from those two
    fields (`assess` in `failover/zone_loop/plan.rs`) and not from `entries.ended`, which reads `retire` once the
    incarnation's end is published; an entry that carries no `entries.serving` state reads no request by the label.
    Step 3 takes exit B only
    after [RB-unsupported-volume step M1](RB-blocker.md#step-m1-recognise-the-refusal) and
    [step M2](RB-blocker.md#step-m2-list-the-reach) ran for the shard, under the bounds of
    [step M3](RB-blocker.md#step-m3-retire-the-refused-volume). Step M1 holds the checks this procedure lacks: an
    entry its rule holds takes no exit B and stands with its request and the volume retained, and step M1
    escalates it. A
    `foreign-format` entry whose `entries.serving` reads `withdrawn` or `closed` with `entries.flip` false held and
    is no request; step M1 routes it. On a shard of single reach (`Reach::Instance` or `Reach::Attached`), the same
    label is no request: a bring-up whose authority stands ended as a fault with no flip (`short_of_live` in `host/serve.rs`)
    and published no entry of the label, so its end shows in the shard row, which reads no `RetirementRequested`, and
    in the exit text where it was read;
    one whose authority withdrew with no flip request, or closed, held,
    the zone loop reads no request for either (`assess` in `failover/zone_loop/plan.rs`), and step M1 routes both.
  - A restart asks to retire when its refusal is `Volume`, `Exhausted`, `Local` with `Retained`, or
    `NotHolding` or `NotSole` with an observed refusal (`fn disposition` in `failover/restart.rs`). It asks as
    well when a volume record that it read again, behind a Report or in its lineage arm ahead of the preempt,
    held another layout than its step 1 admitted (`relaid` in the same file): the refusal is `Records`, or the
    lineage arm's `Reread` or `Confirm`, its check reads `records` or `recorded-holder`, its store class
    `successor` and its next step `flip`. Use a refused
    `open` line here only if it passes step 1's line check for this request. Treat any other line as unread. For the
    last two checks a matching line names the observation, for example `refusal=Excess` or `refusal=ForeignHolder`. If
    no evidence identifies this request's cause, stop at this step's Deviation. When a restart
    refuses and parks on this request, the report has no entry for the refusal, not an entry with
    `entries.registrants` null: the refusal's check and store class stand in the handover its incarnation gives the
    caller of the driver, and the command that reads a kept handover is `TBD - BLOCKS EXECUTION` (step 1). A fresh
    acquisition that refuses and parks on this request offers its parked entry, and a report that includes it
    describes that refusal by the entry fields below.
    KEPT by the row `restart-relaid`, which reads a restart's request over a volume record it read again.
    Up to revision 131 of
    this runbook that turn-down was a hold: its entry read `entries.recovery.kind` `restart`,
    `entries.recovery.check` `records` or `recorded-holder`, `entries.recovery.store` `successor` and
    `entries.recovery.next` `hold`, and `hold-store` paged on it. It is a request now, and this one request of
    a restart goes by the park and by no handover: the park publishes a status whose entry reads
    `entries.ended` `retire` beside kind `restart`, check `records` or `recorded-holder`, store class
    `successor` and `next` `flip`, `restart-relaid` pages on the first report that carries it, and
    [RB-blocker](RB-blocker.md#a-start-turned-down-by-a-record-it-read-again) tells the person it pages what to
    read and what to leave. `hold-store` reads `next` `hold` and stays quiet on that entry.
    For a `NotHolding` or `NotSole` request, reading the device's registrants is `TBD - BLOCKS EXECUTION`
    ([RB-hold-device step F1](RB-hold-device.md#step-f1-find-the-registration-under-an-ended-key)); until that read
    exists the request stands, and the operator escalates to `{escalation_owner}`. For a fresh acquisition every check
    whose entry reads `next` `flip` is a request (`Refused::retirement` in `failover/fresh.rs`);
    `retirement-parked-fresh` fires on its parked entry, which reads `entries.ended` `retire` beside kind `fresh` and
    `next` `flip`. A parked entry whose `entries.recovery.store` reads `unknown`, as a fresh bump of unknown outcome
    leaves it, pages `unknown-recovery-write` as well, and [RB-unknown-write](RB-unknown-write.md) comes first for it.
    Where that bump committed and the park's first role read returns the restart role, the park ends at that read
    and its entry, offered once, may reach no report (step 1): neither row then fires on it. The commit wrote
    `E = 1`: the request of a plain `bump` refusal is admitted there, on the same shard, generation, owner and
    active volume, and the request of a `retention` entry that wraps `bump` is stale there, as its item below
    states.
    The check names the cause, where the cause sits, and whether the fresh path retained the refusal, and step 3
    chooses by all three:
    - Before the bump, where this run wrote no marker. The volume, its record or its attachment listing:
      `volume` is any trigger of the fresh path's first check (`Fresh::records` in `failover/fresh.rs`): a
      control-plane listing that shows a foreign or duplicate attachment, which that check judges first, or a
      volume-record trigger. The parked entry carries no judged `entries.enumeration`, which only a serving
      owner's duties set, so it does not say which. Before step 3, list the volume's attachments
      (`aws ec2 describe-volumes --profile {ec2_read_profile} --region {region} --volume-ids <volume id>`) against
      the volume record: a foreign or duplicate attachment takes the rules of the `entries.enumeration` bullet
      above and is no sign that the volume cannot serve. `origin` (the volume record shows another source than a
      provisioned volume with no lineage) and `enroll-refused` (the volume record refuses this host's pair). The
      host's state directory: `persist`, which can also show a marker an earlier run retained, as the paragraph
      on a retained refusal below states, and `local`. The shard record's session counters: `exhausted`, read as
      the withdrawal label of that name.
    - At the bump: `bump` with any store class but a failed version condition or a write that was not sent,
      neither of which carries a request. Store class `unknown` is a
      retained refusal, handed here by [RB-unknown-write](RB-unknown-write.md): the start first tried to settle the
      lost reply itself, and that runbook's step 3 lists the ends that leave this entry. Every other class retains
      nothing.
      Store class `log` or `regression` (`entries.recovery.store`) reads a bump the store committed
      (`bump_target` in `failover/restart.rs`): the record holds `E = 1` and the request names that tenure. Every
      other class that carries a request, `unknown` apart, left the record at `E = 0`.
    - Between the acknowledged bump and the fencing boundary, nothing retained, with the record at the attempt that the
      request's target names: the device checks `host-id`, `register`, `acquire`, `report` and `not-sole`. That attempt
      is 1 behind a first run. A start that finishes an interrupted acquisition
      ([RB-blocker](RB-blocker.md#what-the-start-tries-by-itself)) asks at the attempt that it bumped to, and at
      `register`, `acquire` and `not-sole` alone. `host-id` and `register` refuse
      before the own pair asks for the reservation. An `acquire` that ended with a status of the device left the
      own pair without it; where that status is a Reservation Conflict, another pair holds (`acquire_recorded`
      in `failover/fresh.rs` refuses `Check::Acquire` with the status and the flip). An `acquire` that
      ended with none can be an Acquire with no completion by the step's deadline (`Failed` in
      `failover/restart.rs`), which the card can still take after the refusal: the own pair then holds. The entry
      carries the check and no device status, so it does not say which `acquire` it was. `report` and `not-sole`
      follow a completed Acquire. The refused start takes none of this back: the own pair stays registered once
      its Register completed with success, and can be registered where the Register ended with no completion; it
      holds the type-2 reservation once its Acquire completed with success. Both stand on the volume this
      request asks to retire, since the fresh sequence sends no command that releases a reservation or ends a
      registration; when the device ends that registration is the device's behavior (REGISTRATION-END in
      `docs/storage-assumptions.md`), and no operator act changes a device's reservation or its registrants
      (step 4's Action).
    - From the activation write on, each a retained refusal, whose marker the run writes as it refuses: `write`
      (no completion, or a status that does not end the tenure),
      `confirm` (a store error of a confirming write, or of the shard reread between the two, other than an
      outage, an unknown outcome, a write the store refused and a watermark the host's log did not record) and
      `named` (the confirming reread found the shard record naming a checkpoint). Each reads `next` `flip`,
      which selects this branch: the same check with another `next` retained nothing. A `confirm` whose store
      class reads `unavailable`, `unknown`, `refused` or `log` is such a check: it reads `next` `restart`, asks
      for no flip and wrote no marker (`confirm` in `failover/fresh.rs`), and
      [RB-blocker](RB-blocker.md#a-fresh-acquisition-that-refused-with-no-retirement-request) carries it. A
      `confirm` whose store class reads `successor` beside `next` `flip` has one of two causes, each a record
      that the start read a second time, and the entry does not say which. The shard record that the Confirm
      read is no successor of the record the acquisition's own bump committed: it counts other pages, states
      another page cap or holds a suffix beside no checkpoint (CONFIRM-JUDGED in `failover/fresh.rs`). Or the
      volume record that a resumed first acquisition read again behind its fresh Report held another layout than
      its admission read (LAYOUT-ADMITTED in `failover/restart.rs`). Neither shows a fault of the volume: a
      writer outside the product replaced a record. The marker stands as the others' do, step 3 holds the
      request at no exit, and
      [RB-blocker](RB-blocker.md#a-start-turned-down-by-a-record-it-read-again) states what to read and keep. The
      class `refused` holds every refusal of the store: a failed version condition, a rejected request, a denied
      principal and a write that was not sent. A `confirm` with store class `codec`
      comes from a reread that did not decode or from a confirming write of a record this build cannot encode,
      and the entry does not say which. Its marker stands as the others' do. While the shard record does not
      decode, each start's role read refuses it and selects no sequence; a record that decodes and that this
      build cannot encode parks the restart as `PastLimit` ahead of its local-record step
      ([RB-blocker](RB-blocker.md#a-record-read-failed-or-a-host-local-refusal)). Neither start reads the
      marker.
      `entries.recovery.store` names a store error's class. The run writes no marker ahead of such a refusal,
      and the marker stands from its rename: a process that ended inside its first acquisition ahead of that
      rename, at the fencing boundary or behind it, left none, and its next start is a restart that reads the
      local record. A process that ended behind the rename and ahead of the run's return left the marker and
      published no refusal. Its next start reads the retained refusal as the paragraph below states: a fresh
      rerun at `E = 0` at its marker read, and a restart where it finds the local record. Where the retention
      failed and unlinked the local record ahead of the process's end, a restart finds no local record and
      refuses `Local::Absent` with no flip: nobody published a refusal, and that restart requests none.
    - `retention` with `next` `flip` wraps a refusal whose retention marker could not be written. With store
      class `unknown` it wraps `bump`: the bump's outcome is unknown. With another store class or none it
      wraps `write`, `confirm` or `named`, behind an acknowledged bump, and the record holds that bump's attempt. Neither
      shows that nothing is
      retained. The marker is written by a rename and a sync of its directory (`retain_refusal` in
      `bind/authority.rs`): a write that failed before the rename left no marker, and one that failed at the
      directory's open or sync left the marker in place. A second, whole write follows only where the check
      behind the failed one, of the state directory and of the marker's read, finds the marker standing. A
      `retention` entry beside such a marker therefore shows a second write that failed as well, or that check
      failing with no second write made, and the marker stays in place, where
      a fresh start that reads it refuses as a retained refusal (`persist` with `next` `flip`). The entry does not say which, and reading the owner host's state
      directory is `TBD - BLOCKS EXECUTION`. The failed write removes the host's local record, by an unlink
      and a sync of the directory: the record remains only where the unlink itself failed, and a failure at the
      directory's open or sync follows the unlink. A request that wraps `bump` names the tenure the bump read
      and no later one.
      [RB-unknown-write step 3](RB-unknown-write.md#step-3-decide-what-the-write-did) hands that entry here while
      the shard record still holds that `E`, and keeps it once the record names this host owner at `E + 1`: the
      record shows that a bump committed, and the request is stale. A request that wraps a later refusal names the
      tenure of its run's own bump. Step 3 gives a `retention` entry neither exit.

    A retained refusal is a marker file `authority-refused-<hex>` in the owner host's own state directory
    (`REFUSAL_PREFIX` in `crates/kestrike/src/bind/authority.rs`), bound to the instance, the volume, the
    attachment and the key incarnation. It stops every later start of that attachment that reads it: a fresh
    start at `E = 0` reads the marker ahead of its local record and refuses `persist` with `next` `flip`, and a
    restart at `E > 0` reads its local record first and, where that record stands, refuses `local` with `next`
    `flip` (`Local::Retained`). A start whose role read is refused, and a restart that finds no local record,
    read no marker. A takeover by that host refuses at its local-record step (`Local::Retained`) and carries no
    retirement request, and the standby goes on waiting. Where the wait's next role read publishes a status,
    that status carries the attempt as kind `takeover`, check `local` and `next` `stop`, the label of every
    host-local refusal a takeover makes ahead of its compare-and-swap, so the entry alone does not show the
    marker ([RB-blocker](RB-blocker.md#a-stopped-takeover)). No
    run removes a marker, and the code reads every
    marker the same way, whichever run wrote it: a marker that an earlier build left at the fencing boundary,
    behind a process that ended with no refusal, reads as a retained refusal too. A `persist` entry with `next`
    `flip` is therefore a retained refusal or another refusal of
    `FreshRecords::persist` (`bind/authority.rs`): the state directory check, which a wrong mode or owner fails, the
    read of the host's own instance, an answer of the metadata service that is no ID of this host, the mappings read, the
    volume the mappings name, the binding, a mapped device the writers' gate refuses ahead of the local write
    (`Unattached`: a kind and PCI pair that no row of the identity table lists or that has no mechanism for a supply, a single-reach kind outside the crate's test build and a lab build of the measuring program, a serial that breaks its identity row's rule, a namespace ID of 0 or 0xFFFFFFFF, or a recorded
    sector size and capacity no attach accepts), an unreadable or mismatched marker file, the key, a
    consumed attempt,
    the record codec or entropy. The entry does not say which. A failed write of the local record and a metadata
    service that gave no answer or status 500 or 503 are not among them: such a start asks for nothing, reads `next` `stop` and runs again
    ([RB-blocker](RB-blocker.md#a-fresh-acquisition-that-refused-with-no-retirement-request)). An earlier `bump` with store class `unknown` and `next`
    `flip` in `{evidence_store}` shows retention for that run's binding and key incarnation. It does not identify this
    `persist` refusal, even on the same host and volume. A matching marker shows which attachment and key incarnation
    carry the refusal, not which error this run returned. Reading the owner host's state directory is
    `TBD - BLOCKS EXECUTION`, and step 1 gives the command that shows the incarnation's `open` line. Use step 3's
    retained-refusal rule if a complete, unjoined
    `open` line kept for this owner, boot, volume and run passes step 1's line check and reads
    `refused fresh::Check::Persist error=Retained` after the volume and incarnation. If the evidence already read
    shows no retention for this `persist`, take neither exit on it: follow step 3's loss rule
    where it applies; otherwise retain the volume and escalate to `{escalation_owner}` with that evidence.

    A check outside this list whose entry reads `next` `flip` is a request all the same, with that check as its
    cause.
- **Expected invariant:** one cause per request.
- **Timeout:** none.
- **Deviation:** if step 1 confirmed the target without an owner entry, a captured `Exit::Retire` or parked status
  gives the target, not the cause, and a kept handover carries the refusal's check beside it. Do not wait for labels.
  In that case follow the Action where evidence in hand identifies this
  request's cause; use a refused `open` line only if it passes step 1's line check for this request. If the cause is
  unread or no label explains a reported request here, take neither exit, retain the volume and escalate to
  `{escalation_owner}` with the evidence in hand.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** the labels on this request's owner entry, if present. If step 1 confirmed the target without an owner
  entry, record that fact and keep the shard record and the target source that step 1 used (a captured `Exit::Retire`,
  a captured parked status or a kept handover), with what ties it to this owner, boot, volume and incarnation. Include
  any other of the three that is tied to the same run. Keep a refused `open` line here only if it passes step 1's line
  check for this request. Record what identified
  the cause, or that the cause was unread.

### Step 3: Choose the exit

- **Effect:** READ-ONLY
- **Precondition:** step 2's cause.
- **Target proof:** the cause and the volume id.
- **Action:** first read the hold, the one gate of every `foreign-format` request. A `foreign-format` request
  whose root version step M1 read as `0x8005`, this
  build's sealed encoding, or could not read takes no exit, also where the loop reads its active volume lost: the
  request stands, the volume is retained, and the operator escalates to `{escalation_owner}` as step M1 says.
  The hold reads both root slots: a root of `0x8005` in slot B beside an admitted older root in slot A holds
  the request, and so does a slot B whose version is unread behind an outcome that names slot A
  ([RB-blocker step M3](RB-blocker.md#step-m3-retire-the-refused-volume), its precondition).
  A `foreign-format` request whose root version step M1 read above this build's `VERSION` and not as `0x8005`
  in either slot,
  a newer build's root, takes no exit while a rollback is open, also where the loop reads its active volume
  lost: the request stands, the volume is retained, and the operator escalates to `{escalation_owner}`. An
  earlier build's version in slot A beside a newer build's root in slot B is held so. Once
  no rollback is open such a request leaves the hold and takes its exit by the rules below.
  The second hold is of a request that a record read again raised (step 2): a fresh acquisition's `confirm`
  with the store class `successor`, and a restart's `records` or `recorded-holder` with that class. Such a
  request takes no exit, also where the loop reads its active volume lost, until the shard record and the
  record of the volume it names active are shown to be the committed ones or are repaired, as
  [RB-blocker](RB-blocker.md#a-start-turned-down-by-a-record-it-read-again) states: the request stands, the
  volume is retained, and the operator escalates to `{escalation_owner}` with both records. Exit B's flip
  carries the page count and the page cap to the spare's generation as the shard record reads (`flipped` in
  `failover/flip.rs`), and the tenure that starts on the spare sizes its coverage from them: a page count
  that is not the committed one leaves acknowledged invalidations outside that coverage. Exit A's restart has
  the record that was turned down as its first read. Nothing serves such a request with no act of a person:
  the reconciler's flip for a request takes an operator's release, which no build but a test's constructs
  (`flip_for` and `OperatorRelease` in `failover/reconcile.rs`), and the zone loop plans no step for a shard
  in `RetirementRequested` (`requests_retirement` in `failover/zone_loop/plan.rs`).
  The zone's list of impaired and lost volumes, a provider's diagnosis and a receipt's release each leave a
  held request held. Every other request takes its exit by the rules below.
  Choose exit A when the cause is outside the volume and can be removed (a foreign attachment, a
  host-local fault). A registrant cause takes neither exit by this step's choice: no operator act removes it,
  so exit A would pass step 4's two-person check to remove nothing. Its request goes to this step's Deviation,
  and what follows there differs by cause. A registration under an ended key waits for a serving owner, the one
  issuer of its removal. The requester is not that issuer while it is withdrawn or parked, and its own next
  tenure is (step 4's Action). So at or below `owner.registrant_max` this one registrant cause leaves the
  Deviation for step 5, exit A's restart, with no removal in step 4, only for a request with an owner entry and once
  the reads of step 5's Precondition hold; with no owner entry retain the volume and escalate to
  `{escalation_owner}`. That restart starts the tenure whose polls remove the registration. Until those reads exist,
  and above
  that count, where no tenure issues the removal, the request stands at the escalation. A holder the volume
  record does not list waits on nothing, because no code path preempts it: the serving owner's removal refuses a
  key under which a registrant holds and needs its own pair the sole holder (`EndedPreempt`), a takeover refuses
  a holder whose key lies outside the recorded pairs (SUPERSEDED-TENURE-PREEMPT), and the restart's lineage arm
  preempts a recorded holder alone (`admit` in `failover/restart.rs`). While that holder stands, no tenure serves
  on the device. A foreign registrant is one the volume record neither records nor classes
  `Registration::Ended`; the serving owner's removal refuses its key (`EndedRefusal::Unknown` if earlier checks
  pass), whoever serves. For these two the escalation decides. A request whose
  cause step 2 read as `entries.registrants` `reservation-type`, `duplicate-own-record`, `not-holder` or `excess`
  takes neither exit either. The first three name a reading of the Report and the fourth a count: the label does
  not say which registrant stands behind it, so it names none of the three cases, and the read of the device's
  registrants that would is `TBD - BLOCKS EXECUTION` (step 2). No operator act changes a device's reservation or
  its registrants (step 4's Action), so the cause cannot be removed; such a request waits on nothing this
  procedure can name, and the escalation decides. Hold a `foreign-holder` or `foreign-registrant` request at the
  escalation where step 2's reads do not show which case stands: neither label alone establishes the volume
  record's class. The holder label reads recorded and unrecorded holders alike, and an authority whose last set
  lacks a newly enrolled pair can ask for the flip on a holder a later volume read lists.
  The registrant label reads a non-holder outside the authority's last admitted set when no earlier check
  refuses, or a Report refused for one key under two host IDs or an identity outside the codec
  (`Volume::authority_terminal` in `storage/volume/authority.rs`).
  With the own pair the sole holder, the authority defers a foreign non-holder within the bound and window; on
  lapse it withdraws without a flip, and a poll can ask for one if a fresh Report and the record still show an
  unknown registrant. Where it can still request a flip, the authority does so without a volume read on either
  parse refusal, or when a Report overflows `owner.registrant_max` deferrals and keeps the foreign-registrant
  refusal. So a `foreign-registrant` request can stand over a registrant that
  a later read of the volume record lists or classes `Registration::Ended`.
  This rule reads the cause and not the field: an entry whose cause is another one, such as an
  `entries.withdrawal` `attachment`, takes its exit by that cause whatever its `entries.registrants` reads.
  Choose exit B when the evidence shows the volume
  itself cannot serve, and for the late attachment that no volume-record entry binds, which step 2 sends to exit B
  and then to [step 7](#step-7-detach-a-stray-attachment-that-no-entry-binds): exit A's detach has no record
  witness for it. A `foreign-format` request takes exit B only once RB-blocker's steps M1 and M2 ran for the shard
  and step M1 read a root version that step M3's precondition admits (step 2): no act outside the volume changes
  its stored format. A `foreign-format` request that the first decision holds takes no exit.
  A request whose active volume the loop reads lost, which the `RetirementRequested` branch of `volume-lost` in
  the device guide `RB-route-device` sends here, takes its exit by the list of
  [RB-correlated-hold step 1](RB-correlated-hold.md#step-1-list-the-zones-impaired-and-lost-volumes), whatever
  cause step 2 read, unless the first decision holds it. This rule applies only where the request's volume id, which step 1 read in the shard
  record, is a volume that list holds in state `error`, impaired or lost: one pass of the list is one
  observation, and on the first a volume in `error` reads impaired, whatever its status reads; a `RetirementRequested` row beside some volume in state `error` does not show that the volume is
  the row's own. A request whose volume the list does not
  show in state `error` takes the rules above. While the match is unread, take neither exit and escalate to `{escalation_owner}` with the request and
  the list. With that volume alone in the list and no held receipt behind the row: exit B, since exit
  A's restart reads the same volume active (step 5), which EC2 lists in state `error`. Exit B waits for the
  loss itself: take it only once the list reads that volume lost, in state `error` on `loss_ticks` complete
  observations in a row, read again on later ticks as step 1 of RB-correlated-hold says. Until then the volume
  reads impaired: take neither exit and read the list again. With another impaired or
  lost volume in the list, or a held receipt: take neither exit yet, since a zone event can return the volumes
  and exit B flips the record to the spare for good (step 6's Rollback row).
  If the request ended by itself with no exit taken, read the lists from while it stood and the receipt's
  history. With a shared-reach `Created` receipt one generation ahead that took no hold or release, the loop can
  flip without either or a zone diagnosis once the other impairment clears, if the loss and replacement still
  pass its checks. Record the span and any flip, mark the span unread if no list was taken, and escalate to
  `{escalation_owner}` with the lists, receipt and shard record.
  Where RB-correlated-hold reaches
  its step 3 through its step 2, behind a held receipt whose request's generation is one above the shard
  record's, the zone's diagnosis is
  [RB-correlated-hold step 3](RB-correlated-hold.md#step-3-diagnose-the-zone). Where that procedure stops at its
  step 2 short of step 3, it reaches no diagnosis: with no receipt ("No item", the case on this tree), with a
  receipt whose request's generation is one above the shard record's and that reads `held: false`, and with one
  whose request's generation is at or below the shard record's, an earlier replacement's.
  Make the diagnosis here in each of the three: open a case with `{escalation_provider}` that
  names every impaired or lost volume of the list, and escalate to `{escalation_owner}` with the list, the
  request and the case id. The request stands meanwhile. Take exit B once the provider's diagnosis and
  `{approver}` find this volume lost on its own evidence, apart from the zone event. Where the provider reports
  a zone event that can return the volumes, or no diagnosis has come, the request stands and the escalation
  carries what the provider reported. Where the diagnosis, here or in step 3 of RB-correlated-hold, finds this
  volume not lost on its own evidence, as when its status checks read `ok` again and its state reads `in-use` or
  `available`, take no exit on the loss: record the diagnosis and read the list again. A request whose volume
  the list no longer shows in state `error` takes the rules above by its cause, with the receipt's rule below
  ahead of an exit B among them, and while the list still shows it there the request stands and the escalation
  carries the finding. For a volume lost alone and for a loss
  behind the diagnosis alike, exit B also waits on the receipt that step 1 of
  RB-correlated-hold read behind the row, `replacement#<shard>`. So does every other exit B this step chooses,
  by a rule above or below and whatever sent the request here, a request that no `volume-lost` page sent
  included: exit B's flip reads the receipt and no listing (step 6), so what follows it over each receipt below
  is the same over a volume that is not lost. Where step 1 of RB-correlated-hold read no receipt for the
  request's shard, read `replacement#<shard>` and the shard record now, as
  [RB-correlated-hold step 2](RB-correlated-hold.md#step-2-read-the-held-receipt) reads them: the row reads
  `RetirementRequested` ahead of the receipt, so the row shows none (`assess` in `failover/zone_loop/plan.rs`).
  Read its request's generation against the shard
  record's before `held` and the phase. A receipt whose request's generation is more than one above the shard
  record's takes neither exit, at any phase, whatever `held` reads and whatever a diagnosis finds: stop and
  escalate to `{escalation_owner}` with the receipt and the shard record, as step 2 of RB-correlated-hold does.
  No loop step writes such a receipt. Exit B's flip reads no generation of the receipt (`unheld` in
  `failover/reconcile.rs`) and raises the record by one, so the receipt would stay above the flipped record and
  pending, and the row of the volume the flip made active would read `ReplacementHeld` where the receipt is held,
  and `Replacing` where it is not and that volume reads any health but available (`pending`, `resumes` and
  `assess` in `failover/zone_loop/plan.rs`). A receipt whose request's
  generation is one above the shard record's and that reads `held: true` is a correlated hold of the shard's
  replacement, and it takes neither exit at any phase, for every cause that chose exit B, until
  [RB-correlated-hold step 4](RB-correlated-hold.md#step-4-release-the-hold) has released it behind that
  procedure's diagnosis; the phase decides behind the release. That step releases only a volume its diagnosis
  found lost: where none did, the hold stays and the request goes to `{escalation_owner}` with the receipt and
  the shard record, as below for a held receipt at `Created` with the spare. The loop writes such a receipt at
  `Open` for a
  loss beside another impaired or lost volume (`replacement` in `failover/reconcile.rs`), and the flip stops only
  over a held one at `Created` with its target: over a held one at `Open` it commits, the record reaches the
  receipt's generation, and the plan reads the hold no longer (`pending`), with no diagnosis made and no
  release. For every other receipt the
  phase decides. Exit B's flip admits every receipt but
  a held one at `Created` with the flip's target (`unheld` in `failover/reconcile.rs`) and one at `Created`
  with the flip's target whose `cause:` reads `owner-lost-unfenced` while coverage page 0 holds no seal over the
  record's generation (`sealed` in the same file, refused `Conflict` behind the two volume record writes), and
  keeps the receipt's
  contents, raising its version by `fence` if it records the displaced volume; a later replacement of the shard
  refuses to start a new receipt over one at `Issued`, or at `Created` with a volume the shard record does not
  name and whose record is short of retired (`prior` in the same file). So take exit B only with no receipt,
  with one at `Open`, or with one at `Created`
  whose volume the shard record names active or spare or whose volume's record reads retired or deleted. With a
  receipt at `Issued`, or at `Created` with another volume whose record is short of retired, take neither exit
  and escalate to `{escalation_owner}` with the receipt and the shard record. A held receipt at `Created` with
  the spare makes the flip refuse `Held`. On a shard of shared reach, where its request's generation is one
  above the shard record's, wait for
  [RB-correlated-hold step 4](RB-correlated-hold.md#step-4-release-the-hold); behind the release, take exit B
  only where the request still admits it. That step releases only the receipt of a shared-reach shard whose
  active volume the diagnosis found lost. Where step 3 of that procedure does not find the shard's active volume
  lost, leave the receipt held, take neither exit and escalate to `{escalation_owner}` with the receipt and the
  shard record. Where its request's generation is at or below the record's,
  step 2 of that procedure releases nothing and no step of either procedure clears the hold: take neither exit
  and escalate to `{escalation_owner}` with the receipt and the shard record.
  Each exit B of this rule, on the list, on the provider's diagnosis and behind a released hold, is the exit of
  a request the first decision does not hold.
  For a fresh acquisition's request (step 2):
  - A retained refusal (`bump` with `unknown`, `write`, a `confirm` or `named` that reads `next` `flip`, a
    `persist` shown retained, and a restart's `local` with `next` `flip`) asks again on every start that reads
    its marker (step 2 states which starts do), and no operator act clears its marker:
    never remove, rename or edit the marker `authority-refused-<hex>` itself, the name with nothing behind its
    digest. A staging entry of the marker is no marker, and two procedures of RB-bind-volume move one, and
    nothing else does. The first is the item on a kept staging entry of
    [RB-bind-volume step 3](RB-bind-volume.md#step-3-bind), for an entry that a kept line with the pointer
    `see RB-bind-volume step 3` names. The second is the move of RB-bind-volume's step U1 ahead of an
    upgraded binary's first owner lock, which waits for no kept line. Each runs under its own guard, reads and
    sync and keeps its own exceptions, among them that a symbolic link under the name is not moved and is
    escalated, and a kept line that names no step authorizes no move. Exit A cannot end it. Exit B needs a
    spare: its
    flip moves the shard to the volume the shard record names `spare` and refuses a record that names none
    (`FlipRefusal::NoSpare`). A retained refusal provisions none, and no road of this build gives a shard a
    spare for it at its first acquisition: creation leaves the record's spare unset (the reconciler's creation
    of a shard, in `failover/reconcile.rs`, refuses a record that names one), a flip leaves it unset, and every
    spare enters through the reconciler's write of a spare, which the zone loop calls for the replacement of a
    volume it judged lost.
    Two shards can meet such a refusal: a new one, and one that has flipped, whose first acquisition runs on the
    spare of that flip. While neither its volume nor its owner's host reads lost, neither gets a further spare on
    this tree. No one makes the records of a shard again that has served, on this volume or on another, and a new
    shard's records stand as they are until the tree holds the road that
    [RB-activation step 5](RB-activation.md#step-5-operator-commands-exist-for-the-gated-steps) asks of the
    change that opens the gate.
    So read `spare` in the current shard record. Where it names none, the request stands with the volume
    retained, and the operator escalates to `{escalation_owner}`. Where it names one, as behind such a
    replacement, the retained refusal is a ground for exit B beside the evidence that a volume cannot serve, and
    only with the proof on the owner that this case asks for below. Exit B stays under every other rule of this step
    and of step 6, and taken on a retained
    refusal it is a declared loss both persons choose on the retention, which says nothing of the volume's
    health, and their record says so. A marker that an earlier build left stays kept under this build, as behind a Confirm
    that the store refused: the code reads every marker the same way (step 2), and this rule holds for it.
    The proof on the owner shows that the owner of the tenure in the shard record has stopped, or that the flip
    shuts it out. Another incarnation of the same host can have made the bump that the record shows and can be
    serving while the request still matches the record. Read the record's `attempts:` line, and take one of these
    four as the proof:
    - The record reads `attempts: 0`. No bump of this generation has committed, and a bump that is still out
      expects a version that the flip's write replaces, so the flip shuts its start out. The proof ends once a
      bump commits.
    - The request is a `write`, a `confirm` or a `named` that step 1 confirmed at the record's own tenure. The
      refused run held the acknowledged bump of that tenure, so it was the tenure's one owner, and it parked with no
      device, which its parked status or that status's entry shows. A captured `Exit::Retire`, a refused `open` line
      and a kept handover do not: a run whose stop was not proven returns the same exit and does not park. For a
      restart's `local` with `next` `flip`, such an entry of this host, this volume and this
      tenure in `{evidence_store}` is the proof.
    - An entry of the host at the record's `(g, 2E)` reads `entries.serving` `withdrawn` or `closed`. An
      authority in either state admits no command again (`failover/serving.rs`).
    - The owner's instance, the one that the volume record binds to this host's live attach, reads `terminated`,
      or reads stopped by the two reads of
      [RB-host-replacement step 4](RB-host-replacement.md#step-4-retire-the-old-host), the one on hibernation
      among them.

    The read of a process's end on a running host is `TBD - BLOCKS EXECUTION` (no owner process or supervisor ships on
    this tree). A report of the host with no entry for the shard is no proof: the agent seals a status only for 3 s
    after it arrived (`STALE_US` in `host/agent.rs`), a later status of the volume, as the refused start's own, takes
    its place, and a report holds 128 entries at most (`MAX_ENTRIES` in `failover/report.rs`). The marker, the park of
    a run that refused on a `bump` with `unknown`, and a report that cannot be read are no proof either. At `E > 0`
    the flip by itself stops no owner that serves: it serves on until its poll reads the flipped record. With none of
    the four, take neither exit on the retained refusal: retain the volume and escalate to `{escalation_owner}` with
    the request, the shard record and the reports read. Where an entry reads `serving` at the record's `(g, 2E)`, that
    one claim holds the retirement back, and the volume stays in service. It does not prove that the owner lives. A volume that this step finds lost by its rule on the loss takes its
    exit by that rule, which asks for no proof on the owner.
    A `confirm` with store class `regression`, `namespace` or `withdrawn` ends its park by itself, plain or
    wrapped in `retention`: the host's store client withdrew, so the park's first role read is refused there
    and ends the incarnation (`Rerun::Records` in `host/exit.rs`, `wait_with` in `host/serve.rs`), and no
    process asks for the request any more. The marker of the plain form stays, and a later start that reads it
    asks again. The cause is the host's withdrawn client, which no exit of this runbook removes. The entry
    points of [RB-store-degraded](RB-store-degraded.md) for a host, whose restore checks apply to `regression`
    and `namespace`, read `entries.watermark` on a report entry, and the parked entry of a fresh acquisition's
    request reads it `unavailable` (step 5). Where a report of the host carries another entry that reads it, take that entry there
    with the evidence in hand. With none, escalate to `{escalation_store}` with the request as step 1
    confirmed it, the shard record and the store class. This is the one road of a fresh acquisition
    whose store client withdrew, which
    [RB-blocker](RB-blocker.md#a-fresh-acquisition-that-refused-with-no-retirement-request) names for a
    `confirm` of store class `log` as well. A `bump` with `unknown` takes it too where the store client withdrew
    while the start settled the bump: the entry reads store class `unknown` and does not name the withdrawal. The
    first role read that the park attempts on a withdrawn client ends the park, unless a stop request ends it
    ahead of that read. The process can stand still between its parked status and that read, so an entry that
    still stands one view period later does not show that the client is usable.
  - A cause in the host's state directory or in the store that is not retained and left the record at `E = 0`
    (`local`, and a `bump` whose store class is none of `unknown`,
    `log` and `regression`) does not show that the volume cannot serve and is no ground for exit B. Its
    host-local fault takes exit A. A `bump` with `log` or `regression` left the record at `E = 1` and has the
    case below.
  - `bump` with store class `log` or `regression` takes neither exit, and its request does not stand. The store
    committed the bump, which left the record at `E = 1` before the own pair asked for the reservation, and the
    host's store client withdrew on it: the client refuses every later request. The park's first role read is
    refused there and ends the incarnation (`Rerun::Records` in `host/exit.rs`, `wait_with` in `host/serve.rs`),
    and the request ends with it, ahead of the park's first period: the park offered its status once, so the entry
    may reach no report (step 1). The cause is the host's watermark
    alarm, which no exit of this runbook removes. Route the case on the parked entry's `entries.recovery.check`
    `bump` beside `entries.recovery.store` `log` or `regression`: the entry's `entries.watermark` reads
    `unavailable`, since the incarnation's `begin` builds the entry from the recovery part (`fresh_request_status`
    in `host/recover.rs`), with no reading of the client's watermark alarm; `Status::parked` keeps the entry, and
    the park publishes it. Where a report of the
    host carries an entry of the host's client that reads `entries.watermark` `log`, follow
    [RB-store-degraded step L1](RB-store-degraded.md#step-l1-read-the-withdrawal), a host owner's
    withdrawn client: `log` is the host's failed watermark log, which that step reads, and its Deviation
    sends `regression` or `checkpoint` to the store restore. With none, retain the volume, take neither exit and
    escalate to `{escalation_store}` with the request as step 1 confirmed it, the shard record and the store
    class, the same road.
  - A cause that left the record at the attempt that the request's target names, before the own pair asked for the
    reservation, takes no exit B
    while nobody holds: `host-id` and `register`. The next start
    reads `E > 0` and takes the restart sequence. With nobody holding,
    it refuses `unheld` at its Report #1 with no flip request, and the same start then finishes the acquisition under
    one more bump, with a Register and an Acquire of its own
    ([RB-blocker](RB-blocker.md#what-the-start-tries-by-itself)). So where the cause is a host-local fault and it is
    removed, exit A's restart ends the request and brings the shard back. While the cause stands, a `register`
    that fails again asks for the retirement at the next `E`, and a `host-id` that fails again holds the restart ahead
    of its first Report with no request. Where a term of the finishing start's admission refuses on what it read, it
    parks `unheld` with no request (NO-HOLDER-HOLD in `failover/restart.rs`), and its entry reads `entries.phase`
    `parked` and `entries.ended` `refused`: escalate to `{escalation_owner}`. An `unheld` entry that reads `starting` and
    `rerun` is no park: an admission read got no answer or showed a holder, and the next start tries again. A first run's first Report follows its Acquire (`acquire_recorded` in
    `failover/fresh.rs`), so none of its refusals here read the reservation, and a finishing start read nobody holding at
    its own Report ahead of its Register: the entry does not say whether another
    pair took it behind the refused step, and the read of the device's registrants that would is
    `TBD - BLOCKS EXECUTION`. Where another pair holds, the restart's Report #1 judges that table as the
    `acquire` case below states: for a holder the volume record does not list it refuses `not-holding` on that
    holder and repeats the request while the holder stands, and the rules at the head of this Action apply to
    the holder as the cause.
  - An `acquire` request is held to the same rule until a read of the device's registrants shows who holds:
    that read is `TBD - BLOCKS EXECUTION`, and the entry names the check and not the Acquire's device status
    (step 2). Where nobody holds, the restart refuses `unheld` as above. Where the own pair holds, the card took
    an Acquire that had missed its deadline, and the restart's self preempt goes on from it as after `report`.
    Where another pair holds, the Acquire ended in a Reservation Conflict. For a holder the volume record does
    not list, the restart's Report #1 refuses `not-holding` on that holder and repeats the request while the
    holder stands (`disposition` in `failover/restart.rs`), and the rules at the head of this Action apply to
    the holder as the cause. For a holder the volume record lists for another attachment, that Report asks for
    no flip: `admit` in `failover/restart.rs` takes the lineage arm's preempt where the volume record pins the
    pair to another host's live attach or to the ended entry the takeover fence marked
    (`preemptable` in `failover/records.rs`), refuses `unfenced` where the pair pins another host's latest
    entry, ended with no mark, and refuses
    `recorded-holder` for every other listed pair, one recorded for this host included
    ([RB-blocker](RB-blocker.md#a-recorded-holder-hold)).
  - A `not-sole` request is held to the same rule until a read of the device's registrants shows which Report it
    had: that read is `TBD - BLOCKS EXECUTION`, and the entry names the check and not the Report's reading. Where
    the Report showed no reservation, or the own entry absent or not holding, and no registrant but the own pair
    and pairs the volume record lists, nobody holds and the restart refuses `unheld` as above. Where it showed a
    holder, a second record of the own host or a registrant the record does not list, the restart's Report #1
    judges that table again and repeats the request while the cause stands, and the rules at the head of this
    Action apply to the cause.
  - A `report` request follows a completed Acquire: the own pair held when the Report failed, and the cause is
    that failed Report. The rules at the head of this Action apply to it: a host-local fault takes exit A, and
    evidence that the volume itself cannot serve takes exit B. Exit A's restart sends no Acquire and judges the
    reservation at its Report #1. While the own pair holds, its self preempt goes on from it. Where nobody holds
    by then, it refuses `unheld` as above. A Report that fails again holds the volume with no flip request
    (DEVICE-FAILURE-HOLD in `failover/restart.rs`): the fault remains, and a rerun follows its removal.
  - A `persist` that is not shown retained takes neither exit. Neither does `retention`, in
    either form (step 2). Where it wraps `bump`, its bump can still commit after the refusal, and exit A's
    restart ends the request. While the record holds `E = 0` the next start runs the fresh path again beside
    that open bump, and where the marker landed behind its failed write (step 2) that start refuses `persist`
    with `next` `flip`, a retained refusal, which the first case of this list rules. Once a bump commits the
    next start is a restart, and it comes with no operator act: the parked process reads the restart role at
    its next role read and ends as a rerun (`wait` in `host/serve.rs`), unless that read fails on a usable store
    client or returns the retired role, on which the park goes on. The record at the bumped attempt shows the bump
    alone: record the park's end only where it was observed, and refer a successor's retained refusal only on
    evidence of that run. Where it wraps `write`, `confirm` or
    `named`, the record holds the attempt of that run's bump and the next start is a restart as well, once a role read decodes the
    shard record: while the record does not decode, as behind a `confirm` whose reread did not decode, each
    start stops at its role read (step 2). The refusal removes the local
    record
    when its marker write fails (`retain_refusal` in `bind/authority.rs`); where that removal succeeded, the
    restart finds no local record, refuses `Local::Absent` and asks for nothing, so exit A's restart would end
    the request and recover nothing. A removal that fails at the
    directory's open or sync follows its unlink, and the restart refuses `Local::Absent` as well. Where it
    failed at the unlink, the local record remains: the restart loads it, refuses `local` with `next` `flip`
    where it reads the marker that landed (`local` in `bind/authority.rs`), which the first case of this list
    rules, and otherwise goes on. Where the shard record names a checkpoint the volume's layout cannot hold, as
    behind a `retention` that wraps such a `named`, the restart parks as `named` ahead of its first device
    command and of its bump (`completable` in `failover/restart.rs`): it requests nothing and leaves the
    record as it stood. Otherwise it goes on to its device steps and, where they pass, judges the reservation
    at its Report #1. Such a request is admitted while the shard record holds the tenure that its target names, which
    ends where such a restart's bump commits. The
    entry does not say which, and reading the owner host's state directory is `TBD - BLOCKS EXECUTION`. A
    `retention` that wraps `bump` is
    no ground for exit B either: it shows a store write of unknown outcome and a failed marker write, and
    nothing of the volume. In each of these cases the request stands while the entry reads it, at `E = 0` for
    a `retention` that wraps `bump` and at its target's attempt for one that wraps a later refusal; escalate to
    `{escalation_owner}`. A `retention` that wraps `write`, `confirm` or `named` stands at that attempt while its
    process stays parked, and a restart follows only a new start of that process. One such park ends by itself,
    as the first case of this list states for a `confirm` whose store client withdrew. A `retention` request
    that
    wraps `bump` does not stand once a bump has committed: the restart that follows decides. Where that
    restart refuses `Local::Absent`, it asks for nothing and parks, and its park supplies no entry for that refusal
    ([RB-blocker](RB-blocker.md#a-record-read-failed-or-a-host-local-refusal)): no request is left to serve or
    to escalate; record the `retention` entry and take the host-local refusal through that section, by the
    evidence it names. Where the restart refuses `local` with `next` `flip`, it raises a request of its own
    on a retained refusal, which the first case of this list rules. Where it refuses a check of a Report that
    requests the flip (an observed `not-holding` at its Report #1, or an observed `not-sole` at its Report #2,
    behind its bump), it raises a request of its own on that Report. For either, return to step
    1 with evidence of that restart: no entry carries its request, its incarnation hands that request to the
    caller of the driver, step 1 opens on a kept handover, and the command that reads one is
    `TBD - BLOCKS EXECUTION`. Record for it what exists, a kept handover or a capture, and that no entry does.
    A Report #1 refusal with no flip, as `unheld`, `first-report` or
    `recorded-holder`, renews no request and takes
    [RB-blocker step 3](RB-blocker.md#step-3-open-the-section-of-the-check) by its check and `next`.
- **Expected invariant:** exactly two exits exist.
- **Timeout:** none.
- **Deviation:** neither applies, as for a store cause that no operator act removes and for a registrant cause:
  the request stands and the volume stays retained; escalate, for a registrant cause to `{escalation_owner}` with
  the evidence for this request. With no owner entry for this request, send the shard record, the target source that
  step 1 used with what ties it to this incarnation, and the evidence step 2 used to identify the registrant cause.
  Include a
  refused `open` line only if it passes step 1's line check for this request. Give the Action's registrant case if
  those reads show it; otherwise record that the case is unread. With an owner entry for this request, escalate with
  step 2's labels and that entry, and with the Action's registrant case where those reads show it. They do not always
  show it, and the escalation then carries the label alone. A registration under an ended key waits for a serving
  owner. Where the request has an owner entry and the reads of step 5's Precondition hold for it, which puts the table
  at or below
  `owner.registrant_max`, go to [step 5](#step-5-exit-a-restart-the-owner-unit): its restart starts the
  requester's next tenure, the issuer of the removal (step 4's Action). Above that count, and until those reads
  exist, the request stands here. Every other registrant cause, one whose case the reads do not show included,
  waits on nothing this procedure can name: the escalation decides.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** the choice and its reason.

### Step 4 (exit A): Remove the cause

- **Effect:** IRREVERSIBLE for the detached attachment, TWO-PERSON-REQUIRED
- **Precondition:** step 3 chose exit A; `{approver}` checked step 2's label on the owner's entry for this request
  in a fresh report issued after the decision. The entry identifies the request and names no process, so the check
  shows nothing of which process runs now. A request parked before service with no owner entry has no
  such label, and step 5 does not restart it: this step removes nothing for it. Retain the volume and escalate to
  `{escalation_owner}` with the evidence in hand.
- **Target proof:** the cause step 2 named, reread on a report issued after the decision: the registration's key, or
  the attachment's instance, against the volume record. The reread identifies the cause and the request, and not the
  process that runs now. A request parked before service with no owner entry stops at
  the Precondition, so this reread is made for a reported request alone. An attachment whose instance the volume
  record lists in no entry is step 2's unbound attachment: return to step 3 and take exit B. If no fresh read
  confirms the cause, remove nothing, retain the volume and escalate to `{escalation_owner}`. For a reported request,
  reread the shard record right before removal. Compare its generation, owner, active volume and attempt with the
  values on the record step 1 used to confirm this request. If any differs or cannot be read, remove nothing and
  return to step 1's target check.
- **Action:** by cause, each `TBD - BLOCKS EXECUTION` on this tree (no production command reaches a device's
  registrants or sends `DetachVolume`). A registrant, whether a registration under an ended key or a foreign
  registrant, is not removed while the request stands, and this step removes nothing for it. Step 3 sends a
  registrant cause to its Deviation for that reason, so one reaches this step only where the Target proof's
  reread finds it. The one issuer of a registrant's removal is the serving owner past its fencing boundary, on a
  poll whose verdict continues (`EndedPreempt`), and
  [RB-hold-device step F2](RB-hold-device.md#step-f2-remove-the-registration-and-let-the-restart-run-again)
  opens its target proof with that issuer: a shard record that names the host owner, and that
  owner passing [the serving check](README.md#the-serving-check), at the record's tenure `(g, 2E)`. The check names that tenure, and the owner's own poll decides. A registration under an ended key waits for
  that poll and for nothing else: the code names no other issuer. That issuer removes no other registrant: it
  refuses a key under which a registrant holds, and a key whose registrant the volume record neither records nor
  classes `Registration::Ended` (`EndedPreempt`). So a holder the volume record does not list, and a foreign
  registrant while the record classes it so, wait on nothing, and the escalation decides (step 3's Action). The
  requester of a registrant cause does not reach the serving state while its request stands. An authority emits
  the request on its move to `withdrawn`, or when it is already withdrawn (`Machine::withdraw` in
  `failover/serving.rs`); a withdrawn authority admits no command and moves only to
  `closed`, and its process parks as `Exit::Retire` (`withdrawn` in `host/serve.rs`). If a restart sequence, a fresh
  acquisition or a bring-up short of `Live` parks on the request, that incarnation does not serve. A parked process
  holds no device and issues only role reads (`Exit::parks` in `host/exit.rs`, `wait` in `host/serve.rs`), and step 5
  needs it still parked. So only a tenure later than the request's reads `serving`, and the count of the device's
  registrants decides whether one can. Reading that count is `TBD - BLOCKS EXECUTION`
  ([RB-hold-device step F0](RB-hold-device.md#step-f0-tell-a-table-at-the-bound-from-one-above-it)); on a serving
  owner's entry the label stands in for it: `excess` reads a count above `owner.registrant_max`, and `foreign-holder`
  and `foreign-registrant` one at or below it (step 2).
  - At or below `owner.registrant_max`, where the Report shows a type-2 reservation that this owner's pair
    holds, no other row carries this owner's host ID, no key stands under two host IDs, no row carries an
    all-zero host ID or a key whose epoch or incarnation is 0 or `0xFFFF_FFFF`, and every other
    registrant holds nothing and is a pair the volume record lists or one it classes
    `Registration::Ended`: the issuer is this owner's own next tenure. Its restart admits those registrants at
    its Report #1 (`admit` in `failover/restart.rs`),
    bumps, takes the self preempt and serves, and each continuing poll of that tenure removes the registrations
    under one key that
    [RB-hold-device step F1](RB-hold-device.md#step-f1-find-the-registration-under-an-ended-key) qualifies:
    step F1 classes every registrant under the key as a registration under an ended key, the serving owner's
    pair is the sole holder, and the volume record ties the key to ended entries only. Remove nothing here and
    go to step 5 on that classification (step 5's Precondition). Its restart leaves the record at the next `E`,
    so step 1 then reads the request stale, and the removal is step F2's, under that step's own proof. Where
    Report #1 refuses for type 1 or 3 to 6, one key under two host IDs, or an identity outside the codec, the
    restart stops before its bump, and inside the bound the request takes the rule for every other case below.
  - Above `owner.registrant_max`, the `excess` request of step 2: no issuer exists under any tenure. The
    removal takes a Report whose count is above the bound as no observation of the holder and refuses it,
    whoever serves (`EndedPreempt`). This owner's restart refuses before its bump (step 5's Deviation), and a
    takeover refuses at its Report #1. Remove nothing and do not go to step 5: the request stands at the
    escalation, and step 2 keeps it from exit B.

  In every other case, and inside the bound until those reads exist, remove nothing, leave the request pending
  and escalate to `{escalation_owner}` with the shard-record read and, if step 2 had an entry for this request,
  that owner entry and its labels. If you can tie a complete, unjoined refused `open` line to this owner, boot, volume
  and incarnation, send it with the shard-record read only if it passes step 1's line check. Include this
  incarnation's parked status labelled `retire` if you have it. Do not wait for the line or the status. If the restart
  sequence parked on a retirement request, it supplies no new entry or labels. If a fresh acquisition or a bring-up
  short of `Live` parks on the request, its parked entry supplies `entries.recovery.check` for a fresh acquisition
  and, for a bring-up, `entries.metadata` beside the authority's state, its flip flag and its withdrawal label, and
  no registrant or enumeration label. A bring-up's request has one of two origins, an authority that stands over a
  volume of another format or an authority that withdrew with a flip request: read the second by `entries.flip`
  true, and infer no cause from a label the entry does not carry. Use a
  refused `open` line for the parked run's cause only if it passes step 1's line check for that run. On a matching
  line, read the
  sequence's refusal for a restart or fresh acquisition. For a bring-up, read its open outcome before `Live`, not a
  withdrawal's cause. Escalate without the line if none passes. An entry kept for the earlier request describes only
  that request. On this tree no production binary issues the removal for any tenure: an owner's poll issues it only
  from an owner process whose duties hold a `StandbyGate`, and that gate and `HostGate` are constructed in test builds
  and, under the lab cfg `kestrike_lab`, in a lab build, which no shipped binary is
  ([RB-activation](RB-activation.md)). A foreign attachment is detached with the command the activation change names;
  a host-local fault is repaired by the host's own procedure, which never removes, renames or edits the marker
  `authority-refused-<hex>` itself; a staging entry of it is moved by two procedures of RB-bind-volume alone:
  [RB-bind-volume step 3](RB-bind-volume.md#step-3-bind)'s item on a kept staging entry, for an entry that a
  kept line with the pointer `see RB-bind-volume step 3` names, and the move of RB-bind-volume's step
  U1 ahead of an upgraded binary's first owner lock, which waits for no kept line.
- **Expected invariant:** the owner's next Report or listing no longer shows the cause.
- **Timeout:** `{recovery_wait}`.
- **Deviation:** the cause stays: return to step 2. A registrant cause is no deviation: inside the bound it goes
  to step 5 on step F1's classification, and in every other case the request stands at the Action's escalation.
- **Retry or reconcile:** repeat the whole target proof, and `{approver}`'s check of it, ahead of each further
  removal.
- **Rollback or roll-forward:** none for a detach. A registrant cause removed nothing.
- **Evidence:** both persons, the cause before and after.

### Step 5 (exit A): Restart the owner unit

- **Effect:** IRREVERSIBLE, TWO-PERSON-REQUIRED
- **Precondition:** step 4 removed the cause, or the cause is a registrant, which step 3 sent to its Deviation,
  and the reads of step 4's first case hold: a Report of the device and a read of the volume record after it,
  both issued right before the restart, show a type-2 reservation, at most `owner.registrant_max` registrants,
  this owner's pair the one holder, this owner's host ID on the row of that pair and on no other, no key under
  two host IDs, no row with an all-zero host ID, no key whose epoch or incarnation is 0 or `0xFFFF_FFFF`, and
  every other registrant a pair
  the volume record lists or one that test 4 of
  [RB-hold-device step F1](RB-hold-device.md#step-f1-find-the-registration-under-an-ended-key) classes
  `Registration::Ended`. A second row with this owner's host ID puts the table outside this case, also where its
  key is an ended attach's and test 4 classes it `Registration::Ended`: the restart counts every row that
  carries its host ID, whatever the row's key, refuses a Report with more than one at its Report #1, ahead of
  its bump, and asks for the retirement again as `not-holding` (`NotSole::DuplicateOwnRecord` in
  `Report::verdict`, `failover/evidence.rs`; `Restart::run` in `failover/restart.rs`). The serving owner's
  removal refuses such a table as well (`EndedRefusal::OwnRecord`). With that row the request stands at step
  3's escalation, under that step's rule for a `duplicate-own-record` cause.
  Where Report #1 refuses for type 1 or 3 to 6, an identity outside the codec, or one key under two host IDs,
  even if the record lists one pair and test 4 would class the other `Registration::Ended`, the restart stops
  before its bump and asks for retirement again as `not-holding`. Leave the current request at step 3's
  escalation unless its loss rule applies: step 4 removes nothing for this cause. A row outside the identity
  codec is one whose host ID is all zeros, also where it stands alone under an ended attach's key and test 4
  classes it `Registration::Ended`, or one whose key holds 0 or `0xFFFF_FFFF` in its epoch, bits 63 to 32, or in
  its incarnation, bits 31 to 0 (`Exhid::new` and `Key::decode` in `failover/identity.rs`).
  That Report's read is `TBD - BLOCKS EXECUTION` (step F1): until it exists the second
  case does not start, and the request stands at step 3's escalation. `{approver}`, who approved step 4 or
  checked those two reads, agrees to the restart. Before that agreement, use the scan in
  [RB-orphan-cleanup step 2](RB-orphan-cleanup.md#step-2-prove-the-target-by-the-stores-records) to its last page and
  read each `shard#` record. List every other shard whose record names this host owner and a standby on another host;
  keep each listed record with its `ver`. The health bit is host-wide: if it turns false, those standbys can receive
  nominations. The scan is not a snapshot of the roles at the restart. Keep also the read of each record that names
  this host owner and no standby. Do not restart on an incomplete list or an unread record, on a list of more than
  `{stall_stop_max}` shards, or beside a listed standby that is not live by the reads of
  [RB-blocker step T2](RB-blocker.md#step-t2-stop-the-stalled-owner-process): the request then stands at step 3's
  escalation with the volume retained, so escalate to
  `{escalation_owner}` with what was read.
- **Target proof:** for a reported request, a shard-record read and a host report, both issued right before the
  restart, show the host named owner and an entry of this request. The two reads identify the request and not the
  process that runs now: a sealed parked entry shows only that the host's agent received the parked status, and
  another run of the volume can stand by the time of the stop. Where the status stands in the agent's table at the
  seal, that receipt lies at most `STALE_US` (3 s) before the seal. The agent keeps a served tenure's parked status
  whose entry counts a refused capture start and that no report has carried since the park began, once a later
  run's first status takes its place, and the next report sealed within the restart grace carries that entry in
  the place of the later run's own
  ([RB-route-recovery](RB-route-recovery.md#a-capture-start-refused-while-a-publication-is-owed)): the receipt of
  such an entry lies further back, and a later run of the volume has started. So the restart
  is bound to the run under check: its stop names that run, by its process id and its incarnation, and ends no other
  process. The command that conditions the stop on that run is `TBD - BLOCKS EXECUTION` (no supervisor ships on this
  tree); without it, make no restart on the two reads. For a request parked before service without an owner entry, a
  restart's among them, do not wait for
  one or restart on an earlier capture or handover; retain the volume and escalate to `{escalation_owner}` with the
  evidence in hand. For the reported request, compare the generation, owner, active volume and attempt on that
  shard-record read with the values on the record step 1 used to confirm this request. If any differs or cannot be
  read, do not restart; return to step 1's target check.
- **Action:** restart the owner unit on that host: `TBD - BLOCKS EXECUTION` (no owner process or supervisor ships
  on this tree). The mark stands until a supervisor conditions the stop on the run under check (Target proof). A stop
  ends the parked process; the next incarnation reads its role from the shard and volume
  records. While the shard record holds `E = 0` it runs the fresh path again (`Fresh::run` in
  `failover/fresh.rs`); at `E > 0` it runs `Restart::run` from step 1, warm on the same volume when the record
  names a checkpoint. Step 3 sends to this exit fresh requests that parked before their bump, so both occur. A
  restart on step F1's classification runs `Restart::run`, since a registrant cause stands at `E > 0`. The polls
  of the tenure it starts then remove the registrations under each key step F1 qualifies (step 4's Action): that
  removal is the serving owner's own and no act of this step.
- **Expected invariant:** the restart reads the same volume active; no volume is created. After a restart on
  step F1's classification the owner passes [the serving check](README.md#the-serving-check) at the next `E`, and its `entries.registrants` reads
  `ended-registrant` until its polls removed every registration under an ended key. Once `RESTART_GRACE_US` plus
  `{takeover_wait}` have passed since the stop, run that scan again and reread the shard record of each other shard
  whose record named this host owner before the restart, listed or not, and of each that the second scan adds; keep
  every read. That scan and its referrals stay due at that time, also where the request has left this step by then. A
  standby designated behind the first scan can have taken its shard over, and the record then names no
  standby at either read. An unchanged `(g, owner, E)`
  shows no
  takeover between the reads even if `ver` rose. A takeover of the listed tenure keeps the generation and active
  volume, names as owner at `E + 1` the standby on the record it read and clears the standby. A planned transfer
  writes those same fields but needs a named checkpoint and room for two attempts. If `ver` rose by one and the
  records show just that change where the first record ruled out a transfer, the takeover committed. A fresh report of
  the named owner identifies a takeover between the reads if its owner entry for that shard and active volume matches
  the reread's tenure, that tenure is later than the first read's, and the entry reads `entries.recovery.kind`
  `takeover` and `entries.recovery.outcome` `completed`. At the listed generation and active volume, one attempt above
  the listed tenure, this shows direct succession; a later takeover does not identify the write out of the listed
  tenure. Otherwise identify a takeover only on separate evidence of its write between the reads. If the reads cannot
  be compared or the evidence does not decide the change, record what was read and leave the takeover unconfirmed. The
  host's `health` does not decide it. Where a reread shard names another owner than before, or the evidence confirms a
  takeover into the reread tenure, and that owner does not pass
  [the serving check](README.md#the-serving-check) at the reread's tenure, open
  [RB-blocker step 1](RB-blocker.md#step-1-find-the-blocked-shard) for it.
- **Timeout:** `{restart_wait}`.
- **Deviation:** if the next incarnation asks for retirement again or shows a retained refusal, return to step 1's
  target check. Do the same once at `{restart_wait}` if `Starting` is all you have from this incarnation or nothing in
  hand identifies its outcome. On that return, reread the shard record; if its fields are readable and a target source
  of step 1's list gives the request's `(g, owner, E)` for this incarnation, compare that
  target with the record as in step 1. Go to step 2 only if step 1 confirms this request. Stop on a stale request. If
  that check leaves the request unconfirmed, including when a needed read is `TBD - BLOCKS EXECUTION`, stop at step 1:
  retain the volume, escalate to `{escalation_owner}` with the evidence in hand and take neither exit. If the active
  volume's owner took the restart path (`E > 0` at the role read) and that sequence parked on the request, `Starting`
  can be its last status. Take any kept handover of its request, or separate capture of its parked status labelled
  `retire`, to step 1. The park supplies no entry for that request and no cause labels for step 2. Read the cause on a
  refused `open` line only if it passes step
  1's line check for the new incarnation. Otherwise treat the line as unread. An entry kept for the earlier request
  does not establish the cause of this one. If the fresh path (`E = 0` at the role read), or a restart
  that went on to finish an interrupted first acquisition (`E > 0` there), parked on the request, or
  bring-up parked on it short of `Live`, the park offers, ahead of each of its waits, a parked status labelled
  `retire` with the request's entry: read the new incarnation's entry on a fresh report. A report carries the entry
  only while the host agent's last receipt of the status is within `STALE_US`, no later status of the volume has
  replaced it and the entry fits under the cap of 128 entries, so a report without it does not show that the park
  ended. The host report carries that entry and not the status's target. If you already have a separate
  capture for this volume and incarnation, take it
  to step 1. Apply step 3's retained-refusal rule only if step 1 confirmed the target of the new incarnation's request
  and the cause step 2 identified for that same request is one step 3 lists as retained. `local` with `next` `flip` on
  restart describes the refusal when the sequence reaches it, not a field its park supplies: the restart's handover
  carries that check. `persist` with `next` `flip` on fresh acquisition reads on the parked entry of that acquisition.
  Neither an `unheld` nor an `unobserved` restart refusal renews the earlier process's flip request. An `unobserved`
  refusal that ends held hands its host one entry, and `hold-device` pages once where a report carries it: the absence
  of a page does not exclude that refusal. An `unheld` refusal ends in one of two ways,
  and `entries.phase` with `entries.ended` tells them apart ahead of RB-blocker's steps U1 and U2. `starting` with
  `rerun` is no park, and the next start follows by itself. `parked` with `refused` is the park: it
  publishes a parked status with one owner entry whose recovery part reads outcome `refused`, check `unheld` and
  next `hold` (`unheld_status` in `host/recover.rs`). A host report can carry that entry only while the agent's last
  receipt of the status is at most `STALE_US` (3 s) old. Inside that time a later status of the volume that holds no
  such entry, as the next start's `Starting` status, takes its place, and a report whose cap of 128 entries the
  rows ahead of it fill leaves it out. The alarm row `hold-no-holder` reads the entry's `entries.recovery.check`
  and pages on the first
  report that carries it ([RB-blocker](RB-blocker.md#a-restart-that-finds-nobody-holding)). Read the refused `open` line only if it passes
  step 1's line check for this run. Step 1 gives the command that shows it. Where that entry
  has left the report, its absence does not rule the `unheld` check out. With `restart::Check::Unheld`, the restart finds nobody
  holding among the admitted registrants and
  calls for a park, and the park stands only where the same start could not finish an interrupted first acquisition
  ([RB-blocker](RB-blocker.md#what-the-start-tries-by-itself)). A rerun over the same reservation and records
  refuses again. [RB-blocker step U1](RB-blocker.md#step-u1-confirm-the-reservation-state) names the device read to
  confirm that nobody holds. With `restart::Check::Unobserved`, the restart selects `Exit::Held`, which does not park.
  In one `excess` case Report #1 counts one above `owner.registrant_max` with this owner's pair holding beside rows
  the volume record admits. The restart refuses before its bump while that table stands.
  [RB-hold-device step F0](RB-hold-device.md#step-f0-tell-a-table-at-the-bound-from-one-above-it) names the device
  read for the count. Both device reads are `TBD - BLOCKS EXECUTION`. Stop here with the volume retained. Escalate to
  `{escalation_owner}` with the shard-record read, any host report in hand and the line if it passes step 1's line
  check for this run; otherwise escalate without it.
- **Retry or reconcile:** none beyond one restart per removed cause, or per classification the Precondition
  read.
- **Rollback or roll-forward:** none. The sequence's bump consumes one attempt of the generation, and what it
  wrote after the bump stands where it was written. In the store: the fences of the coverage pages, and the fresh
  path's confirming write. On the device: the restart's preempt and, on the lineage arm, its Register; the fresh
  path's host ID, Register, Acquire and activation write. A later restart or a stop returns none of them
  (`Restart::run` in `failover/restart.rs`, `Fresh::run` in `failover/fresh.rs`).
- **Evidence:** both persons, and what the restart left: its report entries where it published any, and its kept
  handover where it parked on a request of its own and a keeper holds one (the read of a kept handover is
  `TBD - BLOCKS EXECUTION`, step 1). Record which of the two was not obtained. An entry kept from the earlier request
  is that request's, and is recorded as such. If no owner entry for the new incarnation was read, keep any report in
  hand or note that no report was in hand. At `{restart_wait}`, record if `Starting` was all that was in hand or
  nothing identified the outcome. Keep the shard record if read and any separate capture of this run's `Exit::Retire`
  or parked status labelled `retire` whose source ties it to this owner, boot, volume and incarnation. Include a
  refused `open` line only if it passes step 1's line check for this run.

### Step 6 (exit B): Declare the loss

- **Effect:** IRREVERSIBLE, TWO-PERSON-REQUIRED
- **Precondition:** step 3 chose exit B; `{approver}` checked steps 1 and 2. A shard that
  [RB-blocker step U2](RB-blocker.md#step-u2-operator-exit-of-an-unheld-reservation) sent here comes with no
  request: its Precondition is that step's, and each rule of this step on the request reads the shard, the
  `(g, owner, E)` and the active volume of the shard record that both persons read. Step 3 chooses exit B for a
  request its first decision does not hold: a `foreign-format` request whose root version step M1 read as
  `0x8005` or could not read has no exit B, also where its active volume reads lost, and a newer build's root,
  above this build's `VERSION` and not `0x8005`, has no exit B while a rollback is open.
  Single reach: this exit B step is for a shard of shared reach (`Reach::Shared`); for a shard whose record states
  single reach (`Reach::Instance` or `Reach::Attached`), stop and escalate as [RB-blocker's single-reach
  stop](RB-blocker.md#a-single-reach-device-that-is-not-the-recorded-one) states.
- **Target proof:** a shard-record read issued now holds the request's `(g, owner, E)`, or `E + 1` for a
  recovering request, with the request's volume active (`Retirement::admit` in `failover/retire.rs`), and names a
  spare whose control-plane attachment listing holds its standby host's instance alone (LISTED-SPARE, the caller's
  check of `Reconciler::flip_for`). For a request that step 1 confirmed on a kept handover, show now as well, right
  before this attempt and before every retry of it, that the handover's run is still the latest run of the volume
  (step 1): any later run supersedes the handover, and the read that shows the latest run is
  `TBD - BLOCKS EXECUTION`. For a request that step 1 confirmed on a restart's captured `Exit::Retire` or captured
  parked status, where evidence now in hand shows a later run than that capture's, take that run to step 1 instead of
  attempting or retrying the flip. The request's `(g, owner, E)` is the target that step 1 confirmed, and no
  target read from the shard record at this step stands in for it. That target is the paged request's only
  where the entry that step 1 read is the entry of the alarm's series in the firing report, which the firing
  names by writer host, writer boot and sequence; step 1 does not bind its target to that report, so the
  release command stays `TBD - BLOCKS EXECUTION` on that ground as well, and a later entry that reads
  `entries.flip` true is a request of its own. Read now as
  well, right before this attempt and before every retry of it,
  `replacement#<shard>` beside that shard record, and apply step 3's rule on the receipt to this read, the
  request's generation first and then `held` and the phase: the flip reads the receipt at call time and stops only
  over a held one at `Created` with its target (`unheld` in `failover/reconcile.rs`), so a receipt that moved
  behind step 3's read, as from `Open` to `Issued`, passes it. This read is the operator's check and binds
  nothing: the Action states what the release command must carry of it. Where that receipt reads `Created` with
  the spare as its volume, read now as well, right before this attempt and before every retry of it, the spare's
  `Size` and `Tags`
  (`aws ec2 describe-volumes --profile {ec2_read_profile} --region {region} --volume-ids <volume id>`), and hold
  them to the rule the zone loop holds its own flip to (`listed_layout` in `failover/zone_loop/plan.rs`): the
  capacity leaves the receipt's layout two payload units or more, and the volume's one `kestrike:layout` tag
  states that layout. The layout's four fields are `units`, `slots`, `slot_units` and `entries`, and the tag
  states them as four decimal numbers joined by `/`, in that order (`LAYOUT_TAG` in
  `crates/kestrike-aws/src/ec2/actions.rs`). Each number stands as plain digits, with no sign, blank or leading
  zero, so the tag's `Value` equals that text character for character, and each item of `Tags` shows one `Key`
  as text of one character or more. `units` counts 4096-byte units, and `Size` counts GiB of 262,144
  such units each, so the capacity passes where `Size` times 262,144, less `units`, is 2 or more: for a `Size`
  of 4, where 1,048,576 less `units` is 2 or more. The rule's other checks read the layout alone
  (`Layout::check_created`), and the receipt's issue write followed them (`create_at` in
  `failover/reconcile.rs`). One of them is the delta region's floor of six blocks, and a receipt that a build older than that floor issued can hold a layout below it, over which the spare's owner opens no mutation suffix: where the tag's `units`, less 9 and less `slots` times `slot_units`, is below 6, stop exit B as well. A reply whose capacity leaves fewer than 2 by that count, a tag `Value` that differs
  from that text, several such tags or none, an item of `Tags` that shows no `Key` or an empty one, and a read that
  fails or shows no `Size`, stop exit B: retain the active volume and escalate to
  `{escalation_owner}` with the receipt and the reply. `flip_for` reads no listing and no tag, so this check is
  the operator's too, and a reply that passes it shows the volume as listed at that read alone. The CLI prints
  the tags as its parser took the reply, so this read does not show an item whose key the reply holds twice or
  nested, which the loop reads as no stated layout; the release command's own listing, which the Action states,
  applies the loop's reading. For an exit B that step 3 chose on a loss, repeat
  now as well the list of
  [RB-correlated-hold step 1](RB-correlated-hold.md#step-1-list-the-zones-impaired-and-lost-volumes) and apply
  step 3's rule on the loss to it. The list is whole, with a value for every volume of its set and a count in
  `unnamed_volumes`, and it still reads the request's volume lost. Where step 3 took the loss alone, the volume
  still stands alone in it, with no other volume impaired or lost; and where a diagnosis stood behind the choice,
  both persons confirm that it still applies to the same shard, volume and request. `flip_for` reads no listing,
  so it flips and retires a volume that lists `in-use` or `available` again all the same, and it flips over a
  second volume that turned impaired behind step 3's read, where step 3 takes neither exit yet. An exit B on
  another ground, as on a retained refusal or a foreign format, says nothing of the volume's health and repeats no
  list. For an exit B that step 3 chose on a retained refusal, take step 3's proof on the owner again now, right
  before this attempt and before every retry of it, over this read of the shard record. Where the record reads another
  attempt than the one step 3's proof stood on, or none of the four proofs stands, do not run the Action: retain the
  active volume and return to step 3, which escalates a request with no proof. If the receipt's read no longer admits
  exit B by that rule, the list is incomplete, it no longer reads the volume lost, it reads another impaired or lost
  volume beside a loss step 3 took alone, or the diagnosis changed, do not run the Action: return to step 3.
- **Action:** `TBD - BLOCKS EXECUTION`. The declared loss runs `Reconciler::flip_for` under an `OperatorRelease`,
  then `Reconciler::retire` of the displaced volume (`failover/reconcile.rs`); `OperatorRelease` has a test-only
  constructor and no production command reaches either step. The flip names the request's shard on the record of
  the volume it displaces, and `retire` writes only where the volume record names the shard it is given
  (RETIRE-UNDER-NAMED-SHARD), so the retire runs under the request's shard and one under any other shard refuses
  `ForeignVolume` before any write. `flip_for` takes no expected spare: it reads its
  target from the shard record at call time. The release command must carry the approved spare (volume and host)
  and refuse, before any write, a shard read that names another spare, on the first round and on every retry; a
  mismatch needs a new LISTED-SPARE observation and a new approval. For an exit B on a retained refusal it must also
  carry the attempt `E` that the Target proof read and refuse, before any write, a shard read at another attempt, on
  the first round and on every retry: `flip_for` admits a recovering request at `E + 1` too (`Retirement::admit`),
  so without that check a round flips over the tenure of an owner whose bump committed behind the proof. The
  release command must carry as well the
  request's `(g, owner, E)` as step 1 confirmed it, with whether step 1's evidence showed one of the two
  recovering cases, and build from them the request that it hands
  `flip_for`, the exact request for a class that step 1 did not show: `Retirement::admit` holds each record read against the target of the request it is given, so a
  request built from the shard record at call time can be admitted by a record that
  the incarnation's request does not name. A command that does not hold that target refuses before any write.
  Behind a receipt at `Created` with the
  spare, the release command must also list the spare ahead of each round, apply the rule of `listed_layout` to
  the spare's row of that listing, and refuse, before any write of the round, a listing that fails, holds no row
  of the spare or refuses the receipt's layout. `flip_for` repeats a round whose shard write lost its version condition inside one
  call, so a command over it places no listing between two rounds. The command needs a release step of one round
  that returns that loss to its caller, which this tree does not hold, and this Action stays blocked until it
  does; behind such a loss the next attempt takes the Target proof's reads again. The Target proof's reread of the receipt does
  not bind the flip either. `flip_for` reads the receipt at call time (`unheld`) and writes it back, by an
  exact-version write, only where it records the volume the flip displaces (`fence` in `failover/reconcile.rs`),
  and the replace step moves a receipt from `Open` to `Issued` by an exact-version write of the receipt alone
  (`create_at` in the same file). So a receipt that moves between the Target proof's read and the flip's shard
  write stops neither the flip nor the replace step, and no read of an operator closes that window. The release
  command must carry the receipt the Target proof read as well, its version and phase or the fact that no item
  stood, and compare the receipt with it before the first write of a round, of the receipt or of the shard
  record. `flip_for` repeats its round where the shard write loses its version condition, and each round reads
  the receipt again. Where an earlier round's `fence` wrote the receipt, as over one at `Created` with the active
  volume, which step 3 admits, a retry compares the receipt with the version that write left, not with the
  carried one. A receipt that reads otherwise is refused, and the mismatch needs the Target proof again. The
  comparison narrows the window and does not close it. The write of `fence` fails only a receipt write that rests
  on a read from before that write, and the flip's shard write is an exact-version write of the shard record
  alone (`Client::flip` in `storage/store/client.rs`). A replace step that reads a receipt at `Open`, which
  `fence` does not write, behind the comparison and ahead of the shard write still moves it to `Issued`, and the
  flip commits over it. The plan gives a `RetirementRequested` row no work (`assess` in
  `failover/zone_loop/plan.rs`), so such a step comes from a plan made before the request appeared. Here the request
  appears to the plan in the recorded owner's requesting entry for the active volume at the record's tenure. The
  conclusion about older plans applies only while successive plans see that entry: it puts the request ahead of the
  pending receipt and leaves this row with no replace step. Without that entry a plan made after the process asked can
  still follow an unheld pending receipt at `Open`; its replace step can move the receipt to `Issued` if the other
  replacement checks pass. Waiting out older plans does not exclude that write. Over a
  receipt `fence` wrote, one at `Created` with the volume the flip displaces, no such step stands: `create_at`
  writes no `Issued` over a receipt at `Created`, and a later replacement, which finds that volume named in the
  shard record, writes the shard record by an exact-version write ahead of its receipt (`replacement` in
  `failover/reconcile.rs`), so that write or the flip's loses its version condition and a round the flip repeats
  compares the receipt again. Closing the window over a receipt at `Open` takes a shard write that is conditioned
  on the receipt as well, which `Client::flip` is not.
- **Expected invariant:** the flip refuses `Conflict`, before any store request, when the request is for no
  active volume, then `Stale`, before any store request, for a request of the active role that was issued for
  another shard than the one the step is given, `Stale` when the record moved, `Conflict` when the spare changed
  between the flip's own rounds, `ForeignVolume`, before any write of its
  round, when the record of the spare names another shard than the request's or none, or the record of the
  volume it displaces names another shard
  (NAME-UNDER-NAMED-SHARD in `failover/reconcile.rs`), and `Retry` after its rounds; a later round's
  refusal can follow volume-record writes of earlier rounds. A `Past` result is no refusal: the shard record holds a
  higher generation than the request's; reread the shard and volume records and verify the displacement before
  the retire.
- **Timeout:** none.
- **Deviation:** the record names no spare: stop and escalate to `{escalation_owner}` with the request, which
  stands; this procedure provisions nothing. The flip refused `ForeignVolume`: the record of the spare names
  another shard or none, or the record of the active volume names another shard, the shard record is not flipped
  and no repeat changes that; stop and escalate with both volume records. The flip committed and the retire failed or its outcome is unknown:
  reread the shard and volume records and run the retire alone, under the shard the displaced volume's record
  names. It is this step's own act, under its own two approvals, whatever EC2 lists the volume as: the shard record
  names the spare active, the displaced volume's record names that shard and reads short of retired, and no shard
  record names it active or spare. The scope and the steps of
  [RB-volume-unnamed](RB-volume-unnamed.md#step-3-retire-the-stranded-volume) are not asked for it; its step 3 reads
  the act's answers.
- **Retry or reconcile:** before every repeat, reread both records, list the spare's attachments again
  (LISTED-SPARE) and have `{approver}` check the listing: `flip_for` reads no listing, and the spare can detach or
  gain an attachment while the shard record still names it. The Target proof's reads of the receipt and, for a
  loss, of the zone's list are taken again with them, and so is its proof on the owner for an exit B on a retained
  refusal: with no proof the repeat is not sent, the volume stays retained and the request is escalated. Its read of
  the spare's `Size` and `Tags` behind a receipt
  at `Created` with the spare is taken again as well. After a store error the flip may still commit, so a
  reread that shows the old active volume shows no commit yet, not a refusal.
- **Rollback or roll-forward:** none; a flipped record names the spare active for good.
- **Evidence:** both persons, the record versions before and after.

### Step 7: Detach a stray attachment that no entry binds

- **Effect:** IRREVERSIBLE for the attached instance's I/O, TWO-PERSON-REQUIRED
- **Precondition:** step 6 committed the flip and the retire of the volume the owner's poll asked to retire on
  `Attachment(Foreign)`, or step F1 named a stopped fence of a displaced host of the shard and its stray attachment
  on the active volume, with no flip committed; `{approver}` checked the target proof.
- **Target proof:** behind step 6, the volume record reads retired and lists no attach, ended or gone entry whose
  instance is the attachment's, nor a host whose newest entry binds no instance and for which the directory lists
  that instance, and the last report of no host whose latest entry on that record is a live attach,
  or for which that record holds a pair, states that instance. Behind step F1, the shard record still names the
  owner, the standby and the active
  volume that step F1 read, and the active volume's record lists no attach, ended or gone entry whose instance is
  the attachment's, nor a host whose newest entry binds no instance and for which the directory lists that
  instance; no report states the attachment's instance for a host whose latest entry on that record is a live
  attach or for which that record holds a pair, outside the one exception that the sentence on such a report
  states below; and that record shows the fence by itself: the owner's latest entry
  reads ended with no mark, or, behind
  the owner's standing mark, the latest entry of another displaced host reads live, or ended with no mark. For the
  reports of both parts, read the `instance` of the last report of each such host under `{report_viewer}`, whatever the report's
  age: the loop's own detach of an instance holds while the last report of a live or paired host of the record
  states it, the host whose entry the detach is for excepted (`lookup_holds` in `failover/reconcile.rs`). A host
  that never reported, a host whose last report states no instance and a host that the directory lists retired
  hold nothing. A report that exists and that the read does not show stops the act: detach nothing, read again,
  and escalate to `{escalation_owner}` with the host's name. Where one states the attachment's instance, the attachment
  is that host's by its own report: detach nothing and escalate to `{escalation_owner}` with the report, except,
  behind step F1 alone, where that host is a displaced host whose latest entry on that record reads ended, whose
  mark or gone entry the fence waits for, and where its own instance, the one the directory lists for it, and the
  attachment's instance each read `stopped` or `terminated`, or are absent, in the reply of
  `aws ec2 describe-instances --profile {ec2_read_profile} --region {region} --instance-ids <instance id>` for that
  instance. A host
  whose latest entry reads live states its own attachment, and its statement stops the detach whatever the fence
  waits for. A fence
  that the standby's report alone shows, over a live entry of the owner, is a candidate, as step F1 states: detach
  nothing and escalate to `{escalation_owner}`. In both, the attachment listing
  (`aws ec2 describe-volumes --profile {ec2_read_profile} --region {region} --volume-ids <volume id>`) shows the
  instance.
- **Action:** detach the attachment: `TBD - BLOCKS EXECUTION` (no production command sends `DetachVolume`;
  `VolumeActions` in `crates/kestrike-aws/src/ec2/actions.rs` has no production caller). That order, the
  detach and the release behind it, is the one of a stray attachment. A leaving that is planned, as of a
  volume that goes to another host, takes another on its instance: its owner's shards are moved by
  [RB-handoff](RB-handoff.md) and no owner process of his runs; where one runs, no command of this tree stops
  it, and the order below for a boot in which a hosted client ran holds, whose reboot ends it; read then whether
  a hosted client ran on this boot of the instance, by the Entry conditions of
  [RB-bind-volume](RB-bind-volume.md). Whatever that read gives, the unit comes first: where
  `/etc/kestrike/bind.env` of the instance names the state directory of the owner who leaves, the unit
  `kestrike-bind.service` is passed to an owner who stays, or taken off, as
  [The bind at boot](RB-bind-volume.md#the-bind-at-boot) of RB-bind-volume states, since a reboot ahead of his
  release would bind his volume again and start his owner, and a reboot behind it would end the unit `failed`
  and leave each hosted client of the host without a start. Where no client ran, then make the release of
  RB-bind-volume step 3's Rollback while the volume, and the ENI where the record names one, are attached, which
  prints `released` and leaves no record; then detach. Where a recorded function left the instance or came
  back inside the boot, that release prints its skip's line in the place of `released` and leaves no record
  either. Where a hosted client did run, no release is made, in
  that boot or behind it: behind the next reboot of the instance, and behind one that came ahead of the release,
  nothing is bound for his record, so detach then, and take his directory and its name away as The bind at boot
  states. `{escalation_owner}` rules when that reboot is made; until then his volume stays attached here, and no
  other host binds it. Behind a detach that
  the listing confirms, a mappings record that a bind of the volume left on the instance names an address
  whose PCI function has left, and a bind in that record's state directory refuses with `AlreadyBound` until a
  release removes the record. That release is
  `kestrike-bind --release --volume <volume id> --detached --state-dir {stray_state_dir}`, with
  `--other-state-dir {other_state_dir}` for each other owner's state directory on that instance. Over a
  record that reads `eni.id=none` this step runs that release, under its own approval and behind its target
  proof, both below: [What has been run](RB-bind-volume.md#what-has-been-run) of RB-bind-volume records 1
  run of it on a host, on 2026-12-28, on one virtualized instance whose EBS volume was detached inside the
  boot, with the listing before and after the detach, the record condition's read on the instance, a second volume attached at the address and detached again in between, and a release that printed the skip's line of the Expected invariant and exited 0. That run lifted the
  release's mark for a record that names no ENI, and for no other. It was a rehearsal and no run of this
  step: `{runbook_owner}` approved it, on an instance that served no shard; the one who ran it wrote neither
  this runbook nor the list of the run's commands, and nobody observed it beside him. That run had no forced detach, no guest IOMMU and no other owner on the instance: for each of these no run stands behind this step, and the record condition's read and the host condition below decide alone. No game day of
  `verification/readiness/gamedays.json` rehearses the release. Over a record that names an ENI the release
  is `TBD - BLOCKS EXECUTION`: the repository records 0 runs of it on a host over such a record
  ([What has been run](RB-bind-volume.md#what-has-been-run) of RB-bind-volume), and a record that names an
  ENI is a stop, as the ENI condition below states. That one mark is `{runbook_owner}`'s. A revision of
  this runbook lifts it once that section records a run of this release over a record that names an ENI,
  with `--detached` in its command, on an instance whose volume was detached inside the boot, and once the
  ENI condition below names the read that it lacks.
  The run that lifts the mark is a rehearsal and no run of this step: while the mark stands,
  `{runbook_owner}` approves it, on an instance that serves no shard, and no approval of this step covers it.
  Over a record that names an ENI, stop here and escalate to `{escalation_owner}` with the listing before
  and after the detach: this step runs no release over such a record while the mark stands, and the
  conditions below, once confirmed, do not lift the mark. The approval of the detach covers no release.
  This revision fixes the rest of what a release
  takes. Its approval is its own: `{oncall}` requests it behind the detach that the listing confirms, and
  `{approver}` approves it apart from the detach, behind a check of the release's target proof. Its target
  proof on the instance is the four conditions below, each confirmed on the instance and recorded right
  before the release. Its wait is the Timeout's, and the Expected invariant gives the line of its one
  accepted end and what a refusal at the controller's address costs. Where the instance holds no
  such record, or is no host a bind was made on, the detach ends the step. A missing value of
  `{stray_state_dir}` or of an `{other_state_dir}` is no proof of either: escalate. The release's target proof
  on the instance:
  - The instance. The shell runs on the instance whose ID the Target proof's attachment listing showed and the
    detach was approved for. The release takes no instance and acts on the host it runs on, so the ID is held
    against that listing and not against a value read on the host alone, and the read below and the release
    run in that one shell. The command names the detached volume as `--volume`, with the ID of that listing:
    the release then refuses with `OtherVolume` a record that names another volume or none, ahead of every
    device lock, as the Rollback of [RB-bind-volume step 3](RB-bind-volume.md#step-3-bind) states. The
    command carries `--detached`, the operator's word that this volume was detached inside the boot: with it
    the release writes nothing at the recorded controller's address. Over a record of format 4 it refuses
    with `NotRecorded` a function that stands there, whatever its PCI pair and its driver; over a record of
    format 5 it refuses the function of the recorded mark, or one that shows no mark, and skips the address
    where another function stands there. That shell
    is a session of the
    instance that outlasts a lost connection and keeps the release's lines and its exit status in a file of
    the instance, so a dropped connection takes neither the release nor the record of its end.
  - The record. `{stray_state_dir}` is the state directory the bind of that volume was made with, by the
    evidence of that bind or by the operator file, and every other owner's state directory of the instance is
    given as `--other-state-dir`: the release refuses on another owner's record only for a directory the
    command names. A read of the record made right before the release,
    `kestrike-inspect bind-record --state-dir {stray_state_dir} --volume <volume id> --address <address>` with
    `--eni <ENI>` where that bind took one, with the address and the ENI ID taken from the evidence of that
    bind and not from the record, exits 0 and shows a record of the running boot whose `record:` line names
    the detached volume, that address and that ENI, or `eni.id=none` for a bind that took none, with a
    `driver:`, an `override:` and a `function:` line for each recorded device. Exit status 0 alone shows no match: a line that
    ends `no read of a device` or `no read of its device` exits 0 as well, confirms no target and is a stop.
    The read passes at the controller's address in two cases: both of its lines `driver:` and `override:`
    hold `unread:` and end in `No such file or directory`; or, over a record of format 5, its `function:`
    line reads `another one than the bind moved`, where the function that the bind moved left and the release
    skips the address. Any other read there is a stop. A `driver:` line
    that names a driver, or an
    `override:` line that prints a value, `(null)` among the values, at the controller's
    address shows a function there. Where its `function:` line reads `the one that the bind moved`, the
    volume's controller still stands there, and the release refuses it with the record kept. Where it reads
    `unstated: the record states no mark`, the record is of format 4, the read does not show whose function
    it is, and the release refuses it as well. Where it reads `unread:`, the word read no mark.
    Each of the three is a stop, and the detach's approval covers no such controller. The read's lines show the address at the
    read alone, and a line that holds `unread:` is no proof that the function left.
  - The ENI, where the record names one. The release runs in the host's own network namespace, the one whose
    devices `/sys` shows, and the recorded ENI is the one still attached and stays unmanaged by DHCP, SLAAC
    and any network manager until the release has printed the skip's line and exited 0.
    Behind every other end the ENI stays unmanaged until the escalation has ruled, and the record stands,
    except behind `mappings failed`, as the Deviation states.
    [RB-bind-volume](RB-bind-volume.md#an-eni-that-the-images-network-service-configures) states how a
    deployment keeps an ENI unmanaged; `kestrike-bind --help` states the network namespace and the interface
    index that a release holds to, and prints no rule on DHCP, SLAAC or a network manager. The tool checks
    an ENI's PCI pair and its driver ahead of its driver writes. An ENI on `vfio-pci` or on no driver shows
    no MAC, so for such an ENI the tool finds the network device by its MAC only behind its bind to `ena`.
    No read of this runbook settles that the function at the recorded address is the recorded ENI. The
    instance metadata's listing of the instance's interfaces by MAC, with the `interface-id` of each, whose
    status [RB-bind-volume step 1](RB-bind-volume.md#step-1-read-the-volumes-type-and-name-the-controller-and-the-namespace)
    reads, shows whether an ENI is attached to the instance and names no PCI address, and this runbook holds
    no command that prints it. So a record that names an ENI is a stop ahead of the release: run no release
    over it, and hand the escalation the record condition's read. The sentences above state what a release
    over such a record takes once a revision names that read.
  - The host. The conditions that the Rollback of [RB-bind-volume step 3](RB-bind-volume.md#step-3-bind) sets
    ahead of every release hold on this instance, its rule on a hosted client of the present boot among them,
    with RB-bind-volume's Required access for the shell. Each owner and client of `{stray_state_dir}` has
    ended, and no bind, release or client start touches that directory from the read until the release
    returns. The release stops no process. The instance's `kestrike-bind --help` names `--detached`: a
    build that does not take the option refuses this step's command with its usage line and exit status 2
    ahead of every effect, which is a stop, and this step runs no release without the option. Where the instance's `kestrike-bind` is a later build than the one
    that made the bind, a release can be that binary's first owner lock over the directory, so the move of
    RB-bind-volume's step U1 comes ahead of it.
- **Expected invariant:** no other attachment of the volume changes. Behind step F1, once the zone loop's
  listings omit the instance, its next fenced end or mark of the displaced host proceeds. No field of the shard's row
  shows that, so read the active volume's record: a live entry of the host turns ended, and an ended one takes its
  mark, or turns gone where it holds no recorded pair. `part.events.alarms.foreign` counts every shard of the zone:
  another shard's alarm moves it, so its rise or its standstill says nothing of this shard alone.
  This step runs no release over a record that names an ENI while its mark stands. A release of this step's
  command, which carries
  `--detached`, ends with exit 0 over a record of the running boot in one way.
  Where no function stands at the
  recorded controller's address when the release runs, and each other check of the release passes, it writes
  nothing at that address, returns the ENI to
  `ena` with its recorded network state where the record names one, removes the record and prints
  `skipped the controller <address>, whose PCI function has left the host, and removed the record`, with the
  recorded address in the line. That line, with the address that the record condition's read named and exit
  status 0, is the one accepted end of this step's release; over a record of mappings format 5 it reads
  `has left the host and whose address another PCI function holds` where another function took the address,
  as the next sentences state. An empty address
  alone gives no such line: the release refuses with the record kept where a mount covers the listing of PCI
  functions or stands under `/sys/devices`, where the listing is not read to its end or is not shown to be the
  whole sysfs's own, where no identity row of the host admits the recorded PCI pair, where the recorded ENI
  fails its own check, and at each lock, record and manifest check that stands ahead of the devices. Where a
  function stands at the recorded address when the release runs, as where the provider placed another
  volume's controller there behind the detach, the end follows the record's format. A record of format 5
  states the mark of the function that its bind moved, the inode number of that function's directory under
  `/sys/bus/pci/devices`: where the function at the address shows another mark, the release skips the
  address as it skips an empty one, prints the skip's line and removes the record, and where it shows the
  recorded mark or none, the release refuses with `NotRecorded`. A record of format 4 states no mark, and
  over it the release refuses with `NotRecorded` under the address's
  device lock, whatever PCI pair and driver the function shows: it opens no VFIO group, writes no driver
  file and keeps the record, so that controller stays as it stood, on `nvme`, on `vfio-pci` or on no driver,
  and a controller that arrives at the address behind the read, ahead of the release or during it, takes no
  write from it. A skip writes nothing at the address either. The refusal has its cost: while the function
  that it met stands at that address, the record stays, each
  release of this step's command refuses, and a bind in `{stray_state_dir}` refuses with `AlreadyBound`.
  The ways out are two, and each is the escalation's to rule: that function's departure from the instance,
  behind which the same command prints the skip's line, or a reboot of the instance, which ends the service
  of each other owner of the instance and empties a state
  directory under `/run`, and behind which a release over a record that outlasted it clears the record of
  the earlier boot, with no driver write, where a controller of the recorded PCI pair stands at the
  address on `nvme`, as the Rollback of [RB-bind-volume step 3](RB-bind-volume.md#step-3-bind) states, or,
  for a release with `--volume` and `--detached`, where no function stands at the address and no controller
  on `nvme` carries the recorded serial.
  A record of an earlier boot is no target of this step: the record condition's read prints
  `record: of another boot` for it, which is a stop, and the item on `AlreadyBound` in the Deviation of
  [RB-bind-volume step 3](RB-bind-volume.md#step-3-bind) holds its two releases, with `{stray_state_dir}`
  in the place of `{bind_state_dir}` and the detached volume in the place of `{volume_id}`. The second of
  them is this step's command, and that item states what it clears and where it refuses.
  Where the owner of the function that took the address bound it with `{stray_state_dir}` left out of its
  command, two records of the running boot name the address. Over a record of format 5 in
  `{stray_state_dir}` this step's release takes that function as gone ahead of its device locks and asks no
  other owner's record about the address: it prints the skip's line and removes the record while that owner
  serves, and no stop of that owner is needed. Over a record of format 4 each release that names the other's
  directory refuses with `OtherOwner`, and for `{stray_state_dir}` that ends only once that owner's record
  is gone, by its release with `{stray_state_dir}` left out, as its bind left it out, and with each further
  owner's directory that the operator file names now.
  `released` is no end of this step's command: a release with `--detached` restores no controller, so
  that line shows a release that was run without the option and goes to the Deviation. One run of this release
  on a host stands behind this step, the rehearsal of 2026-12-28 that
  [What has been run](RB-bind-volume.md#what-has-been-run) of RB-bind-volume records: over a record that read
  `eni.id=none` it printed the skip's line with the recorded address and exited 0, and ahead of it two releases
  of the same command refused with `NotRecorded` and kept the record, one over the bound controller ahead of the
  detach and one over another volume's controller on `nvme` at the address behind it. Each other end that this
  field states rests on the cases of `bind/attachment_change_tests.rs`, which run the release on the bind
  module's fixture, a file tree and a fake kernel.
- **Timeout:** `{detach_wait}` for the detach. The release has a wait of its own: `{bind_wait}`, on the
  operator's clock, from the start of its command to its return, as
  [RB-bind-volume step 4](RB-bind-volume.md#step-4-route-an-owners-refused-attach) gives its release. The
  tool prints nothing while a release that restores an ENI waits for the host's route-step lock, for 180
  seconds at the most in each acquisition. A release that has not returned at `{bind_wait}` goes to the
  Deviation.
- **Deviation:** the listing keeps the attachment: escalate to `{escalation_provider}`. A read of the record
  that the record condition names as a stop, or a record that names an ENI: run no release and hand the
  escalation the read. The release of a planned leaving (the Action) ends at `released` with exit status 0,
  or at the skip's line with exit status 0, which leaves no record either; a
  leaving that detaches behind a reboot makes none. For this step's
  command, `released` with exit status 0 is no end: it shows a release
  that was run without `--detached`, which restored a controller at the
  recorded address as the record's own and
  removed the record: start no bind in `{stray_state_dir}`, write nothing at that address, and escalate to
  `{escalation_owner}` with the release's output, its command as it was run and the read ahead of it. A
  release that refused with `NotRecorded` for the controller's address wrote nothing and kept the record:
  a function stands at that address, the listing of PCI functions was not certified, or no identity row of
  the host admits the recorded PCI pair. Run no second
  release and no bind in `{stray_state_dir}`, and hand the escalation the release's output and a read of
  the record; the Expected invariant states what the kept record costs and its two ways out. A release that ends any other way
  than with the skip's line and exit status 0, a release that does
  not return and a session lost behind its start among them: send it no signal, run no second release, start
  no bind in `{stray_state_dir}`, and hand the escalation the release's output, its exit status where one was
  seen, and a read of the record made from another root shell. Record at once in `{evidence_store}` that the
  release's outcome is unknown, and keep that entry whatever a later read shows. A refusal's line with exit
  status 1 keeps the record, whether or not it names an address or a directory, except `mappings failed`,
  behind which the
  unlink can have run; a record that such a read still shows, while the release's process can still run, shows
  no refusal, and a record it no longer shows is not shown to be removed durably. Behind `mappings failed`
  over a record of the running boot the release has restored each recorded device that it did not skip, since
  it reaches the record's unlink only behind a restore that returned no error: either the unlink failed and
  the record stands, or the unlink ran and the directory's open or sync failed behind it. A release that
  failed at the
  ENI's driver or network step kept the record and can have written to the ENI: a failed step does not show
  which of its writes took effect. By then the release has skipped the controller at the recorded address
  and written nothing there, since a release with `--detached` restores no controller, and so no release
  of this step's command fails at a controller's restore. Lines that end
  `see RB-bind-volume step 3` beside any of these ends are notices of kept staging entries and go through that
  step's item.
- **Retry or reconcile:** repeat the whole target proof, and `{approver}`'s check of it, ahead of each further
  request. A release has no retry.
- **Rollback or roll-forward:** none for the detach. A release that removed the record is not undone: a new
  bind of a volume in `{stray_state_dir}` starts at step 1 of [RB-bind-volume](RB-bind-volume.md).
- **Evidence:** both persons, the listing before and after; where a release was made, its request and its
  approval, who ran the release and who observed it, the
  conditions as confirmed, the read ahead of it, the times of the release's start and of its return,
  and the release's output and exit status; for a release whose end was not seen, the entry that its outcome
  is unknown, with the read of the record made from another root shell.

## A fence stopped with no flip committed

The zone loop fences each displaced host of a shard's active volume for the named standby's takeover: the owner, and
every other host of the volume record but the standby whose latest entry is a live attach or an ended entry. It ends
the host's entry, requests the detach of its attachment, and marks the entry once two settled listings omit the
instance; an ended entry with no recorded pair reads gone in place of a mark. The takeover commits only behind all of
them, and it lists the volume once more itself directly before its write. It refuses `Unfenced` while that listing
shows another host's instance, or reads whole and omits the standby's own. A listing that fails or takes longer than
1 s leaves the marks to decide. The standby lists again at each of its role reads. The end and the mark each read the
active volume's attachment listing and refuse an instance that no attach or ended entry of the volume record binds: `Reconciler::end_deposed` refuses the end with no write,
`Reconciler::mark_deposed` refuses the mark (`failover/reconcile.rs`), and the loop's step alarms `Foreign`. The
owner's entry stays live, so an owner that is alive keeps its tenure and its own poll judges the same listing: it
withdraws and asks for a retirement, which pages `enumeration-foreign` and `retirement-requested`, and steps 1 to 7
serve it. A lost or paused owner polls no listing, and its shard stays at the stopped fence, with no flip committed,
until the stray instance leaves the listing. Each displaced host has one bound for each of its two waits,
`FENCE_PERIODS` detach settle times: for its end, from the first survey that held the standby's nomination over its
live entry or that showed it live beside an owner whose entry is ended, and for its mark, from the return of its first detach request, or from the first survey that showed the
ended entry where no request was sent. Past the bound the loop alarms `Fence` for that host, whatever holds it back
(`ZoneLoop::overdue_steps`). A standby that still nominates after every displaced host is marked or gone has the same
bound, from the first survey that shows it so, and the loop then alarms `Fence` under the owner. The loop holds these
times in memory, so a loop that restarts counts each bound from its own first survey, and the page comes that much later. An entry that can take no mark alarms `Fence` on
each tick with no bound while the shard names an enrolled standby, and at the bound where it names none or while the
loop warms up. Two other
parts of the loop give the same two reasons: the fence of a loss flip, over the volume that the flip displaces, and
the check of a replacement volume (`failover/zone_loop/replace.rs`). `ZoneLoop::count` in
`failover/zone_loop/actuate.rs` reads no source: it counts each step alarm of either reason in the zone's status
(`zones.events.alarms.foreign`, `zones.events.alarms.fence`), and those two counts rise on each tick on which the
alarm stands. `fence-foreign` and `fence-overdue` read two other counts, `zones.events.begun.foreign` and
`zones.events.begun.fence`. Each rises by one when a shard's alarm of that reason begins, behind 30 ticks on which
that shard raised none, and by one more for each hour the alarm stands. A row fires on each rise, also while another
shard's alarm stands. The counts are the zone's and name no shard, and shards whose alarms begin on one tick raise
one page together: step F1 reads every shard of the zone.

### Step F1: Find what stops the fence

- **Effect:** READ-ONLY
- **Precondition:** `fence-foreign` or `fence-overdue` fired.
- **Target proof:** the zone of the alarm's status part, `{zone_name}`.
- **Action:** the counts are the zone part's and name no shard and no source, so read each shard of the zone. The
  step makes five reads:
  - the zone part in `status.json` ([reading the reconciler status](README.md#reading-the-reconciler-status)):
    `complete.volumes`, and `detach-requested` and `detach-unknown` under `part.events.reclaims`, which count the
    whole zone;
  - for each shard, the shard record, its active volume's record and its replacement receipt
    ([reading a store record](README.md#reading-a-store-record)). A receipt is pending where it names the generation
    after the shard record's; the active volume is then the one a flip displaces, and at `Created` the receipt names
    the replacement volume, whose record you read too;
  - the row of each active volume and of each such replacement volume:
    `aws ec2 describe-volumes --profile {ec2_read_profile} --region {region} --volume-ids <volume id>`. Read the
    volume's `State` and, under `Attachments`, each `InstanceId` with its `State`. A volume in state `in-use` whose
    row lists no attachment reads unread to the loop for that volume alone, as a row that lists an ID that is no
    instance ID does (`attachments_of` in `failover/zone_loop/sources.rs`): `complete.volumes` stays true and
    `volumes-unread` stays quiet, so this row is where you see it;
  - the instance that `{directory_file}` lists for each host of a volume record;
  - the last report of the shard's named standby ([reading a host report](README.md#reading-a-host-report)), for the
    nomination: its entry for the shard and its active volume reads `entries.phase` `standby`, `entries.role`
    `standby` and no `entries.serving`, and beside them `entries.recovery.kind` `takeover`, `entries.recovery.outcome`
    `refused` and `entries.recovery.check` `unfenced`. An entry that reads a serving state is no nomination, whatever
    its recovery fields hold. Three more fields tell whether that nomination is this record's and still counts
    (`nominates` in `failover/zone_loop/plan.rs`): `entries.named` reads true; `entries.tenure` names the shard
    record's generation and twice its `E`; and `entries.recovery.age_us` plus the time since that report is at most
    the silent window, `silent_periods` report periods (`ZoneBounds::silent_us`). Another tenure or an older attempt
    is no nomination. An absent age beside that refusal is no nomination for the owner's end either, and it has two
    causes: at the report's seal the standby's failure detector stood behind no nomination of that attempt, as once it
    hears the owner again, or the agent could not date the status. An agent of a build that seals the age always shows
    no such end of a nomination. The loop also asks for a measured spacing between this report and the
    one before it and counts the part of it above one report period and one tick as age ([the reconciler
    guide](../../agents/reconciler.md#a-tick-that-runs-over)); no field shows that spacing, so an attempt that reads
    as a nomination here can still have started no fence, and a fence that this report alone shows is a candidate. The
    file that holds a host's report is `TBD - BLOCKS EXECUTION`.
    Without it you cannot read a nomination, and the sources that ask for one stay candidates.

  An entry binds the instance its own field names; a host whose newest attach, ended or gone entry binds none binds the
  instance the directory lists for it. A host holds a standing mark where its latest event on the active volume is a
  `Detach` with no instance behind its ended entry. A displaced host is each host of the active volume's record but
  the named standby.

  Find the shards with a fence before you read any listing for a stray: a shard has one where the standby's report
  carries the nomination, where the owner's latest entry on the active volume is no live attach, or where a flip is
  pending: a receipt pending at `Created` whose volume the shard record names spare. A receipt pending at `Open` or
  `Issued`, or at `Created` ahead of that naming, holds no fence of a takeover back. The records prove the last two.
  For `fence-overdue` alone a fourth kind of shard has a source and no fence: one whose pending receipt reads
  `held: false` and `cause: owner-lost-unfenced`, at any phase. The loop counts the loss stage of such a receipt from
  its first survey (`staged` in `failover/zone_loop/replace.rs`) and alarms `Fence` past the stage's bound on each
  tick on which its step waits. Hold each such shard to the source "a replacement of an unfenced generation that
  waits" below.
  Where the owner's entry is live and the report alone shows the fence, the shard is a candidate: the loop can have
  started no fence of it. A stray attachment on a shard with none of the three stops no fence, and this step leads to
  no detach of it, nor of a candidate's. Then hold each shard with a fence to these sources, in this order. Behind a
  takeover the owner's entry is live and
  no flip is pending, while a host that takeover displaced can keep its standing mark: hold each shard whose active
  volume's record has such a host to the last source of `fence-overdue`, also where it has none of the three.
  For `fence-overdue` alone, hold a shard also where the standby's report, with `entries.named` true, carries that
  refusal at the record's tenure with an age inside the silent window, whatever the spacing of the reports: the loop
  counts the end's wait
  on it.

  For `fence-foreign`:
  - A stopped fence of a takeover: no flip is pending, the record names a standby, the active volume lists an
    instance that no attach or ended entry of its record binds, and the loop has a fence to run: the owner's latest
    entry is no live attach and a displaced host has neither a mark nor a gone entry, or the standby's report carries
    the nomination. That instance is the stray attachment, and it stops the end and the mark of every displaced host
    of that shard. Over a live entry of the owner this source is a candidate. With the owner's entry live and no
    nomination read, no fence of this shard is shown: the
    owner's own poll judges the listing (`enumeration-foreign`).
  - A stopped fence of a flip: a flip is pending, and the active volume lists an instance that no attach, ended or
    gone entry of its record binds.
  - A replacement: the replacement volume lists an instance other than its attaching host's, or that one twice, or its
    record reads retired under a receipt at `Created`.
  - A named spare whose own attachment is gone: the shard record names the replacement volume as its spare, and the
    volume's row reads and omits the instance of the spare's host. The `Replace` step attaches a named spare no
    second time (`failover/zone_loop/replace.rs`), so the count rises on every tick.

  For `fence-overdue`:
  - A replacement of an unfenced generation that waits: the shard's pending receipt reads `held: false` and
    `cause: owner-lost-unfenced`. Its step waits past the loss stage's bound where the record's owner serves or
    answers again while page 0 reads unfenced, where the loop holds no release for the cause, where the survey's
    read of page 0 fails, or where the table policy denies the page write. Detach nothing for it:
    [RB-route-ownership step U3](RB-route-ownership.md#step-u3-read-the-cause-of-a-candidates-receipts) reads the
    receipt and the page and names the way on.
  - An end that is held back: a displaced host's latest entry reads live, and the standby's report carries the
    nomination, or the owner's latest entry is no live attach. With no nomination nothing sends the owner's end: the
    standby has to report again, or the loop has to name another. Behind the owner's ended entry the end of another
    displaced host needs the refusal alone, at the record's tenure in a report with `entries.named` true, with an age
    or without one. The loop counts the wait of an end on each such refusal whose age stays inside the silent window,
    also on a report whose spacing it did not measure or that came later than the spacing it admits, and such a report
    sends no end: the guide linked above names those spacings. One host is excepted from the fence's end, the next
    standby on its way in: the census names it for the shard in the named standby's stead, the volume record holds
    its attach, requested or not, and the shard record does not name it yet. The fence keeps that host's attach on
    every survey whose whole listing of the volume omits the named standby's instance, and on a survey that reads
    the owner's host `Live` and holds no refusal of the standby with an age inside the silent window (`fence_ends` in `crates/kestrike/src/failover/zone_loop/plan.rs`, which
    the plan and the end's own check both ask). Beside an owner whose host reads `Live` the shard's row then reads
    `Enrolling` with that host; detach nothing of it, since its enrollment, once it completes, ends this reading.
    Where the owner's host reads lost or unknown, no step designates that host while the named standby states a nomination of the record: the row reads `OwnerUnknown`,
    `Enrolling` with the named standby where the volume's listing omits that standby's instance, or `NoCandidate` with
    `MoveBound` at the shard's move bound. A named standby on a live host that states none for `nomination_due_us` beside a lost owner whose attach is live loses its place to another host, which the loop reserves and designates (LOST-OWNER-SUCCESSOR), where no whole listing omits that standby's instance: each one that does starts the time anew; the fence runs on the named standby's nomination alone, so no survey both designates that host and ends its attach. While a whole listing omits the standby's instance the fence keeps the host's attach there too: the standby's attach request is the way on. Once a whole listing shows the standby's instance, the host's attach is eligible for the fence's end with the others, on a refusal of a fresh age while the owner's entry reads live and on the refusal
    alone behind the owner's ended entry; an unread listing, a volume that reads impaired or an owner that serves anew stops that end. The
    causes that follow are read under a nomination. One of these holds the end: the listing shows the host's instance
    and omits the standby's, which is also the reading where the standby's entry binds no instance and its directory
    row names another host's instance, listed or not; the named standby does not read `Live`, since its last report is
    older than the fresh window, the tick has no whole instance listing, that listing shows its instance stopping,
    stopped, ended or absent, or the directory retires it (`verdicts` in `status.json` counts such hosts and names
    none); the volume record has no room for a mark of each displaced host that still owes one, a free entry or one
    that a mark removes for each of them, by the rule that [RB-attach-slots step
    2](RB-attach-slots.md#step-2-choose-the-stall) states in its case `EntryCap`; the volume record's next sequence
    number is spent (it reads 4294967295); a report of another host that is live or paired in the record states the
    instance that the host's entry binds; the standby's entry binds no instance and the standby's own report states
    another instance than its row; the host's entry binds no instance and the directory lists none for it that
    is free; another entry of the record holds the host's instance; the owner's live entry has no recorded pair of its
    own number; another displaced host of the shard holds one of the last three, or an entry that can take no mark;
    the listing stays unread, or its source reports it late on each survey; the listing shows a stray attachment,
    which `fence-foreign` pages for as well; or the shard awaits a loss flip, where a receipt is pending at `Created`,
    held or unheld, and the shard record names its volume spare (`flip_awaits` in `failover/zone_loop/plan.rs`). Under
    an unheld receipt that flip's own bound pages. An awaited flip stops holding the end once the loop's own loss
    fence of that attempt passed its bound with no detach sent, while the receipt holds no fence mark
    (`ZoneLoop::lapse`); the loop then sends the end itself. A build that writes no fence mark has no lapse, and no
    build outside the tests writes one: there an awaited flip holds the end until the flip, the abandon of
    the attempt or the rejection of its replacement, each of which under a held receipt
    follows the release. Behind the owner's mark an awaited flip holds no
    other host's end.
  - An entry that can take no mark: a displaced host's ended entry binds no instance, or its latest event is a detach
    or a force-detach while the record holds an attach, a force-detach or an ended entry of the host with no fence
    mark. The takeover asks more of the owner, a mark behind an entry that holds its pair: his latest entry reads gone,
    or ended with no recorded pair of its own number, with a mark behind it or none (`takeover_fenced` in
    `failover/reconcile.rs`), or the record holds no entry of him at all. A record written before ended entries were
    stored, or one written by hand, can hold one.
    The loop sends nothing for it, holds every end of the shard and counts it on each tick, from the bound on where
    the shard names no enrolled standby or the loop warms up. Read this source ahead of
    the next three: such an entry's instance can still be listed, and step F2 has no fence to serve there.
  - A displaced host's fence with the instance still listed: the host's latest entry reads ended with no mark behind
    it, and the active volume lists the instance that entry binds. Where a report of another host that is live or
    paired in the record states that instance, the report holds the detach.
  - A displaced host's fence with the instance gone: the same entry, and the volume's row reads and omits that
    instance. The mark waits for two listings `detach_settle_us` apart, or for a free entry of a record that holds its
    most entries, or, where the record has fewer free entries than hosts that owe a mark, for the detach of another
    displaced host whose instance a gone entry binds. It also waits while the listing shows the instance of a host
    that holds a standing mark, which the last source below names. The mark, and the gone entry of a host with no
    recorded pair, wait as well for a listing that shows the instance of the named standby's live entry; the gone
    entry waits for it only while that standby's host does not read lost.
  - A displaced host's fence with no listing: the same entry, and the volume's listing stays unread.
  - A flip that has no row for a mark: a receipt is pending and unheld at `Created`, the shard record names its
    volume spare, and the active volume's row lists no instance. The flip writes one detach mark into the active
    volume's record for each host whose latest event there is an ended entry that binds an instance, or an attach
    that binds one or for whose host the directory lists one, but for the shard record's owner, its named standby
    and a host whose live attach holds an enrolled pair (FLIP-MARK in `failover/reconcile.rs`). A record holds
    `MAX_EVENTS` entries, 16. On a full record a mark takes the row of an entry that it removes: the record's first
    event where that is a gone entry that binds an instance or a detach that binds none, or a gone entry that the
    record can shed ([RB-attach-slots step 2](RB-attach-slots.md#step-2-choose-the-stall), the case `EntryCap`),
    and the flip's mark counts a gone entry whatever a listing shows of its instance. Where a mark finds no free
    row and no such entry, the record lacks room for the mark: an attempt of the flip that reaches this check
    refuses `Conflict` and writes nothing, and from
    the fence's bound on its step alarms `Fence` on each such tick, beside clean listings. Read it in the active
    volume's record: count its `event:` lines, the hosts that owe a mark and the entries that a mark removes.
    `part.events.errors.conflict` counts each step of the zone that ended `Conflict`: a rise shows neither that this
    shard's flip tried nor that an earlier attempt wrote nothing.
  - A write of the fence that keeps failing: the end, the write-back ahead of the detach, the mark or the gone entry
    loses its version condition or ends with an unknown reply on each tick. No field names the write. Read this
    source where none of the others explains the wait.
  - An ended owner with no standby: the owner's latest entry reads ended with no mark, and the shard record names no
    standby or one with no recorded pair, so no fence step runs.
  - A loss path that a takeover closed: a receipt is pending at `Created` with its volume named spare, the owner holds
    a standing mark, and the active volume lists the named standby's instance and no displaced host's. That attachment
    is the standby's own, which its takeover needs, and no loop asks its detach (`closed_by_takeover` in
    `failover/zone_loop/plan.rs`).
  - A flip's fence: a receipt is pending, and one of these stands. The active volume still lists an instance that an
    entry of its record binds, or its listing stays unread. Or the flip waits for its spare: the replacement volume or
    its host is unhealthy, unlisted, under a move or without a report. Or the loss is no longer confirmed: the
    active volume's row left the state that shows the loss, so the loss run counts again (`unconfirmed` in
    `failover/zone_loop/replace.rs`), and the count rises whatever the volume lists. Or a report contradicts a row
    that the flip would act on, and the `Replace` step reads `Alarm(RowMismatch)` beside the fence's alarm.
  - A flip short of its fence: a receipt is pending and unheld at `Created`, and the replacement has waited past the
    same bound for its volume, its attaching host or its naming as spare (FENCE-STAGE in
    `failover/zone_loop/replace.rs`).
  - A marked predecessor: a host with a standing mark whose ended entry's instance the listing shows again. The loop
    counts it on each tick that lists it, with no bound, also where only a step's own listing shows it or the row
    holds an ID that is no instance ID beside it. Such a host can stand in a complete fence: it can list again right
    behind the last mark, or the last write can have left behind a clean listing and landed ahead of the first
    write-back of the loop that commits or finds the record moved. A write-back that does not reach the store refuses
    nothing, and a write that lands between the write-back's read and its write has won: no order inside the loop
    takes it back. The records do not tell the two apart. Where a host comes and goes in the listing, each sighting
    starts the two listings of the write that is still owed again, and `fence-overdue` counts the host that owes it
    from the bound on.
  - A complete fence whose takeover still refuses: every displaced host holds a standing mark or a gone entry, the
    owner a standing mark, and the standby's report carries the nomination. The takeover's own listing refuses it, and
    the row names the cause: it shows an instance that a gone entry binds, a stray attachment, or no instance of the
    standby. A clean row means that the provider answered the standby's host with an older listing.
- **Expected invariant:** the shard record names the same owner, standby and active volume, and the receipt the same
  attempt and phase, at every read of this step.
- **Timeout:** none.
- **Deviation:** by the source.
  - A stray attachment that stops a fence: step 7, behind its target proof, where the volume record shows the fence:
    the owner's latest entry ended with no mark, or the owner marked and the latest entry of another displaced host
    live, or ended with no mark. Over a live entry of the owner the fence is a candidate, whether the standby's report
    carries the nomination or could not be read: detach nothing and escalate to `{escalation_owner}` with the shard
    record, the volume record and the row. A stray that stops the owner's own end leaves his entry live, so such a
    shard stays a candidate. Step 7's detach cannot be undone, and a
    shard with a stray attachment and no fence shown takes no step here: serve it by steps 1 to 7 once its owner's
    poll asks for a retirement.
  - A replacement: the loop has retired the replacement in the records or repeats that retirement, and while the
    receipt stays at `Created` the `Replace` step counts `fence-foreign` on every tick, whatever the listing then
    shows. So a count that keeps rising beside clean listings is this source. No step of this procedure moves the
    receipt: go to [RB-correlated-hold step 5](RB-correlated-hold.md#step-5-watch-the-replacement), the case at
    `Created` whose volume's record reads retired, and escalate to `{escalation_owner}` with the receipt, the
    replacement volume's record and its row.
  - A named spare whose own attachment is gone: attaching it again is `TBD - BLOCKS EXECUTION` (no production command
    sends `AttachVolume`). Escalate to `{escalation_owner}` with the shard record, the receipt and the row.
  - No source of `fence-foreign` in any of the records and rows: the instance left the listing after the loop's read.
    That holds only where every active volume and every replacement volume of the zone read clean, the replacement
    records included. Read them again after one tick of the zone loop; the count stops rising.
  - An end held back: the host keeps its attachment, the standby's takeover waits, and the loop sends the end on the
    first tick behind the cause. A standby that does not read `Live`: the end goes on once it does; where it stays so,
    escalate to `{escalation_owner}` with its last report, its instance's row and `complete.instances`. The standby's
    instance missing: its attachment is gone while its entry reads live, and
    the loop requests it again where that entry binds the directory's instance (LISTED-STANDBY in
    `failover/zone_loop/actuate.rs`); the end, and behind an ended entry the mark, goes on once the listing shows
    the instance. Where that request is withheld or does not land, escalate to
    `{escalation_owner}` with the row and the volume record. A standby whose directory row names another host's
    instance: escalate to `{escalation_owner}` with that row and the volume record; the end goes on once the row
    names the standby's own instance and the listing shows it. A full record: go to
    [RB-attach-slots](RB-attach-slots.md), the case `EntryCap`, which states what fills the record and what the
    fence's mark removes from it; an ended entry there whose pair is recorded turns gone only behind the owner's drop
    of that pair, and one of a host that never enrolled has no pair to drop. Where the owner is lost, escalate to
    `{escalation_owner}` with the volume record. A spent sequence number: no removal frees it; escalate to
    `{escalation_owner}` with the volume record. No instance to bind: escalate with the host's directory row and the
    entry that binds its instance. An owner's entry with no pair, or another host that can take no mark: as for an
    entry that can take no mark, below. A shared instance: the fence cannot part two hosts on one instance; escalate with
    the volume record, and detach nothing. A report that holds the end, the detach or the flip:
    [RB-attach-slots step 2](RB-attach-slots.md#step-2-choose-the-stall) names the reads of the reports and the rows
    and what ends each; no operator act ends it on this tree, so escalate to `{escalation_owner}` with the volume
    record, the directory rows and the reports. The listing unread: as below. A stray attachment: as for one
    that stops a fence, above, so a held end of the owner goes to `{escalation_owner}` and never to step 7. A loss
    flip awaited: the flip decides the
    shard's next owner, and the end goes on once the attempt is abandoned or its replacement is rejected; watch the replacement by
    [RB-correlated-hold step A1](RB-correlated-hold.md#step-a1-watch-the-replacement). Where that receipt reads
    `held: true` neither comes by itself: go to
    [RB-correlated-hold step 1](RB-correlated-hold.md#step-1-list-the-zones-impaired-and-lost-volumes), whose release
    lets the flip or the abandon go on.
  - The fenced instance still listed: the alarm shows no detach that was sent. The loop reads the volume once more
    ahead of its detach and sends none on a tick on which that read fails or its calls are spent
    (`ZoneLoop::detach` in `failover/zone_loop/reclaim.rs`). The attachment's `State` tells the two apart. It reads
    `attached`: EC2 took no detach; the loop asks again every `detach_settle_us`, so read the row again after one
    settle period, and where it still reads `attached` escalate to
    `{escalation_provider}` with the row, the attachment's `State` and both counts, and open
    [RB-control-plane](RB-control-plane.md) beside it only where a listing fails or the service stopped, or, where `detach-requested` and `detach-unknown`
    both stood still, take it as a write that keeps failing, below. It reads `detaching` or `busy`: a detach was taken
    and
    the process that holds the device keeps it. For the owner's instance go to
    [step F2](#step-f2-force-the-detach-of-a-fenced-instance); for another displaced host's escalate to
    `{escalation_provider}` with the row and the volume record.
  - The fenced instance gone and no mark: where the record has room for a mark of each displaced host that still owes
    one, as an end held back asks above, the mark follows two settle periods and two ticks behind the detach; read the
    record again then. A record below `MAX_EVENTS` entries has that room only with as many free or removable entries
    as marks owed.
    A record short of it: as for a full record under an end held back, above. A record with that room whose listing
    omits the instance of the named standby's live entry: as for the standby's instance missing under an end held
    back, above. Where that standby's host reads lost, the gone entry of a host with no recorded pair is written all
    the same, and a mark waits for the standby the loop names next; where it reads neither live nor lost, the host
    with that ended entry takes no new attach, so escalate to `{escalation_owner}` with the standby's last report and
    its instance's row. A record with that room and still no
    mark behind that time, while the listing shows the standby's instance and no host with a standing mark: as for a
    write that keeps failing, below.
  - A write of the fence that keeps failing: read the volume record with its version again before any other act, since
    a write with an unknown reply can still have committed, and a clean listing shows no mark. Then compare
    `part.store.outcomes.unknown` and `part.store.outcomes.refused` in two `status.json` documents of one run. Those
    counts are the zone's and name no write, and the loop's own write-back moves the version as well. Where `unknown`
    rises, go to [RB-store-degraded](RB-store-degraded.md). Otherwise escalate to `{escalation_owner}` with the shard
    record, both readings of the volume record and both documents. Change no record, and detach nothing.
  - An entry that can take no mark, an owner's entry with no pair, or an ended owner with no standby: no step of this
    procedure changes a record, so escalate to `{escalation_owner}` with the shard record and the volume record, and
    detach nothing. An ended owner with no standby waits for a standby that the loop can still name. The other two end
    by no act of the loop: each end of the shard stays held back and the count rises on every tick, until the volume
    record holds another entry for that host or the shard record names another active volume. State the two ways out in
    the escalation. One is a repair of that entry in the volume record, which no production command makes
    (`TBD - BLOCKS EXECUTION`). The other is the loss flip, for a volume that EC2 reports lost alone
    ([RB-correlated-hold](RB-correlated-hold.md#a-volume-lost-alone)): it asks that host for no mark, and it commits
    only where the volume record holds a row for each mark that it owes another host, as the next source states.
  - A flip that has no row for a mark: read the active volume's record again after one tick of the zone loop. Where
    it then holds a row for each mark, the flip goes on by itself. Where it does not, the refusal stands on each
    tick while the record lacks the row, whatever the listings show, and no step of this procedure changes a
    record. [RB-attach-slots step 2](RB-attach-slots.md#step-2-choose-the-stall), the case `EntryCap`, states what
    fills a record and which entry turns gone and is shed; for a record that holds no such entry it names no
    operator act on this tree. Escalate to `{escalation_owner}` with the shard record, the receipt, both readings
    of the active volume's record and the volume's row. State in the escalation the number of the record's entries, each host that owes a mark, that an
    attempt which reaches this check writes nothing, and that the shard goes to its replacement volume
    by that flip alone. A free row takes away this blocker alone, and no production command makes one
    (`TBD - BLOCKS EXECUTION`). Behind a freed row, read the shard record again: where it does not name the spare
    active, the flip is not shown, and this step goes on from its Action. Change no record, and detach nothing.
  - The listing unread: where `complete.volumes` reads false, go to
    [RB-route-control-plane](RB-route-control-plane.md) for `volumes-unread`. Where it reads true, the row of this
    volume alone is unreadable: escalate to `{escalation_provider}` with the row. The fence goes on once the row reads.
  - A loss path that a takeover closed: leave the standby's attachment. The count rises on every tick until that
    takeover commits. Where the standby's reports stop nominating, escalate to `{escalation_owner}` with the shard
    record, the volume record and the receipt.
  - A flip's fence with an instance still listed: read its `State` as above. It reads `attached`: the loop asks again.
    It reads `detaching` or `busy`: escalate to `{escalation_provider}` with the row and the volume record, and leave
    the instance to the loop's own detach; step F2 serves the owner's fence alone. A spare that waits:
    [RB-correlated-hold step 5](RB-correlated-hold.md#step-5-watch-the-replacement). A loss no longer confirmed: a
    sent detach alone keeps no evidence of the loss. Two things together stand in place of the reading
    (`ZoneLoop::loss_kept`): the running loop itself sent a detach for this attempt's fence under the shard record's
    present owner and `E`, and the receipt holds a fence mark of the active volume whose run of lost readings
    (`streak`) is at least the loop's own loss run. The flip then follows two clean listings of the active volume on a
    complete view. In every other case the loop waits until the loss confirms again: a loop that restarted and sent no
    detach since, an owner that restarted or changed behind the detach, and a receipt with no mark or a shorter run. A
    build that writes no mark still uses one that the receipt holds. Go to
    [RB-correlated-hold step 1](RB-correlated-hold.md#step-1-list-the-zones-impaired-and-lost-volumes) and escalate to
    `{escalation_owner}` where the volume reads healthy.
  - A flip short of its fence: watch the replacement by
    [RB-correlated-hold step A1](RB-correlated-hold.md#step-a1-watch-the-replacement), as for a loss flip awaited.
  - A marked predecessor that is listed again: escalate to `{escalation_owner}` with the shard record, the volume
    record and the row, since the mark said that this attachment had left. Ahead of the takeover, until the listing
    omits it, the loop writes no further mark of the shard and no gone entry of a host that the fence still waits for,
    and it asks the detach again. Where every other displaced host is fenced already, the takeover's own
    listing refuses it while the host is listed. Behind the takeover the loop alarms on each tick that lists the
    host and asks no detach of it while the volume record holds the host's pair.
  - A complete fence whose takeover still refuses: the standby takes over at its first role read with a clean listing.
    An instance that a gone entry binds: the loop asks its detach every `detach_settle_us`; where its attachment reads
    `detaching` or `busy`, escalate to `{escalation_provider}` with the row and the volume record. A stray attachment:
    step 7's target proof asks for a fence that still waits for an end or a mark, so it takes no complete fence, and
    no other step detaches an attachment that no entry binds: detach nothing and escalate to `{escalation_owner}`
    with the row and the volume record. No instance of the standby: the loop asks its attachment again, so read the row
    after one tick, and where it still omits the instance escalate to `{escalation_owner}` with the row and the volume
    record. A clean row: read the standby's next report, and where it still nominates escalate to
    `{escalation_provider}` with the row.
- **Retry or reconcile:** read the rows and the records again after one tick of the zone loop.
- **Rollback or roll-forward:** none.
- **Evidence:** the alarm, the rows, the shard and volume records, in `{evidence_store}`.

### Step F2: Force the detach of a fenced instance

- **Effect:** IRREVERSIBLE for the attached instance's I/O on the volume, TWO-PERSON-REQUIRED
- **Precondition:** step F1 named the owner's fence with the fenced instance still listed, its attachment's `State`
  reads `detaching` or `busy`, and this owner's own wait passed the page's bound (`FENCE_PERIODS`, three settle
  periods): two reads of his entry and of the row, at least that far apart, both show the entry ended with no mark and
  the instance `detaching` or `busy`. The count of `fence-overdue` is the zone's and can rise for another host, so it
  shows no wait of this owner. `{approver}` checked the target proof.
- **Target proof:** read together, right before the act: the shard record names the owner, the standby and the active
  volume that step F1 read; no receipt is pending at `Created`, held or unheld, whose volume the shard record names
  spare, since the loop writes no mark of the owner over such a receipt and the forced detach would then serve no
  takeover; the owner's latest entry on the active volume's record reads ended with its pair and no
  mark behind it, and names the instance; no other attach or ended entry of the record names that instance, and the
  directory lists it for no other host whose newest attach, ended or gone entry names none; no report states that
  instance for another host whose latest entry on the record is a live attach or for which the record holds a pair:
  read the `instance` of the last report of each such host under `{report_viewer}`, whatever the report's age, since
  the loop's own detach of the owner's instance holds while such a host's last report states it (`lookup_holds` in
  `failover/reconcile.rs`), and the forced detach would then take that host's attachment; a host that never
  reported, a host whose last report states no instance and a host that the directory lists retired hold nothing,
  and a report that exists and that the read does not show stops the act; the named standby's latest
  entry is a live attach with its recorded pair, and the volume's row lists its instance `attached`; and that row
  lists the owner's instance `detaching` or `busy`, and no instance that no entry of the record binds. The nomination
  is no part of the proof: behind the owner's ended entry the loop goes on without one, and a standby that restarted
  has lost it. No earlier forced detach of this pair is still on its way: `detach_settle_us` has passed since the last
  one was sent, whatever its reply.
- **Action:** `TBD - BLOCKS EXECUTION` (no production command sends `DetachVolume`). The act is a forced detach of
  that one attachment, `DetachVolume` with `Force`, by the volume's ID and the instance's ID. Send it within one tick
  of the target proof's reads; behind a longer pause read the proof again. Write its time and both ids into the
  evidence ahead of the call: the row reads the same behind a request as ahead of it, so no later read shows that one
  was sent. A reader who takes this step over and finds the approval with no such line, and no person who can say that
  none was sent, treats one as sent: he sends none until `detach_settle_us` has passed from his own first read of the
  row, and reads the whole proof again. The request names no attach entry, so one that acts late takes the attachment
  that the same instance made since. Keep the owner's host `draining` or `retired` in the directory until
  `detach_settle_us` has passed since the last request, also behind an unknown reply: in either state the loop writes
  no new entry for this host, which the shard record then names in no role. The loop's own wait ahead of a returning
  host's entry counts from the gone entry and reads no request of a person.
- **Expected invariant:** the row then omits the instance and keeps every other attachment. The act writes no record:
  the loop reads its own two listings `detach_settle_us` apart, writes the mark, and the standby's retry takes the
  shard over. A forced detach stops no process: the owner's process may still run and hold the device open. On a held
  device, one io2 volume read three times, a holder that wrote once a second had its last write acknowledged 0.50 s
  behind the call and its first error at 0.84 to 0.86 s, the first row without the instance came at 1.08 to 1.15 s,
  and no write was acknowledged behind that row. Those runs stop at the holder's first error. That no later command of
  such a process reaches the volume is a premise that stays unverified
  (`takeover-reservation-provider-premises` in `verification/obligations.json`). A mappings record that a
  bind of the volume left on the fenced instance is left in place by this step, as behind step 7's detach.
  [Step 7](#step-7-detach-a-stray-attachment-that-no-entry-binds)'s Action states the release that removes
  such a record, its conditions and the mark that it keeps over a record that names an ENI: this step runs
  no release, and its
  approval covers none.
- **Timeout:** `{detach_wait}` for the row, then two settle periods and two ticks for the mark.
- **Deviation:** the row keeps the attachment: escalate to `{escalation_provider}`. The row omits it and no mark
  follows: step F1 again. The shard record names another owner or standby, the row omits the standby's instance, or a
  receipt is pending at `Created` with its volume named spare: do not force the detach; step F1 again. The last
  report of another live or paired host of the record states the owner's instance: do not force the detach; escalate
  to `{escalation_owner}` with the report, the record and the row. The last report of such a host exists and the
  read does not show it: do not force the detach; read again, and escalate to `{escalation_owner}` with the host's
  name.
- **Retry or reconcile:** reread the row and the target proof before a second request. Send none once the row omits
  the instance.
- **Rollback or roll-forward:** none: attaching the instance again would undo the fence.
- **Evidence:** both persons, the target proof's reads, the time of each request, and the row before and after, in
  `{evidence_store}`.
