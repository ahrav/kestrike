# RB-control-plane: control-plane outage or a stopped reconciler

| Row | Content |
| --- | --- |
| Owner | `{runbook_owner}` |
| Revision | 4 |
| Status | DRAFT |
| Outcome | The operator confirms that ownership kept its static behavior, the reconciler service runs and publishes again, and provider operations it left unknown are reconciled by the loop from its listings and receipts; or the procedure ends at an act marked `TBD - BLOCKS EXECUTION` or at an escalation, with the service as it was. For a host report the loop refused for its tag: the directory's key for the host is corrected and the host's next report is accepted, or the procedure ends at such an act or at an escalation to `{escalation_security}`. |
| Applies to / excludes | An EC2 control plane that fails or denies its describe calls, an owner whose attachment listing fails, a reconciler service that stopped or stopped publishing, and a host report the loop refused for its tag. Excludes a store outage ([RB-store-degraded](RB-store-degraded.md)). |
| Entry conditions | One of the entry points below. |
| Global abort | A step would run `init` on a state directory that ran before, edit the configuration or the directory file outside step 3's approved repair and step F2's approved key correction, or send a mutating provider call by hand. |
| Required access | `{state_dir}` and control of the unit `kestrike-reconciler` on `{reconciler_host}`; `{ec2_read_role}`; `{report_viewer}`; for a repair in step 3, write access to `{config}`, or to `{directory_file}` under `{directory_lock}`; `{directory_file}`, the zone's directory lock `{directory_lock}` and `{key_custodian}` for steps F1 and F2. |
| Decision authority | `{oncall}`; `{oncall}` and `{approver}` for a repair of the configuration or the directory file in step 3; `{oncall}` requests and `{approver}`, a different person, approves step F2. |
| Highest effect and overlays | REVERSIBLE (a restart of the reconciler service, while the service only reads, as on this tree; step 3 states the limit); REVERSIBLE, TWO-PERSON-REQUIRED (a repair of the configuration or the directory file in step 3); step F2 REVERSIBLE, TWO-PERSON-REQUIRED (a key change) |
| Execution ownership | `{oncall}` executes; `{approver}` observes step F2. |
| Verification | New `status.json` documents arrive at the tick period, `complete.instances` and `complete.volumes` read true, and `status-absent` and `enumeration-unlisted` stop. A path that ends at an act marked `TBD - BLOCKS EXECUTION` or at an escalation: the unit's state and `status.json` read as before, such as a fresh and complete `status.json` beside a status that does not reach the evaluator (step 1), and the escalation is acknowledged. A refused report (steps F1 and F2): the host's next report is accepted and `zones.events.refused.tag` stands still; or, where a step ends at an act marked `TBD - BLOCKS EXECUTION` or at an escalation, the directory file reads as before the step and the escalation to `{escalation_security}` is acknowledged. |
| Escalation | `{escalation_provider}` for EC2; `{escalation_owner}` for the service; `{escalation_security}` for a refused report tag. |
| Entry points | `enumeration-unlisted`, `status-absent` (ticket, this slug); the control-plane guide's rows `sources-unread` and `instances-unread` (`RB-route-control-plane`); `report-forged` (page, through the telemetry guide `RB-route-telemetry`). |
| Evidence | The journal, the unit's exit status, `status.json` before and after, in `{evidence_store}`. |

## What the code does

- Hosts run without the reconciler: their restarts, takeovers and serving read the store and their own device,
  and a takeover is decided by the shard record's compare-and-swap (DETECTION-CARRIES-NO-SAFETY in
  `failover/detect/host.rs`). On this tree the reconciler writes nothing, so a stopped reconciler changes no
  ownership.
- A failed listing is no evidence: it neither vetoes nor moves state (NO-OBSERVATION in `failover/poll.rs`). The
  owner's report reads `entries.enumeration` `unlisted`.
- The loop reads a listing whole or not at all. A host that the tick has no instance evidence for reads `Unknown`,
  and a loss resting on a dwell or an absence count stays unknown while listings fail or arrive more than
  `LISTING_GAP_TICKS` (2) tick periods apart (`zone_loop/evidence.rs`).
- The service exits 0 on a stop, 1 on an open or clock failure, 2 on a refused configuration, 3 on a withdrawn
  store client and 4 on a refused state directory. The unit restarts it after 30 s on every exit but 2, 3 and 4
  (`crates/kestrike-reconciler/kestrike-reconciler.service`, [the reconciler guide](../../agents/reconciler.md#exit-codes)).
- A restarted service forgets its process memory: exposure clocks, dwells, the warm-up hold and the directory
  succession chain start again, and tick numbers count from 1.

### Step 1: Tell an outage from a stopped service

- **Effect:** READ-ONLY
- **Precondition:** an entry point fired.
- **Target proof:** the unit on `{reconciler_host}` whose configuration names `{zone_name}`.
- **Action:** `systemctl status kestrike-reconciler` and
  `journalctl -u kestrike-reconciler --since '{since}'`. Read the last status line and the last
  `status.json` ([reading the reconciler status](README.md#reading-the-reconciler-status)).
- **Expected invariant:** one of: the unit runs, prints a line every tick and admits its directory file (a
  control-plane outage, step 2); the unit is inactive or failed with an exit status (a stopped service, step 3).
- **Timeout:** none.
- **Deviation:** the unit runs but prints no line: a reader stopped draining its output, or a tick is still running
  its reads; read the journal's last overrun line. The unit runs and the journal prints a line
  `directory file {directory_file}: ...` at each tick, or the shard rows read `Unobserved` with source `Directory`
  or `Succession`: the loop refuses the directory file it rereads at each tick (`fn read_directory` in
  `crates/kestrike-reconciler/src/run.rs`). Such a tick reads no source, so every `complete` flag reads false
  and `sources-unread` and `instances-unread` fire with no provider fault. Step 2 does not apply: go to step 3's
  repair of the directory file. The unit runs and prints a line every tick, `status.json` is
  fresh and `complete.instances` and `complete.volumes` read true, and `status-absent` still fires: the sealed
  status does not reach the evaluator, and step 2 does not apply. Read the journal for the tick's seal error (a
  tick whose seal fails names it on standard error and leaves no `status.sealed`; a clock that stepped back
  across a restart makes a verifier refuse the run's statuses,
  [the reconciler guide](../../agents/reconciler.md#status-output)). The reads of `status.sealed`, of its
  collection and of the evaluator's acceptance are `TBD - BLOCKS EXECUTION`; escalate to `{escalation_owner}`
  with the journal.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** the unit status and journal.

### Step 2: Confirm static behavior during a control-plane outage

- **Effect:** READ-ONLY
- **Precondition:** the unit runs.
- **Target proof:** the zone's `status.json`.
- **Action:** read `complete.instances`, `complete.volumes`, `verdicts` and the shard rows' `blocker`
  (`ControlPlaneUnavailable`). Check each of the three describe calls the loop sends, since one can fail alone,
  and list every page, as the loop does: a page that fails, or a reply it cannot use, leaves the whole listing
  `Unlisted` (`ZoneListing` in `crates/kestrike-aws/src/ec2/pages.rs`):
  `aws ec2 describe-instance-status --profile {ec2_read_profile} --region {region} --include-all-instances --filters Name=availability-zone,Values={zone_name}`,
  `aws ec2 describe-volumes --profile {ec2_read_profile} --region {region} --filters Name=availability-zone,Values={zone_name} --page-size 100` and
  `aws ec2 describe-volume-status --profile {ec2_read_profile} --region {region} --filters Name=availability-zone,Values={zone_name}`.
  The loop also stops at `pages` pages a listing and at the listing's deadline
  ([the reconciler guide](../../agents/reconciler.md)): compare the number of volumes and instances listed with
  what `pages` of `{config}` covers. A first-item probe shows less: it can pass while a later page fails. The
  instance listing needs `--include-all-instances`: the loop lists stopped instances too
  (`crates/kestrike-aws/src/ec2/instances.rs`), and the CLI leaves them out by default.
  These run under the read profile and show the provider's side. They do not show the reconciler role's or an
  owner's own access: read the reconciler's error in the journal, and for `enumeration-unlisted` read the owner's
  `entries.enumeration` ([reading a host report](README.md#reading-a-host-report)); the read of a principal's
  denied calls is `TBD - BLOCKS EXECUTION`.
- **Expected invariant:** no shard row changes `target` on control-plane evidence; a shard whose plan needs that
  evidence reads `StandbyUnknown` or `OwnerUnknown`, or carries the blocker `ControlPlaneUnavailable`; a shard
  whose plan needs none keeps its state, such as `Protected` for a live owner with a named standby
  (`zone_loop/plan.rs`); no volume reads lost from an incomplete listing.
- **Timeout:** `{control_plane_wait}`.
- **Deviation:** a describe call fails with an access denial: the principal lost an action; escalate to
  `{escalation_owner}` with the error and the principal. The three full listings pass under the read profile
  while the reconciler or an owner still cannot list: read the reconciler's error in the journal before naming a
  cause. A denial names a principal that lost an action. A listing that ran past `pages` or its deadline names
  the setting or the provider's pace: EC2 may return fewer items a page than it is asked for, and slow pages
  spend the listing's one deadline, so the loop can fail where the CLI's listing and its counts pass. Escalate to
  `{escalation_owner}` with the error and the counts.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** the documents and the call's error.

### Step 3: Restart a stopped service

- **Effect:** REVERSIBLE while the service only reads, as on this tree: it writes no store record and sends no
  mutating provider call ([the reconciler guide](../../agents/reconciler.md)). A service that actuates continues
  pending creates, attaches, detaches, flips and retirements at its start, and no stop returns those: for such a
  service this step's effect class and approvals read `TBD - BLOCKS EXECUTION` until the change that opens the
  production gate names them ([RB-activation](RB-activation.md)).
- **Precondition:** the unit is inactive, failed, or restarting after an exit 1 or any other exit outside 2 to 4
  (`Restart=always`, `RestartSec=30`); or step 1 found a running unit whose loop refuses the directory file.
- **Target proof:** the exit status from step 1.
- **Action:** by exit status:
  - 1, or a stop: `sudo systemctl start kestrike-reconciler` (the unit restarts by itself after 30 s).
  - 2: the error names the failed check and the file. Both repairs below need `{approver}`, who checks the change
    against the journal's error and the file as found. A refused `{config}`: keep a copy of the file as found,
    change only the field, owner or mode the error names, and start; the copy put back undoes the repair, and the
    service reads the file only at a start. A repair that would change `state`, `region`, `table`, `zone` or
    `name` points the service at another store, zone or state directory and is no repair of this step: keep the
    unit stopped and escalate to `{escalation_owner}`. A refused directory file is repaired under
    [the directory-file edit rules](README.md#editing-the-directory-file): hold `{directory_lock}`, change only
    what the error names, raise `version` by one, write and compare the new file, and rename it over the old one;
    the previous content at a higher version undoes it. The rules' status proof needs a running tick, which a unit
    stopped on exit 2 does not give, so the approver's check stands in its place. Then start.
  - A running unit whose loop refuses the directory file (step 1): the same repair of the directory file, with
    `{approver}` and under the same rules, and the unit left running. The rules' status proof cannot hold here
    either: the refusal gives the `Unobserved` rows that proof excludes, and the last admitted status can be
    older than the bad file. In its place `{approver}` checks the change against the journal's error and the last
    content the loop admitted, which is the previous file where an edit broke it (the rules' last line: restore
    the previous content at a version above both). With no copy of an admitted content the repair has no
    target proof: stop and escalate to `{escalation_owner}`. The loop rereads the file at its next tick; the next
    document reads the new `directory_version` and its `complete` flags read true again.
  - 3: read the alarm in the last line `ClientWithdrawn: the store client's alarm reads ...` of the stopped run
    (`journalctl -u kestrike-reconciler -n 50`); a `status.json` that disagrees is stale. `Regression`,
    `Checkpoint` or `Namespace`: do not start; follow [RB-store-degraded](RB-store-degraded.md#store-restore).
    `Log`: repair the disk under `{state_dir}`; start once only when the original table is unchanged and
    `{state_dir}/watermark` is the file the service last wrote (no restore, snapshot or rename touched it since the
    service started). A readable file does not show this. A lost or replaced file, or a cause you cannot confirm:
    keep the unit stopped and follow [RB-store-degraded](RB-store-degraded.md#step-w1-restore-the-watermark-file).
  - 4 with `another process holds the directory's lock` (`StateError::Busy` in
    `crates/kestrike-reconciler/src/state.rs`): a live process holds the directory's `flock`, and no repair of
    the directory ends that. Leave the directory and its files unedited. Find the holder: `sudo lsof {state_dir}`
    lists the processes with the directory open, and `ps -o pid,lstart,args -p <pid>` shows each one's start and
    command. A reconciler process of this host started outside the unit: stop it (`sudo kill -TERM <pid>`; it
    reads only, as this step's effect states), wait until `sudo lsof {state_dir}` lists no process, then start the
    unit. The unit's own main process (`systemctl show -p MainPID kestrike-reconciler`): the service runs; start
    nothing and return to step 1. A holder you cannot name, or one on another unit or host: keep the unit stopped
    and escalate to `{escalation_owner}` with the listing.
  - 4 with any other cause: read the cause in the journal's line `state directory: ...`. The directory
    failed a check, or a publish failed: repair the state directory as
    [the reconciler guide](../../agents/reconciler.md#state-directory) states, then start. The directory ran before
    and holds no `watermark`, or the repair would put another `watermark` file in place: keep the unit stopped and
    follow [RB-store-degraded](RB-store-degraded.md#step-w1-restore-the-watermark-file). Restoring a `watermark`
    file is that step's act, with its two approvals, and no part of this step. Never run `init` over a directory
    that ran before.
  - Any other exit status, or a death by a signal (`systemctl status kestrike-reconciler` reads `code=killed`
    or `code=dumped`; a Rust panic exits 101): record the status and the journal's last lines
    (`journalctl -u kestrike-reconciler -n 50`). The unit restarts by itself after 30 s; when it is stopped,
    start it once. When the next run also ends by exit 1, by another status of this branch or by a signal, the
    same one or another (a panic after a kill, say), stop the unit (`sudo systemctl stop kestrike-reconciler`) so that it does not
    restart every 30 s, and escalate to `{escalation_owner}` with both runs' journal lines.
- **Expected invariant:** the service reloads the recorded watermark before its first request and prints a line per
  tick.
- **Timeout:** two tick periods (`tick_us`, default 10 s).
- **Deviation:** it exits again with the same status, or two runs in a row end by exit 1, by another status
  outside 2 to 4 or by a signal, whether or not the two match: stop the unit
  (`sudo systemctl stop kestrike-reconciler`) and escalate to `{escalation_owner}`.
- **Retry or reconcile:** one start per repair.
- **Rollback or roll-forward:** `sudo systemctl stop kestrike-reconciler`; after a repair, also the file as
  found put back (`{config}`) or the previous content at a higher version (the directory file).
- **Evidence:** the start time and the first status line; for a repair, both persons and the error. For
  `{config}`, both files. For the directory file, the change with every key left out, and for each key that
  changed its host and a SHA-256 of the key ([evidence](README.md#evidence)); the full copies stay in the file's
  own protected directory and never reach `{evidence_store}`.

### Step 4: Reconcile provider operations left unknown

- **Effect:** READ-ONLY
- **Precondition:** the service runs again.
- **Target proof:** the zone's `status.json`.
- **Action:** watch the shard rows over the next ticks. The loop reconciles without an operator: an issued create
  repeats its token on the restarted loop's first actuation, and attach and detach steps read the volume's
  attachment listing before they ask again (`crates/kestrike-aws/src/ec2/actions.rs`,
  `failover/zone_loop/actuate.rs`, RECORD-SETTLED). On this tree the service sends no mutating call, so nothing is
  left unknown; the step applies once the production gate opens.
- **Expected invariant:** the warm-up hold reads on (`holds.warm_up`) until the settle time passed and each source
  read complete once; with the report source answering `Unreachable`, it stays on while the directory lists a host
  in the zone.
- **Timeout:** `{warm_up_wait}`.
- **Deviation:** a shard row reads `Replacing` with `phase` `Issued` for many ticks: its creates keep failing or
  returning an unknown outcome. A token EC2 dropped shows instead as two volumes under one token value; see the
  orphan cleanup procedure [RB-orphan-cleanup](RB-orphan-cleanup.md). With one volume or none under the token, no
  step of this procedure repeats a create: escalate to `{escalation_provider}` with the create errors of the
  journal and to `{escalation_owner}` with the rows, and stop.
- **Retry or reconcile:** none for the operator.
- **Rollback or roll-forward:** none.
- **Evidence:** the documents.

### The status-absent window

`status-absent` reads a zone's status absent after 60 s without a new accepted status on the evaluator's receive
clock. Keep `tick_us`, plus the tick's own duration and the collection delay, below that window. After a wall-clock
step back across a restart, a verifier can refuse the new run's statuses as `Duplicate` until a new seal carries a
stamp above the lowest it kept; correct the clock against a trusted source and keep the verifier's replay state
([the reconciler guide](../../agents/reconciler.md#status-output)).

## A report the reconciler refused

`report-forged` (page, from the telemetry guide): the loop refused a host report whose tag failed under the report
key the directory holds for the report's host (`failover/report.rs`, `Reader::accept`). The cause is a key the
directory and the host disagree on, after a key change on one side, or a report the host's key did not seal.

### Step F1: Compare the keys

- **Effect:** READ-ONLY
- **Precondition:** `zones.events.refused.tag` rose.
- **Target proof:** the host whose report was refused: `TBD - BLOCKS EXECUTION` (no output names the host of a
  refused report; the sealed status carries only the count).
- **Action:** compare the host's entry in `report_keys` of `{directory_file}` with the key the host derives
  (`TBD - BLOCKS EXECUTION`: no command prints a host's report key); read the directory's `version` history for a
  key edit. On this tree the reconciler's report source answers `Unreachable` for every host, so no report reaches
  the tag check and `report-forged` cannot fire from the service.
- **Expected invariant:** a refused report changes no state of the loop.
- **Timeout:** none.
- **Deviation:** the keys agree: treat the report as forged; escalate to `{escalation_security}`.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** the directory versions and the journal line.

### Step F2: Correct the directory key

- **Effect:** REVERSIBLE, TWO-PERSON-REQUIRED
- **Precondition:** step F1 found the directory's key stale; `{approver}` agrees.
- **Target proof:** the host number and its current key from `{key_custodian}`, and the proof
  [editing the directory file](README.md#editing-the-directory-file) asks.
- **Action:** `TBD - BLOCKS EXECUTION` while step F1 cannot compare the keys. Once it can: write the host's key into
  `report_keys` as [editing the directory file](README.md#editing-the-directory-file) states. The loop forgets the
  report state of each host whose report key changed.
- **Expected invariant:** the next report of the host is accepted.
- **Timeout:** one report period.
- **Deviation:** refused again: escalate to `{escalation_security}`.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** the previous key at a raised version.
- **Evidence:** both version numbers and a SHA-256 of each key, never the key.
