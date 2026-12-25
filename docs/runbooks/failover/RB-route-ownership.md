# RB-route-ownership: investigation guide for the ownership route

| Row | Content |
| --- | --- |
| Owner | `{runbook_owner}` |
| Revision | 20 |
| Status | DRAFT |
| Outcome | The operator knows what the ownership alarm means and has opened the procedure its row of the decision table names, or has recorded an observation with no action. |
| Applies to / excludes | Every alarm row whose `route` is `ownership` and whose `runbook` is this guide. The rows `retirement-requested`, `retirement-parked-fresh`, `fence-foreign`, `fence-overdue`, `unknown-recovery-write`, `registrant-ended` and `quorum-unreachable` name their procedures directly ([RB-retirement](RB-retirement.md), the first four, the fence rows through its section [a fence stopped with no flip committed](RB-retirement.md#a-fence-stopped-with-no-flip-committed); [RB-unknown-write](RB-unknown-write.md), [RB-attach-slots](RB-attach-slots.md), [RB-blocker](RB-blocker.md#a-lost-owner-whose-standby-cannot-gather-a-quorum)). |
| Entry conditions | An ownership alarm fired. |
| Global abort | A step would act: every action is a step of the procedure the table names. |
| Required access | `{report_viewer}`; `{state_dir}`; `{store_read_role}`, with the scan of `{store_table}` that RB-orphan-cleanup step 2 runs. The decoder `kestrike-record`, for each store record that this guide decodes: built from `main`'s head and put on `PATH` as [reading a store record](README.md#reading-a-store-record) states, on a host that holds the native SPDK install the crate links. How a built decoder reaches a host with no such install: `TBD - BLOCKS EXECUTION`. |
| Decision authority | `{oncall}` |
| Highest effect and overlays | READ-ONLY |
| Execution ownership | `{oncall}` |
| Verification | The procedure the table names is open, or the observation is recorded. |
| Escalation | `{escalation_owner}` |
| Entry points | `enumeration-foreign`, `registrant-foreign`, `stale-serving` (page); `budget-attempts`, `budget-generation`, `budget-lsn`, `withdrawn-unverified`, `owner-lost-unfenced` (ticket). |
| Evidence | The alarm record and the fields read, in `{evidence_store}`. |

An alarm confers no authority. A page names a condition for a person to read; it never licenses a takeover, a
replacement, a retirement or a hold release (REPORTS-CONFER-NO-AUTHORITY in `failover/report.rs`).

## Decision table

| Alarm | Severity | Means | Read first | Procedure |
| --- | --- | --- | --- | --- |
| `enumeration-foreign` | page | The owner's attachment listing holds a record outside the admitted set or an instance the client could not read (`foreign`), or the own instance or an admitted peer's listed more than once (`duplicate`); both retire the volume (`attachments::Mismatch`) while the tenure's flip is open. The entry carries the listing's check whatever the poll decided (`owner_listing` in `failover/poll.rs`), and the row reads no `entries.flip`: a poll whose reads depose the holder before it judges the listing, a successor observation and a planned exit each leave the label beside `entries.flip` false (`owner_poll` in `storage/volume/authority.rs`, `flip_open` in `failover/serving.rs`). | `entries.enumeration`, then `entries.flip` and `entries.withdrawal` | `entries.flip` true: [RB-retirement](RB-retirement.md). `entries.flip` false: this tenure requests no retirement, and `entries.withdrawal` routes it as it routes the `registrant-foreign` row, since a hold whose flip closed behind it keeps its label (`Machine::flip_open` in `failover/serving.rs`): `recorded-holder`, [RB-blocker](RB-blocker.md#a-recorded-holder-hold); `unheld`, [RB-blocker](RB-blocker.md#a-restart-that-finds-nobody-holding); `unverified`, [RB-blocker](RB-blocker.md#a-tenure-withdrawn-on-an-unverified-registrant). Any other withdrawal: [RB-blocker](RB-blocker.md#a-tenure-withdrawn-with-no-flip-request-and-no-hold) reads how it ends by `entries.withdrawal` and `entries.hold`, whatever label paged: `planned` keeps the volume for the shard's next tenure, whose owner polls the same volume's listing, and `retirement-requested` pages if that poll retires. |
| `registrant-foreign` | page | A Report showed a holder other than the own pair, or a registrant outside the recorded and admitted pairs past its deferral, and the owner withdrew. The row also fires beside the holds that withdraw with no flip (`recorded-holder`, `unheld` and `unverified`) and beside any other withdrawal, since the entry keeps the last evaluated Report's label across a withdrawal it does not explain (CLOSED-LABELS in `failover/report.rs`). | `entries.registrants`, `entries.withdrawal`, `entries.flip`, `entries.hold` | `entries.flip` true: [RB-retirement](RB-retirement.md). False with `recorded-holder` or `unheld`: the owner's poll judges the holder after the withdrawal, and `retirement-requested` pages if it retires; the held owner: [RB-blocker](RB-blocker.md#a-recorded-holder-hold) for `recorded-holder`, [RB-blocker](RB-blocker.md#a-restart-that-finds-nobody-holding) for `unheld`. `entries.hold` `pending` or `superseded` beside either label, where a deposing command status followed the hold and the withdrawal keeps its label: with `pending` the Report that judges the holder after the status is owed (STATUS-REJUDGE), `entries.flip` turns true when it shows a foreign holder while the flip is open ([RB-retirement](RB-retirement.md)), and otherwise the tenure stays withdrawn and polling while its authority is open and the held owner's section named here still applies; with `superseded` a successor observation followed the status, no rejudge runs, and the process ends `deposed` when the observation named a later tenure and as a rerun at the owner's next poll otherwise. False with `unverified`: [RB-blocker](RB-blocker.md#a-tenure-withdrawn-on-an-unverified-registrant). This row does not fire beside `holder-volume`: that withdrawal is a record-basis tenure's, whose holder names another volume than its bump committed (`Cause::HolderVolume` in `failover/serving.rs`), and a record-basis tenure evaluates no reservation Report, so its entry carries no `entries.registrants` label, and [RB-blocker step 2](RB-blocker.md#step-2-read-the-owners-recovery-fields) reaches it from the owner's entry, or from a report with no entry for the shard, where the `holder-volume` item of [RB-blocker](RB-blocker.md#a-tenure-withdrawn-with-no-flip-request-and-no-hold) skips step W1 and escalates. False with any other withdrawal, a deposing status (`conflict`, `preempt-aborted`, with `entries.hold` `pending` or `superseded`) among them: [RB-blocker](RB-blocker.md#a-tenure-withdrawn-with-no-flip-request-and-no-hold). |
| `stale-serving` | page | A fresh report of some host reads serving for a shard at a tenure below the shard record's for longer than the fresh window (STALE-SERVING in `report/status/build.rs`). | `zones.stale_serving` and `zones.stale_oldest_us`, which `status.json` prints as `part.stale_serving` and `part.stale_oldest_us` ([reading the reconciler status](README.md#reading-the-reconciler-status)): record both with the document's `tick`. The alarm record names the row, the series, the time and the severity and carries no count (`Fired` of the reference evaluator in `failover/report/alarm_tests/mod.rs`). The status names no host or shard: then each fresh host report's entries that read `entries.serving` `serving`, their `entries.tenure` against the shard record (step V1 of the procedure) | [RB-blocker](RB-blocker.md#a-host-that-serves-below-the-records-tenure) |
| `budget-attempts` | ticket | The highest attempt counter `E` of the zone's shard records is at 90 % of `ATTEMPTS_MAX`. | `zones.budgets.attempts`, which names no shard and which `status.json` prints as `part.budgets.attempts`, `used` of `limit` ([reading the reconciler status](README.md#reading-the-reconciler-status)): record the gauge with the document's `tick`. The alarm record names the row, the series, the time and the severity and carries no value (`Fired` of the reference evaluator in `failover/report/alarm_tests/mod.rs`). The shard whose `E` is the highest is named only by the shard records: list the table's keys as [RB-orphan-cleanup step 2](RB-orphan-cleanup.md#step-2-prove-the-target-by-the-stores-records) runs its scan, and decode each key that begins `shard#` with `kestrike-record 'shard#<shard>'` ([reading a store record](README.md#reading-a-store-record)), whose `attempts:` line is the record's `E`. Take only the shards that `status.json` lists in its shard rows ([reading the reconciler status](README.md#reading-the-reconciler-status)), the shards of the zone's directory that its tick reads: the table also holds other zones' shards and retained shards the directory omits, and the gauge counts none of them. A scan cut short, or a record that cannot be read or decoded, leaves the shard unnamed | Observation; escalate to `{escalation_owner}` with the alarm record, which waits neither for the gauge's value nor for the shard's name. At the bound a restart asks for a retirement: [RB-retirement](RB-retirement.md). |
| `budget-generation` | ticket | The highest generation is at 90 % of the last one a replacement can activate. | `zones.budgets.generation`, which names no shard and which `status.json` prints as `part.budgets.generation`, `used` of `limit` ([reading the reconciler status](README.md#reading-the-reconciler-status)): record the gauge with the document's `tick`. The alarm record names the row, the series, the time and the severity and carries no value (`Fired` of the reference evaluator in `failover/report/alarm_tests/mod.rs`). The shard whose generation is the highest is named only by the shard records: list the table's keys as [RB-orphan-cleanup step 2](RB-orphan-cleanup.md#step-2-prove-the-target-by-the-stores-records) runs its scan, and decode each key that begins `shard#` with `kestrike-record 'shard#<shard>'` ([reading a store record](README.md#reading-a-store-record)), whose `generation:` line is the record's generation. Take only the shards that `status.json` lists in its shard rows ([reading the reconciler status](README.md#reading-the-reconciler-status)), the shards of the zone's directory that its tick reads: the table also holds other zones' shards and retained shards the directory omits, and the gauge counts none of them. A scan cut short, or a record that cannot be read or decoded, leaves the shard unnamed | Observation; escalate to `{escalation_owner}` with the alarm record, which waits neither for the gauge's value nor for the shard's name. At the bound read `replacement-exhausted` in the recovery guide `RB-route-recovery`. |
| `budget-lsn` | ticket | The zone's highest next LSN, the end of a shard record's last suffix or its cut where it holds none, is at 90 % of `LSN_LIMIT + 1`. | `zones.budgets.lsn`, which names no shard and which `status.json` prints as `part.budgets.lsn`, `used` of `limit` ([reading the reconciler status](README.md#reading-the-reconciler-status)): record the gauge with the document's `tick`. The alarm record names the row, the series, the time and the severity and carries no value (`Fired` of the reference evaluator in `failover/report/alarm_tests/mod.rs`). The shard whose next LSN is the highest is named only by the shard records: list the table's keys as [RB-orphan-cleanup step 2](RB-orphan-cleanup.md#step-2-prove-the-target-by-the-stores-records) runs its scan, and decode each key that begins `shard#` with `kestrike-record 'shard#<shard>'` ([reading a store record](README.md#reading-a-store-record)), which prints a record's cut in its `cut:` line and each suffix in a `suffix:` line, in the record's order. A record's next LSN is the `end` of its last `suffix:` line, or its `cut:` line where the record has no suffix. Take only the shards that `status.json` lists in its shard rows ([reading the reconciler status](README.md#reading-the-reconciler-status)), the shards of the zone's directory that its tick reads: the table also holds other zones' shards and retained shards the directory omits, and the gauge counts none of them. A scan cut short, or a record that cannot be read or decoded, leaves the shard unnamed. At ratio 1 each listed shard whose record's next LSN reads `LSN_LIMIT + 1` stands at the end of its sequence: the owner entry of a tenure that serves behind its stopped suffix open reads `entries.spent` true in its host's report, and the entry of a restart held on a refused warm load reads it false. The gauge reads ratio 1 as well where a listed shard's stored record reads format 5, 6 or 7 (the `format:` line of its `kestrike-record` output): the status caps the next LSN at its limit. An owner that starts over that record under a build that writes shard formats 2 to 4 parks, and no entry reads `entries.spent` for it: the record's `format:` line names the shard. While a listed record reads format 5, 6 or 7 or a listed shard stands at its limit, the gauge stays at ratio 1 and shows no other shard's approach, so read the next LSN of every listed shard from its record and repeat that read while the row stands | Observation; escalate to `{escalation_owner}` with the alarm record, which waits neither for the gauge's value nor for the shard's name. The last tenth is 429,496,730 LSNs, which lasts 82.8 days at 60 sealed blocks a second and 4.97 days at 1,000; both times hold for a steady rate on one shard whose tenures keep its journal: there a tenure change shortens them only by the part of its predecessor's reservation that the predecessor left unsealed, and a flip, a supersession or a drop starts the shard's next LSN again at 0. At the end a tenure's suffix open stops, hits are served and every mutation is refused, and a restart meets the same record. A restart whose warm load refuses clears nothing of that record ([RB-blocker](RB-blocker.md#the-cold-fallback-behind-an-unloadable-warm-load)). The spent sequence lasts until the shard's replacement under a new generation, which nothing in this tree starts because a record is spent; a retirement request, the attempt bound or a lost volume follows its own route. |
| `withdrawn-unverified` | ticket | A lapsed registrant deferral withdrew the tenure with no flip request, for 30 reports; the owner's poll judges the registrant against a later volume-record read (LAPSE-UNVERIFIED). | `entries.withdrawal` `unverified`, `entries.flip`, `entries.registrants` | [RB-blocker](RB-blocker.md#a-tenure-withdrawn-on-an-unverified-registrant), which watches the owner's poll; if the poll flips, `retirement-requested` fires: [RB-retirement](RB-retirement.md). |
| `owner-lost-unfenced` | ticket | On six statuses in a row the zone counts a shard whose record names an owner that the loop reads lost, at a generation that no session has fenced (UNFENCED-LOST in `report/status/build.rs`). Such a shard has no owner: at `E = 0` the loop plans no need for it, and behind the bump a standby's attach waits on the owner's fence of coverage page 0. The zone reconciler service of this tree runs the survey alone and counts the stretch ahead of the bump only. The alarm starts no flip, no takeover and no retirement. | `zones.owners_lost_unfenced` and `zones.owners_lost_unfenced_replaced`, which name no shard and which `status.json` prints as `part.owners_lost_unfenced` and `part.owners_lost_unfenced_replaced` ([reading the reconciler status](README.md#reading-the-reconciler-status)): record both with the document's `tick`. The alarm record names the row, the series, the time and the severity and carries no count (`Fired` of the reference evaluator in `failover/report/alarm_tests/mod.rs`). Then the reads of [a lost owner at a generation with no fence](#a-lost-owner-at-a-generation-with-no-fence) | Observation; escalate to `{escalation_owner}` as [step U2](#step-u2-escalate) states. No procedure of this tree ends the state, and a second flip of such a generation is not enabled. |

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
- **Deviation:** the field no longer reads it: the condition ended; record it.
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
loop reads lost, at a generation that no session has fenced. A flip names one host the first owner of a shard's
new volume, at `E = 0` with no standby, and a new shard's record names its first owner the same way. That host's
first acquisition bumps the record to `E = 1` and then fences every coverage page. Until its fence of page 0
stands no other host takes the shard: at `E = 0` the loop plans no need for it, and behind the bump the attach of
a standby or of a fresh host waits on that fence. A first owner that is lost inside that stretch leaves the shard
with no owner.

The count takes a shard that the tick read in class `Fresh`, under an owner the loop reads lost, in two stretches
(UNFENCED-LOST in `report/status/build.rs`):

- **Ahead of the bump:** the shard record reads `attempts: 0`. The shard's row in `status.json` reads state
  `Initial` with no blocker.
- **Behind the bump:** the shard record reads `attempts:` above 0, at the generation, owner and attempt counter
  under which the attach record step of the loop's last actuation read coverage page 0 with no fence of that
  generation. The shard counts in `zones.needs.fresh` as well.

The second stretch counts only in a loop whose caller runs the gated actuation, on the first status behind an
actuation whose attach record step read the page. The zone reconciler service of this tree runs the survey alone
and reads no coverage page, so its count holds the first stretch only. Behind the bump such a shard stands in
`zones.needs.fresh`, which the row `need-fresh` of the standby-capacity guide reads, and step U1 reads its page 0
by hand. A failed read of the page counts nothing.

The count leaves out an owner that reads unknown or in conflict, a shard with no record, and a new shard whose
host has not started while that host does not read lost. It leaves out a shard whose row reads another class
than `Fresh`: a lost active volume's replacement reads `Cold` and gives the shard a new generation with a new
first owner, and an impaired volume or an unconfirmed loss reads `Blocked`, which `shard-blocked` reads.

`zones.owners_lost_unfenced_replaced` counts the shards of the first count that stand behind a completed
replacement: the active volume's record names the shard, and the shard's replacement receipt reads created for
the record's generation and names the active volume. Such a shard served before its flip. Every other counted
shard is a new shard, or one whose generation came with no such receipt.

The row fires on six statuses in a row that count a shard, one minute at the default tick. The six is an assumed
number of the alarm catalog. The loop reads a host lost on a directory retirement, or on report silence beside
instance evidence, and the weakest such evidence, an instance that two complete listings in a row leave out, ends
with the next listing that shows the instance. A status that counts no shard while its store, report or instance
flag reads false is held and ends no run.

Three neighbouring states leave a shard with no serving owner while its first owner lives and its first
acquisition refuses on every attempt. The loop reads that owner live, so this row counts none of them, and each
has a row of its own:

- The attachment listing omits the host's own attachment. The acquisition refuses with no retirement request and
  reruns at `E = 0`: `fresh-refused`
  ([RB-blocker](RB-blocker.md#a-fresh-acquisition-that-refused-with-no-retirement-request)).
- The listing shows a second attachment. The acquisition asks for a flip and parks at `E = 0`:
  `retirement-parked-fresh` ([RB-retirement](RB-retirement.md)).
- The device fails the Register behind the bump. The acquisition asks for a flip and parks at `E = 1`:
  `retirement-parked-fresh` as well, and the zone status counts the waiting enrollment under
  `enrolling-past-stuck-bound` once it has stood past the stuck bound
  ([RB-route-standby-capacity](RB-route-standby-capacity.md)).

### Step U1: Name the shards and confirm the state

- **Effect:** READ-ONLY
- **Precondition:** `owner-lost-unfenced` fired, or `part.owners_lost_unfenced` reads above 0.
- **Target proof:** the status part of the zone that the alarm's series names.
- **Action:** read `part.owners_lost_unfenced`, `part.owners_lost_unfenced_replaced`, `part.needs.fresh`,
  `verdicts` and `complete` of one document, with its `tick`
  ([reading the reconciler status](README.md#reading-the-reconciler-status)). The status names no shard and gives
  the verdicts as counts of the zone, not by host. Take each shard row whose `class` reads `Fresh` and decode its
  shard record with `kestrike-record 'shard#<shard>'` ([reading a store record](README.md#reading-a-store-record)):
  record its `generation:`, `owner:`, `attempts:` and `active:` lines.
  - A record that reads `attempts: 0` under a row of state `Initial` is a candidate of the first stretch.
  - For a record that reads `attempts:` above 0, decode coverage page 0 with
    `kestrike-record 'page#<shard>#<page>'`, where the page is 0.
    The page's `fence:` line divided by 4,294,967,296, rounded down, is the generation of the last session that
    fenced the page, and `fence: 0` is a page that no session fenced. The record is a candidate of the second
    stretch where that generation differs from the record's `generation:`. This read is the only one of that
    stretch under a loop that runs the survey alone.
  - For each candidate, decode the active volume's record with `kestrike-record 'volume#<active>'` and the
    receipt with `kestrike-record 'replacement#<shard>'`. The shard stands behind a completed replacement where
    the volume's `shard:` line names the shard and the receipt reads `generation:` at the record's generation and
    `phase: created` with the active volume. `no item:` under the receipt's key is a shard with no receipt.
- **Expected invariant:** the candidates of the stretches the loop counts number at least
  `part.owners_lost_unfenced`, and `verdicts` counts at least one lost host. The reads change nothing, and the
  records keep naming the lost owner.
- **Timeout:** none.
- **Deviation:** the count reads 0 on a later document whose `complete` reads true for the store, the reports and
  the instances: the condition ended; record it. The candidates outnumber the count: the reads cannot tell which
  of them the loop reads lost; record every candidate. A record or a page cannot be read or decoded: take
  nothing from it, as [reading a store record](README.md#reading-a-store-record) states, and record the shard as
  unread.
- **Retry or reconcile:** read the next document.
- **Rollback or roll-forward:** none.
- **Evidence:** the document's `tick` with both counts, `part.needs.fresh`, `verdicts` and `complete`; each
  candidate's shard record lines; each page 0 `fence:` line; each volume record's `shard:` line and each
  receipt's `generation:` and `phase:` lines.

### Step U2: Escalate

- **Effect:** READ-ONLY
- **Precondition:** step U1.
- **Target proof:** the candidates that step U1 recorded.
- **Action:** escalate to `{escalation_owner}` with step U1's evidence. No act of a person ends the state on
  this tree. No procedure creates a volume to replace a retained one on host evidence
  ([the rules every runbook follows](README.md#rules-every-runbook-follows)). A second flip of a generation that
  no session has fenced is not enabled: the loop plans none, and no runbook step makes one. The state ends in two
  ways, and neither is a step of a person: the lost owner's host returns and its process runs the first
  acquisition, or behind the bump the restart sequence, to the fence of page 0; or the active volume itself
  reads lost, and the loop replaces it under a new generation with a new first owner.
- **Expected invariant:** ownership stays as the records name it.
- **Timeout:** none.
- **Deviation:** none.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** the escalation and step U1's evidence.

## The label `ended-registrant`

`ended-registrant` is a label of `entries.registrants` in the report contract, a success label that the owner
reads while it keeps serving. One reading is expected while a detached host's registration lapses. The row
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
