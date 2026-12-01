# RB-route-store: investigation guide for the store route

| Row | Content |
| --- | --- |
| Owner | `{runbook_owner}` |
| Revision | 4 |
| Status | DRAFT |
| Outcome | The operator knows whether the store regressed, changed instance, or holds a record that does not decode, and has opened the procedure its row names, or has recorded an observation. |
| Applies to / excludes | Every alarm row whose `route` is `store` and whose `runbook` is this guide. `hold-store` names `RB-hold-store` ([RB-blocker](RB-blocker.md#a-restart-held-on-a-store-error)); `store-unknown-rate`, `store-unknown-rate-reconciler` and `mutation-backlog-full` name [RB-store-degraded](RB-store-degraded.md). |
| Entry conditions | A store alarm fired. |
| Global abort | A step would write a store record or reset a watermark. |
| Required access | `{report_viewer}`; `{state_dir}`; `{store_read_role}`. |
| Decision authority | `{oncall}` |
| Highest effect and overlays | READ-ONLY |
| Execution ownership | `{oncall}` |
| Verification | The procedure the table names is open, or the observation is recorded. |
| Escalation | `{escalation_store}` |
| Entry points | `store-regression`, `store-instance-change`, `store-regression-reconciler`, `store-instance-change-reconciler` (page); `coverage-saturated`, `store-unread` (ticket). |
| Evidence | The alarm record and the fields read, in `{evidence_store}`. |

An alarm confers no authority. A page never licenses a takeover, a replacement, a retirement or a hold release.

## Decision table

| Alarm | Severity | Means | Read first | Procedure |
| --- | --- | --- | --- | --- |
| `store-regression` | page | A host owner's store client withdrew under `regression` (a record went below its mark), `checkpoint` (the adopted checkpoint went back) or `log` (the watermark failed to record). | `entries.watermark`, `entries.withdrawal` | `regression`, `checkpoint`: [RB-store-degraded](RB-store-degraded.md#store-restore). `log` (the host's own watermark log failed): [RB-store-degraded](RB-store-degraded.md#a-host-owners-failed-watermark-log). |
| `store-instance-change` | page | A host owner's client read a record naming another store instance (`namespace`): a restored or recreated table. | `entries.watermark` | [RB-store-degraded](RB-store-degraded.md#store-restore) |
| `store-regression-reconciler` | page | The reconciler's own client withdrew under `regression`, `checkpoint` or `log`; the service exits 3 and stays stopped. | the journal's last `ClientWithdrawn` line of the stopped run (a `status.json` that disagrees is stale), then `client` and `store_alarm` | `regression`, `checkpoint`: [RB-store-degraded](RB-store-degraded.md#store-restore). `log`: [RB-control-plane](RB-control-plane.md#step-3-restart-a-stopped-service) (exit 3), which reads the alarm from the journal and starts the unit only over the watermark the service last wrote. |
| `store-instance-change-reconciler` | page | The reconciler's own client read a record naming another store instance (`namespace`); the service exits 3 and stays stopped, as it does under every alarm of its client (`Exit::Withdrawn` in `crates/kestrike-reconciler/src/run.rs`). | the journal's last `ClientWithdrawn` line of the stopped run (a `status.json` that disagrees is stale), then `client` and `store_alarm` | [RB-store-degraded](RB-store-degraded.md#store-restore) |
| `coverage-saturated` | ticket | Half the shard's coverage pages read saturated once the tenure fenced every page. | `entries.coverage.saturated` | Observation; escalate to `{escalation_owner}`. |
| `store-unread` | ticket | Shards left `Unobserved` by a store read that failed or a record that does not decode, or a census slot with no record. | the shard rows with `source` `Store` | [A record that does not decode](#a-record-that-does-not-decode); for failed reads [RB-store-degraded](RB-store-degraded.md). |

### Step G1: Read the alarm's series

- **Effect:** READ-ONLY
- **Precondition:** an entry point fired.
- **Target proof:** the series the alarm names.
- **Action:** read the field in the table's "Read first" column
  ([reading a host report](README.md#reading-a-host-report),
  [reading the reconciler status](README.md#reading-the-reconciler-status)).
- **Expected invariant:** the field reads the value the row's condition names.
- **Timeout:** none.
- **Deviation:** the field no longer reads it: the condition ended; record it. One read is no end:
  `store-regression` on an entry that read `log` and reads `clear` on a later report, or that a later report no
  longer holds. The client that withdrew ended with its incarnation, as the section of RB-store-degraded's step
  L1 states: where the log reloads, the next incarnation's client starts admitted over the watermark log as it
  stands (`Client::open` in `storage/store/client.rs`), and an ended process that nothing reran leaves the
  report with no entry. Either read shows no repair of the log: open
  [RB-store-degraded](RB-store-degraded.md#step-l1-read-the-withdrawal) step L1, whose Deviation records it and
  escalates. For the two reconciler rows the journal line decides. The service replaces `status.sealed`, which
  the alarm reads, before `status.json` (`publish` in `crates/kestrike-reconciler/src/status.rs`), and a
  publish that fails between the two on the withdrawing tick still exits 3. So a `status.json` that reads
  `Clear` beside that line is stale and shows no end of the condition.
- **Retry or reconcile:** read the next report.
- **Rollback or roll-forward:** none.
- **Evidence:** the field.

### Step G2: Open the procedure

- **Effect:** READ-ONLY
- **Precondition:** step G1.
- **Target proof:** the table's row of the alarm.
- **Action:** open the procedure the row names.
- **Expected invariant:** every action is that procedure's.
- **Timeout:** none.
- **Deviation:** the row reads "Observation": record it and escalate.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** the procedure opened.

## A record that does not decode

`store-unread` reads only the count of shards with the blocker `StoreUnavailable`; neither the row nor the sealed
status names the record or tells a decode failure from a failed read. `status.json` does: each such shard row
reads `state` `Unobserved`, `source` `Store` and an `error` that names the store error, `Codec(...)` for bytes that
do not decode, `Unavailable` for a read that failed and `Absent` for a census slot with no shard record or for a
shard whose active, spare or later-generation replacement volume has no record.

- A shard whose own shard record, active or spare volume record, or replacement receipt does not decode stays
  unread (`Unobserved`, `StoreUnavailable`) while the rest of its zone is planned; while it stays unread, no lone
  volume loss in the zone is decided, and such a loss reads `LossUnconfirmed`. A looked-up volume record, or the
  reread receipt of a shard the directory omits, that does not decode leaves every shard read; that volume counts
  nothing beside a loss.
- A shard whose active volume, spare or later-generation replacement volume has no record stays unread the same
  way (`Unobserved`, `StoreUnavailable`, `Absent`): its shard record or receipt names a volume id whose
  `volume#<volume id>` key the store holds nothing under. The absence counts as answered, so the warm-up hold
  still ends beside it.
- A census record that does not decode fails every shard of the zone: the zone's plan stops.
- A shard record whose bytes do not decode at or below the version the reconciler's watermark holds for it, such
  as an older version a stale read returns, reads `Regression(Value(...))` in place of `Codec(...)`: the reconciler's client
  withdraws and the service exits 3 after the tick, which the `store-regression-reconciler` row handles. Volume
  records, receipts and the census hold no mark and read `Codec(...)`.
- Warm-up: on this branch a shard's record, a lookup or a receipt that reads `Codec(...)` counts as answered, so it
  meets the store's part of the warm-up rule, and the settle time and the other sources still apply; an unanswered
  read, a withdrawn client and a census that does not decode count as no answer and hold it until a tick on which
  the store answers (ANSWERED-STORE in `failover/zone_loop/observe.rs`, from blotter pull request 2062).

To find the record: take the shard number from the `status.json` row, then read the shard's three keys in order,
`shard#<shard>`, `volume#<volume id>` of each volume the shard record names, and `replacement#<shard>`
([reading a store record](README.md#reading-a-store-record)); the census key is `standbys#<zone number>`. When the
shard record itself does not decode, no other record of the store names the shard's volume ids. The loop leaves the
record as it is, and the record's repair command is `TBD - BLOCKS EXECUTION`. Escalate to `{escalation_store}`.
