# RB-route-store: investigation guide for the store route

| Row | Content |
| --- | --- |
| Owner | `{runbook_owner}` |
| Revision | 34 |
| Status | DRAFT |
| Outcome | The operator has recorded what the reads establish, opened the procedures called for by step G2, recorded an ended condition or the table's observation where applicable, and made the required escalations. Where step G1 left the label unread, the operator escalated instead of opening a procedure in step G2; where the store restore was opened first and step G1 holds the `log` procedure, the wait or the reason for withholding it is recorded. A log failure escalated alongside a restore, or a disagreeing document escalated without opening a log step, has its own source on the escalation. |
| Applies to / excludes | Every alarm row whose `route` is `store` and whose `runbook` is this guide. `hold-store` names `RB-hold-store` ([RB-blocker](RB-blocker.md#a-restart-held-on-a-store-error)); `store-unknown-rate`, `store-refused-rate`, `store-unavailable-rate`, `store-unknown-rate-reconciler` and `mutation-backlog-full` name [RB-store-degraded](RB-store-degraded.md). |
| Entry conditions | A store alarm fired. |
| Global abort | A step would write a store record or reset a watermark. |
| Required access | `{report_viewer}`; `{state_dir}`; `{store_read_role}`; on `{reconciler_host}`, for a row that reads `Codec(...)` over records the decoder reads, the reads of a running-file record of RB-activation step 11 (the unit's `systemctl show` replies and the SHA-256 of its running file, read as `{reconciler_user}` and run by no one; or the lines of `kestrike-reconciler running-file`, the same read, where the word is started from a reconciler executable that is not the file at the unit's path: the word starts no file that it names), and in `{evidence_store}` the records of that step's status reader entry. The decoder `kestrike-record`, for each store record that this guide decodes: built from `main`'s head and put on `PATH` as [reading a store record](README.md#reading-a-store-record) states, on a host that holds the native SPDK install the crate links. A host with no such install runs a copy of that build where it holds the shared libraries that section names; on a host that lacks one the read stops, as that section states. |
| Decision authority | `{oncall}` |
| Highest effect and overlays | READ-ONLY |
| Execution ownership | `{oncall}` |
| Verification | For either regression row named `store-regression` or `store-regression-reconciler`, use the reads and labels in step G1's evidence to confirm that the procedures open are the ones it released. For an unread label check the reads, their sources and the escalation in place of a procedure; for a waiting or withheld `log` procedure check the wait or escalation that step G1 records. Check the separate log escalation beside a restore and the times and source of an escalated document against G1's evidence, not against a presumed repair or start. For `withdrawn-regression` check that step G1's evidence names the report that raised the alarm and gives the three fields from its entry for the series, or records the entry as unread with the details step G1 requires. In either case check that later reads are not recorded as ends. For an ended condition check the end and the read that showed it. For other continuing alarms confirm the named section or procedure is open, or the table's observation and its escalation are recorded. |
| Escalation | `{escalation_store}`; `{escalation_owner}` for `coverage-page-near-cap` and `coverage-saturated`. |
| Entry points | `store-regression`, `store-instance-change`, `store-regression-reconciler`, `store-instance-change-reconciler`, `withdrawn-regression` (page); `coverage-page-near-cap`, `coverage-saturated`, `store-unread` (ticket). |
| Evidence | The alarm record and the fields read, in `{evidence_store}`. |

An alarm confers no authority. A page never licenses a takeover, a replacement, a retirement or a hold release.

## Decision table

| Alarm | Severity | Means | Read first | Procedure |
| --- | --- | --- | --- | --- |
| `store-regression` | page | A host owner's store client withdrew under `regression` (a record went below its mark), `checkpoint` (the adopted checkpoint went back, or a shard record named no checkpoint in another form than that checkpoint's clear or contradicted the checkpoint field of the record the client last observed) or `log` (the watermark failed to record). | first the firing, then `entries.watermark` and `entries.withdrawal`; with all three values of step G1, keep the firing's matched label even beside `clear` or a missing entry, and add another of the three labels and its procedure when a later report names it. Without all three values, take the label from the first report's `entries.watermark` for the series; if the entry is missing or the value is not one of the three, record the label as unread with the reads and their sources, escalate to `{escalation_store}` and open no procedure in step G2 | `regression`, `checkpoint`: [RB-store-degraded](RB-store-degraded.md#store-restore). `log` (the host's own watermark log failed): [RB-store-degraded](RB-store-degraded.md#a-host-owners-failed-watermark-log). |
| `store-instance-change` | page | A host owner's client read a record naming another store instance (`namespace`): a restored or recreated table. | `entries.watermark`. An owner whose first read of its records at a start meets another store instance ends that incarnation `Rerun::Records` with no cause beside the exit (the role read of `begin` in `host/incarnation.rs`), so its report holds no `entries.watermark` that reads `namespace` and this row does not fire for it; `store-instance-change-reconciler` fires where the reconciler's own client reads such a record | [RB-store-degraded](RB-store-degraded.md#store-restore) |
| `store-regression-reconciler` | page | The reconciler's own client withdrew under `regression`, `checkpoint` or `log`; the service exits 3 and stays stopped. | Read the firing first, then the stopped run's last `ClientWithdrawn` journal line, then `client` and `store_alarm` in `status.json`. Record a document that disagrees with the line as G1 states; it adds no label to the route. With all three values of step G1, keep the matched label even beside a later `Clear`; a later read that names another of the three labels, including the journal line, adds that label unless it comes from a document G1 sets aside. Without all three values use the journal line; if it is missing or names none of the three, record the label as unread with the reads and their sources and escalate to `{escalation_store}` instead of opening a procedure in step G2. A `Namespace` line is a changed-instance observation for the store restore, not this row's label. Open the procedures step G1 releases; for `log` beside `regression` or `checkpoint`, take the order and the release conditions of step G1 | `regression`, `checkpoint`: first the readings of [RB-control-plane](RB-control-plane.md#step-3-restart-a-stopped-service) (exit 3), which can show another table, another state path or a record of a later format than the stopped build reads, and then, or where one of them failed or was not made, the restore does not open for a kept label of the run that they are of. For every other kept `regression` or `checkpoint`, one of a run whose readings were made and show none of the three, one of another run, or one of a run that is not shown among them, [RB-store-degraded](RB-store-degraded.md#store-restore). `log`: [RB-control-plane](RB-control-plane.md#step-3-restart-a-stopped-service) (exit 3, or another exit as step G1 says): at exit 3 the stopped run's journal line gives the alarm, and without that line the alarm is unread; on either road the unit starts only over the watermark the service last wrote. |
| `store-instance-change-reconciler` | page | The reconciler's own client read a record naming another store instance (`namespace`); the service exits 3 and stays stopped, as it does under every alarm of its client (`Exit::Withdrawn` in `crates/kestrike-reconciler/src/run.rs`). | the journal's last `ClientWithdrawn` line of the stopped run (record a disagreeing document by G1's rule), then `client` and `store_alarm` | [RB-store-degraded](RB-store-degraded.md#store-restore) |
| `withdrawn-regression` | page | A host owner's tenure withdrew for a store regression. The store client's alarm was unread (`unavailable`) or read `clear`. The coverage fencing can give this cause on an awaited re-read of a coverage page: at the tenure's own fence, the store client can admit a page that passes the form check but breaks the successor rule over the page's known value (`Fencing::reread` in `storage/cache/coverage.rs`). | `entries.withdrawal`, then `entries.watermark`, with `entries.tenure`, from the series' entry in the report that raised the alarm, as step G1 states; a later tenure's entry can show the same label for its own withdrawal. Where the re-read ends the tenure with `Rerun::Withdrawn`, the entry is from the withdrawn tenure's last turn if it shows that withdrawal. A supervised rerun starts after the backoff, without that withdrawal. The host agent seals at most one report per report period, 10 s or more under the zone loop's timer defaults. It can take that withdrawal by two roads. By the first it reads the status that stands for the volume at the seal and was received at most 3 s earlier. The next start's first status takes that status's place when the agent accepts it, after the backoff (1 s or more with the standard backoff constants) and launch. By the second it reads that displaced status, which the agent kept whole because its count of refused capture starts, failed reads, failed writes or unanswered commands stood above what a report of its tenure had carried (`keep_last` in `host/agent.rs`): while the agent keeps it, a report can carry it in the place of the next start's own entry, if that report is sealed at most `RESTART_GRACE_US` (60 s) behind the receipt of that first status. So this page can come behind the next start's first status, and its lateness does not make it untrue. A withdrawn tenure with no such count has the first road alone, and its withdrawal is in a report only where a seal falls inside that road's span, so most withdrawals of that kind could miss this page: a reading of these constants, not a measured rate. A missing page does not show that no tenure withdrew for a store regression. No later read is an end | [RB-store-degraded](RB-store-degraded.md#store-restore) |
| `coverage-page-near-cap` | ticket | The shard's largest coverage page read at or above nine tenths of the page capacity on a report, once the tenure fenced every page. | `entries.coverage.largest`, then `entries.coverage.saturated`, both of the series' entry in the host report. A `largest` below nine tenths is an end only where the same report reads both gauges and `entries.coverage.saturated` reads 0 used: above 0 a page has saturated, so go to [a shard's coverage room](#a-shards-coverage-room) and escalate; a gauge that reads `unavailable` and a report with no entry of the series are no end | Observation ([a shard's coverage room](#a-shards-coverage-room)); escalate to `{escalation_owner}`. |
| `coverage-saturated` | ticket | One or more of the shard's coverage pages read saturated on a report, once the tenure fenced every page. Each key of a saturated page is refused every later fill, through every restart and every replaced volume. | `entries.coverage.saturated`, then `entries.coverage.largest`, both of the series' entry in the host report. No later read is an end | Observation ([a shard's coverage room](#a-shards-coverage-room)); escalate to `{escalation_owner}`. |
| `store-unread` | ticket | Shards left `Unobserved` by a store read that failed or a record that does not decode, a census slot with no shard record, or a shard whose active, spare or later-generation replacement volume has no record. A shard of single reach whose row reads `Replacing` counts here too while the record of a disk that the directory lists did not read. | the shard rows with `source` `Store`, and each row that reads `Replacing` with the blocker `StoreUnavailable`, which prints no `source` | [A record that does not decode](#a-record-that-does-not-decode); for failed reads [RB-store-degraded](RB-store-degraded.md). For a `Replacing` row, first [step L1 of RB-correlated-hold](RB-correlated-hold.md#step-l1-watch-the-replacement-on-a-listed-disk), which finds the listed disk's key. |

### Step G1: Read the alarm's series

- **Effect:** READ-ONLY
- **Precondition:** an entry point fired.
- **Target proof:** the series the alarm names.
- **Action:** read the field in the table's "Read first" column
  ([reading a host report](README.md#reading-a-host-report),
  [reading the reconciler status](README.md#reading-the-reconciler-status)). For a `withdrawn-regression` alarm,
  where the firing or another source identifies the report that raised the alarm, read `entries.withdrawal`,
  then `entries.watermark`, with `entries.tenure`, from the series' entry in that report, not from the firing.
  If the report cannot be identified or its entry cannot be read, record the entry as unread, with what is known
  of the report's writer host, writer boot and sequence, any reference supplied and its source, and what stopped
  the read. For this alarm the firing alone grounds the route, and the read is evidence for the escalation of
  the store restore's step R3. The step completes on the unread record, also where the blocked tool that shows
  a host report stopped the read: the shared rule of a blocked read
  ([the rules every runbook follows](README.md#rules-every-runbook-follows)) stops a step at a read the step
  needs, and this route needs the firing alone.
  Go on to step G2. For a `store-regression` or `store-regression-reconciler` alarm, first read what
  the alarm's firing names. The reference firing, a firing of the test-only reference evaluator (`Fired` in
  `failover/report/alarm_tests/mod.rs`), names three values beside the row, the series, the time and the
  severity: the field its row reads, `entries.watermark` for `store-regression` and `zones.store.alarm` for
  `store-regression-reconciler`; the value that matched there, `regression`, `checkpoint` or `log`; and the
  writer host, writer boot and sequence of the accepted record that raised it. What a deployed pager shows is
  unconfirmed. Where the alarm names all three values, record them and take the label from the value: it is the
  label the row fired on, also when a later read shows `clear`. A later read adds a label and replaces none, for both
  rows alike. A host client's label is read from `entries.watermark` of the series' entry. Where that entry's
  `entries.withdrawal` reads `regression`, record it with `entries.tenure`: it shows that the tenure withdrew for a
  store regression, and it adds no label. A `withdrawn-regression` firing follows its own row. The reconciler's label
  is read from the stopped run's `ClientWithdrawn` line or, in a document that this step admits, from `store_alarm`;
  `client` there gives the state and no label. Where an admitted later read names another of the three labels, record
  both, each with the read that
  gave it (the firing, a later report with its writer boot and sequence, a later `status.json` with its `tick`
  and `observed_at_us`, or the journal line with the time the journal prints for it), and open the procedure of
  each label; for `store-regression-reconciler` a `status.json` that the journal line outranks is recorded with
  its `tick` and `observed_at_us`, adds no label and opens no procedure. Where the labels recorded for a
  `store-regression-reconciler` alarm hold `regression` or `checkpoint`, with `log` beside them or without it, first
  make the exit-3 readings that the table names for those two, and record each exclusion with the escalation that it
  names. The words below on the `log` procedure and on its wait hold only where `log` was kept as well. They exclude the
  store restore only for a label of the run that they
  are of: a kept `regression` or `checkpoint` of another run, or of a run that is not shown, keeps its procedure.
  A label of the stopped run whose readings failed or were not made opens no restore either: record what was read and
  what was not, and escalate the label to `{escalation_store}`. Where at least one of those two labels was recorded
  and none of them is left that opens the restore, open neither it nor the `log`
  procedure and start no wait: record each exclusion, make the escalation that its reading names and, where a
  `log` label stands, escalate it by itself to `{escalation_store}`. Otherwise open the store restore,
  and open the `log` procedure only once the store restore's step R1 has recorded the stopped
  reconciler's unit in its Evidence, whatever that record reads, the hold or its end by step R1's rollback: the R1
  record decides this guide's wait. Step 3 reads the live hold file under the unit's lock; it starts and repairs
  nothing under a hold, an unread file or a lock it cannot take. A recorded return or `left` does not authorize a
  start. A unit
  that step R1 has not yet recorded is not shown to be free of the hold, and until step R1 records it the `log`
  procedure waits.
  The wait is counted from this guide's opening of the store restore and has three ends: step R1's record of the
  unit, whatever it reads; the end of the store restore with no record of step R1 for the unit; and `{store_wait}`
  reached with no record of step R1 for the unit, or a record of the unit that cannot be read.
  Where the store restore ends with no record of step R1 for the unit, the
  wait ends: record that step R1 recorded no disposition of the unit, escalate to `{escalation_store}` with the
  records of both labels, and open no step of the `log` procedure.
  Where `{store_wait}` passes from that opening with no record of step R1 for the unit, or the record of the unit
  cannot be read, the wait ends as well: record that step R1's disposition of the unit is unknown, and never that
  none was recorded, escalate to `{escalation_store}` with the records of each label, and open no step of the
  `log` procedure. Where step R1's record reads that the rollback returned the unit or left it as it was, open
  the `log` procedure only where no record of another run of step R1 still holds the unit; where that is not
  established, because such a record still holds the unit or because the records of step R1 do not show that none
  does, the unit stays stopped: escalate to `{escalation_store}` with the records of each label and each record
  of step R1 that was read, and open no step of the `log` procedure.
  If a later read accepted by this step gives `regression` or `checkpoint` beside a recorded `log`, keep each label
  with its source and follow the later label's G2 route, including the exit-3 readings first for the reconciler. When
  that route leads to the store restore, escalate the log failure separately to `{escalation_store}` with that record:
  the restore does not repair the watermark log. This escalation does not release a waiting or withheld procedure. The
  order is of step R1's record of the unit ahead of step 3's read of the hold: this guide starts and stops nothing. A
  released reconciler `log` label refers to step 3 for exit 3; its `Log` branch requires the stopped run's own
  withdrawal line. If step 3 reads a different exit, record the kept label and its source as unanswered by that read,
  escalate that record to `{escalation_store}`, and follow step 3 by the exit actually read. That step's
  [start rule](RB-control-plane.md#step-3-restart-a-stopped-service) holds each start behind this label to the `Log`
  branch's three conditions. If the exit is unread, take its unread branch. Its locked hold read and
  start checks apply to this caller too. For `store-regression-reconciler` the journal line
  outranks a `status.json` that disagrees with it, as the Deviation states, and does not outrank the firing: the
  line names the client's alarm and no writer boot and no sequence (`Exit` in
  `crates/kestrike-reconciler/src/run.rs`), so it is not shown to be of the run whose status raised the firing.
  The three values say which label matched and which record, and nothing else of the entry or the zone. Where the
  alarm does not name all three values, take the label from the field read first.
  Where that read gives none of the row's three labels, the alarm holds no label and nothing shows an end: so it
  is where the journal holds no `ClientWithdrawn` line of the stopped run, where the first report holds no entry
  of the series, and where the value read is none of the three, `Namespace` on the journal line among them.
  Record that the label is unread, with each read made and its source, escalate to `{escalation_store}`, and open
  no procedure in step G2.
- **Expected invariant:** the field reads the value the row's condition names; for a `withdrawn-regression`
  alarm whose entry the Action recorded as unread, that record stands in the field's place.
- **Timeout:** none for the reads; `{store_wait}`, the parameter by which steps 2 and 3 of RB-store-degraded wait
  on the store, for the wait of the `log` procedure for step R1's record of the unit, counted from this guide's
  opening of the store restore.
- **Deviation:** the field no longer reads it. For a `store-regression` or `store-regression-reconciler` alarm,
  decide first whether the label that the alarm's firing names is kept, and classify the later read only then.
  An alarm whose firing names all three values of the Action keeps that label and its procedure against every
  later read that this guide does not name as showing the repair, and the guide names none: no later read is an
  end for it. Record each such read beside the three values with what the Action names for its source: for a
  report its writer boot and sequence, for a `status.json` its `tick` and `observed_at_us`, for the journal line
  the time the journal prints for it.
  A label that a later read added, as the Action states, is kept in the same way, and beside each recorded
  label, with the read that gave it, stand the words that the later read shows no repair of what that label
  names, the log for `log` and the store for `regression` or `checkpoint`: so for the label the firing names,
  and so for a `regression` or `checkpoint` that a later report added to a firing that names `log`.
  An alarm whose firing does not name all three values holds the label that the Action took from the field.
  Where that label read `regression` or `checkpoint`, a later read that no longer reads it is no end: record it
  with its source and with the words that it shows no repair of the store, and open in step G2 the procedure the
  table names for that label, whose own steps decide, as for a firing that names all three values; opening the
  store restore authorizes no step of it. Where the Action recorded the label as unread, no read is an end and
  the Action's escalation stands. For a `log` taken from the field, apply the later-read rules below: a read that
  shows nothing of the log is not an end. For other alarms record the end, subject to the exceptions below. For
  `withdrawn-regression`, an exception to that rule, no later read is an end.
  Record each later read with its report's writer host, writer boot and sequence. The evaluator fires the row
  once for a run of consecutive accepted reports from one host in which the entry for the same shard and volume
  reads `entries.withdrawal` `regression` with `entries.watermark` `unavailable` or `clear`, even across
  tenures. Where a later report in that run shows the label at another `entries.tenure`, record that entry's
  `entries.tenure` and `entries.watermark` as well. If the report lacks that withdrawal, record what the entry
  reads or that the report holds no entry of the series, and that the read shows no repair of the store. In step
  G2 open the procedure the table names; opening the store restore authorizes no step of it.
  For `coverage-saturated` no later read is an end. For `coverage-page-near-cap`, a `largest` below nine tenths
  is that end only where the same host report reads both gauges and its `entries.coverage.saturated` reads 0
  used; a gauge that reads `unavailable` and a report with no entry of the series are no end. Where
  `entries.coverage.saturated` reads above 0, a page has saturated: go to
  [a shard's coverage room](#a-shards-coverage-room) and escalate to `{escalation_owner}`, as for
  `coverage-saturated`.
  One read is no end, whichever way the label was
  taken: `store-regression` on an entry that read `log` and reads `clear` on a later report, or that a later
  report no longer holds, or that a later report holds as a held restart's diagnostic entry (`entries.phase`
  held, `entries.ended` `held`), whose `entries.watermark` reads `unavailable`. The client that withdrew ended
  with its incarnation, as the section of
  RB-store-degraded's step L1 states: where the log reloads, the next incarnation's client starts admitted over
  the watermark log as it stands (`Client::open` in `storage/store/client.rs`), an ended process that
  nothing reran leaves the report with no entry, and a rerun that ended held leaves its diagnostic entry, which
  reads no watermark at any check. Each of these reads shows no repair of the log: open
  [RB-store-degraded](RB-store-degraded.md#step-l1-read-the-withdrawal) step L1, whose Deviation records it and
  escalates.
  For `store-regression`, whether `log` came from the matched firing, a later report or the first field read, a later
  `entries.watermark` of `namespace` shows a changed instance, not a repaired log: record the report's writer boot and
  sequence, open the store restore for that observation and keep the `log` label and its L1 escalation with its
  source. A later entry that reads `unavailable` is no end either: an
  entry reads `unavailable` where its producer has no watermark source, so the read shows nothing of the log.
  Record the entry as it read, `unavailable` and never `clear`, beside the firing, and open step L1 as for the
  two reads above; the escalation that step L1's Deviation gives an entry that reads `clear` on a later report
  applies to it. For
  a `store-regression` alarm whose firing names `regression` or `checkpoint` with all three values, no later
  read of the field that names none of the three labels shows a repair of the store: the next incarnation's
  client reads `clear` from its open and checks a record against its watermark only when it reads or writes that
  record, an entry reads `unavailable` where its producer has no watermark source and `namespace` where a client
  withdrew on a record of another store instance, and a report with no entry shows no client; open the procedure
  the table names for that label in step G2, whose own steps decide. For a `store-regression-reconciler` alarm
  whose firing names all three values, a journal line that names another of the three labels ends no label and
  adds its own: record both and open the procedure of each, as the Action states.
  For every `store-regression-reconciler` alarm, whether its firing names all three values or not, a journal
  line of the stopped run that reads `Namespace` names none of the three labels, is no end and is never the
  row's label: record it with the time the journal prints for it, beside the three values or, where the firing
  does not name them, beside what the Action recorded of the label, as an observation of a changed store
  instance for the store restore, whether or not a `store-instance-change-reconciler` alarm fired.
  What the journal line decides in the sentences that follow is
  a `status.json` that disagrees with it and the label of an alarm whose firing does not name all three values.
  For the two reconciler rows the journal line decides. The service replaces `status.sealed`, which
  the alarm reads, before `status.json` (`publish` in `crates/kestrike-reconciler/src/status.rs`), and a
  publish that fails between the two on the withdrawing tick still exits 3. A `Clear` document beside that line shows
  no end. Read `status.json` only on [proof that the run published](README.md#reading-the-reconciler-status);
  otherwise record that the file was not read. If read, record its `tick`, `observed_at_us`, `run.invocation` and
  `store_alarm`, with the stopped run's `ClientWithdrawn` line and its journal time if available. The line decides
  that run's alarm, not what the firing matched. `observed_at_us` is the wall clock at tick start; ordering the times
  does not identify the writer. A non-null `run.invocation` matching the stopped run's `InvocationID` identifies the
  invocation, not the withdrawing tick. A different ID names another invocation; `null` names no invocation. A file
  that disagrees with the line adds no label. If its `observed_at_us` is later than the line's time, escalate to
  `{escalation_store}` with both labels and times; do not call it stale on that ordering. Without the line, record the
  withdrawal as unconfirmed by the journal. Record a file label from an unshown run as such; do not route from it. For
  `store-regression-reconciler`, keep the firing's label if it names all three values. If it lacks them, take the
  label from the stopped run's line, not the document; in that case a missing line or a line outside the row's three
  labels takes the Action's unread-label escalation.
- **Retry or reconcile:** read the next report.
- **Rollback or roll-forward:** none.
- **Evidence:** the field; for a `withdrawn-regression` alarm, the three fields of the Action as read
  (`unavailable` where the watermark reads `unavailable`), with the writer host, writer boot and sequence of
  their report, or the words that the entry is unread with what the Action records beside them, and each later
  read as the Deviation states; for a `store-regression` or `store-regression-reconciler` alarm, the three
  values its firing names, or the words that it does not name all three values, with the label that the Action
  took from the field or, where the first read gave none of the row's three labels, the words that the label is
  unread, each read made with its source and the escalation; each later read that the Action or the Deviation
  has recorded beside them: the read with what the Action names for its source, and what the field reads there
  in the form of its source (`clear` in a report, `Clear` in a `status.json`, and `unavailable`, never `clear`,
  for an entry that reads `unavailable`), or the words that it holds no entry; beside each recorded label, the
  words that a later read shows no repair of what that label names, where the Deviation asks for them; for an
  alarm of this guide whose condition ended, that end with the read that showed it; where a `log` label stands and the
  store restore was followed, the log failure with the read that gave it and its own escalation to
  `{escalation_store}`; for each kept `regression` or `checkpoint` that the exit-3 readings excluded from the store
  restore, the label, the run that they were made of, the exclusion and the escalation that it names, and, where a `log`
  label stands and no label opened the restore, that label's own escalation to `{escalation_store}`; where two labels
  stand, for each the procedure opened or what withheld it, or "neither opened" with the exclusion where it withheld
  both, or, while
  the `log` procedure waits for
  step R1's record of the unit, the procedure
  that was opened with the time of its opening and the words that the `log` procedure waits for that record;
  where the store restore ended with no record of step R1 for the unit, the words that step R1 recorded no
  disposition of it and the escalation with the records of both labels; where `{store_wait}` passed with no
  record of step R1 for the unit, or the record of the unit could not be read, the words that step R1's
  disposition of the unit is unknown and the escalation with the records of each label; where the unit was not
  shown free of a record of another run of step R1, the words that the unit stays stopped, each record of step
  R1 that was read and the escalation with the records of each label.

### Step G2: Open the procedure

- **Effect:** READ-ONLY
- **Precondition:** step G1.
- **Target proof:** the table's row of the alarm.
- **Action:** open the procedure the row names. For a `store-regression` or `store-regression-reconciler` alarm,
  open the procedure of each label that step G1 released, and no other: a procedure that step G1 withheld with
  an escalation, or that it holds waiting for step R1's record of the unit, is not opened in this step.
- **Expected invariant:** every action is that procedure's.
- **Timeout:** none.
- **Deviation:** the row reads "Observation": record it and escalate.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** the procedure opened.

## A shard's coverage room

The two coverage rows read one shard's coverage pages as the reporting tenure last knows them, once that tenure
fenced every page: `entries.coverage.largest` reads the bytes of the largest page of the page capacity, and
`entries.coverage.saturated` the saturated pages of the page count. Before that both gauges read unavailable and
neither row fires. Both gauges are fields of the series' entry in the host report
([reading a host report](README.md#reading-a-host-report)). The store's records give the same numbers as of
their read ([reading a store record](README.md#reading-a-store-record)): the used value of
`entries.coverage.largest` is the greatest byte count among the `entries:` lines of the shard's page records
plus 19, the fixed bytes of a page, and its limit is the shard record's `page_cap:`; the used value of
`entries.coverage.saturated` is the count of page records that print `saturated: true`, and its limit is the
shard record's `pages:`.

- **The room.** A shard holds a fixed count of coverage pages, each of a fixed capacity in bytes. The shard's
  creation sets both numbers (`Reconciler::create_shard` in `failover/reconcile.rs`), every later write of the
  shard record through the store client keeps them, and the record prints them as `pages:` and `page_cap:`
  ([reading a store record](README.md#reading-a-store-record)). While the entry fits, an acknowledged INVALIDATE
  of a key that its page does not hold adds 48 bytes to that page, and so does an interval of a key it holds
  that leaves a version between itself and each of that key's intervals on the page, up to the host's bound of
  four intervals a key; every later tenure that fences the page keeps the
  key's coverage. The room is spent once for the shard's life: a restart, a takeover and a
  replacement volume each start from the pages as the store holds them.
- **A saturated page.** A coverage write that would take a page past its capacity, or that the store rejects
  for its size, is written saturated, with no entry. A saturated page excludes every version of every key on
  it (`Coverage::excludes` in `storage/cache/coverage.rs`): the owner admits no FILL of such a key, and a warm
  load restores no object of one. A PUT BEGIN of a key whose coverage page the owner knows saturated ends with
  status 27, `AttemptExhausted`, which a service does not retry, where no check ahead of the page's ended it:
  at a limit on live requests the same BEGIN ends with status 7, `RequestPressure`. A refused fill leaves the key's
  older version where the owner still serves one, and gets go on answering it until the tenure ends. The service ends
  it with an invalidation that covers it, which a saturated page still acknowledges. The page's store key names
  the shard and the page number, and no generation and no volume: `page#<shard>#<page>`. No write through the
  store client clears a page's saturation. So a restart, a standby's takeover and a replacement volume each
  fence the same page and read it saturated, and no step of this tree brings a saturated page back. A shard
  whose pages all read saturated admits no fill, and behind its next warm load it serves no hit.
- **The warning.** The row on the largest page fires on the first report in which that page reads at or above
  nine tenths of the page capacity. The threshold is assumed. It says that one page is within a tenth of its
  capacity. It is not guaranteed ahead of a saturated page: a page can pass from below nine tenths to
  saturated between two reports, and a write that the store rejects for its size saturates a page below its
  capacity. The gauge reads the largest over all pages. A saturated page holds no entry and so takes the
  fewest bytes a page can: the firing can end while the page stays saturated, and the saturated gauge counts
  that page.
- **The saturated row.** The row on the saturated pages fires on the first report in which a page reads
  saturated. It fires once while the gauge reads above 0 and not again as further pages saturate:
  `entries.coverage.saturated` reads how many of the shard's pages are saturated. A report whose gauge reads
  unavailable ends the firing while the page stays saturated, so a later tenure can raise the row again for the
  same pages. A repeat of either row for pages already escalated joins that escalation.
- **The act.** Escalate to `{escalation_owner}` at once, with the gauges of the first report and the service
  owner's act. One act delays a page's saturation: fewer INVALIDATEs from the service, since an INVALIDATE
  alone adds an entry. It is the service owner's act, and the escalation names it. Then add the time left and
  the page numbers to the escalation as you read them; a second report that does not come and a page left
  unread hold back nothing. For the time left, read both gauges on a second report, and record each value with
  its report. The limit of `entries.coverage.largest` less its used value on the later report is the room left
  on the largest page, of which an entry takes 48 bytes. The room divided by the rise of the used value from
  the earlier report to the later is the count of such spans left at that rate; the gauge reads whichever page
  is largest on each report, so the page may have risen by more, and where the used value did not rise the two
  reports give no time. For the page numbers: for each page number from 0 to one below the shard record's
  `pages:`, read `page#<shard>#<page>` with `kestrike-record`
  ([reading a store record](README.md#reading-a-store-record)). A saturated page prints `saturated: true`, and
  the largest page prints the most bytes in its `entries:` line. A key lies on the page whose number is the
  remainder of a fixed hash of the whole key by the page count (`page_of` in `storage/cache/coverage.rs`), so no
  part of a key read by eye names its page.
  Neither row licenses a write, and this guide writes nothing. No step of this tree clears or rewrites a
  saturated page, adds a page to a shard or raises a shard's page capacity. The one remedy the code holds is a
  shard under another name, whose creation sets its own page count and page capacity. Plan that successor shard
  ahead of the first saturation, since nothing gives a page's room back, and size it by the figure that
  [RB-activation step 8](RB-activation.md#step-8-a-retirement-proves-that-its-volume-is-its-shards) asks for a
  created shard. No production binary of
  this tree creates a shard, and the move of a shard's keys to another shard is `TBD - BLOCKS EXECUTION`.
- **A damaged page.** A stored page that reads saturated beside entries is a damaged page and no saturated one.
  It never passes as a valid page. The coverage fence tests a page it reads in one order, and the first test that
  fails names the refusal (`Fencing::checked` in `storage/cache/coverage.rs`): a fence above the tenure's session
  withdraws the tenure as a newer fence, whatever else the page holds; a page stored in page format 1 in a shard
  of more than one page is refused for its placement (`Placement`), ahead of its form; every other such page
  fails the form check (`Malformed`). That order holds among the checks of a page once the store client has
  recorded the marks its reads raised: a failed write of the client's watermark log answers ahead of them as a
  store error, and the host takes a store hold. A re-read of a page the tenure fenced first answers a fence below the
  tenure's as a store regression, and then tests the page in the same order. Each way the tenure withdraws from
  the shard's pages, and the refusal clears and rewrites no page. The saturated gauge counts no such page. The
  blocker runbook reads what follows: [a coverage fencing refusal](RB-blocker.md#a-coverage-fencing-refusal).

## A record that does not decode

`store-unread` reads only the count of shards with the blocker `StoreUnavailable`; neither the row nor the sealed
status names the record or tells a decode failure from a failed read. The row tickets on the sixth consecutive
status that counts such a shard. Its firing ends at a status that counts none, and it fires again only once 30
consecutive statuses have counted none (`again` of the row in `failover/report/alarms.json`): a count that
returns sooner resumes the ended firing and raises no second ticket, and another shard that becomes unread inside
those 30 statuses raises no ticket of its own, since the row reads the zone's count. `status.json` names the
record: each such shard row
reads `state` `Unobserved`, `source` `Store` and an `error` that names the store error, `Codec(...)` for bytes that
do not decode, `Unavailable` for a read that failed and `Absent` for a census slot with no shard record or for a
shard whose active, spare or later-generation replacement volume has no record. Read every such row at each visit
under a standing firing, not the first one alone: `shard-unserved` does not speak for a second unread shard
either, since a survey that does not read a shard's record leaves that shard's unserved clock as it stood and so
begins no alarm for it while it stays unread, unless its own shard record reads and names an owner whose host is gone
([RB-shard-unserved](RB-shard-unserved.md)).

One row differs. A shard of single reach whose row reads `Replacing` with that blocker was read itself, so the row
prints no `source` and no `error`. The record that did not read is `volume#<volume id>` of a disk in the list `disks`
of the directory file, which the order of keys below does not reach.
[Step L1 of RB-correlated-hold](RB-correlated-hold.md#step-l1-watch-the-replacement-on-a-listed-disk) finds the key.
With that key, a read that fails goes by [RB-store-degraded](RB-store-degraded.md), and a value that does not decode is
escalated to `{escalation_store}` with the lines that its read printed. The other shards of the zone stay planned.

- A shard whose own shard record, active or spare volume record, or replacement receipt, or the volume record of
  the replacement that a later-generation receipt records as created, does not decode stays unread (`Unobserved`,
  `StoreUnavailable`) while the rest of its zone is planned (`shard_records` in `failover/zone_loop/observe.rs`);
  while it stays unread, no lone volume loss in the zone is decided, and such a loss reads `LossUnconfirmed`.
- A looked-up volume record, or the reread receipt of a shard the directory omits, that does not decode leaves
  every shard read: no row reads `Unobserved` for it, `complete.store` can read true, and `store-unread` stays
  quiet. It leaves the membership of every listed volume unknown for every shard (`Lookup::unknown` in
  `failover/zone_loop/observe.rs`), so while it lasts no lone volume loss in the zone is decided either, and such
  a loss reads `LossUnconfirmed`. That volume counts nothing beside a loss. The unit's journal names the record:
  behind the status line of the tick that first met it, the run prints
  `tick <n>: looked-up record <key> does not decode (<word>); read it with kestrike-record '<key>'`, once for each
  record and each word. Where a tick reads more than three records that no line has named, its line names three
  in key order and counts the others, and each later tick names the next three, so one line names each record that
  stays undecoded
  ([the reconciler guide](../../agents/reconciler.md#undecoded-lookups)). No line says that the record decodes again: the decoder on
  the same key says it. A line that reads `(Version)` can stand for a record of a later format, as the comparison
  below reads one: hold the record's `format:` line to the `reads=` range of `family=VolumeRecord` for a `volume#`
  key and of `family=Receipt` for a `replacement#` key.
- A shard whose active volume, spare or later-generation replacement volume has no record stays unread the same
  way (`Unobserved`, `StoreUnavailable`, `Absent`): its shard record or receipt names a volume id whose
  `volume#<volume id>` key the store holds nothing under. The absence counts as answered, so the warm-up hold
  still ends beside it.
- A census record that does not decode fails every shard of the zone: the zone's plan stops.
- A shard record whose bytes do not decode at or below the version the reconciler's watermark holds for it, such
  as an older version a stale read returns, or a record of a later format behind a way back to a build that does not
  read it ([RB-control-plane step 3](RB-control-plane.md#step-3-restart-a-stopped-service)), reads `Regression(Value(...))` in place of `Codec(...)`: the reconciler's client
  withdraws and the service exits 3 after the tick, which the `store-regression-reconciler` row handles. Volume
  records, receipts and the census read `Codec(...)`: receipts and the census hold no mark, and the mark that the
  client keeps in memory for a volume record judges a decoded record alone. A volume record that decodes below
  that mark reads `Regression(Value(...))`, with the same withdrawal and exit, and the alarm names no volume.
- Warm-up: a shard's record, a lookup or a receipt that reads `Codec(...)` counts as answered, so it
  meets the store's part of the warm-up rule, and the settle time and the other sources still apply; an unanswered
  read, a withdrawn client and a census that does not decode count as no answer and hold it until a tick on which
  the store answers (ANSWERED-STORE in `failover/zone_loop/observe.rs`).

To find the record: take the shard number from the `status.json` row, then read the shard's keys in order,
`shard#<shard>`, `volume#<volume id>` of each volume the shard record names, `replacement#<shard>`, and
`volume#<volume id>` of the volume that a later-generation receipt records as created
([reading a store record](README.md#reading-a-store-record)); the census key is `standbys#<zone number>`. The
volume ids come from the decoded shard record and receipt: `kestrike-record 'shard#<shard>'` prints the active
volume in its `active:` line and the spare in its `spare:` line, and `kestrike-record 'replacement#<shard>'`
prints a created volume in its `phase:` line (the same README section). Record each read with the lines it
printed: its `ver:` line and the decode, or the `ver:` and `val:` lines with the decoder's exit status and message
where the decoder refuses the value. When the shard record itself does not decode, no other record of the store names the shard's volume ids. The loop leaves the record as
it is, and the record's repair command is `TBD - BLOCKS EXECUTION`. Escalate to `{escalation_store}`.

Where the decoder built from `main`'s head decodes every record of the list above that the store holds, a
`no item` reply for `replacement#<shard>` being a shard with no receipt, and the shard's row still reads
`Codec(Length)` or `Codec(Version)`, the row can stand for a record of a later format than the running
reconciler reads: the row gives such a record the word of a cut one. The comparison runs no file of the unit.
Take the reading of a running-file record of the unit, as
[RB-activation step 11](RB-activation.md#step-11-each-release-entry-lists-the-format-set-its-artifact-declares)
defines the record, by hand: the SHA-256 of `/proc/PID/exe`, with the replies' `MainPID` for `PID`, read as
`{reconciler_user}` between two equal replies of
`systemctl show -p ActiveState -p MainPID -p InvocationID kestrike-reconciler`, with the `InvocationID` of those
replies, and read the `--version` answer
in the record of that step's status reader entry that names the same SHA-256. That step defines the record by the `running` line of `kestrike-reconciler running-file`, and this is the same read made by hand: it runs no file of the unit and needs no reconciler executable. A read of that link that the system refuses prints the system's error and gives no digest. The word makes the same read for an operator who starts it from a reconciler executable that is not the file at the unit's path, a kept or a staged copy whose build holds the word, named by its absolute path: the word starts no file that it names, and a `running` line that reads `unread` states its cause. Without that invocation's
`status_schema=` line the reading serves this comparison alone and is filed as no running-file record. Compare the `reads=` range of its
`family=ShardRecord`, `family=VolumeRecord`, `family=Receipt` or `family=Census` line with each record's
`format:` line, and hold a volume record that the decoder refuses with `Field` and with no `cause:` line to the
range of `family=AttachmentEra`, the era of its attach events, which the decoder does not print. A format above
that range fits a whole record that takes no repair: the shard stays unread
until a reconciler executable whose range holds the format runs in the zone, and its install enters by that
step's status reader entry. Where the unit is not active, its `MainPID` reads 0, the two replies differ, or no
record names the digest or holds the family's line, the range is unread; where every format lies inside its
range, the cause is not shown, and the row is read again. Escalate each case to `{escalation_store}` with the
`format:` lines, the digest and the `InvocationID`, and the `--version` lines read or the words that none was.
