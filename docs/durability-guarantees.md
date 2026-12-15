# Durability and failure guarantees

This record holds the durability and failure guarantees that the production code and the repository's
documents state. A grid states what a completed write, an acknowledged mutation, an acknowledged invalidation
and a published checkpoint keep across a crash, a host loss and a planned handoff. After the grid stand the
recorded removal, the losses with their recorded causes, the eligible membership and five recovery events. A
row restates what its cited places say and decides nothing: it adds no promise that the places do not make.
The cited places were read at commit `14d53fd699614c359a09e496d6abbfb9b1741182`, for the device kind `ebs`.

A guarantee names the assumptions it rests on by their names in `docs/storage-assumptions.md`. It carries no
class: a class belongs to the claim that a later change holds against it. One assumption stands in this record
alone, the client's part of the boundary UNRECORDED-INVALIDATE. Every guarantee here speaks of the production
source as test builds compose it, since the owner composition runs behind gates that only test builds open
(DEPLOYED-COMPOSITION in `docs/storage-assumptions.md`). The decisions that name this record stand in
`docs/DECISIONS.md` under the heading "Checkpoint and recovery correctness".

## How to read a row

- **Stating places.** A place is a path, a named item and a few of its words in quotation marks. A search of
  the path for the quoted words finds the place. A quotation never runs past the end of its source line, so
  two quotations side by side, with only a space between them, are consecutive lines of one passage. Every
  word outside quotation marks is this record's restatement. No row holds a line number.
- **Not stated.** Where no place states a guarantee, its cell reads "not stated".
- **Differences.** Where two places state one thing in different words, the row says so.
- **Resting on a decision.** A statement that rests on a decision and on no line of code is marked with the
  opening words of its decision.

## Words

- **The defined durability and failure guarantees** are the rows of this record: the grid, the recorded
  removal, the losses and the eligible membership.
- **A crash.** The owner process ends with no planned exit, and the next incarnation on the same host runs the
  same-host restart (`crates/kestrike/src/failover/restart.rs`, the module's documentation:
  "The same-host restart sequence: the one path by which a restarted process reaches the fencing boundary (FB) on"
  the volume it owns). The recovery events and the boundary UNRECORDED-INVALIDATE use the word for either
  unplanned end, this one or a host loss.
- **A host loss.** The owner's host is lost, and the standby that the shard record names takes the tenure over
  (`crates/kestrike/src/failover/takeover.rs`, the module's documentation:
  "The same-volume takeover: the one path by which the shard record's standby acquires a new tenure on the retained"
  active volume).
- **A planned handoff.** The planned transfer of a serving tenure to its named standby: the owner drains,
  withdraws and writes the transfer (`crates/kestrike/src/failover/planned/machine.rs`, the module's
  documentation: "THE CUT RULE: the machine withdraws only on the acknowledgment of the certify it requested last, when the"
  acknowledged record meets the rule's conditions; `docs/runbooks/failover/RB-handoff.md`, the row
  Applies to / excludes: "A planned transfer of one shard to the standby its record names").
- **A recovery.** The next tenure's warm bootstrap, after a restart and after a takeover alike. It reads the
  checkpoint, the cut and the ancestry that the shard record names
  (`crates/kestrike/src/storage/volume/warm.rs`, the module's invariants:
  "SOURCE-LICENSES: a volume stages a warm bootstrap only from a [`WarmSource`], which names the checkpoint, cut and"
  "ancestry of the shard record a restart's or takeover's acknowledged write committed").
- **A completed write.** A device write whose terminal is a successful completion
  (`crates/kestrike/src/storage/mod.rs`, the module's index of invariants:
  "Completed: every write of a fill's record reached a successful device terminal").
- **An acknowledged mutation.** A membership change whose record the tenure's suffix admitted: an INSERT, a
  REMOVE or a REPLACE. The suffix refuses a record before its acknowledgment where it cannot keep the promise
  that the acknowledgment would make (`crates/kestrike/src/storage/recovery/suffix.rs`, the module's
  documentation: "refuses an append before its acknowledgment when the promise it would make cannot be kept").
- **An acknowledged invalidation.** An INVALIDATE whose INVALIDATED the owner queued
  (`crates/kestrike/src/net/owner.rs`, `NoAckBeforeAuthoritative`:
  "queues an INVALIDATE's INVALIDATED only once it applies the acknowledged success of a page write that carried the INVALIDATE's entry").
- **A published checkpoint.** A checkpoint whose Publish committed, so the shard record names its slot
  (`crates/kestrike/src/storage/checkpoint.rs`, `VerifiedBeforePublish`: "so a published slot names the whole cut").
- **Eligible.** An entry is eligible when it belongs to the eligible membership that this record states below.

`crates/kestrike/src/storage/mod.rs`, the module's index of invariants, gives the scope of the live
acknowledgements: "Acknowledgements apply to the live storage that performed each operation". What a later
tenure keeps of them is what the grid states.

## The grid

Each cell names the invariant or the property that states the guarantee, its place, and the assumptions the
guarantee rests on. No cited place gives a cell's assumptions as a list. This record derives each list from the
premises that the cell's cited places name, from the commands that the column's sequence issues and from six
rules, and writes it in the order of `docs/storage-assumptions.md`. The rules stand here once.

- Every recovery reads the medium behind the fence gate, so it rests on GATE-BEFORE-MEDIUM
  (`crates/kestrike/src/storage/volume/warm.rs`, SOURCE-LICENSES:
  "coverage fencing; the gate value then licenses the reads, as it licenses every medium command").
- A cell whose recovery loads entries rests on what the warm load rests on: DURABLE and S2 for the units it
  reads, STORE-CONTRACT for the shard record that names them, EXPIRY-CLOCK for the conversion of each entry's
  expiry (`crates/kestrike/src/storage/portable/mod.rs`, the module's documentation: the portable pair is one
  "which carries a binding's expiry across a crash, restart or host replacement in physical time"), and
  ONE-SLOT-COUNT for a tenure that reads another tenure's history
  (`crates/kestrike/src/storage/recovery/suffix.rs`, ONE-SLOT-COUNT: every tenure that
  "can write or read a volume's retained history runs one effective pool slot count, and that count is at most the"
  volume layout's entry cap). The row of an acknowledged invalidation rests on the store's coverage, so of
  these it names STORE-CONTRACT alone.
- A cell that rests on STORE-CONTRACT rests on RESTORE as well where the store was rolled back.
- A same-host restart issues the self preempt, so the END premise of a cell across a crash is END-self. The
  self preempt names the own key alone, so it preempts no other registration and the cell names no
  NEW-EXCLUSION (`crates/kestrike/src/storage/device/reservation.rs`, `ReservationCommand::PreemptAndAbort`:
  "naming the own key as both CRKEY and PRKEY"). The related property at a restart's fence is
  NoPredecessorEffectAfterFB (`crates/kestrike/src/oracle/ownership.rs`, the monitor's first rule: at restart
  "fences, the related restart property is the Tenure model's"
  "`NoPredecessorEffectAfterFB`, which bounds late landings of writes an" ended incarnation issued before the
  fence). Where the restart takes its lineage arm, END-foreign and NEW-EXCLUSION stand in place of END-self
  (`crates/kestrike/src/failover/restart.rs`, step 5: the "restart takes the lineage arm of steps 6 to 9").
- A cell that rests on the preservation model's fence rests on the model's lineage registrant set as well, a
  premise with no row, which the section on END in `docs/storage-assumptions.md` names.
- Where the shard record still names the outgoing tenure after a refused or unknown transfer, the outgoing
  owner restarts on its own host, and that recovery rests on what the column of a crash names.

The losses under a row stand in the section on losses, each with its recorded cause.

| What | Across a crash | Across a host loss | Across a planned handoff |
| --- | --- | --- | --- |
| A completed write | The write is on the volume. `crates/kestrike/src/storage/recovery/mod.rs`, the premise under NO-REISSUE: "a `Written` terminal stands for persistence under the profile's completion-without-volatile-cache assumption". `crates/kestrike/src/storage/device/profile.rs`, the landing rule: a write whose range qualifies "leaves all old or all new" "bytes in its range after a crash, a reset or an error status". A write of the earlier incarnation that lands late changes no served byte (`crates/kestrike/src/failover/restart.rs`, NoPredecessorEffectAfterFB: a landing that passes the read's checks "carries that entry's own identity and checksummed bytes"). Rests on DURABLE, END-self and S2. | `quint/README.md`, the premise DURABLE of the preservation model: a completed write and a landed attempt "is on the volume, and host loss reverts none of them"; and `AttemptsAgree`: "Every pending attempt targets a quarantined unit or the unit its own write owns." Rests on DURABLE, END-foreign, NEW-EXCLUSION and S2. | "not stated" for the completed write itself. The planned exit machine states what the withdrawal does not wait for (`crates/kestrike/src/failover/planned/machine.rs`, the module's documentation: "No [`Input`] counts outstanding device commands, so no withdrawal waits on an unrelated device completion."), and the recovery after a transfer is the recovery of this row's cells across a crash and across a host loss (`quint/README.md`, the suffix model: "the recovery after the transfer, the target's or the" "outgoing owner's same-host restart after a refused or unknown transfer, is" "`recover`, which then records `handoffRecover`."). |
| An acknowledged mutation | A record in a block of the durable prefix replays at the restart's recovery. The suffix model states its properties for a successor (`quint/README.md`, the suffix model: the successor's fence ends the "attempts, and its recovery replays the checkpoint and then every suffix of" the chain from the cut); this cell applies them to the restart because the restart stages the same warm bootstrap (`crates/kestrike/src/storage/volume/warm.rs`, SOURCE-LICENSES: the source names what "a restart's or takeover's acknowledged write committed"). The properties, in `quint/README.md`, are `ReplayReflectsCut` ("A recovery loads only acknowledged entries, and every checkpoint entry it does not load is excluded by a whole tombstone or superseded by a later level") and `Retained` ("Every entry live at the last durable block recovers unless a whole tombstone excludes it", a later level superseded it, or a block its insert depends on is not intact). `crates/kestrike/src/storage/recovery/delta_replay.rs`, the module's documentation: "FRONTIER: every REMOVE, and the REMOVE half of every REPLACE, in a whole record of any suffix excludes its" identity, and "NO-SKIP: an INSERT applies only before its suffix's first hole; the inserts behind it are named as dropped." An acknowledged record past the last durable block is the unflushed tail, which the suffix bounds (`crates/kestrike/src/storage/recovery/suffix.rs`, REFUSE-BEFORE-ACK: "`uncertified` blocks past the certified end, so the records a replay could count as unflushed tail stay bounded"). Rests on DURABLE, END-self, EXPIRY-CLOCK, STORE-CONTRACT, ONE-SLOT-COUNT and S2. | The successor's recovery replays the suffix chain. `quint/README.md`, the suffix model: host loss keeps the open block and every unlanded attempt from the successor, and the successor's fence ends the "attempts, and its recovery replays the checkpoint and then every suffix of" the chain from the cut; `Retained`, `ReplayReflectsCut` and `UncertifiedBounded` ("The head runs at most `UNCERTIFIED` blocks past the certified end, so the acknowledged records a replay could count as an unflushed tail stay bounded") state what recovers. Rests on DURABLE, END-foreign, NEW-EXCLUSION, EXPIRY-CLOCK, STORE-CONTRACT, SAME-VOLUME, ONE-SLOT-COUNT and S2. | `quint/README.md`, the suffix model's `HandoffCutIsExact`: "The recovery after a planned transfer loads exactly the membership at the withdrawal, the drain's checkpoint and its sealed suffix certified through the head", "unless a fault damaged a block from the cut to the head and the replay reports damage"; and `TransferAtCertifiedHead`: "The planned transfer follows a certify through the head, the durable end of the sealed suffix, with no record in the open block". `crates/kestrike/src/failover/planned/machine.rs`, THE CUT RULE: "W3: the newest suffix position is settled at the certified end, and the record's own-session suffix is" certified at that end. Rests on DURABLE, END-foreign, NEW-EXCLUSION, EXPIRY-CLOCK, STORE-CONTRACT, SAME-VOLUME, ONE-SLOT-COUNT and S2. |
| An acknowledged invalidation | The versions that the INVALIDATE names stay out. `crates/kestrike/src/storage/cache/coverage.rs`, the module's invariants: "ACK-ON-COMMIT: [`Fencing::cover_page`] returns [`Progress::Done`], the INVALIDATE's acknowledgment point, only on" the acknowledged success of its own compare-and-swap of the coverage page. `crates/kestrike/src/failover/restart.rs`, step 9: "Fence every coverage page under the new session (`Fencing::fenced`), so the acknowledged invalidations" "precede the tenure's service". `crates/kestrike/src/storage/volume/warm.rs`, RETAINED-OR-REFUSED: the load omits a "`(key, version)` the tenure's fenced coverage covers". The owner's removal reaches further than the versions that the INVALIDATE names (`crates/kestrike/src/net/owner.rs`, `Owner::invalidate_interval`: "Removal ends every version of `key`, treating versions outside `interval` as hidden evictions"); a version outside them is a removed entry, under the row of an acknowledged mutation. Rests on STORE-CONTRACT. | `crates/kestrike/src/storage/cache/coverage.rs`, CARRY-FORWARD: every INVALIDATE an "earlier tenure acknowledged is in a successor's coverage once the successor fenced every page". `crates/kestrike/src/failover/takeover.rs`, step 9: the takeover fences every coverage page under the new session, "so the acknowledged invalidations precede the tenure's service". `quint/README.md`, the coverage model's `FencedCoverageComplete`: "A tenure that fenced every page covers every INVALIDATE an earlier tenure acknowledged." Rests on STORE-CONTRACT. | `crates/kestrike/src/failover/planned/machine.rs`, THE CUT RULE: "W4: the newest coverage reading, fed after mutations stopped, shows no write that can still be acknowledged". The drain acknowledges nothing it still holds (`crates/kestrike/src/net/owner.rs`, `Owner::drain`: "Entering `DrainStage::Mutations` drops the held INVALIDATEs unacknowledged"), and the target fences every coverage page in its own restart, as across a crash. Rests on STORE-CONTRACT. |
| A published checkpoint | The recovery reads the slot that the store names, and that slot holds the published capture. `crates/kestrike/src/storage/checkpoint.rs`, the module's invariants: "`RootNamedByStore`: [`SlotReader`] reads only the slot `ck` names and the delta blocks of the record's ancestry"; `ReservedBeforeWrite`: "so no unit of a slot the store may name is written (`SlotNotOverwrittenWhileNamed`)"; `VerifiedBeforePublish`: "so a published slot names the whole cut". `quint/README.md`, the prefix model: `NamedSlotHoldsItsCapture` ("The slot the store names holds the units of the capture its Publish published.") and `NoStaleLoad` ("A warm recovery loads the named capture's own units."). Rests on DURABLE, END-self, EXPIRY-CLOCK, STORE-CONTRACT, ONE-SLOT-COUNT, PUBLISH-INTERVAL and S2. | `quint/README.md`, the preservation model: `Retained` ("Every possibly named cut's rows and eligible payloads, and outside a store restoration the named cut's, are on the media or on a damaged unit (retention across host loss)."), `LossIsFaultLocal` ("Recovery loads every eligible entry of the cut whose row unit and payload unit are undamaged."), `NoResurrection` ("Recovery loads only entries eligible at the cut, and no entry a later fill of its key superseded.") and `RecoveredInstalled` ("Recovery installs exactly the entries it reports recovered."). The model's index states the condition: "BGR is qualified at the stated bounds, conditional on `END`, NEW-EXCLUSION," "DURABLE and EXPIRY-CLOCK, on RESTORE for the rollback cases, and on the durable" "lineage registrant set the fence reads from tenure arithmetic". Rests on DURABLE, END-foreign, NEW-EXCLUSION, EXPIRY-CLOCK, STORE-CONTRACT, SAME-VOLUME, ONE-SLOT-COUNT, PUBLISH-INTERVAL and S2. | `crates/kestrike/src/failover/planned/machine.rs`, THE CUT RULE: "W1: the tenure's possibly named set settled to the record's checkpoint" and "W2: the record names the checkpoint of this drain's acknowledged Publish". `quint/README.md`, the suffix model's `TransferFollowsPublish`: "At the planned transfer the exit has published its checkpoint after fills stopped". The transfer write keeps what the recovery reads: `quint/README.md`, the tenure model's handoff schedule, says that it keeps the shard record's "checkpoint, cut and suffix chain, which the suffix model's recovery reads" "unchanged; no Quint case checks that premise, which the transfer writer's Rust" tests carry. Rests on DURABLE, END-foreign, NEW-EXCLUSION, EXPIRY-CLOCK, STORE-CONTRACT, SAME-VOLUME, ONE-SLOT-COUNT, PUBLISH-INTERVAL and S2. |

Three notes on the grid, each from a cited place.

- The retention across a host loss is conditional, and its preservation runs stand under `blocked`.
  `quint/README.md`, the preservation model's evidence state:
  "`verification/quint/expected.json` blocks each run on the END provider" contract and on the difference
  between the runtime's holder-only preempt and the model's fence. The section on END in
  `docs/storage-assumptions.md` names those open items. The suffix model, which the cells of an acknowledged
  mutation cite, states its own premises and does not establish them (`quint/README.md`:
  "The model states and does not establish END, DURABLE and NEW-EXCLUSION, as" the preservation model does).
- The model and the code differ on a damaged suffix. `quint/README.md`: the suffix model's `Retained` loses to a
  damaged certified block only the entries that depend on it, and the Rust warm load refuses the whole
  "slot on any damaged suffix history". The section on losses states what the code does.
- A recovered entry is served under the read's checks (`crates/kestrike/src/storage/mod.rs`, the module's index
  of invariants:
  "IDENTITY-BEFORE-BYTES: a volume read exposes payload bytes only as chunks whose crc32c matched the header's table").

## The recorded removal

A removal that the suffix recorded leaves its identity out of every recovery that reads the whole record
(`crates/kestrike/src/storage/recovery/delta_replay.rs`, the module's documentation:
"FRONTIER: every REMOVE, and the REMOVE half of every REPLACE, in a whole record of any suffix excludes its"
"identity whatever the holes: a tombstone depends on no other record, and an identity names one incarnation").
A removal whose record never reached the medium leaves its entry eligible (`quint/README.md`, the preservation
model's definitions: an eviction whose "tombstone never reached the media leaves its entry in S, and its payload"
"unit stays held.").

The guarantee rests on a rule that the code keeps: a retired slot returns only once the block that names its
removal lies inside the durable prefix. The rule is no storage assumption, so `docs/storage-assumptions.md`
leaves it out.

| Rule | Stating places | Difference | Rests on |
| --- | --- | --- | --- |
| EXCLUSION-BEFORE-REUSE | `crates/kestrike/src/storage/recovery/mod.rs`, the module's invariants: "EXCLUSION-BEFORE-REUSE: a resident retirement's position is `NO_RECORD`", or the suffix position of the newest recorded removal, and "a slot whose position names a block is admitted only once that block lies inside the durable prefix". `crates/kestrike/src/storage/recovery/durable.rs`, `reusable`: "while admission is open a slot whose record is needed returns only once the block naming it lies inside the durable prefix"; the function takes a flag for closed admission, "with `closed` when the call observed admission closed under the gate". | The two differ once admission is closed. The rule's text in `crates/kestrike/src/storage/recovery/mod.rs` admits a slot whose position names a block only once that block lies inside the durable prefix, and has no clause for closed admission. `reusable` admits every slot with no right left once its call observed admission closed, whatever the slot's position: the last clause of its contract admits a slot at zero rights where `closed` holds. The index of invariants in `crates/kestrike/src/storage/mod.rs` states the close clause in words: "and after a pool-gate holder observes close it returns held slots". | DURABLE: a block enters the durable prefix at its `Written` terminal (`crates/kestrike/src/storage/volume/checkpoint.rs`, the module's documentation: "which the persistence profile makes the block's persistence, advances the log's durable prefix"). The caller's side of the rule is HOLD-UNTIL-DURABLE (`crates/kestrike/src/storage/recovery/suffix.rs`, the module's documentation: "HOLD-UNTIL-DURABLE, the caller's obligation: an append returns the position of its record's last block, and the" caller holds a retired slot until `reusable` admits that position). |

## Losses, each with its recorded cause

An object that a recovery drops is accounted to one of the causes below. In this section a label in code form,
such as `suffix-tail`, names a row of the corruption table that stands in
`crates/kestrike/src/storage/recovery/mod.rs` under the heading "# Corruption classes"; this record cites those
rows by label and does not copy them. A refusal ahead of an acknowledgment is no loss:
`crates/kestrike/src/storage/recovery/suffix.rs` states "REFUSE-BEFORE-ACK: every refusal precedes any change",
so a refused append or publication was never acknowledged and leaves the membership as it was.

| Loss | What is lost | Recorded cause | Stating places |
| --- | --- | --- | --- |
| Damage that a recovery reader meets | By the action of the damage's row in the corruption table. | The row's label and its class label. The rows: the root rows, the activation rows, the `header-` rows, `unit-header`, `unit-chunk`, `unit-data-content`, `unit-count`, `unit-0-counts`, `unit-unread`, `slot-contradiction`, `slot-repeat`, `block-header`, `block-chunk`, `block-content`, `block-unread`, `suffix-damage`, `suffix-tail`, `suffix-dropped`, `guard-refusal`, `attach-unreadable`, `attach-stale-write`, `attach-other-encoding` and `withheld-entry`. | `crates/kestrike/src/storage/recovery/mod.rs`, the corruption table's lead, states the three actions: "`recover` proceeds and loses nothing beyond what the damage destroyed", "`skip` yields nothing from the damaged unit", and "`refuse` ends the load or the attach with a typed outcome and installs nothing". |
| A checkpoint unit that fails its check | The entries with a checkpoint row on the unit. The load installs the rest and keeps the damage as its loss record. Where the failed units leave no whole entry of the slot, the attach refuses and installs nothing. | Rows `unit-header`, `unit-chunk` and `unit-data-content`; the alarm `StaleWrite`; `WarmReport`, with `failed_units` and `first_damage`. | `crates/kestrike/src/storage/recovery/mod.rs`, rows `unit-header` and `unit-chunk`: "The unit adds no row and is listed as failed, the entries with a row on it are lost, and the alarm is `StaleWrite`." `crates/kestrike/src/storage/checkpoint.rs`, `RootNamedByStore`: such a unit "loses only the entries with a row on it (`LossIsFaultLocal`)". `crates/kestrike/src/storage/volume/warm.rs`, `stage_warm`: a load whose failed units lose "entries installs the rest and keeps its damage as the loss record, which the recovery report carries". `crates/kestrike/src/storage/volume/report.rs`, `WarmReport`: "Loss accounting for a warm bootstrap's slot and its suffix." and, for `failed_units`, "Slot units that failed their identity, crc or content check; the entries with a row on them are lost." |
| The unflushed tail of a suffix | The acknowledged records in the blocks behind the suffix's last durable block. An insert among them is absent after the recovery. A removal among them leaves its entry eligible, with its unit still held. | Row `suffix-tail`; `WarmReport`, with `suffix_tails`. | `crates/kestrike/src/storage/recovery/mod.rs`, row `suffix-tail`: "Any other hole ends the suffix's unflushed tail, and the records before it apply." `crates/kestrike/src/storage/volume/report.rs`, `WarmReport`, the fields `suffix_damage` and `suffix_tails`: "Suffixes whose first hole is damage, and suffixes whose first hole ends their unflushed tail." `crates/kestrike/src/storage/recovery/suffix.rs`, `SuffixLimits`: "so the acknowledged records a replay could count as an unflushed tail stay bounded". |
| An entry that the load's conversion omits | A binding published live-only, and a version that the tenure's fenced coverage excludes though no INVALIDATE named it: every version of a key on a saturated page, the versions inside the hull that replaces a key's intervals, and a version-0 entry whose key the coverage touches. | `WarmReport`, with `omitted`: one count for every entry that the conversion omits, the expired and the invalidated among them. | `crates/kestrike/src/storage/volume/warm.rs`, `convert`, omits and counts each kind ("is omitted, and its units stay free"), and `live_only` names the live-only binding: the absent pair "stays live-only: no load can honor its deadline, so every load omits its entry." `crates/kestrike/src/storage/cache/coverage.rs`, `Coverage::excludes`, the one rule that FILL admission and warm recovery apply: "A saturated page of `key` excludes every version."; and `Limits`: "The bounds a coverage write keeps: past `intervals` intervals of one key on a page, the key's intervals become" "their hull; past `page_bytes` encoded bytes, the page is written saturated." `crates/kestrike/src/storage/volume/report.rs`, `WarmReport`, the field `omitted`: "Entries the conversion omitted: a portable pair whose deadline lies at or below the earliest bound of the load's" reading, a covered version, or a version-0 entry whose key the coverage touches; the field's documentation does not name the live-only binding, which `convert` counts with the rest. |
| A refused warm load | Nothing by the refusal itself: the load installs nothing and holds, and the volume and its recovery evidence stay for a later load. A slot that loads cold, a damaged suffix history, an unread unit or block, a refusal of the load guard and a withheld entry each end this way. | The typed refusal `LoadRefusal`, and `LoadCause`, the class of the check that refused: `Saved`, `Limit` or `Clock`. Rows `unit-count`, `unit-0-counts`, `slot-contradiction`, `suffix-damage`, `suffix-dropped`, `guard-refusal`, `attach-unreadable`, `attach-stale-write`, `attach-other-encoding` and `withheld-entry`. | `crates/kestrike/src/storage/volume/warm.rs`, RETAINED-OR-REFUSED: "A refused attempt keeps the volume and its recovery evidence for a later load". `crates/kestrike/src/storage/recovery/mod.rs`, rows `attach-stale-write`, `attach-unreadable`, `suffix-damage` and `guard-refusal`: "The attach refuses `Unloadable(StaleWrite)` and installs nothing.", "The attach refuses `Unloadable(Unreadable)` and installs nothing.", "Damage or an unread LSN blocks installation." and "Nothing loads, and the attach refuses `Unloadable` with the rule". `crates/kestrike/src/storage/recovery/load_guard.rs`, `LoadCause`: "[`LoadCause`] classifies the check that refused a warm load.", with "`Saved` classifies damaged, malformed or contradictory saved state.", "`Limit` classifies saved state that exceeds the reader's storage limits or uses an incompatible" representation, and `Clock`, "The recovery clock's verdict." |
| The report of the batch load guard | What `guarded_load` reports for a checkpoint whose entries fail the guard as a set: a cold start that loads none of them. At a warm attach the same refusal ends as row `guard-refusal` states, under the loss of a refused warm load. | `EvictCause` for each entry (`Refused`, `StaleWriteLoss` or `Unreadable`), then one alarm that names the `LoadRefusal`. | `crates/kestrike/src/storage/recovery/load_guard.rs`, the module's documentation ("Admission of a recovered checkpoint: a warm start loads every entry, a cold start loads none."), `LoadEvent` ("What a cold start reports: one `Evict` per checkpoint entry, in checkpoint order, then one `Alarm`.") and `EvictCause` ("Why a checkpoint entry was evicted at load."). |
| The cold fallback | What the refused checkpoint held: one exact-version write clears the shard record's checkpoint, cut and ancestry, and the next incarnation opens cold. | `LoadCause::Saved` or `LoadCause::Limit`, recorded with the load's refusal through `RecoveryStatus::fell_back`. The clear has further conditions, and every other refused load holds with the shard record unchanged: a load refused with `LoadCause::Clock`, one with no recorded cause, and one of cause `Saved` or `Limit` that fails a condition of the clear. | `crates/kestrike/src/host/fallback.rs`, the module's documentation ("When a bring-up stops before `Live`, [`decide`] evaluates the load's [`Account`]" and "[`fall_back`] calls [`Client::drop_checkpoint`]") and `fall_back` (a "committed drop records the load's refusal and cause in `recovery` with [`RecoveryStatus::fell_back`]"). `docs/DECISIONS.md`, the section on recovery: "A warm load refused with the recorded cause `Saved` or `Limit` clears its shard record's checkpoint, cut and ancestry by one exact-version write", "The clear is issued only where nothing of the device went unread, the tenure's authority and the device's identity stand, the tenure holds its complete coverage fencing, and the cold root decision over the same root pair would reset or format.", "Every other refused load holds with the record unchanged, a load with no recorded cause among them.", and "a cold open gives up only what the refused checkpoint held". |

## The eligible membership

The eligible membership of a recovery and of a planned handoff is the set that the preservation model names S.
`docs/DECISIONS.md` defines it so, in the decision of 2026-12-15 that opens
"The eligible membership of a recovery and of a planned handoff". `quint/README.md`, the preservation model's
definitions, gives the set:
"S is `eligibleIn(named)`: the payloads the cut's rows name, minus the" "eligible-entry exclusions", where
"The cut is the slot the store names, read with every journal record whose" LSN is at or above the cut's LSN.
The model gives four exclusions ("An entry is excluded by an acknowledged"
"invalidation (coverage page), an expiry (the row's deadline, under"
"EXPIRY-CLOCK), a tombstone on the frontier at or above the cut's LSN, or" "accounted damage"). A decision adds
a fifth, which the section on the fifth exclusion names.

| Exclusion | What excludes the entry | Stating places beside the model's definition |
| --- | --- | --- |
| An acknowledged invalidation | The coverage page that carries the invalidation's entry. | `crates/kestrike/src/storage/volume/warm.rs`, RETAINED-OR-REFUSED: the load omits a "`(key, version)` the tenure's fenced coverage covers, or a record of version 0 whose key the coverage" touches. |
| An expiry | The row's deadline, under EXPIRY-CLOCK. | `crates/kestrike/src/storage/volume/warm.rs`, RETAINED-OR-REFUSED: an entry is "omitted only on evidence that it left the retained set or never joined it: a portable pair that every later" load judges expired too. |
| A tombstone on the frontier at or above the cut's LSN | A whole removal record on the medium. | `crates/kestrike/src/storage/recovery/delta_replay.rs`, the module's documentation: "FRONTIER: every REMOVE, and the REMOVE half of every REPLACE, in a whole record of any suffix excludes its" identity. |
| Accounted damage | A damaged unit, which takes with it every entry with a row or its payload on it. | `quint/README.md`, the preservation model's definitions: "A damage set is the set of entries a damaged unit takes with it". The section on losses gives the code's causes. |
| An entry whose invalidation has an ambiguous outcome | The decision that the section on the fifth exclusion names; the boundary UNRECORDED-INVALIDATE ends it. | No line of code states this exclusion; the section on the fifth exclusion gives the places that carry part of it. |

The places differ: the code's load omits two kinds of entry that the model's definition does not name. The
section on losses holds both, in the loss of an entry that the load's conversion omits.

- A binding published live-only (`crates/kestrike/src/storage/volume/warm.rs`, RETAINED-OR-REFUSED: the absent
  pair "[`PortableExpiry::ABSENT`] of a binding published live-only, whose deadline no load can honor").
- A version that the fenced coverage excludes though no INVALIDATE named it
  (`crates/kestrike/src/storage/cache/coverage.rs`, `Coverage::excludes`:
  "A saturated page of `key` excludes every version.").

### The fifth exclusion

The exclusion of an entry whose invalidation has an ambiguous outcome rests on a decision and on no line of
code: the decision of 2026-12-15 in `docs/DECISIONS.md` that opens
"An invalidation whose outcome is unknown at a crash or at a transfer". The repository says three things of
the case:

- The model's S excludes acknowledged invalidations only. `quint/README.md`, the cross-model joins: a witness
  "reaches a recovery that loads key 1's entry beside key 0's entry, whose"
  "INVALIDATE committed its page write while the reply timed out", and key 0's entry is in
  "the model's S, which excludes acknowledged invalidations only".
- The warm load omits an entry that its tenure's fenced coverage covers. `quint/README.md`, the cross-model
  joins: the Rust warm "load omits an entry its tenure's fenced coverage covers" (RETAINED-OR-REFUSED of
  `crates/kestrike/src/storage/volume/warm.rs`).
- The model's index leaves the case open. `quint/README.md`, the cross-model joins: the projection
  "leaves open whether" "a committed, unacknowledged INVALIDATE removes its entry from S".

The decision reads the case as an invalidation. Two rules of the code carry that reading, and one boundary
ends it.

- **Left out by the fenced coverage.** A version is left out after a recovery where the recovering tenure's
  fenced coverage excludes it: by an acknowledged invalidation, or by a coverage write that committed whether
  or not it was acknowledged. `crates/kestrike/src/storage/cache/coverage.rs`, the module's invariants:
  "CARRY-FORWARD: a coverage write an earlier tenure submitted either commits before a successor's fence"
  "commits, and the fence's read carries its entry, or fails its version condition".
  `crates/kestrike/src/storage/volume/warm.rs`, RETAINED-OR-REFUSED: the load omits a
  "`(key, version)` the tenure's fenced coverage covers".
- **Left out by a removal record.** An identity is left out where a whole removal record of it stands in a
  suffix that the recovery reads. Where the tenure's suffix must record every membership change, the
  invalidation of a resident object appends that record ahead of any change
  (`crates/kestrike/src/storage/remove.rs`, `clear_member`:
  "With the suffix required, the removal's REMOVE record is appended"; the module's documentation: a found
  pair's suffix record is "appended after the cutoff read and before any store"), and FRONTIER of
  `crates/kestrike/src/storage/recovery/delta_replay.rs` excludes the identity.
- **UNRECORDED-INVALIDATE.** An INVALIDATE that was never acknowledged and left neither a committed coverage
  write nor a whole removal record is not an invalidation after a crash: the earlier version may be served
  again, with its exact bytes, until the client's resend is acknowledged.
  - Consequence: a reader can see a miss in the old tenure and then the earlier bytes after the recovery. The
    owner removes the object ahead of the coverage write (`crates/kestrike/src/net/owner.rs`,
    `Owner::invalidate_interval`: it "removes `key`'s object and revokes its current attempt" and
    "then holds the entry in the tenure's coverage to block FILL admission").
  - The client's part is an assumption, which this record alone states: an INVALIDATE holds from its
    INVALIDATED on, and a client that received none sends it again (`crates/kestrike/src/net/client.rs`,
    `Client::invalidate`: "The client sends the frame once; retrying is the caller's." and
    "so the caller resends with a new `invalidate` call").
  - The boundary cannot be closed: no durable record names the request, and a successor cannot tell it from a
    request lost ahead of the owner.
  - The boundary rests on a decision: the decision of 2026-12-15 in `docs/DECISIONS.md` that opens
    "An INVALIDATE that was never acknowledged".

### The membership that was eligible at the withdrawal

For a planned handoff, the membership that was eligible at the withdrawal is S at the withdrawal, with the
five exclusions above, by the decision that defines the eligible membership. `quint/README.md`, the suffix
model's `HandoffCutIsExact`:
"The recovery after a planned transfer loads exactly the membership at the withdrawal, the drain's checkpoint and its sealed suffix certified through the head".
`crates/kestrike/src/failover/planned/machine.rs`, UNOPENED, names the same property at a planned restart or
roll of a tenure whose log stayed closed: the next
"tenure replays the checkpoint and the certified predecessor suffixes this tenure loaded (`HandoffCutIsExact`)".
The places differ: the model's property names no entry that the load's conversion omits, and the target's
warm load omits a binding published live-only and a version that the fenced coverage excludes though no
INVALIDATE named it, at a handoff as at every load
(`crates/kestrike/src/storage/volume/warm.rs`, RETAINED-OR-REFUSED:
"The omission applies alike to a checkpoint entry and to a"
certified suffix's insert).

## Recovery events

Five recovery events, each with the guarantee it rests on. Where an event rests on a row of the grid, its
assumptions are that row's.

| Event | The guarantee it rests on | Assumptions |
| --- | --- | --- |
| After a crash that follows an acknowledged invalidation, the object stays invalidated across restarts and transfers. | The row of an acknowledged invalidation. The coverage only grows (`quint/README.md`, the coverage model's `CoverageNeverDecreases`: "No page's fence or blocked set shrinks across its committed writes"), each next tenure fences every page before it serves (step 9 of `crates/kestrike/src/failover/restart.rs` and of `crates/kestrike/src/failover/takeover.rs`), and the warm load omits what the fenced coverage covers (RETAINED-OR-REFUSED). | Those of the row of an acknowledged invalidation. |
| An invalidation whose outcome is unknown at a crash or at a transfer is treated as an invalidation. | The fifth exclusion. The statement rests on a decision and on no line of code: the decision of 2026-12-15 in `docs/DECISIONS.md` that opens "An invalidation whose outcome is unknown at a crash or at a transfer". The rules of the fifth exclusion, left out by the fenced coverage and left out by a removal record, carry it where the invalidation left a committed coverage write or a whole removal record, and UNRECORDED-INVALIDATE ends it. | For the coverage rule, those of the row of an acknowledged invalidation. For the removal record, those of the row of an acknowledged mutation. The client's part of UNRECORDED-INVALIDATE. |
| Over a corrupted or unreadable checkpoint unit or journal block, recovery serves correct bytes alone and accounts each lost object to the damage. | The read's checks (`crates/kestrike/src/storage/mod.rs`, the module's index of invariants: "IDENTITY-BEFORE-BYTES: a volume read exposes payload bytes only as chunks whose crc32c matched the header's table"), the locality of a failed unit's loss (`crates/kestrike/src/storage/checkpoint.rs`, `RootNamedByStore`: "loses only the entries with a row on it (`LossIsFaultLocal`)"), and the rows of the section on losses, which name the cause of each loss. `docs/DECISIONS.md` holds the open question of what a recovery keeps beside the damage: "Whether a recovery under corruption keeps the objects that the damage leaves untouched is decided from evidence". | Those of the rows of an acknowledged mutation and of a published checkpoint, in the grid's column for the crash, the host loss or the planned handoff that the recovery follows. |
| After a planned handoff whose transfer write lands, the successor recovers exactly the eligible membership. | The cells of an acknowledged mutation and of a published checkpoint across a planned handoff: `HandoffCutIsExact`, with THE CUT RULE of `crates/kestrike/src/failover/planned/machine.rs` as the order that the withdrawal keeps. The membership is the one that the section on the membership at the withdrawal defines, with the difference it names. | Those of the two cells. |
| Where the transfer write is refused or its outcome is unknown, ownership follows the shard record as read after the outcome. | `crates/kestrike/src/host/duties_roll.rs`, TRANSFER-OFF-POLL: after a refused or unknown outcome the duties feed the machine only "the shard record of a view submitted after that outcome: a record naming this tenure ends in one same-host" "restart ([`Rerun::Planned`]), and a later tenure ends [`Exit::Deposed`]". `docs/runbooks/failover/RB-handoff.md`, the section on what the code does: "After a refused or unknown transfer the owner reads the record from a view issued after the outcome: its own" tenure restarts once. `docs/runbooks/failover/RB-unknown-write.md`, the section on what the code does: "A planned transfer write that returns unknown leaves the outgoing owner withdrawn. It reads the shard record" from a view issued after the outcome. A transfer of unknown outcome can still commit behind that read, and the restart's own write settles it: `crates/kestrike/src/failover/restart.rs`, NoEpochReuse, says that "no later read of the shard record licenses proceeding", and `quint/README.md`, the tenure model's run `handoffUnknownUncommittedRestarts`, that "The reply is lost with the transfer undecided; `h1`'s restart bumps first, the transfer fails its condition on `E`". `quint/README.md`, the tenure model's `NoEmissionAfterTransfer`: "No attempt takes a command action under the tenure it transferred". | STORE-CONTRACT; for the restart's recovery, what the column of a crash names. |
