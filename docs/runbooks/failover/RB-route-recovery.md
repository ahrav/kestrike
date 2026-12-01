# RB-route-recovery: investigation guide for the recovery route

| Row | Content |
| --- | --- |
| Owner | `{runbook_owner}` |
| Revision | 8 |
| Status | DRAFT |
| Outcome | The operator knows what the recovery alarm means and has opened the procedure its row names, or has recorded an observation. |
| Applies to / excludes | Every alarm row whose `route` is `recovery` and whose `runbook` is this guide. The rows `hold-no-holder`, `suffix-only`, `recovery-stuck`, `shard-blocked`, `replacement-held` and `volume-unnamed` name their procedures directly. An owner entry that reads `entries.metadata` `unsupported` or `foreign-format` fires no row of this guide; [the section below](#an-owner-entry-that-reads-entriesmetadata-unsupported) routes it. |
| Entry conditions | A recovery alarm fired, or a host report read by hand shows an owner entry with `entries.metadata` `unsupported` or `foreign-format`. |
| Global abort | A step would act: every action is a step of the procedure the table names. |
| Required access | `{report_viewer}`; `{state_dir}`; `{store_read_role}`. |
| Decision authority | `{oncall}` |
| Highest effect and overlays | READ-ONLY |
| Execution ownership | `{oncall}` |
| Verification | The procedure the table names is open, or the observation is recorded. |
| Escalation | `{escalation_owner}` |
| Entry points | `replacement-exhausted` (page); `load-refused`, `retention-damage`, `chain-at-cap`, `first-hit-slow`, `suffix-backlog-full`, `publication-stuck`, `owner-attach-ended` (ticket); an owner entry that reads `entries.metadata` `unsupported` or `foreign-format` on a host report, which no row reads (an observation with no alarm). |
| Evidence | The alarm record and the fields read, in `{evidence_store}`. |

An alarm confers no authority. A page never licenses a takeover, a replacement, a retirement or a hold release.

## Decision table

| Alarm | Severity | Means | Read first | Procedure |
| --- | --- | --- | --- | --- |
| `replacement-exhausted` | page | An active volume is lost at the last generation a replacement can activate (`ShardState::ReplacementExhausted`). | the shard row's `state`, `zones.budgets.generation` | [RB-correlated-hold](RB-correlated-hold.md#an-exhausted-generation) |
| `load-refused` | ticket | The warm load ended unloadable with the refusal the label names. The shard's class reads `blocked`; while its record is at `E = 0` it reads `fresh`, since the survey's state decides the class before the owner's entry does (ONE-CLASSIFICATION in `failover/report/status/build.rs`). | `entries.load_refusal`, `entries.metadata` | Observation; escalate to `{escalation_owner}` with the label. `stale-write` on a volume last served by a build of another recovery-block version, or of an unread one: [the section below](#an-owner-entry-that-reads-entriesmetadata-unsupported), which opens RB-blocker at step 1. `other-encoding`: a suffix block at or above the certified end is of the other block-write verdict's encoding, the device's verdict changed between attaches ([RB-blocker](RB-blocker.md#a-volume-whose-stored-format-this-build-refuses)); escalate to `{escalation_owner}` with the label. |
| `retention-damage` | ticket | The warm load's account names a first damage of the checkpoint slot, at its commit or when it ended after its stage (once per tenure). | `entries.retention` | Observation; escalate to `{escalation_owner}` with the counts. |
| `chain-at-cap` | ticket | The last accepted shard record retains `MAX_CHAIN` (4) ancestry suffixes. | `entries.pressure.ancestry` across reports of the tenure, with `entries.checkpoint_age_us`, `entries.captures.refused`, `entries.store.unavailable`, `entries.store.unknown`, `entries.store.refused` and `entries.roll_due` | Observation. A checkpoint publication drops each leading suffix that ends at or below its cut (`publish` in `storage/checkpoint.rs`), so a publication can shorten the chain. No row reports a chain that stays at its cap. `publication-stuck` reads `entries.publication_due`, which the suffix log raises from its own capacity and only while it is open (`publication_due` in `storage/recovery/suffix.rs`). An owner whose suffix open was refused at the cap holds a closed log (`settle` in `host/duties.rs`), so the field does not read true and that row stays quiet whether or not the publication commits. Compare the gauge and the other fields across reports of the tenure; one full sample does not show a stall. Escalate to `{escalation_owner}` while the gauge stays full across reports. |
| `first-hit-slow` | ticket | The first complete read at live came more than 30 s after the tenure's attach (assumed number, once per tenure). | `entries.times` | Observation. |
| `suffix-backlog-full` | ticket | The tenure's suffix blocks not yet durable reach the queue's bound: their delta writes to the device lag (a store outage refuses appends before the queue instead). | `entries.suffix.blocks`, `entries.suffix.flush_lag_us` | Observation. Compare the gauges across reports of this tenure; one full sample does not show a stall. A shard row that reads `VolumeImpaired`: [RB-hold-device](RB-hold-device.md#an-impaired-volume). Escalate to `{escalation_owner}` while the gauge stays full. |
| `publication-stuck` | ticket | The tenure's suffix asks for a checkpoint publication on six reports in a row. | `entries.publication_due`, `entries.checkpoint_age_us`, `entries.roll_due`, `entries.roll_active` | Observation. `entries.roll_active` true: a planned same-host restart runs; watch it as [RB-handoff](RB-handoff.md#step-3-watch-the-exit) does. `entries.roll_due` true: an owner with no capture policy publishes only through a planned same-host restart, so the due publication sets the roll due (`stepped` in `host/duties.rs`) and waits for that roll's conditions: read the deploy guide's `handoff-due` row, its handoff and standby-capacity diagnosis ([RB-route-deploy](RB-route-deploy.md)). Both false: read `entries.store.unavailable`, `entries.store.unknown`, `entries.store.refused` and `entries.captures.refused` over the same reports. A store counter rises: a store outage holds the publication: [RB-store-degraded](RB-store-degraded.md). The store counters stay flat and `entries.captures.refused` rises: the owner's capture refuses its stages with the store healthy, and a stage refused for memory sets no roll due (`stepped`); no procedure of this tree repairs it, so record the counters and escalate to `{escalation_owner}`, not to the store's owner. Neither rises: record the entry and escalate to `{escalation_owner}`. |
| `owner-attach-ended` | ticket | A shard record names an owner whose latest attach entry on the active volume reads ended or gone, whatever ended it. | `zones.owners_ended`, a count that names no shard. Naming the counted shards needs each shard record's owner and active volume and, on that volume's record, the owner's latest attach entry: the counted shards are those where it reads ended or gone ([reading a store record](README.md#reading-a-store-record)). The decoder of those records is `TBD - BLOCKS EXECUTION`, and the parked owner publishes no status, so until the decoder exists this row does not name its shards | Observation, whichever write named the owner: the records read the same after a planned transfer and after a takeover, so these reads do not show which it was. The owner's restart refuses `Local::Ended` and parks, and `need-fresh` fires beside this row while `E` is above 0 and no live standby with an enrolled pair is named (the section below). During a handoff the operator is running: [RB-handoff](RB-handoff.md#a-transfer-to-an-ended-target). Until the decoder exists, stop at the count: record it with the `need-fresh` rows beside it, and escalate to `{escalation_owner}` while it stays above 0. |

### Step G1: Read the alarm's series

- **Effect:** READ-ONLY
- **Precondition:** an entry point fired.
- **Target proof:** the series the alarm names.
- **Action:** read the field in the table's "Read first" column
  ([reading a host report](README.md#reading-a-host-report),
  [reading the reconciler status](README.md#reading-the-reconciler-status)).
- **Expected invariant:** the field reads the value the row's condition names.
- **Timeout:** none.
- **Deviation:** the field no longer reads it: record it.
- **Retry or reconcile:** read the next report.
- **Rollback or roll-forward:** none.
- **Evidence:** the field and the record's sequence.

### Step G2: Open the procedure

- **Effect:** READ-ONLY
- **Precondition:** step G1.
- **Target proof:** the table's row of the alarm.
- **Action:** open the procedure the row names.
- **Expected invariant:** every action is that procedure's.
- **Timeout:** none.
- **Deviation:** the row reads "Observation": record the reading and escalate as it says.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** the procedure opened.

## Reading `owner-attach-ended` beside `need-fresh`

The named owner of a shard whose attach of the active volume ended cannot restart: its restart refuses
`Local::Ended`, and it parks and publishes no status. A planned transfer can commit to a target whose attach just
ended, and a takeover leaves the same record: `transferred` and `taken_over` in `failover/flip.rs` both name the
new owner, raise `E` by one and clear the standby. So the shard and volume records do not show which write named
an owner whose attach has ended, and this guide routes the row by the state alone. In either case a third host
recovers the shard through a fresh attach and takeover; its cost is the whole host's health bit
([RB-handoff](RB-handoff.md#a-transfer-to-an-ended-target)). No row names the parked owner. `owner-attach-ended`
fires for its shard, and `need-fresh` fires beside it while `E` is above 0 and the record names no live standby,
or names one whose live attach of the active volume holds no enrolled pair, since `need_of`
(`failover/zone_loop/plan.rs`, which wraps `need_of` of `failover/standbys.rs`) counts an owner whose attach is not
live as lost, and a named standby whose live attach holds no enrolled pair as lost too. With a live named standby
whose pair is enrolled `need_of` returns no need, and only
`owner-attach-ended` fires. At `E = 0` it returns no need either: a
newly flipped record whose owner's attach ended before its fresh acquisition raised `E` counts in
`owner-attach-ended`, its row reads `Initial`, and no `need-fresh` fires for it. This guide's reads name no
recovery for that shard: escalate to `{escalation_owner}` with the count and the `Initial` rows.

## An owner entry that reads `entries.metadata` `unsupported`

No row reads this label or `foreign-format`. `load-refused` reads `entries.load_refusal`, which an owner's entry
carries only beside `entries.metadata` `unloadable` (`Owner::report_entry_at` in `net/owner.rs`). An entry that reads
`unsupported` refused its volume's root blocks: a root's version differs from this build's and its crc does not
check, the mark a damaged version field leaves, or a whole root of another version stands beside a valid root of this
one. On an `nvme` or `hdd` device whose metadata area is admitted as sealed blocks, a root of another version or
recorded layout whose crc fails is a torn write, reads as an invalid root and holds no attach (the sealed items of
[RB-blocker](RB-blocker.md#a-volume-whose-stored-format-this-build-refuses) state the rule), so there `unsupported`
names a block of another version whose crc checks; a root whose 512-byte sectors carry the write identities of two writes reads as an invalid root there as well, whatever its crc reads. On such an area a warm attach judges a root of a longer unit on the 4096 bytes of its one read,
where its crc fails, so that root reads invalid and raises neither `unsupported` nor `foreign-format`
([RB-blocker](RB-blocker.md#a-volume-whose-stored-format-this-build-refuses)). The host holds
the volume without formatting it. The shard counts in `shard-blocked` while the entry reads
`entries.phase` held, and that row names its procedure directly: open
[RB-blocker](RB-blocker.md#step-1-find-the-blocked-shard) at step 1 for the shard (index id
`RB-unsupported-volume`); its steps 2 and 3 read the owner the shard record names and send the entry to
[the section on a refused stored format](RB-blocker.md#a-volume-whose-stored-format-this-build-refuses). An
entry that reads `unsupported` in another phase classes the shard `recovering` or `withdrawn` and fires no row;
open RB-blocker at step 1 the same way.

An entry that reads `entries.metadata` `foreign-format` holds a volume whose whole root another root encoding
version wrote, with no valid root of this build's version beside it. Every attach probes both root slots before any
other read, a restart or takeover whose shard record names a checkpoint included (the root gate that section of
RB-blocker describes), so the entry reads the same label cold and warm, its bring-up parks with a retirement
request, and neither `unsupported` nor `load-refused` arises for it. The one exception is the root of a longer
unit on a sealed area that the paragraph above names: a cold attach reads it whole and refuses, and a warm attach
reads it as invalid. Open RB-blocker at step 1 for the shard the
same way; the section's step M3 serves the request through [RB-retirement](RB-retirement.md).

A warm attach over a root pair that shows no format goes on to its load: a root whose version field is damaged, or
a root block that is invalid or unreadable. On a volume of another root encoding version in that state the load of a
checkpoint with a data unit ends `entries.metadata` `unloadable` with `entries.load_refusal` `stale-write`, so
`load-refused` fires for it. For that label on a volume last served by a build whose `recovery block` version
differs from the present build's, or cannot be read, open RB-blocker at step 1 for the shard the same way; its
step 3 sends the entry to step M1, which tells such a volume from a stale write on a slot of a volume of the
present build's format, which stays this guide's observation.
