# RB-route-control-plane: investigation guide for the control-plane route

| Row | Content |
| --- | --- |
| Owner | `{runbook_owner}` |
| Revision | 14 |
| Status | DRAFT |
| Outcome | The operator knows which of the reconciler's sources read in part and has opened the procedure its row names, or has recorded an observation. |
| Applies to / excludes | Every alarm row whose `route` is `control-plane` and whose `runbook` is this guide. `enumeration-unlisted` and `surveys-late` name [RB-control-plane](RB-control-plane.md) and `attach-failed` names [RB-attach-slots](RB-attach-slots.md) directly. |
| Entry conditions | A control-plane alarm fired. |
| Global abort | A step would act: every action is a step of the procedure the table names. |
| Required access | `{state_dir}`; `{ec2_read_role}`; `{report_viewer}`, for the read of a counted shard's owner under the `warm-up-unended` row. |
| Decision authority | `{oncall}` |
| Highest effect and overlays | READ-ONLY |
| Execution ownership | `{oncall}` |
| Verification | The procedure the table names is open, or the observation is recorded. |
| Escalation | `{escalation_provider}` |
| Entry points | `sources-unread`, `instances-unread`, `volumes-unread`, `warm-up-unended` (ticket). |
| Evidence | The alarm record and the fields read, in `{evidence_store}`. |

An alarm confers no authority. A page never licenses a takeover, a replacement, a retirement or a hold release.

## Decision table

| Alarm | Severity | Means | Read first | Procedure |
| --- | --- | --- | --- | --- |
| `sources-unread` | ticket | All four sources read incomplete on six ticks in a row: the store, the host reports, the instance listing and the volume listing. A tick whose directory read failed or was refused reads all four false and reads no record. | `complete` in `status.json`; shard rows with `source` `Directory` or `Succession` | [RB-control-plane](RB-control-plane.md); a directory file the loop refused: the procedure step that made the edit restores it under its own approvals ([RB-zone-hold](RB-zone-hold.md#step-1-set-or-clear-the-flag), [RB-handoff](RB-handoff.md#step-5-drain-a-host), [RB-host-replacement](RB-host-replacement.md)), as the repair of a refused edit in [editing the directory file](README.md#editing-the-directory-file) states. |
| `instances-unread` | ticket | The instance listing read incomplete on six ticks in a row, or held two differing rows for one tracked instance, alone or with the other sources; with all four false, `sources-unread` fires beside it. | `complete.instances`, `verdicts` | [RB-control-plane](RB-control-plane.md) |
| `volumes-unread` | ticket | The volume listing read incomplete on six ticks in a row, alone or with the other sources; with all four false, `sources-unread` fires beside it. A listing that fails on every second tick never makes six in a row, so the row stays quiet for it, and `complete.volumes` reads false in the document of each tick whose listing failed. A failed `DescribeVolumes` or `DescribeVolumeStatus` call or credential read, a denial, a reply the listing cannot use, the `pages` stop, the listing's deadline and a volume named in two forms all read so. While the flag reads false the loop judges no volume's health: it decides no loss, and the status counts as lost only a volume whose last judgement read lost. The whole ticks between two failed ones decide no loss either, since a loss takes `loss_ticks` (2) complete listings in a row: with such a listing a volume in state `error` pages nobody, and the ticket `shard-blocked` is its one sign, whose step V1 of [RB-hold-device](RB-hold-device.md#step-v1-confirm-the-impairment-and-the-hold) takes it on. | `complete.volumes` | [RB-control-plane](RB-control-plane.md) |
| `warm-up-unended` | ticket | The zone part read `zones.flags.warm-up` true on 30 statuses in a row (an assumed window). The survey holds every step for warm-up until the settle time has passed and each source (the host reports, the instance listing, the volume listing and the store) has read whole on some tick of the run (`survey` in `zone_loop/plan.rs`). While the hold is on the loop plans no step, and the rows that guard on it are held. | `holds.warm_up` in `status.json`, then the `complete` field of each tick's status line in the journal since the service started, since `status.json` holds only the latest tick: a source that no line lists holds the warm-up. For the store the hold waits for a tick on which the store answered every read (`answered` in `survey`; [the reconciler guide](../../agents/reconciler.md)): stored bytes that do not decode, and an absent record of a shard's active, spare or later-generation replacement volume, count as an answer, so a tick whose only unread shards have one of the two credits the store while its line omits `store` from `complete`. Ahead of any source, the journal line `no live attach entry in store table`: with it the records hold the warm-up and no source does | The line `no live attach entry in store table "<table>" names an instance of directory file <path>`: the `table` or `region` word of the configuration names another fleet's table, or the directory file is not this zone's; [the reconciler guide](../../agents/reconciler.md#state-directory) gives the act, and until then the loop takes over no lost host of the zone. Else the source names it. `instances` or `volumes`: [RB-control-plane](RB-control-plane.md). `store`: [RB-store-degraded](RB-store-degraded.md). `reports`: observation; on this tree the hold stays on for a run whose every admitted directory listed a host in the zone ([RB-activation](RB-activation.md#step-4-the-service-has-a-report-source)). Whatever source holds it, read `part.moved_unserved` as well: above zero, the page `moved-unserved` fires for none of those shards while the hold stands, so read each one's owner on its host ([reading a host report](README.md#reading-a-host-report)), and take a shard whose owner does not serve the way of that page, the row `moved-unserved` of [RB-route-standby-capacity](RB-route-standby-capacity.md#decision-table). |

### Step G1: Tell the rows apart

- **Effect:** READ-ONLY
- **Precondition:** an entry point fired.
- **Target proof:** the zone part the alarm names.
- **Action:** read `complete`, `directory_version` and `directory_read` in `status.json`
  ([reading the reconciler status](README.md#reading-the-reconciler-status)). `directory_version` null: the tick
  admitted no directory (`DirectoryRead::observed` in `crates/kestrike-reconciler/src/status.rs`), and all four read
  false beside it. `directory_read` tells why: `refused` or `unread`, the tick's directory read was refused or failed;
  `null` in a document of format 8 or above, a store error left the whole zone unobserved, which says nothing of the
  directory file, so take the rows' source `Store` below. A document below format 8 prints no `directory_read`, and
  its rows' source tells the two apart. The loop
  fills the shard rows of such a tick from the directory it last admitted (`survey` in `zone_loop/plan.rs`). With
  no shard row beside a null version the loop has admitted no directory in this run, or the one it last admitted
  lists no shard, so no row names a source: the journal's `directory file` line names the failed check
  (`read_directory` in `crates/kestrike-reconciler/src/run.rs`). All four false with the shards
  `Unobserved` from `Directory` or `Succession`: the directory file failed a check or was refused (the journal names
  the check). All four false with the shards `Unobserved` from `Store`: the store and both listings failed together.
  `instances` false, alone or beside `reports` or `volumes` and short of all four: the EC2 instance listing; on this
  tree `reports` reads false beside it while the directory lists a host in the zone. `volumes` false, alone or
  beside `reports` or `instances` and short of all four: the EC2 volume listing (`volumes-unread`). `warm-up-unended`: read
  `holds.warm_up`, and then the `complete` field of each tick's status line in the journal since the service started
  (`journalctl -u kestrike-reconciler --since '{since}'`); `status.json` holds only the latest tick. A source
  that no line lists holds the warm-up; a source that read whole once no longer holds it, though it reads false
  now. The store is the exception: warm-up credits a tick on which the store answered every read, and keeps that
  credit for the rest of the run (`seen.store` in `survey`). A shard record, a shard's volume record or receipt
  whose bytes do not decode counts as answered while `complete` omits `store` on that tick, and so does an absent
  record of a shard's active, spare or later-generation replacement volume. A shard record that is absent under
  a census slot counts as answered too, and that absence leaves `store` in `complete`. A failed read, a census
  that does not decode, a
  failed volume lookup and a failed receipt reread count as unanswered, and the last two leave every shard row
  as it was (ANSWERED-STORE in `zone_loop/observe.rs`). No field of `status.json` or of the journal prints that credit: a line that lists
  `store` shows it, and a line that omits `store` decides nothing. Look first for the journal line
  `no live attach entry in store table`: where the run printed it, the table's records hold the warm-up and no source
  does. Without it, name the store by elimination. The store
  holds the warm-up when `holds.warm_up` reads true although `reports`, `instances` and `volumes` each stand in
  some line since the start and `observed_us - started_us` of that `status.json` reads at least the settle time
  (the larger of twice `report_period_us` and `attach_settle_us` of the service's configuration): both fields are
  readings of the loop's clock, and `survey` compares the same two for the tick whose `holds.warm_up` the document
  prints. A status line carries no reading of that clock and is printed when its tick has ended, so the time since
  the journal's first line does not measure the settle time. While another source stands in no line, or
  `observed_us - started_us` reads below the settle time, that holds the warm-up and the store stays undecided:
  follow that source first and read again. The shard rows of `status.json` on the current and the next ticks say
  which store read fails now and decide nothing about the warm-up by themselves, since an earlier tick may hold the
  credit. A
  row that reads `state` `Unobserved`, `source` `Store` and an `error` other than `Codec(...)` or `Absent`, or
  every shard row reading `Unobserved` from `Store`, as a failed or undecodable census leaves them, is a store
  read that failed on that tick: follow [RB-store-degraded](RB-store-degraded.md) for it, whatever holds the
  warm-up. Rows that read `Codec(...)` or `Absent` are answers: they are the store guide's `store-unread` entry
  ([RB-route-store](RB-route-store.md#a-record-that-does-not-decode)). With no `Unobserved` row from `Store` and
  `store` still out of `complete`, a volume lookup or a receipt reread failed, which holds the warm-up, or the
  count of unnamed volumes failed, which does not (`judge` in `zone_loop/observe.rs`); the rows do not tell the
  two apart, and the elimination above decides.
- **Expected invariant:** an incomplete listing moves no ownership and confirms no loss.
- **Timeout:** none.
- **Deviation:** none.
- **Retry or reconcile:** read the next document.
- **Rollback or roll-forward:** none.
- **Evidence:** the document and the journal line.

### Step G2: Open the procedure

- **Effect:** READ-ONLY
- **Precondition:** step G1.
- **Target proof:** the table's row of the alarm.
- **Action:** open the procedure the row names.
- **Expected invariant:** every action is that procedure's.
- **Timeout:** none.
- **Deviation:** `warm-up-unended` held by `reports`: the row reads "observation"; record the reading.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** the procedure opened.

On the reconciler service of this tree the report source answers `Unreachable` for every host, so
`complete.reports` stays false while the directory lists a host in the zone; `sources-unread` then reduces to the
store and both listings failing together, or the directory read failing or being refused. The warm-up hold stays
on for a run whose every admitted directory listed a host in the zone, so `warm-up-unended` fires once the zone
part has read 30 statuses. A run that admitted a directory with no host in the zone read `reports` whole on that
tick, and its warm-up can end.

Two pages of a shard stay silent while one of these tickets rings, and come once its source reads again. A run without
an admitted directory judges no shard, so neither `shard-unserved` nor `quorum-unreachable` fires on it. Under an
instance listing that fails, `quorum-unreachable` stays silent, and `shard-unserved` counts on. Read each shard's row in
`status.json` ahead of closing such a ticket.
