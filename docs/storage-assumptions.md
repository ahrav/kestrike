# Storage assumptions

This record holds each storage assumption that a claim about recovery or about a planned handoff can rest on,
one row a name. After the rows stand the forms of a preempt with the open items on END, the supplies S1 to S4
and the deployment assumption. A row restates what its cited places say and decides nothing: it adds no
promise that the places do not make. The cited places were read at commit
`a73f6c1373601927902bfb386286198f2488ef09`, for the device kind `ebs`. One change adds this record,
`docs/durability-guarantees.md` and the section of decisions that names them, so a citation of one of the three
resolves in the tree that holds the citing text, and every other place resolves at the commit above.
`bash scripts/tool.sh record-places pinned` holds each quotation of this record and of
`docs/durability-guarantees.md` to that rule, and `bash scripts/tool.sh record-places moved` reports each
quotation that stands on no line of its path in the working tree. The guarantees that rest on
these rows stand in `docs/durability-guarantees.md`. The decisions that name both records stand in
`docs/DECISIONS.md` under the heading "Checkpoint and recovery correctness".

Two premises that a guarantee can rest on stand outside the rows. The preservation model's lineage registrant
set is named in the section on END, and a claim cites it by those words. The client's part of the boundary
UNRECORDED-INVALIDATE is stated in `docs/durability-guarantees.md`, and a claim cites it by the boundary's
name. A claim takes each as an `external assumption`. Three more premises have no row of their own and stand
inside the row EXPIRY-CLOCK, in its cell on who establishes it: that the contract's rate-error bound covers the
writing and the recovering hosts, that the declared error and drift hold, and that each suspend lasts longer
than twice the reader's configured suspend-bracket limit. The repository establishes none of the three, and a
claim that rests on EXPIRY-CLOCK rests on them.

## How to read a row

- **Name.** A later claim cites a row by its name. A name is the repository's own word where it has one. Five
  rows take a name in the repository's form, because the repository states the assumption and gives it no
  name: STORE-CONTRACT, SAME-VOLUME, PUBLISH-INTERVAL, STOPPED-ENDS-LANDING and DEPLOYED-COMPOSITION.
- **Stating places.** A place is a path, a named item and a few of its words in quotation marks. A search of
  the path for the quoted words finds the place. A quotation belongs to the path named last before it in its
  section. No quotation follows this record's own path: its own line would hold its words, and the tool
  `record-places` reports one as a fault. A quotation never runs past the end of its source line, so
  two quotations side by side, with only a space between them, are consecutive lines of one passage. Every
  word outside quotation marks is this record's restatement. No row holds a line number. The tool
  `record-places` makes the search for every quotation, where the head of this record says a
  citation resolves; it reads the quoted words alone, so whether a row restates its places rightly stays
  with the reader.
- **Who establishes it.** The party that the cited places name. Where they name none, the cell reads
  "not stated".
- **Class.** The class words are `proven`, `bounded check`, `simulation result` and `external assumption`.
  Every row of this record reads `external assumption` until evidence of another class covers it. Where a
  row's party is the deployment or code of this repository, the word marks that a claim takes the row as
  given until such evidence covers it.
- **Differences.** Where two places state one thing in different words, the row says so.

## The assumptions

| Name | Statement | Stating places | Who establishes it | Class |
| --- | --- | --- | --- | --- |
| DURABLE | A completed write of a payload unit, a checkpoint row or a journal tombstone, and a landed attempt, is on the volume, and host loss reverts none of them. | `quint/README.md`, the preservation model's premises: "DURABLE: a completed payload, row or tombstone write, and a landed attempt," "is on the volume, and host loss reverts none of them"; for "A backend whose completion precedes durability" the premise asks for a flush ("needs a flush before any release and before a Publish is submitted"). `crates/kestrike/src/storage/recovery/mod.rs`, the premise under NO-REISSUE: "a `Written` terminal stands for persistence under the profile's completion-without-volatile-cache assumption". `crates/kestrike/src/storage/device/profile.rs`, the module's documentation ("whether a completion implies backend durability is the backend service" contract's assumption) and `ProfileRefusal::VolatileWriteCache`, which refuses a device that reports a volatile write cache ("The controller reports a volatile write cache, so a completion may precede persistence."). `crates/kestrike/src/storage/device/acceptance.rs`, `Mechanism::CompletionWithoutVolatileCache`: "completion stands for persistence under the backend's service contract". The places differ: the model's index states the premise for a completed write and a landed attempt, with a flush clause; the code states it for a successful write terminal on a device that reports no volatile write cache. | The backend's service contract: `crates/kestrike/src/storage/recovery/mod.rs` says the assumption is one "which the backend service contract carries and Identify evidence alone cannot prove". `crates/kestrike/src/storage/device/profile.rs`, `ProfileKind`, names the party in other words: the claim stays an "assumption until the backend owner accepts it". | `external assumption` |
| END-self | At a restart's preempt of its own key: a successful Preempt-and-Abort of the issuer's own registration ends every attempt of every command that registration submitted before it. | `quint/README.md`, the preservation model's premises: "END-self: a successful Preempt-and-Abort of the issuer's own registration," "followed by a Report showing the issuer as the sole registrant, ends every" attempt of every command that registration submitted before it, "guest-invisible attempts included. The in-tenure barrier uses it." `crates/kestrike/src/failover/restart.rs`, step 7 of the module's sequence ("Preempt-and-Abort naming the own key, which requires Success") and NoPredecessorEffectAfterFB ("the self Preempt-and-Abort aborts what remains under the own registration"). `crates/kestrike/src/storage/device/reservation.rs`, `ReservationCommand::PreemptAndAbort`: "naming the own key as both CRKEY and PRKEY". `crates/kestrike/src/storage/checkpoint.rs`, `QuarantineUntilBarrier`, rests on the premise where the next tenure starts by a self preempt: "Under the preservation model's END premise the next tenure's fence" is the barrier that ends an earlier attempt on a quarantined slot. The places differ: the model asks for a Report that shows the issuer as the sole registrant and uses the premise at an in-tenure barrier, while the restart's Report #2 admits other registrants (`crates/kestrike/src/failover/restart.rs`: "Report #2: the own pair as the one holder, with one own record and every other registrant a recorded pair of" "the volume record or under an ended attach's key") and production runs no barrier inside a tenure (`crates/kestrike/src/storage/checkpoint.rs`: "no in-tenure barrier ends such attempts"). The places differ as well on which earlier commands end: the model's premise ends every attempt, and the restart's place states the abort for what remains under the own registration and allows a late landing (`crates/kestrike/src/failover/restart.rs`, NoPredecessorEffectAfterFB: "A write of an earlier incarnation that lands, before FB or after it as a stale" attempt, carries that incarnation's session). | The device, through its NVMe reservations (supply S3 below). No provider contract is recorded: `quint/README.md` names the decision it hands on, "an EBS provider contract for END-self," "END-foreign and NEW-EXCLUSION or the independent-copy architecture", and says of the premises that "The model states these premises and establishes none of them". | `external assumption` |
| END-foreign | At a preempt of another host's key, by a takeover or by a restart's lineage arm: a successful Preempt-and-Abort that names the registration of another key of the lineage ends every attempt that registration submitted before it. | `quint/README.md`, the preservation model's premises: "END-foreign: a successful Preempt-and-Abort naming the registrations of" "other keys of the lineage, followed by such a Report, ends every attempt" "those registrations submitted before it. The successor's fence uses it." `crates/kestrike/src/failover/takeover.rs`, step 7 of the module's sequence: "Preempt-and-Abort naming the own key as CRKEY and the key of the holder Report #1 showed as PRKEY". `crates/kestrike/src/failover/restart.rs`, step 7, the lineage arm: "issues the Preempt-and-Abort naming the own key as CRKEY and the holder's key as PRKEY". `crates/kestrike/src/storage/device/reservation.rs`, `ReservationCommand::PreemptLineage` ("the fence of that holder's registration") and `LineagePreempt` ("The completion guarantee covers the preempted registration's earlier commands that remain at" the controller). The places differ twice. The model's fence names every registration of the lineage, and the production preempt names one key, the holder's; the section on END below names that difference as the repository records it. The model asks for a Report that shows the issuer as the sole registrant, and the Report #2 that follows the production preempt admits other registrants (`crates/kestrike/src/failover/takeover.rs`, step 8: "own pair as the one holder, with one own record and every other registrant a pair of" `VolumeRecord::admitted`). The places differ a third time, on which earlier commands end: the model's premise ends every attempt that the preempted registrations submitted, and the code states the guarantee for the commands that remain at the controller (`crates/kestrike/src/storage/device/reservation.rs`, `LineagePreempt`: "The completion guarantee covers the preempted registration's earlier commands that remain at" the controller) and leaves the rest to other mechanisms (`crates/kestrike/src/storage/volume/fence.rs`, ADMISSION-CAPABILITY: they "carry the residual of an earlier registration's effect that is already past the controller"). `crates/kestrike/src/storage/checkpoint.rs`, `QuarantineUntilBarrier`, rests on this premise where the next tenure starts by a takeover or by a restart's lineage arm. | The device, through its NVMe reservations, as for END-self; no provider contract is recorded. | `external assumption` |
| NEW-EXCLUSION | For a command issued behind the fence: the reservation admits no new command from a preempted registration. | Four places state it, each in its own words. `quint/README.md`, the preservation model's premises: "NEW-EXCLUSION: after the fence, the reservation type admits no new command" from a preempted registration. `quint/README.md`, the outcome witnesses: "reservation table: a read or write a deposed tenure has not yet executed" "completes with Reservation Conflict, the NEW-EXCLUSION premise for a command" "issued after the preempt". `crates/kestrike/src/oracle/ownership.rs`, the monitor's first rule: the reservation ends each "command a preempted registration issues after the preempt". `crates/kestrike/src/storage/volume/fence.rs`, ADMISSION-CAPABILITY: the reservation "stops the ordinary new writes of a preempted registration". The places differ: after the fence, after the preempt, ordinary new writes, and any read or write not yet executed. | The device, through its NVMe reservations, as for END-self; no provider contract is recorded. In the takeover history tests the harness supplies the premise (`quint/README.md`: "runs under a different premise, NEW-EXCLUSION, which the harness supplies"). | `external assumption` |
| EXPIRY-CLOCK | An expiry excludes an entry at recovery only when the successor's clock bound at recovery reaches every deadline that the predecessor recorded as expired. | `quint/README.md`, the preservation model's premises: "EXPIRY-CLOCK: an expiry excludes an entry at recovery only when the" "successor's clock bound at recovery reaches every deadline the predecessor" recorded as expired. The code states how a deadline reaches the recovering host: `crates/kestrike/src/storage/portable/mod.rs`, EXPIRY-SHORTENS ("the recovery conversion converts back from the recovering host's latest bound through its lower rate bound"), and `crates/kestrike/src/storage/volume/warm.rs`, ONE-CONTRACT ("The shared contract is a deployment precondition the warm path does not check"). The places differ: the model reads one set of expired entries that every tenure shares (`quint/README.md`: "The model reads one `expired` set that every tenure" shares), and the code converts each entry's stored pair under a clock contract. | Each host's clock provider and the deployment. `crates/kestrike/src/storage/portable/mod.rs`: "a present pair comes only from a reading its provider reported trusted within the contract's maximum uncertainty". `crates/kestrike/src/storage/volume/warm.rs`: the pairs convert under the shard's "configured [`ClockContract`], which the writer and the recovering host share". The runbook requires the time source and leap-second policy of each host that writes or can recover the shard to follow the shared contract's scale. It requires evidence that every writing host's time source and policy followed that scale across the retained state's lineage for as long as a carried pair can survive. A trusted reading and equal contracts do not establish that agreement or the bounds: `docs/runbooks/failover/RB-activation.md` names three premises that the repository does not establish, that the rate-error bound covers the writing and the recovering hosts ("agreement, which the repository does not check: that the contract's rate-error bound (`rate_error_ppb`) covers"), that the declared error and drift hold ("bound and the drift rate a host's daemon declares hold that host's realtime error, on each host that wrote the"), and that each suspend lasts longer than twice the reader's configured suspend-bracket limit ("reader detects a suspend only where it lasts longer than twice the suspend-bracket limit the owner passes to"); it says of the first that "process's configured bound, and equal contracts do not show that the bound holds on a host; the converted" deadline is bounded so until the host's first suspend. Equal header generations can bracket a mixed body across a daemon restart. The runbook blocks warm deployment on x86-64 until the record names the commit of a reader that refuses a read spanning a restart of the daemon and each owner executable, including each build its supervisor would start, is built from a revision containing that commit ("This tree holds no such reader"). | `external assumption` |
| RESTORE | A store rollback is detected, no write continues through the old store instance, and the reopen restores a tenure floor at the highest issued tenure, the latest record and complete coverage. | `quint/README.md`, the preservation model's premises: "RESTORE: a store rollback is detected, no write continues through the old" store instance, and the reopen restores a tenure floor at the highest "issued tenure, the latest record and complete coverage". `crates/kestrike/src/storage/store/watermark.rs`, the module's documentation, states the client's part, the detection: "A later result at a lower version, with a lower `(g, E)` or fence, or at an" "equal version with a different one is evidence of a lost, rolled-back or doubly won write or of a stale read;" "[`Regression`] names it, and the client refuses, withdraws and alarms". The detection has limits and premises of its own. It compares a record with its mark, and the watermark holds an entry for a shard record and for a coverage page alone: a volume record, a standby census and a replacement receipt have none, so no mark check covers those three kinds (`crates/kestrike/src/storage/store/watermark.rs`, `Entry`: "The record a watermark entry is for: a shard record or a coverage page."; `Entry::of`: "The entry of `key`, or `None` for a volume record, a standby census or a replacement receipt, which have" "none."). Absence of a marked record raises the value alarm. For a decoded record in the matching namespace that reaches the value check, a lower version, a lower marked value, or a different marked value at the same version raises it (`docs/runbooks/failover/RB-store-degraded.md`, the section on the store restore: "restored shard records name that same namespace, so its `Namespace` check passes. `Regression` withdraws it only" "at a record that reads below a mark it holds, differs from the mark at the mark's version, or is absent under a" mark). On a shard the adopted-checkpoint and last-observed-checkpoint checks run first and can instead raise the checkpoint alarm (`crates/kestrike/src/storage/store/client.rs`, `regress`: "Regression::Value(_) => Alarm::Regression," "Regression::Checkpoint(_) => Alarm::Checkpoint,"). An undecodable or wrongly named item at or below its marked version, or a reported commit at a reused or unexpected version, can also raise the value alarm (`crates/kestrike/src/storage/store/client.rs`, `fetch`: "WATERMARK: a decode failure at or below the held version is a regression."). At the adopted checkpoint's generation the floor rejects an earlier name, the same session and capture with another slot or unit count, or an absent name unless it is a permitted clear (`docs/runbooks/failover/RB-store-degraded.md`, the same section: "The client keeps the adopted checkpoint as its floor, so an older checkpoint, or the adopted one under another slot or unit count, still withdraws it."). The separate last-observed checkpoint and version checks still apply. An open client with a matching namespace can continue issuing requests by table name if it sees no conflicting mark (the same section: "first such record it reads. A process that holds no mark above a regressed record keeps reading and writing it,"). Absence of a read conflict guarantees neither a successful write nor continued admission after a write or log failure. `crates/kestrike/src/storage/store/watermark.rs`: "Host-local durable storage for the watermark. One client process writes a log." and "and the log relies on the device writing a sector atomically". | The restoration of the store. `quint/README.md` gives the restore gate to the store's qualification ("store contract and restore gate, is store-qualification") and says of the runs that roll the store back: "Need the store restoration gate." `docs/runbooks/failover/RB-store-degraded.md`, the row Decision authority, names who decides a restore: "`{oncall}` and `{escalation_store}` for the restore". Who performs the reopen is "not stated": the same runbook says in its section on the store restore that "No code reopens the fleet over a restored store: the reopen claim has" no case behind it, and in its row Outcome: "This runbook has no reopen step." | `external assumption` |
| STORE-CONTRACT | A store class gives linearizable reads and conditional writes on one record, and every commit raises the record's version by one; versions, `(g, E)` and page fences only rise; every write is a create or an exact-version compare-and-swap of a whole value; a write's reply is a commit, a documented refusal that did not commit, or unknown, and the class returns unknown when the write may have committed; a read returns the record's value at one point between the call and its return, absence where the record is absent at that point, or no value where the class returns none; each call, a read or a write, issues at most one request and makes no retry. | `crates/kestrike/src/storage/store/contract.rs`, the module's documentation: "A class gives linearizable reads and conditional writes on one record, every commit raising the record's" "version by one, and one reply per request that is a commit, a documented" refusal or unknown; "Every write is a create or an exact-version compare-and-swap of a whole value, so the client knows the value" each of its commits holds; "UNKNOWN-MAY-COMMIT: The class returns [`Outcome::Unknown`] when the write may have committed."; the type `Outcome`, which gives those three classes to a write: "A store reply to a write."; the trait `Store`: "A store class. Each call issues at most one request and makes no retry, because a retry reports a condition failure" when the first conditional write committed; and its `read`: "A linearizable read: the record's value at one point between the call and its return, reflecting every" "commit acknowledged before the call, or `None` when the record is absent at that point. A write that overlaps" the call may be missing from the result, with the error "[`Unavailable`] when the class returns no value." `crates/kestrike/src/storage/store/watermark.rs`, the module's documentation: "Versions, `(g, E)` and page fences only rise under the store contract". `crates/kestrike/src/storage/checkpoint.rs`, `PossNamedCoversStore`: every own write is an "exact-version compare-and-swap, so no earlier write can commit after that success". The places differ twice. The module's documentation of the contract words the three reply classes for every request, and the types give them to a write alone: a read returns an item, absence or `Unavailable`. And one place names the store contract as the ground on which versions only rise, while the others name the writes, the class's and the client's own exact-version writes. | The store class that a deployment runs. Its qualification is open: the gate `store-qualification` of `verification/readiness/failover.json` reads `lifted` false and lifts when "store-qualification records the ST1 to ST8 store qualification". | `external assumption` |
| SAME-VOLUME | The successor of a takeover or of a planned handoff attaches the volume that its predecessor wrote and loads it warm: the takeover's write and the transfer write keep the shard record's volume. | `docs/runbooks/failover/RB-handoff.md`, the row Outcome: each shard "moved to its recorded standby on the same volume and serves warm there". `crates/kestrike/src/failover/takeover.rs`, the module's documentation: "The same-volume takeover: the one path by which the shard record's standby acquires a new tenure on the retained" active volume. `quint/README.md`, the preservation model's evidence state ("tenure it succeeded, and its takeover CAS keeps the predecessor's volume"), the tenure model's `TransferRetainsVolume` ("No transfer flips the shard or changes its generation or volume") and the outcome witnesses ("the successor attaches the same simulated media warm"). `crates/kestrike-aws/src/ec2/actions.rs`, `VolumeSpec`: the volume is created with "Multi-Attach enabled, so a shard's owner and its standby attach it" together. | The writers of the shard record keep the volume, and the control plane attaches one volume to both hosts. The row's places give the ground for the successor's read of the media: the shard serves warm on the same volume, in the outcome witnesses the successor attaches the same simulated media warm, and the owner and its standby attach one Multi-Attach volume together. A provider contract for one host's reads of the media that another host wrote is "not stated". | `external assumption` |
| GATE-BEFORE-MEDIUM | Before a `Fenced` value exists the volume submits only reservation commands. The gate judges the registrant set that one Report shows. The Register, Acquire and Report gate drains no earlier incarnation's commands. | `crates/kestrike/src/storage/volume/fence.rs`, the module's documentation: "GATE-BEFORE-MEDIUM: before [`Fenced`] exists the volume submits only reservation commands"; ADMISSION-CAPABILITY: "The Report shows the registrant set at one instant and the controller's view of completed commands"; the last paragraph, on the Register, Acquire and Report gate: "It drains no earlier incarnation's commands, and it admits an earlier incarnation registered under the same host ID and key as this attach". | The volume's attach keeps the gate. The gate establishes no drain: the same place says that the recovery order after the boundary, the record checks and the preservation mechanism "carry the residual of an earlier registration's effect that is already past the controller". | `external assumption` |
| ONE-SLOT-COUNT | Every tenure that can write or read a volume's retained history runs one effective pool slot count, and that count is at most the volume layout's entry cap. | `crates/kestrike/src/storage/recovery/suffix.rs`, the module's documentation: "ONE-SLOT-COUNT, the deployment's obligation, on which the bound of an inheriting tenure rests". | The deployment. The same place says: "No code enforces either half". | `external assumption` |
| ONE-UNIT-CAPACITY | Every tenure that can write or read a volume's retained history runs one unit capacity: the payload units of its pool less its reserve. | `crates/kestrike/src/storage/recovery/suffix.rs`, the module's documentation: ONE-UNIT-CAPACITY is the deployment's obligation, on which the unit bound of an inheriting tenure rests. The same place states the unit bound for a recorded fill publication (REFUSE-BEFORE-ACK). When the fill reaches the unit check with the log open and the charge for this tenure's conversion omissions positive, this check refuses the fill if the projected membership unit count (an upper bound for sequences) and the outstanding charge together pass the unit capacity, a pool's payload units less its reserve, or overflow. ONE-UNIT-CAPACITY states what a difference costs: even for a history its writer kept within its own bound, a smaller successor's slot reader can return `Units` if a unit rule decides its verdict on a total above the successor's capacity. `crates/kestrike/src/storage/publication.rs`, the documentation of `FillPublishError::History`, names ONE-UNIT-CAPACITY of `storage::recovery::suffix` where it states the refusal. These code passages came with the unit bound, after the cited commit, so they are named without quotation. On equality at the unit check, `docs/DECISIONS.md` (2026-12-18): "A sum equal to the capacity is admitted, as the slot reader's final rule admits it." | The deployment. The module's documentation of `crates/kestrike/src/storage/recovery/suffix.rs` says of ONE-UNIT-CAPACITY that no code enforces it. | `external assumption` |
| PUBLISH-INTERVAL | The caller of `publish` keeps every attach, restored install and load commit of the storage from running between its read of the capture epoch and the settlement of the Publish's write. A write of unknown outcome stays unsettled past the call's return, so the interval stays open until the acknowledged success of a later own exact-version write of the shard record settles it. | `crates/kestrike/src/storage/checkpoint.rs`, the documentation of `publish`: "The caller keeps every attach, restored install and load commit of that" "storage from running between that read and the settlement of this Publish's write: the store's acknowledged" "outcome for it, or the acknowledged success of a later own exact-version write, after which it cannot commit. A" "write whose outcome is unknown stays unsettled when this call returns"; a replacement inside the interval lets "the write name a cut taken before the replacement, so the checkpoint may omit live members". The module's documentation names the record of those writes: "capture writes, the Publish and Confirm writes on the shard record, and the named-slot reader." | The caller of `publish`. In the owner composition that caller is the capture pass of the duties, which states how it meets the duty (`crates/kestrike/src/host/duties_capture.rs`: no replacement of the "membership runs between that read and the settlement of the Publish's write"). | `external assumption` |
| STOPPED-ENDS-LANDING | A write without an observed completion may still land until the driver's quiesce reports `Stopped`, and that report is taken as the end of the landing window. | `crates/kestrike/src/storage/device/profile.rs`, the landing rule of the module's documentation: such a write may still land "until the driver's quiesce reports `QuiesceStatus::Stopped`, an assumed" "end of the landing window". The driver seam states another thing of `Stopped`, the end of device access to host memory (`crates/kestrike/src/storage/device/disk.rs`, the guarantee I6 of the trait `Disk`: "No command accepted before the call can access memory again or be reported afterwards"). | "not stated": the place calls the end assumed and names no party. | `external assumption` |
| DEPLOYED-COMPOSITION | The deployment assumption: a deployed composition equals the composition its evidence ran. The owner composition is built behind three gates. Test builds open each of them, and a build under the lab cfg opens two; no manifest, Cargo configuration, workflow or unit file sets that cfg. | The section on the deployment assumption below gives the places: HOST-GATE, STANDBY-GATE and the constructors of `HostGate`, `StandbyGate` and `OperatorRelease`. The decision of 2026-12-18 in `docs/DECISIONS.md` on the gates' constructors stands: it narrows the decision of 2026-12-15 on the owner composition and the decision of 2026-12-16 on HOST-GATE. | The deployment. The equality clause rests on a decision and on no line of code; the section below marks it. | `external assumption` |

## END as production reaches it

This record words END-self, END-foreign and NEW-EXCLUSION by the command that production issues. The enum
`ReservationCommand` of `crates/kestrike/src/storage/device/reservation.rs` documents the forms of a preempt,
one variant a form.

- `PreemptAndAbort` is the self preempt, "naming the own key as both CRKEY and PRKEY". The same-host restart
  issues it at step 7 of its sequence. END-self is the premise at this command.
- `PreemptLineage` is the preempt of another host's key, "a takeover's or a lineage" restart's,
  "naming the own key as CRKEY and the key of the" holder that the issuer's own acknowledged shard-record write
  superseded as PRKEY. Two sequences issue it: the takeover at its step 7, and the restart's lineage arm in
  place of the self preempt. `crates/kestrike/src/failover/restart.rs` names the three tenures that take the
  arm: "A handoff target, a successor whose takeover write committed with an unknown reply, and a tenure that"
  "withdrew under another host's recorded holder while the record still names it owner take this arm".
  END-foreign is the premise at this command.
- `PreemptEnded` is the ended-attach preempt, ENDED-PREEMPT: a second form of runtime preempt of another key.
  By issuer it is the third, after the takeover and the restart's lineage arm. The documentation of the enum
  in `crates/kestrike/src/storage/device/reservation.rs` states the form: a Preempt with no
  "abort, from the record-named owner past its fencing boundary, names the key of an ended attach that a Report"
  "shows registered and not holding, resolved by `EndedPreempt::resolve` (ENDED-PREEMPT)". The variant says what
  the command removes and that it aborts nothing: it names as PRKEY an ended attach's key that does not hold,
  "the registrations under that key end and the holder and type stay", and
  "An ended registrant holds no access under Exclusive Access, so the"
  "command aborts nothing. A Report after its completion is the only receipt of its effect."
  The file states three grounds for the form. The first is the device's access rule under Exclusive Access,
  in the words above. The second is the issuer condition, which `EndedPreempt` leaves to its caller:
  "Report; the issuer condition is the caller's precondition, and the constructor reads the Report and the record"
  alone. Of the issuer the constructor checks one thing: it builds the preempt only where the Report
  shows the own pair as the sole holder with one own record (`EndedPreempt::resolve`:
  "The preempt of `ended` by `own` when `report` shows `own` as the sole holder of a type-2 reservation with one"
  "own record, as [`SelfPreempt::from_report`] requires, so no other registrant holds, `ended` is another key,").
  The third is the target test, which refuses a key that a live attach or a later attach can carry:
  "ENDED-PREEMPT's target test, which [`EndedPreempt::resolve`] and `poll::reclaim` share: no registrant of"
  the Report under the key holds. The access rule is the device's to keep, under supply S3; a provider contract
  for it is "not stated".

NEW-EXCLUSION is the premise for a command issued behind the fence.

The repository records four open items on these rows. This record names them and adds no consequence. Of the
three premises, `quint/README.md` says that "The model states these premises and establishes none of them". Of
the tests that witness the model's outcomes it says that no
"test with a takeover preempt establishes or relies on END", and names one exception, the deposed-commands
history, whose script ends the one write its deposed tenure holds
("ends it, which supplies END-foreign there and establishes nothing"). The readiness
gate `end-contract` of `verification/readiness/failover.json` reads `lifted` false; among its conditions, it
lifts when "retention across host loss stops resting on an unverified provider premise".

1. END-self is not established.
2. END-foreign is not established.
3. NEW-EXCLUSION is not established.
4. The production takeover preempts the holder's key alone, while the preservation model's fence ends every
   registration of the lineage. `quint/README.md`, the preservation model's evidence state: the
   "runtime preempt names one key, the holder's, while this preservation model's"
   "fence ends every lineage registration", and "END and that runtime refinement remain open".
   `verification/quint/expected.json` holds nine preservation runs under `blocked`, each with the reason
   "END provider contract and holder-only runtime preemption versus all-registrant model fence".

The model's fence rests on one more premise, which no row of this record holds. `quint/README.md`, the
preservation model's premises: "the fence rests on a durable"
"lineage registrant set, which C reads from tenure arithmetic". Who establishes it is "not stated".

## The supplies

Every volume that one zone's adapter creates is io2 with Multi-Attach enabled
(`crates/kestrike-aws/src/ec2/actions.rs`, `VolumeSpec`: "The shape of every volume one zone's adapter creates: `io2` with"
"Multi-Attach enabled, so a shard's owner and its standby attach it" together), and `ebs` is the kind that an
operator states for an EBS volume (`crates/kestrike/src/bind/kind.rs`, `DeviceKind`:
"What the operator states a device is: an EBS volume, an instance storage" NVMe device or a rotating disk). The
hardware test of a production attach requires such a volume
(`crates/kestrike/src/storage/device/spdk/hardware_tests.rs`,
`a_production_attach_reaches_live_and_serving_on_the_volume`: "The volume must be Multi-Attach io2, which carries NVMe"
reservations and the extended host identifier).

`enum Supply` of `crates/kestrike/src/storage/device/acceptance.rs` names the four supplies that the cache
takes from a device, and `mechanisms` of the same file gives `DeviceKind::Ebs` one mechanism for each. A row
below names the supply in the enum's words, the mechanism, and the assumption the mechanism leans on. Each
supply reads `external assumption`.

| Supply | The enum's words | Mechanism for `DeviceKind::Ebs` | Leans on |
| --- | --- | --- | --- |
| S1 | `crates/kestrike/src/storage/device/acceptance.rs`, `Supply::Durable`: "S1: a completed write is durable." | `Mechanism::CompletionWithoutVolatileCache`: "S1: the controller reports no volatile write cache, so a successful" completion stands for persistence under the backend's service contract. | DURABLE. |
| S2 | `crates/kestrike/src/storage/device/acceptance.rs`, `Supply::Atomic`: "S2: a write of the atomic unit lands whole or not at all." | `Mechanism::IdentifyAtomicUnit`: "S2: the atomic unit the Identify data reports, as the persistence" profile derives it. | No named assumption carries S2, so it stands as an assumption of its own. Its place is the landing rule of `crates/kestrike/src/storage/device/profile.rs`: a write whose range qualifies "leaves all old or all new" "bytes in its range after a crash, a reset or an error status". The device reports its atomic unit in its Identify data, and the profile derives from it which ranges qualify; the same file says that a profile "claims eligibility and geometry only". That the device lands a qualifying write whole or not at all is the assumption, and who establishes it is "not stated". |
| S3 | `crates/kestrike/src/storage/device/acceptance.rs`, `Supply::Ownership`: "S3: the device enforces exclusive ownership." | `Mechanism::NvmeReservations`: "S3: NVMe reservations under extended host identifiers." | END-self, END-foreign and NEW-EXCLUSION. |
| S4 | `crates/kestrike/src/storage/device/acceptance.rs`, `Supply::Loss`: "S4: loss is reported." | `Mechanism::ControlPlaneListing`: "S4: the control plane's listing of the volume." | No named assumption carries S4, so it stands as an assumption of its own. Its place is LOSS-NEEDS-EVIDENCE of `crates/kestrike/src/failover/loss.rs`: "LOSS-NEEDS-EVIDENCE: [`decide`] returns [`Decision::Provision`] only for [`Health::Lost`] of the shard" record's active volume. Who establishes it: the control plane, whose listings the zone loop reads; the loss decision takes the volume ID and health that its caller hands it. The list below the table gives what the repository states of those listings, and the paragraph behind the list what the decision takes. |

What the repository states of a control-plane listing, by place. This record claims no complete list of places.

- `crates/kestrike/src/failover/attachments.rs`, the module's documentation:
  "`DescribeVolumes` is eventually consistent. A check that relies on a clean listing rests on the attachments that"
  could have written the volume being visible to that read.
- `crates/kestrike/src/failover/loss.rs`, SETTLE-AFTER-REFUSAL, on the settling read of a create:
  "Two empty listings bound the delay of a listing".
- `crates/kestrike/src/failover/reconcile.rs`, `Settle::settle`: the settle time is above zero, and
  "It covers one listing call's duration, the control plane's consistency lag, the" landing delay of an earlier
  request and the span an owner's poll holds a listing.
- `crates/kestrike/src/failover/zone_loop/config.rs`, `DETACH_SETTLE_US`:
  "so it covers a listing call's duration, the control plane's consistency lag, the" landing delay of an earlier
  request and the time an owner's poll holds a listing; and `LOSS_TICKS`:
  "the consecutive complete observations of state `error` that make a volume lost, 2".
- `crates/kestrike/src/failover/zone_loop/evidence.rs`, LOSS-NEEDS-EVIDENCE:
  "[`volume_health`] returns [`Health::Lost`] only after the volume shows `error` for at" least the configured run
  of consecutive complete observations. The constant `LISTING_GAP_TICKS` of the same file bounds the spacing of
  the run's listings on the loop's clock:
  "Dwells and error runs continue across complete listings at most `LISTING_GAP_TICKS` numbered ticks and at most"
  that many tick periods of loop time apart.
- `crates/kestrike/src/failover/poll.rs`, the module's documentation, states the premise of a listing as well: a
  listing holds the records the
  "control plane returns at one read and `DescribeVolumes` is eventually consistent".

No cited place states the lag or the truth of the control plane's answer behind the loss decision. The run of
complete `error` observations is a least count of consecutive complete observations, and `LISTING_GAP_TICKS`
caps the spacing of the listings inside that run on the loop's clock. Neither bounds the lag or the truth of
the answer. On the zone loop's route a loss decision follows at least the run's least count of complete
listings, since the loop names a volume lost only behind that run; the decision itself counts no listing: it
takes the volume ID and health that its caller hands it as its evidence of loss, beside the shard record and
its caller's count of other impaired or lost volumes. The zone loop counts the judged cache volumes with that
health and records short of retired, excluding the shard's active volume and, on `Reach::Shared`, any created
replacement in its later-generation receipt (`crates/kestrike/src/failover/zone_loop/observe.rs`, `judge` and
`look_up`; `crates/kestrike/src/failover/zone_loop/evidence.rs`, `judge_each`:
"others: impaired_total - own_impaired,"; for the decision, `crates/kestrike/src/failover/loss.rs`, the
module's documentation:
"inputs of the takeover and restart paths, and this decision reads only volume health."; `decide`:
"The decision for `record`'s active volume given `evidence`, the health the control plane reports for one volume,"
"while `others` other volumes of the AZ are impaired or lost. A replacement names a generation of at most").
Neither the run nor the constant caps the number of listings, and neither bounds how much time a loss
decision takes.

## The deployment assumption

The stating places of DEPLOYED-COMPOSITION are HOST-GATE, STANDBY-GATE and the constructors of
`HostGate`, `StandbyGate` and `OperatorRelease`.

- HOST-GATE. `crates/kestrike/src/host/mod.rs`, the module's invariants:
  "HOST-GATE: every entry point that drives a device or a store write for an owner process takes a [`HostGate`]."
  "Test builds construct one, and so does a build under the lab cfg from a qualification, which names the"
  instance and the volume of an assignment that verified under the key its caller passed, and
  "No manifest, Cargo configuration, workflow or unit file sets that cfg, so no"
  "production path reaches the composition."
  `crates/kestrike/src/host/gate.rs`, the module's documentation: "Crate tests can call `HostGate::qualified`"
  and "A build under the lab cfg can call `HostGate::lab`".
- STANDBY-GATE. `crates/kestrike/src/failover/reconcile.rs`, the documentation of `StandbyGate`:
  "STANDBY-GATE: a `StandbyGate` authorizes the automated writes" of the reconciler and the owner's planned
  transfer, and "Only crate tests and a build under"
  "the lab cfg can authorize a `Reconciler` flip: `StandbyGate` has a test-only constructor and a lab-only one,"
  "and `OperatorRelease` a test-only constructor alone." The documentation
  of `OperatorRelease` says that its constructor is "restricted to test builds".
- The constructors. `HostGate::qualified` (`crates/kestrike/src/host/gate.rs`), `StandbyGate::qualified` and
  `OperatorRelease::diagnosed` (`crates/kestrike/src/failover/reconcile.rs`) each stand under `#[cfg(test)]`,
  with the sentence
  "Public visibility makes `#[cfg(test)]` the access boundary for the external `compile_fail` doctest on"
  the gate's type. `HostGate::serving` stands under `#[cfg(test)]` beside `HostGate::qualified`.
  `HostGate::lab` (`crates/kestrike/src/host/gate.rs`) and `StandbyGate::lab`
  (`crates/kestrike/src/failover/reconcile.rs`) each stand under `#[cfg(kestrike_lab)]`, with the sentence
  "Public visibility makes `#[cfg(kestrike_lab)]` the access boundary:".

The places differ: `crates/kestrike/src/host/mod.rs` says that
"Test builds construct one, and so does a build under the lab cfg",
`crates/kestrike/src/host/gate.rs` says "Crate tests can call `HostGate::qualified`",
the decision of 2026-12-15 in `docs/DECISIONS.md` that the last paragraph of this section cites says that the
composition "is built by test builds alone", and the decision of 2026-12-16 there on HOST-GATE says
"No build outside the crate's tests constructs a gate". The decision of 2026-12-18 in `docs/DECISIONS.md`
narrows those two and stands. It opens
"No shipped build constructs a gate: the gates are constructed in the crate's test build and in a lab build under `kestrike_lab`",
and it names the one place that sets the cfg: "the lab step of the `workspace` lane in `scripts/rust-lane.sh`".

Scope: the composition of the duties, the store lane and the planned exit. `quint/README.md` states the scope
for the planned handoff ("`Duties::new` and `Client::transfer` take a"
"`StandbyGate`, which only test builds and a lab build under the lab cfg"
"construct, so on this tree the planned handoff runs" in the crate's tests),
`docs/runbooks/failover/RB-unknown-write.md` for the owner process ("On this tree only tests call the two, and no"
production binary runs an owner process), and `docs/DECISIONS.md` for the cold fallback
("The production gates stay closed: every caller of `fall_back` is a case of the crate's test build.").

The clause that a deployed composition equals the composition its evidence ran rests on a decision and on no
line of code: the decision of 2026-12-15 in `docs/DECISIONS.md` that opens
"The owner composition (the capture pass of the duties,". No other cited place states the clause. A claim about
the behavior of capture, publication, recovery or handoff is a claim about the production source as test
builds compose it, and it names DEPLOYED-COMPOSITION.
