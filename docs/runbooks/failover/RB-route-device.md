# RB-route-device: investigation guide for the device route

| Row | Content |
| --- | --- |
| Owner | `{runbook_owner}` |
| Revision | 93 |
| Status | DRAFT |
| Outcome | The operator knows whether the volume is lost, its served reads fail checks or a warm load read it twice with two answers, or a serving owner's Report has aged past its bound, and has opened the procedure its row names, or has recorded an observation. |
| Applies to / excludes | Every alarm row whose `route` is `device` and whose `runbook` is this guide. `hold-device`, `hold-recorded-holder`, `connect-slow` and `command-unanswered` name [RB-hold-device](RB-hold-device.md) directly. |
| Entry conditions | A device alarm fired, or an owner's record holds a line `standby-lacks`, which is recorded and read against the two configurations as below. |
| Global abort | A step would act: every action is a step of the procedure the table names. |
| Required access | `{report_viewer}`; `{state_dir}`; `{ec2_read_role}`; `{store_read_role}`; for step G3, read access to the image, granted with its handover. For step R1, read access to `{owner_config}` on the owner's host. For the line `standby-lacks`, read access to the decoded standby pair and to `{owner_config}` on both hosts: compare `volume_bytes` for `payload_units`, `keys_max` for `slots` and `object_bytes` for `largest_units`. `admitted` has no key: record `states false wants true`, and read the standby's start refusal, if it is available, for the reason. The decoder `kestrike-record`, for each store record that this guide decodes: built from `main`'s head and put on `PATH` as [reading a store record](README.md#reading-a-store-record) states, on a host that holds the native SPDK install the crate links. A host with no such install runs a copy of that build where it holds the shared libraries that section names; on a host that lacks one the read stops, as that section states. |
| Decision authority | `{oncall}` |
| Highest effect and overlays | READ-ONLY |
| Execution ownership | `{oncall}` |
| Verification | The procedure the table names is open, or the observation is recorded. |
| Escalation | `{escalation_provider}`; `{escalation_owner}` for a lone loss that step A1 of RB-correlated-hold does not admit and its section's escalation does not cover, and for the deviations of steps R1 to R3. |
| Entry points | `volume-lost`, `owner-report-stale`, `holds-refused` (page); `read-defect`, `read-failed`, `write-failed`, `read-failed-byte`, `write-failed-byte`, `unit-disputed`, `block-disputed`, `volume-slot-bound`, `volume-unjudged`, `serving-window-closed`, `owner-unstarted` (ticket). |
| Evidence | The alarm record, the fields read and what step G3 keeps, in `{evidence_store}`. |

An alarm confers no authority. A page never licenses a takeover, a replacement, a retirement or a hold release.

A restart over a lost or stalled volume holds, and the owner's host then reports itself unhealthy. A stall under
a serving owner holds nothing and leaves the bit true ([RB-hold-device](RB-hold-device.md)). The standbys of an
unhealthy host take over the held shard and keep each other shard of that host whose tenure the host's unhealthy
heartbeat lists on an active volume: it lists each tenure whose last Report is younger than the restart grace.
One heartbeat holds 128 entries, so on a host that serves more tenures the ones it leaves out move with the held
shard, and every shard of the host moves once its heartbeats stop.

An owner whose recovery line reads `fills-held` or `fills-waiting` above zero holds or delays its fills and serves
its hits. The state ends by itself: `until-first-publish-failed-unit` and `until-first-publish-left-out` with the
tenure's first Publish, and `until-log-opens` and an upload that waits behind a removal with the store's next
acknowledged write of the shard record.

An owner that starts to serve under a hold writes one line to the same standard error,
`fills-open g <g> a <a> at <tick>`, in the turn in which that hold ends. The line needs no GET and no recovery line:
where the clients only upload, it is the one line of the two. It names the tenure and a tick on the clock of the
recovery line's spans, and from that turn on no upload waits for the hold. It stands behind a recovery line that names
the hold and ahead of one that reads `fills-held 0 none`. A tenure that ends under its hold writes none.

Where a hold `until-log-opens` stands for longer than a view period with no `fills-open` line behind it, one of two
things keeps the log closed. The store does not answer the owner's writes, which the recovery line's `silent-asks`,
`slow-store-calls` and `longest-store-call-us` and the entry's `store` counts show: go by
[RB-store-degraded](RB-store-degraded.md). Or the open loses the log's local lock to the owner's other work at each
try, which sends the store no request and raises none of these counts: the length of the hold alone shows no fault of
the store. Record the recovery line and the counts, and where a minute passes with no `fills-open` line, escalate to
`{escalation_owner}`.

An owner writes one line to the same standard error when it finds that its named
standby states a limit that fails against its own, or states none that fails any more:
`standby-lacks g <g> a <a> host <host> limit <limit> states <value> wants <value> at <tick>` and
`standby-holds g <g> a <a> host <host> at <tick>`. It compares the limits that the standby states in the volume
record with its own storage's in each view that reads both records, and writes in the view in which the answer
changes. A tenure that starts beside such a standby writes the line anew. The two records that the owner compares
need not describe the same instant. Opposite lines can follow each other at once: use the later line as that
tenure's last observation of that host, with one exception. The owner keeps one host that it named short, and where
it names a second one, the first gets no `standby-holds`. `limit` is the first one that fails, by its name in the
pair's line of `kestrike-record`. `states` is the standby's value and `wants` is what the comparison asks: the
owner's value, and for `admitted` always `true`. A standby that states no limits is not compared and gets no line: a
target planned for `nvme` or `hdd` states none.

Behind `standby-lacks` the owner serves as before, and a planned handoff to a standby that states
such a limit resumes `resumed-target` where this comparison decides it: another end, as the deadline, can come
first. A takeover skips this comparison: that host can come up with an
empty cache, since its load refuses a checkpoint that passes its limits and the cold fallback can drop
it. No wrong byte is served. Record the line, and compare the standby's configuration with the owner's:
`payload_units` follows `volume_bytes`, `slots` follows `keys_max` and `largest_units` follows `object_bytes`
([What one owner holds](../../sizing.md#what-one-owner-holds)). `admitted` names no key: it fails where the
standby's own start refused its plan.

On a drive that several owners share, which no shipped program starts, an alarm's volume is one owner's range: its name
is the drive's `vol-` and 14 digits, then the count of the ranges and the range's index. The provider holds no volume of
that name. One range's alarm speaks of one owner; alarms of every range of one drive together point at the drive. An
owner that ended on hold beside others that serve goes to
[RB-hold-device](RB-hold-device.md#one-owner-of-several-that-share-a-drive).

The recovery line is written once, with the first complete hit of a tenure that serves, so a start whose warm load was
refused writes none: its counts stand in `entries.retention` and in the owner's open line, and
[RB-blocker](RB-blocker.md#a-warm-load-held-on-a-unit-or-block-the-device-cannot-read) reads them. RB-blocker also reads
`suffix-tails`, `failed-reads` and `failed-read-units`. The other fields, one row each:

| Field | What it holds | What a person does |
| --- | --- | --- |
| Tenure `recovery g <g> a <a>` | The tenure that wrote the line, as `entries.tenure` reads it. | Hold it against the shard record's `(g, 2E)` first. A line of an earlier tenure says nothing of the tenure that serves now. |
| Name `volume <name>` at the line's end | The volume of that tenure, or the range's name on a drive that several owners share, whose lines all go to one standard error. | Find the shard record by it, ahead of the tenure: two owners of one drive can write the same `g` and `a`. |
| Span `initialization` | The span from the attach's first tick to the end of the load. Each of the six spans reads `<start>..<end> operations <n> rows <n>` in ticks of one clock, with `-` for an end that the line came ahead of or a span that never began. | Where the first hit came late, find the longest of the six spans and record it with the row `first-hit-slow` of [RB-route-recovery](RB-route-recovery.md). |
| Span `adoption` | The owner's take-over of its helpers' results; `operations` counts them. | As `initialization`. |
| Span `replay` | The span up to `live`; `rows` counts the entries taken into the index. | As `initialization`. |
| Span `first-safe-hit` | The first complete read at `live`, the event that writes the line. | As `initialization`. |
| Span `retained-readiness` | The moment a restored entry could first be read; `rows` counts the restored entries. It reads `-..-` where the start restored none. | As `initialization`. |
| Span `fill-readiness` | The first payload write at `live`. It reads `-..-` where the first hit came ahead of it. | None for `-..-`: the line is not written again when a fill follows. |
| Count `installed` | The entries that the warm load restored, those among them that read expired included. | Where it reads 0 and the shard record named a checkpoint at the start, read `omitted` and `expired`, and take the shard as started cold. |
| Count `omitted` | The entries that the load left out because they carry no expiry pair, because the shard's coverage of its INVALIDATEs names them, or because the load has no usable tail unit for a member of a shared tail page. | None for a few. The total names no cause. Where it reads most of the load, go by the row `absent-pair` of [RB-route-recovery](RB-route-recovery.md) only where `entries.absent_pairs` rose in the tenure that saved the entries. |
| Count `expired` | The entries that the load left out because their deadline had passed. | None. |
| Count `failed-units` | The units of the checkpoint slot that failed their check. The entries with a row on a failed data unit are lost, and fills wait for the tenure's first Publish. | Go by the row `retention-damage` of [RB-route-recovery](RB-route-recovery.md), which fires once for the tenure. |
| Count `unread-units` | The data units of the slot that the device could not read and that the load gave up, with the entries on them. | As `failed-units`. Where two tenures in a row read above 0, that row names the escalation to `{escalation_provider}`. |
| Count `suffix-damage` | The suffixes with a damaged block in their recorded history. A load that finds one is refused, so the line reads 0. | Above 0 the owner served over a history that it had to refuse: keep the line and escalate to `{escalation_owner}`. |
| Words `suffix-ends` | What stood at the block where each log that the load read to its tail ended, one word a log, joined by commas, and `-` where it read none. `blank`: the block reads zero at its head, as a block that was never written does and as a written block that was zeroed does. `header`, `chunk` or `content`: the block holds bytes and fails that check. `unread`: the device returned no block. | Nothing for `blank`. For another word behind a tenure that ended by plan: the records of that block and of those behind it were not restored, and no count holds them; keep the line and escalate to `{escalation_owner}`. Behind a power loss or a kill the word is the torn end that the design expects. |
| Count `suffix-dropped` | The inserts behind such a damaged block. The line reads 0 for the same reason. | As `suffix-damage`. |
| Count `suffix-unread` | The journal places that the load could not read. A load that has one is refused, so the line reads 0. | As `suffix-damage`. |
| Count `slot-superseded` | The checkpoint's entries that a later journal record replaced. | None: it is the journal's ordinary work. |
| Count `slot-withheld` | The checkpoint's entries from a session that the load does not admit. A load that has one is refused, so the line reads 0. | As `suffix-damage`. |

## Decision table

| Alarm | Severity | Means | Read first | Procedure |
| --- | --- | --- | --- | --- |
| `volume-lost` | page | The loop reads an active volume lost: EC2 state `error` on `loss_ticks` (2) consecutive complete observations. For a record of shared reach, a loss alone provisions a replacement while the shard's generation is below the last one a replacement can activate, and none at that generation, and a loss beside another impaired or lost volume holds it; a record of `Instance` or `Attached` reach is retained for every state of a volume alone (`loss::decide`): its row reads `LossUnconfirmed` until the loss is decided and then, while its owner's host answers, `Protected`, or `Initial` at `E = 0`; while that host does not answer, outside the loop's warm-up, the row stays at `LossUnconfirmed`. Where the evidence of a lost tenure stands beside it (`loss::single_reach`), the row reads `Replacing`, `ReplacementHeld` or `ReplacementExhausted`. The alarm reads a zone count (`zones.volumes.lost`), which counts each of these cases, and names no volume. The count takes the active volume of every shard the tick read by that volume's health, whatever state the shard's row reads (`Builder::shard` in `failover/report/status/build.rs`), and the plan reads a retirement request ahead of the receipt and of the volume's health (`assess` in `failover/zone_loop/plan.rs`). So a lost volume whose owner's entry requests retirement counts here while its row reads `RetirementRequested`, and while the row reads so the plan advances no replacement for the shard (`replacements` in the same file). | the shard rows' `state` (`Replacing`, `ReplacementHeld`, `LossUnconfirmed`, `ReplacementExhausted`, or `RetirementRequested` in front of a lost volume); the zone's volumes joined with their status checks, and the id of each one in state `error` (step G1); the rows of the table in step G1's Deviation, which judge each recorded volume; the count is `zones.volumes.lost`, which `status.json` prints as `part.volumes.lost` beside the other three counts of volumes by health ([reading the reconciler status](README.md#reading-the-reconciler-status)) | A row that reads `Replacing` or `LossUnconfirmed`: [RB-correlated-hold](RB-correlated-hold.md#a-volume-lost-alone). A row that reads `ReplacementHeld`: [RB-correlated-hold](RB-correlated-hold.md), from its step 1. A row that reads `ReplacementExhausted`, which `replacement-exhausted` pages as well: [RB-correlated-hold](RB-correlated-hold.md#an-exhausted-generation). Each recorded volume goes by the table in step G1's Deviation, behind the row's procedure: where a row of that table says lone loss, [RB-correlated-hold](RB-correlated-hold.md#a-volume-lost-alone), whose escalation applies. A row that reads `RetirementRequested`: the lost volume can be its active volume, and no replacement advances while the request stands, so [RB-retirement](RB-retirement.md) serves the request, which its Entry conditions admit by the row's state, and whose step 3 first holds, at no exit and whatever the list reads, a `foreign-format` request that [RB-blocker step M1](RB-blocker.md#step-m1-recognise-the-refusal) holds. Step 1 of [RB-correlated-hold](RB-correlated-hold.md) lists the row with the zone's impaired and lost volumes and reads `replacement#<shard>` behind it: for a request that step 3's first decision holds, that procedure's steps 1 and 2 read and record only, release nothing and escalate, and its step 4 leaves the shard's receipt held; for every other request, with two or more volumes in that list, or with a receipt that reads `held: true`, that procedure goes on from its step 1 beside the retirement. Behind the `RetirementRequested` row its steps 1 to 3, which write nothing, run as they stand, and [its step 4](RB-correlated-hold.md#step-4-release-the-hold), the release, runs on shared reach for every held receipt one generation above the shard record once its step 3 found the shard's active volume lost and the Target proof holds: the retirement takes no exit beside a held receipt until that release, and where no diagnosis found the active volume lost the hold stays and the request goes to that procedure's escalation. With the row's volume alone in the list and no held receipt, step 1's invariant of two volumes does not hold and its Deviation, which speaks of a held replacement, does not apply: record the list, stop that procedure there and follow [RB-retirement](RB-retirement.md) alone, beside the rows of step G1's table for the volume. |
| `volume-unjudged` | ticket | The zone's status counted a volume that a record names with no health (`zones.volumes.unknown`) on 36 statuses in a row: a shard's active volume, the spare its record names, or the volume that a receipt of a later generation than its shard record records as created, each while its own record reads short of retired; on a tick whose loss judgements look it up, the count also takes a listed volume with no status value that no read record names and whose own record reads short of retired. The loop gives a volume no health where a complete listing leaves it out, as it does a deleted volume, and where it shows the volume in a state other than `error` with no status value: the status `insufficient-data`, or no row in the status listing. A volume in state `error` reads by its state and counts here on no tick. EC2 runs its volume status checks every 5 minutes, which is 30 statuses at the default tick of 10 s, so a new volume's wait for its first check stays inside the window and 36 leaves a minute, unless six failed listings stand directly around that wait or a second volume's wait overlaps it; a replacement's created volume counts from the first tick whose loss judgements read it; the window is assumed, since the catalog counts statuses and each zone sets its own tick. A status whose volume listing failed counts every read shard's volume and counts toward the row, so a listing that fails now and then ends no run; one that fails on 36 statuses in a row raises this row beside `volumes-unread`, which came at the sixth. A status of a tick that left a shard unread (`zones.flags.store` false) counts toward the row where it counts a volume and is skipped otherwise: the count takes the volumes of the shards the tick read, so a zero beside an unread shard does not show that the condition stopped. While an active volume has no health the loop decides no loss for it and starts no replacement, and its shard row reads as it does above an available volume. While any volume the row counts has no health, a lone loss of another shard stays `LossUnconfirmed`. The row reads a zone count and names no volume. A directory file that keeps the shard rows of another zone raises it as well, since the zone's listing shows no volume that those rows' records name ([the reconciler guide](../../agents/reconciler.md#directory-file)). | `zones.volumes.unknown`, which `status.json` prints as `part.volumes.unknown` beside `complete.volumes` ([reading the reconciler status](README.md#reading-the-reconciler-status)): record it with the document's `tick`. While this ticket is open the row raises nothing more for the zone, since a further volume with no health only raises the count. Read the count again at each look, and take one above the recorded count as a new ticket. Where a document prints `complete.store` false, do the same for each count above zero that follows a document with a count of zero. Then the zone's volumes joined with their status checks (step G1): each volume in a state other than `error` whose status prints `none` or `insufficient-data` is a listed volume with no status value, and `kestrike-reconciler verdict`, where the reader holds the access of [RB-control-plane step 2](RB-control-plane.md#step-2-confirm-static-behavior-during-a-control-plane-outage), prints `verdict=none` for the same volumes and no line for one that the listing leaves out. Then each shard record's `active:` and `spare:` lines (step G1), and the `phase:` line of each `replacement#<shard>` whose `generation:` stands above its shard record's: a volume that one of them names and the joined listing does not show is a volume the listing leaves out | Where the document prints `complete.volumes` false, the count says nothing of one volume: take it again from the next document that prints true, and where no later one does within six statuses, `volumes-unread` holds the case ([RB-control-plane](RB-control-plane.md)). Observation where a later status counts none and the joined listing shows every volume that a record names with a status value: a status check that came late. Where the count is at or above the number of shard rows in the directory file and `part.volumes.available`, `part.volumes.impaired` and `part.volumes.lost` read 0, no single volume is the cause: the listing and the shard records belong to two places. Send no volume to rows 6 and 8 then, and compare three words of the reconciler's configuration file with the record of the zone's installation. `name`: the first line of `kestrike-reconciler verdict` prints it as `name=`, and under another zone's name the lines behind it list that zone's volumes and none that a shard record names. `table` and `region`: the run's journal line that opens with `store table` prints the table, its endpoint and its `TableId`, and under another fleet's table each shard record names a volume that this zone never listed. Escalate to `{escalation_owner}` with the document, the two lines and the three words. In every other case each active volume that still lists no status value or that the listing leaves out goes by rows 6 and 8 of the table in step G1's Deviation, with S taken as those volumes: where a row of that table says lone loss, [RB-correlated-hold](RB-correlated-hold.md#a-volume-lost-alone), whose escalation applies. A spare, and a volume that a receipt records as created, take no row of that table: the Deviation of [step A1](RB-correlated-hold.md#step-a1-watch-the-replacement) states what ends the wait and whom to escalate to, whatever the shard row of the record that names the volume reads. A shard row of the directory that belongs to another zone: escalate to `{escalation_owner}` with the row and the directory's `version`. |
| `read-defect` | ticket | A read of the tenure failed its header or chunk check, and the count rose once for that read. Behind such a read the owner reads the failed command once more where it can, on every kind of device; a full read share, a second read of that object already under way or a missing buffer leaves it out, and a later failing GET asks again. Where bytes of the same crc32c come again, a later maintenance call takes the object out of the index as an evicted object; from then on a GET of the key is a miss whose fill takes another place, and the failed command's units stay out of the pool for the attach, up to 64 runs and one sixteenth of the payload units; where other bytes come, the object stays and a later read of it can complete. A second command that the device fails counts in `entries.read_errors` and removes nothing behind a failed check, on any kind: a second failure counts only in the first one's class. A header that carries the record magic and names another header version or another chunk length than the build's is a record of another format: it counts here at each read, is read once and stays, so a rollback to the build that wrote it serves it. A rise can be a read the client saw as a miss: a get that finds at its object's first extent a header of another key's record of its own extent's length and of the object's count of extents ends `Missing` and counts here; one of another count of extents fails its length check ahead of the key's comparison, ends `IntegrityError` and counts here too. Such a record has four causes: a write the device acknowledged and did not keep, or laid elsewhere; a warm load that restored the object's index entry over a unit a later fill took; a write of a deposed owner that the device served behind the fence; and a collision of two keys' fingerprints, where a get of one key reads the other's record and counts once. A read that the device answered from another extent can give the same reading and leaves both records as they were: a later read of the object can complete, and that does not clear the rise. `{oncall}` reads a rise as a defect of the volume until a read of the volume shows otherwise, records the rising series with its tenure (`entries.tenure`) and its volume, and neither dismisses a first-extent miss as a collision nor reads every rise as a lost write. The report entry's warm-load account (`entries.retention`), which is fixed for the tenure, and its last recovery attempt (`entries.recovery`) are context for the causes: neither attributes one rise, and neither clears a rise by itself. The volume status that step G1 reads does not show which key's record an extent holds and does not by itself clear a rise, and a read of that record on the serving device is `TBD - BLOCKS EXECUTION`, so a rise that continues is escalated with the volume, as the procedure says. A tenure's first reading above zero counts as a rise where the monitor holds no earlier reading of the count for that host, shard and volume at the tenure, and holds the report of the same writer boot one sequence below it with no entry of the shard at the tenure on any volume; that rise starts a firing unless the row is already firing for that host, shard and volume. The whole reading is then the tenure's failed reads up to that report: behind a restart or a takeover it can be the reads that failed between the tenure's first serving turn and its first sealed report, and the reading does not date them. No entry in the report below does not show that the tenure is new: a monitor that holds no earlier report of the tenure can raise in this way defects that an earlier report carried. In every other case with no earlier reading held, the first reading is the series' baseline and fires nothing: on the first report of a writer boot, where the monitor does not hold the report one sequence below, and where that report held an entry of the tenure, whatever its counts read. So where this guide is open behind a restart or a takeover, `{oncall}` reads the earliest entry of the new tenure that the reports at hand show with a count, whether or not the row fired on it: a count above zero of `entries.read_defects` there, read beside `entries.served` and `entries.tenure`, is defects of that tenure, since the count starts at zero with the tenure and never falls; where no report at hand shows such an entry, `{oncall}` records that. | `entries.read_defects` | Observation; escalate to `{escalation_provider}` with the volume when the count keeps rising. Behind the escalation, step G3 scans an image of the volume; its report neither names the record a counted read failed on nor clears the rise. A shard row that reads `VolumeImpaired`: [RB-hold-device](RB-hold-device.md#an-impaired-volume). |
| `read-failed` | ticket | The device ended a read command of the tenure with an error status or short of its length, and the count rose: a GET's read or its read ahead, a following read, or a read of the metadata area, which is a root probe, the survey ahead of a reset, a warm load's read of a checkpoint unit or a journal block, or a checkpoint's read-back. A retry is a command of its own and counts again. It is not `read-defect`: there the bytes came and failed their check, and here no bytes came, with one exception. A first format and a cold reset read the delta region twice ahead of their roots, and a read of the second reading that completes and finds a unit to zero where the first reading found none counts here once: the device gave two answers for one place, and the count does not say which was wrong. A key over a bad sector reads this way. On a volume of the kind `ebs` each GET of it ends `DeviceError`, the object stays in the index, and the next GET of it fails the same. On the kinds `nvme` and `hdd`, an attached volume of the provider among them, the GET ends `DeviceError` and the owner reads the failed command once more. The status of that second read decides what follows (`try_hold` in `storage/reserve.rs`). On `nvme` and on `hdd` the NVMe status Unrecovered Read Error, type 2 with code 0x81, names the place: the object leaves the index as an evicted object does, the next GET of the key is a miss, and its units stay out of the pool for the attach, in the hold set up to 64 runs and one sixteenth of the payload units and kept beside the set past either bound, so the key's next fill takes another place and the storage goes on taking fills. Once the units kept beside the set stand above one sixteenth of the payload units, each further such place raises `entries.holds_refused`, and the row `holds-refused` pages on the tenure's first report that reads the count above zero. Every other status, and a read that ends short, is a status of the path. The first GET that a place fails so removes nothing: the object stays in the index and in its place, and the GET costs two commands and ends `DeviceError`. A GET that the same place fails so four ticks or more behind that first one, a tick being 1.05 s, removes the object: it leaves the index as an evicted object does, its units rejoin the free set, and the next fill of their size takes them. A fault of the path shorter than three seconds therefore removes no object, except at a place that an earlier failure left remembered, and the first GET behind it reads each object whole, with no fill. A place that goes on failing loses its object behind the GETs of those four ticks, and from then on each object that a fill lays on it leaves at its first GET. The owner remembers the first failure of at most 64 places, in the table of its failed commands, until the attach ends. With 64 remembered, a further place is remembered once one of them is 64 ticks old, and until then its object stays and each GET of it fails. That is the limit of the rule: more than 64 such places take turns at the 64 memories, and at 128 of them a simulated volume failed 1,123,634 GETs in 1,200 s and published two fifths of its fills, so a disk that reads so goes to its replacement. On the kind `ebs` no status names a place: its owner reads no command again behind a device error. The next attach keeps none of these units: it starts with an empty hold set, and a place that is still unreadable then fails one GET again. One such GET raises the count by two. A command that a proven stop quiesced, or that a cancel or a deadline abandoned ahead of its terminal, counts in no part of it, so a drain raises nothing, and neither does a command that a reservation conflict ended. A command that ends with Invalid Field in Command and Do Not Retry counts in no part of it either: the driver's library gives that status to a command that it did not send, so the driver hands the volume no terminal for it and submits no more, and the incarnation ends as behind a controller reset. A device that posts that status on a read or a write reads the same way, as a lost device and not in this count. The row reads `entries.read_failed`, the count in 32 bits that a report of schema 13, 14, 15 or 16 states beside the byte `entries.read_errors`: it goes on past 254, so the failed reads of a second place behind a first one are a rise of their own, and 4,294,967,294 reads that many or more. | `entries.read_failed`, beside `entries.volume`, `entries.tenure` and `entries.read_defects`; then the kind of the device, by the `reach:` line of the shard record ([reading a store record](README.md#reading-a-store-record)): `shared` names a provider's volume of the kind `ebs` and `attached` one of the kind `hdd`, whose status step G1 reads and whose impairment has its own row and procedure; `instance` names a local disk (`nvme` or `hdd`), where one copy of the bytes stands | Observation; record the volume, the tenure and the count over two reports. A provider's volume: where the shard row reads `VolumeImpaired`, [RB-hold-device](RB-hold-device.md#an-impaired-volume); otherwise escalate to `{escalation_provider}` with the volume when the count keeps rising. A local disk: the bytes behind a failed command have no second copy, and the way on is the replacement of the disk, [RB-blocker](RB-blocker.md#a-single-reach-device-that-is-not-the-recorded-one), which `{escalation_owner}` decides: escalate with the volume, the tenure and the count. |
| `write-failed` | ticket | The device ended a write command of the tenure with an error status or short of its length, and the count rose: a fill's payload write, or a write of the metadata area, which is a root, the clear of the journal's region, a journal block or a checkpoint unit. A retry is a command of its own and counts again. A journal write that the driver refused, or of which the device took only a part, counts too, though the device posted no error for it: the block's third refusal, and the first write taken in part, end the tenure as above. A fill whose write failed publishes nothing, a journal block's third failed write ends the tenure with `entries.metadata` `metadata-failed` and a rerun, and a capture pass whose unit write failed ends abandoned (`entries.captures.abandoned`). A block's failed writes count toward that end while the tenure's serving window is open: where the device fails the tenure's Reports as well and a failed Report closes the window first, the block's failed write is counted here and its charge to the block's retries waits, the tenure sends no further write of the block and stays until the window opens, and then ends with a rerun where the waiting failure was the last that its retries hold, and otherwise sends the block again once room, budget and admission allow, as [the section on the page](#a-serving-owner-whose-report-has-aged-past-the-bound) states. A failed write of the metadata area also ends the tenure's second use of its blocks and slots, where it has one: the tenure then rolls at its bound with no wait for its age where its record names a standby, or where the supervisor started the owner's incarnation 50 s or more behind the start before it or as its first, and 50 s behind its open otherwise, and the owner writes one line to its standard error, which its unit's journal keeps: `a roll is due behind a failed write of the metadata area (journal-write-failed)`, with whether the roll starts with no wait or once the tenure is 50 s old. A disk that fails every write serves its hits, takes no fill and removes no object. The place of a payload write that ended so is not used again while the volume stays attached: the storage keeps it, and once its hold set refuses one such place it takes no fill until the volume attaches again (`try_hold` in `storage/reserve.rs`). In that state the owner answers each put with status 9 (`StoragePressure`), serves its hits, acknowledges each INVALIDATE and removes its object, and writes its journal and its checkpoints. The owner program's line on standard error names the state with `payload-write-failed`, with the units kept beside the hold set and with what ends the tenure. A tenure at least an hour old then asks for its own roll at a moment inside the next ten minutes, from which `entries.roll_due` reads true; a younger one asks for none and stays so until a person or another roll ends it. The row `holds-refused` pages on the state. A journal block that stays unwritable ends each tenure the same way: what `{oncall}` sees first is this ticket for the volume, its entry reading `entries.metadata` `metadata-failed` with a count above zero, and then the same reading under another `entries.tenure` at later reports. The host agent keeps an ended tenure's last status for the next sealed report, one status a volume: where several tenures end inside one report period the report carries one of them with its own count, and the row fires at the first such report and stays on; where a tenure outlives the period the row fires once for each tenure. A restart opens the journal past that block and serves, and the tenure ends the same way once its journal comes round to the block, so such a volume is replaced and not restarted. A command that a proven stop quiesced, or that a cancel or a deadline abandoned ahead of its terminal, counts in no part of it, so a drain raises nothing, and neither does a command that a reservation conflict ended. A command that ends with Invalid Field in Command and Do Not Retry counts in no part of it either: the driver's library gives that status to a command that it did not send, so the driver hands the volume no terminal for it and submits no more, and the incarnation ends as behind a controller reset. A device that posts that status on a read or a write reads the same way, as a lost device and not in this count. The row reads `entries.write_failed`, the count in 32 bits that a report of schema 13, 14, 15 or 16 states beside the byte `entries.write_errors`: it goes on past 254, and 4,294,967,294 reads that many or more. | `entries.write_failed`, beside `entries.volume`, `entries.tenure`, `entries.metadata` and `entries.captures.abandoned`; then the kind of the device, by the `reach:` line of the shard record ([reading a store record](README.md#reading-a-store-record)): `shared` names a provider's volume of the kind `ebs` and `attached` one of the kind `hdd`, whose status step G1 reads and whose impairment has its own row and procedure; `instance` names a local disk (`nvme` or `hdd`), where one copy of the bytes stands | Observation; record the volume, the tenure and the count over two reports. A provider's volume: where the shard row reads `VolumeImpaired`, [RB-hold-device](RB-hold-device.md#an-impaired-volume); otherwise escalate to `{escalation_provider}` with the volume when the count keeps rising. A local disk: the bytes behind a failed command have no second copy, and the way on is the replacement of the disk, [RB-blocker](RB-blocker.md#a-single-reach-device-that-is-not-the-recorded-one), which `{escalation_owner}` decides: escalate with the volume, the tenure and the count. |
| `read-failed-byte` | ticket | The row `read-failed` for a host whose build seals report schema 12: such a report states the count as the one byte `entries.read_errors` and no `entries.read_failed`, and this row reads the byte by the same rule of what counts. A report of schema 13, 14, 15 or 16 raises nothing here, since it states the wide count and `read-failed` reads it. The count is one byte: 254 reads that many or more, and the row fires on each report that reads 254, since a count that stands there cannot show a rise. | `entries.read_errors` and the report's `schema`, then what `read-failed` reads | As `read-failed`. A count of 254 tells no further failed read: the wave that brings the host a build that seals schema 13 ([RB-wave](RB-wave.md)) ends that, and until then step G1 below states what a level of 254 means. |
| `write-failed-byte` | ticket | The row `write-failed` for a host whose build seals report schema 12: such a report states the count as the one byte `entries.write_errors` and no `entries.write_failed`, and this row reads the byte by the same rule of what counts. A report of schema 13, 14, 15 or 16 raises nothing here, since it states the wide count and `write-failed` reads it. The count is one byte: 254 reads that many or more, and the row fires on each report that reads 254, since a count that stands there cannot show a rise. | `entries.write_errors` and the report's `schema`, then what `write-failed` reads | As `write-failed`. A count of 254 tells no further failed write: the wave that brings the host a build that seals schema 13 ([RB-wave](RB-wave.md)) ends that, and until then step G1 below states what a level of 254 means. |
| `holds-refused` | page | The device ended a payload write of the tenure with an error or short of its length, the storage offered that write's extent to its hold set, and the set refused it, so the count rose: the set refuses at its 64 entries, one for each run of adjoining units, past its cap of units, and where holding the extent would leave the volume below its floor of free units or of placeable units. A refused extent is kept: its place is not handed out again in that attach, and from the first one on the storage takes no fill (`try_hold` in `storage/reserve.rs`). The owner answers each put with status 9 (`StoragePressure`), serves its hits, acknowledges each INVALIDATE and writes its journal and its checkpoints, and its line on standard error names the state with `payload-write-failed` and says what ends the tenure. A tenure at least an hour old when its fills stop ends itself: it asks for its own roll at a moment drawn inside the next ten minutes, from which `entries.roll_due` reads true, and the next start attaches the volume again and takes fills. A younger tenure asks for none, also once it is an hour old, and takes no fill until a person or another roll ends it. An extent the set takes stays out of use as well and raises nothing here. A tenure whose pool has no room for a fill refuses it ahead of its write: on a disk that refuses every write such a tenure fails no payload write and fires `write-failed` alone, by its writes of the metadata area. The count also rises with no failed write, for places the device named unreadable. On the kinds `nvme` and `hdd`, a command whose second read ended in Unrecovered Read Error leaves its units to the hold set, and a place that the set refuses is kept beside it for the attach while the storage goes on taking fills, as the row `read-failed` states. Once the units kept so stand above one sixteenth of the payload units, each further such place counts here as one refused hold. A disk has then named more unreadable places than the hold set takes, which is 64 runs or one sixteenth of the payload units, and one sixteenth of the payload units beside it. Where four fifths of the payload units are kept so, the volume has too little room for its objects, its hits are gone, and the drive goes to its replacement. A tenure that reads so takes fills, writes no line `payload-write-failed` and asks for no roll on that account, and the next attach keeps none of these units. The row reads the count's level and fires once for a tenure, on the first report of it whose count reads above zero, whatever the monitor read before it: a monitor that begins inside such a tenure fires it on its first report of the tenure, and a further refused hold of that tenure raises nothing more. | `entries.holds_refused`, beside `entries.write_failed`, `entries.volume` and `entries.tenure`, and `entries.roll_due`: record them over two reports, with the owner's line on standard error, which says whether the tenure asks for its roll within 600 s or serves its hits until a person or another roll ends it; then the kind of the device and the standby of the record as `write-failed` reads the record; behind the tenure's end, the next tenure's entry, whose count starts at zero and which takes fills; and `entries.read_failed`, whose rise beside a level `entries.write_failed`, on a tenure that takes fills, says that the refused holds are of unreadable places | A tenure that asks for no roll, on a record that names a standby: [RB-handoff](RB-handoff.md), whose request ends `resumed-cut` in that tenure, since a write of it ended with an error, and raises the owner's own roll, behind which the next tenure takes fills. A tenure that asks for no roll, on a record of single reach: escalate to `{escalation_owner}` with the owner's line, the volume and the tenure, for a restart of the owner or for the replacement of the disk by [RB-blocker](RB-blocker.md#a-single-reach-device-that-is-not-the-recorded-one). A tenure that asks for its roll ends itself, and a page of the next tenure as well says that the device goes on failing payload writes: a provider's volume goes to `{escalation_provider}`, by [RB-hold-device](RB-hold-device.md#an-impaired-volume) where the shard row reads `VolumeImpaired`, and a local disk to its replacement, which `{escalation_owner}` decides. A rise for unreadable places alone, on a tenure that takes fills: an attached volume goes to `{escalation_provider}`, and a local disk to its replacement by [RB-blocker](RB-blocker.md#a-single-reach-device-that-is-not-the-recorded-one), which `{escalation_owner}` decides, as the row `read-failed` routes it, and the tenure needs no handoff and no restart on that account. |
| `owner-report-stale` | page | The last Report that showed a serving owner holding is more than 60 s old (the owner's number, once per tenure). `entries.report_age_us` counts on the owner's serving clock from the submission of that Report, on an entry whose `entries.serving` reads `serving`, and each such Report starts it again (`authority_report_on` in `storage/volume/authority.rs`). A serving owner attempts a Report every Report period whatever it serves, where one is eligible, so while each attempt is sent and its device answers each Report inside its deadline with the owner's own pair holding, the age stays within the larger of its Report period and its Report deadline, plus one deadline. NOT KEPT for two inputs. A clock fault between a Report's submission and its answer: the fault closes the window at or behind that submission, so the answer in time renews nothing and the age goes on from the window's start as it was (`authority_deadlines` and `submit_report` in the same file, `renew_after_close` in `failover/serving.rs`; the case `a_report_in_flight_across_a_clock_fault_does_not_renew_the_window`). A registrant beside the owner's own pair that the owner refuses, as a second record of its own host ID is: the answer renews nothing and withdraws the tenure (`authority_terminal` in the same file; the case `a_lapsed_deferral_keeps_the_immediate_flip_of_a_foreign_holder_and_a_duplicate_own_record`). The age stays within that bound while each answer renews the window. Where a serving owner's device completes no commands, or fails every command including the reservation's Reports with a status that neither aborts nor deposes, the window ends and the owner keeps custody and its tenure; when the Report's age stays above the page's bound the alarm pages, and the event is no recovery event of the product until a person acts on the page. Behind the window's end (10 s for the gated owner) a GET, a PUT and an INVALIDATE get no answer, for as long as the device stays as it is. The row fires once for the tenure, on the first report whose age stands above the number: a second stall of the same tenure raises nothing more. It can also fire behind a stop of the owner's process that outlasted the number over a device that answers, on a report sealed from the first status behind the stop, which is built ahead of the next Report's answer: that report reads `entries.refusal` `admission` where the tenure has recorded no cause earlier, and otherwise the last cause it recorded, which is named again whenever the gate refuses; the operator finds the next report with no refusal and a young age, and the page has spent the tenure's one firing. It can fire the same way with the process alive, where the owner could send no Report for longer than the number. Two examples, which are no full list: the owner's full command table or the device's full queue turns each submission away, which records no new cause and leaves the Report due (`authority_reports` in `storage/volume/authority.rs`), and a turn whose flush of payload writes is turned away the same way attempts no Report. While the window is open a report of that time reads no refusal; behind the window's end it reads the cause that the tenure recorded earlier, or `admission` where it recorded none. Sending a Report renews nothing: the window renews, from that Report's submission, on an answer that comes inside the Report's deadline and shows the owner's own pair holding, where the Report was submitted behind the last close that the owner recorded (`renew_after_close` in `failover/serving.rs`). NOT KEPT for one input, a registrant beside the owner's own pair that the owner refuses: such an answer in time renews nothing and withdraws the tenure (`authority_terminal` in `storage/volume/authority.rs`, and the case of the duplicate own record named above). The window renews on an answer in time that shows the owner's own pair holding beside no registrant that the owner refuses. An answer in time with an error status closes the window at once or leaves it closed, a Report with no answer closes nothing and leaves the window to run to its end, evidence of another holder withdraws the tenure, and a late answer renews nothing and need not close the window. So `admission` on the firing report names a refusal with no recorded cause and proves neither a stop nor such a time. [Its section](#a-serving-owner-whose-report-has-aged-past-the-bound) states the premise of the number and for whom the row is silent. | `entries.report_age_us`, `entries.serving`, `entries.refusal`, `entries.tenure`, `entries.withdrawal` and `entries.exit` across reports of the tenure | [Its section](#a-serving-owner-whose-report-has-aged-past-the-bound), from step R1: it reads and escalates, and this page licenses no act; the stop its step R3 names is [step T2 of RB-blocker](RB-blocker.md#step-t2-stop-the-stalled-owner-process), under that step's own authority, which this page's reading does not meet; behind that stop the standby takes the shard over, or the owner starts again. A shard row that reads `VolumeImpaired`: [RB-hold-device](RB-hold-device.md#an-impaired-volume). |
| `serving-window-closed` | ticket | A report of the host found a serving owner outside its serving window: `entries.serving` reads `serving` and `entries.refusal` reads `report-timeout`, `report-malformed`, `clock` or `admission`. While the window is closed the owner keeps its keys and its tenure and sends no answer: a GET ends at its client, with `OwnerUnavailable` once its retries are spent (693 ms at the default ladder) or at its deadline where that comes first, and a PUT and an INVALIDATE get none either; no wrong byte and no second owner follows. It opens with no act: a window that renews from Reports opens on the next Report that is submitted behind the last recorded close and answered inside its deadline with the owner's own pair holding, and a window that renews from the shard record opens on no Report and renews on the owner's reads of that record (`authority_renewal` in `storage/volume/authority.rs`). NOT KEPT for one input, a registrant beside the owner's own pair that the owner refuses, as a second record of its own host ID is: such a Report in time opens nothing and withdraws the tenure (`authority_terminal` in the same file; the case `a_lapsed_deferral_keeps_the_immediate_flip_of_a_foreign_holder_and_a_duplicate_own_record`). The window opens on a Report that shows the owner's own pair holding beside no registrant that the owner refuses. A host seals one report each report period of its deployment (`host/agent.rs`), so a window that stays closed that long stands in one; a shorter closing is seen by chance alone. The row fires once a closing and again at the next one, where at least one report between them reads no refusal. It is the one sign of a window that opens again before the page of a Report older than 60 s. | On the firing report `entries.refusal`, `entries.report_age_us` and `entries.tenure`, and the same three on the next report of the tenure ([reading a host report](README.md#reading-a-host-report)) | `report-timeout`: no Report ended inside its deadline. `report-malformed`: the device ended a Report with an error status or with bytes that the owner cannot read, or a submission of a Report was turned away for another reason than a full table, a full queue or a lost device (`NotVerified` is one), which sends no command and tries again a Report period later. For both, read the volume's status checks as step R2 below states. Bytes that read well and show no holder are no cause of `report-malformed`: such a Report can withdraw the tenure as unheld (`entries.withdrawal` `unheld`). `clock`: the owner's clock read below an earlier reading, or stood while the host slept. `admission`: the tenure recorded no cause. With an age above the window, either the owner's process stood still, or it lived and could send no Report, as where the owner's full command table or the device's full queue turns each submission away, and one report does not tell the two apart. An age of null names neither the basis of the window nor how long anything was silent: it reads so where the window renews from the shard record, where no window has started and where the status was built with no reading of the serving clock. Go by [RB-store-degraded](RB-store-degraded.md) only where that owner's window is known to renew from the shard record and the store's own counts in the entry (`entries.store`) rose; otherwise record both reports. Behind a cause that the tenure recorded earlier, that cause stands in the place of `admission`. Observation: no act of a person opens the window. Record both reports. Where the next report still reads a refusal, read on; past an age of 60 s the page on the Report's age comes. Where the row fires for one shard on three reports of one hour (an assumed count), escalate to `{escalation_owner}` with the reports and the volume's status checks: a shard whose window closes again and again answers nothing for that time. |
| `owner-unstarted` | ticket | One owner or more of the host that sealed the report made three starts or more, one behind another, that each ended ahead of the process's first status, whatever ended them (`unstarted_owners` of the report's host part; `StatusCell::unstarted` in `host/link.rs`). No other row names such a host once a standby has taken the shard over: the shard is served and nobody is called for it at night, but this host can neither serve that shard nor stand by for it until a start passes, and what the last owner left in the pool of huge pages stays taken. The number is three because a start that lifts the mark of the boot ends the same way and is the last of its run: one lift, or a refusal and then a lift, raises nothing. Behind an end with status 2 or 9 the supervisor starts no child until a person acts: it counts the owner and then ends itself, with no report sealed behind that end. So the last report still reads none of it and raises nothing here, no later report of the host comes, and the host shows the end as a failed unit whose newest end the record names. The count falls with the first status of a later start and with the host's boot, and a rise of it raises the ticket again. An owner's first status is `Starting`, ahead of its read of the store, so a start that ends behind it, as one whose read of its role in the store fails does, starts the count over: such a host reads no unstarted owner however often it starts, and the `end` lines of the record name the cause. A host whose starts end in both ways by turns raises the ticket at each rise of the count, and the first open ticket stands for the rest. The count names the host and no volume. The lab build's supervisor alone hands its own volume's reading to its agent's turn (`Sealer::turn`), so its report counts 0 or 1 for one owner, and up to the count of its ranges, 8 at the most, for a drive of several. No production build runs a supervisor, so in a deployment each report leaves the count unknown and the row stays quiet for every host, as `statuses-other-version` does ([RB-route-deploy](RB-route-deploy.md)): a quiet row shows nothing of a host's owners. | `writer.host` and `unstarted_owners` of the report; then, on that host and by the reads of [step M1 of RB-hold-device](RB-hold-device.md#step-m1-read-the-refused-start-and-ask-for-the-reboot), the newest end in the record of each owner's supervisor and the last line of that run. Read the record of the shard each such owner's volume belongs to, for the host that owns it now | Take each owner whose runs end one behind the other by its newest end. Status 10 and a line that names `cell-unstopped`: step M1 of [RB-hold-device](RB-hold-device.md#step-m1-read-the-refused-start-and-ask-for-the-reboot), whose table gives the act by the line, the reboot among them. Status 1 and a line that finds too few free huge pages beside files of an earlier start: the reboot by the same step, since each such start ends ahead of the proof that would give those pages back ([what an ended owner leaves in the pool](RB-hold-device.md#what-an-ended-owner-leaves-in-the-pool)). Any other status or line: the row of class `Silent` in [step 2 of RB-shard-unserved](RB-shard-unserved.md#step-2-open-the-runbook-of-the-cause). Where another host serves the shard, no shard waits for the reboot: order it within working hours, and by step M1's words, since it takes every owner of the host down for its length. Where no host serves it, `shard-unserved` pages by itself and its guide goes first |
| `unit-disputed` | ticket | A warm load read a unit of the named checkpoint slot twice, both reads completed, and the two returned other bytes: `entries.retention.disputed_units` reads above zero. The load counts each such unit unread and refuses `unreadable`, the bring-up holds with the checkpoint named, and `load-refused` fires on the same entry; the next start reads everything anew. One of the two reads was wrong and the account does not say which, so the bytes on the medium can be right. The account stands for its tenure and the row fires once for it. A count of 65,534 reads that many or more. An unread unit beyond the count had a read that failed or came back short, and that fires no row of this guide. | `entries.retention.disputed_units` beside `entries.retention.unread_units`, `entries.tenure`, `entries.load_refusal` | Observation: the shard's hold is [RB-blocker](RB-blocker.md#a-warm-load-held-on-a-unit-or-block-the-device-cannot-read) step K1's. Escalate to `{escalation_provider}` with the entry, the volume and its status as step G1 reads it. |
| `block-disputed` | ticket | A warm load read a block of a suffix in the delta region twice, both reads completed, and the two returned other bytes: `entries.retention.disputed_blocks` reads above zero. A load reads a suffix once more where a block of it fails a check or its replay withholds an entry, and it counts a block whose two reads differ unread. The rest reads as the row `unit-disputed` does. | `entries.retention.disputed_blocks` beside `entries.retention.suffix_unread`, `entries.tenure`, `entries.load_refusal` | As the row `unit-disputed`. |
| `volume-slot-bound` | ticket | Over three reports in a row the volume's free object slots stand at or below their floor (`entries.holdings.slots_floor`) while a tenth or more of its payload units is free (`entries.holdings.free_units`): the volume is full by its slots and not by its bytes. It was formatted for larger objects than it holds, so maintenance evicts to keep the floor of free slots and the free units take no object. The owner serves as it did; a put that finds no slot ends with status 9 and counts in `entries.put_refusals.slots`. The row tells that part of the volume's bytes stays unused. Both numbers are assumed. | `entries.holdings.members`, `entries.holdings.free_slots`, `entries.holdings.free_units` and `entries.holdings.slots_floor`, beside `entries.volume`, `entries.tenure` and `entries.evicted`; then [what one owner holds](../../sizing.md#what-one-owner-holds) | Observation; nothing at this volume: no restart, replacement or retirement changes its count of slots, and it serves. Record the volume, its members and its free units over two reports. The next format of a volume for this shard takes a larger `keys_max`, sized as [the sizing guide](../../sizing.md#what-one-owner-holds) states; `{escalation_owner}` decides when. |

### Step G1: Read the alarm's series

- **Effect:** READ-ONLY
- **Precondition:** an entry point fired.
- **Target proof:** the series the alarm names.
- **Action:** read the field in the table's "Read first" column
  ([reading the reconciler status](README.md#reading-the-reconciler-status),
  [reading a host report](README.md#reading-a-host-report)). For `volume-lost`, which reads a zone count, list the
  zone's volumes with their state:
  `aws ec2 describe-volumes --profile {ec2_read_profile} --region {region} --filters Name=availability-zone,Values={zone_name}`
  and their status checks with `describe-volume-status` under the same zone filter, join them by volume id with
  the form of [joining the zone's two volume listings](README.md#joining-the-zones-two-volume-listings),
  and record the id of each volume the joined listing shows in state `error`: the Deviation judges
  each recorded volume by its id on every later listing. A `Replacing` row's `volume`
  names the created replacement, not the lost volume. For each shard row of `status.json`, read its shard record
  and decode it with `kestrike-record 'shard#<shard>'` ([reading a store record](README.md#reading-a-store-record)),
  which prints the record's active volume in its `active:` line and its reach in its `reach:` line, `instance`
  for a record of `Instance` reach: the page
  matches a listed volume to the record that names it active by that id. For `read-defect`, `read-failed`, `write-failed`, `read-failed-byte`, `write-failed-byte`, `holds-refused`, `unit-disputed`, `block-disputed` and `volume-slot-bound`, the alarm's series names the volume:
  `aws ec2 describe-volume-status --profile {ec2_read_profile} --region {region} --volume-ids <volume id>`.
- **Expected invariant:** the field reads the value the row's condition names.
- **Timeout:** none.
- **Deviation:** the field no longer reads it. For `volume-lost`, the table below decides what the operator does,
  and row 12 alone gives the page's last act. S is the set of volumes this page recorded in state `error` and
  the active volume of each decoded shard record, the device of a record of `Instance` reach among them only
  where the listing shows it. Read each status with a joined listing taken
  behind it. Read rows 1 to 4 first, in order: a row that holds is acted on, and under row 3 the rows behind it
  still apply. Then apply row 11, so that a record's completed replacement is judged in the old volume's place,
  then row 10, then rows 5 to 8 for each volume of S and row 9, and take row 12 only where it holds. In the table,
  "lone loss" means: keep the page open and take the volume, with its shard row where one is known, to
  [a volume lost alone](RB-correlated-hold.md#a-volume-lost-alone), whose escalation applies. Where that
  section's step A1 does not admit the row and its escalation does not cover the case, keep the page open and
  escalate to `{escalation_owner}` with the recorded volume, the listing and its read history, and the shard
  row where one is known, with the match marked unread where it is. "Two further
  reads" means `loss_ticks` (2) further reads in a row that show the same.

  | Row | What the status and the joined listing show | What the operator does |
  | --- | --- | --- |
  | 1 | `complete.store` or `complete.volumes` reads false | Keep the page open and read the next status. After two further reads open [RB-control-plane](RB-control-plane.md) for `complete.volumes` and the store guide [RB-route-store](RB-route-store.md) for `complete.store`. |
  | 2 | The operator's listing fails or is cut short | Keep the page open and list again. After two further reads open [RB-control-plane](RB-control-plane.md). |
  | 3 | A shard row reads `Replacing`, `LossUnconfirmed`, `ReplacementHeld`, `ReplacementExhausted` or `RetirementRequested` | Open that row's procedure first, by step G2 and the decision table's row; a `RetirementRequested` row goes to [RB-retirement](RB-retirement.md) with the volume-to-shard match recorded as unread where the row's shard record is not read and decoded. Rows 4 to 11 still apply to S. |
  | 4 | A shard row reads `Unobserved` | Keep the page open and read the next status. After two further reads open the store guide [RB-route-store](RB-route-store.md) at its `store-unread` row, or [RB-control-plane](RB-control-plane.md), by the row's `source`. |
  | 5 | A volume of S in state `error` with a status of `ok`, `warning` or `impaired`, which row 10 has not taken out of S | Record its id; lone loss. |
  | 6 | A volume of S, in any state, whose status row is missing or reads `insufficient-data` | Record the status as missing and list again. After two further reads, lone loss. Where the volume is detached in another state than `error` and the loop's build writes no fence mark, the flip waits until the volume lists a status value or a person acts ([RB-correlated-hold step 5](RB-correlated-hold.md#step-5-watch-the-replacement)). |
  | 7 | A volume of S in state `creating`, `deleting` or `deleted` with a status of `ok`, `warning` or `impaired`, or in state `in-use` or `available` with a status of `warning` or `impaired` | List again. After two further reads, lone loss; a shard row that reads `VolumeImpaired` also opens [an impaired volume](RB-hold-device.md#an-impaired-volume). |
  | 8 | A volume of S that the joined listing does not show, which row 11 does not cover | Record the volume as unlisted and unmatched; lone loss. |
  | 9 | A shard record cannot be read or decoded, so the page cannot match each volume of S to the record that names it active, and the joined listing shows no volume of S in state `error` | Record the unread record and that the page matched no volume of S to it; lone loss. |
  | 10 | Every shard record decodes, and a volume in state `error` with a status value that no record names active | The volume leaves S: it is no cause of this page. |
  | 11 | The record of a volume of S names a completed replacement as its active volume | The replacement takes that volume's place in S. |
  | 12 | None of rows 1, 2, 4 and 9 holds, every shard record reads and decodes, and every volume of S is listed in state `in-use` or `available` with a status of `ok`, or has left S by row 10 or 11 | Record the condition as ended. |

  Row 12 is this page's one end. Take it only on a joined listing read behind the last shard record of this step:
  list once more ahead of it, and judge rows 5 to 12 by that listing. An older one shows no volume that was lost
  while the records were read. While a shard record cannot be read or decoded, no page reaches row 12: a
  volume of S in state `error` goes by row 5 where its status reads `ok`, `warning` or `impaired` and by row 6 where its status is
  missing or reads `insufficient-data`, and a listing with none goes by row 9, each to the escalation. A
  shard row whose read prints `no item` has no record where the decoded census `standbys#<zone>` holds no
  `slot:` line for its shard, or where the census's own read prints `no item`, which the reconciler reads as an
  empty census: it names no volume active, and rows 9, 10 and 12 read it as a record that decodes. That holds for a
  shard row whose `state` reads `Initial` alone. Beside `Unobserved` the record is unread. Beside any other `state` the
  loop read the record on that tick, so the read of this step went to another account, Region or table: take no row of
  this table, set `{store_read_profile}`, `{region}` and `{store_table}` right, and make every read of this step again.
  Where six reads of this
  step in all have passed since the page opened without row 12 or an escalation, take the page to
  [a volume lost alone](RB-correlated-hold.md#a-volume-lost-alone), whose escalation applies, with what each
  read showed; the count does not start again when the reading changes. Where that section's step A1 does not
  admit the row and its escalation does not cover the case, keep the page open and escalate to
  `{escalation_owner}` with the recorded volume, the listing and its read history, and the shard row where one
  is known, with the match marked unread where it is. Row 12 speaks of the volumes the
  listings show: the device of a record of `Instance` reach that no listing shows is not judged by this page,
  and where `kestrike-record` decodes such a record on a `volume-lost` page the operator notes it as unjudged
  beside row 12's record. Under row 3, a volume the listing shows in state `error` beside a row that
  reads `RetirementRequested` can be the row's active volume, and the two reads together do not show that it is,
  since the row prints no volume and the shard record's `active:` line names the volume only once the record is
  read and decoded. So go to step G2 with that row and record the match as unread where the record is not: step 3 of the row's procedure, RB-retirement, applies its rule
  for a lost active volume only to a request whose volume the zone's list holds in state `error`, and holds
  first a `foreign-format` request that [RB-blocker step M1](RB-blocker.md#step-m1-recognise-the-refusal) holds. The rows
  follow what the loop reads, but for a volume in state `error` with no status value, which row 6 lists again
  and the loop reads by its state. A volume in another state with no status value, or one
  the listing leaves out, has no health (`volume_health` and `VolumeMemory::health` in
  `failover/zone_loop/evidence.rs`); state `error` reads lost once `loss_ticks` complete
  listings in a row show it so, whatever its status reads, and impaired before; `creating`, `deleting` and `deleted` with a status value,
  and `in-use` or `available` with `warning` or `impaired`, read impaired; only `in-use` or `available` with
  `ok` reads available. The count takes the active volume of each shard the tick read by that health
  (`Builder::shard` in `failover/report/status/build.rs`): only a lost volume raises it, and it leaves out a
  replaced volume and, unless an earlier tick judged it lost, the volume of a shard whose row reads `Unobserved` (`plan` in
  `failover/zone_loop/plan.rs`). A tick whose `complete.volumes` reads false judges no volume's health. The row
  states no guard on `zones.flags.store` (`failover/report/alarms.json`): a record that counts none lost ends
  the alarm's firing whatever `complete.store` reads, and a record that counts a lost volume
  fires the row whatever `complete.store` reads. The count carries a volume whose last judgement read lost through a
  tick whose `complete.volumes` reads false, and through each complete listing that shows the volume in state
  `error` while it reads impaired or has no health (LOST-CARRIED in
  `failover/report/status/build.rs`): the listing behind a failed one, a listing outside the listing gap and a
  late listing each start the volume's error run anew. So a volume that stays in state `error` keeps one firing
  across failed listings, across a loop that stood still, and across a tick that read neither the volume's
  shard nor the volume listing. A tick whose directory file the loop refuses reads no
  shard: its status counts the kept volume lost beside `complete.store` false, and each
  complete listing behind it counts the kept volume lost while it shows the volume in state `error`. A tick
  that could not read the volume's shard while it read others counts the volume the same way, and drops it where
  that tick's complete listing shows the volume out of state `error`: a volume that returns while its shard
  stays unread leaves the count on that listing, and a volume that the shard's record no longer names active
  stays counted while the listing shows it in state `error`, until a tick reads the shard. The count alone is carried: on such a
  tick the shard row reads `VolumeImpaired`, or `Unobserved` where the tick could not read the shard, and the loop starts no replacement on a carried count. A loss
  that begins while every tick starts the error run anew, as under a standstill behind each tick, is counted
  by no tick: the row stays quiet, the shard reads `VolumeImpaired` and `shard-blocked` fires. A loss that
  begins while its shard is unread is counted from the first tick that reads the shard where the listings
  went on meanwhile, and one tick behind it where they failed as well; `store-unread` fires from the sixth
  such status. A new run of the
  reconciler keeps no volume from the run before it and counts the `error` observations from its own first
  complete listing: it counts none lost until its `loss_ticks`-th complete listing in a row, the second by
  default, which counts the volume lost again. One run is apart: a run that keeps refusing the directory file which the run
  before it refused counts what that run's last status counted, until it admits a file. A restart resets the loop's observations and leaves the alarm's
  firing as it stands: the row fires again at a status whose count is above the last one that the evaluator read, so
  where it accepts one of those statuses that counts none lost ahead of one that counts
  the volume lost. So one volume that stays
  lost can page once for each start of the service. A run that starts while
  `complete.volumes` reads false counts none lost until its `loss_ticks`-th complete listing in a row. A count
  of 0 early in a run is the run's own, and no evidence that the volume returned. A volume that left state `error` counts by that listing's judgement at once. The row reads the
  zone's count and fires where the count starts and again at each status whose count is above the last one read
  (`again` 0 of the row), so a loss that begins while another volume counts as lost raises a page of its own. A
  loss that begins while another volume stops counting, on one status or across statuses that the row's guard skips,
  leaves the count level and raises none, and a
  monitor that starts while losses stand pages once for all of them. The count can dip and return while the same
  volumes stay lost, and the return pages again: where a complete listing omits a lost volume or shows
  it in another state than `error` for a time, since the loop then starts the volume's error run anew. A lost
  volume that is deleted leaves the count on the first complete listing that omits it, which stops the firing
  of `volume-lost` while the shard's record still names the volume: rows 8 and 12 keep this page open, and
  `volume-unjudged` raises its ticket for the same shard at the thirty-sixth status in a row that counts the
  volume with no health. The plan reads a retirement request and a receipt's state first,
  then `LossUnconfirmed` for a lost volume until the loss is decided, whatever the reach. Behind the decision a
  record of shared reach reads a replacement state, and a record of `Instance` or `Attached` reach reads
  `Initial` at `E = 0` or `Protected`, with a blocker only where the owner's side gives one, while its owner's host
  answers, and `LossUnconfirmed` while it does not, outside the loop's warm-up (`assess` and `Zone::protected` in the same file),
  and a replacement state where the evidence of a lost tenure stands
  ([RB-retirement](RB-retirement.md#a-single-reach-shard)). An impaired volume reads `VolumeImpaired`. A volume with no health gives
  no loss state and no `VolumeImpaired`: a start or a step in flight whose active volume has no health becomes
  idle in the plan, which keeps the enrollment's state and supplies `ControlPlaneUnavailable` where the
  enrollment gave no blocker, and work that is already idle gets no such mark. `status.json` prints the count as
  `part.volumes.lost`, beside `available`, `impaired` and `unknown` under `part.volumes`
  ([reading the reconciler status](README.md#reading-the-reconciler-status)); the alarm record carries none.
  `read-defect` fires on a rise of its count, and the count rises once for each failed read, a read of an
  object that fails its header or chunk check: each such read adds one, so a record that fails its check counts
  at each read of it, and neither an index miss nor a refill adds one. A tenure's first reading above zero is
  a rise where the monitor holds no earlier reading of the count and holds the report of the same writer boot
  one sequence below it with no entry of the tenure, and in every other case with no earlier reading held it
  is the series' baseline, which fires nothing and is defects of the tenure all the same.
  A count that stands still across two
  readings of one tenure (`entries.tenure`) shows no newly counted read, not a healed volume, and the defects it
  counted stand; go to step G2. Keep three statements apart in what you write: no slot damage detected, which a null
  `first_damage` in the account of a warm load gives and this count does not; no new counted read failure, which a count
  of `read-defect` that stands still gives for the reads that fail a check, and that of `read-failed` for the commands
  that the device failed; and payloads verified for named keys, which only a complete read of those keys gives, with
  bytes equal to those known for them.
  `read-failed` and `write-failed` fire on a rise of their count. A count that stands still
  across two readings of one tenure shows no newly failed command, not a healed device, and the first reading of
  a tenure follows the rule of `read-defect` above; go to step G2.
  `holds-refused` reads its count's level. It fires once for a tenure (`entries.tenure`), on the first report
  whose count reads above zero, whether or not the monitor holds an earlier report of the tenure or of the
  writer boot. A count that stands or rises on later reports of that tenure fires nothing more, and the state the
  row names stands until the tenure ends; go to step G2.
  `read-failed-byte` and `write-failed-byte` read a host whose build seals report schema 12. They fire on a rise
  of their count and on each report that reads 254. A count below 254 that stands still across two readings of
  one tenure shows no newly failed command, not a healed device. A count of 254 means 254 failed commands or
  more since the tenure began and cannot show a rise. A tenure has no end of its own while its writes of the
  metadata area land, on a record of every reach, so do not wait for one. On a record of single reach read the
  host's own record of the device and replace the disk, or ask a planned restart, which begins the count anew. On
  a record of shared reach ask a planned restart for the count, and follow the row's act for the volume; go to
  step G2. The third restart in a row that is asked inside the first checkpoint pass of its tenure can end
  `resumed-deadline`: `entries.pressure.ancestry` then reads 4 and `chain-at-cap` tickets it. Ask it
  again once `entries.checkpoint` names a capture of the tenure
  ([RB-handoff step 2](RB-handoff.md#step-2-request-the-handoff)).
  `volume-slot-bound` reads what the volume holds at each report and no count: it stays on while the free slots
  stand at their floor and a tenth of the units is free, and it ends where either reading leaves; it names no
  procedure, and its observation stands in its row.
  `unit-disputed` and `block-disputed` read the account of one warm load, which stands for its tenure. A later
  tenure's account that reads zero shows that its own load's reads agreed and nothing about the earlier pair; go
  to step G2.
- **Retry or reconcile:** read the next report.
- **Rollback or roll-forward:** none.
- **Evidence:** the field and the EC2 reply.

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

### Step G3: Read the volume's records

- **Effect:** READ-ONLY
- **Precondition:** the `read-defect` row's escalation has handed over an image: a volume made from a snapshot
  of the volume, the volume itself once `kestrike-bind` has released it, or a regular file that holds a copy
  of the volume's bytes. A bound volume has no block device.
  The handover says what keeps the image unwritten while this step runs. With no image or no such word, record
  that and stop: this step makes none.
- **Target proof:** the handover names the image, the alarm series' volume as its source, and the value the
  scan compares: the handed-over EBS volume's id without its hyphen, an instance-storage device's stated
  serial in its bind's record, or, for a file, its SHA-256 beside the source volume's size in bytes. With one
  missing, stop.
- **Action:** `kestrike-inspect --image <image>` with `--serial <serial>` for a device or `--sha256 <digest>`
  for a file, run alone under `set -C`, with each stream sent by `>` to a new file outside the image; keep
  both files, the status the shell reports behind the scan and the inspector's SHA-256.
- **Expected invariant:** the image keeps its bytes. A complete report ends with the lines `scanned`, `roots:`,
  `unseen:`, `authority:` and `mapper:`, and `failed:` ahead of `authority:` where a record failed. A file's
  report covers the volume only where its `image` line reads `<size> bytes` and its `scanned` line opens
  `scanned [0, <size>)`, with the size in bytes that the handover names for the source volume: a scan of a
  stated digest covers the file's whole length, and a digest that was taken of a short copy holds for that copy.
- **Timeout:** none; the scan's time grows with the image, and output that lacks the closing lines is no report.
- **Deviation:** by the exit status. Exit 1 with a `failed` verdict on a `record at` line: that record's bytes
  fail the check the words name; by the `failed:` line it can be a record the cache freed, which the scan
  cannot tell from a damaged record in service. A verdict `failed header version expected <n> found <m>` is of
  a record under another header version than this inspector reads, as another build's format writes it: the
  scan checked none of that record's bytes, so it shows no damage there and rules none out, and an inspector's
  `--version` prints the version it reads behind `family=RecordHeader`. Exit 1 with `0 records found`, or with no `whole block` on the
  `roots:` line: check the target proof again. Exit 0: every record found is valid, and the `roots:` line says
  what the root slots read; the rise stands, and the `unseen:` line names what the scan does not find. A `valid`
  verdict, on any report, says that the record's bytes are whole under the lengths its header states and under
  its 32-bit checksums, which take no key. Whole bytes show no publication: the scan reads no index, so it holds
  no record against an entry of a checkpoint or of the journal, and a valid record can be one whose PUT was
  never acknowledged. They show no authentication: one who can write the image and knows the format lays bytes
  that pass the same checks. Exit 2:
  no report stands; keep what was written as incomplete. A status above 128, a session that dropped, or
  output of exit 0 or 1 that lacks the closing lines: the scan was ended from outside and no report stands;
  keep what was written as incomplete and, once no process of the scan runs, scan
  again behind the target proof, in a session that a dropped login does not end. Any other status: no report
  stands and nothing shows its cause; keep what was written as incomplete and give it to the escalation. A
  complete report of a file whose `scanned` line names another interval than `[0, <size>)` for the
  handover's size, whatever its exit: the file is no whole copy of the volume, and the report is none of
  the volume; keep it as incomplete and check the target proof again. On any complete report, a slot of the `roots:` line
  that names a version of another encoding, without `another role`, goes to the escalation with that version.
  Give what the step kept to the escalation.
- **Retry or reconcile:** the scan may repeat behind the target proof. Two complete reports of one image under
  one inspector that differ outside the `image` line go to the escalation together; equal reports clear
  nothing.
- **Rollback or roll-forward:** none.
- **Evidence:** both stream files, the exit status, the inspector's SHA-256 and the handover's value.

## A serving owner whose Report has aged past the bound

`owner-report-stale` (page) reads `entries.report_age_us` on an entry whose `entries.serving` reads `serving`:
the time on the owner's serving clock since the submission of the last Report that showed the owner's own pair
holding (`authority_report_on` in `storage/volume/authority.rs`). Each such Report starts the owner's serving
window anew. A serving owner attempts a Report every Report period whatever it serves, where one is eligible
(`authority_report_due` in the same file), so while each attempt is sent and its device answers each Report
inside its deadline with the owner's own pair holding, the age stays within the larger of
its Report period and its Report deadline, plus one deadline, for a tenure that serves nothing as for one under
writes.
NOT KEPT for two inputs. A clock fault between a Report's submission and its answer: the fault closes the window
at or behind that submission, so the answer in time renews nothing and the age goes on from the window's start
as it was (`authority_deadlines` and `submit_report` in the same file, `renew_after_close` in
`failover/serving.rs`; the case `a_report_in_flight_across_a_clock_fault_does_not_renew_the_window`). A registrant
beside the owner's own pair that the owner refuses, as a second record of its own host ID is: the answer renews
nothing and withdraws the tenure (`authority_terminal` in the same file; the case
`a_lapsed_deferral_keeps_the_immediate_flip_of_a_foreign_holder_and_a_duplicate_own_record`). The age stays within
that bound while each answer renews the window.

Where a serving owner's device completes no commands, or fails every command including the reservation's
Reports with a status that neither aborts nor deposes, the window ends and the owner keeps custody and its
tenure. A Report that ends inside its deadline with such a status closes the window at once. Where no Report
ends, the owner gives up each Report at its deadline, and the window runs out one serving window behind the
submission of the last Report that showed the owner holding; until then the entry reads no refusal and the
owner admits reads, whose device commands stay outstanding. The entry goes on reading `entries.serving`
`serving` under the same
`entries.tenure`, with no `entries.withdrawal`, and behind the window's end it carries
`entries.refusal`: `report-timeout` where no Report ended inside its deadline, `report-malformed` where a
Report ended with such a status. Its `entries.exit` reads null or holds the last exit request that the tenure
took: a status of `received`, `draining` or a `resumed-` label there shows that the request ended no tenure.
The owner admits nothing
outside the window and keeps its state (WINDOW-IS-AVAILABILITY in `failover/serving.rs`): it refuses each
read, and the refusal waits in the owner until the window opens, since no answer leaves an owner outside its
window. The stall holds nothing and leaves its host's health bit true, as this guide's opening states. When the Report's age stays above the page's bound
the alarm pages: once for that tenure, behind the bound of 60 s under the stated premise. The event is no
recovery event of the product until a person acts on the page. While the device stays as it is the state lasts:
the owner has no bound that ends the tenure, and a longer wait leaves the window closed. A device that answers
again ends the event with
no act: the owner's next Report that shows it holding opens the window anew, and the tenure serves on, but for
one whose block's waiting failure was the last that its retries hold: that tenure ends with a rerun, as the
next paragraph states.
NOT KEPT for three inputs. An answer behind the Report's deadline: the owner has given that Report up, and its
answer opens nothing (`authority_deadlines`; the case
`a_report_answered_262_late_leaves_the_window_open_and_renews_nothing`). A Report submitted at or ahead of the
last recorded close, as one in flight across a clock fault is: its answer opens nothing (`renew_after_close`;
the case `a_report_in_flight_across_a_clock_fault_does_not_renew_the_window`). A registrant beside the owner's
own pair that the owner refuses: the answer opens nothing and withdraws the tenure (`authority_terminal`; the
case `a_lapsed_deferral_keeps_the_immediate_flip_of_a_foreign_holder_and_a_duplicate_own_record`). The window
opens anew on the owner's next Report that is submitted behind the last recorded close and answered inside its
deadline, with the owner's own pair holding beside no registrant that the owner refuses.

Under the second form a tenure that has a suffix block to write while its window is still open ends by itself
ahead of any page only where the block's failed writes pass the volume's retries before the serving window
closes: each failed write of the block counts, past the volume's retries the metadata ends failed, and the
owner's state names a rerun (`stage_delta` in `storage/volume/checkpoint.rs`, `ended` in `host/serve.rs`).
NOT KEPT for a short closing, read from the code: where a failed Report closes the window while the failed write
that passes the retries waits, and the window opens again before the Report's age passes the page's number, the
lines that the end of this paragraph names charge the waiting failure at that opening, and the tenure ends with
a rerun ahead of any page. No case runs a short closing with such a write waiting. The case that stands,
`a_block_whose_last_retry_fails_on_the_turn_a_failed_report_closes_the_window_waits_and_ends_its_tenure_once_the_window_opens`,
shows that charge and that rerun on the turn the window opens behind a closing longer than the number, and no more.
Where a failed Report closes the window first, the block's failed write is counted in `entries.write_failed`
and its charge to the block's retries waits, since the metadata's steps return at the window's check ahead of
it (`metadata_staging_admitted` in `storage/volume/authority.rs`): the tenure sends no further write of the
block and stays, as this section states, until the page. So the second form reaches a tenure that has no
suffix block to write while its window is still open, and one whose window a failed Report closed while a
failed write of its block waited. Read from the code, it reaches a third tenure as well: one whose block holds a
record and had no write yet when a failed Report closed the window, since the metadata's steps return at the
window's check ahead of the block's write (`metadata_staging_admitted`, ahead of `stage_delta`). No case runs
that tenure under the second form; `a_block_that_waits_when_a_silent_stall_starts_tickets_beside_the_page` runs
it under the first.
Once a Report opens the window again, the waiting failure is charged
to the retries as they stand: where it was the last that they hold, the metadata ends failed and the owner's
state names a rerun; otherwise the block is sent again, and by no rule at once: it goes once the volume has
room for the write, its recovery I/O share has budget and the window admits it (`stage_delta`).
The last that they hold is the failure that passes the retries, which under two retries is the block's third
failed write: `stage_delta` ends the metadata where the block's failed writes stand above the volume's retries.

The premise. The number stands at or above the deployment's serving window plus its Report period, its Report
deadline, its clock error and the status staleness bound (`STALE_US` in `host/agent.rs`, 3 s), so that a Report
submitted behind the window's end and answered inside its deadline cannot renew the window while the page fires. Twice
the window plus the staleness bound is a sufficient form that needs the window alone, since the owner's bounds
refuse a window at or below its period, deadline and clock error together (`Bounds::new` in
`failover/bounds.rs`): 60 s holds for a window of up to 28.5 s, which covers the gated owner's 10 s
(`2 x 10 + 3 = 23 <= 60`). A deployment with a longer window raises the number by a change of the catalog ahead
of serving with that window; nobody shortens a serving window to fit the catalog. The catalog labels the number
`owner`: a panel of three judges ruled it in the owner's place, and no person chose it.

The row is silent for:

- an owner whose window renews from the shard record: its entry reads no Report age;
- an owner whose serving window is absent: no Report has opened one, and its entry reads no age;
- an entry built with no reading of the serving clock;
- a window that ends and opens again before the Report's age passes the number: for that spell, which stays
  under 60 s, the owner answers no request and its entry carries the refusal named above, the
  next Report that shows the owner holding ends it, and no page fires for it. The ticket
  `serving-window-closed` reads it where the window stays closed for a report's period;
- a second stall of a tenure that has paged once: the row fires once for a shard and tenure, and the shard's
  next tenure pages anew. The page behind a stop of the owner's process, and the page behind a time in which
  the owner could submit no Report, both of which the table's row states, spend the tenure's page as well;
- a device that answers its Reports and withholds single commands: the window renews and the age stays young.
  The ticket `owner-stalled` reads such a tenure's flat count of reads
  ([RB-blocker](RB-blocker.md#an-owner-that-stalls-while-its-health-bit-reads-true)), and a report of schema 16
  carries in `entries.unanswered` the serving duties' count of commands that the device held with no answer for
  30 s or longer, which the ticket `command-unanswered` reads; the count misses some such commands, which
  [RB-hold-device](RB-hold-device.md#a-device-command-that-the-device-held-with-no-answer) lists;
- a device that answers some Reports late and one inside its deadline in each serving window: the window renews
  and the age stays within one serving window. The owner's count of Reports given up (`given_up` of
  `ReportCounts` in `storage/volume/authority.rs`) is the one sign of it. The report carries it as
  `entries.reports_late`, which no row reads: compare two reports of one tenure.

Further rows, each a ticket, can read the same event beside the page. Once the window ends,
`serving-window-closed` tickets the tenure ahead of the page, in both forms of the stall: it reads the refusal
that the entry carries behind the window's end. Where the reconciler reads host reports, `shard-recovering`
counts the shard in class `recovering`, by zone and with no shard named
([RB-blocker](RB-blocker.md#a-shard-that-stays-recovering)). `owner-stalled` tickets the tenure once six of its
reports show no rise of its completed reads, as it does for an idle owner; step T1 of
[its section](RB-blocker.md#an-owner-that-stalls-while-its-health-bit-reads-true) reads an owner that answers
each read with an error as no stall of that procedure. Where a suffix block waited when the stall began,
`suffix-flush-lag` tickets the tenure ([RB-route-recovery](RB-route-recovery.md)). A stall that leaves the
tenure's commands with no answer for 30 s or longer also tickets `command-unanswered`, ahead of the page
([RB-hold-device](RB-hold-device.md#a-device-command-that-the-device-held-with-no-answer)); a stall that fails
each Report ends its commands and does not.

### Step R1: Compare the installed row with the owner's configuration

- **Effect:** READ-ONLY
- **Precondition:** the page fired. The step is taken again, with no page, behind each change of an owner's
  configuration, of the alarm catalog or of the status period, for each owner that `{owner_inventory}` names;
  steps R2 and R3 are taken on a page alone.
- **Target proof:** the alarm's series names the host, the shard and the volume, and `{owner_inventory}` names
  that owner's configuration on that host.
- **Action:** read the row as the deployment's evaluator holds it, its `where`, its `condition`, its `window`
  and its `severity`. The command that prints an installed row: `TBD - BLOCKS EXECUTION` (no evaluator ships on
  this tree; the tree's row stands in `crates/kestrike/src/failover/report/alarms.json`). Read the owner's
  bounds on its host, as the owner's user or as root, since the owner refuses a configuration that its group or
  others can read:
  `grep -E '^(window_us|report_period_us|report_deadline_us|clock_error_us)=' {owner_config}`.
  Hold the row's number against them: it stands at or above the four figures together plus the staleness bound
  of 3 s, which twice `window_us` plus 3 s covers.
- **Expected invariant:** the premise holds, as `2 x 10 s + 3 s = 23 s <= 60 s` does for a window of 10 s. The
  step changes no figure of the owner and none of the catalog.
- **Timeout:** none.
- **Deviation:** the number stands below what the owner's window needs: a Report answered inside its deadline
  can renew the window while the page fires, so the page does not show the event of this section. Record the
  figures and escalate to `{escalation_owner}`: the number is raised by a change of the catalog ahead of serving
  with that window, and nobody shortens a serving window to fit the catalog. The installed row is unread, or
  differs from the tree's: record which, hold the tree's row against the figures and escalate the same way. The
  file prints fewer than the four figures: it is no whole configuration of this owner; record what it prints
  and escalate the same way. On a page, each of these is recorded and the reading goes on at step R2.
- **Retry or reconcile:** read both again behind a change of either.
- **Rollback or roll-forward:** none.
- **Evidence:** the row as read, the four figures and the comparison.

### Step R2: Read the owner's entry

- **Effect:** READ-ONLY
- **Precondition:** the page fired and step R1 was taken.
- **Target proof:** the owner entry of the alarm's series, on reports of one `writer.boot` and one
  `entries.tenure`.
- **Action:** read the fields of the table's "Read first" column on the firing report and on the next report
  of the tenure ([reading a host report](README.md#reading-a-host-report)), and the volume's status checks:
  `aws ec2 describe-volume-status --profile {ec2_read_profile} --region {region} --volume-ids <volume id>`.
- **Expected invariant:** both reports read `serving`, the firing tenure and a refusal, `report-timeout` or
  `report-malformed`, and the age rises by the time between them.
- **Timeout:** none.
- **Deviation:** the next report reads no refusal and an age below the number: a Report showed the owner holding
  again, the window renewed and the event ended with no act. Where the firing report's refusal reads
  `admission`, the read gate refused and the tenure had recorded no cause. A stop of the owner's process that
  outlasted the number leaves that reading, which the table's line states, and so does a time in which the
  owner lived and could send no Report, of which the table's line gives two examples and no full list; the
  firing report does not tell the two apart. A firing report that reads another label rules neither out, since
  a tenure that recorded a cause earlier names it again in `admission`'s place. In each case record both
  reports and that the tenure's page is spent, and tell `{escalation_owner}` the series and the label, and
  that neither a stop of the owner's process nor a Report that could not be sent is proven or ruled out: a
  later stall of this tenure pages nothing. Both reports read `admission` and an age that rises by the time
  between them: no renewal shows in the two samples. They show neither that the process lives now nor that no
  Report ended between the two seals; record both, go on at step R3 and name the label in its escalations.
  The entry reads another `entries.tenure`, an `entries.serving` of `withdrawn` or `closed`, or an
  `entries.withdrawal`: each of the three by itself shows that the tenure ended, and this section ends; the
  alarm that fired on its end leads by its own guide's line, and where none fired, escalate to
  `{escalation_owner}` with the reports. `entries.exit` shows no end by itself: it holds the last exit request
  the owner took (`entries.exit` in `failover/report/contract.json`), and the three fields above decide. A
  status of `received`, `draining` or a `resumed-` label shows that the request ended no tenure; a tenure that
  withdrew later for another cause keeps a `resumed-` label. A status of `withdrawn`, `waiting`, `exited` or
  `overtaken` is set where the tenure's serving closed or withdrew, and a status of `restarting-planned`,
  `restarting-transfer-refused` or `restarting-transfer-unknown` behind the tenure's withdrawal; the three
  fields then show that end. No production code sets
  `restarting-deadline`, `restarting-refused-target` or `restarting-refused-volume`: escalate to
  `{escalation_owner}` on one, and on a status outside these lists. The age reads null: one of the first
  three silences holds now; record
  the report. No next report of the tenure arrives: record the firing report and escalate to
  `{escalation_owner}`.
- **Retry or reconcile:** read the next report.
- **Rollback or roll-forward:** none.
- **Evidence:** the reports read and the EC2 reply.

### Step R3: Name the act and escalate

- **Effect:** READ-ONLY
- **Precondition:** step R2: both reports read `serving`, the firing tenure and a refusal.
- **Target proof:** the reports step R2 read.
- **Action:** escalate to `{escalation_provider}` with the volume and the EC2 reply, and to `{escalation_owner}`
  with the reports. An alarm confers no authority, and this section licenses no act. Two ways end the event while
  the device stays as it is, and each opens with a person's stop of this tenure's owner process. With the
  supervisor held past `RESTART_GRACE_US` (60 s), the standby that the shard record names takes the shard over.
  With a new start of the owner inside that grace, the host runs its same-host restart; over a volume that still
  answers nothing that restart holds, and the standby then takes the shard over as this guide's opening states.
  The stop is a step of a procedure under that step's own decision authority and effect class:
  [step T2 of RB-blocker](RB-blocker.md#step-t2-stop-the-stalled-owner-process) marks the stop of a stalled
  owner's process with its effect class and as TWO-PERSON-REQUIRED, with `{oncall}` as requester and
  `{approver}`. It is a stop request, which the serving loop of such an owner reads at its next turn, and no
  end of the owner's child from outside its supervisor. Step T2's authority covers the stall that its step T1
  proves, by reads that its device leaves unanswered, and no other: this owner refuses each read and issues none,
  so that step does not run on this page. The command and the authority for a stop on this page's reading:
  `TBD - BLOCKS EXECUTION`.
- **Expected invariant:** ownership stays as the records name it, and the owner keeps custody and its tenure.
- **Timeout:** none.
- **Deviation:** the device answers again while the escalation stands: step R2's first deviation.
- **Retry or reconcile:** read the next report.
- **Rollback or roll-forward:** none.
- **Evidence:** the alarm record, the reports and the two escalations.
