# RB-route-telemetry: investigation guide for the telemetry route

| Row | Content |
| --- | --- |
| Owner | `{runbook_owner}` |
| Revision | 13 |
| Status | DRAFT |
| Outcome | The operator knows which producer went silent or which report the reconciler refused, and has opened the procedure its row names, or has recorded an observation. |
| Applies to / excludes | Every alarm row whose `route` is `telemetry` and whose `runbook` is this guide. `status-absent` and `status-late` name [RB-control-plane](RB-control-plane.md) directly. |
| Entry conditions | A telemetry alarm fired. |
| Global abort | A step would act: every action is a step of the procedure the table names. |
| Required access | `{report_viewer}`; `{state_dir}`; `{store_read_role}` for the shard records that the `shard-silent` row reads when the document prints no `part` or `zones.omitted` is above 0 and that the `producer-missing` row names. The decoder `kestrike-record`, for each store record that this guide decodes: built from `main`'s head and put on `PATH` as [reading a store record](README.md#reading-a-store-record) states, on a host that holds the native SPDK install the crate links. How a built decoder reaches a host with no such install: `TBD - BLOCKS EXECUTION`. |
| Decision authority | `{oncall}` |
| Highest effect and overlays | READ-ONLY |
| Execution ownership | `{oncall}` |
| Verification | The procedure the table names is open, or the observation is recorded. |
| Escalation | `{escalation_owner}`; `{escalation_security}` for a refused tag. |
| Entry points | `report-forged` (page); `producer-missing`, `shard-silent`, `host-silent` (ticket). |
| Evidence | The alarm record and the fields read, in `{evidence_store}`. |

An alarm confers no authority. A page never licenses a takeover, a replacement, a retirement or a hold release.

## Decision table

| Alarm | Severity | Means | Read first | Procedure |
| --- | --- | --- | --- | --- |
| `report-forged` | page | The loop refused a host report whose tag failed under the key the directory holds for its host; a run of equal refused reports counts once, and an accepted report, a repeat of the host's last accepted report or a change of the host's key ends the run. | `zones.events.refused.tag`, which `status.json` prints as `part.events.refused.tag` ([reading the reconciler status](README.md#reading-the-reconciler-status)): record the count with the document's `tick`. The alarm record names the row, the series, the time and the severity and carries no count (`Fired` of the reference evaluator in `failover/report/alarm_tests/mod.rs`) | [RB-control-plane](RB-control-plane.md#a-report-the-reconciler-refused) |
| `producer-missing` | ticket | Volumes that the shard records of the host's last accepted sync name the host owner of, and that have no sealed entry that credits them (`Agent::seal` in `host/agent.rs`): an owner process that stopped publishing, a process whose fresh status reads phase `standby` or yields no entry, a held restart, whose diagnostic entry seals from its latch and credits no volume, an incarnation that ended ahead of serving, whose final entry names no tenure under a phase other than `standby`, `parked` and `held` and credits none (the host code builds that entry, and no deployment of this tree seals it), and a process whose entry the report's codec refuses, as an entry whose load cause and clock class do not pair is: the seal leaves such an entry out of the report and counts its owned role as missing. | `producer.missing`, which counts the host's volumes and names none, then the host part's `health` and the `entries.phase` and `entries.ended` the process last reported. For an entry that the codec refused, read the count and the absence of the volume's entry alone: the agent prints no line for it, and no counter or output field names it. Which shards the host owns, and each one's standby, are fields of the shard records, and a volume the gauge counts can have no entry of its shard: for each shard that `status.json` lists in its shard rows ([reading the reconciler status](README.md#reading-the-reconciler-status)), read the key `shard#<shard>`, and `kestrike-record 'shard#<shard>'` ([reading a store record](README.md#reading-a-store-record)) prints the owner in its `owner:` line and the standby in its `standby:` line, a host number or `none`. The records name the host's shards as they stand at the read: those whose `owner:` line is the host's number, a shard with no entry in the host's report among them. The gauge counts the volumes that the records of the host agent's last accepted sync name the host owner of (`Agent::seal` in `host/agent.rs`), and a report shows of that sync the count `producer.missing.limit` alone: a record written behind the sync can name another owner than the gauge counted, so the shards read are candidates for the counted volumes. Record their number beside `producer.missing.limit`: more candidates than the limit show a record that names the host owner of a shard the gauge did not count, and fewer, or as many, show nothing of the sync by themselves. A record that cannot be read or decoded, one whose read prints `no item` among them, leaves its shard unnamed | Observation. For a shard whose record names a standby on another host the host's health bit reads false (`Agent::healthy` in `host/agent.rs`): with no wait while the process's last status reads phase `held`, or shows the `held` exit of its last incarnation (`entries.ended`) in any phase but `serving`, parked and closing included; after `RESTART_GRACE_US` (60 s) once its last status is older than the grace, where that status reads a phase other than parked or closing or is the parked status of a restart refused for want of a holder ([RB-blocker](RB-blocker.md#a-restart-that-finds-nobody-holding)); and after the grace for a volume whose process never reported. The standby can then take over ([RB-blocker](RB-blocker.md#a-held-owner-on-a-live-host)). A fresh status in phase `standby`, or one that yields no entry, counts in the gauge and lowers the bit only under the held rule. A record that names no standby on another host adds nothing to the host's health bit: the host has one bit, which the agent lowers for any role whose record names a standby on another host, so another shard of the host can still lower it. Read the shard's row with the standby-capacity guide [RB-route-standby-capacity](RB-route-standby-capacity.md). Which of the two holds for a shard turns on its record's standby: a record whose `owner:` line is the alarm's host and whose `standby:` line names another host takes the first, and every other record the second. Each record is read as it stands at the read and is a candidate for what the agent's last accepted sync held, so each branch is a candidate's and no finding of the host's bit: record it so, and escalate every case to `{escalation_owner}` with the host, the gauge's `used` and `limit`, each candidate record with its `ver:` line and the host's last entries. Where a record cannot be read or decoded, this row decides neither for its shard: name the shard as unread in that escalation, and take no branch on a guess. A count that none of the kinds this row names explains, as the count of an entry that the codec refused, goes to `{escalation_owner}` with the count and the host's entries. |
| `shard-silent` | ticket | Shards unread, or with no fresh report of their owner, over the window that the "Read first" cell states. | `zones.classes.silent`, then the zone part's rows of class `silent` (`zones.rows`), which name each shard; `zones.omitted` counts the shards its 32 rows leave out. `status.json` prints the three fields as `part.classes.silent`, `part.rows` and `part.omitted` ([reading the reconciler status](README.md#reading-the-reconciler-status)) from `format` 5 on, and beside a document whose `format` reads below 4 the count is read nowhere else: the alarm record names the row, the series, the time and the severity and carries no count (`Fired` of the reference evaluator in `failover/report/alarm_tests/mod.rs`), so record the alarm record and that the rows were not read. One row of such a document that reads `Unobserved` shows that the count stood above 0 on that document's tick, and no more of the count. A document whose `format` reads 4 or above gives the silent shards of the tick it prints as its rows whose `class` reads `Silent`, and no more: that tick is the last one published to `status.json`, and `status.sealed` can hold a newer one. One document shows one tick, and the alarm counts a run of six statuses of the zone's writer that the evaluator accepted outside the warm-up hold with `zones.classes.silent` above 0, one behind another: a status under that hold, and a tick whose status did not reach the evaluator, neither count in the run nor end it. Record those rows beside that document's `format`, `zone`, `tick` and `observed_at_us`, all from one read of the document, as step 1 of [RB-blocker](RB-blocker.md#step-1-find-the-blocked-shard) records its list; the alarm record is recorded as before, with `part.omitted` of the same document where the document prints `part`. A document of that format with no such row shows no silent shard on the tick it prints: record that zero beside the document's `format`, `zone`, `tick` and `observed_at_us`. The zero is that tick's and no end of the firing. While the document prints no `part`, or when `zones.omitted` is above 0, the rows of `part.rows` do not name every silent shard: then class each shard row of `status.json` by the builder's rule (ONE-CLASSIFICATION in `report/status/build.rs`). In a document whose `format` reads 4 or above each shard row carries that class as `class`, so the rows whose `class` reads `Silent` name the silent shards of the document's tick; a document of a lower format prints no `class`, and the classing by hand that follows stays its read. A shard is silent when its row reads `Unobserved`; or when its state is one the owner's entry decides (`Protected`, `Enrolling`, `NoCandidate`, `Closed`, `StandbyUnknown`, `StandbySilent`, `OwnerUnknown`), the owner its shard record names ([reading a store record](README.md#reading-a-store-record)) does not read lost, and that owner's report is not fresh, or is fresh and holds neither a held restart's diagnostic entry for the shard's active volume at the record's generation and epoch `2E` or `2E - 2` (the builder reads that shard `Blocked`, `held_entry` in `failover/zone_loop/observe.rs`) nor an entry for the shard's active volume at the record's tenure. `kestrike-record 'shard#<shard>'` prints the record's owner in its `owner:` line, its active volume in its `active:` line and its tenure in its `generation:`, `owner:` and `attempts:` lines. Whether that owner reads lost is the loop's verdict, which `status.json` prints only as zone counts: so the rows of a document of a lower format name each `Unobserved` shard as silent, and each shard of those seven states whose owner's report is not fresh, or is fresh and holds neither entry, as silent or as one whose owner the loop reads lost, undecided between the two. A shard whose record cannot be read or decoded stays unnamed | Observation; an unread shard, by its row's `source`: `Store`, the store guide [RB-route-store](RB-route-store.md), row `store-unread`; `Directory` or `Succession`, the control-plane guide [RB-route-control-plane](RB-route-control-plane.md), row `sources-unread`, since the directory file was unreadable or refused and the store was not read. A count the rows do not name: record it with `zones.omitted`, and escalate to `{escalation_owner}` while it stays above 0. Beside a document that prints no `part`, record the alarm record in its place and escalate with it: beside a `status.json` document whose `format` reads below 4, the count is read in no document, though one row of the document that reads `Unobserved` shows that the count stood above 0 on that document's tick. A document whose `format` reads 4 or above shows by its rows of class `Silent` whether a shard is silent at the tick it prints, the last one published to `status.json`, and at no other: one document shows one tick, and the alarm counts a run of six statuses, as the "Read first" cell states. With no such row, record that zero with the document's `format`, `zone`, `tick` and `observed_at_us` beside the alarm record: it is the zero of that tick and no end of the firing, and the escalation stands. |
| `host-silent` | ticket | Hosts whose last report advance is older than the fresh window, or absent. | `zones.hosts.silent`, `used` of `limit`, which names no host and which `status.json` prints as `part.hosts.silent` ([reading the reconciler status](README.md#reading-the-reconciler-status)): record the gauge with the document's `tick`. The alarm record names the row, the series, the time and the severity and carries no count (`Fired` of the reference evaluator in `failover/report/alarm_tests/mod.rs`). Then, of the hosts the directory lists for the zone and does not retire (the command that lists them under the read role: `TBD - BLOCKS EXECUTION`; the directory file is unreadable to it), each host's last report advance: the counted hosts are those whose advance is older than the fresh window or that have no report advance. A host's first accepted report sets its baseline and stamps no advance (`ReportMemory::advance` in `failover/zone_loop/evidence.rs`), so a host with one accepted report counts | Observation; a takeover follows the standby's detector, not this count. |

### Step G1: Read the alarm's series

- **Effect:** READ-ONLY
- **Precondition:** an entry point fired.
- **Target proof:** the series the alarm names.
- **Action:** read the field in the table's "Read first" column
  ([reading the reconciler status](README.md#reading-the-reconciler-status),
  [reading a host report](README.md#reading-a-host-report)).
- **Expected invariant:** the field reads the value the row's condition names.
- **Timeout:** none.
- **Deviation:** the field no longer reads it: the condition ended; record it. For `shard-silent`, a `status.json`
  document whose `format` reads 4 or above with no row of class `Silent` is no such reading: it is the zero of
  that tick and no end of the firing. `report-forged` fires on a rise of its
  count, and the loop counts a run of equal refused reports once: a count that stands still shows no new refused
  report, not that the refusals ended; go to step G2. The refusals of a host ended where the unit's journal
  holds, behind that host's refusal line, the closing line
  `report of host <h>: this tick's read of it refused none`:
  [RB-control-plane step F1](RB-control-plane.md#step-f1-compare-the-keys) reads both lines and takes the
  host from them. The count reads at `part.events.refused.tag` of
  `status.json`, one tick a document, and an alarm record carries none (`Fired` of the reference evaluator in
  `failover/report/alarm_tests/mod.rs`): each record of the series shows a rise at its time, so compare the
  records' times with the count of two documents.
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

**One standing wrong key can fire `report-forged` more than once.** The row fires on a rise of
`zones.events.refused.tag`, and a firing ends on the first status that shows no rise. The loop counts each new
refused report of a host once. So where a host seals a report less often than the loop ticks, each new report
is a firing of its own: 30 in ten minutes at the default tick of 10 s with a report every 20 s, and 28 in
300 ticks for a host whose reports come 10 in a hundred slower than the ticks. The firings are one incident:
it stands from the journal's refusal line for that host to its closing line
([RB-control-plane step F1](RB-control-plane.md#step-f1-compare-the-keys)), and no firing between the two
opens a second one. The same holds for the ticket `report-schema` of [RB-route-deploy](RB-route-deploy.md).

On the reconciler service of this tree the report source answers `Unreachable` for every host, and the warm-up
hold stays on for a run whose every admitted directory listed a host in the zone; `shard-silent` and `host-silent`
guard on that hold and stay quiet while it holds
([RB-activation](RB-activation.md#step-4-the-service-has-a-report-source)). A run that admitted a directory with
no host in the zone read the reports whole on that tick: its warm-up can end, and the hold then no longer keeps
the two rows quiet. `shard-silent` then fires while `zones.classes.silent` is above 0 on six statuses in a row.
`host-silent` fires once an admitted directory lists a host in the zone that it does not retire, since such a
host has no report advance and counts silent. With no such host no host counts in the gauge's population, so
`zones.hosts.silent` reads null (`Builder::host` in `failover/report/status/build.rs`) and the row stays quiet:
its `missing` is `quiet`.
