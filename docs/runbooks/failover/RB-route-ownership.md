# RB-route-ownership: investigation guide for the ownership route

| Row | Content |
| --- | --- |
| Owner | `{runbook_owner}` |
| Revision | 44 |
| Status | DRAFT |
| Outcome | The operator knows what the ownership alarm means and has opened the procedure its row of the decision table names, or has recorded an observation with no action. |
| Applies to / excludes | Every alarm row whose `route` is `ownership` and whose `runbook` is this guide. The rows `retirement-requested`, `retirement-by-format`, `retirement-parked-fresh`, `fence-foreign`, `fence-overdue`, `shard-unserved`, `unknown-recovery-write`, `registrant-ended` and `quorum-unreachable` name their procedures directly ([RB-retirement](RB-retirement.md), the first five, the fence rows through its section [a fence stopped with no flip committed](RB-retirement.md#a-fence-stopped-with-no-flip-committed); [RB-shard-unserved](RB-shard-unserved.md), [RB-unknown-write](RB-unknown-write.md), [RB-attach-slots](RB-attach-slots.md), [RB-blocker](RB-blocker.md#a-lost-owner-whose-standby-cannot-gather-a-quorum)). |
| Entry conditions | An ownership alarm fired; or the standby-capacity guide's row for a fresh need sent a shard to step U2. |
| Global abort | A step would act: every action is a step of the procedure the table names. |
| Required access | `{report_viewer}`; `{state_dir}`; `{store_read_role}`. The decoder `kestrike-record`, for each store record that this guide decodes: built from `main`'s head and put on `PATH` as [reading a store record](README.md#reading-a-store-record) states, on a host that holds the native SPDK install the crate links. A host with no such install runs a copy of that build where it holds the shared libraries that section names; on a host that lacks one the read stops, as that section states. |
| Decision authority | `{oncall}` |
| Highest effect and overlays | READ-ONLY |
| Execution ownership | `{oncall}` |
| Verification | The procedure the table names is open, or the observation is recorded. |
| Escalation | `{escalation_owner}` |
| Entry points | `enumeration-foreign`, `registrant-foreign`, `stale-serving` (page); `budget-attempts`, `budget-generation`, `budget-lsn`, `withdrawn-unverified`, `owner-lost-unfenced`, `foreign-volume` (ticket). |
| Evidence | The alarm record and the fields read, in `{evidence_store}`. |

An alarm confers no authority. A page names a condition for a person to read; it never licenses a takeover, a
replacement, a retirement or a hold release (REPORTS-CONFER-NO-AUTHORITY in `failover/report.rs`).

## Decision table

| Alarm | Severity | Means | Read first | Procedure |
| --- | --- | --- | --- | --- |
| `enumeration-foreign` | page | The owner's attachment listing holds a record outside the admitted set or an instance the client could not read (`foreign`), or the own instance or an admitted peer's listed more than once (`duplicate`); both retire the volume (`attachments::Mismatch`) while the tenure's flip is open. The entry carries the listing's check whatever the poll decided (`owner_listing` in `failover/poll.rs`), and the row reads no `entries.flip`: a poll whose reads depose the holder before it judges the listing, a successor observation and a planned exit each leave the label beside `entries.flip` false (`owner_poll` in `storage/volume/authority.rs`, `flip_open` in `failover/serving.rs`). | `entries.enumeration`, then `entries.flip` and `entries.withdrawal` | `entries.flip` true: [RB-retirement](RB-retirement.md). `entries.flip` false: this tenure requests no retirement, and `entries.withdrawal` routes it as it routes the `registrant-foreign` row, since a hold whose flip closed behind it keeps its label (`Machine::flip_open` in `failover/serving.rs`): `recorded-holder`, [RB-blocker](RB-blocker.md#a-recorded-holder-hold); `unheld`, [RB-blocker](RB-blocker.md#a-restart-that-finds-nobody-holding); `unverified`, [RB-blocker](RB-blocker.md#a-tenure-withdrawn-on-an-unverified-registrant). Any other withdrawal: [RB-blocker](RB-blocker.md#a-tenure-withdrawn-with-no-flip-request-and-no-hold) reads how it ends by `entries.withdrawal` and `entries.hold`, whatever label paged: `planned` keeps the volume for the shard's next tenure, whose owner polls the same volume's listing, and `retirement-requested` pages if that poll retires. |
| `registrant-foreign` | page | A Report showed a holder other than the own pair, or a registrant outside the recorded and admitted pairs past its deferral, and the owner withdrew. The row also fires beside the holds that withdraw with no flip (`recorded-holder`, `unheld` and `unverified`) and beside any other withdrawal, since the entry keeps the last evaluated Report's label across a withdrawal it does not explain (CLOSED-LABELS in `failover/report.rs`). | `entries.registrants`, `entries.withdrawal`, `entries.flip`, `entries.hold` | `entries.flip` true: [RB-retirement](RB-retirement.md). False with `recorded-holder` or `unheld`: the owner's poll judges the holder after the withdrawal while it still reads the withdrawing Report, and `retirement-requested` pages if it retires; the held owner: [RB-blocker](RB-blocker.md#a-recorded-holder-hold) for `recorded-holder`, [RB-blocker](RB-blocker.md#a-restart-that-finds-nobody-holding) for `unheld`. `entries.hold` `pending` or `superseded` beside either label, where a deposing command status followed the hold and the withdrawal keeps its label: with `pending` the Report that judges the holder after the status is owed (STATUS-REJUDGE), `entries.flip` turns true when it shows a foreign holder while the flip is open ([RB-retirement](RB-retirement.md)), and otherwise the tenure stays withdrawn and polling while its authority is open and the held owner's section named here still applies; with `superseded` a successor observation followed the status, no rejudge runs, and the process ends `deposed` when the observation named a later tenure and as a rerun at the owner's next poll otherwise. False with `unverified`: [RB-blocker](RB-blocker.md#a-tenure-withdrawn-on-an-unverified-registrant). This row does not fire beside `holder-volume`: that withdrawal is a record-basis tenure's, whose holder names another volume than its bump committed (`Cause::HolderVolume` in `failover/serving.rs`), and a record-basis tenure evaluates no reservation Report, so its entry carries no `entries.registrants` label, and [RB-blocker step 2](RB-blocker.md#step-2-read-the-owners-recovery-fields) reaches it from the owner's entry, or from a report with no entry for the shard, where the `holder-volume` item of [RB-blocker](RB-blocker.md#a-tenure-withdrawn-with-no-flip-request-and-no-hold) skips step W1 and escalates. False with any other withdrawal, a deposing status (`conflict`, `preempt-aborted`, with `entries.hold` `pending` or `superseded`) among them: [RB-blocker](RB-blocker.md#a-tenure-withdrawn-with-no-flip-request-and-no-hold). |
| `stale-serving` | page | A fresh report of some host reads serving for a shard at a tenure below the shard record's for longer than the fresh window (STALE-SERVING in `report/status/build.rs`), or did when the host's reports stopped: a counted pair stays counted while its host is silent and not lost. | `zones.stale_serving` and `zones.stale_oldest_us`, which `status.json` prints as `part.stale_serving` and `part.stale_oldest_us` ([reading the reconciler status](README.md#reading-the-reconciler-status)): record both with the document's `tick`. The alarm record names the row, the series, the time and the severity and carries no count (`Fired` of the reference evaluator in `failover/report/alarm_tests/mod.rs`). The status names no host or shard: then each fresh host report's entries that read `entries.serving` `serving`, and those of the last report of a host whose reports have stopped, their `entries.tenure` against the shard record (step V1 of the procedure) | [RB-blocker](RB-blocker.md#a-host-that-serves-below-the-records-tenure) |
| `budget-attempts` | ticket | The highest attempt counter `E` of the zone's shard records is at 90 % of `ATTEMPTS_MAX`. | `zones.budgets.attempts`, which names no shard and which `status.json` prints as `part.budgets.attempts`, `used` of `limit` ([reading the reconciler status](README.md#reading-the-reconciler-status)): record the gauge with the document's `tick`. The alarm record names the row, the series, the time and the severity and carries no value (`Fired` of the reference evaluator in `failover/report/alarm_tests/mod.rs`). The shard whose `E` is the highest is named only by the shard records: for each shard that `status.json` lists in its shard rows ([reading the reconciler status](README.md#reading-the-reconciler-status)), read the key `shard#<shard>` and decode it with `kestrike-record 'shard#<shard>'` ([reading a store record](README.md#reading-a-store-record)), whose `attempts:` line is the record's `E`. The listed shards are the zone's: the table's other keys, other zones' shards and retained shards the directory omits, are none of the gauge's. The gauge takes the highest over the shards whose records its tick read in full (`Builder::shard` in `failover/report/status/build.rs`): a row that reads `Unobserved` was not read in full on the document's tick, and the alarm's tick can have read it, and a row that reads `Initial` can stand for a shard with no stored record, whose read prints `no item`. The document can be of another tick than the alarm's, and a record can change between the two, so the shard the records name is a candidate for the gauge's. A record that cannot be read or decoded, one whose read prints `no item` among them, leaves the shard unnamed | Observation; escalate to `{escalation_owner}` with the alarm record, which waits neither for the gauge's value nor for the shard's name. At the bound a restart asks for a retirement: [RB-retirement](RB-retirement.md). |
| `budget-generation` | ticket | The highest generation is at 90 % of the last one a replacement can activate. | `zones.budgets.generation`, which names no shard and which `status.json` prints as `part.budgets.generation`, `used` of `limit` ([reading the reconciler status](README.md#reading-the-reconciler-status)): record the gauge with the document's `tick`. The alarm record names the row, the series, the time and the severity and carries no value (`Fired` of the reference evaluator in `failover/report/alarm_tests/mod.rs`). The shard whose generation is the highest is named only by the shard records: for each shard that `status.json` lists in its shard rows ([reading the reconciler status](README.md#reading-the-reconciler-status)), read the key `shard#<shard>` and decode it with `kestrike-record 'shard#<shard>'` ([reading a store record](README.md#reading-a-store-record)), whose `generation:` line is the record's generation. The listed shards are the zone's: the table's other keys, other zones' shards and retained shards the directory omits, are none of the gauge's. The gauge takes the highest over the shards whose records its tick read in full (`Builder::shard` in `failover/report/status/build.rs`): a row that reads `Unobserved` was not read in full on the document's tick, and the alarm's tick can have read it, and a row that reads `Initial` can stand for a shard with no stored record, whose read prints `no item`. The document can be of another tick than the alarm's, and a record can change between the two, so the shard the records name is a candidate for the gauge's. A record that cannot be read or decoded, one whose read prints `no item` among them, leaves the shard unnamed | Observation; escalate to `{escalation_owner}` with the alarm record, which waits neither for the gauge's value nor for the shard's name. At the bound read `replacement-exhausted` in the recovery guide `RB-route-recovery`. |
| `budget-lsn` | ticket | The zone's highest next LSN, the end of a shard record's last suffix or its cut where it holds none, is at 90 % of `LSN_LIMIT + 1`. | `zones.budgets.lsn`, which names no shard and which `status.json` prints as `part.budgets.lsn`, `used` of `limit` ([reading the reconciler status](README.md#reading-the-reconciler-status)): record the gauge with the document's `tick`. The alarm record names the row, the series, the time and the severity and carries no value (`Fired` of the reference evaluator in `failover/report/alarm_tests/mod.rs`). The shard whose next LSN is the highest is named only by the shard records: for each shard that `status.json` lists in its shard rows ([reading the reconciler status](README.md#reading-the-reconciler-status)), read the key `shard#<shard>` and decode it with `kestrike-record 'shard#<shard>'` ([reading a store record](README.md#reading-a-store-record)), which prints a record's cut in its `cut:` line and each suffix in a `suffix:` line, in the record's order. A record's next LSN is the `end` of its last `suffix:` line, or its `cut:` line where the record has no suffix. The listed shards are the zone's: the table's other keys, other zones' shards and retained shards the directory omits, are none of the gauge's. The gauge takes the highest over the shards whose records its tick read in full (`Builder::shard` in `failover/report/status/build.rs`): a row that reads `Unobserved` was not read in full on the document's tick, and the alarm's tick can have read it, and a row that reads `Initial` can stand for a shard with no stored record, whose read prints `no item`. The document can be of another tick than the alarm's, and a record can change between the two, so the shard the records name is a candidate for the gauge's. A record that cannot be read or decoded, one whose read prints `no item` among them, leaves the shard unnamed. At ratio 1 each listed shard whose record's next LSN reads `LSN_LIMIT + 1` stands at the end of its sequence: the owner entry of a tenure that serves behind its stopped suffix open reads `entries.spent` true in its host's report, and the entry of a restart held on a refused warm load reads it false. `used` passes `2^32 - 1`, the limit of a status sealed by a build whose journal ends at `2^32 - 2`, once a listed shard's cut or last suffix end does: that shard's stored record then reads format 5, 6 or 7 (the `format:` line of its `kestrike-record` output), its owner serves and appends as before under a build that writes that format and parks under one that does not ([RB-rollback](RB-rollback.md)), and the gauge reads the record's next LSN of the limit `2^48 - 1`. While a listed shard stands at its limit, the gauge stays at ratio 1 and shows no other shard's approach, so read the next LSN of every listed shard from its record and repeat that read while the row stands | Observation; escalate to `{escalation_owner}` with the alarm record, which waits neither for the gauge's value nor for the shard's name. The last tenth is 28,147,497,671,066 LSNs, which lasts 14,865 years at 60 sealed blocks a second and 891 years at 1,000; both times hold for a steady rate on one shard whose tenures keep its journal: there a tenure change shortens them only by the part of its predecessor's reservation that the predecessor left unsealed, and a flip, a supersession or a drop starts the shard's next LSN again at 0. At the end a tenure's suffix open stops, hits are served and every mutation is refused, and a restart meets the same record. A restart whose warm load refuses clears nothing of that record ([RB-blocker](RB-blocker.md#the-cold-fallback-behind-an-unloadable-warm-load)). The spent sequence lasts until the shard's replacement under a new generation, which nothing in this tree starts because a record is spent; a retirement request, the attempt bound or a lost volume follows its own route. |
| `withdrawn-unverified` | ticket | A lapsed registrant deferral withdrew the tenure with no flip request, for 30 reports; the owner's poll judges the registrant against a later volume-record read (LAPSE-UNVERIFIED). | `entries.withdrawal` `unverified`, `entries.flip`, `entries.registrants` | [RB-blocker](RB-blocker.md#a-tenure-withdrawn-on-an-unverified-registrant), which watches the owner's poll; if the poll flips, `retirement-requested` fires: [RB-retirement](RB-retirement.md). |
| `owner-lost-unfenced` | ticket | On six statuses in a row the zone counts a shard whose record names an owner that the loop reads lost, ahead of the generation's fence of coverage page 0 (UNFENCED-LOST in `report/status/build.rs`). Such a shard has no owner: at `E = 0` the loop plans no need for it, and behind the bump the attach of a standby or of a fresh host waits on the owner's fence of that page. The zone reconciler service of this tree runs the survey alone and counts the stretch ahead of the bump only. The alarm starts no flip, no takeover and no retirement. | `zones.owners_lost_unfenced` and `zones.owners_lost_unfenced_replaced`, which name no shard and which `status.json` prints as `part.owners_lost_unfenced` and `part.owners_lost_unfenced_replaced` ([reading the reconciler status](README.md#reading-the-reconciler-status)): record both with the document's `tick`. The alarm record names the row, the series, the time and the severity and carries no count (`Fired` of the reference evaluator in `failover/report/alarm_tests/mod.rs`). Then the reads of [a lost owner at a generation with no fence](#a-lost-owner-at-a-generation-with-no-fence) | Observation; escalate to `{escalation_owner}` as [step U1](#step-u1-record-the-reading-and-escalate) states, ahead of the record reads of step U2. No procedure of this tree ends the state, and a second flip of such a generation is not enabled. |
| `foreign-volume` | ticket | A shard record names a volume active whose record names another shard (HOLD-UNDER-NAMED-SHARD in `failover/flip.rs`). Every sequence refuses such a volume at its next read of the two records: a serving owner withdraws, and no enrollment, takeover or flip passes over the volume. The survey names the blocker `ForeignVolume` on the shard's row where its plan gave the row no blocker or a blocker of the enrollment (`ShardPlan::name_foreign` in `failover/zone_loop/plan.rs`). A row that carries another blocker keeps it, a retirement request, a held or exhausted replacement, an impaired volume and an unconfirmed loss among them, and this count leaves that shard out: the runbook of each of those reads the volume's record at its entry and sends such a shard here. | `zones.blockers.foreign-volume`, which `status.json` prints as `part.blockers.foreign-volume`; the label holds a hyphen, so `jq` reads it in the bracket form that [reading the reconciler status](README.md#reading-the-reconciler-status) states. The count names no shard: the shard's row of `status.json` reads the `blocker` `ForeignVolume`, and names neither the volume nor the other shard. Decode the shard's record, the record of its active volume and the record of the shard that the volume's record names ([reading a store record](README.md#reading-a-store-record)), and record the three with the document's `tick`. | [RB-shard-unserved step 3](RB-shard-unserved.md#step-3-read-a-volume-record-that-names-another-shard), which reads the three records against each other and escalates. No command of this tree repairs either record: the repair is `TBD - BLOCKS EXECUTION`, so this row is a ticket and pages nobody. `shard-unserved` pages where the shard stays unserved past its bound, `retirement-requested` pages where the shard's owner withdrew with a flip request, and `volume-lost` pages where the volume reads lost. Record the three records and escalate to `{escalation_owner}` with this reading. Neither exit of the retirement runbook passes while the name stands, since the restart and the flip both refuse the volume. A replacement is refused the same way: where the volume also reads lost the loop issues no receipt and creates no volume while the name stands, and a receipt that stood before stays as it is. In no case clear the name on the volume's record: no step of the tree changes the shard a volume's record names, and the name is what keeps the other shard's steps and this shard's apart. |

### Step G1: Read the alarm's series

- **Effect:** READ-ONLY
- **Precondition:** an entry point fired.
- **Target proof:** the series the alarm names: a host report entry (writer host, shard, volume) or a status part
  (writer, zone).
- **Action:** read the field in the table's "Read first" column
  ([reading a host report](README.md#reading-a-host-report),
  [reading the reconciler status](README.md#reading-the-reconciler-status)).
- **Expected invariant:** the field reads the value the row's condition names.
- **Timeout:** none.
- **Deviation:** the field no longer reads it: the condition ended; record it. For `owner-lost-unfenced` a count
  that reads 0 ends nothing by itself: step U2 decides each candidate by its records.
- **Retry or reconcile:** read the next report.
- **Rollback or roll-forward:** none.
- **Evidence:** the field and the record's sequence.

### Step G2: Open the procedure

- **Effect:** READ-ONLY
- **Precondition:** step G1.
- **Target proof:** the table's row of the alarm.
- **Action:** open the procedure the row names, at the section its link names.
- **Expected invariant:** every action is that procedure's.
- **Timeout:** none.
- **Deviation:** the row reads "Observation": record the reading and escalate as it says.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** the procedure opened.

## A lost owner at a generation with no fence

`owner-lost-unfenced` (ticket) reads `zones.owners_lost_unfenced`: the shards whose record names an owner that the
loop reads lost, ahead of the generation's fence of coverage page 0. A flip names one host the first owner of a
shard's new volume, at `E = 0` with no standby, and a new shard's record names its first owner the same way. That
host's first acquisition bumps the record to `E = 1` and then fences every coverage page. Until its fence of page 0
stands no other host takes the shard: at `E = 0` the loop plans no need for it, and behind the bump the attach of
a standby or of a fresh host waits on that fence. A first owner that is lost inside that stretch leaves the shard
with no owner.

The count takes a shard that the tick read in class `Fresh` or `Blocked`, under an owner the loop reads lost, in
two stretches (UNFENCED-LOST in `report/status/build.rs`):

- **Ahead of the bump:** the shard record reads `attempts: 0`, which no session has activated. The shard's row in
  `status.json` reads state `Initial` with no blocker, or `VolumeImpaired` where its volume reads impaired, or
  `LossUnconfirmed` in either of that state's two cases: its volume reads lost with the loss unconfirmed, or its
  record states single reach and its owner's host report is stale or absent outside warm-up
  (`ShardState::LossUnconfirmed`). No row of this stretch reads `RetirementRequested`: the survey joins an owner's
  entry to a shard only
  at an activated tenure, which a record at `attempts: 0` has none of (`shard_records` of the loop's
  observation), so it gives that state behind the bump alone.
- **Behind the bump:** the shard record reads `attempts:` above 0, at the generation, owner and attempt counter
  under which the attach record step of the loop's last actuation read coverage page 0 and found a zero fence or
  the fence of a session of an earlier generation. The reading dates from that actuation and says nothing of any
  other page. The shard counts in `zones.needs.fresh` as well where its record names no standby, or one that
  reads lost, holds no live attach of the active volume or holds one with no enrolled pair, but for the shard that
  gauge leaves out while a replacement attempt for it is pending (`attempt_serves` of the loop's plan, as the
  row `need-fresh` of the standby-capacity guide states it).

The second stretch counts only in a loop whose caller runs the gated actuation, on the first status behind an
actuation whose attach record step read the page. The zone reconciler service of this tree runs the survey alone
and reads no coverage page, so its count holds the first stretch only. Behind the bump such a shard of shared
reach stands in `zones.needs.fresh` where its record gives a fresh need, as the stretch above states, and the row
`need-fresh` of the standby-capacity guide sends a shard that it records fresh or undecided to step U2, which
reads its page 0 by hand. Behind the bump a count of 0 shows no fence: a failed read of the page, a step that did
not run, and a page that holds any other stamp, a later generation's fence among them, each count nothing. The
status marks two of those zeros as incomplete. Where the tick reads a lost owner behind its bump with no reading
of its page, and the actuation behind the status held no whole volume listing or took a store error at the
readiness read of its attach record step (the volume record, the shard record or page 0), the status reads `zones.flags.volumes` or `zones.flags.store` false, whatever the tick's own
listing and store reads gave (`PageReads` and `Builder::finish` in `failover/report/status/build.rs`, filled by
`ZoneLoop::actuate` and its attach record step). A loop that runs the survey alone, as the zone
reconciler service does, carries no such reading, and its two flags read as its survey gave them.

The count leaves out an owner that reads unknown or in conflict, a shard with no record, and a new shard whose
host has not started while that host does not read lost. It leaves out a shard whose row reads class `Cold`: its
active volume reads lost, and a replacement that runs, is held or has no generation left answers it under the
rows `volume-lost`, `replacement-held` and `replacement-exhausted`.

`zones.owners_lost_unfenced_replaced` counts the shards of the first count that stand behind a completed
replacement: the active volume's record names the shard, and the shard's replacement receipt reads created for
the record's generation and names the active volume. The two records show that the generation came from a
completed replacement. They do not show whether an earlier generation served. Every other counted shard is a new
shard, or one whose generation came with no such receipt.

The row fires on six statuses in a row that count a shard, one minute at the default tick, and its firing ends
behind 36 statuses in a row that count none. Both are assumed numbers of the alarm catalog. The loop reads a host
lost on a directory retirement, or on report silence beside instance evidence, and the weakest such evidence, an
instance that two complete listings in a row leave out, ends with the next listing that shows the instance. The
36 cover the time a lost verdict takes to stand again behind a listing gap: the stopped dwell of 300 s at the
default tick, and the silent window of six report periods. A status that counts no shard while its store,
instance or volume flag reads false is held and counts as no clear status. The volume flag and the store flag
answer for the actuation behind a status as well, as the stretch behind the bump states, so a listing that fails
on every second tick ends no run and a page read that fails tick after tick ends no firing. A run short of six
statuses starts again behind one clear status. The row counts the zone and fires once for a run: a second owner
lost while a firing stands, at `E = 0` or behind an unread listing, raises no second ticket, so read the count on
each document. On the service of this tree, which reads no host report, the loop reads a host
lost only where the directory retires it ([RB-activation](RB-activation.md) states what that service reads of
its hosts).

A shard in this state is also a shard that nobody serves, so two rows can stand for it, and each tells one
thing. This row names the cause, a lost owner ahead of its generation's fence, and fires first, on the sixth
status. The page `shard-unserved` fires for any shard that nobody has served for longer than the unserved bound,
1,083 s at the default configuration, whatever holds it, and names no cause
([RB-shard-unserved](RB-shard-unserved.md)). Where both stand, take step U1 of this guide: step 2 of
RB-shard-unserved sends such a shard here. The page needs a source of host reports, and the service of this tree
installs none, so there the page cannot fire and this row counts the stretch ahead of the bump alone.

Three neighbouring states leave a shard with no serving owner while its first owner lives and its first
acquisition refuses on every attempt. The loop reads that owner live, so this row counts none of them. The
catalog holds a row for each, and a missing ticket rules none of them out: no build of this tree seals the entry
that `fresh-refused` and `retirement-parked-fresh` read, as [RB-activation](RB-activation.md) states.

- The attachment listing omits the host's own attachment. The acquisition refuses with no retirement request and
  reruns at `E = 0`: `fresh-refused`
  ([RB-blocker](RB-blocker.md#a-fresh-acquisition-that-refused-with-no-retirement-request)).
- The listing shows a second attachment. The acquisition asks for a flip and parks at `E = 0`:
  `retirement-parked-fresh`. A park captured with no ticket goes to
  [RB-retirement step 1](RB-retirement.md#step-1-confirm-the-request), which reads and escalates.
- The device fails the Register behind the bump. The acquisition asks for a flip and parks at `E = 1`:
  `retirement-parked-fresh` as well, by the same step 1. Where an enrollment of the shard has stood past the stuck
  bound and the warm-up hold reads off, the zone status counts it under `enrolling-past-stuck-bound`
  ([RB-route-standby-capacity](RB-route-standby-capacity.md)).

### Step U1: Record the reading and escalate

- **Effect:** READ-ONLY
- **Precondition:** `owner-lost-unfenced` fired, or `part.owners_lost_unfenced` reads above 0.
- **Target proof:** the status part of the zone that the alarm's series names, or the part whose count reads
  above 0.
- **Action:** read `format`, `tick`, `directory_version`, `complete`, `verdicts`, `part.owners_lost_unfenced`,
  `part.owners_lost_unfenced_replaced` and `part.needs.fresh` of one document and keep the document
  ([reading the reconciler status](README.md#reading-the-reconciler-status)). A document whose `part` lacks the
  two members was written by a build that seals an earlier status schema: the members are unread, not zero.
  Escalate to `{escalation_owner}` with the document, and with the alarm record where the row fired, ahead of
  every store read. No act of a person ends the state on this tree. No procedure creates a volume to replace a
  retained one on host evidence ([the rules every runbook follows](README.md#rules-every-runbook-follows)). A
  second flip of a generation that no session has fenced is not enabled: the loop plans none, and no runbook
  step makes one. The state ends in two ways, and neither is a step of a person: the lost owner's host returns
  and its process runs the first acquisition, or behind the bump the restart sequence, to the fence of page 0;
  or, for a shard of shared reach, the active volume itself reads lost, and the loop replaces it under a new
  generation with a new first owner. A shard of single reach gets no replacement, so its owner's return alone
  ends the state.
- **Expected invariant:** ownership stays as the records name it. The status names no shard and gives the
  verdicts as counts of the zone, not by host.
- **Timeout:** none.
- **Deviation:** the count reads 0 on a later document: that ends nothing by itself, since a held status, a
  listing gap and, behind the bump, a page that no step read each read 0. Step U2 decides each candidate by its records.
  During a long outage of the report source, or behind two gaps of the instance listing, the firing can end
  while the loss stands, and a second ticket then names the same loss. A status that leaves the zone out counts
  as a clear status. Behind the bump a row of state `RetirementRequested`, `VolumeImpaired` or `LossUnconfirmed`,
  the operator hold and the zone host hold each
  withhold the attach record step, so page 0 is not read and the statuses built meanwhile count as clear ones
  where their store, instance and volume flags read true. A
  shard that reads class `Blocked` by its owner's entry alone, as beside a held or parked owner, keeps its
  enrollment, and its step still reads the page (`Zone::assess` of the loop's plan, `entry_class`
  in `failover/report/status/build.rs`).
- **Retry or reconcile:** read the next document.
- **Rollback or roll-forward:** none.
- **Evidence:** the document, the escalation, and the alarm record where the row fired.

### Step U2: Name the candidates

- **Effect:** READ-ONLY
- **Precondition:** step U1; or the `need-fresh` row of the standby-capacity guide sent a shared shard whose
  record reads `attempts:` above 0, whatever `part.owners_lost_unfenced` reads.
- **Target proof:** the document step U1 kept, or the one the `need-fresh` row recorded.
- **Action:** take the candidate rows from the document's top-level `shards`, since `part.rows` names at most 32
  shards. Under a loop that runs the survey alone the candidates are the rows of state `Initial`,
  `VolumeImpaired` or `LossUnconfirmed`; under a loop that actuates they are the rows of
  class `Fresh` or `Blocked`. A shard that `need-fresh` sent is a candidate whatever its row reads. Decode each
  candidate's shard record with `kestrike-record 'shard#<shard>'`
  ([reading a store record](README.md#reading-a-store-record)) and record its `ver:`, `reach:`, `generation:`,
  `owner:`, `attempts:` and `active:` lines. Each read comes after the document's tick and shows the record as
  it stands now.
  - A record that reads `attempts: 0` is a candidate of the first stretch.
  - For a record that reads `attempts:` above 0, decode coverage page 0 with
    `kestrike-record 'page#<shard>#<page>'`, where the page is 0, and split its `fence:` line by exact integer
    division: the quotient by 4,294,967,296 is the fence's generation and the remainder its epoch. A session's
    fence holds a generation from 1 to 4,294,967,294 and an even epoch from 2 to 4,294,967,292. A fence of 0, or
    a session's fence of a generation below the record's `generation:`, makes the record a candidate of the
    second stretch. A session's fence of the record's generation whose epoch is at most twice the record's
    `attempts:` rules it out. Any other value is unjudged: decode the shard record once more and judge again on
    that read, and where the value stands, record the shard as unjudged with both lines.
  - For each candidate, decode the active volume's record with `kestrike-record 'volume#<active>'` and the
    receipt with `kestrike-record 'replacement#<shard>'`. The generation came from a completed replacement where
    the volume's `shard:` line names the shard and the receipt reads `generation:` at the record's generation and
    `phase: created` with the active volume. `no item:` under the receipt's key is a shard with no receipt.
  - A record whose `reach:` line reads `instance` or `attached` is a shard of single reach: no standby attaches
    to it, and no replacement answers the loss of its volume. Record it so.
  - The reads name candidates and cannot show which of them the loop reads lost. The read of a host's directory
    state under this guide's access is `TBD - BLOCKS EXECUTION`: the directory file is unreadable to the read
    role. Record each candidate's owner as undecided.
  - Where step U1 did not run, escalate to `{escalation_owner}` with the document and the reads where they make
    a shard a candidate, or leave one unjudged or unconfirmed past the timeout.
- **Expected invariant:** the reads change nothing. A candidate total that equals the count confirms no shard.
- **Timeout:** three documents, or three tick periods (`tick_us`, default 10 s) behind the last document read
  where no new document arrives. A document is new where its `tick` or its `observed_at_us` differs from the
  last one read: a restarted service counts its ticks from 1, so the new `tick` can be the lower one.
- **Deviation:** a record that names another generation or owner than this step's earlier read of it did, or a
  page 0 that holds a session's fence of the record's generation at an epoch of at most twice its `attempts:`,
  ends the state for that shard, and shows no service: record it, and judge a new generation by its own reads.
  A record that moved from `attempts: 0` to `attempts:` above 0 at the same generation and owner ends nothing:
  read its page 0. A row that left class `Fresh` ends nothing by itself. Fewer candidates than the count, more
  candidates than the count, and a record or a page that cannot be read or decoded each leave the shard
  unconfirmed: take nothing from an unread record, as [reading a store record](README.md#reading-a-store-record)
  states. A shard that `need-fresh` sent stands outside that comparison under a loop that runs the survey alone,
  whose count does not cover it. Past the timeout, add what the reads gave to the escalation, step U1's or this
  step's own, with the shard unconfirmed.
- **Retry or reconcile:** read the next document, at most three.
- **Rollback or roll-forward:** none.
- **Evidence:** each candidate's row and shard record lines with its `ver:` line; each page 0 `fence:` line with
  its quotient and remainder; each volume record's `shard:` line and each receipt's `generation:` and `phase:`
  lines; each shard left unread, unjudged or unconfirmed. Add them to the escalation where one stands, step U1's
  or this step's own.

### Step U3: Read the cause of a candidate's receipts

- **Effect:** READ-ONLY
- **Precondition:** step U2 named a candidate whose generation came from a completed replacement.
- **Target proof:** the receipt step U2 decoded for the candidate, read again now with
  `kestrike-record 'replacement#<shard>'`.
- **Action:** record the receipt's `generation:`, `phase:`, `held:`, `released:` and `cause:` lines and judge
  them against the shard record's `generation:`.
  - `cause: loss` at the record's generation: the generation replaced a lost volume, and its lost owner has no
    replacement. Step U1's two ends stand.
  - `cause: owner-lost-unfenced owner <host> attempts <E> run <n>` at the generation after the record's: a loop
    started a replacement of the record's generation because it read `<host>` lost while page 0 held no fence
    of that generation. Such a loop creates a volume, attaches it to another host, names it spare, writes the
    next generation at epoch 0 as page 0's fence, detaches the displaced volume and flips. From that page write
    on, every session of the displaced generation is refused at page 0, and the shard has no owner until the
    flip stands. Two things have to hold for a loop to start the receipt: its zone configuration carries the
    operator's release, which the configuration file has no key for; and its build writes receipt format 4,
    where this tree's builds write format 1. The page write needs a third: the table policy grants the
    reconciler a write of coverage page 0, which the deployed policy denies. A loop with the first two and
    without the third stops at the page write with its spare named, page 0 unchanged and no flip. No build
    outside the tests meets the first two, so none writes this cause. A receipt of this cause that the store
    retains reads by its own state under every build: a held one turns its shard's row to `ReplacementHeld`, and
    `replacement-held` pages for it. A loop without the first two creates, attaches and writes nothing under an
    unheld one while page 0 reads unfenced and the active volume reads available, and once that volume reads lost
    for the loss run it writes the receipt again as `cause: loss`, at the same attempt where it stood open and at
    the next attempt behind a created volume, which it retires first. The lost volume is then replaced as any lost
    volume is, held beside another impaired volume and, where a release stood on the ended receipt, held by
    the write that ends it whatever the other volumes read ([RB-correlated-hold](RB-correlated-hold.md)), with no page
    write.
  - The same cause with `run` at 2 or above: the generation that the earlier such replacement made lost its
    first owner ahead of its fence as well. The receipt starts with `held: true` and the loop creates nothing
    under it. Before a release, read why two first owners in a row were lost ahead of their fence: each host's
    instance state and status checks over the stretch, and the first acquisition's refusals in each host's last
    reports. The decision is a person's: release only where the two losses have separate, explained causes, by
    [RB-correlated-hold step 4](RB-correlated-hold.md#step-4-release-the-hold), whose Precondition and Target
    proof take this step's diagnosis and the receipt's `cause:` line in place of a lost volume; otherwise keep
    the hold and escalate with both hosts' evidence.
  - The same cause with `run 1` and `held: true`: another volume of the zone read impaired or lost, on the
    tick that started the receipt or on a later tick while it was pending, or a host other than `<host>` that
    owns a shard of the zone read lost on the tick that started it. A second shard of the same lost host
    holds nothing. [RB-correlated-hold](RB-correlated-hold.md) diagnoses the zone's volumes, and its step 4
    releases the receipt by its request, this `cause:` line and its `attempt:` line; the active volume of such a
    shard can read
    available throughout. Where the exit is over, the hold was written either beside the loss of the shard's
    active volume or while the exit ran, and the receipt does not say which. The
    exit is over in three states: the shard record names another owner than the `cause:` line, or a
    standby while page 0 reads unfenced; page 0 holds a session's fence of the record's generation, by step U2's
    split; or the loop holds no release for this cause and the active volume reads lost. Step 4's
    Precondition there lists the three, and its Target proof states the two proofs, the lost volume and, over a
    volume that reads available, the state that ended the exit, each with the release by the receipt's own
    `cause:` and `attempt:` lines.
  - The same cause with `phase: open` and `attempt:` above `create_attempts_max` (default 3): the loop retired
    each volume it created under the receipt and sends no further create. Decode coverage page 0 as step U2
    does. A `fence:` whose quotient is the receipt's `generation:` with remainder 0 is this replacement's page
    write: every session of the record's generation is refused at page 0 from then on, so the record's owner
    does not serve the shard again, also where its host returns, and the shard has no owner until a flip
    stands. The way on is a person's decision and no part of this step, which reads alone:
    read each retired volume's record and attachment listing for why the loop rejected it, and escalate to
    `{escalation_owner}` with those reads. `create_attempts_max` bounds the creates of every replacement of the
    zone; a raise of it to the receipt's `attempt:` or above lets the loop create one more volume under this
    receipt and under every other receipt of the zone at its bound, and is a change of the reconciler's zone
    configuration that `{escalation_owner}` decides. Any other `fence:` beside such a receipt: record both
    and escalate.
  - Two limits of these reads. The count `part.owners_lost_unfenced` leaves a shard out while its row reads
    `Replacing` or `ReplacementHeld`: on the tick that plans the receipt's start, while the receipt is held,
    while the active volume reads other than available, and from the tick that reads the receipt's created
    volume named spare. An unheld receipt over an available volume with no spare named leaves the shard in the
    count, so one shard's receipt of this cause stands beside the shard's own count on some ticks and beside
    none on others. And a receipt of this cause at
    `phase: issued` takes one of two roads. Where the loop reads the record's owner fenced, or the cause's owner
    replaced, it settles the receipt's `token:` by the provider's read: it records the volume the token made,
    retires it, and the receipt then reads `cause: loss` at the next attempt; a read that lists no volume twice,
    a settle time apart, raises the attempt the same way. Where the layout of an issued receipt is one the
    provider refuses, the same read settles it under every cause. An issued receipt whose owner serves again
    with page 0 unread waits at that phase: record the token and add it to the escalation.
- **Expected invariant:** the read changes nothing.
- **Timeout:** none.
- **Deviation:** `no item:` under the key, or a receipt at a generation below the record's: the candidate stands
  outside a completed replacement, and step U2 named it wrongly; read step U2 again for the shard. A `cause:`
  line the reader cannot place among the five cases: record the receipt's lines and escalate.
- **Retry or reconcile:** read the receipt again on the next document.
- **Rollback or roll-forward:** none.
- **Evidence:** the receipt's five lines with its `ver:` line. Add them to the escalation that stands, step U1's
  or step U2's own.

## The label `ended-registrant`

`ended-registrant` is a label of `entries.registrants` in the report contract, a success label that the owner
reads while it keeps serving. One reading is expected behind a host's detach; whether the detach ends that host's
registration is the device's behavior, unread for a host that holds no reservation beside another attached host
([the row REGISTRATION-END](../../storage-assumptions.md#the-assumptions)). The row
`registrant-ended` (ticket) fires on a serving owner that reads it over 6 reports and names
[RB-attach-slots](RB-attach-slots.md#stall-3-a-host-keeps-registering-after-its-attach-ended) directly;
`registrant-foreign` is the other row on that field. The label's two producers are told apart by whether the active
volume's record still lists the pair
(`VolumeRecord::registrant`, ENDED-NEVER-RETIRES in `failover/records.rs`):

- **Listed:** a recorded pair that pins no live attach (its host detached, its entry reads ended, or the host
  attached again under a new entry). The owner past its fencing boundary drops it only where its entry reads
  `Ended`, once a Report the owner submitted shows its key absent (`VolumeRecord::ended_pairs` and
  `VolumeRecord::dropped` in `failover/records.rs`). Two more conditions hold that drop back. The owner saw the
  entry ended before it submitted that Report, on a poll that returned `Continue` (EndOrder, `owner_reclaim` in
  `storage/volume/authority.rs`). The shard record its view read names the pair's host neither owner nor standby
  (NAMED-PAIR-KEPT, `droppable` in `host/duties.rs`): a pair of a host the record names owner or standby, and
  every pair while that shard read fails, stay recorded. A pair that pins an attach a later format-2 detach or
  force-detach marks, as the earlier attach of a host that attached again, pins no `Ended` entry: it stays
  recorded, and no owner drop frees it
  ([RB-attach-slots step K1](RB-attach-slots.md#step-k1-find-the-registering-host)).
- **Not listed:** an unrecorded pair under an ended attachment key: no recorded pair of a live or detach-marked
  attach carries its key, and its key is that of an entry numbered below the record's `next` that no live attach
  holds and whose retained entry, when the record still holds one, is an attach, ended or gone entry. Its registrant
  is a late Register of an ended attach, except under a number whose event the record no longer holds: the fence's
  mark on a full record removes detach events as well, and no attach ever held a detach event's number. An
  unrecorded pair under the number of a retained detach or
  force-detach event reads `foreign-registrant`, the label of the row `registrant-foreign`. A counted owner poll
  admits only the unrecorded pairs its own Report lists.

Neither retires the volume. Reading the volume record: [reading a store record](README.md#reading-a-store-record).
A repeating ended-key registrant stalls the slot ([RB-attach-slots](RB-attach-slots.md#stall-3-a-host-keeps-registering-after-its-attach-ended)).
