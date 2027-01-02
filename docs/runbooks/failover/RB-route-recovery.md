# RB-route-recovery: investigation guide for the recovery route

| Row | Content |
| --- | --- |
| Owner | `{runbook_owner}` |
| Revision | 144 |
| Status | DRAFT |
| Outcome | The operator knows what the recovery alarm means and has opened the procedure its row names, or has recorded an observation. |
| Applies to / excludes | Every alarm row whose `route` is `recovery` and whose `runbook` is this guide. The rows `hold-no-holder`, `hold-no-holder-serving`, `suffix-only`, `recovery-stuck`, `shard-blocked`, `shard-recovering`, `fresh-refused`, `owner-stalled`, `owner-ended-fault`, `metadata-unsupported`, `first-format-held`, `record-uncompletable`, `replacement-held` and `volume-unnamed` name their procedures directly. An owner entry that reads `entries.metadata` `unsupported`, `foreign-format`, `format-mismatch` or `slot-unreadable` fires no row of this guide; [the section below](#an-owner-entry-that-reads-entriesmetadata-unsupported) routes it. An owner entry that reads `other-device` or `blank-device` fires `device-refused` where it is parked and refused; [its section below](#an-owner-entry-that-reads-entriesmetadata-other-device-or-blank-device) routes it, with the ticket or read by hand. An owner entry with `entries.metadata` `unloadable` that RB-blocker's step 3 sends to the row `load-refused` enters at that row. |
| Entry conditions | A recovery alarm fired, or a host report read by hand shows an owner entry with `entries.metadata` `unsupported`, `foreign-format`, `format-mismatch`, `slot-unreadable`, `other-device` or `blank-device`, or RB-blocker's step 3 sent an owner entry with `entries.metadata` `unloadable` to this guide's row for a refused load. |
| Global abort | A step would act: every action is a step of the procedure the table names. |
| Required access | `{report_viewer}`; `{state_dir}`; `{store_read_role}`; `{evidence_store}`, with a search by key, whose answer and the answer of each read of a record give the record with its version as it stood at one moment between the request and the answer, with every write the store took ahead of that moment, answered or not, and the three writes step C1's records rest on: a write that creates a record only where none stands under its key, a write that adds an item to a record and changes no other item of it, and a write that changes a record only where the condition its writer states on the record holds, a condition on what the record holds at the write, on the record's version or on both. A record's version is a value that each read of the record returns and that each write to the record changes to a value the record has not held, so a write under the version of a read changes the record only where no write has reached it behind that read; a comparison of what the record holds with what that read held does not show that, since a write can return an item to what it was. Each write to a C1 record that stands, the record step C1 keeps under an entry's key, names the record's claim, its handler and its time. Under such a key the store refuses a write that names no claim as it refuses one that names another claim than the record under the key holds, and it refuses a write where no record stands under the key and the write is not the one that creates a record, each with a refusal apart from that of an unmet condition. Where the operator file does not state the search, each of the three writes, the version and those refusals as this row names them, a file that states the three writes and no version included, step C1 keeps no C1 record and each execution escalates on its own. The host reads of step C1 (the refusing host's architecture and the preflight's three reads) and their access: `TBD - BLOCKS EXECUTION`. The deployment's records of the retained state's writers, which step C1's escalation reads, and their access: `TBD - BLOCKS EXECUTION`. The read of the held bring-up's line and of its join to the refusing owner's run, which [the section on a warm load refused unrestorable](#a-warm-load-refused-unrestorable) names: `TBD - BLOCKS EXECUTION`. The read of the retained report that the firing of a `load-refused` or `load-refused-clock` alarm names by writer host, writer boot and sequence, which step G1 takes, and its access: `TBD - BLOCKS EXECUTION`. The same read for the firing of a `capture-side-list` alarm, and the read of the capture policy that the firing owner's tenure served under (its side-list entries and extent words, `n_max`, `slot_bound`, and whether its storage carries a sequence arena), each with its access: `TBD - BLOCKS EXECUTION`. The decoder `kestrike-record`, for each store record that this guide decodes: built from `main`'s head and put on `PATH` as [reading a store record](README.md#reading-a-store-record) states, on a host that holds the native SPDK install the crate links. A host with no such install runs a copy of that build where it holds the shared libraries that section names; on a host that lacks one the read stops, as that section states. |
| Decision authority | `{oncall}` |
| Highest effect and overlays | READ-ONLY |
| Execution ownership | `{oncall}` |
| Verification | The procedure the table names is open, or the observation is recorded. |
| Escalation | `{escalation_owner}`; `{escalation_provider}` as well for the row `retention-damage` across two tenures in a row; for an escalation of step C1 that returns no reference at either send: `TBD - BLOCKS EXECUTION` |
| Entry points | `replacement-exhausted`, `replacement-refused` (page); `device-refused`, `load-refused`, `load-refused-clock`, `retention-damage`, `absent-pair`, `chain-at-cap`, `first-hit-slow`, `suffix-backlog-full`, `suffix-flush-lag`, `replacement-issued`, `checkpoint-stale`, `publication-stuck`, `capture-side-list`, `owner-attach-ended` (ticket); an owner entry that reads `entries.metadata` `unsupported`, `foreign-format`, `format-mismatch` or `slot-unreadable` on a host report, which no row of this guide reads (an observation with no alarm of this guide; `metadata-unsupported` tickets `unsupported` in phase `recovering` or `withdrawn` and names RB-blocker); one that reads `other-device` or `blank-device`, with the ticket `device-refused` or read by hand, at [their section](#an-owner-entry-that-reads-entriesmetadata-other-device-or-blank-device); an owner entry with `entries.metadata` `unloadable` that RB-blocker's step 3 sends to the row `load-refused` (a handoff from RB-blocker). |
| Evidence | The alarm record and the fields read, in `{evidence_store}`. |

An alarm confers no authority. A page never licenses a takeover, a replacement, a retirement or a hold release.

An owner entry whose `entries.load_cause` reads `clock`, reached by the `load-refused-clock` row, by the
`load-refused` row or by RB-blocker's step 3, goes to
[the section on a warm load refused unrestorable](#a-warm-load-refused-unrestorable) and its step C1 before the
escalation; so does an `unrestorable` entry whose `entries.load_cause` is absent or cannot be read, with the cause
recorded as unread.

## Decision table

| Alarm | Severity | Means | Read first | Procedure |
| --- | --- | --- | --- | --- |
| `replacement-exhausted` | page | A shard at the last generation a replacement can activate has lost its disk (`ShardState::ReplacementExhausted`): its active volume reads lost, or, for a shard of single reach, its tenure's bound instance reads terminated or its owner on a live host is parked and refused on a device that is not the recorded one, where no volume reads lost and `volume-lost` does not fire beside this row. Where volume and instance both read sound, read the owner's entry in its host's report ([its section](#an-owner-entry-that-reads-entriesmetadata-other-device-or-blank-device)). | the shard row's `state` (`ReplacementExhausted`); where the count is above 0 and no row reads so, take the shard from an earlier or later document whose row does. `zones.budgets.generation` is the zone's highest generation: it names no shard, and `status.json` prints it as `part.budgets.generation`, `used` of `limit` ([reading the reconciler status](README.md#reading-the-reconciler-status)), so step X1 of the procedure takes the shard's generation from the decoded shard record's `generation:` line alone, and records it as not confirmed where that record cannot be read or decoded | [RB-correlated-hold](RB-correlated-hold.md#an-exhausted-generation) |
| `replacement-issued` | ticket | The evaluator read an issued replacement receipt in the zone's count (`zones.receipts.issued`) on 90 accepted statuses in a row. The run holds the statuses the evaluator accepted: a status that did not reach it is no part of the run, and a status whose store read was incomplete (`zones.flags.store` false) and that counts none leaves the run as it stands, so a tick that counted none can lie inside the run. The row asks a count and no length of time. At the default tick of 10 s the run spans 900 s or more where the tick ahead of its first status is counted in: at that exact pace the 90th status stands 890 s behind the first, and a status that did not arrive makes the run longer. The count is assumed from the default `create_settle_us` (300 s) plus the default `create_backoff_max_us` (600 s), since the catalog counts statuses and each zone sets its own times. A healthy loop leaves a receipt `Issued` for one create and its answer, or, where the answer is lost or the provider refuses the layout, for `create_settle_us` to the next call of the attempt and, behind an empty settling read, `create_settle_us` more to the confirming read, which is 600 s at the default times, 60 statuses, beside the ticks on which its step waits for a call or a write; between two attempts the receipt reads `Open`, which ends the run. The count leaves out a receipt that a correlated hold keeps: a held receipt counts under `held` alone, whatever its phase, so the row fires on no receipt that a hold keeps `Issued`. The count is the zone's and names no shard, so it can stand through the window while several shards replace one behind the other. | `zones.receipts.issued`, a count that names no shard and that `status.json` prints as `part.receipts.issued`, beside `part.receipts.held`, the count of the held receipts of every phase ([reading the reconciler status](README.md#reading-the-reconciler-status)): record both counts with the document's `tick` and `status_schema`. A document below format 13 prints no `status_schema`: read the schema of its run as [the reconciler guide](../../agents/reconciler.md#the-sealed-statuss-schema) states, and where it stays unread, record it as unread. What this row says of a held receipt holds for a count read under schema 11 or a later one. Under an earlier schema or an unread one a held `Issued` receipt can stand in the count: there leave no receipt out for its `held:` line, and take a counted receipt whose `held:` line reads `true` to [RB-correlated-hold](RB-correlated-hold.md), the procedure of `replacement-held`. The count takes the receipt of a shard that the document lists under `shards`, on a tick that read the shard's records, where the receipt's generation is above its shard record's (`Builder::shard` in `failover/report/status/build.rs`). A row of `shards` whose `state` reads `Replacing` with `phase` `Issued` names a counted receipt that no hold keeps, and a row that reads `ReplacementHeld` names a held receipt of any phase or none; a receipt behind a `RetirementRequested` row, one over a shard record of single reach whose `judged:` line does not read as that record does, and an unheld one whose shard's active volume reads available with no flip awaited (`resumes` in `failover/zone_loop/plan.rs`) show in no such row. Naming every counted shard so needs the receipt and the shard record of each listed shard ([reading a store record](README.md#reading-a-store-record)): read `replacement#<shard>` and `shard#<shard>`, leave out a receipt whose `generation:` is at or below its shard record's and, for a count read under schema 11 or a later one, one whose `held:` line reads `true`, neither of which that count takes, and read each receipt that is left twice, the row's 90 ticks apart, with its `attempt:`, `phase:` and `held:` lines | Observation where every counted receipt reads another attempt or another phase on the second read: each moved inside the window, and the run stood on several receipts one behind the other. Another attempt says that the earlier one ended: its create was refused for good, its empty settling read was confirmed, or its volume was recorded and then retired with an abandon. `created` says that the receipt recorded its volume. Neither says that the shard is replaced: its shard record says so once its `generation:` reads the receipt's. A receipt whose `held:` line reads `false` on the first read and `true` on the second was latched held behind the status that counted it: a correlated hold keeps it, it has failed no settlement and, under schema 11 or a later one, it leaves this count, its row is `replacement-held`, which pages, and its procedure is [RB-correlated-hold](RB-correlated-hold.md). A receipt that reads `issued` at one attempt on both reads with `held: false` has not settled: every answer to its create was lost, its settling read fails or lists more than one volume, the loop restarted between its two empty settling reads, which begins the pair again, or its step sent no call, as while the survey does not confirm the volume's loss. For that receipt, list the zone's volumes under the receipt's `token:` as [RB-orphan-cleanup step 1](RB-orphan-cleanup.md#step-1-list-the-zones-cache-volumes-by-token) lists them. With a volume under the token: the stop at an `Issued` receipt in [RB-orphan-cleanup step 2](RB-orphan-cleanup.md#step-2-prove-the-target-by-the-stores-records). With none, that procedure has no candidate: record the receipt, the shard record and the listing and escalate to `{escalation_owner}`. In both cases, [RB-control-plane](RB-control-plane.md) where the reconciler's unit restarted inside the window. A receipt beside a shard record of single reach sends no create and waits on a listed disk: [RB-correlated-hold step L1](RB-correlated-hold.md#step-l1-watch-the-replacement-on-a-listed-disk). |
| `load-refused` | ticket | The warm load ended unloadable with the refusal the label names. A bring-up that holds on the refusal can offer one final status before its process ends, and the host agent seals its entry in each report while its latch stands (`held_load_status` builds it), but for one that [leaves it out](README.md#an-entry-that-a-report-leaves-out), so a missing entry shows nothing: the entry stands at the tenure the incarnation acquired, by a restart's acknowledged bump or by a standby's acknowledged takeover write, for which `entries.recovery.kind` reads `takeover`, `entries.tenure` `(g, 2E)`, and reads `entries.phase` held, `entries.ended` `held`, `entries.served` 0 and, where the load's stage recorded one, the account `entries.retention`. A bring-up held on a load that ended `collided` or `metadata-failed` behind its stage's account can offer a final status too if this build accepts its held-load entry: its entry reads that `entries.metadata`, a null `entries.load_refusal` and `entries.load_cause` and the account, so this row and `load-refused-clock` fire on no such entry, and `retention-damage` fires on it where the account names a first damage ([RB-blocker](RB-blocker.md#a-volume-whose-stored-format-this-build-refuses) states what reads that entry). Behind a committed clear of the cold fallback, a bootstrap that an incarnation reaches over the cleared record is cold ([RB-blocker](RB-blocker.md#the-cold-fallback-behind-an-unloadable-warm-load)). Such a refusal hands over no held final status where its clear commits, since the bring-up takes the fallback's verdict ahead of the hand-over; where the fallback establishes that the clear did not commit, the held final status comes back with the bring-up's result for the supervisor's hand-over, and an unanswered write, a log write that failed behind the commit and a regression put none out. The entry of an incarnation that opens cold behind the drop, at a higher `E` of the dropping tenure's generation and owner, reads the dropped load's `entries.load_refusal` and `entries.load_cause` beside `entries.metadata` `open` until the record is retired or replaced, and this row fires on a sealed report that carries that entry: the start that follows the acknowledgment of an entry a sealed report carried retires the record, and a later recorded drop replaces it ([RB-blocker](RB-blocker.md#the-cold-fallback-behind-an-unloadable-warm-load)). That holds for an incarnation that was handed the recovery status of the one that cleared the checkpoint, where that status recorded the drop: a clear whose write went unanswered records none. An incarnation that starts as a process of its own is handed none on this tree: its entry reads `entries.metadata` `open` with no `entries.retention` and neither of the two fields, this row does not fire for it, and a rollout gate can halt its restart `load-damage` from that entry where the restart's own host reports it at the renewed tenure, the shard record named a checkpoint at the action's admission and no reason graded ahead of it stands ([RB-wave](RB-wave.md) step 5; [RB-activation](RB-activation.md#step-9-serving-duties-hold-a-capture-policy-a-roll-cap-and-the-request-intake) step 9 holds the carrier of the status as its sixth condition). When the matching owner entry in a fresh report decides the class, a held load's shard reads class `blocked`, and a cold successor that serves without a hold or serving refusal reads `served` while this row fires on its entry; when the survey returns `Initial` at `E = 0` the class reads `fresh`, since the survey's state decides the class before the owner's entry does (ONE-CLASSIFICATION in `failover/report/status/build.rs`). | `entries.load_refusal`, `entries.load_cause`, `entries.metadata` | Observation; escalate to `{escalation_owner}` with the label where it is read, and with the words that the label is unread where it is not. While the load stays held, read the shard record, the shard's row and the owner's entry again at each `{held_owner_review}` and add each reading to the escalation, until the owner that the shard record names passes [the serving check](README.md#the-serving-check) behind that read of the record, or `{escalation_owner}` ends the reading; a report with no entry ends nothing, and neither does one entry in another phase. A route below by a label is taken from an entry whose label is read: the firing entry of an alarm whose firing names the three values of step G1, the label among them, or the entry RB-blocker's step 3 sent here, whose label the step that read the entry recorded: RB-blocker's step 2, with the report that carries the entry and its writer host, writer boot and sequence, or another step that routed the entry by step 3 with no step 2 of RB-blocker, its step M1 or a step of another guide, with no such report. The reference firing of this row names the three values: the field `entries.load_refusal`, the label read there, and the writer host, writer boot and sequence of the report that raised it (`Fired` of the reference evaluator in `failover/report/alarm_tests/mod.rs`); what a deployed pager shows is unconfirmed. Step G1's read of that report is `TBD - BLOCKS EXECUTION`, so the label is the one field of the firing entry such an alarm gives. It gives no `entries.metadata`: the entry of an incarnation that opens cold behind the drop reads the dropped load's label beside `open`, as the Means cell states, and RB-blocker takes a `stale-write` entry that reads `entries.metadata` `unloadable`. So such an alarm that names `stale-write` does not take the route below to RB-blocker: it stays this observation; escalate with the label and with the words that `entries.metadata` is unread. A `load-refused` alarm whose firing does not name all three values is uncorrelated and takes no route by a label: whatever label its firing entry holds, `stale-write` on a volume last served by another build included, the alarm goes to step C1's branch for an uncorrelated alarm, as step G2 states. `stale-write` on a volume last served by a build that writes another root version on the volume's area, or by one whose version there is unread: [the section below](#an-owner-entry-that-reads-entriesmetadata-unsupported), which opens RB-blocker at step 1. `unreadable` on such a volume stays this observation: escalate with the label and with the `build.digest` of the present build and of the build that last served the volume, read as [RB-blocker](RB-blocker.md#step-m1-recognise-the-refusal) step M1 reads it for `stale-write`. Each build's recovery-block version belongs in the escalation where it can be read: a lab build of the owner's program prints the range of versions it may write, to a user who may read and execute that executable, in the row `family=RecoveryBlock` of its word `kestrike-owner format-set`, each bound a decimal number; the two reads that bind an owner's entry to the set its build's program printed, the read that binds a serving owner's incarnation to its executable's digest and, outside a lab build, the read of a serving build's format set, and the read that shows that no later tenure served the volume ahead of the refusal, read `TBD - BLOCKS EXECUTION` ([RB-blocker](RB-blocker.md#step-m1-recognise-the-refusal) step M1, which also states that a report's `build.digest` names the process that sealed the report and is the owner's only behind a check that it equals the bound owner's digest, and that a set's row counts for the build that last served the volume only where that evidence binds the owner's incarnation to an executable digest, the set's `executable-sha256` line states the same digest and its capture is shown unchanged from the run through both reads and the evidence copy, and that the report's `serving` entry names the last observed serving tenure), so until all three can be read say that the versions are unread. A recorded suffix longer than the present build's delta region reads `unreadable` at each warm load whose slot verdict refuses nothing, as the section below states. `other-encoding`: a suffix block at or above the certified end verifies under the encoding of the other block-write verdict; a device verdict that changed between attaches is one cause of such a block, and the check reads no earlier verdict ([RB-blocker](RB-blocker.md#a-volume-whose-stored-format-this-build-refuses)); escalate to `{escalation_owner}` with the label. `unrestorable`: [the section on a warm load refused unrestorable](#a-warm-load-refused-unrestorable), and its step C1 where `entries.load_cause` reads `clock` or is absent or cannot be read, before the escalation. `memory` with `entries.load_cause` `limit`: the warm plan passed the engine budget and the volume attached over the cold plan ([RB-blocker](RB-blocker.md#a-warm-plan-that-the-engine-budget-cannot-hold)); a label of its own goes in with the report's next change of form. |
| `load-refused-clock` | ticket | The warm load ended unloadable on the recovery clock: `entries.load_cause` reads `clock`, the cause the warm stage records for the clock's refused verdict and the warm install for a pair the clock withholds. The row's condition reads that cause alone and no `entries.load_refusal`. The row reads the entry that `load-refused` reads and fires at its own onset on the entry's series (writer host, shard, volume): on a fresh series a held clock refusal fires both rows once, and behind a `load-refused` that already stands on the series for an earlier refusal it fires this row alone, so either ticket can arrive without the other; where both rows already stand on the series, a later clock refusal fires neither. A load that an earlier check refused keeps that check's label and cause under a trusted clock and an untrusted one and never fires this row: it fires `load-refused` at that row's own onset on the series, and neither of the two rows behind a `load-refused` that already stands there. The row `retention-damage` fires once for the tenure where the load's account names a first damage, behind a standing `load-refused` as well. The entry names the deciding cause and, beside it at `entries.clock_class`, the class of the clock's reason, one of `missing-input`, `writer-order`, `contract` and `other`, and no sub-reason. | `entries.load_cause`, `entries.clock_class`, `entries.load_refusal`, `entries.tenure`, `entries.metadata` | Observation: [the section on a warm load refused unrestorable](#a-warm-load-refused-unrestorable) and its step C1 before the escalation to `{escalation_owner}`. Where `entries.clock_class` is read, step C1 reads first what the class names: under `missing-input` the probe's reads 1 and 2; under `writer-order` the host's architecture; under `contract` read 3's width against the contract's maximum uncertainty, and the contract the owner's configuration holds; under `other` reads 2 and 3, and the writers of the retained state whatever those reads show. |
| `absent-pair` | ticket | An owner's publication stored no portable expiry pair for a cause of the clock, and `entries.absent_pairs` rose by one for it. The causes are a reading its provider reported untrusted, a reading wider than the clock contract's maximum uncertainty, an earliest bound of zero, a failed monotonic sample and a deadline that overflows (`absent_pairs` in `failover/report/observed.rs`). Its object is served by its monotonic deadline and a later warm load omits it, so each object the count names starts cold at the tenure's next restart. A publication whose own live deadline had passed at the sample stores no pair either and adds nothing to the field. The row fires on a rise of the count, and step G1's Deviation states how a tenure's first reading and a count that stands still read. The count names publications and no length of time: an owner that publishes nothing while its reader reads untrusted shows no rise, and a rise on each report while the owner publishes is the standing state of a host whose reader trusts no reading. The bound of one rise is derived: the first count already states a loss at the next restart, and no rate of such publications is measured on a host that runs the clock daemon. | `entries.absent_pairs` across reports of the tenure (`entries.tenure`); then, on the owner's host, the clock checks of [RB-activation step 12](RB-activation.md#step-12-a-warm-restart-reads-a-trusted-clock), on AArch64 check 12.12: the daemon executable's digest, its record and its two units | Observation; escalate to `{escalation_owner}` with the counts and what the checks read. The row keeps no object: read the tenure's next restart as a cold start for each object it counts ([the section on a warm load refused unrestorable](#a-warm-load-refused-unrestorable)). |
| `retention-damage` | ticket | The warm load's account names a first damage of the checkpoint slot, at its commit or when it ended after its stage (once per tenure). The final entry of a bring-up held on a load that ended `collided` or `metadata-failed` carries the account and no `entries.load_refusal`: this row fires on it where the account names a first damage, and `load-refused` fires on no such entry. | `entries.retention`, with the fields of the same entry that the final held-load form asks (the Target proof of [RB-hold-device step D1](RB-hold-device.md#step-d1-read-the-hold)), which tell which load was held, and how many entries it installed where the report holds a count; across two tenures in a row of one shard and volume, also `entries.captures.abandoned` on the earlier tenure's last report | Observation; escalate to `{escalation_owner}` with each count and with the writer host, writer boot and sequence of the report it was read from. The retention counts are the firing entry's only where the alarm's firing names that report and they were read from its entry of the alarm's shard and volume. A later report is a separate observation: record it apart. Where the firing names no report, or that report or its entry is not read, record the alarm record, that fact, and the firing entry's counts as unread. Write the counts as the account gives them, with no loss of objects derived from them: "warm load committed; installed 41 entries; 1 checkpoint unit failed; conversion omissions 0; distinct eligible cache objects lost: unknown", and for a load that refused, "refused, no install committed". For an entry that reads `collided` or `metadata-failed`, record the label and the held form as two facts. Where `entries.retention.installed` is above 0, write the load as committed, with that count; at 0, write that zero entries were installed; at null, write that the count is unknown. Write "no install committed" only where other evidence shows that the load ended ahead of its commit. Where the row fires for two tenures in a row of one shard and volume, each with `unread_units` above 0, and the earlier tenure's last report reads `entries.captures.abandoned` at 2 or more, the volume can be one that takes no checkpoint write, where each tenure loses the same data unit, its passes end abandoned at their unit writes, and it ends with a rerun ahead of its Publish. The counts show that much and no more: they name neither the unit nor what ended a pass, which the store can account for as well, as step P1 reads it ([RB-blocker](RB-blocker.md#a-warm-load-held-on-a-unit-or-block-the-device-cannot-read), the item on a lost data unit). Escalate to `{escalation_provider}` with the volume, whatever `entries.read_defects` reads, and put both tenures' entries into this row's escalation. |
| `chain-at-cap` | ticket | The last accepted shard record retains `MAX_CHAIN` (4) ancestry suffixes. | `entries.pressure.ancestry` across reports of the tenure, with `entries.publication_due`, `entries.suffix.blocks`, `entries.checkpoint_age_us`, `entries.captures.refused`, `entries.store.unavailable`, `entries.store.unknown`, `entries.store.refused` and `entries.roll_due` | Observation. A checkpoint publication drops each leading suffix that ends at or below its cut (`publish` in `storage/checkpoint.rs`), so a publication can shorten the chain. A full chain refuses the suffix reservation of the next tenure (`settle` in `host/duties.rs`). A tenure with a capture policy then keeps its log closed and owes the Publish that reopens it: its entry reads `entries.publication_due` true beside `entries.suffix.blocks` unavailable, it serves hits and refuses every FILL and INVALIDATE of the shard until that Publish commits, and `publication-stuck` fires when the state lasts six reports. The row fires once a run, on the sixth accepted report in a row whose entry reads the publication due, and a run reads no tenure: where an earlier tenure's reports of the writer host for the shard and the volume read the publication due up to this tenure's first with no break, and the row fired on them, it fires nothing more for this tenure's state (`run` of the reference evaluator in `failover/report/alarm_tests/mod.rs`). An owner with no capture policy cannot publish: the refusal stops its open, its entry reads `entries.publication_due` unavailable, and this row alone reports it. A tenure whose log is open raises the field from the log's own capacity (`publication_due` in `storage/recovery/suffix.rs`), from the log's pace toward its capacity or its bound, or from a warm load that holds its fills or that left units out, as the `checkpoint-stale` row below lists, and not from the chain's length, so no row reports a chain that stays at its cap under an open log. The reading of the log's pace is the capture start's reading of the log ahead of its capacity or its bound, and it raises the field only while a spare checkpoint slot stands. Compare the gauge and the other fields across reports of the tenure; one full sample does not show a stall. While the gauge stays full across reports: where `entries.publication_due` reads true, read the `publication-stuck` row, which fires when that lasts six reports and finds what holds the Publish; where it reads false or unavailable, escalate to `{escalation_owner}`. On a run that already fired the row fires nothing more, also where the run goes on into a later tenure, so read that row where the field reads true whether or not a ticket of it names this tenure. |
| `first-hit-slow` | ticket | The first complete read at live came more than 30 s after the tenure's attach (assumed number, once per tenure). On a shard of single reach (a `reach:` line of `instance` or `attached` in the shard record), a tenure above generation 1 whose shard record held no label at its open waits 20 s of its own clock behind its fencing boundary, ahead of its first device command and its first answer (`GENERATION_WAIT_US`). The 20 s count in this row's 30 s and are no fault: such a tenure fires the row where the rest of its attach and its first hit take more than 10 s. The report holds no field of the wait. The row also fires for a healthy tenure that nobody read in its first 30 s: `first_hit_us` holds the wait for a client's first read that hits, so a roll in a quiet hour fires it for each such tenure. | `entries.times`: `live_us` beside `first_hit_us` | Observation. `live_us` under 30 s: the recovery was not slow, and the first read came late or took long; record both and close. |
| `suffix-backlog-full` | ticket | The tenure's suffix blocks not yet durable reach the queue's bound: their delta writes to the device lag (a store outage refuses appends before the queue instead). | `entries.suffix.blocks`, `entries.suffix.flush_lag_us` | Observation. Compare the gauges across reports of this tenure; one full sample does not show a stall. A shard row that reads `VolumeImpaired`: [RB-hold-device](RB-hold-device.md#an-impaired-volume). Escalate to `{escalation_owner}` while the gauge stays full. |
| `suffix-flush-lag` | ticket | The oldest suffix block of the tenure that is not yet durable took its first record more than 60 s ago (assumed number, once per tenure). `entries.suffix.flush_lag_us` counts on the clock the suffix log's appends read, from the first record appended to the oldest block that is not yet durable, the open block included, and counts from the next block's first record once that block is durable (`backlog` in `storage/recovery/suffix.rs`). It reads 0 while no block holds a record that waits, so a tenure that appends nothing reads 0 however long it serves, and null where the tenure has no open log, where the entry's one try of the capture lock finds it held or the volume finalizing, and where the log's clock gives no sample at or behind the oldest block's first record. The number is a working value: the report carries no stall limit of the suffix log, and the log's own bound, behind which it refuses an append, stands at 2^40 ns, about 1,100 s (`oldest_ns` of `SUFFIX` in `host/plan.rs`). No measured span of a block's write stands behind it. The volume takes a block for writing only while the tenure's serving window admits a checkpoint-unit command and no other command holds the journal cell (`stage_delta` in `storage/volume/checkpoint.rs`), so the lag grows while the window stays closed, while the device holds or fails the block's write and while the cell stays taken. On a rotating disk a sealed block also waits up to 215 ms for the further blocks of its write command (`suffix_wait_ns`). The row fires once for the tenure, on the first report whose lag stands above the number: a later lag of the same tenure raises nothing more. The lag is rounded down to microseconds and read when the entry is built, so it gives no exact stall verdict. | `entries.suffix.flush_lag_us` and `entries.suffix.blocks` across reports of the tenure, with `entries.tenure`, `entries.serving`, `entries.refusal` and `entries.report_age_us` | Observation. `entries.refusal` reads a label beside the lag: the tenure's read gate refuses, as it does while the serving window is closed, and under a closed window no block is taken for writing; the device guide's row `owner-report-stale` pages where the Report's age passes its bound ([RB-route-device](RB-route-device.md#a-serving-owner-whose-report-has-aged-past-the-bound)), so read that page first. `entries.serving` reads another state than `serving` beside the lag: such a tenure takes no block for writing and the page's filter leaves it out, so the rows that fired on that state lead. A lag that reads lower on a later report of the tenure shows a block written: record both readings. `entries.suffix.blocks` at the queue's bound beside it: the `suffix-backlog-full` row above. A shard row that reads `VolumeImpaired`: [RB-hold-device](RB-hold-device.md#an-impaired-volume). A lag that only grows beside `entries.suffix.blocks` under its bound and an owner that serves: the journal's one command place stays taken, by a write of the metadata area or by the read-back of a checkpoint unit that the volume has not answered, and no field says which. The owner waits by design, since an open write may still land. It answers its GETs, and it takes PUTs while its log has room. Where one write stays open for good it then refuses each PUT by name (`ObjectPressure`, or `StoragePressure` where the open write is a checkpoint unit), leaves INVALIDATEs unanswered, starts no roll and does not exit. Read the volume first: EC2's status of it and the shard's row ([RB-hold-device](RB-hold-device.md#an-impaired-volume)). While the volume itself is stalled a restart does not help, since the next start and a standby meet the same volume. Restart the owner only where the volume answers its other commands and the lag still grows. Where a write stays open, that restart is a stop with one write open: the teardown waits 30 s at the most and ends with the owner kept, and the start behind it loads warm. Up to 15 of those seconds wait for the journal block, which holds acknowledged records, and the rest for the owner's other open commands. The operator changes no flush interval. Escalate to `{escalation_owner}` with the fields read while the lag stays above the number. |
| `publication-stuck` | ticket | The tenure owes a checkpoint publication on six reports in a row: its suffix asks for one, the capture start's reading of the log ahead found one due from the log's pace (`publish_ahead` in `host/duties_capture.rs`), its suffix reservation was refused and its log stays closed until one commits, its warm load lost a data unit that the device could not read and its restored entries answer `Contended` until the Publish that names another slot commits ([RB-blocker](RB-blocker.md#a-warm-load-held-on-a-unit-or-block-the-device-cannot-read)), its warm load holds its fills past the log's open until that Publish, as a load that staged with a data unit that failed its check does, and as a load with no damaged unit does where an owner on `ebs` left out objects on shared tail pages, its warm load left units out, and those units stay held while the tenure takes fills until a Publish settles, or it opened cold, over a record that names no checkpoint, and its first Publish has not settled. The row reads the owner entry of one writer host, shard and volume on six accepted reports in a row. The field is a stored signal, which the `checkpoint-stale` row below states with what raises it: an entry that reads the publication owed does not say which cause of this list raised it, and the reading of the log ahead raises it only while a spare checkpoint slot stands. | `entries.publication_due`, `entries.suffix.blocks`, `entries.checkpoint`, `entries.phase`, `entries.withdrawal`, `entries.withheld`, `entries.pressure.ancestry`, `entries.checkpoint_age_us`, `entries.roll_due`, `entries.roll_active`, `entries.captures.refused`, `entries.captures.abandoned`, `entries.pressure.quarantine` | Observation. `entries.suffix.blocks` unavailable on these reports: the tenure's log has not opened, for one of two causes that `entries.checkpoint` tells apart. The backlog is unread on such a report, and the field alone does not show a closed log: a report makes one try at the capture's lock and reads the backlog unavailable where it loses that try, over an open log as well (`suffix_backlog` in `storage/capture.rs`), and a named checkpoint stands beside more causes than one, as its branch below states. A count on one of the reports is the backlog of an open log on that report. Where each of them reads unavailable, the backlog stays unread, over a closed log or an open one, and `entries.checkpoint` reads as follows. `entries.checkpoint` null: the tenure opened cold, over a record that names no checkpoint, and owes its first publication from that open (`settle` in `host/duties.rs`). The open makes the first capture pass due whatever the policy's time ceiling: the pass starts on that turn where its start is admitted, and a start that is refused leaves the publication due with no pass in flight. A pass of the tenure that writes a unit of its stage and does not publish spends its checkpoint slot, and the tenure's next pass starts one time ceiling behind that pass's start, 60 seconds for an owner started from the plan, with the publication due through that time (`finish` in `host/duties_capture.rs`). Three causes end a pass so: its unit writes failed, its Publish was refused before any request, or its Publish ended in a store error. Each of the three raises `entries.captures.abandoned` by one and leaves `entries.pressure.quarantine` one slot higher, quarantined behind the first two and named for the unsettled Publish behind the third (`abandon`, `published` and `returned` in the same file); a pass that a change released ahead of its first unit write raises the count and leaves the gauge as it was, and its retry starts one view period behind its end or sooner. Once every checkpoint slot of the tenure is spent so, the start that the next time ceiling brings is refused with no free checkpoint slot, and that refusal ends the tenure by itself: where the record still names no checkpoint, every Publish of the tenure is settled, the owner is open to writes and no planned exit runs, the incarnation ends `Rerun(Withdrawn)` on that turn (`unreplaced` in `host/duties_capture.rs`), and the supervisor starts the next incarnation behind its backoff. The next tenure opens cold over the same record with every slot free and owes its first publication from that open: read this row again on its reports, at a later `entries.tenure`. A tenure that ends so drops the objects it stored, which the next tenure answers as misses, and keeps every acknowledged INVALIDATE: the store committed its coverage page ahead of the answer (`cover_end` in `net/owner.rs`), and the next tenure reads that page. A device that fails the unit writes of each later tenure ends each of them the same way, one exhaustion of its slots behind its open; a store that answers no request ends none of them, since a start is refused only behind a view that read the tenure's record. A volume that refuses every write and answers every read fails the unit writes of every pass: each pass of each tenure ends abandoned, no Publish settles on the volume, and each tenure adds a suffix that no Publish drops. Once the chain holds four, which `chain-at-cap` reports, or the region is full, the next reservation is refused: that tenure's log stays closed with the publication due, `entries.suffix.blocks` reads unavailable beside a named checkpoint, and the tenure serves its hits and takes no FILL meanwhile. The `handoff-due` row of [RB-route-deploy](RB-route-deploy.md) states the readings that fit such a volume and what follows; this row's escalation to `{escalation_owner}` carries them, with the volume left attached and its owner serving. Read the entry again once one time ceiling has passed behind the first of these reports that read the publication due, and go on to the counters and the escalation below only where the publication is still due behind that next pass: a store counter that rose once, with the store error on the Publish, and stands still behind that next pass sends nobody to [RB-store-degraded](RB-store-degraded.md). The row reads no tenure: it fires where this entry reads `entries.publication_due` true on six reports in a row with no Publish settled, so compare `entries.tenure` across the six reports before you take them for one tenure. The row reads no Publish, and six samples that read true do not show one debt that stood unbroken: a Publish can settle between two of them and the next sample read a later debt (`run` of the reference evaluator in `failover/report/alarm_tests/mod.rs` counts the reports whose entry reads true, and `publication_settled` in `host/duties.rs` clears the field, which a later step or capture start raises again). Its run starts at the first accepted report of the writer host whose owner entry for the shard and the volume reads `entries.publication_due` true, and it fires once, on the sixth such report in a row. So compare `entries.checkpoint` across the six reports as well: readings that agree do not show one tenure's one debt. While the run lasts the row raises nothing more: a later tenure whose entries go on reading true gets no ticket of its own, and the row fires again only behind a break of the run, an accepted report of the host whose entry for the shard and the volume reads other than true, is no owner's or is missing. The closed log does not by itself stop hits: `entries.phase` and `entries.withheld` read whether the owner serves them. Until a pass of the tenure stages its first unit write, a FILL or an INVALIDATE that no running pass refuses commits with no suffix record; a FILL that commits while a pass runs ahead of its first unit write, or an INVALIDATE of an object that pass holds, ends the pass unpublished with its slot free, and each pass behind it holds the closed log required while it runs and no longer (`hold` in `storage/recovery/suffix.rs`). From its first unit write a pass holds the closed log required until it ends (`hold_capture` in `storage/capture.rs`, called by `unit` in `host/duties_capture.rs`). From a pass's proof on the log is required whether or not that pass's Publish commits (`require` in `storage/recovery/suffix.rs`). While the closed log is required the owner grants no FILL of the shard, a PUT waits for the open with none of its bytes sent and ends with the status `Contended` where the log stays closed through its wait of 60 ms, and the owner refuses every INVALIDATE that would remove a resident object, until a Publish commits and the open runs again; an INVALIDATE that finds no resident object needs no suffix record and can still be acknowledged. A cold tenure that withdraws or parks with no Publish outstanding, or whose open stops behind its settle, keeps `entries.publication_due` true on each later report of the tenure, and those reports count toward the six; a Publish outstanding at a withdrawal can still settle and clear the field. Read `entries.phase` and `entries.withdrawal` first: they name a park or a withdrawal as the cause. An open that stopped while the owner serves shows in neither field, so where the branches below find no cause, state in the escalation that a stopped open is not ruled out. A cold tenure reads `entries.roll_due` unavailable, unless a capture refusal set it, until a suffix step runs, and none runs ahead of its first Publish: with `entries.roll_active` false beside it, read the last branch below, on the counters. `entries.checkpoint` names a checkpoint: the tenure's suffix reservation was refused (`settle` in `host/duties.rs`), by a chain at its cap, where `entries.pressure.ancestry` reads full and `chain-at-cap` fired, or by a required history that fills the delta region, where the gauge is not full and `chain-at-cap` stays silent. More than one state gives a named checkpoint beside an unread backlog, and these fields do not tell them apart. An open log gives it where each report lost its try at the backlog. A warm tenure whose open is still pending gives it: its capture start reads the warm load's state on its first turn, ahead of the open, and raises the publication where the load lost a data unit, holds its fills past the open or left units out (`start` in `host/duties_capture.rs`), so the entry reads the publication due beside an unread backlog before any reservation was refused and before the tenure submitted a Publish. So a full `entries.pressure.ancestry` with `chain-at-cap` fired for the volume fits a refused reservation and does not show one. The log stays closed until the owed Publish commits: the owner serves hits and refuses every FILL and INVALIDATE of the shard, and a deploy wave that waits for this tenure's own checkpoint stays held. A named checkpoint beside the closed log has a second cause, where no reservation was refused: a Publish of the tenure committed and the duties have not yet settled it (`published` in `host/duties_capture.rs`), and the store counters of the last branch below show what holds the settle. A store counter of the last branch below that rose on these reports does not show an unsettled Publish. The branches below find what holds that Publish, for either cause, as they do for an open log. Record the cause as unread and say in the escalation that these fields rule out none of these states. Of a warm load that owes the Publish the entry tells a lost unit and a failed check: `entries.retention.first_damage` reads `unread` for a lost unit and the check that failed for a failed one, and it reads null under every other state of such a load. The owner's recovery line tells more ([RB-route-device](RB-route-device.md)), for one turn: the tenure writes the line once, at its first complete hit, from the hold as it stands on that turn (`record_line`, module `host::serve`). The line names one cause, and a hold on fills comes ahead of the units that a load left out (`Volume::fills_held`, module `storage::volume::readiness`). Under a hold past the log's open it reads `until-first-publish-failed-unit` behind `fills-held`, also where no unit failed, as where an owner on `ebs` left out objects on shared tail pages and counts them at `omitted-places`. The line's `omitted` holds those members as well. Under the hold that a warm load's commit sets and the log's open ends it reads `until-log-opens`. The open ends that hold on every fill and no other: where the load also left units out, their mark stands until a Publish settles, and the owner offers no `fills-open` line while it stands. The owner offers each of the two lines to its sink once (`record_line` and `fills_open`, module `host::serve`), so a line that is absent or cut short is unread and shows nothing. Under either hold `fills-held` counts the payload units outside the restored ones and the line does not say whether the load left units out, so `until-log-opens` rules out no left-out unit, and neither does `until-first-publish-failed-unit`. The line names the units a load left out, as `fills-held` above zero with `until-first-publish-left-out`, only where that hit came with no hold on fills standing. `entries.roll_active` true: a same-host restart runs, one a deploy wave requested or the roll the owner starts by itself at its bound (`restart_active` in `host/duties_roll.rs`). `entries.exit` tells the two apart: only an accepted request writes it, and the owner's own roll records none (`admit_request` and `roll_start` in the same file). `entries.exit.status` `received`, `draining`, `withdrawn` or `waiting`: the request has not ended; watch it in its wave ([RB-wave](RB-wave.md#step-3-watch-the-wave)), which watches the restart of the action whose id `entries.exit.operation` reads. `entries.exit` null, or a status that ended its request (`exited`, `resumed-<reason>`, `restarting-<reason>`): the owner rolls by itself, and no status of `entries.exit` follows that roll, at its drain, its resume or its withdrawal. Watch `entries.roll_active` on the later reports of the tenure instead. The roll withdraws the tenure for the plan (`withdraw_planned` in `host/duties_roll.rs`; the tenure's last status reads `entries.withdrawal` `planned`) and ends in one same-host restart: read the shard's next entry on this host, at a later `entries.tenure`. A later checkpoint in `entries.checkpoint` there shows that the roll published. The earlier checkpoint there shows a roll that published nothing, and not a roll that failed. Every roll that starts while the log stays closed (`entries.suffix.blocks` unavailable, above) skips its Publish, and so does one that starts after a capture start with no free checkpoint slot or a stage refused for placement (`publish` in `roll_start` of `host/duties_roll.rs`); such a start or stage in the roll's own pass ends it unpublished too (`bound_refused` in `host/duties_capture.rs`). A closed log is one cause of an unread `entries.suffix.blocks`, and the field alone does not show it, as the Observation above states. A roll also skips its Publish where the shard record names a checkpoint of the tenure and the log's head lies at most half the delta region above that record's cut, 8,193 blocks of a region of 16,387 and 32,769 of one of 65,539: the roll takes that checkpoint, as a requested restart and a transfer do (`publication_stands` in `host/duties_roll.rs`), so a later checkpoint there can be that of an earlier pass of the tenure: the one the tenure published ahead of its bound while fills went on (`publish_ahead` in `host/duties_capture.rs`), or that of a try of the roll that resumed at its cap after its capture pass started. The restart leaves the checkpoint the record names as it stood, and the new tenure's entry shows what that tenure owes: read this row again on its reports. A roll still draining at its cap, and one whose step fails before the withdrawal, resumes in place (`perform` in the same file): `entries.roll_active` reads false again at the same `entries.tenure`, `entries.roll_due` stays true, and the roll starts again one view period later once its conditions hold, which the next branch reads. `entries.roll_due` true: the tenure also stands at a bound, or a transfer request found a device write of the tenure that ended without a posted success, which the deploy guide's `handoff-due` row reads ([RB-route-deploy](RB-route-deploy.md)). An owner whose duties hold a capture policy and a roll cap publishes in the roll it starts, unless the record names a checkpoint it takes, as above, or a capture start with no free checkpoint slot or a stage refused for placement set the flag (`Duties::rolling` in `host/duties_roll.rs`): read that row's handoff and standby-capacity diagnosis for what the roll waits for. An owner with no capture policy, whose `entries.captures.refused` reads unavailable, publishes nothing and starts no roll (ROLL-START): for it a due publication sets the flag as a due handoff does (`stepped` in `host/duties.rs`), and the publication stays due for the rest of the tenure. No deployed owner is built so ([RB-activation](RB-activation.md#step-9-serving-duties-hold-a-capture-policy-a-roll-cap-and-the-request-intake)): name it in the escalation. Where `entries.checkpoint` reads null beside `entries.roll_due` true, a capture start with no free checkpoint slot or a stage refused for placement set the flag, and until its first Publish commits the tenure starts no roll at its bound, whose start needs the tenure's own suffix in the shard record (`roll_starts` in `host/duties_roll.rs`). A start with no free checkpoint slot ends that tenure by itself, as the reading of `entries.checkpoint` null above states: read the shard's next entry on this host, at a later `entries.tenure`. A stage refused for placement ends no tenure: do not wait for that roll, record the entry and escalate to `{escalation_owner}`. Both false: read `entries.store.unavailable`, `entries.store.unknown`, `entries.store.refused` and `entries.captures.refused` over the same reports. A store counter rises: a store outage holds the publication: [RB-store-degraded](RB-store-degraded.md). The store counters stay flat and `entries.captures.refused` rises: the owner's capture refuses its stages with the store healthy, and a stage refused for memory sets no roll due (`stage_refused` in `host/duties_capture.rs`), as a due publication sets none for an owner with a capture policy (`stepped`); no procedure of this tree repairs it, so record the counters and escalate to `{escalation_owner}`, not to the store's owner. Neither rises: record the entry and escalate to `{escalation_owner}`. |
| `replacement-refused` | page | The tenure's count of refused capture starts rose on a report whose entry owes a publication. The row sets aside an entry that reads `entries.publication_due` false and no other reading of the field, so it fires on an entry that reads the field unavailable as well, and it takes no reading from an entry that a guard sets aside, so a count that rose on a report whose entry read the publication false fires on the first later report whose entry no guard sets aside, with no rise since (`guarded` of the reference evaluator in `failover/report/alarm_tests/mod.rs`). On the firing report the count stands above the baseline that the row holds for the tenure, and the entry reads the publication owed or reads none known. `entries.captures.refused` counts each start of a capture pass that the storage refused, one a view period at most while a refusal lasts, and each pass the tenure refused at its encode or at its stage (`start` in `host/duties_capture.rs`); the count starts from zero at each tenure. The row is written for one state: the tenure's warm load lost a data unit that the device could not read, so its restored entries answer `Contended` and it takes no fill until its Publish names another slot, and a start refused for want of a free checkpoint slot ends that tenure with a rerun. Each start of such a shard ends the same way while its passes end abandoned, and each of its reports reads the shard served: `shard-unserved` counts no survey of them. Two guards set an entry aside: `entries.publication_due` false, and an `entries.retention.first_damage` that names a failed check (`header`, `chunk`, `content` or `units`). The first damage reads `unread` wherever the load lost a unit, whatever other damage stands beside it, so an entry that the second guard sets aside lost no unit. The label table of the first damage holds no label for a load that lost nothing, so the row also pages a refused start in a tenure that owes a publication and whose load lost nothing: one that opened cold and owes its first publication, one whose suffix asks for a publication, one for which the capture start's reading of the log ahead found one due, one whose warm load holds every fill past the log's open with no damaged unit, one whose warm load left units out, which stay held while the tenure takes fills until a Publish settles, or one whose log stays closed until one commits. The entry that reads the publication owed does not say which of these states raised the field. The row pages a tenure whose load lost nothing and whose entry reads none known as well: such an entry holds no due publication in its capture, and its last suffix step stored no signal or none ran, so nothing there says that a publication is owed. A tenure that opened cold ends with a rerun where a refused start finds no free checkpoint slot and no Publish of the tenure is unsettled (`first_unplaced` in `host/duties_capture.rs`), and a tenure whose warm load holds every fill past the open ends with one where a refused start finds no free checkpoint slot, each while the owner is open to writes and no planned exit runs (`unreplaced` in the same file). Each other such tenure serves its hits and ends with no rerun. The row fires on the report that carries the rise. NOT KEPT on the input that `host::duties::status_tests::a_held_publication_at_a_chain_at_its_cap_gives_the_publication_stuck_row` plays, which judges the entries of statuses and seals no report. Where a guard sets the entry of the report that carries the rise aside, the row fires on the first later report whose entry no guard sets aside (`guarded` of the reference evaluator in `failover/report/alarm_tests/mod.rs`). For a tenure that ends with a rerun the rise stands on its last status alone. The host agent seals a report from the status that stands for the volume at the seal, and it keeps a last status that the next start's first status replaces for the next sealed report, so the page comes with the first or the second report sealed behind that status where a start follows, as its section states. Where the report that carries the rise does not reach the evaluator, the row stays silent for that tenure. A start that a poisoned capture mutex or a closed or drained storage refuses raises no count and fires nothing. | `entries.captures.refused` and `entries.captures.abandoned` on the firing report's entry, with `entries.publication_due`, `entries.retention`, `entries.pressure.quarantine`, `entries.tenure` and `entries.phase`; `entries.store.unknown` and `entries.store.refused` on the same entry; the `slots` of the `layout` line of the record `volume#<volume id>` of the entry's volume ([reading a store record](README.md#reading-a-store-record)). Beside them, where they come: `entries.roll_due` on the firing entry and `entries.ended` on a later tenure's entry for the shard | [Its section](#a-capture-start-refused-while-a-publication-is-owed), from step P1, reads and escalates, and this page licenses no act; the state the row is written for is the item on a lost data unit of [RB-blocker](RB-blocker.md#a-warm-load-held-on-a-unit-or-block-the-device-cannot-read). The replacement of the volume is the reconciler's act on the control plane's evidence of the volume's loss, and behind a host's retirement request it is [RB-retirement](RB-retirement.md#step-6-exit-b-declare-the-loss)'s under its approvals. |
| `checkpoint-stale` | ticket | The checkpoint the shard record names has stood more than 900 s in this owner tenure, counted from the later of the tenure's first read of it and the last turn on which the tenure's capture duty found it current (assumed number, once per tenure). `entries.checkpoint_age_us` counts on the owner's turn clock from the later of two times, the tenure's first read of a shard record that names the checkpoint (`report_entry_at` in `net/owner.rs`) and the last turn on which its capture duty found that checkpoint current (`start` in `host/duties_capture.rs`), and starts again with each tenure and with each checkpoint the record newly names, so the row reads how long this tenure has read the same checkpoint named with no such turn since, and not the checkpoint's age across tenures. The duty finds the checkpoint current where it is a checkpoint of this tenure and a restart would replay at most the capture policy's blocks from its cut (`blocks_from` in `storage/recovery/suffix.rs`), which an owner's plan sets to the layout's delta blocks over its 4 checkpoint slots (`serving` in `host/plan.rs`), 4,096 over a region of 16,387 blocks, 16,384 over 65,539 and 65,536 over 262,147: a start that the capture policy's triggers alone make due is then deferred, and the age starts again on that turn. Where such a start is due and the duty reaches no decision, because its views do not read the tenure's shard record, as in a store outage, or because a requested exit holds every elective start, a restart that the tenure accepted or a requested restart or transfer that runs, the duty still reads whether the checkpoint is current, about once a view period, and the age starts again on each such turn that finds it current; that turn defers nothing and leaves the capture policy as it stands. The number is a working value: fifteen times the 60 s time ceiling of the capture policy an owner's plan builds (`CAPTURE_CEILING_NS` in `host/plan.rs`), behind which a start is due, so it stands above one such interval plus the status period of one second. No measured span of a pass stands behind it. A pass that is merely long passes the number too, since the record names the older checkpoint until that pass publishes. By the plan's reckoning of a pass (`pass_ns` in `host/plan.rs`) it takes more than 900 s from some 9.4 million keys on on a device of the kind `hdd`, where a pass that nothing waits for spreads its writes, and from some 236 million on at the paced writes of `ebs` and `hdd`. Nothing ends a pass for its length. A tenure whose changes since its checkpoint stand within those blocks defers that start, and while its duty reaches each deferral its age stays near one ceiling however long it runs; a tenure whose changes passed them has a pass to make, and its age counts on until one publishes. So through an outage or a requested exit the age of an unchanged tenure starts again about once a view period. It still counts on where the duty makes no such reading: while the tenure's open has not reached `Opened`, while the duty holds no read of the shard record, which follows a Publish, a suffix step or a planned exit's certify whose store call failed until a view reads the record again, while a settling write waits, while the tenure owes a publication, while a roll is due at the tenure's bound and the turn ends at the start's reading of the log ahead (`publish_ahead` in `host/duties_capture.rs`), the state that [RB-handoff](RB-handoff.md#what-the-code-does) gives for a roll that is held, and once the tenure refuses every later start. A tenure owes a publication where `entries.publication_due` reads true, and the start's reading of the log ahead can make one due from the log's pace while the tenure's changes still stand within those blocks: the duty then defers nothing and makes no such reading, a duty that is ready goes on to the pass, and one whose views do not read the record, or that a requested exit holds, starts none. Under a capture policy whose time ceiling stands above the number no deferral comes inside the number, so the age of an unchanged tenure counts on and the row fires on it; the plan's owner has the 60 s ceiling. The row fires once for the tenure, on the first report whose age stands above the number: a later checkpoint of the same tenure that ages past it raises nothing more. An entry whose `entries.checkpoint` reads null has no age and never fires the row, so a tenure whose shard record names no checkpoint stays silent here however long its passes fail to publish. The row reads no phase: the age counts from the same start whatever `entries.phase` reads, and an entry whose phase reads other than `serving` stages no unit of a checkpoint, since a checkpoint-unit command is admitted in the serving state alone. It reads no publication owed. `publication-stuck` reads `entries.publication_due`, which the tenure's duties raise at a suffix step whose sample finds the head of the open log within the margin of a capacity that a Publish could raise (`publication_due` in `storage/recovery/suffix.rs`), at a suffix reservation that is refused, at the open of a cold tenure (`settle` in `host/duties.rs` for both), at a capture start of a tenure whose warm load holds its fills until a Publish names another slot, or left units out, which stay held while the tenure takes fills until a Publish settles (`start` in `host/duties_capture.rs`), and at that start's reading of the log ahead (`publish_ahead` in the same file). NOT KEPT on the input that `host::duties::status_tests::an_owner_with_no_capture_policy_at_a_chain_at_its_cap_fires_chain_at_cap_and_owner_stalled` plays, which runs a refused reservation and none of the other raisings. A suffix reservation refused for another cause than the record's chain raises nothing, and stops the open or sends it back to a view of the record (`settle` in `host/duties.rs`). The reading of the log ahead raises the field only where the tenure's set of checkpoint slots is on the owner's thread and holds a free slot beside the one a pass would take (`publish_ahead` in `host/duties_capture.rs`). The field reads true while the tenure's capture holds a publication due, which a settled Publish alone clears, and otherwise the publication bit of the signal that the last suffix step stored, which that settlement clears as well; it reads unavailable where that step stored no signal or no step ran. A capture start with no pass running, the tenure's first such start among them, reads the volume's marks on that turn and raises the field where the warm load lost a data unit as well; the mark of units left out alone bars no fill, and the start reads it whether or not the volume admits a fill yet. The reading of the log ahead can find a publication due with no growth of the log's head, for a tenure that has published nothing over a log that does not turn. A serving tenure whose capture pass does not reach its Publish ages the checkpoint its record names under this row, and so does one that owes a publication and whose pass does not start. Where its entry reads no publication owed, that row stays silent. Where its entry reads one owed, that row fires as well, on the sixth report in a row that reads it, whether or not a pass of the tenure started. The row counts the accepted reports of the host's entry for the shard and the volume, and fires nothing where the run of an earlier tenure already fired it (`run` of the reference evaluator in `failover/report/alarm_tests/mod.rs`). | `entries.checkpoint_age_us` and `entries.checkpoint` across reports of the tenure, with `entries.store.unavailable`, `entries.tenure`, `entries.phase`, `entries.publication_due`, `entries.suffix.blocks`, `entries.roll_due`, `entries.roll_active`, `entries.captures.refused`, `entries.captures.abandoned` and `entries.captures.side_list` | Observation. Read `entries.store.unavailable` first, across the reports the age spans: where it keeps rising through them, a store outage keeps the duty's views from the tenure's record and holds a pass's Publish and a suffix step's write. Through it the age of an unchanged tenure starts again about once a view period, so an outage alone fires the row on no such tenure. It fires on a tenure that the outage holds work of: a pass that cannot publish, for a tenure whose changes passed the capture policy's blocks, whose record names no checkpoint of its own yet or that owes a publication while its changes still stand within those blocks (`entries.publication_due` reads true on its reports), or a write of a suffix step, of a Publish or of a planned exit's certify that failed at the store, behind which the duty holds no read of the record until a view reads it again. A counter that rose once and stands still is no such outage: go on to the branches below. Where a store row fired on the outage, that row's runbook is the procedure: take the outage there, and record this firing beside it. Where none fired, escalate as this row's last sentence says, with the counter's readings. `entries.phase` other than `serving`: no pass stages a unit in that phase, and the age keeps counting from its start, which can precede the phase; read the rows that fired on the phase itself, `withdrawn-unverified` on `entries.withdrawal` among them, and record the age beside them. A later report of the tenure that reads another checkpoint in `entries.checkpoint` shows a pass that published: record both checkpoints and the ages. A pass that is merely long shows the same, and no line and no field tells of a pass that still runs. So nothing in this row waits for one: escalate with the fields at hand, and add what a later report or a later read of the shard record shows. A checkpoint that it names anew shows that a pass published, and neither how long that pass ran nor that another fault is gone. The same checkpoint on the later reports of a serving tenure: read the branches of the `publication-stuck` row above, from `entries.roll_active` on, which find what holds a Publish whether or not the entry reads one owed, and the `capture-side-list` row below where `entries.captures.side_list` reads true. An owner with no capture policy, whose `entries.captures.refused` reads unavailable, publishes nothing and finds no checkpoint current, so a checkpoint its record names ages from the tenure's first read for the whole tenure: name it in the escalation, as that row does. Escalate to `{escalation_owner}` with the fields read. |
| `capture-side-list` | ticket | A capture pass of the owner's tenure ended abandoned at its side-list bound, or ended with its side-list mark unread. At the bound, a removal ahead of the walk's cursor found the side list at its entry bound, or would have taken it past its extent-word bound, and the pass published no checkpoint. The mark is unread when the walk's visit found the storage finalizing or holding no pass under the walk's counter; the walk then ended the pass, which published no checkpoint, and set the flag, since that visit rules out no overflow. The flag names neither bound and does not tell an unread mark from a set one. It stays true for the rest of the tenure, so a second pass that ends the same way changes nothing in it, and it reads false again from the next `entries.tenure`; `entries.captures.abandoned` counts every abandoned pass of the tenure, whatever ended it. `Duties::capturing` refuses a policy whose side list holds fewer than `min(n_max, slot_bound)` entries and the tenure ends before it serves (`CaptureRefusal::SideList` in `host/duties_capture.rs`); an admitted policy holds at least one extent word for each of those entries, and a capturing tenure's storage carries no sequence arena, so each member owns one extent. Under those three conditions no removal overflows the side list; a set flag names an owner whose capture policy that admission did not check, or a pass whose mark stayed unread. The row reads no tenure: it fires once on a run of consecutive reports of the host whose owner entry for the shard and the volume reads the flag true. A report of the host that omits the entry, or carries it under another role or with the flag false, ends the run, so the flag on a later report of the same tenure fires the row again, and that second ticket reports the same tenure's flag. The entry of a successor tenure that reads the flag true on the report behind its predecessor's last true one continues the run and raises nothing more, so a later `entries.tenure` under a true flag is a second tenure that the row did not ticket where every accepted report of the host from the ticket's firing to that one carries the entry as owner with the flag true; an open ticket alone does not show that run. | `entries.captures.side_list` and `entries.tenure`, with `entries.captures.abandoned`, `entries.captures.refused`, `entries.checkpoint`, `entries.checkpoint_age_us` and `entries.publication_due` across reports of that tenure | Observation. A pass abandoned at the side-list bound leaves the checkpoint unpublished, and a later pass that meets such a burst of removals ends the same way, so `entries.checkpoint` can stay at the checkpoint the shard record named before. A pass that ended with its mark unread published no checkpoint either. Take the fields from the report the alarm fired on, as step G1 reads it, where the alarm's firing names it by writer host, writer boot and sequence and that report is read: the read of a retained report by those three is `TBD - BLOCKS EXECUTION`, and what a deployed pager shows is unconfirmed. Where the firing names no report or the report is not read, record the alarm record and the fields as unread. A report of a later sequence is a separate observation: read its `entries.tenure` before any field, since a successor tenure holds its own flag, counts and policy. The entry of a restart held on its own bump reads `entries.phase` `held`, can name the same tenure and carries no capture field: an absent flag there is unread and not false. Read the owner's capture policy against [RB-activation](RB-activation.md#step-9-serving-duties-hold-a-capture-policy-a-roll-cap-and-the-request-intake)'s step 9: the place that builds the owner's serving duties and its call of `Duties::capturing`, the policy's side-list entries against `n_max` and `slot_bound`, its extent words against the lower of its side-list entries and `n_max`, which `CapturePolicy::new` holds and step 9 does not read, and the storage for a sequence arena, which [its step 3](RB-activation.md#step-3-every-host-runs-on-storage-with-no-sequence-arena) reads. The read of the policy a deployed owner's tenure served under is `TBD - BLOCKS EXECUTION`, and the build a report names is its writer's and shows no owner's configuration: record the policy as unread where no source ties its values to the firing tenure. A policy that meets all three conditions beside a true flag names a pass whose mark stayed unread, or an overflow that the admission excludes: say so in the escalation. Escalate to `{escalation_owner}` with the entry's fields and the policy's values, or with the words that each is unread. |
| `owner-attach-ended` | ticket | A shard record names an owner whose latest attach entry on the active volume reads ended or gone, whatever ended it. The row fires once, at the third status in a row whose `zones.owners_ended` counts a shard, and fires no second time while each later status counts one; a status that counts none beside `zones.flags.store` false is skipped, and the row fires again once a status has ended the firing, as one that counts none and reads `zones.flags.store` true does (`run` of the reference evaluator in `failover/report/alarm_tests/mod.rs`). | `zones.owners_ended`, a count that names no shard and that `status.json` prints as `part.owners_ended` ([reading the reconciler status](README.md#reading-the-reconciler-status)): record the count with the document's `tick`. The alarm record names the row, the series, the time and the severity and carries no count (`Fired` of the reference evaluator in `failover/report/alarm_tests/mod.rs`). Naming the counted shards needs each shard record's owner and active volume and, on that volume's record, the owner's latest attach entry: the counted shards are those where it reads ended or gone ([reading a store record](README.md#reading-a-store-record)). Read the key `shard#<shard>` of each shard that `status.json` lists in its shard rows ([reading the reconciler status](README.md#reading-the-reconciler-status)), the shards of the zone's directory that its tick reads: the table also holds other zones' shards and retained shards the directory omits, and the count takes none of them. For each such shard, `kestrike-record 'shard#<shard>'` prints the owner in its `owner:` line and the active volume in its `active:` line, and `kestrike-record 'volume#<volume id>'` of that volume prints each attachment event in an `event:` line with its number, kind and host: the owner's latest attach entry is the last line of kind `attach`, `ended` or `gone` whose host is the owner. On a shard of shared reach an owner that parked on a restart over the ended attach publishes no status with an entry, and on a shard of single reach its host's report can hold an entry of check `local` with `next` `stop` ([RB-blocker](RB-blocker.md#a-single-reach-sequence-that-refused)): the records alone name the counted shards; a record that cannot be read or decoded, one whose read prints `no item` among them, leaves its shard unnamed | Observation, whichever write named the owner: the records read the same after a planned transfer and after a takeover, so these reads do not show which it was, nor what the owner's process does (the section below). A restart of the owner refuses `Local::Ended` and parks, and `need-fresh` fires beside this row, for a shard of shared reach, while `E` is above 0 and the record names no standby, or one that the loop reads lost or whose live attach of the active volume holds no enrolled pair (the section below). During a handoff the operator is running: [RB-handoff](RB-handoff.md#a-transfer-to-an-ended-target). A counted shard whose volume record names another shard in its `shard:` line goes by [the branch for that record](RB-handoff.md#an-active-volume-whose-record-names-another-shard), whatever its owner's process published. Record the alarm record, the `need-fresh` alarm where one fired beside it and its absence where none did (at `E = 0` none fires, the section below), each shard the records name with its shard row, and, while the records leave a counted shard unnamed, the shard rows a counted shard can stand behind. The count takes every shard the tick read whose owner's attach of the active volume ended, whatever state its row reads (`Builder::shard` in `failover/report/status/build.rs`). Record five groups, each row of which goes by its own state's row: the rows where the need is fresh, which read `Enrolling` with `need` `Fresh`; the rows that read `NoCandidate` or `Closed`, which stand for a fresh need or a standby need and stay undecided between the two, as the `need-fresh` row of the standby-capacity guide [RB-route-standby-capacity](RB-route-standby-capacity.md) reads them; the `Initial` rows, where `E = 0` (`status.json` prints `need` on `Enrolling` rows alone); the rows in one of the six states `assess` returns ahead of `Initial` and of the need (`RetirementRequested`, `Replacing`, `ReplacementHeld`, `ReplacementExhausted`, `LossUnconfirmed`, `VolumeImpaired`; `failover/zone_loop/plan.rs`); and the rows that read `OwnerUnknown` or `Enrolling` with `need` `Standby`. The last group is the shard whose named standby holds a live attach with an enrolled pair, which gives no need, while another host's census entry stands at the record's tenure: the plan then takes a standby need from the displaced entry (`displaced` in the same file) and reads the row `OwnerUnknown` while the owner's host does not read live, and by the enrollment otherwise. A row `Enrolling` with `need` `Standby` in phase `Recorded` can also be that named standby, live with its pair enrolled, where a whole listing of the active volume omits its instance, and it reads so whatever the owner's host reads (`Zone::omitted` in the same file). With no displaced entry that shard reads `Protected` or `StandbyUnknown`, and no read of this guide tells that row apart from a shard whose owner serves: say so in the escalation, and that the five groups are the rows this guide can single out, not every row a counted shard can read. Escalate to `{escalation_owner}`; whether the count still stands above 0 reads at `part.owners_ended` of a later document. |
| `device-refused` | ticket | An owner's open met a device that is not the recorded one, wrote nothing and parked (`device_status` in `host/recover.rs` builds the entry): the entry reads `entries.metadata` `other-device` or `blank-device` beside `entries.phase` parked and `entries.ended` `refused`, at the record's `(g, 2E)`. The process keeps its owner lock and serves nothing at that tenure. The row fires on the first report that holds such an entry and fires no second time while each later report of that host holds one for the shard and volume, a raised attempt included; it fires again for another shard's entry and behind a report that holds none. An entry of a request to retire reads `entries.ended` `retire`, and the row stays silent on it whatever its `entries.metadata` reads. A report states no reach, so the row reads a record of single reach and one of shared reach alike. On single reach (a `reach:` line of `instance` or `attached` in the shard record) the entry is the evidence on which the zone loop of a build whose gate is open moves the shard to another disk ([RB-retirement](RB-retirement.md#a-single-reach-shard)); no shipped build is one, so the shard waits for a person. On shared reach the loop takes no step for such an entry (`Evidence::opened` in `failover/loss.rs`) and nothing moves the shard until a person acts; an open under such a record compares no label with the roots (`labeled` in `host/recover.rs`), so an entry there is escalated as it stands. Beside this row `shard-blocked` can ticket the zone's count, at the third status in a row that counts a blocked shard and once while the count stays above zero, and `shard-unserved` pages the shard at the bound that [RB-shard-unserved](RB-shard-unserved.md) states; neither names the host or the shard. | `entries.metadata`, `entries.tenure`, `entries.phase` and `entries.ended` of the entry, with its writer host, shard and volume; the `reach:`, `label:` and `binding:` lines of `kestrike-record 'shard#<shard>'` ([reading a store record](README.md#reading-a-store-record)); the shard row's `state` and `blocker` in `status.json` | [The section below](#an-owner-entry-that-reads-entriesmetadata-other-device-or-blank-device), then [RB-blocker's single-reach section](RB-blocker.md#a-single-reach-device-that-is-not-the-recorded-one), which states what each label means and the way back to the recorded device. Retain both root slots (on an atomic area the whole root area, the device's first 32,768 bytes) and the record, and escalate to `{escalation_owner}` with the owner entry and the shard record item. Where the record's `reach:` line reads `shared`, say so in the escalation. |

What the row `suffix-flush-lag` also counts: an open block that holds the removals of INVALIDATEs alone also waits
while the room ahead of the log's end is short (INVALIDATE-ROOM in `storage/recovery/suffix.rs`): among the events
that have it written are the start of the next checkpoint pass, a record of another kind, further INVALIDATEs that
fill the block, more room and, on `ebs`, an upload that waits for the units that it returns (`hasten_returns` in
`storage/volume/checkpoint.rs`), and the lag grows until one comes. Each of those INVALIDATEs is acknowledged from the
shard's coverage page and loses nothing by the wait. `entries.suffix.blocks` counts that block and each sealed block
that waits beside it. `entries.publication_due` reads a publication that the tenure owes, or the signal that its last
suffix step sampled (`Duties::publication_due`), and does not read the room at this report, so it can read true, false
or null beside such a wait: where it reads true, read the row `publication-stuck`.

### Step G1: Read the alarm's series

- **Effect:** READ-ONLY
- **Precondition:** an entry point fired.
- **Target proof:** the series the alarm names.
- **Action:** read the field in the table's "Read first" column
  ([reading a host report](README.md#reading-a-host-report),
  [reading the reconciler status](README.md#reading-the-reconciler-status)). For a `load-refused` or
  `load-refused-clock` alarm, first read what the alarm's firing names. The alarm's time is the evaluator's receive
  time for the report it fired on, read on the evaluator's receive clock. A report's `sealed_at_us` is its writer's
  wall-clock reading, which a stepped clock skews and which can repeat, so no match of `sealed_at_us` with the
  alarm's time resolves the report. The reference firing, a firing of the test-only reference evaluator (`Fired` in
  `failover/report/alarm_tests/mod.rs`), names three values beside the row, the series, the time and the severity:
  the field its row reads, `entries.load_refusal` for `load-refused` and `entries.load_cause` for
  `load-refused-clock`; the value the firing entry reads there, the label of the refusal or the cause `clock`; and
  the writer host, writer boot and sequence of the accepted report that raised it, the firing report. What a
  deployed pager shows is unconfirmed. Where the alarm names all three values, record them: they say which label
  or cause matched and which report, and nothing else of the entry. They are no key of step C1, which needs the
  entry's `entries.tenure`. The read of a retained report by its writer host, writer boot and sequence is
  `TBD - BLOCKS EXECUTION`, so until this guide states that read, `entries.retention`, `entries.tenure` and the one
  of `entries.load_refusal` and `entries.load_cause` that the firing does not name stay unread. Where the alarm
  does not name all three values, it takes the Deviation's uncorrelated branch. Where the firing report is read and
  its entry of the series (writer host, shard, volume) reads the value the firing names, read
  `entries.load_refusal`, `entries.load_cause`, `entries.retention` and `entries.tenure` from that one entry, and
  record the report's writer host, writer boot and sequence beside them. A `capture-side-list` alarm takes the same
  read of its firing report, whose reference firing names the field `entries.captures.side_list` and the value true
  beside the writer host, writer boot and sequence: take the fields that its row reads from that report's entry of
  the series where the entry reads the flag true. No `capture-side-list` alarm goes to step C1. For
  `retention-damage` with no readable firing entry, the row's unread-count record satisfies step G1; go to step G2
  without waiting for another report.
- **Expected invariant:** the field reads the value the row's condition names.
- **Timeout:** none.
- **Deviation:** the field no longer reads it: record it. A `load-refused` or `load-refused-clock` alarm is
  uncorrelated where its firing does not name all three values of the Action: record the alarm as uncorrelated and
  the four fields as unread. The reference firing of the two rows names the three values (`Fired` of the reference
  evaluator in `failover/report/alarm_tests/mod.rs`) and what a deployed pager shows is unconfirmed, so an alarm
  record that names the row, the series, the time and the severity alone is uncorrelated. An alarm whose firing
  names all three values is not uncorrelated: where the report its writer host, writer boot and sequence name
  cannot be read, or holds no entry of the series that reads the value the firing names, take no field from a
  report and record the field and the value the firing names, the writer host, writer boot and sequence, and the
  other three of the four fields as unread. Where a report read under that writer host, writer boot and sequence
  holds no such entry, record beside them that report's writer boot and sequence, the value its entry of the series
  reads where it holds one, and the words that the report read is not shown to be the firing report. For a
  `capture-side-list` alarm whose firing names no report, or whose firing report cannot be read or holds no entry
  of the series that reads the flag true: record what the firing names, and the fields of its row as unread.
  `absent-pair` fires on a rise of its count, and the count rises once for each publication that stored no
  portable expiry pair for a cause of the clock. A tenure's first reading above zero is a rise where the monitor
  holds no earlier reading of the count and holds the report of the same writer boot one sequence below it with no
  entry of the tenure, and in every other case it is the series' baseline, which fires nothing and counts
  publications of the tenure all the same. A count that stands still across two readings of one tenure
  (`entries.tenure`) shows no newly counted publication and says nothing of the clock's trust: the objects it counted stay omitted
  at the next load, and an owner that publishes nothing raises no count.
  `replacement-refused` fires on a rise of its count as well: the count rises once for each start of a capture
  pass that the storage refused, one a view period at most while a refusal lasts, and once for each pass that
  the tenure refused at its encode or at its stage. It starts from zero at each tenure, and a tenure's first
  reading above zero is a rise or the series' baseline by the rule that `absent-pair` states above.
- **Retry or reconcile:** read the next report. For a `load-refused`, `load-refused-clock` or `capture-side-list` alarm a
  later report is a separate observation, recorded apart under its own writer boot and sequence: it gives no field of the firing
  entry.
- **Rollback or roll-forward:** none.
- **Evidence:** the field and the source that was read, a report with its writer boot and sequence or a
  `status.json` with its `tick` and `observed_at_us`, where the field, `tick` and `observed_at_us` come from one
  read of the whole document; for a field of the zone part, as the row of `owner-attach-ended` has it for
  `zones.owners_ended`, the member of `part` with that document's `format`, and for a count of `part.receipts`
  the document's `status_schema`, or the schema that the row's lookup in the unit's journal gave with the line that
  states it, or that the schema is unread;
  for a `load-refused` or `load-refused-clock`
  alarm, the word uncorrelated, or the field and the value its firing names with the writer host, writer boot and
  sequence of the firing report and, beside them, one of three: the four fields read from that report's entry; the
  words that the report is unread; or the words that the report read is not shown to be the firing report, with
  that report's writer boot and sequence and the value its entry of the series reads where it holds one; for a
  `capture-side-list` alarm, what its firing names, with the fields of its row from the firing report's entry or the
  words that they are unread.

### Step G2: Open the procedure

- **Effect:** READ-ONLY
- **Precondition:** step G1.
- **Target proof:** the table's row of the alarm.
- **Action:** open the procedure the row names.
- **Expected invariant:** every action is that procedure's.
- **Timeout:** none.
- **Deviation:** the row reads "Observation": record the reading and escalate as it says. A `load-refused` or
  `load-refused-clock` alarm takes its route from the firing report's entry alone, as step G1 read it: where that
  entry's `entries.load_cause` reads `clock`, or it reads `entries.load_refusal` `unrestorable` and its
  `entries.load_cause` is absent or cannot be read, the alarm goes to [the section on a warm load refused
  unrestorable](#a-warm-load-refused-unrestorable) and its step C1 before the escalation. The two sentences that
  follow speak of an entry that the test above sends to step C1: its `entries.tenure` gives or withholds the key
  there and sends no alarm to step C1 by itself, so an alarm that the test does not send there takes its row's
  route whatever its `entries.tenure` reads. That entry gives the key (writer host, shard, volume,
  `entries.tenure`) only where its `entries.tenure` is read and names an activated epoch. Where its
  `entries.tenure` reads null, cannot be read or names an epoch no session activated, the entry gives no key: the
  alarm keeps the fields step G1 read, is attached to no C1 record and takes an escalation of its own through step
  C1, which says that the entry gives no key.
  The `load-refused` and `load-refused-clock` alarms
  whose firing entries give one key are two arrivals of step C1, each an execution with a handler of its own, and
  its precondition joins them in one C1 record where its acts leave neither the lookup nor the record unread for
  either arrival. An alarm whose
  firing names all three values of step G1 and from whose firing report step G1 took no field gives one field of
  its firing entry, the one its firing names: the label routes a `load-refused` alarm as the row's Procedure cell
  states, `stale-write` to the row's observation and not to RB-blocker, and the cause `clock` routes a
  `load-refused-clock` alarm, and the writer host, writer boot and sequence name a report and are no key of step
  C1, since `entries.tenure` is unread. Whichever route it takes, its escalation carries the alarm record and the
  Evidence of step G1 for it: the three values and what step G1 recorded of the firing report. Its unread
  `entries.tenure` sends it nowhere: such an alarm goes to step C1 only by the test above on the one field its
  firing names, the cause `clock` or the label `unrestorable` with its cause unread. There it is an entry that
  gives no key, and two such alarms that name one report are not joined. An alarm that step G1 recorded as
  uncorrelated takes no route and no key from a later report. Read the label of its row first, the one label such
  an alarm gives: the row `load-refused-clock` fires on the cause `clock` alone, so a `load-refused-clock` alarm
  names that cause, and the row `load-refused` fires on each of its labels, so a `load-refused` alarm names its
  label only by the value its firing names, and an uncorrelated one gives none to route by. The firing entry's own
  label and cause stay unread and rule out no clock refusal, so an uncorrelated alarm of either row goes to step
  C1's branch for an uncorrelated alarm, joined to no C1 record, with the row's label recorded.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** the procedure opened; where the row reads "Observation" and no procedure opens, the reading and
  the route taken, to step C1 or to the escalation; for a `load-refused` or `load-refused-clock` alarm, the key its
  firing entry gave, the words that the entry gives no key, or the word uncorrelated with the label of the alarm's
  row.

## A capture start refused while a publication is owed

`replacement-refused` (page, this guide). The row reads a rise of `entries.captures.refused` on an entry that owes
a publication (`entries.publication_due` true) and whose `entries.retention.first_damage` names no failed check.
The guard sets aside a reported false alone, so an entry that reads
`entries.publication_due` unavailable fires the row as well, and an entry that a guard sets aside gives the row
no reading, so the count can have risen while the entry read the publication false (`guarded` of the reference
evaluator in `failover/report/alarm_tests/mod.rs`).
It is written for a shard that answers no restored entry and takes no fill, start behind start, while each of
its reports reads it served: a tenure whose warm load lost a data unit that the device could not read
([RB-blocker](RB-blocker.md#a-warm-load-held-on-a-unit-or-block-the-device-cannot-read), the item on a lost data
unit) and that finds no free checkpoint slot for the pass whose Publish would name another slot. Such a tenure
ends with a rerun on the turn that refuses the start, its next start loads the same slot, and no rule of this
tree bounds the count of such starts in a row or opens the shard cold behind them. The count rises on the
tenure's last status alone. The host agent seals one report a
report period, 10 s or more under the zone loop's timer defaults, from the status that stands for the volume at
the seal and is at most 3 s old, and the next start's first status takes that
status's place a backoff of 1 s or more and the launch behind the end. Where no sealed report has carried the
last status's count of refused starts when that first status takes its place, the agent keeps the last status,
and the next sealed report carries its entry in place of the next start's own, once for the tenure
(`keep_last` in `host/agent.rs`). So the page comes with the first report sealed behind the tenure's last
status, or with the second. It comes with the first where that seal falls within 3 s of the status or behind
the next start's first status, and with the second where the first seal falls more than 3 s behind the status
and ahead of the next start's first status. A next start whose first status reaches the agent behind the second
seal moves the page behind that status, and a tenure that no start follows fires nothing by this row. Two cases
run the agent's own seal at a report period of 10 s over the statuses of such tenures, a status a second: 200
starts 180 s apart, a whole multiple of the period, page 200 times at each of the ten phases of the seal, where
an agent that sealed the standing status alone paged nobody at eight of them, and 50 starts 184.2 s apart page
50 times, where such an agent paged 6 times. A report that carries a kept status holds the ended tenure's entry
for the volume and no entry of the next start. Its `producer.missing` counts the role produced. Each count that
starts from zero at a tenure reads its last value there: `store-unknown-rate`, `store-refused-rate` and
`store-unavailable-rate`, which sum a count's rises over tenures, and `read-defect` and `absent-pair` read the
rises of a tenure's last status, which reached them before only where a seal fell on that status.
`owner-stalled` reads the entry as one more report of the ended tenure's `entries.served`, and
`retention-damage`, which fires once for a tenure, fires on it for a tenure that no earlier report carried. The
row also fires for a tenure that owes a publication
and whose load lost nothing, as its row states; step P1 tells the two apart. It fires for one whose load lost
nothing and whose entry reads none known as well.

Two causes raise the count, and `entries.captures.abandoned` beside the slot count tells them apart on the firing
report's entry.
NOT KEPT on the input that
`host::duties::capture_tests::a_stage_under_the_other_encoding_ends_the_pass_abandoned_with_its_slot_free_and_no_unit_write`
plays, which abandons one pass and refuses no start. A count at or above
the slot count less one can include passes that spent no slot, and a count below it does not show a slot that
stood free.
A pass that wrote a unit of its stage and did not publish spent its checkpoint slot for the rest
of the tenure, and each such pass counts in `entries.captures.abandoned`. So does a pass whose Publish did not
commit, a store error among its causes (`published` in `host/duties_capture.rs`). So does a pass that ended ahead
of its first unit write, as one that gave up its walk of the index does, and such a pass spent no slot (`abandon`
in the same file). A Publish is one write of the
shard record, and one that the store did not commit raises `entries.store.unknown` or `entries.store.refused`
by one at the most. The two count every write of the tenure whose outcome is unknown or that the store reported
not committed, a write that lost its version condition among them; `entries.store.unavailable` counts reads
alone, so it accounts for no abandoned pass. Where the two together read `entries.captures.abandoned` or more on
the firing entry, the store's answers can account for every abandoned pass, and the passes say nothing of the
volume. Where they read less, one pass or more ended abandoned for another cause, and the volume stays named as
unproven. The slot count is the `limit` of
`entries.pressure.quarantine` where that gauge reads known, and the `slots` of the volume record's `layout` line.

- `entries.captures.abandoned` at the slot count less one, or above it: each slot but the one the record names
  can have taken a pass that ended abandoned, which is the reading of a start refused for want of a free
  checkpoint slot. The count is consistent with such a start and does not show one, since it also holds the
  passes that spent no slot. A
  tenure that owes the replacement of a slot with a lost data unit ends with a rerun on that turn (`start` in
  `host/duties_capture.rs`), and the report that carries the rise is its last. A tenure that opened
  cold over a record that names no checkpoint ends the same way with every slot spent and no Publish unsettled.
  So does a tenure whose warm load holds every fill past the log's open, also where the load has no damaged
  unit. Such a start ends a tenure only while the owner is open to writes and no planned exit runs
  (`unreplaced` in the same file). The entries do not show a rerun for want of a slot.
  `entries.roll_due` true on the firing entry fits a start with no free checkpoint slot, which sets the flag
  (`bound_refused` in the same file), and fits each other cause that sets it, a stage refused for placement among
  them, which ends no tenure; a firing entry that reads it false or unavailable does not show one.
  `entries.ended` `rerun` on a later entry for the shard, at a later `entries.tenure`, fits such an end and the
  other exits that read `rerun`, and that entry need not be of the start that followed. Record the readings as
  consistent with such an end and name no cause of the tenure's end. Nothing of step P1 waits for them.
- `entries.captures.abandoned` below the slot count less one: a slot stood free. The storage refused the start
  for memory or for the entry bound, or the tenure refused a pass at its encode or at its stage. The duties try a
  start again each view period, and the refusal ends no tenure. A refused start sets the earliest next start
  one view period on, and a duty whose views do not read the tenure's record, or that a planned exit holds,
  starts none when that time comes (`start` in `host/duties_capture.rs`).

The replacement of a volume is no act of this guide and no act of the on-call. The reconciler replaces a
shard's active volume on the control plane's evidence that the volume is lost, and a volume whose host asked to
retire is [RB-retirement](RB-retirement.md#step-6-exit-b-declare-the-loss)'s under its approvals. A volume that
reads neither lost nor asked to retire and that takes no checkpoint write has no procedure in this tree: the
procedure that replaces a volume no host asked to retire reads `TBD - BLOCKS EXECUTION`.

### Step P1: Tell the cause and escalate

- **Effect:** READ-ONLY
- **Precondition:** a `replacement-refused` alarm, behind step G1.
- **Target proof:** the firing report's entry of the series (writer host, shard, volume), and the volume record
  of the entry's volume.
- **Action:** read `entries.captures.refused`, `entries.captures.abandoned`, `entries.publication_due`,
  `entries.retention`, `entries.pressure.quarantine`, `entries.tenure` and `entries.phase` from the entry
  ([reading a host report](README.md#reading-a-host-report)). Read `entries.roll_due` on the same entry as well. The firing of this row names no report: the
  alarm record gives the row, the series, the time and the severity, and no read of this guide shows a report
  older than the newest one. The newest report can hold the entry of a later tenure, whose count reads 0 until
  that tenure's own last status. Where the firing report is unread, record its entry as unread, read each next
  report of the series, and make the comparisons below on the last report of a tenure, the one ahead of the
  first report that reads a later `entries.tenure`. Read the slot count: the `limit` of
  `entries.pressure.quarantine`, or the `slots` of the `layout` line that `kestrike-record 'volume#<volume id>'`
  prints ([reading a store record](README.md#reading-a-store-record)); while both are unread the count is
  unread. Read `entries.retention`: `first_damage` `unread` with `unread_units` above 0 is the tenure of the
  lost data unit, and `entries.retention` null or a `first_damage` of null is a tenure that lost nothing at
  its load.
  Compare `entries.captures.abandoned` with the slot count less one, as the section states. Read
  `entries.store.unknown` and `entries.store.refused` on the firing report's entry: both start from zero at each
  tenure, so a count above zero on the firing entry rose in that tenure, and a null count is unread. Add the two
  and compare the sum with `entries.captures.abandoned` on the same entry. Then
  read the next
  report of the writer host for the shard and the volume: a later `entries.tenure`, or a phase other than
  `serving`, shows that the tenure ended.
  NOT KEPT on the input that
  `host::duties::transfer_tests::a_withdrawn_owner_cut_off_behind_its_committed_transfer_reports_its_planned_exit_until_it_is_stopped`
  plays, which reads the entry's withdrawal and not its phase. Record `entries.tenure`, the phase and `entries.ended` of that report where it
  comes: several exits read `rerun`, and a later tenure that a report reads need not be the start that followed.
  No escalation of this step waits for that report: each goes out on the firing entry, and these readings are
  added to it when they come.
- **Expected invariant:** the shard record names the same checkpoint before and after. No step of this section
  replaces a volume, clears a checkpoint, stops a process or releases a hold.
- **Timeout:** none.
- **Deviation:** `entries.captures.abandoned` above zero, and the two store counts together read that count or
  more: the store's answers can account for every abandoned pass, and the store comes first. Open
  [RB-store-degraded](RB-store-degraded.md), escalate to `{escalation_owner}` with the entry, the slot count and
  the two counts, and name no volume: a pass whose Publish did not commit counts in
  `entries.captures.abandoned` as well, so the count does not show a volume that takes no checkpoint write. A
  store count rose and the two together read less than `entries.captures.abandoned`: one pass or more ended
  abandoned for another cause. Escalate to `{escalation_owner}` with the entry, the slot count and both readings,
  name the volume as unproven, and read on as where no store count rose. A store count unread beside abandoned
  passes: record it as unread
  and escalate the same way. No
  store count rose, the count at or above the slot count less one beside a lost data unit, and the
  next report shows that the tenure ended: it ended with a
  rerun, and its next start loads the same slot.
  The readings fit a tenure that ended with a rerun for want of a slot and whose next start loads the same
  slot, and they do not show one: the count also holds the passes that spent no slot, and a later tenure names no
  exit, as the section above states. Say so, and say what `entries.roll_due` on the firing entry and
  `entries.ended` on a later entry for the shard read, or that they are unread. Where that next report has not
  come, go on all the same: the escalation is owed on the firing entry. Escalate to `{escalation_owner}` with the entry and the slot
  count at once, and say that the shard answers no restored entry and takes no fill while its reports read
  served. Say as well that each such tenure reserves a suffix in the record's chain (`entries.pressure.ancestry`),
  and that at `MAX_CHAIN` (4) suffixes the next tenure's log stays closed and it refuses every INVALIDATE as well
  as every FILL until a Publish commits, as
  [RB-blocker](RB-blocker.md#a-warm-load-held-on-a-unit-or-block-the-device-cannot-read) states. Where the row
  fires for a later tenure of the shard and the volume with the same reading and no rise of a store count,
  read the volume as taking no checkpoint write and escalate to `{escalation_provider}` with the volume as
  well; the row `retention-damage` names the same escalation for two such tenures. Say in that escalation that
  the readings repeat, and that they fit a volume that takes no checkpoint write and do not show one. A report from the middle of
  a tenure reads the count below the slot count less one while that tenure's passes still run, and shows no
  slot free at a refused start: take the next branch on the firing entry or on a tenure's last report alone.
  The count below the slot
  count less one: record that a slot stood free, and read the row `publication-stuck`, which fires where the
  publication stays owed for six reports. Record the count and the slot count beside it: the count alone does not
  show a slot that stood free, as the section above states. `entries.publication_due` unavailable on the firing entry: the
  entry does not say that a publication is owed, and the row fired because its guard sets aside a reported false
  alone. Record the field as unread, make the comparisons of this step as they stand, and escalate to
  `{escalation_owner}` with the entry now: the firing entry can be the tenure's last. Where a later report of
  the tenure reads the field, add its reading, and go on as for a publication owed where one reads true. The
  escalation names each report read and what its field read, and says nothing of a report that was not read.
  A load that lost nothing: record that the tenure serves its hits, or
  that it ended where it opened cold or its warm load holds every fill past the log's open and the next report shows a later tenure, and read the rows `publication-stuck` and `chain-at-cap` for what holds its Publish. Name no cause of that end. The slot count unread:
  record it as unread and escalate with the entry alone.
- **Retry or reconcile:** read the next report of the series.
- **Rollback or roll-forward:** none.
- **Evidence:** the entry's fields as read with the report's writer boot and sequence, the slot count with its
  source or the words that it is unread, the comparison, and the escalation record.

## Reading `owner-attach-ended` beside `need-fresh`

The named owner of a shard whose attach of the active volume ended cannot restart: its restart refuses
`Local::Ended`, and it parks. On a shard of shared reach that park publishes nothing behind its `Starting` status.
On a shard of single reach its entry reads check `local` with `next` `stop`
([RB-blocker](RB-blocker.md#a-single-reach-sequence-that-refused)). The ended attach does not show that such a
restart ran. An owner that serves when its attach ends withdraws at its next poll that reads the volume record
so, and its process can go on publishing the withdrawn tenure's entry; a stopped process publishes nothing. Read
the owner's entry before you call the owner parked or silent. One case differs. Where the
record of the active volume names another shard while the shard record names this host owner and the volume
active, the recovery by a third host that this section states does not hold: a survey that shows the name
plans no attach step and no step of the shard's enrollment, and a takeover whose step 1 reads the name
refuses. The two counts read no shard name of a volume's record (`need_of`), so both can stay counted
meanwhile. The park takes a parked status where its incarnation's role read or its own first role read returned
the two records so, and the agent's silence rule sets that process aside while the agent's last receipt of that status is at
most `STALE_US` (3 s) old. Behind that it reads the process silent on the terms of
[every parked process](RB-blocker.md#what-the-code-does)
([RB-handoff](RB-handoff.md#an-active-volume-whose-record-names-another-shard) gives the reads and the act).
A planned transfer can commit to a target whose attach just
ended, and a takeover leaves the same record: `transferred` and `taken_over` in `failover/flip.rs` both name the
new owner, raise `E` by one and clear the standby. So the shard and volume records do not show which write named
an owner whose attach has ended, and this guide routes the row by the state alone. In either case a third host
recovers a shard of shared reach through a fresh attach and takeover. Where the owner's process is parked and
silent, the host's health bit turns false once the loop names a standby
([RB-handoff](RB-handoff.md#a-transfer-to-an-ended-target)), unless the agent marked the role as taken over:
[the health bit of a host](RB-blocker.md#the-health-bit-of-a-host) marks a role by the record its sync reads, so a transfer's target that
had sent a nomination of the transferred tenure is marked as a takeover's successor is, and its park leaves the
bit true. No row names the parked owner, but for `fresh-refused` on
a parked fresh refusal of a shard of single reach. `owner-attach-ended`
fires for its shard, and on shared reach `need-fresh` fires beside it while `E` is above 0 and the record names no standby, or
names one whose host reads lost, that holds no live attach of the active volume, or whose live attach of it holds
no enrolled pair, since `need_of` (`failover/zone_loop/plan.rs`, which wraps `need_of` of `failover/standbys.rs`)
counts an owner whose attach is not live as lost, and such a standby as lost too. `need-fresh` stays quiet beside a
loss attempt that can have detached the standby: an unheld receipt of a later generation that awaits its flip, or stands at a later attempt than its first, beside a named standby whose latest entry of the active volume reads ended (`attempt_serves` in `failover/zone_loop/plan.rs`).
A named standby with a live
attach and an enrolled pair gives no need whatever its host reads, `live`, `unknown` or `conflict` (`need` in
`failover/standbys.rs`), and of the two rows only `owner-attach-ended` fires. At `E = 0` `need` returns no need
either: a newly flipped record whose owner's attach ended before its fresh acquisition raised `E` counts in
`owner-attach-ended`, its row reads `Initial`, and no `need-fresh` fires for it. This guide's reads name no
recovery for that shard: escalate to `{escalation_owner}` with the alarm record of `owner-attach-ended` and the
`Initial` rows. A shard whose record states single reach (`Reach::Instance` or `Reach::Attached`) is given no
standby need by `need_of` at any `E` and is refused by the flip with `SingleReach`, so no `need-fresh` fires for it
and no third host recovers its volume. An ended attach is no evidence of a lost disk. The zone loop replaces the disk
on the evidence that [RB-retirement](RB-retirement.md#a-single-reach-shard) names alone, and the shard's row then reads
`Replacing`: take that row to
[RB-correlated-hold step L1](RB-correlated-hold.md#step-l1-watch-the-replacement-on-a-listed-disk). For every other
row escalate to `{escalation_owner}` with that alarm record.

## An owner entry that reads `entries.metadata` `other-device` or `blank-device`

`device-refused` (ticket) reads both labels on an owner entry in phase parked whose `entries.ended` reads `refused`;
[its row above](#decision-table) states how often it fires and what a report leaves unsaid of the record's reach.
A single-reach open compared the shard record's label with the device's roots and
found a root pair the label does not admit (`other-device`), or two root slots of zeros under a committed label
(`blank-device`); it wrote nothing and requests no retirement, cold or warm. Under an authority neither withdrawn
nor closed the owner refuses the device and parks, and its park publishes the entry each status period: role `owner`
at the record's `(g, 2E)`, `entries.phase` parked, `entries.ended` `refused` and the label under `entries.metadata`.
A bring-up whose authority withdrew or closed holds and hands over no entry with either label. At `E > 0` the shard
can count in `shard-blocked` while the owner's report is fresh and its parked entry stands: where that ticket fires, open
RB-blocker at step 1 for the shard. Where step 1 finds the shard's row and that row goes on
through steps 2 and 3, step 3 sends the entry to
[its single-reach section](RB-blocker.md#a-single-reach-device-that-is-not-the-recorded-one). An entry read by
hand with no ticket opens that section directly. Neither label alone shows which device stands behind the name:
retain both root slots (on an atomic area the whole root area, the device's first 32,768 bytes) and the record. The
parked entry is evidence of a lost disk all the same: in a build whose gate is open the zone loop replaces the disk on
it, under a committed label no sooner than `stopped_dwell_us` (300 s by default) behind its first survey that reads the
entry
([RB-retirement](RB-retirement.md#a-single-reach-shard)).

## An owner entry that reads `entries.metadata` `unsupported`

`metadata-unsupported` (ticket) reads this label in phase `recovering` or `withdrawn` and names
[RB-blocker](RB-blocker.md#a-volume-whose-stored-format-this-build-refuses) directly. No row reads it in another
phase. `retirement-by-format` (page, [RB-retirement](RB-retirement.md)) reads `foreign-format` on a parked entry whose `entries.ended` reads `retire` and whose `entries.flip` reads false, and no row reads `format-mismatch` or `slot-unreadable`. `load-refused` reads `entries.load_refusal`, which
an owner's entry carries beside `entries.metadata` `unloadable`, and beside `open` on an attach that opened cold behind
the cold fallback's drop where its incarnation was handed the recovery status that recorded the drop, until that record
is retired or replaced (`Owner::report_entry_at` in `net/owner.rs`).
An entry that reads
`unsupported` refused its volume's root blocks: a root's version differs from this build's and its crc does not
check, the mark a damaged version field leaves, or a whole root of another version stands beside a valid root of this
one. On an `nvme` or `hdd` device whose metadata area is admitted as sealed blocks, a root of another version or
recorded layout whose crc fails is a torn write, reads as an invalid root and holds no attach (the sealed items of
[RB-blocker](RB-blocker.md#a-volume-whose-stored-format-this-build-refuses) state the rule), so there `unsupported`
names a block of another version whose crc checks; a root whose 512-byte sectors carry the write identities of two writes reads as an invalid root there as well, whatever its crc reads. On such an area a warm attach's root gate on a shard of shared reach judges a root of a longer unit on the 4096 bytes of its first read,
where its crc fails, so that root reads invalid and raises neither `unsupported` nor `foreign-format`
([RB-blocker](RB-blocker.md#a-volume-whose-stored-format-this-build-refuses)); on a shard of single reach whose two
nominal slots both read invalid, the warm attach reads that root whole, as a cold attach does, and refuses it the same
way. The host holds
the volume without formatting it. The shard counts in `shard-blocked` while the entry reads
`entries.phase` held, and that row names its procedure directly: open
[RB-blocker](RB-blocker.md#step-1-find-the-blocked-shard) at step 1 for the shard (index id
`RB-unsupported-volume`); where step 1 finds the shard's row and that row goes on through steps 2 and 3,
they read the owner the shard record names and send the entry to
[the section on a refused stored format](RB-blocker.md#a-volume-whose-stored-format-this-build-refuses). An
entry that reads `unsupported` in phase `recovering` or `withdrawn` at the shard record's tenure classes the shard
`recovering` or `withdrawn` where the owner's entry decides the class, and `shard-blocked` does not count it there.
An entry that names no tenure, as the one the host code builds for a hold over a root of an unsupported version,
joins no shard and sets no class: the shard's class is then what its record, its survey state and the entries that
join it give. `metadata-unsupported`
tickets the entry whatever class the shard reads, a class `blocked` that a hold or a survey state gives included;
open RB-blocker at step 1 the same way. An entry that reads `unsupported` in phase `starting` or `standby`
classes the shard the same way only at the record's tenure, and only `shard-recovering` can count it; in phase `closing` it fires no row.
Both open RB-blocker at step 1.

An entry that reads `entries.metadata` `foreign-format` holds a volume whose whole root another root encoding
version wrote, with no valid root of this build's version beside it. Every attach probes both root slots before any
other read, a restart or takeover whose shard record names a checkpoint included (the root gate that section of
RB-blocker describes), so the entry reads the same label cold and warm, and neither `unsupported` nor
`load-refused` arises for it. The one exception is the root of a longer
unit on a sealed area that the paragraph above names: a cold attach reads it whole and refuses, a warm attach on a
shard of shared reach reads it as invalid, and a warm attach on a shard of single reach whose two nominal slots read
invalid reads it whole and refuses as the cold attach does. On a shard of single reach (`Instance` or `Attached`) a bring-up whose authority stands ends as a fault
with no retirement request, since the record names no spare. For that fault the owner hands over no final status:
the bring-up meets it at a turn behind its setup steps, and of the ends for which the host code builds a status with an
entry, which RB-blocker's section lists, the one fault is a setup step's. A fault parks
no process either, so no supervisor has an entry of that end to publish: no entry of a host report reads
`entries.ended` `fault` beside the label for it, whatever the supervisor does, and a report with no
such entry shows nothing either way. Open RB-blocker at step 1 the same way. On a shard of
shared reach a bring-up whose serving machine stands parks with a retirement request:
`entries.serving` reads a state other than `withdrawn` or `closed`, and the shard's row reads `RetirementRequested`. On
either reach a bring-up whose authority withdrew with no flip request, or closed, holds with no request. On a shard
of shared reach the tenure that next attaches the volume raises it; on a shard of single reach that tenure ends as
the fault above while its authority stands, and raises none. Open RB-blocker at step 1 for the shard the same way: where step 1 finds the shard's
row and that row goes on through step 3, its step M1 tells the two apart. If M1 admits the standing request, M2
lists it and M3's checks pass, step M3 serves it through [RB-retirement](RB-retirement.md).
[Step M1](RB-blocker.md#step-m1-recognise-the-refusal) holds the `foreign-format` entries its rule names, with any
request standing and the volume retained, and escalates them; step M3 serves none of them.

An entry that reads `entries.metadata` `format-mismatch` holds a volume a cold attach refused for its recorded
layout: a root slot records another block length or prefix than the attach derived, or the two slots hold roots of
two format IDs; on a sealed area the label also reads for a root of this version under a longer unit, in slot A
or at a longer layout's slot B position, whose crc matched. On a shard of single reach whose metadata area is
admitted as atomic the label also reads where a root at another layout's position in the root area, the device's
first 32,768 bytes, verifies and carries the format ID of the record's pending or committed label, or another
format ID beside a nominal slot that holds a committed label's own valid root: a cold attach
that would format or reset, a warm attach over two invalid nominal slots, a warm attach under a committed
label whose valid nominal root carries the label's format ID and an attach under a committed label whose nominal
pair reads as another device each check those positions first, as
[RB-blocker's single-reach section](RB-blocker.md#a-single-reach-device-that-is-not-the-recorded-one) states. On
a shard of shared reach a warm attach's root gate
does not refuse on it and goes on to its load. On a shard of single reach a warm attach refuses on it at the two
nominal slots under no label or a pending label, and under a committed label where no nominal slot holds a valid
root of the label's ID or the two hold valid roots of two format IDs, apart from the pair
in which the root of the label's ID stands strictly above the other: the label takes that pair, a warm attach
goes on to its load over it and a cold attach whose session stands above the generation of the label's root
resets over it, the lower root's slot first
([RB-blocker's single-reach section](RB-blocker.md#a-single-reach-device-that-is-not-the-recorded-one) states the
pair and the holds that remain). Under a committed label,
where a valid nominal root carries the label's format ID, the warm attach on a sealed area goes on to its load; on
an atomic area it first checks the root area's other positions and goes on to its load only where no position
ends the attach. Where its two nominal
slots read invalid on a sealed area, the warm attach reads slot A's longer root where slot A's header records
one. A whole root there sends one probe to slot B at that layout's offset, and the gate decides the pair again;
with no longer root held, or one that decodes invalid, the attach reads the longer layouts' slot B positions as
a cold attach's scan does. It refuses on such a root at either read. The attach writes nothing, the bring-up holds and raises no retirement request. The shard
counts in `shard-blocked` while the entry reads `entries.phase` held. Open RB-blocker at step 1 for the shard the
same way: its step 3 routes the entry, read at the incarnation itself, where two things hold: step 1 finds the
shard's row and lets its pass go on through step 2, and a `format-mismatch` row is the first of step 3's rows that
matches. Step 3 then sends the entry of a shard whose record states single reach (`Reach::Instance` or
`Reach::Attached`) to [its single-reach section](RB-blocker.md#a-single-reach-device-that-is-not-the-recorded-one),
which lists the label's three causes on such a shard (a root at another layout's position that carries the
label's own ID, a nominal slot that records another layout than the area's, and valid roots of two format IDs,
in the two nominal slots, apart from the pair a committed label opens over, or, under a committed label, the
label's own in a nominal slot beside another ID's at
another layout's position), retains both root slots (on an atomic area the whole root area,
the device's first 32,768 bytes) and the record, and ends at an escalation that carries the device's
persistence unit where read and the `build.digest` of the last observed serving tenure's report, the last serving build's only behind step M1's check that the two digests are equal; it sends every other entry to step M1,
which says what the label shows on each area and ends at an escalation.

An entry that reads `entries.metadata` `slot-unreadable` holds a volume whose root slot could not be read: the
slot's probe read failed, which shows nothing about what the slot holds. On a shard of single reach under a
committed label it can also hold a volume with a damaged root slot: a slot that was read and holds neither a valid
root nor zeros alone, beside no valid root of the label's ID, ends a cold and a warm attach so, slot A first, since
its bytes can be the label's own root. Where a read fails, a cold attach ends so at the first slot
whose read failed, slot A first, whatever the other slot holds. A warm attach on a shard of shared reach ends so
only where the other slot holds a whole root of another root encoding version: the unread slot may hold a valid root
of this build's version, so no read decided the pair (the root gate that section of RB-blocker describes, which names
the code of both rules). On a shard of single reach a warm attach under no label or a pending label ends so at
the first slot whose read failed, slot A first, whatever the other slot holds. Under a committed label it ends so
beside no valid root that carries the label's format ID, and goes on to its load beside one. On such a shard under any label, where the two nominal
slots read invalid on a sealed area, a read of slot A's longer root that fails, or that a present device refuses
for good, ends so at slot A, and such a read at a longer layout's slot B position or of a slot B candidate ends so
at slot B; a refusal that reports the device lost ends the attach as a lost device, with no slot's label. The entry's label carries no slot. The attach writes nothing, the
bring-up holds, the refusal raises no retirement request, and the next
attach probes both slots again. The shard counts in `shard-blocked` while the entry reads `entries.phase` held.
Open RB-blocker at step 1 for the shard the same way: its step 3 sends the entry, read at the incarnation itself, to
step M1 where two things hold: step 1 finds the shard's row and lets its pass go on through step 2, and the
`slot-unreadable` row is the first of step 3's rows that matches. Step M1 reads the next
incarnation's entry and routes it by its own labels.

A warm attach on a shard of shared reach over a root pair that shows no format goes on to its load: a root whose
version field is damaged, a root block that is invalid, or a slot whose probe read failed beside any peer but a whole
root of another version; the paragraph above covers that pair. On a shard of single reach the volume label decides
the pair first, and a sealed area whose two nominal slots read invalid takes the wider root reads ahead of the load
([the single-reach section of RB-blocker](RB-blocker.md#a-single-reach-device-that-is-not-the-recorded-one)). On a
volume of another root encoding version in that state the load of a
checkpoint with a data unit ends `entries.metadata` `unloadable` with `entries.load_refusal` `stale-write`, so
`load-refused` fires for it. Where the shard record names a suffix longer than the present build's delta region,
the replay lists the region's end unread (`records` in `storage/recovery/delta_replay.rs`). The stage takes the
slot's own verdict first (`stage_warm` in `storage/volume/warm.rs`): a slot whose verdict refuses ends the load
with that refusal, `stale-write` for an inconsistency among its decoded units or the label of its guard's
refusal, which reads `unreadable` in place of `entries` by the rule of the final set where a block of
the suffix failed its read or its two reads returned other bytes. Where the verdict refuses nothing, the load ends `unloadable` with `unreadable` ahead of the stage's two
stale-write checks, with a data unit or without. `load-refused` fires for that label too. One failed device
read gives it as well, save the first read of a slot window that
[RB-blocker](RB-blocker.md#a-warm-load-held-on-a-unit-or-block-the-device-cannot-read) states in its item on a
lost data unit, and so does a unit or a block whose two reads returned other bytes, as
[the cold fallback](RB-blocker.md#the-cold-fallback-behind-an-unloadable-warm-load) states. RB-blocker's step 3
sends an `unreadable` entry to its [step K1](RB-blocker.md#step-k1-read-the-hold-and-escalate), which tells the
suffix past its region from the other causes. The cold fallback covers the `stale-write` of a checkpoint with a data
unit, and the suffix past its region where every read passed, among other refusals. The label does not say it: the
fallback
asks the cause `saved` or `limit` and each further condition of its section, and a slot of a later version reads
`stale-write` with no cause and holds. Behind its committed clear a
bootstrap that an incarnation reaches over the cleared record is cold
([RB-blocker](RB-blocker.md#the-cold-fallback-behind-an-unloadable-warm-load)); a load with an unread unit or
block stays held.
For `stale-write` on a volume last served by a build that writes another root version on the volume's area than
the present build, or whose version there cannot be read, open RB-blocker at step 1 for the shard the same way; for an
entry whose first match in step 3 is the `unloadable`/`stale-write` row (absent `entries.recovery.check`; read
[the unread-unit section](RB-blocker.md#a-warm-load-held-on-a-unit-or-block-the-device-cannot-read) first if
`entries.retention.unread_units` is above zero), where step 1 finds the shard's row and that row goes on through steps
2 and 3, its step 3 sends the entry to step M1, which tells such a volume (only if M1's reads establish the root
version each build writes there) from a volume last served by a build that writes the present build's root version
there. A stale write on a slot of the present build's format stays this guide's observation, but equal root versions
do not establish that cause. Step M1 states which version a build writes on an
area; two declared write ranges that differ show no other root on the volume. On an `nvme` or `hdd` device an equal root version
leaves a second cause beside damage: a block-write verdict that changed between attaches, which step M1 names.
On every device kind an equal root version leaves one more: a suffix insert that the load refuses, which step M1
names with the entry's `entries.load_cause` and `entries.retention`, fields whose values are consistent with it
and do not show it: a block whose checksum fails gives the same cause and counts.

## A warm load refused `unrestorable`

The label `unrestorable` reads for an entry the slot decode or the suffix withheld, for an entry the warm install
cannot restore and for the recovery clock's refused verdict, and the entry's cause tells them apart:
`entries.load_cause` reads `clock` where the warm stage refused the load on the recovery clock's verdict or the
warm install refused a pair the clock withholds, and `saved` or `limit` for every other check; the row
`load-refused-clock` fires on the cause `clock`. The clock's verdict gives the refusal only where no earlier
refusal stands, so an earlier refusal keeps its own label and cause, or none, under an untrusted
clock: where the slot's verdict refuses nothing, a load with an unread unit and a clock error reads `unreadable`,
and a load whose slot decode withheld an entry reads `unrestorable` with the cause `saved`. The label `units`
reads at two places. Where the checkpoint's own decoded rows hold more units than the pool's capacity and no
earlier rule of the slot's verdict refuses the slot (`entries`, `bounds`, `key`, `slot`), the slot's verdict
refuses `units` with the cause `limit` ahead of the clock's verdict, under either clock; that total counts every
decoded row of the checkpoint, also one that a later stage would omit. Where those rows fit, the `units` of the restored
entries is judged behind the clock's verdict and behind the conversion: a load whose restored entries pass the
capacity and that may hold a present pair reads `unrestorable` with the cause `clock` under an untrusted clock and
is held where no earlier refusal stands. Under a trusted reading the conversion can still refuse a pair
`unrestorable` with the cause `clock` or `saved`, and a kept row of the incarnation 0 `unrestorable` with the cause
`saved` for its incarnation; behind it the restored entries read `units` while they pass the
capacity, and a set within the capacity still meets the load's later checks. That `units` carries the cause
`limit` where the restored units pass the capacity also once the entries are left out that the load's reading
keeps as expired members, and no cause where they fit it then: the storage is sound and the load holds. Where
the conversion refuses more than one entry, an entry whose refusal holds decides the load's label and cause
ahead of one that the cold fallback covers, whatever their order in the load: a pair that the clock withholds
reads `unrestorable` with the cause `clock`, and an extent, tail or slot past the pool's geometry reads `bounds`
with no cause, also where another entry of the load reads `saved` or `limit`.
[RB-activation step 12](RB-activation.md#step-12-a-warm-restart-reads-a-trusted-clock) states the clock's
prerequisite and its preflight. On AArch64 the shipped reader trusts a reading only behind a recorded daemon
executable whose digest is an entry of its table of audited executables, which holds one entry, the build of
`crates/kestrike/clock-daemon/README.md`: behind another executable, or with no record, the reader reads untrusted.
Where the reader reads untrusted and no earlier refusal stands, a load of absent pairs and no failed data unit opens empty
with no operator, each kept entry `omitted`, never `expired`; a present pair or a failed data unit holds it
`unrestorable` with the cause `clock`. While an owner's reader reads the clock untrusted, a FILL ends as it ends under a trusted reading and its object is served by its monotonic deadline; a FILL that is published takes an absent
portable expiry pair (`Absent::Untrusted` of `portable` in `storage/portable/expiry.rs`) and is counted in the volume's own clock report
(`ClockReport::absent`) and in the owner entry's `entries.absent_pairs`. Recovery follows the pair stored at that
publication: no later load restores an entry whose stored pair is absent, whatever the clock reads at that load, and a load
whose conversion pieces all land with no refusal counts the entry in `entries.retention.omitted` of the owner's entry, with
every other entry it omits. The count tells how many such publications the tenure made, and the row `absent-pair` fires on the count's rise: read a load
behind an untrusted span as a cold start for the objects published in it.

A held entry, where one can be obtained, names the deciding cause and, beside the cause `clock`, the class of the
clock's reason at `entries.clock_class`, and no sub-reason. The warm stage, or the warm install at the pair it
refuses, records the clock's typed reason once, a class and its sub-reason (`ClockReason` in
`storage/portable/reason.rs`), in the attach's recovery report. The owner's entry and the held entry take the class
from that reason by one conversion (`ClockClass` in `failover/report.rs`), and it reads one of four words:
`missing-input`, `writer-order`, `contract` or `other`. An entry of the cause `saved` or `limit`, and an entry with no
cause, carries no class: the entry's bytes have no form for a class beside one of them, or for the cause `clock` with
no class. The open's printed reason carries the class and the sub-reason behind `cause=Clock`; tests and library
callers read the sub-reason, a lab build of the owner program prints it on its standard error, and no shipped command
prints it. A bring-up held on a refusal of cause `clock`
attempts one
line with the reason to a sink its caller owns (`bring_up`), and no shipped caller wires that sink: the supervisor
of owner processes ships on no tree. Outside test code `incarnate` (module `host::incarnation`) alone calls
`bring_up`, and a lab build of `kestrike-owner` alone calls `incarnate`, by its word `run`, which gives the line to
its standard error ([RB-activation step 9](RB-activation.md#step-9-serving-duties-hold-a-capture-policy-a-roll-cap-and-the-request-intake)).
The read of the line is `TBD - BLOCKS EXECUTION` until a shipped supervisor, or an equal caller, wires the sink, states where and
how long its output is kept and how it is read, and supplies a join that can be checked from the alarm's host, shard
and volume and the entry's tenure to the refusing owner's run (process id and incarnation); the agent's writer boot,
the tenure alone or the newest matching line is no such join. Where the line or the join is missing, partial or
ambiguous, take nothing from any line: stop reading it and escalate to `{escalation_owner}` through step C1, whose
escalation records the line as unread, or as missing, partial or ambiguous, and names no line.

The refused load leaves admission closed, the bring-up held where its authority carries no flip request, nothing
written to the device or the shard record by the refused load, and the checkpoint still named. What follows turns
on the cause the load recorded (`entries.load_cause`). Under the cause `clock` each next start is refused the same
way while the cause stands; this is no unattended cold fallback. Under `units` with no cause no fallback covers
the refusal, and each next start is refused the same way until its reading omits the entries that the refused
load kept as expired members: a reading whose earliest bound has reached their deadlines, one second later on a
stepped scale. That start opens where its other checks pass
([RB-blocker](RB-blocker.md#the-cold-fallback-behind-an-unloadable-warm-load) states who starts a held owner
again). Under the cause `saved` or `limit` with no slot
unit and no suffix block unread, the
cold fallback covers the refusal
([RB-blocker](RB-blocker.md#the-cold-fallback-behind-an-unloadable-warm-load)): where the owner's composition
calls it and each further condition of that section holds, the refusing tenure clears the named checkpoint and
a bootstrap that an incarnation reaches over the cleared record is cold; where the composition does not call it, a
condition is unmet or the clear does
not commit, the checkpoint stays named and each next start that reaches its bootstrap loads warm and judges it again.
That start is refused
the same way while what decided the refusal stands. Where a kept entry decided it, as a row of the incarnation 0
does under `saved`, a start whose trusted reading omits that entry as expired is not refused for it and opens
where its other checks pass. No step
deletes, formats or detaches saved state:
[RB-blocker](RB-blocker.md#a-volume-whose-stored-format-this-build-refuses) states the rule against formatting,
detaching or deleting a refused volume by hand. The link names that rule alone: an `unrestorable` label is no
ground for that section's remedy, the retirement of its step M3, whose own preconditions stand apart. Step C1
records what the host holds now and prescribes no act: this guide holds no mutating step.

A C1 record is the record that step C1 keeps for an entry in `{evidence_store}`, under the entry's key (writer host,
shard, volume, `entries.tenure`). A handler is one execution of step C1 for one arrival. Two arrivals that one person
or one program takes at the same time are two handlers. A handler names itself by the person or the program and by the
arrival it acts for, with its own time, so no two handlers write one name with one time: a claim or a naming whose
name or time this execution did not write is another handler's. The record holds the claim that created it; each alarm
record and handoff record attached to
it, with the fields read for the entry and their classification; each naming of a handler that completes it, with its
time; one current reference at most; each other reference as evidence, with what it is: a follow-up's, a send's beside
a current reference or beside the same reference marked unverified, a reference marked unverified, or the reference
of an escalation of the entry that is no escalation of this record; and each note that the outcome of a send is
unknown. Each reference and each such note that the handler of a send writes names that handler and, where it sent
under a naming, the time of that naming. A record under the key that reads but holds no claim, a claim or a naming
with no handler or no time, a handler, a time or a reference that cannot be read as one, more than one current
reference, a current reference that it also holds marked unverified, or a read that returns it with no version that
can be read, is
a record that cannot be read. Step C1's Precondition, Action and Deviation state which act writes each of them and
when. A write that attaches a record or adds evidence to a C1 record adds an item and changes no other; each write
that changes an item is a conditional write, and the act that makes it states its condition, on what the record holds
at the write or on the record's version, which the Required access row defines. A refusal of a write
that does not say that the write's own condition was unmet reads as a refusal for another cause. This step's own
record is the Evidence of one execution outside every C1 record. That execution alone writes it. A write of it waits
for `{evidence_store}` up to `{answer_wait}` and holds back no act and no send: where the store refuses a write of it
or gives the write no answer, the handler holds the record, the execution's next send carries it, and at the end of
the execution the handler records it on the arrival's ticket, which stays open with `{oncall}` until it is recorded,
or, for an arrival with no ticket, at the place the Deviation names for such an arrival's record.

### Step C1: Record the clock's observations on the refusing host

- **Effect:** READ-ONLY
- **Precondition:** an entry whose `entries.load_cause` reads `clock`, or an `unrestorable` entry whose
  `entries.load_cause` is absent or cannot be read, reached by the `load-refused-clock` row, by step G2 or by
  RB-blocker's step 3; or an alarm that step G1 recorded as uncorrelated, which runs this step's branch for it. Before
  the reads, take the acts below in order. An act that sends an escalation of its own ends the acts for its arrival,
  and so do the claim that act 4 writes and the attachment behind a verified reference. An act that names another act
  goes to it, and act 8 takes an arrival that act 6 or act 7 sends to it and no other. Each write that these acts,
  the Action and the Deviation make to a C1 record that stands names the record's claim, its handler and its time, as the
  Required access row states.
  1. An uncorrelated alarm gives no key: look for no C1 record for it and attach it to none. Run this step's branch
     for it and send an escalation of its own: the rule of one escalation for an entry applies to an alarm only once
     its alarm record carries a verifiable identity of its firing report.
  2. Every other arrival is an entry, and its key is (writer host, shard, volume, `entries.tenure`). For an alarm the
     firing entry of step G1 gives it. For a handoff the entry is the one RB-blocker's step 3 matched as `unloadable`:
     the entry RB-blocker's step 2 read, or, where another step routed the entry by step 3 with no step 2 of
     RB-blocker, as RB-blocker's step M1 and RB-hold-device do, the entry that step read. RB-blocker's step 2 reads
     neither `entries.tenure` nor `entries.load_cause`: read both from that entry in the report that the handoff
     record keeps whole and names by writer host, writer boot and sequence, as RB-blocker's step 2 records it, and
     from no other report, since each writer boot counts its sequence from 1; a report whose read has no answer at
     the Timeout's bound for it cannot be read. A handoff with no step 2 of RB-blocker
     behind it keeps no such report. Where the handoff record lacks the report or one of the three, or the report it
     keeps cannot be read, names in its own header another writer host, writer boot or sequence than the handoff record
     names, or holds no entry of the handoff's shard and volume that reads the fields the record holds as the record
     holds them, look up no report by a sequence alone: every field of the entry that the handoff record
     does not hold stays unread, `entries.tenure`, `entries.load_cause` and `entries.retention` among them. Take no
     field of the entry sent here from a later entry, one of the owner that RB-blocker's step 3 adds to its escalation, which
     waits for none, included. Where
     the `entries.load_cause` read here is `saved` or `limit`, this step's precondition does not hold for the entry:
     look for no C1 record, run none of this step's reads, record the cause with the handoff record and escalate as
     the `load-refused` row states, with the label and the cause. An entry gives that key only where its
     `entries.tenure` is read and names an activated epoch. An entry whose `entries.tenure` reads null, cannot be read
     or names an epoch no session activated gives no key: keep the fields read from it, look for no C1 record and
     attach it to none, run this step for it and send an escalation of its own, which says that the entry gives no
     key.
  3. Where the operator file does not state that `{evidence_store}` gives the search, each of the three writes,
     the record's version and the refusals of a write that names another claim, names none or finds no record as the
     Required access row names them,
     make no search, since the claim of act 4 and each
     later read of and write to a C1 record rest on them: the lookup is unread. Otherwise look in `{evidence_store}`
     for a C1 record under the key.
     A search that fails, or that
     answers with more than one record under the key or with a record that cannot be read, leaves the lookup unread.
     Behind a lookup left unread, join no C1 record and write to none, run this step for the entry and send an
     escalation of its own, which says that the lookup is unread, what left it unread and that it is the escalation of
     no C1 record.
  4. Where the search answers that no C1 record of the entry stands, claim the entry ahead of every read of this step:
     write the C1 record that claims the entry, names its handler as the handler that completes it, with the time, and
     holds this arrival's alarm record or handoff record attached, then run this step. The claim is one write that
     creates the record only where none stands under the key, and a handler sends it one time. Behind a claim that
     finds a record, that `{evidence_store}` refuses for another cause or that has no answer at the Timeout's bound for
     it, the handler searches again as act 3 does, one time: a claim refused for another cause or with no answer may
     have written the record, and the answer that a record stands can answer a second delivery of the one claim.
     Where that search answers with one C1
     record under the key that can be read, the handler joins it, as a handler does whose first search found one,
     unless the record is its own claim: behind each of the three answers, a record that
     names this handler with the time of that claim and holds this arrival's record is the handler's own claim, and
     the handler joins nothing and runs this step as the handler that claimed the entry. Any other answer, that none
     stands included, leaves the lookup unread, and the handler takes act 3's branch for it.
  5. A handler that joins a C1 record attaches its alarm's or handoff's record to it, beside each record the C1 record
     holds and in place of none, and classifies the new record's fields against it under the Action's inconsistency
     rule first, ahead of acts 6 to 8 and of the choice of how the escalation is delivered. Behind the attachment the
     handler reads the record once more and classifies the new record's fields under the same rule against each alarm
     record and handoff record that read shows, since another handler can attach a record between the search and this
     attachment. Of two handlers that attach so, the one whose attachment the store took second reads the other's
     record at this read, where the read returns the record, and names the difference, and the first may read no
     record of the other: a classification
     that names no difference shows no agreement with a record attached behind this read. A difference that this
     second classification finds is added to the C1 record as the Action's rule names
     an inconsistent report, with the fields that differ, and is part of the new record's classification in each
     later act. That read takes the Deviation's rule for a read of the record, as each read of acts 6 to 8 does.
  6. The record's current reference is the reference of the escalation that the record names as its own under the key:
     the Deviation writes it where the record's escalation is sent, and act 8 writes it behind an acknowledgment. A
     follow-up's reference stays in the record as evidence of that send and is no current reference until act 8 writes
     it as one behind `{escalation_owner}`'s acknowledgment of it. The record names one handler at a time as the
     handler that completes it, with the time of the naming: the claim names its handler, and act 8 names a later one.
     A naming stands from its time until the Deviation writes into the record the reference of an escalation or a
     follow-up sent under that naming, or that the outcome of such a send is unknown, and no longer than the Timeout's
     bound for a naming. A naming that stands no longer stays in the record as evidence, with its handler and its
     time, and holds back no send. The handler notes the time, on its own clock, of its first read in this execution
     that shows a naming of another handler standing, whether it waits at that read or not; the Timeout's bound for
     its wait runs from that read as elapsed time, on a clock that no step moves. Where the C1 record holds
     no current reference and a naming of another handler
     stands, the joining handler sends no escalation of its own and waits while a naming of another handler stands,
     that naming or a later one: the handler the
     record names completes its reads and sends its escalation, whose reference the Deviation writes at the send.
     Inside that wait the joining handler reads the record at least once each `{answer_wait}`, each read ending before
     the next starts, and once more at the end of the wait. Where the record holds a current reference, at the join or
     inside that wait, go to act 7. Where the record holds no current reference and no naming of another handler
     stands, at the join or at the end of that wait, the record leaves unknown whether an escalation was sent: go to act
     8 with no further wait. Where a read of the record shows no current reference and a naming of another handler
     standing, that naming or a later one, at or behind the Timeout's bound for a joining handler's wait, the wait
     ends, and a return to acts 6 to 8 behind that bound starts none: the handler writes no more to the C1 record,
     completes this step's reads for the
     entry and sends an escalation of its own as a send behind an unread record does, with the words that another
     handler's naming stood at that read, with that handler, the naming's time and the times of the read and of the
     bound, in place of the words
     that the record was unread and what left it unread. The last read of a wait starts no later than the bound and
     waits for its answer as each read does, and what it shows decides the branch; where the bound passes between two
     reads of that wait, no further read of the wait starts, and the last completed read decides as a read at the
     bound does, with its own time. Each read of the record in acts 6 to 8, the reads of that wait, the read at act 8's
     question and the read of a return to acts 6 to 8 included, takes the Deviation's rule for a read of the record: a
     read that leaves the record unread ends the acts, and the execution sends as behind an unread record.
  7. Where the C1 record holds a current reference, verify it before it holds back an escalation: it is verified where
     `{escalation_owner}` acknowledges the escalation it names as this step's escalation under the record's key.
     The reference put to `{escalation_owner}` is the one that the handler's latest read of the record gave, a read
     behind every write this execution has made to the record: where the execution has written behind its latest
     read, it reads the record once more first. Where that read shows no current reference, the handler takes act 6
     from that read as it takes it at the join, and that is no return to acts 6 to 8 as act 8 counts one.
     Behind a verified reference, attach the new record with its classification to that escalation, and with it each
     other alarm record and handoff record that the handler's latest read of the C1 record shows, and run the host
     reads no second time. The attachment goes to `{escalation_owner}` under the verified reference and the record's
     key. It is no send of the Deviation: it takes no read of the record ahead of it and writes no reference. An
     attachment that `{escalation_owner}` refuses, or does not confirm at the Timeout's bound for it, is sent no
     second time: the handler sends one follow-up for the record at once, as the Deviation states a send for a C1
     record, with each record the attachment held, the new record's classification and the words that the attachment
     under that reference is unconfirmed. That follow-up takes no read of the record ahead of it, and no naming and no
     reference holds it back.
     A reference that `{escalation_owner}` denies, or acknowledges for another key, holds back nothing: it stays in the
     record marked unverified and is its current reference no longer, no later arrival verifies a reference so marked,
     and the handler goes to act 8. At this act those two answers alone set the mark, by one conditional write under
     the condition on the record's version that act 8 states for its one write, taken from the read that gave the
     reference put to
     `{escalation_owner}`: the write changes the record only where the record's version is the one that read
     returned, so where no write has reached the record behind that read. Where the condition is unmet the
     mark is not set, and the handler goes to act 8 the same. Every other answer inside the Timeout's bound that does
     not verify the reference, and a question unanswered at that bound, set no mark and leave the reference current:
     the handler goes to act 8.
  8. Read the record, and behind a read that returns a record that can be read ask `{escalation_owner}` for this
     step's escalation under the record's key. That read, the read at the question, ends ahead of the question, and
     the handler notes what the record holds and the record's version from it. Where that read shows no current
     reference and a naming of another handler standing, no question is asked: ahead of the Timeout's bound for a
     joining handler's wait the handler takes act 6 from that read as it takes it at the join, which is no return to
     acts 6 to 8 as this act counts one, and at or behind that bound act 6's rule for a read at that bound holds, so
     the handler writes no more to the C1 record and sends an escalation of its own as act 6 states. The
     question accepts an escalation of this C1 record
     alone: an escalation of the same entry that another step or another guide sent, or that this step sent as the
     escalation of no C1 record, is added to the C1 record as evidence and holds back nothing. This act makes one
     write to the record behind its question, the conditional write that the Required access row names, which holds
     every change that
     the answer, or the lack of one, calls for: the mark on a reference the answer denies, the reference it
     acknowledges, the naming of this handler, the note that the outcome of an earlier send is unknown, and an
     escalation outside the record as evidence. The write changes the record only where the record's
     version is the one noted at the question, so where no write has reached the record behind
     the question. So an answer marks and replaces
     no reference that was written behind the question it answers. An answer that acknowledges as this record's
     escalation another reference than the record's current one, or that none stands, denies that current reference:
     it stays in the record marked unverified and is its current reference no longer. Where `{escalation_owner}`
     acknowledges one, write its reference into the record as the current reference, removing in the same write the
     unverified mark where that reference carries one, and go on as behind a verified reference. Behind every other answer, and behind no
     answer, the handler sends for the record only once the record names it: ahead of the reads it writes into the
     record that this handler completes it, with the time. The condition of a write that names this handler is
     both: the record's version is the one noted at the question, and no naming of another handler stands. The
     handler judges the second ahead of the write, from what the read at the question showed and from the time
     elapsed since a naming's time against the Timeout's bound for a naming, since `{evidence_store}` is given no
     clock, and sends no write where a naming of another handler stands; `{evidence_store}` holds the write to the
     first, under which the record holds what that read showed, and refuses the whole write, the mark on a denied
     reference included, where the version is another. Where either is unmet, the handler has changed nothing and
     returns to acts 6 to 8 as this act states below. Where the answer is that none stands, the handler so named
     completes that record's reads and sends its escalation with each alarm record and handoff record the record holds
     attached; the escalation names each reference the record marks unverified. Where no answer comes, or the answer
     leaves open which escalation under the key is this record's, an answer that names an escalation outside the
     record alone included, whether an earlier escalation went out stays unknown, and the handler so named sends no
     second escalation: the write that names it also holds that the outcome of an earlier send
     is unknown, a note that concerns no send under a naming and ends no naming, and the handler completes that
     record's reads and sends a follow-up under the
     record's key, with the same attachments, each reference the record
     marks unverified and the words that an earlier escalation may stand. The follow-up asks `{escalation_owner}` to
     attach it to the escalation of this C1 record that stands under that key, or to take it as the record's
     escalation where none stands. The Deviation states where the reference of each of these sends is written. A
     handler whose write of this act finds its condition unmet has changed nothing and sends nothing: it takes acts 6
     to 8 again at once, from the record as it stands, and waits only where act 6 waits. An execution
     returns to acts 6 to 8 one time, from a write of this act whose condition is unmet or from the Deviation's read
     ahead of a send. Where either would send it back again, it writes no more to the C1 record, completes this step's
     reads for the entry and sends an escalation of its own, which says that another handler held or changed the
     record at both tries, that an earlier escalation may stand and that it is the escalation of no C1 record.
- **Target proof:** the host whose report carries the entry, or for an uncorrelated alarm the writer host its series
  names, and, on it, the owner process of the entry's volume, or of the series' volume; its segment and its marker
  device, on the paths that owner process passes to `SegmentV2::open` (by default `DEFAULT_SEGMENT` and
  `DEFAULT_MARKER`), with the settings and the user it takes; and the clock contract its configuration holds.
- **Action:** read what the host holds now, as it stands and with no process stopped or started, and record each as an
  observation: the host's architecture, and the three reads of the preflight of RB-activation step 12: whether the
  segment is readable; whether the marker device is readable and its marker equals the one the segment's snapshot
  records; and whether a fresh trusted reading inside the clock contract stands behind a writer's update. The three
  reads are an operator's probe: the word `clock-probe` of the image inspector, `kestrike-inspect clock-probe`, with
  the words [reading the clock probe](README.md#reading-the-clock-probe) states and the access RB-activation step 12 names. For the third read it opens the segment and the marker
  device behind its own start, waits for a snapshot whose `as_of` lies at or after its reader's first clock
  bracket, and compares the reading's width with the contract's maximum uncertainty; it opens both files for
  reading, each without waiting for another process, reads the host's clocks, and takes the contract's maximum uncertainty and the scale, the read attempts
  and the suspend-bracket limit the cache's reader takes as its words, with no more access than the cache's
  process holds, and it constructs a reader over the two opened files by `SegmentV2::from_files` and takes its `read`. It prints a first line with
  the paths and the settings it took, the run's mode, the link of its time namespace and which of the two inputs
  opened, and one line for each read, and writes no file; the text of the module
  `clock_probe` in `crates/kestrike/src/bin/kestrike-inspect.rs` states its lines and its exit statuses. The probe runs
  in the time namespace of the clock daemon and of the cache's process, shown by the links that
  RB-activation step 12 names: the link the probe printed as the word `time-ns` of its first line, which is
  the `ns/time` of the probe's own process and no link of a shell, compared with the `ns/time` of the clock
  daemon and, where the cache's
  process runs, with that process's own `ns/time`, read under its process directory; the `ns/time_for_children` of
  the process that starts the cache, read as RB-activation step 1 reads a starter's link, is the compared link only where the cache's process does not run yet; a link
  that cannot be read, the probe's `time-ns=unreadable` among them, and a run that is not shown to share the
  namespace, reads each read blocked; an absent `ns/time` entry counts as one time namespace only where the
  process's `ns` directory lists another namespace entry and no `time`, as RB-activation step 12 has it, and
  an `ns` directory that is missing, cannot be listed or lists no namespace entry reads each read blocked. Where
  the segment's path or the marker device's opens as a pipe, the probe refuses the run at once, with status 2,
  one sentence on standard error that names the input and no line on standard output: the operator records the
  read of that input as blocked with the refusal's line, read 1 for the segment and read 2 for the marker
  device, and the run's other reads as blocked with it, and this step goes on. A read whose paths,
  settings or access cannot be shown to match the owner's reads blocked, and a blocked
  read, or one that reaches the Timeout's bound, is recorded as it stands and holds up no escalation. Record the
  fields the inconsistency rule reads before the clock's candidates: the entry's `entries.load_refusal` and
  `entries.load_cause` and, where it carries `entries.retention`, the account's `slot_withheld`, `unread_units` and
  `suffix_unread`. Record the account's `expired` with them; the rule reads it nowhere. Record beside them the entry's `entries.clock_class`, read from the entry that gave the cause, in
  the same report, or as unread where no report's entry gave the cause.
  Under the cause `clock` the refusal reads `unrestorable` and each of the three counts reads 0,
  since a load with a slot unit or a suffix block unread, and one whose slot decode withheld an entry, is refused
  ahead of the clock's verdict with another cause or none. A cause `clock` beside another refusal, or beside one of
  the three counts above 0, is an inconsistent report, and so is a later record of the same entry that reads a
  refusal, a cause, a class or a count of the account with another value than the C1 record read for it. That comparison holds
  for the values both records read: a field that one record reads and the other holds as absent or unread is no
  difference, and the value newly read is added to the C1 record as evidence, with the record that read it. The record
  names an inconsistent report as such with the fields that differ, the escalation carries it, as an addition to the
  escalation already sent where one stands, and the record keeps its cause unconfirmed: the clock's candidates, the
  label's other causes and the causes of the other refusals all stand. Under a cause that is absent or cannot be read,
  a `slot_withheld` above 0 shows the slot decode selected the refusal; a zero rules out an entry the slot decode
  withheld and leaves the other candidates standing; and an absent account leaves every candidate standing. An
  inconsistent report overrides that narrowing: beside one, no count shows or rules out a cause, a `slot_withheld` of
  0 included, and every candidate stands. For an alarm that step G1 recorded as uncorrelated, the host's architecture
  and the three reads are taken on the writer host the alarm's series names and nothing else is read: the entry and
  the four fields step G1 names, `entries.load_refusal`, `entries.load_cause`, `entries.retention` and
  `entries.tenure`, are recorded as unread, the account's `slot_withheld`, `unread_units` and `suffix_unread` with
  them, and so are the checkpoint the refused load read, its retained suffixes and the lineage of the retained state,
  since no read ties them to a load whose entry and tenure are unread; no field is taken from a later report's entry,
  and every candidate below stands. This step does not say which reading caused the refusal: the held report keeps the
  refusal's kind, its cause, `clock` or unread, and beside the cause `clock` the class of the reason the refused load
  recorded, and no sub-reason, and the refused process has ended. Beside them the entry carries the load's retention
  account where the load reached its deciding result, and nothing else of the reading the clock gave. The class is
  what the refused load recorded and no reading of this step, so where it is read it leaves the candidates of its own
  class alone and says what this step reads first. `missing-input`: the reader found its segment absent or short or
  could not read the marker device, or the load took a trusted reading with no monotonic sample ahead of it; it leaves
  the missing input, the unavailable marker and the missing sample, and reads 1 and 2 come first. `writer-order`: the
  reader does not vouch for the order of its writer's stores; it leaves the writer's order, and the host's
  architecture comes first. `contract`: the reading was wider than the contract's maximum uncertainty or its bounds
  were reversed; the class also holds a contract that does not decode or names another scale, which the warm load
  reaches only where the owner's own configured contract does not decode, since it converts under that contract alone
  (ONE-CONTRACT in `storage/volume/warm.rs`); it leaves the trusted reading that is too wide, and read 3's width
  against the contract's maximum uncertainty comes first, with the contract the owner's configuration holds. `other`:
  every other cause the reader gives, and a pair the clock withholds; it leaves the wrong marker, each reading outside
  the contract but the one that is too wide, and the withheld pair, and reads 2 and 3 come first; the writers of the
  retained state are read behind them whatever those reads show, since the withheld pair stays a candidate. A class
  that is unread leaves the candidates of all four classes, and beside an inconsistent report a class that is read
  leaves them too. The step names the candidate causes that the observations and the class leave, as candidates, and
  says so in the record:
  - a missing input: an input the reader cannot open at its construction stays absent for the reader's life on
    x86-64 and, on AArch64, until an owner's reader opens its two paths again ahead of an admission of a writer
    ([RB-activation check 12.1](RB-activation.md#step-12-a-warm-restart-reads-a-trusted-clock)), and
    a path created behind the process's start but ahead of the reader's construction is read; a segment short at
    a read reads as missing at that read, where one of its attempts was short, none of its attempts refused and
    the reader holds no snapshot: a short read fails its attempt ahead of every check of the header, and a reader
    that holds a snapshot judges that snapshot instead. A header refuses the read at once where its attempt's
    three reads were whole: one of another layout version as that version's cause, and one of the reader's
    version that gives a size below the segment's 80 bytes as missing, each behind the header's checks of the
    magic and of a nonzero generation. A refusal by either header of an attempt wins over the attempt's other
    header where that one shows a file being rewritten, the opening header's refusal wins where both refuse, and
    a refusal in a later attempt wins over a short read ahead of it; a refusal clears the snapshot the reader
    held. A header of another magic or of generation zero fails its attempt as a file being rewritten where the
    attempt's other header refuses nothing; a marker device absent or short reads as an unavailable marker,
    behind the reader's earlier checks;
  - the marker: an unavailable or wrong marker gives its own cause, behind the reader's earlier checks. A marker
    device the reader could not open at its construction reads so for the reader's life on x86-64, since the
    reader opens it once there; on AArch64 an owner's reader opens it again ahead of its next admission of a
    writer, and under an admitted process it reads so until that admission ends;
    one that is open and returns a short or foreign read reads so at that reading, and the next reading
    reads the device again where it passes the reader's earlier checks;
  - the writer's order on AArch64: the shipped reader trusts a reading there only behind a recorded daemon
    executable whose digest is an entry of its table of audited executables
    ([RB-activation check 12.12](RB-activation.md#step-12-a-warm-restart-reads-a-trusted-clock)); the
    table holds one entry, and a reader of a build whose table holds none reads untrusted there with the daemon or
    without it, so a warm load there that may hold a present pair is refused; it is the cause only where
    every earlier check of the reader's verdict passed. The same cause reads where no record
    stands, the record is refused, the recorded process ended or was replaced by a build outside the table:
    the probe's member `writer` names which, and `crates/kestrike/clock-daemon/README.md` says what stands
    behind each word. Each act that readme names beside a word changes the host and is no part of this step,
    which reads alone: the escalation carries the word;
  - the writer's order on x86-64: the shipped reader trusts no reading there across a change of the status-change
    time of the segment's file, and none over a file on another file system than a tmpfs
    ([RB-activation check 12.14](RB-activation.md#step-12-a-warm-restart-reads-a-trusted-clock)); it is the
    cause only where every earlier check of the reader's verdict passed, and it reads at a reading across which
    that time moved: where the daemon started again at that reading, where another program writes the segment's
    file, or where the file was removed or its mode or owner changed; and it reads at every reading where that file stands on another file system than a tmpfs (`stat -f -c %T` on the segment's path, run in the owner process's mount view, prints the type), until the segment stands on a tmpfs and the owner process has started again;
  - a reading outside the contract: a status other than synchronized or free-running, a passed void-after
    instant, disruption support off, no snapshot behind the reader's floor, a segment of another layout version,
    a reading in the future or a malformed body, a bound that overflows when grown included, no consistent
    snapshot read, or a failed or inconsistent clock read or a suspend bracket wider than its limit; a trusted
    reading wider than the contract's bound reads as too wide for that reading;
  - a pair the clock withholds: under a trusted reading inside the contract, the warm install refuses the load on an
    entry that the tenure's coverage keeps and whose pair recovery withholds for a cause other than expiry: a
    deadline that reaches the whole-second clamp, or a backward step between the writer's clock and this host's,
    where the reading's latest bound lies below the earliest bound the pair was written from. Where the writer's
    clock ran ahead at that pair's publication, each right clock reads the pair as a backward step until true
    time has caught up with it: each start is refused for as long as the writer's clock was ahead, counted from
    the pair's publication, less the widths of the two readings and whatever the pair's lifetime, and from then
    on the load opens and that entry lives longer by the error. A pair with no
    portable deadline and an entry the coverage excludes are left out of the load and refuse nothing. Of the pairs
    the conversion reads expired, one whose deadline lies at or below the reading's earliest bound, less one second
    on a stepped scale, reads finally expired: the load leaves its entry out, and it refuses nothing; a malformed
    pair is refused ahead of that verdict, whatever its deadline, with the cause `saved`. Once every conversion piece
    of the load has landed, the owner's report counts an entry skipped as finally expired in
    `entries.retention.expired`, apart from `entries.retention.omitted`, which counts the other entries the load's
    conversion skipped. Among those other entries are the members of a shared tail page that have no readable
    place, beside the ones with no portable deadline and the ones the coverage excludes. The contract's unit of
    `entries.retention.omitted` says that beside a null `entries.retention.expired` it holds the finally expired
    entries too. Where a tenure of the load wrote a recovery line, that line counts the tail members again at
    `omitted-places`; a load that is refused writes none. A deploy gate that watches a restart or a handoff of the shard halts `load-damage` on
    `omitted` above 0 and on no count of `expired` ([RB-wave](RB-wave.md) step 5 states when); in a load that is
    refused during its conversion, both read 0. Every other pair the
    conversion reads expired is kept as an expired member at the whole second of the load's monotonic sample, and
    where that second reaches the `u32::MAX` clamp recovery withholds the pair as an overflow, which refuses the
    load; that second lies about 136 years into the host's monotonic clock. The three reads can pass on such a host,
    and the cause can lie on the host that formed the pair: the host that wrote the checkpoint; an earlier host of
    the retained state's lineage, since a warm install carries a pair into the next checkpoint unchanged; or a host
    that wrote a retained suffix, since a suffix insert carries a pair of its own and the warm load converts it too.
    So the escalation names the checkpoint's writer, that lineage and each writer of the retained suffixes as the
    deployment's records give them, or carries the words that they hold none or cannot be read;
  - under a cause that is absent or cannot be read, or beside an inconsistent report, the label's other causes as
    well: an entry the suffix withheld, an entry the slot decode withheld where the account is absent or unread, its
    `slot_withheld` reads above 0 or the report is inconsistent, and an entry the warm install cannot restore, each
    refused with the cause `saved` or `limit`, which no host read shows or rules out;
  - beside an inconsistent report, and for an uncorrelated alarm, whose refusal and counts are unread, the causes of
    the other refusals as well: a slot unit or a suffix block unread, which the warm stage refuses ahead of the
    clock's verdict as `unreadable` in two cases, where the slot's verdict refuses nothing, and where that verdict
    refuses `entries` by the rule of the final set, the slot's entries and its suffix's together, beside a
    suffix block unread; and the causes of each other label the `load-refused` row's condition names (`limits`,
    `memory`, `bounds`, `key`, `slot`, `overlap`, `units`, `entries`, `stale-write`, `unreadable`, `other-encoding`),
    none of which a host read shows or rules out. The record names each with the fields that differ or, for an
    uncorrelated alarm, with the words that the label is unread.

  These reads show the host as it stands now and nothing of the reading the refused process took, so a read that
  passes rules out no clock cause: the clock's causes that the class leaves stay candidates, and so does, under the
  class `missing-input` and under a class that is unread, a monotonic sample missing ahead of that reading, which no
  read shows; under a cause that is absent or cannot be read, or beside an inconsistent report, a read that passes
  rules out none of the candidates. Record any other cause as read.
- **Expected invariant:** each observation is recorded with its time, and each cause it leaves is named as a
  candidate.
- **Timeout:** read 3 waits for a trusted verdict of the probe reader whose reading is no wider than the contract's
  maximum uncertainty, up to the bound RB-activation step 12's Timeout names, which the probe takes as `--wait-ms`;
  where the change named no bound, or a bound of zero, the probe is given `--no-wait-bound` in the place of `--wait-ms`, and read 3 is recorded as blocked on a host
  where the wait applies, an x86-64 or AArch64 host on which the probe's reader opened both inputs, as the probe prints it
  there: `read=3 blocked` ahead of the reading's members, with exit status 1, and the members behind the word
  `blocked` are what the one sample showed and pass nothing; a run with no bound whose reading is untrusted and
  that no wait changes prints read 3 with its cause and no word `blocked`, and is recorded as failed: on either
  target at a segment of another layout version or with disruption support off, and on AArch64 where the
  recorded process lives with a digest outside the table or the probe's build holds a table with no entry, and on x86-64 at a reading whose cause is `UnorderedWriter` where the segment's file stands on another file system than a tmpfs; a trusted
  reading that is wider does not end the wait, and a wait that reaches the bound with no such verdict is recorded as failed at that bound: a reading that ends at the bound itself ended inside the wait, and one that ends past it is no verdict.
  On an AArch64 host the wait ends at once where the probe's reader finds a record whose process lives and whose digest is no entry of the table of audited executables (`writer=unaudited`), or where the probe's build holds a table with no entry: no verdict of that reader reads
  trusted there, so read 3 is recorded as failed, with the cause it gives: the reader's floor where no
  update of the writer stands behind the probe reader's construction, and the writer's order behind such an update,
  where every earlier check passes. Where the probe's reader cannot open the segment or the marker device at its
  construction, it takes one reading and waits for none as well: that input stays absent for the reader's life, so
  read 3 is recorded as failed at that reading. Each read of the host and each read of the owner that this step
  takes ahead of its escalation, the `ns/time` links, the `ns` listings and the owner's paths, settings, user and
  clock contract among them, has for its bound read 3's bound and one `{answer_wait}` behind it, counted from
  that read's own start, and of `{answer_wait}` alone where the change named no bound, or a bound of zero. The probe prints
  reads 1 to 3 together once its wait has ended, so the one `{answer_wait}` is the time of that print, and each line
  of it is its read's answer, by the rule of RB-activation step 12, only in a run that exits 0 or 1 with its whole
  report, the first line and the three lines `read=1`, `read=2` and `read=3`: read 3's line at the end of a wait
  that reached its bound is recorded as failed as stated above, and a run that exits with another
  status, that a signal ends or whose report lacks one of the four lines reads each of its three reads blocked,
  whatever lines it printed. A read so bounded that has given no answer once its own bound has passed counts as unanswered
  and as a read that cannot be read, is recorded as unanswered with the bound and holds up no escalation. The read
  of the deployment's records takes the same bound, from its own start: where it has given no answer once its bound
  has passed, the
  records count as records that cannot be read, the escalation carries those words and the read holds up no
  escalation. Each of the Precondition's two questions to `{escalation_owner}`, act
  7's for the acknowledgment of the current reference and act 8's for this step's escalation under the record's key,
  waits for its answer up to one bound, `{answer_wait}`, and a question unanswered at that bound reads as no answer
  and as no denial: act 7 sets no mark behind it, and act 8 leaves unknown whether an earlier escalation went out. An
  answer to act 7's question inside the bound that neither verifies the reference nor denies it ends the wait and sets
  no mark either. A naming stands for one bound from its recorded time, `{completion_wait}`, which is set at or above
  the bound of the reads of the host, of the owner and of the deployment's records and five times `{answer_wait}`
  together, with one such bound for the reads that start together and one more for each read that starts later,
  so that it covers the bounded waits on the named handler's
  path to the write that ends its naming: the answer to the write that names it, the one search that act 4 states
  behind a claim, the reads of the host, of the owner and of the deployment's records, its read ahead of the send,
  the send,
  and the write of the send's reference
  or of its unknown outcome. That sum leaves out the
  write of a send's reference as evidence where the conditional write of it as the current reference
  changed nothing, a return to acts 6 to 8 that a read ahead of a send calls for while the naming stands, the
  handler's own time between those waits and any difference between two handlers' clocks, so a
  naming can
  end at its bound while its handler still works: the read ahead of a send then holds back a send as the Deviation
  states, the follow-up behind a send with no reference and act 7's follow-up, which take no such read, can go out
  beside another handler's naming or current reference, and the conditional write of a send's reference puts a second
  escalation's reference beside the first. A joining handler
  waits for a current reference only while a naming of another handler stands, and no longer than `{completion_wait}`,
  as elapsed time on a clock of its own that no step moves, from its first read in this execution of a naming of another handler that stands: a later naming
  and a return to acts 6 to 8 start no new bound, so the waits of one execution on other handlers' namings take one
  `{completion_wait}` together, and the last read of a wait, which starts no later than that bound, can answer up to
  one `{answer_wait}` behind it. Each read of the C1 record, the Deviation's read ahead of a send and each
  read of the Precondition's acts 5 to 8 included, waits for its answer up to `{answer_wait}`, and a read unanswered
  at that bound leaves the record unread; act 2's read of the report that a handoff record keeps has the same
  bound. Each search of acts 3 and 4, each write to a C1 record, the claim of act 4
  included, each write to this step's own record, the attachment of act 7 and each send of this step wait up to
  `{answer_wait}` as well: a search unanswered at that bound fails, a write unanswered at that bound has no answer, an
  attachment with no confirmation at that bound is unconfirmed, and a send with no reference at that bound has
  returned none.
- **Deviation:** record the readings and escalate to `{escalation_owner}` with the entry, the architecture, each
  observation, each alarm record and handoff record that the entry's C1 record holds attached at the send and, where a
  pair the clock withholds stays a candidate, the host that wrote the checkpoint, the lineage of the retained state
  and each writer of the retained suffixes. Ahead of a send for a C1 record, read the record again, up to the
  Timeout's bound for a read of the record. That read, and each read of the record that the Precondition's acts 5 to
  8 make, leaves the record unread where it fails or reaches that bound, or answers that no record stands under the
  key, with more than one record under the key, with a record that cannot be read or with a record whose claim, its
  handler and its time, is another than the claim of the record this execution claimed or joined: write nothing more
  to the C1
  record, complete this step's reads for the entry and send an escalation of this execution's own, which carries this
  arrival's own alarm record or handoff record in place of the records the C1 record holds. Where the record is read
  and holds a standing naming of another handler, a current reference that this execution has not put to
  `{escalation_owner}`, or a note that the outcome of a send is unknown that another handler wrote behind this
  execution's latest question of act 8, or behind its claim where it has asked none, send nothing and take the Precondition's acts 6 to 8 as a joining handler
  does, one time as act 8 states. A naming that stands no longer holds back no send. A follow-up of act 7, or of a send that returns no
  reference, takes no such read. A write to a C1 record that `{evidence_store}` refuses for another cause than the
  write's own condition, or that has no answer at the Timeout's bound for it, is sent no second time and leaves the
  record unread for this execution from then on. A write that `{evidence_store}` refuses because it names another
  claim than the record under the key holds, names no claim or finds no record under the key is refused for such a cause. The execution writes no more to the C1 record and keeps what the
  write held in this step's own record, with the words that the write was refused or had no answer. Each send it makes
  from then on is a send behind an unread record and carries what the write held with those words: where it has sent
  nothing yet, it takes no further act of the Precondition, completes this step's reads for the entry and sends an
  escalation of its own, and where the follow-up of a send that returned no reference is due, it sends that follow-up
  as an escalation of its own, as stated below. Where the execution is the record's named handler, it neither ends nor
  extends its naming: the naming stands as act 6 states, a write of the send's reference or unknown outcome that had
  no answer ends it where that write applied, and each joining handler waits while it stands. The claim of act 4 takes
  that act's branch instead. Each send for a C1 record names the record's key and asks `{escalation_owner}` to attach the
  send to the escalation of that record that stands under the key, or to take it as the record's escalation where none
  stands. The request is what the handler asks: this guide holds no record that `{escalation_owner}` applies it and
  promises no single escalation under a key. A send behind an unread lookup names the entry's key as evidence, with
  the words that the lookup is unread, what left it unread and that it is the escalation of no C1 record, and asks for
  no attachment. A send behind an unread record does the same, with the words that the record was unread, what left it
  unread and that an
  earlier escalation may stand. So does the send that act 8 states for a second return, with that act's words. At the
  send, write the reference of the escalation into the C1 record that this execution claimed or joined, and the
  reference of a follow-up into that record as evidence of that send, beside the current reference where the record
  holds one. The reference of an escalation is written as the record's current reference by one conditional write,
  which changes the record only where it holds no current reference and does not hold the returned reference marked
  unverified. Where that write finds a current reference, which another handler wrote behind this execution's read,
  or the returned reference marked unverified, the execution writes its reference beside them as evidence of this
  send, replaces none and removes no mark. Each write of a send's reference ends the naming that the send went under.
  Where this execution claimed or joined no C1 record, because the entry or the alarm gives no key or the lookup is
  unread, write the reference into this step's own record and into no C1 record; behind an unread lookup, write the
  entry's key, the words that the lookup is unread and what left it unread beside it. Behind an unread record or a
  second return, likewise write the reference of the escalation into this step's own record and into no C1 record,
  with the entry's key and the words the escalation carries. A send that returns no reference at the Timeout's bound
  for it leaves unknown whether it went out. The execution writes no reference for it: into the record that takes its
  references, the C1 record or this step's own, it writes that the outcome of that send is unknown, with the time,
  which ends the naming that send went under as a reference does. It then sends one follow-up at once, which takes
  no read of the record ahead of it and which no naming and no reference holds back. The follow-up goes for the C1
  record where the send it follows went for that record and the record is not unread for this execution, and
  otherwise as an escalation of this execution's own, with the words of the send it follows and, where the record
  became unread behind that send, the words of a send behind an unread record. That form gives the follow-up its key,
  the record its reference goes to and its words of an unread lookup or record; its attachments and its request are
  its own: the follow-up carries the attachments of the send it follows, the time of that send and the words that
  that send returned no reference and may stand, and it asks `{escalation_owner}` to attach it to the escalation of
  that send alone where one stands, and to take it in that send's place where none stands. The follow-up's reference
  is written as evidence of that send into the record that takes this execution's references then. Where the
  follow-up returns no reference either, the execution sends no more: it writes into that record that neither send
  returned a reference, with the time of each, and the escalation stays owed. The arrival's ticket, the alarm's ticket
  or the ticket of the procedure that handed the entry over, stays open with `{oncall}` with that record; for an
  arrival that has neither, the place where `{oncall}` keeps that record is `TBD - BLOCKS EXECUTION`. The contact for an
  escalation that returns no reference at either send is `TBD - BLOCKS EXECUTION`. No read of this tree maps a
  retained checkpoint or suffix to the host that wrote it, since each names a session and no host: the escalation
  carries what the deployment's records hold of those writers, or the words that they hold none or cannot be read. The
  escalation names the held bring-up's line as unread, since its read is `TBD - BLOCKS EXECUTION`; where a line or its
  join to the refusing owner's run is missing, partial or ambiguous, the escalation says so and names no line. Where
  the inconsistency rule names the report inconsistent, the escalation carries the words that the report is
  inconsistent and the fields that differ. For an uncorrelated alarm the escalation carries, in the entry's place, the
  alarm record, its series, its time, the label of its row and the word uncorrelated, and names as unread the entry,
  the four fields step G1 names (its refusal, its cause, its account and its tenure), the account's `slot_withheld`,
  `unread_units` and `suffix_unread`, and the refused load's checkpoint, suffixes and lineage; for a `load-refused`
  alarm it names each label of that row's condition as a candidate, with the words that the label is unread. For an
  entry that gives no key the escalation carries the entry with the fields read from it and the words that the entry
  gives no key.
- **Retry or reconcile:** none, beside the one search that act 4 states behind a claim that finds a record under the
  key, that `{evidence_store}` refuses for another cause or that has no answer, the one return to the Precondition's
  acts 6 to 8 that act 8 states, the pass to act 6 that act 7 and act 8 each state behind a read that shows no
  current reference, which is no such return, the follow-up that act 8 sends in place of a second escalation where whether an
  earlier escalation went out stays unknown, the one follow-up that act 7 states behind an attachment that
  `{escalation_owner}` refuses or does not confirm, and the one follow-up that the Deviation states behind a send that
  returns no reference.
- **Rollback or roll-forward:** none.
- **Evidence:** the entry, its refusal and its cause and, where it carries `entries.retention`, its `slot_withheld`,
  `unread_units`, `suffix_unread` and `expired` counts, the host's architecture, the configured clock contract, the paths,
  settings and access the probe used, the exit status of its run or the signal that ended it, with the lines it
  printed, the word `time-ns` of the probe's first line and the link of each
  process it was compared with, the cache's own `ns/time` among them where its process runs, or, for each of them, the words that its `ns` directory lists another namespace entry and no `time`, with that listing, or the words that a link could not be read or that an `ns` directory is missing, cannot be listed or lists no namespace entry, each read with its time and its result, a blocked read and a read recorded as unanswered with its bound included, the candidate
  causes named and, where a pair the clock withholds stays a candidate, the writers and the lineage of the retained
  state that the deployment's records name, or, for each of the two, the words that they hold none or cannot be read;
  this arrival's own alarm record, or its handoff record where RB-blocker's step 3 sent the entry, with the
  writer host, writer boot and sequence of the report its tenure and cause were read from, or the words that the
  record keeps no such report, or that the report it keeps could not be read, names in its header another writer host,
  writer boot or sequence than the record, or holds no entry that agrees with the record's fields, and, where act 2
  read the cause as `saved` or `limit`, that cause with the words that this step ran no further for the entry; where
  this execution sent for a C1 record, each alarm record and handoff record that the send carried; each
  naming of a handler that completes the C1 record, with its handler, its time and,
  where it stands no longer, the reference, the unknown outcome or the bound that ended it, where this execution
  claimed or joined one; the cause as read (`clock`) or as unread; the class as read, one of `missing-input`,
  `writer-order`, `contract` and `other`, or as unread; where the inconsistency rule names the report
  inconsistent, the words that the report is inconsistent and the fields that differ; the C1 record's current
  reference, with `{escalation_owner}`'s acknowledgment of it where act 7 or act 8 obtained one; where this execution
  attached behind a verified reference, that attachment with its time, each alarm record and handoff record it
  held, the reference it went under and
  `{escalation_owner}`'s confirmation or refusal of it, or the words that none came, and, behind a refusal or no
  confirmation, the reference of the follow-up that act 7 states, with the words that the attachment is unconfirmed;
  each question of acts 7 and 8 with its time and its answer, or with the words that none came, and the words that no
  question was asked where this execution asked none; each reference the record marks unverified; the reference of
  act 8's follow-up with the words that an earlier escalation may stand; each reference of an escalation that a send
  of this execution wrote beside a current reference another handler had written, or beside the same reference marked
  unverified; each write to the C1 record that was refused or had no answer, with its time and what it held; each
  write to this step's own record that `{evidence_store}` refused or left with no answer, with what it held and the
  send, the ticket or the place that carried it; each send that returned no reference, with its time, the words that its
  outcome is unknown and the reference of its follow-up, with the time of the send it follows and the words that that
  send returned no reference and may stand, and, where its follow-up returned none either, the words that the
  escalation stays owed, with the arrival's ticket that stays open or, for an arrival with no ticket, the words that
  the place the Deviation names for its record is blocked; where
  this execution claimed or joined no C1 record, or sent an escalation of its own behind an unread record or a second
  return, the reference of the escalation it sent; each return of this execution to acts 6 to 8, with its time and
  what sent it back: a write of act 8 whose condition was unmet or the read ahead of a send; each escalation of the
  entry that another step or another guide sent, or that this step sent as the escalation of no C1 record; for an
  uncorrelated alarm, in the entry's place, the alarm record, its series, its time, the label of its row and the word
  uncorrelated, with the entry, the four fields step G1 names (its refusal, its cause, its account and its tenure),
  the account's `slot_withheld`, `unread_units` and `suffix_unread`, and the refused load's checkpoint, suffixes and
  lineage recorded as unread; for an entry that gives no key, the words that the entry gives no key; where the
  Precondition's act 3 or act 4 left the lookup unread, the words that the lookup is unread and what left it unread,
  with the entry's key and, where act 3 made no search, each of the search, the three writes, the record's
  version and the refusals of a write that names another claim, names none or finds no record that the
  operator file does not state
  for `{evidence_store}`; a claim of act 4 that found a record, that `{evidence_store}` refused for another cause or
  left with no answer,
  with its time and the answer of the search behind it; where a read of the C1 record, ahead of a send or in the
  Precondition's acts 5 to 8, left the record unread, or a read that decided at the bound of a joining handler's wait
  showed
  another handler's naming standing, that read with its time and what it gave, the time of the bound where the read
  decided at it, the words that
  the record
  was unread or that the naming stood at that read, the words that an earlier escalation may stand, and the entry's
  key; the time of this execution's first read of a standing naming of another handler, where it read one, and the
  version noted for act 7's mark and for act 8's write, each with the read that gave it; and the held bring-up's line recorded as unread, or as missing, partial or ambiguous with its join.
