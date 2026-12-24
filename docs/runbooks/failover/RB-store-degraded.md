# RB-store-degraded: store outage and store restore

| Row | Content |
| --- | --- |
| Owner | `{runbook_owner}` |
| Revision | 21 |
| Status | DRAFT |
| Outcome | Outage: the store answers again and the held work drains with no operator write. Restore: the reconciler stays stopped and the case is escalated with one of two statements. Either the fleet is closed on the restored table: no process that opened `{store_table}` before the restore runs on it, by step R2's evidence or because the name was never rebound. Or the fleet is not shown closed. This runbook has no reopen step. A host owner's failed watermark log: the withdrawal is read and the repair is escalated, and the log is neither deleted nor reset. A reconciler store call that ended at its host's resolver or in the TLS handshake: the host's own path is read (step H1) and the case is escalated to `{escalation_network}`, or to `{escalation_owner}` for a host clock that reads wrong. |
| Applies to / excludes | A store that fails or times out requests (an outage), and a store table that was restored, recreated or went back (a restore), a host owner's store client that withdrew because its own watermark log failed, and a store call of the reconciler that ended at its host's resolver or in the TLS handshake, which the unit's lines name as `stage: Resolve` or `stage: Handshake`. Excludes one shard whose records do not decode (the store guide's entry for `store-unread`), a restart hold on one store error other than `unknown` ([RB-blocker](RB-blocker.md#a-restart-held-on-a-store-error)) and a recovery write of unknown outcome ([RB-unknown-write](RB-unknown-write.md)). |
| Entry conditions | One of the entry points below. |
| Global abort | A step would write a store record, delete or reset a watermark, start the reconciler over a watermark older than its last raise, start a host owner's client over a watermark log that was deleted, reset or replaced by an older copy, or bind `{store_table}` to another table while a process that opened it runs. |
| Required access | `{report_viewer}`; `{state_dir}` on `{reconciler_host}`; for the journal lines step 1 routes by, membership of a group that reads the system journal on that host (`systemd-journal`, or `adm` where the host grants it); a shell on `{reconciler_host}` for the reads of step H1; `{store_read_role}`; control of the unit `kestrike-reconciler` on each `{reconciler_host}` whose configuration names the table, for the restore section; control of the owner and standby processes for step R2 (`TBD - BLOCKS EXECUTION`); access to the host's watermark log for step L2 (`TBD - BLOCKS EXECUTION`). |
| Decision authority | `{oncall}` for the outage and for step H1; `{oncall}` and `{escalation_store}` for the restore; `{oncall}` and `{approver}` for steps R2 and W1; `{oncall}` for step L1, and `{oncall}` and `{escalation_store}` for step L2. |
| Highest effect and overlays | IRREVERSIBLE, HIGH-BLAST-RADIUS, TWO-PERSON-REQUIRED (step R2, the stop of every owner and standby process that opened the table name, `TBD - BLOCKS EXECUTION`); IRREVERSIBLE, TWO-PERSON-REQUIRED (step W1, a watermark restore, `TBD - BLOCKS EXECUTION`); READ-ONLY for the outage; REVERSIBLE for the reconciler stop; the effect of step L2, the repair of a host's watermark log, reads `TBD - BLOCKS EXECUTION` |
| Execution ownership | `{oncall}` executes. |
| Verification | Outage: `entries.invalidations` falls back below its limit, and `entries.store.unknown`, `entries.store.unavailable` and `entries.store.refused` stop rising on every owner; `complete.store` reads true in `status.json`. Restore: every reconciler unit of step R1 stays stopped, or step R3's statement reads not shown closed and names the unit that could not be shown stopped; the escalation is acknowledged with step R3's statement, closed or not shown closed. An outage path that ends at an escalation or at an act marked `TBD - BLOCKS EXECUTION`: the documents and the unit's state read as before, and the escalation is acknowledged. A host owner's failed watermark log (steps L1 and L2): the entry reads `entries.watermark` `log`, and the shard record, or its raw item and `ver` where it cannot be read or decoded, reads as step L1 read it; or the entry reads `clear` on a later report, and that entry's `entries.tenure` and the shard record's `ver` at that read are recorded with the escalation; or a later report holds no entry for the volume, and the last report that held it and the shard record's `ver` at that read are recorded with the escalation. A rerun's session comes from its own acknowledged write (`Rerun` in `host/exit.rs`), so under `clear` the record can read otherwise than step L1 first read it, and that is no failed verification. On each branch the escalation is acknowledged. A resolver or handshake stage (step H1): the lines that name the stage and the reads of step H1 are recorded, and the escalation is acknowledged. |
| Escalation | `{escalation_store}`; `{escalation_owner}` for an outage that outlasts `{store_wait}` (step 2), for a restore (steps R2 and R3), for a denial, an expired token or a failed credential read of the role the service signs as (step 1) and for a host clock that reads wrong (step H1); `{escalation_network}` for a resolver or handshake stage (step H1) and for a `Connect` stage beside a provider's check that passes (step 1). |
| Entry points | `store-unknown-rate`, `store-unknown-rate-reconciler`, `mutation-backlog-full` (ticket, this slug); `store-unread` for a failed read, `warm-up-unended` with the source `store` and `publication-stuck` with a rising store counter (ticket, each through its guide: the store guide `RB-route-store`, the control-plane guide `RB-route-control-plane` and the recovery guide `RB-route-recovery`); a store restore planned or detected (`store-instance-change`, `store-instance-change-reconciler`, `store-regression`, `store-regression-reconciler`, read in the store guide `RB-route-store`). A host owner's failed watermark log: `store-regression` with `entries.watermark` `log` (page, through the store guide). |
| Evidence | Report entries and `status.json` documents across the outage, the unit's exit status, in `{evidence_store}`; for a host owner's failed watermark log, the entry's fields, the shard record or its raw item and its `ver` (step L1), and the escalation record (step L2); for a resolver or handshake stage, the unit's lines that name it and the reads of step H1. |

## What the code does during an outage

- Each store call has one deadline (1 s for DynamoDB, `crates/kestrike-aws/src/config.rs`) and makes no retry.
  A failed read returns `Unavailable`; a write that times out with a request byte possibly written is
  `Unknown`, since it may still commit (`storage/store/dynamo.rs`, `storage/store/contract.rs`). `Unknown`
  means that a request byte of the write may have reached the service. A write whose call ended before its first request byte, at the refresh of the
  instance role's credentials, at the name lookup, at the connect or in the TLS handshake, did not commit: the store class refuses it as `Unsent`
  (`Fault::Unsent` in `storage/store/dynamo.rs`, from the call's stage in `crates/kestrike-aws/src/dynamo.rs`),
  and the client counts it as `refused` (`submit` in `storage/store/client.rs`). `store-unknown-rate` reads
  `entries.store.unknown` alone, so an outage in which an owner's writes all end before they are sent raises that
  alarm for no owner: `entries.store.refused` rises there, beside `entries.store.unavailable` for its reads, and
  `mutation-backlog-full` reads the INVALIDATEs it holds.
- A call of the reconciler's store client that ends before a complete reply names the stage it ended at
  (`Stage` in `crates/kestrike-aws/src/client.rs`): `Credentials`, `Resolve` (the name lookup through the host's
  resolver), `Connect`, `Handshake(<cause>)` (the TLS handshake) or `Exchange` (behind the first request byte).
  At a start the stage stands in the line of exit 1, as `stage: <stage>`. Under a running unit the line of a
  tick's failed store reads (step 1) goes on, where reads of the tick ended so, with the first of them:
  `tick <n>: store: GetItem of <key> returned <fault>; the first call that ended before a complete reply: Fault { action: "GetItem", stage: <stage>, kind: <kind>, elapsed: <time> }`
  (`crates/kestrike-reconciler/src/run.rs`), behind the count where more than one read failed. A reply that
  carries an error code, a throttle or a denial among them, is a complete reply and adds no such words to the line.
  A call has one deadline for all its stages, so `kind: TimedOut` names the stage in which that deadline ran
  out, and not the stage that spent it.
  [The reconciler guide](../../agents/reconciler.md#store-call-faults) lists the stages and the causes of a
  handshake. A call that ends at `Resolve` or at `Handshake` ended on the reconciler host's own path, at its
  resolver or with the peer the resolver named, and the rows read `Unobserved` from `Store` as they do in an
  outage.
- A serving owner keeps answering GETs in a store-wide outage. It answers GETs as misses only when its own
  shard-record read is older than `W_US` (5 s) and an admitted peer of its zone reports a successful
  shard-record read more than `M_US` (1 s) after this tenure's first failed one (`failover/withhold.rs`): a
  host-local partition. The owner's entry reads `entries.withheld` true while it withholds.
- INVALIDATEs stay held until their coverage page write is acknowledged. At `INVALIDATIONS` (64) held pairs the
  owner refuses a new pair `Contended` (`net/owner.rs`), which the wire path answers by dropping the frame as
  declined, with no typed reply; `mutation-backlog-full` reads that gauge. Behind the acknowledged write the owner
  queues INVALIDATED in the peer's reply ring, whose capacity the owner's configuration sets, and a full ring drops
  the reply and counts it (`queue_reply` in `net/serve.rs`); the client keeps 64 untaken acknowledgments
  (`INVALIDATED_INBOX` in `net/client.rs`) and drops the next. So a wire caller cannot tell three cases apart: a
  hold refused at 64 pairs, a held pair waiting for its page write, and a committed pair whose acknowledgment was
  dropped.
- Ownership writes wait: a restart bump that fails holds, a record read that fails ends the process
  `Rerun::Records`, and the next incarnation runs once the supervisor reruns it (`host/exit.rs`). A bump whose
  reply is unknown pages `unknown-recovery-write`; a bump the store refused pages `hold-store` only where its
  entry reaches a report: a hold that ended `Exit::Held` leaves the host's reports none
  ([the store hold](RB-blocker.md#a-restart-held-on-a-store-error)). A bump that was not sent reads `refused`
  (`Refusal::Unsent`); its hold hands over a final status, so its entry reaches the host's reports and
  `hold-store` pages on it, and its rerun bumps from the same `E`.
- The reconciler's survey reads only. A tick that reads a shard's records in part leaves that shard `Unobserved`
  with source `Store` and clears `complete.store`; reads never tally `Unknown`, so
  `store-unknown-rate-reconciler` watches a loop that writes, which the service does not run.

### Step 1: Confirm the outage

- **Effect:** READ-ONLY
- **Precondition:** an outage entry point fired.
- **Target proof:** the store table `{store_table}` in `{region}`.
- **Action:** read the unit's state, `systemctl status kestrike-reconciler`, and `status.json`
  ([reading the reconciler status](README.md#reading-the-reconciler-status)): `complete.store`, the shard rows
  with `state` `Unobserved` and `source` `Store` and their `error`, and `client`. A running unit names a tick's
  failed store reads in its journal, one line a tick:
  `kestrike-reconciler: tick <n>: store: GetItem of <key> returned <fault>`, the key and the fault of the tick's
  first failed read, with the count where more than one read failed
  ([the reconciler guide](../../agents/reconciler.md#failed-reads)); a row's `error` reads
  `Unavailable(<fault>)` where every failed read of its tick returned that fault. Tell the faults apart by
  the line. A code, such as `AccessDeniedException`, `ThrottlingException`,
  `ProvisionedThroughputExceededException`, `ResourceNotFoundException` or `ExpiredTokenException`, is the
  store's own answer. `Unsent` is a call that ended before its first request byte, at the read of the
  instance role's credentials, at the host's resolver, at the connect or in the TLS handshake. `Transport` is
  a call that may have reached the store, and
  the tick's duration is the separating read under it,
  `jq '(.ended_us - .observed_us) / 1000000'` on the document whose `tick` is the line's, of the same
  invocation: a tick shorter than one second for each read the line counts rules out that every counted read
  ran to its 1 s deadline. A longer tick shows neither a silent store nor a slow one, the count holds the
  failed reads of every fault, and where a later tick replaced that document the reading is unread. A
  journal that was not read leaves the fault unread beyond the row's `error`, and an empty reply of
  `journalctl` shows no absence of a line. Read the stage of the store
  calls the unit lost, ahead of any escalation to the store: the line of a tick whose reads ended before a
  complete reply goes on with `; the first call that ended before a complete reply: ...` and names that call's
  stage as `stage: <stage>`, and a unit
  that ended on exit 1 names it in its last line. Read both from the unit's own invocation,
  `journalctl _SYSTEMD_INVOCATION_ID="$(systemctl show -p InvocationID --value kestrike-reconciler)"`, and take
  a line for a document's rows only where its `tick <n>` is the document's `tick` in that invocation: each run
  counts its ticks from 1. The unit does not restart after
  exit 3, and a unit that stopped on exit 3 withdrew its store client whatever `client` reads: a withdrawing tick
  whose publish failed leaves the document of the tick before it. Read the hosts' `entries.store.unknown`,
  `entries.store.unavailable`, `entries.store.refused`, `entries.invalidations`, `entries.withheld` and
  `entries.watermark` ([reading a host report](README.md#reading-a-host-report)). Compare each counter across
  reports of one tenure, as step 3 does. A rise of `entries.store.refused` shows refused writes of any kind: a
  write that was not sent shares the counter with a condition that did not hold, a rejected request and a
  denied principal. Check the table's health with the provider:
  `AWS_IGNORE_CONFIGURED_ENDPOINT_URLS=true command aws dynamodb describe-table --profile {store_read_profile} --region {region} --table-name {store_table} --output json`.
  The command asks for JSON output: the table's health is read only from a reply that is one JSON object with a `Table` object, and an absent output or one of another form is unread.
- **Expected invariant:** the unit runs and `client` reads `Admitted`: an outage withdraws no client.
- **Timeout:** none.
- **Deviation:** by the client that withdrew, or by the unit's state where none did:
  - No client withdrew, the unit runs, and its journal line names a code. `AccessDeniedException`: the role
    the service signs as lacks `dynamodb:GetItem`, and a role that holds `dynamodb:DescribeTable` alone starts
    and then fails every read; it goes to the role's owner: escalate to `{escalation_owner}` with the line, as
    [RB-control-plane step 2](RB-control-plane.md#step-2-confirm-static-behavior-during-a-control-plane-outage)
    sends an EC2 denial. `ResourceNotFoundException`: the store found no table under the name at that read;
    escalate to `{escalation_store}` at once with the line and the provider's check of this step, go on to
    step 2, and enter [the restore section](#store-restore) only on its own entry conditions. A throttling
    code, and every code this list does not name: escalate to `{escalation_store}` with the line and its
    count, and go on to step 2. `ExpiredTokenException`: the store read the service's credentials as expired;
    escalate to `{escalation_owner}` with the line and the time `date -u` prints on `{reconciler_host}`
    beside a reference clock's. `Unsent` or `Transport`: the line names the stage of the tick's first call
    that ended before a complete reply; follow the last branch of this Deviation by it. Where an `Unsent`
    line names no stage, read the tick's `instances:` and `volumes:` lines. Where one reads `failed at Credentials`
    ([the reconciler guide](../../agents/reconciler.md#credential-read)), escalate to `{escalation_owner}`
    with the lines; such a line is another call's of the same tick, and its absence rules no credential
    failure out. In both cases go on to step 2 for an outage that the hosts' entries or the provider's check
    show.
  - The reconciler's: `client` reads `ClientWithdrawn`, or the unit stopped on exit 3. Read its alarm in the last
    line `ClientWithdrawn: the store client's alarm reads ...` of that run
    (`journalctl -u kestrike-reconciler -n 50`), since `status.json` can hold an earlier tick. `Regression`,
    `Checkpoint` or `Namespace`: go to [the restore section](#store-restore). `Log`: first read from the
    evidence of step R1 of this runbook whether that step recorded the unit and still holds it, as the third
    branch of this Deviation reads it. A unit that step R1 recorded and still holds stays stopped, and
    RB-control-plane step 3 is not followed for it. Nor is it followed for a unit that no record that was read
    holds but that the read does not show free of the hold: record and escalate for such a unit as the third
    branch says. For a unit that no record of step R1 holds, follow
    [RB-control-plane](RB-control-plane.md#step-3-restart-a-stopped-service) for exit 3.
  - A host owner's: a report's `entries.watermark` names an alarm. The label is that host's alarm, and the
    reconciler's journal does not carry it: a `ClientWithdrawn` line there names the reconciler's own alarm.
    `regression`, `checkpoint` or `namespace`: go to [the restore section](#store-restore). `log`: follow
    [a host owner's failed watermark log](#a-host-owners-failed-watermark-log).
  - No client withdrew and the unit does not run: it reads `failed` after exit 2 or 4, `inactive` after a
    stop, or `activating (auto-restart)` between two runs, since it starts again every 75 s after exit 1,
    another exit status or a signal (`Restart=always`,
    `RestartSec=75`, `RestartPreventExitStatus=2 3 4`). `status.json` is then the last run's document and shows
    nothing of this outage: read the outage from the hosts' entries and the provider's check. The unit's exit
    status and `InvocationID` stand in `systemctl status` and `systemctl show` only on an enabled unit or on
    one that ended `failed`; for a unit that is not enabled and reads `inactive (dead)` with no status, read
    the journal's `Main process exited, code=exited, status=<n>/<NAME>` line of its last run, whose
    `INVALIDARGUMENT`, `NOTIMPLEMENTED` and `NOPERMISSION` are the service manager's names for exits 2, 3 and
    4 and carry no cause. By the last
    run's exit status and journal line (`journalctl -u kestrike-reconciler -n 50`):
    - A unit that step R1 of this runbook recorded and still holds stays stopped, whatever its exit status
      reads: a unit that step stopped, one it stopped between two runs, and one it found stopped and left as it
      was. The hold ends at the reopen step, which this runbook does not have, or at step R1's rollback before
      a planned restore that did not take place. This step's fields show neither the hold nor its end: a clean
      stop exits 0 and leaves a `status.json` whose `client` reads `Admitted`, and the other two keep the exit
      status of their last run. Read both from the evidence of step R1, which names each unit, its state before
      the stop and, where the rollback ran, its time and what it did with each unit. Do not start or repair a
      unit under the hold and do not follow RB-control-plane step 3 for it; go on to step 2 with the hosts'
      entries. A rollback's record ends the hold of its own run of step R1 alone: a unit that the rollback
      returned or left as it was is held no longer by that run, the branches below apply to it only where no
      record of another run of step R1 still holds it, and a unit that such a record still holds stays held.
      A unit that no record that was read holds, but that this evidence does not show free of the hold,
      because it cannot be read or its records do not show that none of them holds the unit, gets no start and
      no repair from this step either, and RB-control-plane step 3 is not followed for it; this read stops no
      unit, and a unit that starts again by itself still does so. Record that step R1's disposition of the unit
      is unknown, and never that none was recorded, escalate to `{escalation_store}` with each record of step
      R1 that was read, and go on to step 2 with the hosts' entries.
    - Exit 1 with `store table ...: DescribeTable call failed` and `stage: Connect` or `stage: Exchange` in the
      line: the one call that opens the table at the start ended on the wire, before its first request byte or
      before a complete reply, which the outage itself gives. The unit starts again by itself; go on to step
      2, and read `status.json` once a run publishes again. Where the provider's check of this step passes and
      the runs still end so, the store is not the cause: take the last branch.
    - Exit 1 with `store table ...: DescribeTable call failed` and `stage: Resolve` or
      `stage: Handshake(<cause>)` in the line: the one call that opens the table ended at the host's resolver or
      in the TLS handshake, before a request byte left for the store. The unit starts again by itself. Follow
      [step H1](#step-h1-read-the-hosts-resolver-clock-and-peer), and go on to step 2 only where the provider's
      check of this step or the hosts' entries show the outage as well.
    - Exit 1 with `store table ...: DescribeTable returned ...` or `DescribeTable reply is unusable`: the
      service answered with an error code, or with a table that fails the open checks. A code that ends in
      `AccessDeniedException` is a denial for the role the service signs as and goes to the role's owner:
      escalate to `{escalation_owner}` with the line, as RB-control-plane step 2 sends an EC2 denial. A code
      that ends in `ExpiredTokenException` goes to `{escalation_owner}` as well, with the line and the time
      `date -u` prints on `{reconciler_host}` beside a reference clock's. For
      every other code escalate to
      `{escalation_store}` with the line and the provider's check of this step, and go on to step 2 for the
      hosts.
    - Every other stopped state has a cause of its own, exit 1 with `stage: Credentials` in a
      `DescribeTable call failed` line among them: there the service's read of its instance role's credentials
      failed before any request to the store, which no store outage gives. Follow
      [RB-control-plane step 3](RB-control-plane.md#step-3-restart-a-stopped-service) by the exit status, and
      go on to step 2 for the outage with the hosts' entries.
  - No client withdrew, the unit runs, and its lines name the stage of the store calls it lost. A line names
    the stage of its tick's first lost call, and leaves the stages of the tick's other failed reads unread:
    follow each branch below that a line of the read selects.
    - `stage: Resolve` or `stage: Handshake(<cause>)`: the calls ended at the host's resolver or in the TLS
      handshake, before a request byte left for the store. Follow
      [step H1](#step-h1-read-the-hosts-resolver-clock-and-peer), and escalate to `{escalation_store}` for this
      unit's rows only where the provider's check of this step or the hosts' entries show the outage as well.
      `Handshake(Io)` does not tell the host's path from the endpoint's own front, which accepted the
      connection and did not complete the handshake: follow step H1 and go on to step 2 as well.
    - `stage: Credentials`: the read of the instance role's credentials failed before any request to the store,
      which no store outage gives. Escalate to `{escalation_owner}` with the lines.
    - `stage: Connect` or `stage: Exchange`: the calls ended at the connect or behind their first request byte,
      which the outage itself gives. Go on to step 2. Where the provider's check of this step passes and the
      ticks still lose their calls at `Connect`, the store is not shown as the cause: escalate to
      `{escalation_network}` with the lines as well.
    - The rows read `Unobserved` from `Store` and the read holds no line that names a stage for their ticks:
      the stage of their calls is unread. A reply that carries an error code names no stage in its line, and
      neither does a build without these words or a journal read that does not reach the tick. Go on to step 2
      with the provider's check and the hosts' entries.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** the unit's state, the documents and entries, and the unit's lines that name a stage.

### Step 2: Wait and observe

- **Effect:** READ-ONLY
- **Precondition:** step 1.
- **Target proof:** as step 1.
- **Action:** escalate to `{escalation_store}`; take no write. Read the same fields every `{store_poll}`.
- **Expected invariant:** no shard record changes owner on store evidence; host loss during the outage still ends
  in a takeover only through a committed compare-and-swap.
- **Timeout:** `{store_wait}`.
- **Deviation:** a host's store client withdraws during the outage (`entries.watermark` names `log`): follow
  [a host owner's failed watermark log](#a-host-owners-failed-watermark-log). `{store_wait}` passes with no
  recovery: escalate again to `{escalation_owner}` and keep observing.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** the series of reads.

### Step 3: Verify the backlog drains

- **Effect:** READ-ONLY
- **Precondition:** the store answers again (`describe-table` and the reconciler's `complete.store`).
- **Target proof:** as step 1.
- **Action:** read `entries.invalidations` on each owner across consecutive reports: the INVALIDATEs held through
  the outage write their pages, and the gauge falls below its limit (`INVALIDATIONS`, 64) and stays below it.
  INVALIDATEs that arrive after the store answers hold until their own page write, so a busy owner's gauge need
  not reach 0. A wire caller whose INVALIDATE is unacknowledged resends it, as the client's own rule has it
  (`Client::invalidate` in `net/client.rs`): it keeps polling the client and takes each acknowledgment with
  `take_invalidated` after a poll. An acknowledgment settles a call where the same client received it and its
  request field, its key and both bounds of its interval equal that call's (`acknowledge` in
  `net/driver/mod.rs` states the match); each client counts its request fields from zero, and an acknowledgment
  that matches no call this way settles nothing. Where none settles a call of this invalidation, its earlier
  attempts for that key and interval among them, it sends a new `invalidate` call: a call that returns `Ok`
  returns a new request field, and a call that returns an error gives none. It sends one call at a time: the
  next goes only once the earlier call's own deadline has passed, which the caller sets (the hosted client's
  `Handle::invalidate` takes it as `deadline_us` and ends the invalidate `Expired` there), so a poll alone
  sends no copy.
  The owner joins a resend to a row it still holds for that pair where the row is of the same peer and session,
  or was held with no wire asker; a resend under another session is held as a row of its own, under the same
  limit, where it can be refused `Contended` with no typed reply. One acknowledged page write answers every row
  of its pair while the owner's coverage is open and the write is in flight when its reply is applied
  (`Owner::cover_end` in `net/owner.rs`). A withdrawal, a close or a spent tenure drops the held rows with no
  reply, and a spent tenure refuses each later INVALIDATE with no typed reply (`Owner::refuse_mutations`); the
  caller's own wait and escalation then decide. A resend of a committed pair is held
  as a new pair, under the same limit, which a page write of its own acknowledges. The resend's bound is this
  step's `{store_wait}`: counted from the Precondition (the store answering again), on the operator's clock at
  each report read, and not restarted by a resend; behind it, the Deviation's escalation stands. An INVALIDATE
  succeeds only on an acknowledged coverage write. Read `entries.store.unknown`, `entries.store.unavailable` and `entries.store.refused` across reports
  of one tenure on each owner, the entry's `entries.tenure` equal in both reports: all three stop rising, since
  the reconciler's reads and the provider's reply do not show that the owners' own reads and writes succeed, and
  a write the store denies counts as `refused` alone.
  That counter also counts condition and size refusals (`submit` in `storage/store/client.rs`), one for each
  write whose unknown outcome committed during the outage and whose repeat at the old basis the store refuses,
  so it can rise while the backlog drains and then stops. It also counts each write that was not sent
  (`Refusal::Unsent`), so it rises on an owner whose credential refreshes, name lookups, connects to the store
  or TLS handshakes fail.
  A new tenure starts each count from 0, and a same-host
  restart inside one boot starts one, so the first reading under a new tenure is a baseline and enters no
  comparison. Read `entries.recovery.outcome` of held restarts: a rerun reads `running`, then completes.
- **Expected invariant:** no operator write was needed; before the timeout each of an owner's three counters,
  `entries.store.unknown`, `entries.store.unavailable` and `entries.store.refused`, stands still across
  consecutive reports of one tenure, on every owner.
- **Timeout:** `{store_wait}`.
- **Deviation:** a restart still holds with `entries.recovery.store` `unknown` after the store answers: open
  [RB-unknown-write](RB-unknown-write.md), which reads the shard record before any other act, since the write
  may have committed. A restart still holds on any other store class: open
  [RB-blocker](RB-blocker.md#a-restart-held-on-a-store-error), whose section excludes `unknown`. A restart that
  holds again on a bump that was not sent keeps its entry in the host's reports, where `entries.recovery.store`
  reads `refused` beside check `bump` and next `hold`, and `hold-store` pages on it. A restart that holds again
  on any other such class and ended `Exit::Held` leaves the host's reports no entry, so neither that field
  nor this step's counters show it: its signals are `producer-missing` and `shard-silent` for its volume, or a
  denied write of its restart, as [the store hold](RB-blocker.md#a-restart-held-on-a-store-error) says. A gauge
  that stays at its limit while the store answers: escalate to `{escalation_store}`. An owner's
  `entries.store.unavailable` still rises past the timeout: that owner's reads still fail, and the outage is not
  over for it; escalate to `{escalation_store}` with the host and return to step 2. An owner's
  `entries.store.refused` still rises past the timeout: a denial is still in force, a writer's condition
  refusals continue, or the owner's writes still end before they are sent, at its credential refresh, its
  name lookup, its connect or its TLS handshake; the report carries no count by kind, and the read of a principal's denied calls tells a denial from
  the other two (`TBD - BLOCKS EXECUTION`, as [RB-blocker step S1](RB-blocker.md#step-s1-check-the-store) states).
  Escalate to `{escalation_store}` with the host and return to step 2. An owner's `entries.store.unknown` still
  rises past the timeout: that owner's writes still end with an unknown outcome, and the outage is not over for
  it. The store class reads a write so when its call times out or fails in transport with a request byte that
  may have been written, when the reply is a 5xx
  or one it cannot use, and when a 4xx reply carries any code but `ConditionalCheckFailedException`,
  `ValidationException` or `AccessDeniedException`, a throttling code among them (`Dynamo::write` and `classify`
  in `storage/store/dynamo.rs`, over the faults `Table` returns in `crates/kestrike-aws/src/dynamo.rs`). The
  client counts such a write as `unknown` (`submit` in `storage/store/client.rs`), and it may still commit.
  Escalate to `{escalation_store}` with the host and return to step 2. A wire caller holds no `Invalidated`
  for an INVALIDATE at `{store_wait}`: its coverage write is neither confirmed nor refuted, also where the gauge
  stands below its limit and the three counters stand still, since a reply the owner's ring or the client's inbox
  dropped moves none of them. Record the key, the interval, the request field of each call that returned `Ok`
  and the local error of each call that returned one, keep the
  invalidation unresolved, and escalate to `{escalation_store}`.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** the gauges before and after; for an INVALIDATE with no acknowledgment at `{store_wait}`, its key,
  its interval, the request field of each call that returned `Ok` and the local error of each that did not.

## A store call lost on the reconciler host's own path

A reconciler store call that ends at `stage: Resolve` or at `stage: Handshake(<cause>)` wrote no request byte: it
ended at the host's resolver, or in the TLS handshake with the peer at the address the resolver gave
([the reconciler guide](../../agents/reconciler.md#store-call-faults)). The unit's status then reads as it
does in an outage: the rows read `Unobserved` from `Store` and `complete.store` reads false, and a unit that
cannot open the table ends on exit 1 and starts again every 75 s. The service connects directly and verifies
the peer's certificate against the trust anchors its binary bundles, with the host's wall clock: the host's
trust store and its proxy variables change neither stage.

### Step H1: Read the host's resolver, clock and peer

- **Effect:** READ-ONLY
- **Precondition:** step 1 read `stage: Resolve` or `stage: Handshake(<cause>)` in a line of the unit.
- **Target proof:** the unit and `{reconciler_host}`; the line's `action`, `stage` and `kind`; the store
  endpoint's name `dynamodb.{region}.amazonaws.com`, which the service forms from its configured region.
- **Action:** on `{reconciler_host}`, by the line's stage:
  - `stage: Resolve`: read what the host's resolver answers for the endpoint's name and how long it takes,
    `time timeout 10 getent ahosts dynamodb.{region}.amazonaws.com`, and which resolver the host asks,
    `cat /etc/resolv.conf`. In the line, `kind: TimedOut` means that the call's deadline, 1 s for a store
    call, ran out in the lookup, `kind: NotFound` that the answer held no usable address, and
    `kind: WouldBlock` that the service started no lookup, since its lookup helpers were busy; any other kind
    is the lookup's own failure.
  - `stage: Handshake(Certificate(Expired))` or `stage: Handshake(Certificate(NotValidYet))`: read the host's
    clock, `date -u`, against a trusted source. A host whose clock is wrong reads a sound certificate so.
  - Every `Handshake` cause: read which certificate the peer at the endpoint's address presents,
    `timeout 10 openssl s_client -connect dynamodb.{region}.amazonaws.com:443 -servername dynamodb.{region}.amazonaws.com </dev/null | openssl x509 -noout -issuer -subject -dates`,
    with what the first command prints on standard error.
    `Certificate(UnknownIssuer)` and `Certificate(NotValidForName)` mean that the peer's certificate is not one
    the bundled anchors sign for that name. `HandshakeFailure` and `Alert(<code>)` are the peer's refusal of the
    handshake, by its fatal alert. `Io` means that the connection under the handshake failed or ran out of time, as the line's
    `kind` names. `Other` is any other TLS error, a reply that is no TLS record among them
    (`Handshake` in `crates/kestrike-aws/src/handshake.rs`).

  Each read is made after the lost call, with a lookup and a connection of its own: it shows what the host's
  resolver and the peer answer now, and not what the lost call met. Then escalate to `{escalation_network}` with the lines and the reads, or to `{escalation_owner}` where the
  host's clock reads wrong. Take no write: this runbook has no step that changes the host's resolver, its clock
  or the path to the endpoint.
- **Expected invariant:** the reads change nothing on the host, and the unit goes on as step 1 read it: a
  running unit keeps its ticks, and a unit that ends on exit 1 starts again by itself.
- **Timeout:** 10 s for each read that asks the network, by its `timeout 10`.
- **Deviation:** a read's command is absent on the host, fails or reaches its 10 s: record that result as the
  read's, and escalate with the lines and the reads that were made.
- **Retry or reconcile:** each read may repeat.
- **Rollback or roll-forward:** none.
- **Evidence:** the lines that name the stage, and each read's command, output and time.

## Store restore

A restored or recreated table gets a new `TableId`. A store client reads the `TableId` once, at its open, as its
namespace, and addresses the table by name from then on (`crates/kestrike-aws/src/dynamo.rs`, `Table::open`);
every shard record keeps the namespace it was created under. Two kinds of process follow:

- A process that opens `{store_table}` after the name was bound to the restored table reads the new `TableId`, and
  its client withdraws under `Namespace` at its first shard-record read.
- A process that opened `{store_table}` before that keeps the namespace it read (`Table`, same file), and the
  restored shard records name that same namespace, so its `Namespace` check passes. `Regression` withdraws it only
  at a record that reads below a mark it holds, differs from the mark at the mark's version, or is absent under a
  mark (`storage/store/watermark.rs`). It reads and writes every other record of the restored table, a takeover
  compare-and-swap and coverage pages included. A shard record that names no checkpoint where the client adopted one is no `Checkpoint` regression when it is the cold fallback's clear ([RB-blocker](RB-blocker.md#the-cold-fallback-behind-an-unloadable-warm-load)): no checkpoint, cut 0 and no suffix, where the adopted checkpoint's capturing session is one a tenure activates (a generation below `2^32 - 1` and a nonzero even epoch `2E`) and the record's `E` is above that `E`. The client keeps the adopted checkpoint as its floor, so an older checkpoint, or the adopted one under another slot or unit count, still withdraws it. This admission is in a build whose `Watermark::check_checkpoint` asks `cleared`; no record format and no watermark format carries it. A store client of an earlier artifact that adopted a checkpoint at the record's generation reads the cleared record as a `Checkpoint` regression and withdraws. [RB-rollback](RB-rollback.md) states the order of builds that follows.

A table that went back under an unchanged `TableId` withdraws a client the same way, under `Regression`, at the
first such record it reads. A process that holds no mark above a regressed record keeps reading and writing it,
and one started later opens the same `TableId`.

So the fleet is closed on a restored table only while no process that opened the name before the restore runs, and
this section keeps one rule: `{store_table}` stays bound to one table while any process that opened it runs. A
planned restore writes to a new table name and leaves `{store_table}` as it is; pointing the fleet at the new table
is the reopen step, which this runbook does not have. Where the name must be reused, step R2 comes before the
rebind. On a detected entry step R2 comes at once when the store is shown to have changed under the running
processes, by the observations its precondition lists. One client's `Regression` or `Checkpoint` shows only that
this client's watermark and one record disagree, which a watermark file from another source also produces (see
[a lost watermark file](#a-lost-watermark-file)); alone it licenses no stop, and step R3 then says that the fleet
is not shown closed.

The reconciler exits 3 on a withdrawn client, and its unit does not restart on exit 3
(`RestartPreventExitStatus=2 3 4`). No code reopens the fleet over a restored store: the reopen claim has
no case behind it (`verification/measurement/acceptance.json`, `reopen`).

### Step R1: Stop the reconciler before the restore

- **Effect:** REVERSIBLE
- **Precondition:** a restore is planned, or step 1 found a withdrawn client.
- **Target proof:** every unit `kestrike-reconciler` whose configuration names `{store_table}`: the reconciler
  of each zone that shares the table, on its own `{reconciler_host}`.
- **Action:** on each of them, first record the unit's state, `systemctl is-active kestrike-reconciler`, with
  its read time, and whether a boot starts it, `systemctl is-enabled kestrike-reconciler`. A unit that reads
  `disabled` while step R1's evidence, read as the Rollback reads it, shows a record of another run that still
  holds the unit was disabled by that run: record that run's reading as this run's own. Then, for a unit that read
  `enabled`, `sudo systemctl disable kestrike-reconciler`, and behind it
  `sudo systemctl stop kestrike-reconciler`. The stop alone holds a unit until the next boot of its host,
  which starts an enabled unit (`WantedBy=multi-user.target` in the unit file); the disable takes the unit out
  of the boot ahead of the stop, and a unit that this step leaves enabled, or whose `is-enabled` cannot be read,
  is not shown held across a boot (the Deviation). Keep `{state_dir}/watermark` as it
  is; do not run `init` on the directory. Read `Table.TableId`, `Table.CreationDateTime` and, where present,
  `Table.RestoreSummary` from the provider's reply:
  `AWS_IGNORE_CONFIGURED_ENDPOINT_URLS=true command aws dynamodb describe-table --profile {store_read_profile} --region {region} --table-name {store_table} --output json`.
  The command asks for JSON output: a reply is read only where it is one JSON object with a `Table` object, and an absent output or one of another form is unread and names no table.
  Before a planned restore this read names the table the processes opened. On a detected entry it comes after the
  event and names the table the name points at now. Behind the record and the stop of each recorded unit, also
  where a unit cannot be shown stopped (the Deviation), and immediately ahead of what follows this step (a
  planned restore to a new table name, step R2, step R3 or, where the planned restore does not take place, this
  step's Rollback), read each recorded unit's state once more, `systemctl is-active kestrike-reconciler`, with
  its read time. A unit that this step left stopped and that reads `active`, `activating`, `reloading` or
  `deactivating` at that read was started behind this step's record: stop it again,
  `sudo systemctl stop kestrike-reconciler`, which also waits out a stop that is under way, and record that read
  and that stop. A unit whose state cannot be read then, or that reads none of those four states and neither
  `inactive` nor `failed`, is not shown stopped (the Deviation). The Rollback goes by the state recorded ahead
  of the first stop and not by this later read. This later read is the Action's last read of the unit in this
  run of step R1, and it shows a start only where this step left the unit stopped and the unit reads `active`,
  `activating`, `reloading` or `deactivating` at it: a start that lands between the record and this read and
  leaves the unit in none of those states at the read, and a start that lands behind this read, also while this
  run still reads other units, are caught by no read of that Action and by no read of RB-control-plane step 3
  ahead of that start.
- **Expected invariant:** each unit reads inactive, and stays stopped until the reopen step, across a boot of
  its host where this step disabled it; each watermark file
  keeps every mark its service raised.
- **Timeout:** `TimeoutStopSec` of the unit (300 s).
- **Deviation:** a unit already exited 3: leave it stopped. A reconciler whose configuration names the table
  cannot be shown stopped: the fleet is not shown closed (step R3). A unit that stays enabled behind this
  step's stop, or whose `is-enabled` reading failed, starts at a boot of its host: where a boot of that host
  ahead of the reopen step cannot be ruled out, the fleet is not shown closed (step R3).
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** before a planned restore, while `describe-table` still shows the `TableId` this
  step recorded, `sudo systemctl start kestrike-reconciler` returns it, on each unit whose recorded state read
  `active`, `activating` or `reloading` before this step's stop: the stop ended a run, or a start the unit had
  pending (`Restart=always` leaves the unit `activating` between two runs). The rollback starts such a unit only
  where step R1's evidence, read as [step 1](#step-1-confirm-the-outage) reads it and immediately ahead of the
  start as in RB-control-plane step 3, shows that no record of another run of step R1 still holds it; that read
  does not see a record that is written between it and the start. A unit that the read shows still held by
  another run, or that the read does not show free of such a hold, gets no start from the rollback, and the
  rollback's record names it among the units it left as they were, with the record that holds it or the words
  that step R1's disposition of the unit is unknown; a unit of unknown disposition is escalated to
  `{escalation_store}` with each record of step R1 that was read. Where runs of step R1 overlap, a unit that ran
  before the first of them can stay stopped behind every rollback, since each rollback goes by its own run's
  record and starts a unit only where its read shows it free of every other run's hold: no step of the restore
  returns a unit so left, and RB-control-plane step 3 applies to it only where step R1's evidence shows it free
  of every hold. A unit that read `inactive`, `failed` or `deactivating` stays as it was: the state recorded
  ahead of this step's first stop shows no run for the rollback to return, and the rollback does not start the
  unit even where a stop of this step ended a run that started behind the record. On a detected entry there is
  none: the name points at the table after the event, and the unit stays stopped.
  Ahead of its starts the rollback enables again each unit whose record read `enabled`,
  `sudo systemctl enable kestrike-reconciler`, under the same read of step R1's evidence as a start: a unit
  that the read shows still held by another run, or does not show free of such a hold, stays disabled, and the
  rollback's record names it. A run carries a reading it took from another run as its own, so the last hold to
  clear enables a unit that the first run read `enabled`.
  The rollback's start runs the file that the unit's `ExecStart=` names as it stands on disk and waits for no
  reader check: the status reader entry of
  [RB-activation step 11](RB-activation.md#step-11-each-release-entry-lists-the-format-set-its-artifact-declares)
  gates an install and holds no start. Behind the start, take the entry's running-file record where no record
  covers the file.
  A run that this rollback starts prints `status_schema=<n>` ahead of the status line of the first tick whose
  sealed status it published, so the journal shows at that line that the run opened the table and published a
  sealed status.
- **Evidence:** each unit's state before the stop, `systemctl status kestrike-reconciler`, the journal's last status line, the start time of each
  run the journal shows admitted on `{store_table}`, and the three fields with their read time. Whether each
  unit read `enabled`, with the record of another run where this run took that run's reading, its running-file record where one was taken, and each disable. Each unit's
  state at the Action's later read with its read time and, for each unit found started at that read, the time
  of its second stop. Where this
  step's rollback ran: its time, and each unit it started or left as it was, with the time of the rollback's
  read of step R1's evidence for each intended start and, for a unit it did not start because of that read, the
  record that holds the unit or, where its disposition is unknown, the words that say so with each record of
  step R1 that was read and the escalation. That record ends the hold of this run of step R1, which
  [step 1](#step-1-confirm-the-outage) and RB-control-plane step 3 read for these units, and the hold of no
  other run of step R1: a unit that a record of another run of step R1 still holds stays held.

### Step R2: Stop every owner and standby process that opened the table name

- **Effect:** IRREVERSIBLE, HIGH-BLAST-RADIUS, TWO-PERSON-REQUIRED
- **Precondition:** step R1, `{approver}`, not the requester, agrees, and one of these observations holds:
  - a planned restore must reuse the name `{store_table}`: this step comes before the rebind;
  - a client whose configuration names `{store_table}` withdrew under `Namespace`;
  - the `CreationDateTime` of step R1 is later than the start of a process that opened the name: a reconciler run
    the journal shows admitted on `{store_table}`, or an owner or standby process (`TBD - BLOCKS EXECUTION`: no
    host report ships). The two times come from two clocks; a difference too small to order shows nothing;
  - two clients that keep separate watermark files each withdrew under `Regression` or `Checkpoint`, so the store
    reads below two independent floors. Reading a host's alarm: `TBD - BLOCKS EXECUTION` on this tree.

  A `RestoreSummary` goes into the escalation as evidence and meets no precondition: it stays on a table that a
  restore made, whenever that was. A restore to a new table name skips this step.
- **Target proof:** the list of owner and standby processes to stop, each with its host, incarnation and start
  time. Before a planned reuse, and where the table went back in place: every one that has the name open. Where a
  rebind is shown: those that started before `CreationDateTime`. DynamoDB binds a table name when it creates the
  table under it, so that time is the time of the rebind, and a process that started later opened the new table.
  `TBD - BLOCKS EXECUTION` (no owner process, host agent or host report ships on this tree; see
  [RB-activation](RB-activation.md)).
- **Action:** stop each listed process and hold it stopped until the reopen step: `TBD - BLOCKS EXECUTION`. The
  change that ships the owner process and its supervisor names the command, the order of standbys and owners, the
  hold that keeps the supervisor from running a stopped incarnation again, and the wait after the last stop that
  covers a write still in flight, whose outcome is unknown (`Outcome::Unknown`, `storage/store/contract.rs`). For
  a planned reuse, bind the name only after that wait.
- **Expected invariant:** from the last stop on, no listed process runs. After a rebind, a process started later
  opens the restored table's `TableId` and withdraws under `Namespace` at its first shard-record read. After a
  table went back in place a later process opens the same `TableId`, so there the hold is the only closure. This
  step starts no process: every start belongs to the reopen step.
- **Timeout:** fixed with the stop command: `TBD - BLOCKS EXECUTION`.
- **Deviation:** a listed process still runs, or the list cannot be shown complete: do not bind the name. Where the
  name is already rebound, escalate at once to `{escalation_store}` and `{escalation_owner}` with the processes
  that still run.
- **Retry or reconcile:** read the list again, then repeat the stop for a process that still runs.
- **Rollback or roll-forward:** none. The stopped owners serve nothing until the reopen step. A write that a
  listed process committed between the store's change and its stop stays on the table.
- **Evidence:** the approver, the observation that met the precondition, the list, each stop's time and, for a
  planned reuse, the time of the rebind.

### Step R3: State whether the fleet is closed, and escalate

- **Effect:** READ-ONLY
- **Precondition:** step R1.
- **Target proof:** one of three, named in the escalation; each closed statement also needs step R1's evidence
  that every reconciler whose configuration names the table is stopped:
  - closed, never rebound: step R1 ran before a planned restore to a new table name, and `describe-table` still
    shows the `TableId` it recorded;
  - closed, stopped: step R2's evidence that every listed process is stopped;
  - not shown closed: every other case, a step R2 that stopped at `TBD - BLOCKS EXECUTION` and one client's
    `Regression` or `Checkpoint` with none of step R2's observations included. A `TableId` that step R1 read after
    the event shows nothing about a rebind.
- **Action:** escalate to `{escalation_store}` and `{escalation_owner}` with that statement, the alarms, step R1's
  fields and the run start times. For "not shown closed", say that a process that opened the name reads and writes
  every record it holds no mark above, a takeover compare-and-swap included. Where the store changed before step
  R2's last stop, read each shard record's `ver` after that stop
  ([reading a store record](README.md#reading-a-store-record)) and send it with the escalation. Reopen the fleet on
  the restored table: `TBD - BLOCKS EXECUTION` (no reopen step is defined).
- **Expected invariant:** by the statement. Under either closed statement, no reconciler runs on the table and no
  process that opened `{store_table}` before the restore runs on the restored table, so no host takes a tenure on
  it. Under "not shown closed", nothing is claimed of the fleet: the escalation names each reconciler and each
  process that is not shown stopped.
- **Timeout:** none.
- **Deviation:** none; an unclear case is "not shown closed".
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** the escalation record, the table ids and the `ver` values read.

### A lost watermark file

A state directory that ran before and lost its `watermark` has lost the floor the client checks reads against. A
copy older than the last raise lowers the floor to the copy's marks, and the client then accepts a store that went
back to any version at or above them ([the reconciler guide](../../agents/reconciler.md#state-directory)).
A `watermark` that a mount covers is not shown lost by that alone: the service exits 4 with
`the file watermark stands on another mount than its directory`, or 3 with `Log` where the cover lands during a
run, and [RB-control-plane step 3](RB-control-plane.md#step-3-restart-a-stopped-service) holds both exits. A
bind of the `watermark` at its own name keeps the file's device and inode, so it passes a raise that writes in
place. A raise that writes the whole file is refused, since the rename of the new file over the bound name fails
with `EBUSY` and the store client withdraws under `Log` (exit 3), and the next open of the file is refused with
exit 4. The
cover alone licenses no step W1 and does not show that the entry beneath the mount holds every raise; step W1
keeps its own precondition and approvals.

### Step W1: Restore the watermark file

- **Effect:** IRREVERSIBLE once the service runs over the copy, TWO-PERSON-REQUIRED
- **Precondition:** the unit is stopped; `{state_dir}` ran before and holds no `watermark`, or holds one the service
  did not last write; `{approver}` agrees.
- **Target proof:** the copy's source and time against the journal's last stop line; the check that the copy holds
  every raise the service made: `TBD - BLOCKS EXECUTION`.
- **Action:** `TBD - BLOCKS EXECUTION` until that check exists. Never run `init` over a directory that ran before.
- **Expected invariant:** the restored file holds every mark the service raised.
- **Timeout:** none.
- **Deviation:** no copy is known to hold every raise: keep the service stopped and escalate to
  `{escalation_store}`.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none after the service has run over the restored file.
- **Evidence:** the copy's source, time and SHA-256, and both persons.

## A host owner's failed watermark log

`store-regression` with `entries.watermark` `log` (page, from the store guide): the owner's store client could not
make a mark it raised durable in its own watermark log, so it withdrew, and that client stays withdrawn (`record`
in `storage/store/client.rs`, WATERMARK). Every later request of that client returns `withdrawn` at the client. A
result whose mark the log did not record returns `log`, and the store may hold that write. The withdrawal ends
with the incarnation and not with a repair. A completion that shows the client withdrawn ends the tenure
(`client_withdrawn` in `host/duties.rs`): `Rerun::Withdrawn`, except that a view's completion returns the exit
its poll names where it names one (`viewed` in `host/duties.rs`). A rerun ends the process. An exit that parks it
(`Exit::parks` in `host/exit.rs`) holds it until its next role read, which fails on the withdrawn client and
ends the process `Rerun::Records` (`Rerun` in `host/exit.rs`). The next incarnation the supervisor starts opens a
client over the watermark the log then holds, and where the log reloads that client starts admitted
(`Client::open` in `storage/store/client.rs`). After a failed write the log holds each raised mark at its value
from before the raise or at the raised one (`raise` in `storage/store/watermark.rs`), so that watermark can lack
the raise the client did not record. The alarm shows a fault of the host's own log. It shows no change of the
store, so it is no ground for the steps of [a store restore](#store-restore).

### Step L1: Read the withdrawal

- **Effect:** READ-ONLY
- **Precondition:** a host report entry reads `entries.watermark` `log`.
- **Target proof:** the host, shard and volume of the entry the alarm names.
- **Action:** read `entries.watermark`, `entries.withdrawal` and `entries.serving` of the entry over several
  reports ([reading a host report](README.md#reading-a-host-report)), and the shard record
  ([reading a store record](README.md#reading-a-store-record)): a write the client answered `log` may have
  committed, so the record decides which tenure stands. `kestrike-record 'shard#<shard>'` prints that tenure in
  its `generation:`, `owner:` and `attempts:` lines; record the item's `ver` and its decode. Where the record
  cannot be read or decoded, record the lines its read printed, the `ver:` and `val:` lines among them where the
  decoder refuses the value, read which tenure serves from the fresh reports'
  entries of the shard (`entries.serving` and `entries.tenure`), and mark the record's tenure not read.
- **Expected invariant:** `entries.watermark` reads `log`, the first cause that withdrew the client, on the
  reports of the incarnation that raised the mark, and that client issues no store request. `log` sets no
  `entries.withdrawal`: the duties withdraw the tenure for a regression alone (`client_withdrawn` in
  `host/duties.rs`). The tenure ends on the completion that shows the withdrawal: `Rerun::Withdrawn`, or the
  exit a view's poll names (`viewed` in `host/duties.rs`), which can park the process until its next role read
  ends it `Rerun::Records`. Where a supervisor reruns it and the log reloads, the next incarnation opens an
  admitted client over the log: its entry can read `entries.watermark` `clear`, and its sequence reads the
  records again and can write them.
- **Timeout:** none.
- **Deviation:** `entries.watermark` reads `regression`, `checkpoint` or `namespace`: follow
  [a store restore](#store-restore). Several hosts read `log` in the same window: escalate to
  `{escalation_store}` with the hosts. The entry reads `clear` on a later report: a new incarnation runs over the
  log as it stands, and the alarm's end shows no repair of the log. Record that entry's `entries.tenure` and the
  shard record's `ver`, and escalate as step L2 states. A later report holds no entry for the volume: the agent
  seals an entry only from a status no older than `STALE_US`, 3 s (`Agent::seal` in `host/agent.rs`), so no
  process reports for the volume: the incarnation ended and nothing reran it, or its rerun has not reported.
  `store-regression` is quiet on a missing entry, and that end of the alarm shows no repair of the log either.
  Record the last report that held the entry and the shard record's `ver`, and escalate as step L2 states.
- **Retry or reconcile:** read the next report.
- **Rollback or roll-forward:** none.
- **Evidence:** the entry's fields, the shard record or its raw item, and its `ver`.

### Step L2: Repair the host's watermark log

- **Effect:** `TBD - BLOCKS EXECUTION`
- **Precondition:** step L1.
- **Target proof:** the host and its watermark log.
- **Action:** `TBD - BLOCKS EXECUTION`: no owner process or supervisor ships on this tree, and no command repairs
  a host's watermark log. Where a supervisor runs, it starts the next incarnation, whose client opens over the
  log as it stands where the log reloads, with no repair (`Rerun::Withdrawn` in `host/exit.rs`). Escalate to
  `{escalation_store}` with step L1's evidence.
  Never delete or reset the log: a log older than the client's last raise lowers the floor its reads are checked
  against ([a lost watermark file](#a-lost-watermark-file)).
- **Expected invariant:** the log holds every mark the client raised. Until the repair shows that, a rerun opens
  a client where the log reloads, over a log that can lack the raise the failed write did not record.
- **Timeout:** none.
- **Deviation:** none.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** the escalation record.
