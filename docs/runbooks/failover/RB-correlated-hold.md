# RB-correlated-hold: release of a correlated-impairment hold

| Row | Content |
| --- | --- |
| Owner | `{runbook_owner}` |
| Revision | 80 |
| Status | DRAFT |
| Outcome | After diagnosis of the zone, either the held replacement is released once and goes on to start the shard cold on a new volume, or the hold stays and no later create, spare naming or flip advances it. Behind a shard row that reads `RetirementRequested` a release ends otherwise: the row stays as it reads and the release shows in the receipt alone, no replacement advances while the request stands (`assess` and `replacements` in `failover/zone_loop/plan.rs`), and step 3 of [RB-retirement](RB-retirement.md) decides by the receipt's phase, so that behind its exit B the flip raises the shard record to the receipt's generation, the released replacement creates no volume and the shard goes on with the spare as its active volume, and behind neither exit the receipt stays released, counts as one of the zone's `replacements_inflight_max` replacements in flight while the request stands, so that another shard's released replacement at `Open` waits behind it, and goes on only once the request ends. A receipt held at `Created` records its volume, which is no orphan. A receipt held at `Issued` records the attempt's token and no volume: a volume its create made carries that token in the tag `kestrike:create-token`, and a repeat under the token returns that volume while EC2 retains the token, for a time EC2 does not state; once EC2 drops the token a repeat makes another volume under it, and once the receipt records one of the token's volumes, each other volume under the token is a candidate of the orphan cleanup ([RB-orphan-cleanup](RB-orphan-cleanup.md)). For a volume lost alone, the operator watches the replacement the loop provisions and acts on nothing; a replacement that has not completed within `{replacement_wait}` is escalated. For a shard of single reach a volume in state `error` by itself is no loss: the shard keeps it, its row reads `Protected`, or `Initial` at `E = 0`, while its owner's host answers, and `LossUnconfirmed` while it does not, the escalation is recorded, and the page stays with the table of the device guide's step G1. With the evidence of a lost tenure, step L1 watches the replacement on a listed disk, and step L2 lists a disk where none fits. For an exhausted generation, the operator confirms the record's generation and escalates; nothing is provisioned. For a count of created receipts that the zone's statuses carry past the window of `replacement-created-past-window`, the operator names each receipt that can stand in the count with its shard, on the first document and on the later one, and escalates one that stands through the row's window, hands a held one to step 1, reads the volume's record of one that another volume or a later generation superseded and escalates it, escalates every pair of reads that the step does not name, with a read that failed reported as unread and the attempt's outcome as unknown, or records that the count ended or that a named attempt ended or completed on its own volume, or records the count as unread and escalates; a count that stands past the step's last pass is escalated with every read; nothing is written. |
| Applies to / excludes | A replacement receipt held by CORRELATED-HOLD: a volume lost beside another impaired or lost volume of the zone. Its last four sections cover a loss observed alone, which provisions without an operator, a lost disk that one host reaches, an exhausted generation, and a created receipt that the zone's statuses count past its row's window. |
| Entry conditions | One of the entry points below. |
| Global abort | At step 4 and at every retry of it: the zone diagnosis is incomplete, the requester is the approver, or the receipt names another replacement than the one diagnosed. The release checks the last of the three only against the request it is given: `Reconciler::release_hold` (`failover/reconcile.rs`) reads the receipt alone, refuses `ReconcileError::Stale` for a request, a cause or an attempt that differs from the receipt's, and reads no diagnosis and no person. So step 4's Precondition and Target proof hold the three before each attempt. At any step: the volume's contents matter to a rehearsal. Steps 1 to 3 run before the diagnosis is complete, since they produce it: they write nothing, and a held receipt stays held under any later decision for its replacement until `release_hold` (`Reconciler::replacement`, same file). The read-only steps of a volume lost alone (step A1), of an exhausted generation (step X1) and of a created receipt past its window (step W1) run with the zone diagnosis incomplete. |
| Required access | `{state_dir}`; `{store_read_role}`; `{ec2_read_role}`; for steps L1 and L2, `{report_viewer}`, `{directory_file}`, with the sudo right to read it as `{reconciler_user}`, and the zone's directory lock `{directory_lock}` on `{reconciler_host}`. The release command's access, and the access of step L2's bind on the disk's host: `TBD - BLOCKS EXECUTION`. The decoder `kestrike-record`, for each store record that this runbook decodes: built from `main`'s head and put on `PATH` as [reading a store record](README.md#reading-a-store-record) states, on a host that holds the native SPDK install the crate links. A host with no such install runs a copy of that build where it holds the shared libraries that section names; on a host that lacks one the read stops, as that section states. |
| Decision authority | `{oncall}` for the read-only steps of a volume lost alone, a lost disk that one host reaches and an exhausted generation, steps A1, L1 and X1, and of a created receipt past its window, step W1. For step L2, `{oncall}` requests and `{approver}`, a different person, approves. The decision of step X2 reads `TBD - BLOCKS EXECUTION`, as its effect does: no code or owner ruling names an exit for a shard at its last generation or who decides it, and `{oncall}` escalates to `{escalation_owner}`. For the release, `{oncall}` requests and `{approver}`, a different person, approves. |
| Highest effect and overlays | IRREVERSIBLE, TWO-PERSON-REQUIRED; the effect of step X2 reads `TBD - BLOCKS EXECUTION` |
| Execution ownership | `{oncall}` executes; `{approver}` observes the release step and step L2. |
| Verification | A release: the receipt reads `held: false, released: true`, and the shard row moves from `ReplacementHeld` to `Replacing`, or, where the active volume reads available and the shard record names no spare of the receipt, to the state that the shard's own records give it (step 5's deviation): the release committed there as well. A release whose replacement stays at `Open`, `Issued` or `Created` past `{replacement_wait}` (step 5's deviation): the receipt reads `released: true`, the row reads `Replacing`, and the escalation is acknowledged. A hold that stays, by the diagnosis, at an act marked `TBD - BLOCKS EXECUTION` or at an escalation, with no release write issued: the receipt reads as before, `held: true`, the shard row still reads `ReplacementHeld`, and the diagnosis and the escalation are recorded. Behind a shard row that reads `RetirementRequested` the row shows neither a release nor a hold that stays: `assess` in `failover/zone_loop/plan.rs` returns the request ahead of the receipt, so the row keeps `RetirementRequested` under both. There the release shows in the receipt alone, `held: false, released: true`, and where step 3 of [RB-retirement](RB-retirement.md) takes exit B behind the release, by the receipt's phase, that exit carries the verification; a hold that stays shows in the receipt as before, `held: true`, with the diagnosis and the escalation recorded. A held row with a volume of step 1's set that still reads no value after that step's further reads (step 1's Deviation), with no release write issued: the shard row still reads `ReplacementHeld`, the receipt as step 2 reads it is recorded, and both escalations are acknowledged. A release write whose outcome stays unknown (step 4's deviation) verifies as neither: the escalation is acknowledged with the receipt versions read. A stop with no receipt (step 2's deviation): the read that shows it, the shard row as the stop recorded it, the case opened with `{escalation_provider}` where step 1's list holds an impaired or lost volume, and the escalation to `{escalation_owner}` acknowledged. A stop with a receipt or a shard record that the read leaves unread (step 2's deviation): the read's output, the shard row as the stop recorded it, no release write issued, the case opened with `{escalation_provider}` where step 1's list holds an impaired or lost volume, and the escalation to `{escalation_owner}` acknowledged. A stop with an unheld receipt whose request's generation is one above the shard record's (step 2's deviation): the read that shows it, the shard row as the stop recorded it, and the recorded stop. A receipt at or below the shard record's generation, or more than one above it (step 2's deviation): the receipt and the record as read, no release write issued, and the escalation acknowledged. A volume lost alone: the shard record names another active volume at a higher generation than step A1's opening reading, and the shard row of the second new document behind that record's read reads `Initial`, the temporary state of a record at `E = 0` on the new volume, or, once the new owner's bump raised `E` to 1 (`Fresh::run` in `failover/fresh.rs`), which the record's `attempts:` line shows at 1 or above, a state the plan reaches past its `E = 0` test: `Protected`, `StandbySilent`, `StandbyUnknown`, `OwnerUnknown`, `Enrolling`, `NoCandidate` or `Closed` (`assess` in `failover/zone_loop/plan.rs`); or step A1 ended its watch with no replacement recorded, which verifies by the row as that step read it, the output of each record read and the two routes the step took, the row's by its blocker and the volume's by the device guide's table, and which shows neither a replacement nor that none took place; or the row reads `ReplacementHeld`, which opens step 1; or the row reads `ReplacementExhausted`, which opens step X1; or the row reads `VolumeImpaired`, which `assess` returns ahead of its `E = 0` test where the recorded active volume reads impaired and which opens [an impaired volume](RB-hold-device.md#an-impaired-volume); or the row reads `RetirementRequested`, which `assess` returns ahead of the receipt and of the volume's health and which opens [RB-retirement](RB-retirement.md); or, past `{replacement_wait}`, the row reads `Replacing` at `Open` or `Issued`, a confirmed loss whose replacement has not completed, `Replacing` at `Created`, a created volume whose attach, naming as the spare or flip has not completed or whose record reads retired under the receipt, or `LossUnconfirmed`, unresolved evidence, and step A1's escalation is acknowledged with which of the three it read. For a row at `Open` or `Issued` that step A1 read under a hold, the escalation also names the hold, and the record states the stall as hold-driven beside the confirmed loss. At `Issued` the receipt records no outcome of its create, so a volume can stand under the attempt's token: the escalation carries the zone's listing of the volumes under that token, as step 5's Deviation reads it, and the record states the create's outcome as unknown. For `Created` the escalation goes to `{escalation_owner}` with the row and the `describe-volumes` reply. The one state left, `Unobserved`, is a tick that did not read the shard: read the next status, and the row's `source` as the `shard-silent` row of the telemetry guide does. A shard of single reach that keeps a volume in state `error`: the row reads `Protected`, or `Initial` at `E = 0`, with no replacement state behind `LossUnconfirmed`, or stays at `LossUnconfirmed` while its owner's host does not answer, the escalation to `{escalation_owner}` is acknowledged with the row and the volume, and the `volume-lost` page is left to the table of the device guide's step G1. A replacement on a listed disk (step L1): the shard record names another active volume at the receipt's generation, and the owner that it names reads `serving` on a later report; or the escalation is acknowledged with the row, the shard record and the receipt. A listed disk (step L2): the document reads the raised `directory_version`, and the shard's row no longer reads the blocker `NoEligibleHost`; or the step ended at its act marked `TBD - BLOCKS EXECUTION`, the directory file is as it was, and the escalation is acknowledged with the size and the hosts. An exhausted generation: the shard row reads `ReplacementExhausted`, nothing is provisioned and the escalation is recorded, with the generation confirmed or marked not confirmed. A created receipt past its window: no write was issued, and one of three holds. Each receipt that the reads leave as a candidate for a document's count under `part.receipts.created` is named with its shard and read twice, the row's window of ticks apart, a receipt that only the later document counts across a window of its own and that once; each named receipt has one end, and the last document read counts none or has each of its candidates named beside the step or the escalation that takes it. The ends are the entries of step W1's dispatch, each behind its one validation of the place, the namespace, the version, the generation and what a receipt keeps, and neither a higher attempt nor a matching `active:` line alone is one: a replacement that completed or an attempt that ended, as that dispatch holds each to the write it mirrors, is recorded as the observation; a shard record at that generation with another active volume, or at a later one, is recorded as what both reads prove and no completed replacement, with the shard record's `spare:` line and the created volume's own record read and the escalation acknowledged with those reads; a receipt that stands goes the one way that the dispatch gives it, held by step 1, behind `RetirementRequested` by [RB-retirement](RB-retirement.md)'s escalation, beside a shard record of single reach at `Replacing` by step L1, at `ReplacementHeld` by step 1 and at `ReplacementExhausted` by step X1, and otherwise by the escalation to `{escalation_owner}`, acknowledged, by its `cause:` line at shared reach; and every pair of reads that the dispatch does not name is escalated with both replies, and the step does not close on it. Or a first document whose publication is proved behind the firing, one that differs from the file at the step's entry and comes from a run of the ticket's writer and zone, counts none beside `part.flags.store` true and is recorded as the observation of its tick, which shows no status that the monitor accepted and, under a hold flag that reads true, no end of the row's run; a later document that counts none is recorded the same way, names no new receipt, and ends no second read that is due and no end of a named receipt. Or the count stays unread, no new document comes inside a wait's bound, a row at `Created` names a receipt that the store lacks, the count differs from the receipts named on two documents, or the third document still counts one or more, and the escalation is acknowledged with the documents and every receipt read. |
| Escalation | `{escalation_provider}` for the zone's volumes, and for the case step 2 opens for a held row with no receipt, or with a receipt or a shard record that the read leaves unread, where step 1's list holds an impaired or lost volume; `{escalation_owner}` for the release, for an exhausted generation, for a held row with a volume of step 1's set that still reads no value (step 1's Deviation), for a held row with no receipt, or with a receipt or a shard record that the read leaves unread (step 2's Deviation), for a lone loss whose replacement does not complete, and for a created receipt that step W1 names, a count that it leaves unread or one that stands past its last pass. |
| Entry points | `replacement-held` (page); `replacement-created-past-window` (ticket), which opens [step W1](#step-w1-name-the-receipts-the-count-holds); blocker `CorrelatedHold`; `replacement-exhausted` and `volume-lost` (page, through the recovery and device guides); a row that reads `Replacing` beside a shard record of single reach, from step 1 of [RB-blocker](RB-blocker.md#step-1-find-the-blocked-shard) or step 2 of [RB-shard-unserved](RB-shard-unserved.md#step-2-open-the-runbook-of-the-cause), which opens step L1. |
| Evidence | Each volume's EC2 status, the receipt before and after, both persons' names, in `{evidence_store}`; for a volume lost alone and an exhausted generation, the shard rows, the record read and the escalation record, and for step X1 the lines the read printed where the record was not read or decoded and the gauge with its tick where it refuted the row; for a created receipt past its window, what the ticket carries of the firing, kept apart from the local documents; each document's `format`, `status_schema`, `run.invocation`, `zone`, `tick`, `observed_at_us`, `complete.store`, `holds`, `part.flags` and `part.receipts`, as the host's latest local diagnostic of its tick; where the sealed status of the firing was not read, that it was not; each receipt and shard record read; and the escalation record or the recorded observation. |

Why the release is IRREVERSIBLE: a released receipt stays unheld for every later attempt of its replacement
under the cause it was released for (`failover/loss.rs`, CORRELATED-HOLD), and the replacement's owner activates
by the fresh path at `E = 0`, a cold start on a new volume. Nothing returns the shard to its retained volume after
that. One write ends a release: a receipt whose `cause:` reads `owner-lost-unfenced` and that ends, since the
record's owner fenced page 0, the record names another owner or a standby over an unfenced page 0, or the active volume is lost while the loop holds
no release for that cause, is written again with `cause: loss` and `released: false`, and with `held: true` where a release stood on it and the loop reads the active volume lost: a release of an exit never serves the loss behind it
(`Reconciler::end_exit` and `Reconciler::abandon` in `failover/reconcile.rs`). A volume loss behind it is held on
its own evidence, and that hold takes a diagnosis and a release of its own: the release of the ended receipt,
sent again, is refused `Stale`.

## What the code does

`loss::decide` provisions only for an active volume EC2 reports lost while no other volume of the zone is impaired
or lost (LOSS-NEEDS-EVIDENCE). A loss beside another impaired or lost volume returns `Decision::Hold`;
`Reconciler::replacement` latches the receipt held, and every create step that reads a held receipt refuses
before its provider call until `Reconciler::release_hold`, the operator's write after diagnosis
(`failover/loss.rs`, `failover/reconcile.rs`). `add_spare` and `flip` refuse while the receipt holds the volume.

A hold of a receipt at `Created` counts from a second write. Behind the receipt's hold the step writes the shard
record back unchanged (HOLD-BARRIER, `Reconciler::latch`), and a flip that read the receipt ahead of the hold can
commit until that write commits. The loop repeats the write on later ticks while it has not committed. Where the flip
commits first the hold is lost: the shard record stands at the receipt's generation with the replacement active, the
receipt still reads `held: true`, the step ends in `Step(HoldLost)`, and `zones.events.errors.held` of `status.json`
counts it once. A loop that stops between the hold's two writes leaves that count as it stood: a later loop reads the
receipt as an earlier replacement's. No row fires on that count. Step 2 reads such a receipt as an earlier replacement's and releases
nothing.

While a held receipt at `Created` records the volume that the shard record names its spare, and the active volume's
record holds no standing mark of the owner, the fence of a takeover stands down for every displaced host of that
record (`flip_awaits` in `failover/zone_loop/plan.rs`): a standby that nominates a takeover waits. The release
ends that wait by one of the attempt's three ends behind it: the flip, the abandon of the attempt, or the rejection of
the replacement (`ZoneLoop::reject` in `failover/zone_loop/replace.rs`), which takes the spare out of the shard record
and leaves the receipt at `Created`. Behind an abandon or a rejection, each host but the owner that the attempt
detached holds an ended entry in the volume's record, which every takeover refuses, so a host with a later attach entry
takes the shard over.
The loss fence's own bound ends that wait too, where the
running loop holds a fence of that attempt that sent no detach and the receipt holds no fence mark
(`ZoneLoop::lapse`). A build that writes no fence mark has no lapse, and no build outside the tests writes one: there
the release alone ends the wait. Until then `replacement-held` stands, and `fence-overdue` pages for each displaced
host: for a held end from three settle times behind the first survey that held the nomination, and for a held mark
from three settle times behind the first detach request of the ended entry, or behind the first survey that showed
that entry where no request was sent
([RB-retirement step F1](RB-retirement.md#step-f1-find-what-stops-the-fence)). A standing mark of the owner closes the
loss path until the takeover commits: the fence then ends and marks every other displaced host under the hold as well,
and the takeover waits for no release.

A shard whose record states single reach (`Reach::Instance` or `Reach::Attached`) is given no standby need and is
refused by the flip and by `Reconciler::replacement` with `SingleReach`. Its receipt is opened by
`Reconciler::claim`, on the evidence that
[RB-retirement](RB-retirement.md#a-single-reach-shard) names, and holds the judged tenure as its mark. The hold is
the same: where that evidence rests on an `Attached` volume in state `error` beside another impaired or lost volume,
the claim opens the receipt held or latches it, and the release of step 4 lets it go on. Every other form of that
evidence speaks of one disk alone and takes no hold. A hold that the claim latches on a receipt at `Created`
counts from the same second write as above: the claim writes the shard record back unchanged behind the receipt's
hold (HOLD-BARRIER), and the shard write of `Reconciler::supersede` that read the shard record ahead of that
write-back can commit until it commits. The loop repeats the write-back through `Reconciler::latch` on later ticks
until it has seen it commit. Where the shard write commits first, the step ends in `Step(HoldLost)` and
`zones.events.errors.held` counts it once, as for a flip. The write-back ends a start of the shard's owner whose
bump or label write read the shard record ahead of it, and that owner's next start serves at the same generation.
A created receipt of a later generation names its
volume here as beside a record of shared reach. The loop leaves the active
device of a `Reach::Instance` shard out of the zone's evidence while the provider's volume listing holds no row
for it, so that absence leaves every other shard's judgement complete; a listed row under its name counts like
any other volume of the zone. The active volume of a `Reach::Attached` shard counts like any other volume of the zone: while
it lists impaired or lost, a loss beside it holds, and while the listing omits it, no other shard's loss confirms. A retained single-reach loss keeps its volume listed in `error` for as long as its record stands, so a hold that the receipt of a later loss beside it latched has no end by itself: step 4's release ends it. A `ReplacementHeld` row with no held receipt has nothing to release and follows each tick's listing (step 2's Deviation).

A displaced volume that a crash left recorded active and named by no shard counts beside every later loss of the
zone while it lists impaired or lost: clear it first with [RB-volume-unnamed](RB-volume-unnamed.md). A volume
that a create left `Provisioning` with no receipt to record it counts the same way, also beside the loss of its
own shard, whose pending receipt it can latch: that runbook retires it first and then comes here for the release.
A volume whose own shard's receipt reads `Open` or `Issued` at the volume's token is no such volume. It is that
receipt's create in flight, RB-volume-unnamed stops for it, and the release of that receipt, where it is the
pending receipt step 2 admits, does not wait for it.

### Step 1: List the zone's impaired and lost volumes

- **Effect:** READ-ONLY
- **Precondition:** an entry point fired.
- **Target proof:** the zone of the alarm's status part, `{zone_name}`.
- **Action:** read `status.json` ([reading the reconciler status](README.md#reading-the-reconciler-status)):
  each shard row whose state is `VolumeImpaired`, `LossUnconfirmed`, `Replacing`, `ReplacementHeld`,
  `ReplacementExhausted` or `RetirementRequested`, and `unnamed_volumes`. A retirement request reads ahead of the
  receipt and of the volume's health (`assess` in `failover/zone_loop/plan.rs`), so the active volume of a
  `RetirementRequested` row can read impaired or lost. List the zone's volumes with their state and their status
  checks:
  `aws ec2 describe-volumes --profile {ec2_read_profile} --region {region} --filters Name=availability-zone,Values={zone_name}`
  and
  `aws ec2 describe-volume-status --profile {ec2_read_profile} --region {region} --filters Name=availability-zone,Values={zone_name}`.
  Join them by volume id with the form of
  [joining the zone's two volume listings](README.md#joining-the-zones-two-volume-listings) and classify each volume as `volume_health` does
  (`failover/zone_loop/evidence.rs`). A volume in state `error` reads by its state, whatever its status checks
  read: impaired, and lost on `loss_ticks` complete observations in a row. In every other state, status checks
  `insufficient-data`, or a volume the status listing leaves out, read no value. A volume of the first two groups below
  that neither listing shows prints no line in the join and reads no value as well: the loop counts it under
  `part.volumes.unknown`. Row 8 of the table in [the device guide](RB-route-device.md) takes it where a shard
  record names it active, and this step's Deviation takes a spare and a receipt's created volume. Among the
  volumes with a value, state `creating`, `deleting` or `deleted`, or status checks `warning` or `impaired`, read
  impaired. Keep three groups, each of which the
  loop counts beside a loss: the volumes the shard records name active or spare; the volume that a receipt of a
  later generation than its shard record records as created, which no shard record names yet; and the stranded
  candidates `unnamed_volumes` counts ([RB-volume-unnamed](RB-volume-unnamed.md)). A `Replacing` row at `Created`
  names the created volume in `volume`. A `ReplacementHeld` row prints none: take it from the `phase` of
  `replacement#<shard>`, the read of step 2. A `RetirementRequested` row prints none either: `assess` returns
  that state before it reads the shard's receipt, so a receipt at `Created` stands behind the row unseen. So does
  an unheld one behind each other state of a shard of shared reach whose active volume reads available while its record names no
  spare of the receipt (`resumes` in `failover/zone_loop/plan.rs`): the row reads what the shard's own records give
  it, as `Protected`, `Enrolling` or `NoCandidate`. Read
  `replacement#<shard>` and `shard#<shard>` of each shard whose row reads neither `Replacing` nor
  `ReplacementHeld`, as step 2 reads a receipt, and
  where its request's generation is above the shard record's and its `phase`
  records a created volume, take that volume into the second group, beside a shard record of single reach
  (`Reach::Instance` or `Reach::Attached`) as beside one of shared reach. A volume of an `Attached` shard counts for
  every other shard of the zone and never for its own. Step 3 takes this joined set as its target proof.
- **Expected invariant:** at least two volumes read impaired or lost, or, behind a row that reads
  `LossUnconfirmed`, one reads lost and a volume of the set reads no value (the Deviation).
- **Timeout:** none.
- **Deviation:** a volume of the set reads no value: its health is unknown. The loop counts it neither impaired nor
  lost, and reads the loss judgements of the tick's other shards incomplete; do not count it, and read a later tick
  before any further step. Where `loss_ticks` (2) further reads in a row still show the volume with no value,
  take it to [a volume lost alone](#a-volume-lost-alone), whose escalation applies. Where that section's step A1
  does not admit the row and its escalation does not cover the case, as for a record of `Shared` reach whose row
  reads no loss state, escalate to `{escalation_owner}` with the row, the record and the listing.
  Step A1 sends a row that reads `ReplacementHeld` back to this step, so for such a row that route ends here in
  place of that section: where the row that led here reads `ReplacementHeld` and a volume of its set still reads
  no value after those reads, the row stays in this runbook and nothing is released: escalate to
  `{escalation_owner}` with the row, the receipt as step 2 reads it and the listing, and to `{escalation_provider}`
  with the listing. Both escalations go out whether step 2's read finds the receipt, finds no item or cannot
  decode it, and the evidence records which of the three it found.
  `unnamed_volumes` reads null: the tick's count is incomplete; read a later tick before
  any further step, and where `loss_ticks` (2) further reads in a row still read null, escalate to
  `{escalation_owner}` with `complete` as each read showed it. Only the held volume reads impaired or lost, or no volume of the set does, and
  `unnamed_volumes` reads 0: a latched hold stays after its volumes recover, so go on to the receipt (step 2) and
  the diagnosis (step 3) before any further step; a hold with one loss or none comes from an earlier tick's count,
  or from the end of a released receipt of `cause: owner-lost-unfenced`, whose write stores the loss's hold
  whatever the other volumes read (step 4's Target proof).
- **Retry or reconcile:** read again on later ticks.
- **Rollback or roll-forward:** none.
- **Evidence:** the list.

### Step 2: Read the held receipt

- **Effect:** READ-ONLY
- **Precondition:** step 1.
- **Target proof:** the item `replacement#<shard>` of the held shard.
- **Action:** read and decode the receipt ([reading a store record](README.md#reading-a-store-record)): its
  `request` (namespace, shard, generation), `attempt`, `phase`, `held`, `released` and `cause`. Read the shard record
  `shard#<shard>` beside it, for its generation and its reach. Beside a record whose `reach:` line reads `attached` or
  `instance`, hold the receipt's `judged:` line to the record's `owner:`, `attempts:` and `label:` lines: the owner and
  the attempt are equal, and the label's word is `committed` where the record's label reads committed and
  `uncommitted` where it reads pending or `none`, as in `judged: owner 11 attempts 3 label committed` beside
  `owner: 11`, `attempts: 3` and a `label:` line that opens with `committed`.
  The release of step 4 names the request and the cause read here. A receipt whose `cause:` reads
  `owner-lost-unfenced` was held in one of two states, which the `cause:` line alone does not tell apart: by
  [RB-route-ownership step U3](RB-route-ownership.md#step-u3-read-the-cause-of-a-candidates-receipts), over an
  active volume that can read available, where step 4 takes that step's diagnosis in place of step 3's; or,
  where its exit is over by one of the three states of step 4's Precondition, beside the loss of the active
  volume, where step 3's diagnosis stands.
- **Expected invariant:** `held: true`, `released: false`, and the request's generation is one above the shard
  record's; and the shard record states shared reach (`Reach::Shared`), or it states single reach and the receipt's
  mark reads as the record does.
- **Timeout:** none.
- **Deviation:** The shard's row reads `RetirementRequested` and step 3 of
  [RB-retirement](RB-retirement.md#step-3-choose-the-exit) holds its request at its first decision, a
  `foreign-format` request that [RB-blocker step M1](RB-blocker.md#step-m1-recognise-the-refusal) holds:
  steps 1 and 2 read and record for that shard, release nothing, and escalate to
  `{escalation_owner}` with the receipt, the record and the request. The hold of one shard stops no release of
  another shard's receipt that passes step 4's target proof. An owner entry that is missing or unread does not
  show the hold resolved: such a shard stays held until its entry and its root version are read.
  The shard record states single reach (`Reach::Instance` or `Reach::Attached`), and the receipt's `judged:` line reads
  `none` or differs from the record in the owner, the attempt or the label's word: release nothing. The tenure that was
  judged lost has moved, the receipt drives nothing until a tick's evidence writes the mark again, and a receipt
  released now would take no hold under that later mark (`Reconciler::claim`). Read the next document and both records
  again; where the difference stands, escalate to `{escalation_owner}` with the receipt and the record. No item: no receipt exists (on this tree no production path writes one, since the loop's
  actuation is behind `StandbyGate`). Nothing is held and nothing can be released: with no receipt of a later
  generation the row's `ReplacementHeld` is the tick's own loss decision, which no receipt latches (`assess` in
  `failover/zone_loop/plan.rs`). Where step 1's list holds an impaired or lost volume, open the case of step 3's
  Action with `{escalation_provider}`, naming each. Escalate to `{escalation_owner}` with the rows, the listing
  and the read, and stop, as step A1's Deviation does for a lone loss. This escalation ends the route of the
  row: the device guide's table and step A1 send a row that reads `ReplacementHeld` back to step 1. A read of the
  receipt or of the shard record that ends otherwise than with the item's fields, `no item:` for the shard
  record among them, leaves the step without its two readings, and nothing is released. `key refused`:
  read the key again from the row's `shard` and read once more. `no decoder`: correct the decoder's build or
  its place on `PATH`, as the store read's section states, and read once more. `read failed` whose message on
  standard error names a fault of the operator's side: correct it and read once more, as the store read's
  section states. Where the outcome stands, and for `no item:` for the shard record, a `read failed` that names
  the store or the read's deadline,
  `item unreadable` and a `ver:` line with a `val:` line and no field (the decoder refused the
  value or ended on another status or a signal, and its message, where it printed one, says why): open the
  provider's case as for no item where step 1's list holds an impaired or lost volume, escalate to
  `{escalation_owner}` with the rows, the listing and the output, and stop. Steps 3 to 5 wait for the decoded
  receipt, whose fields step 4's target proof reads. Read the
  request's generation before `held`. The request's
  generation is at or below the shard record's, whatever `held` reads: the receipt is an earlier replacement's,
  which a flip to another volume left in place, since a flip stops only over a held receipt whose created volume
  is its target (`unheld` in `failover/reconcile.rs`), and so goes ahead over a receipt at `Issued`, held or
  not. Release nothing: `release_hold` reads the receipt alone and would write it. The
  row's `ReplacementHeld` is then the tick's own loss decision, with no receipt of the next generation written.
  The loop starts that receipt over an earlier one at `Open`, or at `Created` with a volume the shard record
  names. Over one at `Issued` it starts none: `replacement` in `failover/reconcile.rs` refuses the start as a
  conflict on every tick, and no loop step sends the earlier token again. The call that repeats that token and
  records the volume it made, `Reconciler::create_replacement`, has no production command:
  `TBD - BLOCKS EXECUTION`. On a receipt that reads `held: true` the call refuses `Held` before any provider
  call; on one that reads `held: false` and `released: false` it first latches the hold while another volume
  of the zone reads impaired or lost, and refuses `Held` as well (`create_at` in `failover/reconcile.rs`).
  Settling the token then needs that receipt released first, and no step of this procedure releases it. A
  volume the call records is one no shard record names, the next case. Over one at
  `Created` with a volume no shard record names, the same refusal stands until that volume's record reads
  retired ([RB-volume-unnamed](RB-volume-unnamed.md)). For an earlier receipt at `Issued`, no later tick changes
  the reading: escalate to `{escalation_owner}` at once with the receipt and the record. For the other phases,
  record the receipt and the record, read a later tick and return to step 1; while the row keeps reading
  `ReplacementHeld` over the earlier receipt, escalate to
  `{escalation_owner}`. The request's generation is more than one above the record's: the loop's replace step
  refuses such a receipt as a conflict, and no step writes one; stop and escalate to `{escalation_owner}` with
  the receipt and the record. The request's generation is one above the record's and the receipt reads
  `held: false`: nothing to release; record the shard row and stop.
- **Retry or reconcile:** reread right before step 4.
- **Rollback or roll-forward:** none.
- **Evidence:** the receipt and its version.

### Step 3: Diagnose the zone

- **Effect:** READ-ONLY
- **Precondition:** steps 1 and 2.
- **Target proof:** the volume ids of step 1.
- **Action:** open a case with `{escalation_provider}` naming every impaired or lost volume. Decide with
  `{approver}` whether the held volume is lost on its own evidence, apart from the zone event.
- **Expected invariant:** no state changes.
- **Timeout:** `{diagnosis_wait}`.
- **Deviation:** the provider reports a zone event that can return the volumes: keep the hold, record the
  diagnosis, escalate to `{escalation_owner}` with the case id and the receipt, and stop. `{diagnosis_wait}` ends
  with no diagnosis: keep the hold, record what the provider reported so far, escalate to `{escalation_owner}`
  with the case id and the receipt, and stop. The held volume is not lost on its own evidence, as when its status
  checks read `ok` again and its state reads `in-use` or `available`, which `volume_health` reads as available
  (`failover/zone_loop/evidence.rs`): keep the hold, record the diagnosis, escalate to `{escalation_owner}` with
  the receipt and the volume's state, and stop; a latched receipt stays held until a release, and this procedure
  releases only a volume step 3 found lost. The exit of a held receipt whose volume recovered:
  `TBD - BLOCKS EXECUTION`. A released receipt of `cause: owner-lost-unfenced` reaches this state with no peer
  impaired: the write that ends it stores the loss's hold where the loop read the volume lost on a confirmed
  run, and the hold stands where that reading is taken back afterwards. No code clears a hold but the release, so the row keeps reading `ReplacementHeld`,
  ahead of the volume's health, and each status keeps counting the held receipt (`zones.receipts.held`). While it
  does, the plan takes no step for the shard: a shard with no standby gains none, a lost standby stays named and is
  not replaced, and an owner that takes the shard over gains none. Write the `standby:` line of the shard record into
  the escalation: a held shard that reads `standby: none` has no second host until a release. The row
  `replacement-held` fires at the first status that counts a held receipt, and again at each status that counts more
  of them than the last one read, so a second shard's hold pages beside the first one's; it fires no second time
  while the count stands or falls (`again` 0 of the row). A status that counts none on a complete read of the store
  ends the firing, and the next hold fires anew (`counted` of the reference evaluator in
  `failover/report/alarm_tests/mod.rs`, and the row's guard on `zones.flags.store`). So this receipt's one firing
  stands for as long as the receipt reads held. Do not release it to end the page: a released
  receipt stays unheld for every later attempt, and over a volume that is not lost the row then reads `Replacing`
  while the replace step waits for a confirmed loss. On shared reach, over a volume that reads available, with no spare of the
  receipt named, the row reads the state that the shard's records give it, and the receipt waits behind it
  (`resumes` in `failover/zone_loop/plan.rs`).
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** the case id and the diagnosis.

### Step 4: Release the hold

- **Effect:** IRREVERSIBLE, TWO-PERSON-REQUIRED
- **Precondition:** step 3 concluded the volume is lost, or, for a receipt whose `cause:` reads
  `owner-lost-unfenced`, step U3 of [RB-route-ownership](RB-route-ownership.md) concluded the release;
  `{approver}` is not the requester. Where the exit of such a receipt is over, its hold was written either beside the loss of the active volume or while the exit still ran, and the receipt does not say which. The exit is over in three states, each read from the records and none inferred from the owner's name: first, the shard record names another owner than the `cause:` line, or a standby while page 0 reads unfenced; second, coverage page 0 holds a session's fence of the record's generation, as step U2 of RB-route-ownership splits its `fence:` line, which a returned owner writes with the attempt counter raised; third, the loop holds no release for that cause, where the loss of the active volume alone ends the exit. Where the present active volume is lost, step 3's conclusion is the precondition, as it is in the third state. Where that volume reads available and the exit is over by the first or the second state, the proof of that state is the precondition. On a shard of shared
  reach whose row reads `RetirementRequested` on step 1's reads or on their repeat for the Target proof, this
  step releases every held receipt whose request's generation is one above the shard record's, at `Open`, at
  `Issued` and at `Created` alike, once step 3 found the shard's active volume lost and the Target proof holds:
  [RB-retirement](RB-retirement.md) step 3 takes no exit over such a receipt until this step has released it,
  and the phase decides there behind the release. Where step 3 did not find the shard's active volume lost,
  issue no release: the hold stays, and the request goes to `{escalation_owner}` with the receipt and the shard
  record.
- **Target proof:** read now, right before this attempt and before every retry of it: the receipt names the request
  of step 2 (namespace, shard, generation), states the `cause:` and the `attempt:` step 2 read and still reads `held: true`; the shard record is one generation below
  the request and states shared reach, or states single reach and reads as the receipt's mark does (step 2), read again now; step 1's reads repeated now still show the held volume lost; and both persons confirm that step 3's
  diagnosis still applies to the same namespace, shard, active volume and request. For a receipt whose `cause:`
  reads `owner-lost-unfenced` and whose exit still runs, by none of the Precondition's three states, the proof of a lost volume does not apply: in its place the shard record still
  names the owner and the attempt counter of the `cause:` line, and both persons confirm that step U3's
  diagnosis of the lost owners still applies. Where the exit is over, by one of the Precondition's three states read again now, the loop held the receipt beside the loss of the shard's active volume (`hold_due` in `failover/zone_loop/plan.rs`) or while the exit ran (`exit_hold_due`), and the release names the receipt's own request, `cause:` and `attempt:` lines in both. Where the reads show the active volume that the shard record names now lost, the proof of the lost volume applies as it stands above. Where they show it available and the exit is over by the first or the second state, the proof is that state, read now from the shard record and from page 0, in place of a lost volume: behind the release the loop ends the receipt unheld as `cause: loss`, and the shard enrolls its standby. A release of an exit never serves the loss behind it: the write that ends the released receipt beside the confirmed loss stores the loss's hold (`end_hold_due` in the same file), at the same attempt where the receipt stood open and at the next attempt behind a created volume, which the loop retires first. The receipt then reads `cause: loss`, `held: true` and `released: false`, and takes this step once more with a release that names `cause: loss` and that attempt. A released receipt whose volume reads neither lost on a confirmed run nor available waits as it stands. A held receipt of `cause: loss` whose volume reads available again is the state of step 3's Deviation, and this step releases none. A receipt that states another cause than the one diagnosed is
  another hold: release nothing and return to step 2. If any read moved, is
  incomplete, or the diagnosis changed, keep the hold and return to step 3.
  For a receipt at `Open`, the adapter's answer to the receipt's `layout:` line is read ahead of the release as
  well: the receipt keeps that layout through the release and through every attempt of its generation, also
  where it took the directory's layout because the record's own can be created for no volume
  ([step A1](#step-a1-watch-the-replacement)'s Deviation), and no later `layout` of the shard in the directory
  reaches it. No file of the service states the adapter's bound, so ask `{escalation_owner}` for its answer with
  that line. The answer holds back no release. Where the adapter refuses the layout, the released receipt stays
  at `Open`, each replace step ends in the `Layout` step error, `zones.events.errors.layout` rises and no create
  is sent; what ends that state is a bound of the adapter that admits the receipt's layout, which the same
  escalation takes.
  One more read applies only to a shard whose row reads `RetirementRequested`, or last read it, with a
  `foreign-format` request that step 3 of [RB-retirement](RB-retirement.md#step-3-choose-the-exit) holds at its
  first decision (the hold of [RB-blocker step M1](RB-blocker.md#step-m1-recognise-the-refusal)): read its
  owner entry again now, before this attempt and before every retry, release nothing while the
  entry still raises that request, and escalate to `{escalation_owner}`; a missing or unread owner entry of
  such a shard keeps its receipt held. For every other shard this target proof is the list above alone.
- **Action:** `TBD - BLOCKS EXECUTION`. The release is `Reconciler::release_hold(&OperatorRelease, request)`
  (`failover/reconcile.rs`), whose `request` is a `HoldId`: the request, the cause and the attempt of step 2's receipt; `OperatorRelease` has a test-only constructor and no production command reaches the
  step. The change that opens the production gate adds the command ([RB-activation](RB-activation.md)).
- **Expected invariant:** the write is one exact-version replace of the receipt. A request naming another
  replacement, or another cause or attempt than the receipt states, is refused `ReconcileError::Stale` and changes nothing;
  a receipt that is not held returns unchanged.
- **Timeout:** one store request.
- **Deviation:** `Stale`: reread the receipt and return to step 2. A store error: the outcome can be unknown, and
  an unknown write may still commit after a later read (SERIAL-ISSUE in `storage/store/client.rs`). Reread:
  `released: true` shows the commit. `held: true` shows only that no commit has shown yet: the release stays
  unknown, and that read verifies neither outcome. From the first issue of the write, treat the release as given.
  A release still unknown when the operator must leave it ends at an escalation to `{escalation_owner}` with the
  receipt versions read, never as a hold that stays.
- **Retry or reconcile:** read the receipt first; never repeat a committed release. A receipt that still reads
  held takes the full target proof again before a retry.
- **Rollback or roll-forward:** none. A released receipt stays unheld for later attempts under its cause.
- **Evidence:** both persons, the receipt versions before and after.

### Step 5: Watch the replacement

- **Effect:** READ-ONLY
- **Precondition:** step 4 committed.
  Single reach: this replacement step is for a shard of shared reach (`Reach::Shared`); for a shard whose record
  states single reach (`Reach::Instance` or `Reach::Attached`), watch the replacement by
  [step L1](#step-l1-watch-the-replacement-on-a-listed-disk) in its place.
- **Target proof:** the shard row.
- **Action:** read the shard row on later ticks: `Replacing` with its `phase` (`Open`, `Issued`, `Created`), or the
  row of a volume that recovered (Deviation).
- **Expected invariant:** the loop starts no new replacement while `replacements_inflight_max` (default 1) are in
  flight; a released replacement already in flight can raise the count above it. A receipt at `Created` whose
  volume's row of the zone listing refuses its layout counts as none in flight (`listed_layout` and REPLACE in
  `failover/zone_loop/plan.rs`).
- **Timeout:** `{replacement_wait}`.
- **Deviation:** the row reads `RetirementRequested`, the row behind which step 4's Precondition admits a release:
  the row does not show the release. `assess` in `failover/zone_loop/plan.rs` returns the request ahead of the
  receipt, so the row keeps `RetirementRequested` before the release and after it, and reads neither
  `ReplacementHeld` nor `Replacing` while the owner's entry carries the request. The release shows in the receipt
  alone: `held: false, released: true` once step 4 committed, and `held: true` follows step 4's reconcile rule. Do
  not wait out `{replacement_wait}` on that row: the plan gives a shard at `RetirementRequested` no replace step
  (`fn replacements`, same file), so no replacement advances while the request stands. The request is
  [RB-retirement](RB-retirement.md)'s to serve: behind the release its step 3 decides by the receipt's phase, and
  an exit B it takes carries the verification. Where it takes neither exit, the released receipt, at `Issued` or
  at `Created`, stays above the record and counts as a replacement in flight for as long as the request stands:
  `fn replacements` counts every shard's pending receipt that is not held and is past `Open`, whatever the shard's
  row reads, and the row prints no receipt. The count leaves out a receipt at `Created` whose volume's row of the
  zone listing refuses its layout, by its capacity or by its `kestrike:layout` tag (`listed_layout`, same file). With `replacements_inflight_max` such receipts in flight, another
  shard's released replacement at `Open` gets no step until this request ends, so the escalation of RB-retirement
  for this request, and the escalation for a row that waits at `Open` for a free unit, name this shard, its
  request and its receipt.
  The row reads neither `ReplacementHeld`, `Replacing` nor `RetirementRequested`, and the receipt of
  the released request reads `held: false, released: true`: the release committed, and the active volume reads
  available again while the shard record names no spare of the receipt. Nothing is left to release or to repeat.
  Record the receipt, the `active:` and `generation:` lines of the shard record and the row, and end the watch: the
  shard keeps its volume and enrolls a standby beside the receipt. The receipt stays pending, and the row reads
  `Replacing` again once the volume reads impaired, lost or without a value. At `Open` it holds no in-flight unit. At
  `Issued` it holds one for as long as the volume reads available, and no step of the loop ends it: where another
  shard's replacement waits for the unit, escalate to `{escalation_owner}` with both shards. At
  `Created` it holds one until the loop retires the created volume and opens the next attempt, which it does by
  itself past three settle times of the attempt and `loss_ticks` ticks on which the volume read available
  (`withdraws` in `failover/zone_loop/replace.rs`).
  The row stays `ReplacementHeld`: reread the receipt, whatever the three holds of
  `status.json` read. The row's state is the receipt's: `assess` in `failover/zone_loop/plan.rs` returns `ReplacementHeld` for a
  pending receipt that reads `held: true` and reads no hold, and `plan` (same file) calls it on the records of
  every shard it read, ahead of its return under the warm-up hold. So the row reads the same under a hold as under
  none. `held: true` means step 4 has not committed yet and may still commit; follow step 4's reconcile rule.
  `held: false` means the document predates the release; read the next one. A released receipt is never latched
  again. Then, for a row that stays `Replacing` past `{replacement_wait}` in any phase, read `holds.operator`,
  `holds.zone_host` and `holds.warm_up` in `status.json`: while the operator hold or the zone host hold reads true
  the loop advances no replacement in any phase, `Open`, `Issued` and `Created` alike, except the latch of a
  receipt whose hold is due (`fn replacements` in `failover/zone_loop/plan.rs`), and while the warm-up hold reads
  true the plan takes no step at all (`plan`, same file). Record the stall as hold-driven and escalate to
  `{escalation_owner}` with the hold: the operator hold ends by [RB-zone-hold](RB-zone-hold.md), the zone host
  hold by the hosts that read lost or unknown (the standby-capacity guide's `fresh-held-zone-host` row), and the
  warm-up hold by the source its row names (the control-plane guide's `warm-up-unended` row,
  [RB-route-control-plane](RB-route-control-plane.md)). Read the `Replacing` cases below only while all three read
  false. The row reads `Replacing` and stays in one phase
  past `{replacement_wait}`: first read `complete` in `status.json` and the active volume's state and status
  (step 1). While the loss is not confirmed on a complete view over the loss run (`complete_loss` in
  `failover/zone_loop/plan.rs`), the replace step sends no create in any phase: the active volume no
  longer reads lost, the shard's view of the zone's volumes is incomplete on the tick, as step 1's Deviation
  reads it, or its run of complete views is short. At `Open` and `Issued` the step waits; the one call it still
  makes at `Issued` is the settling read of a receipt whose layout the adapter refuses, which sends no create
  ([RB-orphan-cleanup](RB-orphan-cleanup.md), What the code does). At `Created` it
  attaches, names and flips nothing, and four acts still run: it retires a created volume that itself reads lost
  on a complete view over the loss run and opens the next attempt; it withdraws an attempt that has
  stood past the loss stage's bound, three settle times, while the active volume read available on each of the last
  `loss_ticks` ticks, which retires the created volume, named spare or not, retired already or not, and opens the
  next attempt (`withdraws` in `failover/zone_loop/replace.rs`); it retires one whose attachment listing
  it rejected; and it finishes an abandon whose entry it keeps in memory, whatever the retired volume then
  reads: with the retirement's witness in the entry it repeats the receipt's move, and with no witness, on a
  survey that reads the volume's record retired and paired with the shard, it settles the shard record and then
  moves the receipt, whichever writer retired the volume
  ([RB-orphan-cleanup](RB-orphan-cleanup.md), step 2). One receipt at `Created` goes on to its flip under such a
  loss: where the running loop itself sent a detach for this attempt's loss fence, the evidence that the receipt's
  fence mark keeps stands in place of the reading, on a tick whose view is complete (`ZoneLoop::loss_kept`), and the
  flip follows two clean listings of the active volume. A restarted loop keeps no such detach and waits until
  it has sent its own.
  A detached active volume in another state than `error` can list no status value (the row DETACHED-STATUS of
  `docs/storage-assumptions.md`), and
  then neither the flip nor the withdrawal of a restarted loop, or of a loop whose build writes no fence mark, comes:
  both ask for a value. `fence-overdue` pages for the shard, whose former hosts are detached, so it serves nothing.
  List the volume with its state and its status checks. Where it reads `error`, open the case with
  `{escalation_provider}`; where it reads available, wait for its first check. In both cases escalate to
  `{escalation_owner}` with the listing, the receipt and the shard record: a person decides whether the volume is
  given up, and the retirement or the attach by hand is his; no command of this tree sends either. Once the
  volume lists a value the loop goes on by itself.
  Otherwise read the receipt as step 2 does and go by its phase.
  At `Open` one of six holds: the released receipt waits for a free in-flight unit
  (`replacements_inflight_max`), which a receipt that reads `held: false` and is past `Open`, released or not, can
  hold with no row showing it, behind a `RetirementRequested` row and behind the row of a shard whose active volume
  reads available: read `replacement#<shard>` of each shard whose row reads neither `Replacing` nor
  `ReplacementHeld`, as step 1 does; the previous attempt's created volume read lost, or the host its attach event names read lost or was
  listed retired in the directory (`spare_host_lost` in `failover/zone_loop/replace.rs`), and the step retired the
  volume, which moved the receipt to its next attempt, at `Open` with a raised `attempt` (`abandon` in
  `failover/reconcile.rs`; `failover/loss.rs` names the two other events that raise an attempt: a create
  refused for good, which is a reply the EC2 adapter does not return, and a second settling read in a row that finds
  no volume under the token of a receipt whose layout the adapter refuses); the new attempt waits out its backoff
  behind the earlier create, `create_backoff_us` up to `create_backoff_max_us`, which the step checks ahead of
  the budget and of the provider call, from the create times the loop holds in memory; the receipt's `attempt`
  stands above
  `create_attempts_max` (default 3), where the plan gives the receipt its step with no in-flight unit
  (`fn replacements` in `failover/zone_loop/plan.rs`) and the step sends no create; or earlier steps of the
  tick spent its write and
  call budget, and the step waits ahead of the provider call and repeats that on each tick of a busy zone. The sixth is the receipt's own layout, where this build refuses it ahead of the issue (`unissuable` in `failover/zone_loop/plan.rs`), as it refuses a delta region of fewer than six blocks, which a receipt that a build older than that floor started can hold: the step sends no create and spends no budget, each replace step that reaches its layout check ends in the `Layout` step error, and the receipt holds no in-flight unit. The receipt keeps its layout through every attempt, and a changed `layout` of the shard in the directory reaches no receipt (`Reconciler::replacement` in `failover/reconcile.rs` refuses `Conflict` for a layout other than a pending receipt's): a replacement takes the layout that the lost volume's record holds (LOST-VOLUME-LAYOUT in `failover/zone_loop/replace.rs`), so of the two the operator restates the directory's, to the record's. Read the `layout` line of the decoded receipt: where its `units`, less 9 and less `slots` times `slot_units`, is below 6, the escalation to `{escalation_owner}` below names that count beside the receipt. At
  `Issued` the receipt records no outcome of the create, and the step repeats the token once the settle time
  `create_settle_us` (default 300 s) has passed since the loop's previous call for that attempt and the tick's
  budget reaches it; so a repeat comes about once per settle time and not on each tick, and a restarted loop,
  which holds no create time, repeats at once. Three causes keep it there. The create's outcome is unknown: the EC2 adapter returns unknown for
  every reply but a 200 that names a volume, throttling and refusals included, so a create that EC2 keeps
  refusing or throttling stays `Issued`. A write behind a create that EC2 answered with a volume failed: the
  volume's record, or the receipt's move to `Created` (`create_at` in `failover/reconcile.rs`); the repeat gets
  the same volume from the token. Or the tick's budget was spent before the repeat, as at `Open`. The zone's
  volume listing narrows them and does not settle them. A token EC2 dropped shows as two or more volumes under one
  token value (the orphan cleanup procedure [RB-orphan-cleanup](RB-orphan-cleanup.md)). One volume under the
  token beside a receipt at `Issued` shows that EC2 made a volume under it, and not why the repeat has not
  recorded it: the first create's reply can have missed its deadline while each repeat ends unknown, the write
  behind a returned volume can fail, or the budget can be spent. Escalate to `{escalation_owner}` with the
  listing, the receipt and the store's state (`complete.store`), and to `{escalation_provider}` with the
  listing. With no volume under the token, and for a row at `Open`, no step of this procedure repeats a
  create: escalate to
  `{escalation_provider}` with the zone's volume listing and to `{escalation_owner}` with the rows and the
  receipt, and stop; the receipt stays released. Where the receipt's `attempt` is raised, read the volume of the
  earlier attempt, which the listing shows under that attempt's token and its record shows retired. In state
  `error` it is one more lost volume of the zone: name it in the provider case. In any other state its attempt
  ended with its attach host, so the provider case leaves it out. Where the listing shows no volume under that
  token, two settling reads found none and raised the attempt: there is no volume to read, and none for the provider
  case. The journal holds no create error to send: the
  loop receives no
  provider error text (`CreateError` in `failover/loss.rs`). The row stays at `Created` past `{replacement_wait}`:
  the volume exists, and the row's `volume` names it. One of two holds. Its attach, its naming as the shard's
  spare or the flip has not completed, for example while no host qualifies to attach it (`replacement_host` in
  `failover/zone_loop/plan.rs`), while the host its attach event names reads unknown or in conflict, or drains and
  does not own the shard (`admits` in `failover/zone_loop/replace.rs`), or while the zone listing shows the volume
  with a capacity that leaves the receipt's layout fewer than two payload units or with a `kestrike:layout` tag that states another layout or
  none, or the receipt's layout holds fewer than six delta blocks, as one issued by a build older than that floor can (`listed_layout` in `failover/zone_loop/plan.rs`): the loop then attaches, names and flips nothing, each
  replace step that reaches its layout check ends in the `Layout` step error, and the receipt holds no in-flight
  unit. Or the volume's record reads retired under the receipt, which step 2 of
  [RB-orphan-cleanup](RB-orphan-cleanup.md) reads: a rejection, which waits for the operator while the active volume
  reads lost, or an abandon
  whose receipt write has not landed. Two readings end either by themselves, in any loop: the active volume read
  available for the withdrawal's count above, and, over a lost active volume, the host that the created volume's
  attach event names reads lost while the volume's listing shows no foreign attachment (`abandon_cut` in
  `failover/zone_loop/replace.rs`). A loss that comes ahead of that count leaves the receipt where it stands: the
  step then raises `Foreign` on each tick and `fence-foreign` pages. A running loop that keeps the abandon's entry in memory finishes it, on a
  tick that leaves the step a write and behind a receipt read that equals the survey's: with the retirement's
  witness in the entry it repeats the receipt's write, and with no witness it first settles the shard record
  over a retired record that is paired with the shard, whichever writer retired the volume. The records show neither the entry nor the
  retirement's writer, and outside the two readings above a loop with no entry, a restarted loop among them, reads the receipt as a
  rejection's. One retirement leaves the running loop no entry either: a retired-state write that returned
  unknown and committed behind the read of a survey that the loop then actuated. That survey read the record
  short of retired and its actuation ended the entry, so the loop makes no repeat and reads the receipt as a
  rejection's, which waits for the operator until the volume reads lost on a complete view over the loss run.
  A survey the loop discards ends no entry: where the write commits behind such a survey, the entry stands on an
  actuated survey that reads the record retired and paired under the same receipt, where the step resumes the
  abandon, and it ends at the actuation of a survey whose read the write commits behind as well. The step
  attaches, names and flips nothing under either. Read the volume's
  state, attachments, `Size` and `Tags`
  (`aws ec2 describe-volumes --profile {ec2_read_profile} --region {region} --volume-ids <volume id>`) and escalate
  to `{escalation_owner}` with the row and the reply; the receipt stays released.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** the rows.

## Guardrail rehearsal

On a disposable shard only: a release request that names another replacement is refused (`ReconcileError::Stale`),
and a second approval by the requester is refused by this runbook. Evidence shows no receipt changed. Never
rehearse the release on a volume whose contents matter.

## A volume lost alone

`volume-lost` (page, from the device guide): the loop reads an active volume lost, EC2 state `error` on
`loss_ticks` (2) complete observations in a row (`failover/zone_loop/evidence.rs`). The row reads
`RetirementRequested` first where the owner's entry requests retirement, and `LossUnconfirmed` while the zone's
evidence leaves the loss undecided (`assess` in `failover/zone_loop/plan.rs`). With no other impaired or lost
volume in the zone, and with a health for each volume that the zone's records name
([step A1](#step-a1-watch-the-replacement), its Deviation), `loss::decide` provisions a replacement for a shard record of shared reach without an
operator (LOSS-NEEDS-EVIDENCE) and retains every record of single reach, whatever the other volumes and the
generation read: while its owner's host answers, such a shard's row then reads
`Protected`, with a blocker only where the owner's side gives one (`RestartHeld`, `RecordedHolderHold` or
`DeviceFailureHold`), or `Initial` at `E = 0`, while `volume-lost` keeps counting its volume, so the absence of a loss row does not end the
incident; escalate to `{escalation_owner}` with the row and the volume. While its owner's host does not answer,
outside the loop's warm-up, such a shard's row stays at `LossUnconfirmed` behind the decided loss as well
([RB-blocker](RB-blocker.md#a-single-reach-shard-whose-host-does-not-answer)). The row reads so while no evidence of a
lost tenure stands: with it the row of a shard of single reach reads `Replacing`, `ReplacementHeld` or
`ReplacementExhausted`, and [a lost disk that one host reaches](#a-lost-disk-that-one-host-reaches) takes the first.
Beside another, a record of shared reach holds, and this runbook's step 1 applies. At the last generation a replacement can activate it
provisions none for such a record: the row reads `ReplacementExhausted`, the alarm still counts the volume, and
[an exhausted generation](#an-exhausted-generation) applies in place of step A1.

The owner of the lost volume holds, and its host reports itself unhealthy where the lost shard's record names a
standby on another host. The standbys of that host's other shards keep each one whose tenure the host's
unhealthy heartbeat lists on an active volume, so the loss moves the lost shard and leaves each neighbour the
host serves. A neighbour whose process starts again stays listed for one restart grace (60 s) behind its tenure's last Report, and one that has served no tenure on the host, or whose restart takes longer, moves with the lost shard. One heartbeat holds 128
entries: on a host that serves more tenures, the tenures the heartbeat leaves out are open to a takeover beside
the lost shard, and every shard of the host is once its heartbeats stop.

### Step A1: Watch the replacement

- **Effect:** READ-ONLY
- **Precondition:** a shard row whose `state` reads `Replacing`, `LossUnconfirmed` or `ReplacementHeld`. A row
  whose `state` reads `StandbyUnknown` or `NoCandidate` can print `LossUnconfirmed` in its `blocker`: there the
  word names the named standby's host, or for `NoCandidate` the one host the shard's start may reserve, and no
  loss of the active volume
  ([RB-blocker step 1](RB-blocker.md#step-1-find-the-blocked-shard)), and this step does not admit the row.
  Single reach: this replacement step is for a shard of shared reach (`Reach::Shared`). Read the `reach:` line of
  `kestrike-record 'shard#<shard>'` first. Beside `instance` or `attached` a `Replacing` row goes to
  [step L1](#step-l1-watch-the-replacement-on-a-listed-disk), and a `LossUnconfirmed` row goes first to
  [a single-reach shard whose host does not answer](RB-blocker.md#a-single-reach-shard-whose-host-does-not-answer):
  this step takes it only where that section sends it here.
- **Target proof:** the shard, named by its row. The id of the volume it lost is in the shard record:
  `kestrike-record 'shard#<shard>'` prints it in its `active:` line and the spare in its `spare:` line
  ([reading a store record](README.md#reading-a-store-record)); a `Replacing` row's `volume` names the
  replacement. Record that read's `generation:` and `active:` lines as the watch's opening reading, or, where
  the record cannot be read or decoded, record that the watch has no opening reading. The zone's volumes in
  state `error`, listed in step 1, are a set, and the set does not say which
  volume each shard lost. One such row beside one such volume is a pair only where the row's shard record names
  that volume active; the row can belong to another shard, and a volume the record names its spare is recorded
  as that record's spare and goes by the table as unmatched. Where the record cannot be read or decoded, the
  match is unread: say so in the record and take the volume by the table of
  [step G1 of the device guide](RB-route-device.md#step-g1-read-the-alarms-series): the row's procedure first
  (its row 3), the volume by its rows 5 to 11. The step
  acts on no volume, so it needs the shard alone.
- **Action:** read the shard row's `state` on later ticks: `LossUnconfirmed` until the loss is confirmed, then `Replacing`
  with its `phase`, or `ReplacementHeld` (go to step 1). Take the three words from `state` alone: a row that
  left them for `StandbyUnknown` or `NoCandidate` and prints `LossUnconfirmed` in its `blocker` has left this
  step's states. A row that left the three states shows no replacement by the state it then reads, whatever
  its `blocker` prints: `assess` returns `Replacing` at `Open` for a confirmed lone loss with no receipt, and
  the same record reads another state once a later tick judges the volume otherwise. `ReplacementHeld`,
  `ReplacementExhausted`, `VolumeImpaired` and `RetirementRequested` go by the Deviation, and `Unobserved` is
  a tick to read again. For every other state read the shard record again and hold it against the opening
  reading: a replacement is shown only where both readings decode and the later one names another volume in
  its `active:` line at a higher `generation:`. That record shows the flip alone, and its `attempts:` line at
  1 or above shows the new owner's bump. The row read ahead of that record can be the row of the generation
  before the flip, so read the shard's row again from the second new document behind the record's read, since
  the tick of the first can have read the shard ahead of the flip, and the Verification row reads that later
  row by its `state`. In every other case, a watch with no opening reading, a record that cannot be read or
  decoded, the same active volume or no higher generation, end the watch with no replacement recorded, which
  does not say that none took place: take the shard and its row to
  [RB-blocker step 1](RB-blocker.md#step-1-find-the-blocked-shard) by the blocker the row prints, where it
  prints one, and take the volume by the listing and the
  table below, as for a row that reads `Protected`. A row that goes from `LossUnconfirmed` to
  `Protected`, or to `Initial` at `E = 0`, with no replacement state between reads so behind a retained loss,
  which a shard of single reach has while no evidence of a lost tenure stands, behind a volume that reads healthy
  again, and behind the host of a single-reach owner that answers again. A row that leaves `Replacing` for another
  state at the same active volume reads so behind a healthy volume as well: its receipt stays pending with no spare
  named, and the shard enrolls a standby beside it. The row does not tell the three apart. List the zone's volumes again as step 1
  does, joined with their status checks, and take the listing to the table in the Deviation of
  [step G1 of the device guide](RB-route-device.md#step-g1-read-the-alarms-series): its rows 5 to 11 judge the
  volume and name the escalation, and its row 12 alone gives the page's last act.
- **Expected invariant:** one replacement per shard of shared reach, from a receipt that records each attempt's token before its
  create call; the new owner starts cold at `E = 0` on the new volume.
- **Timeout:** `{replacement_wait}`, counted from the `observed_at_us` of the first document this step read
  whose row for the shard reads `Replacing` or `LossUnconfirmed` in its `state`. The clock is the reconciler
  host's wall clock, which stamps `observed_at_us` at each tick's start
  ([reading the reconciler status](README.md#reading-the-reconciler-status)). Neither the row nor the receipt
  prints a time of the loss or of the replacement's start, so the wait counts from this step's own first
  reading, and a wait that began under `LossUnconfirmed` runs on once the row reads `Replacing`.
- **Deviation:** a `Replacing` row whose `blocker` reads `ForeignVolume`: the active volume's record names another
  shard, and the loop issues and advances no replacement while it does. Go to
  [RB-shard-unserved step 3](RB-shard-unserved.md#step-3-read-a-volume-record-that-names-another-shard).
  `Replacing` in any phase for many ticks or past the timeout: first read `holds.operator`,
  `holds.zone_host` and `holds.warm_up`, and while one of them reads true treat the stall as hold-driven as step
  5's Deviation does. One `Replacing` case below is read under a hold as well, the row at `Open` or `Issued`
  whose loss is confirmed, and it states its act for a hold that reads true and for all three false; read the
  other `Replacing` cases below only while all three read false. Then, under a hold as under none, read
  `complete` and the active volume's health as step 5's Deviation does. On an unheld shared-reach receipt one
  generation ahead, with all holds false and no latch due, while active loss is not confirmed on a complete view
  the step sends no create, waits at `Open` and `Issued`, and at `Created` attaches, names and flips nothing
  and takes the four acts step 5's Deviation names and no other: the retirement of a lost created volume if
  the view and its run suffice, the withdrawal of an attempt over a volume that reads healthy again, the retirement
  of a rejected volume, and the finish of an abandon whose entry
  this loop process keeps in memory. The flip on kept evidence that step 5's Deviation states stands apart from the
  four. That finish needs the entry, a write of the tick's budget and a receipt
  that reads as the survey read it, and under an entry with no witness a survey that reads the volume's record
  retired and paired with the shard; the records show no entry, and a restarted loop keeps none, nor does a
  loop that actuated a survey
  whose read of the volume's record its retired-state write committed behind (step 5's Deviation). Under a hold
  the plan gives the
  row of a volume lost alone no replace step, so the step takes none of these acts: `replacements` puts the
  operator hold and the zone host hold ahead of the arm of a loss not confirmed on a complete view, and `plan`
  returns ahead of `replacements` under the warm-up hold (`failover/zone_loop/plan.rs`). `Replacing` with `phase`
  `Issued` for many ticks: the receipt records no outcome of its create, and the step repeats the token once
  `create_settle_us` (default 300 s) has passed since its previous call and the tick's budget reaches it. The
  create returned
  an unknown outcome, as every reply of the EC2 adapter but a 200 with a volume does; or EC2 answered with a
  volume and the reconciler's write behind it failed; or the tick's budget was spent before the repeat. One
  volume under the token in the zone's listing shows that EC2 made one and not which of the three holds; step
  5's Deviation reads it and escalates to the owner and to the provider. A
  token EC2 dropped shows as two or more volumes under one token value ([RB-orphan-cleanup](RB-orphan-cleanup.md)).
  `Replacing` at `Open` for many ticks: the receipt waits for a free in-flight unit, the previous attempt's
  created volume read lost, or its attach host read lost or was listed retired, and the step retired the volume,
  which moved the receipt to its next attempt, that attempt waits out its backoff, its `attempt` stands above `create_attempts_max`, where the step sends no create, its layout is one this build refuses ahead of its issue, where the step sends no create either, or an earlier receipt of the shard refuses its start, at `Issued` or at `Created` with a volume that no shard record names, where `zones.events.errors.conflict` rises on each tick and step 2's Deviation has the act, or the
  tick's budget was spent before its create; the receipt read of step 2 shows the raised `attempt` and the
  bound, and a raised `attempt` names one more lost volume for the provider case where that volume lists in state
  `error`, as step 5's Deviation says.
  `Replacing` at `Open` with no receipt, where `kestrike-record 'replacement#<shard>'` prints no receipt of the
  next generation, and `zones.events.errors.layout` rises from one document to the next: the loop starts no
  replacement, and no blocker names the cause. The count is the zone's and names no shard, so read the shard's
  row and the directory beside it. It says one of three things, each with its own act. Compare the shard's
  `layout` in the directory file with the `layout:` line of `kestrike-record 'volume#<volume id>'` for the lost
  volume. Where they differ, the directory differs from the record: the edit that ends it is the directory's,
  a file of a higher `version` whose `layout` of the shard is the record's
  ([the guide's section on the directory file](../../agents/reconciler.md#directory-file)). Where they agree
  and the record's delta region, `units` less 9 and less `slots` times `slot_units`, holds 6 blocks or more,
  the adapter's volume spec refuses the record's layout, which no file of the service states: the act is a
  larger bound of the adapter, so escalate to `{escalation_owner}` with both layouts. Where that region holds
  fewer than 6 blocks, the record's own layout can be created for no volume and the replacement takes the
  directory's: restate the shard's `layout` in the directory together with the owner's plan, as the same
  section of the guide states. Where the directory's layout can be created for no volume either, the step
  stops with that layout's refusal, and the edit that ends it is the directory's as well, to a layout that
  can be created. Beside another impaired volume the step writes the receipt held under the
  layout it takes, the record's or in that last case the directory's, ahead of the first two stops and
  whatever the adapter answers for it, so the shard reads `ReplacementHeld` and this page's hold
  applies, with no create ahead of its release. A shard that stands at one of these stops with no
  receipt holds no unit of `replacements_inflight_max` from the survey behind its first alarm on: another
  shard's replacement starts beside it, and its own alarm stands on each tick. The tick that finds the stop
  ended starts no receipt for that shard: its start takes a unit on the next survey, in shard order.
  `Replacing` at `Open` or `Issued` past the timeout, under a hold or under none, with the active loss
  confirmed: the replacement has not completed and the active volume still reads lost.
  With no retirement request or pending receipt, `assess` returns `Replacing` at `Open` for a confirmed lone
  loss of a shared-reach active volume with a generation to spare; it runs ahead of the warm-up return and reads
  none of the three holds. For a lone loss that came straight to this step, this procedure has opened no
  provider case: step 3 opens one for a held replacement.
  So this case opens it on both sides. With all three holds
  false: escalate to `{escalation_provider}` with the zone's volumes and to `{escalation_owner}` with the rows,
  and record that the row read a confirmed loss whose replacement has not completed. With a hold true: the hold
  stops the create, as step 5's Deviation reads the three holds, and its escalation to `{escalation_owner}` does
  not stand in for the provider case, since the volume stays lost whatever the hold reads. Escalate to
  `{escalation_provider}` with the zone's volumes, and to `{escalation_owner}` with the rows and the hold, and
  record both readings: the stall as hold-driven, and the row as a confirmed loss whose replacement has not
  completed. A row at `Open` that needs a free in-flight unit stays there while the replacements in flight stand
  at their bound (`replacements_inflight_max`).
  On this tree no production path issues a create, under a hold or under none: the
  loop's actuation is behind `StandbyGate` (step 2's Deviation), so the end of a hold issues none, and the warm-up
  hold stays on for a run whose every admitted directory listed a host in the zone
  ([RB-route-control-plane](RB-route-control-plane.md)). So escalate a confirmed lone loss whose row stays at
  `Open` or `Issued` past `{replacement_wait}` without waiting for a hold to end. `Replacing` at `Created`
  past the timeout: the volume exists, and its attach, its naming as the spare or the flip has not completed, or
  its record reads retired under the receipt, a rejection or an abandon whose receipt write has not landed; read
  it as step 5's Deviation does and escalate to `{escalation_owner}` with the row and the reply. An attach pending
  on a host that reads lost, or that the directory lists retired, needs no act: while the active loss is confirmed
  on a complete view the step retires the volume and opens the next attempt, and the row goes back to `Open`. The
  three rows
  that follow are read whatever the three holds read: `assess` returns `LossUnconfirmed`, `VolumeImpaired` and
  `ReplacementExhausted` from the volume's judgement and the loss decision and reads no hold for them
  (`failover/zone_loop/plan.rs`); the `LossUnconfirmed` it returns for a single-reach owner's host, outside warm-up
  alone, is the Precondition's. `LossUnconfirmed` past the timeout, under a hold or under none: the evidence is
  unresolved. The volume already reads `error` on `loss_ticks` observations;
  what a lone loss still lacks is a complete view of the zone, a run of `loss_ticks` complete views of the shard,
  or a zone with no unread shard, since `assess` in `failover/zone_loop/plan.rs` decides a lone loss only while no
  shard of the zone reads `Unobserved` (read that row's `source` as the `shard-silent` row of the telemetry guide
  does); a loss beside another impaired or lost volume waits for its confirmation. A shard's view is
  complete only where every volume that another shard's records name has a health. Another shard's active volume, the
  spare its record names, or the volume that its receipt of a later generation records as created holds the loss
  while it has none, and the journal still prints `store` and `volumes` on each of those ticks.
  `part.volumes.unknown` above 0, in a document that prints `complete.volumes` and `complete.store` true, says
  that such a volume stands. The records name it: a `Replacing` row at `Created` prints the created volume in
  `volume`, and `kestrike-record` prints each other one in the `active:` and `spare:` lines of `shard#<shard>`
  and in the `phase:` line of `replacement#<shard>`, read for each shard of the zone as step 1 reads them.
  `kestrike-reconciler verdict` prints `verdict=none` for such a volume that the zone's listing shows and no
  line for one it leaves out. Name that volume in the escalation. A spare or a created volume leaves the set
  where its status lists a value or its own record reads retired. Its deletion at the provider ends nothing:
  a volume in neither listing reads no value as before. The retirement of its record is a reconciler write,
  which reads `TBD - BLOCKS EXECUTION` on this tree ([production reach on this tree](README.md#production-reach-on-this-tree)),
  so the page gives no act for it: escalate to `{escalation_owner}` with the volume, its record and the record
  that names it, and to `{escalation_provider}` where the listing shows it with no status value. A run of complete views counts
  only ticks that read every shard, every lookup and a complete volume listing, so the wait grows with the zone and
  with the account's volumes in it: read the status lines of the wait in the journal, and where no two ticks in a
  row print both `store` and `volumes` in `complete=`, name in the record and the escalation what the ticks left
  unread, the store's unread shards where `store` is missing and the volume listing where `volumes` is, with the
  share of ticks that print both
  ([Store reads](../../agents/reconciler.md#store-reads) gives the wait for a share). Where the ticks print both and
  `part.volumes.unknown` reads above 0, a volume with no health keeps the zone's view incomplete: name the count, and
  take the ticket `volume-unjudged` for its cause ([RB-route-device](RB-route-device.md)). The row fences nothing, and the
  owner may still serve from the recorded active volume. Escalate to `{escalation_provider}` with the zone's
  volumes and to `{escalation_owner}` with the rows, and record that the row read unresolved evidence.
  `VolumeImpaired` on a row that left `Replacing`, under a hold
  or under none: the recorded active volume reads impaired, and `assess` returns that row ahead of its `E = 0`
  test. The row does not name that volume: it is the replacement only where the shard record shows the flip by
  the Action's comparison. Go
  to [an impaired volume](RB-hold-device.md#an-impaired-volume). `ReplacementExhausted`, under a hold or under
  none: go to [an exhausted generation](#an-exhausted-generation).
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** each shard row this step read, with the `observed_at_us` of its document, and the output of both
  reads of the shard record: the watch's opening reading, or the record that it has none, and the later reading where
  the step made one.

## A lost disk that one host reaches

A shard whose record states single reach (`Reach::Instance` or `Reach::Attached`) loses its disk by the evidence that
[RB-retirement](RB-retirement.md#a-single-reach-shard) names, and by no state of a volume alone. Its row reads
`Replacing`, `ReplacementHeld` or `ReplacementExhausted` on a tick that holds this evidence, and on each later tick
while a receipt of the next generation carries a mark that reads as the shard record does. A row that reads
`ReplacementExhausted` on the evidence of its tenure with no volume lost has no receipt: it keeps that state and
blocker on each later tick that leaves that evidence unjudged, and reads by its record again on the first
tick that judges the evidence and gives it no longer. A tick judges a terminated instance on an instance listing
that is whole and in time, and a parked owner on a verdict of `Live` or `Lost` for the owner's host; at `Attached`
reach each also takes a volume listing that is whole and in time. In a build whose gate is
open the loop then writes the receipt with the judged tenure, creates the record of a listed disk under the shard's
name, writes the disk's attach event and the shard record, and retires the old volume where its record names the shard.
It sends the provider no
create, no attach and no detach, names no spare and flips nothing. The new owner starts cold on the new disk, and the
data of the lost one never comes back.

On this tree no production path writes any of it: the loop's actuation is behind `StandbyGate`, and the reconciler
service runs the survey alone. The row stands there, and no write follows it. A host that reports nothing, a stopped
instance and an instance whose row has left the listing with no mark written give no such row. The row reads
`LossUnconfirmed` there while the owner's host does not answer, and
[step I1 of RB-blocker](RB-blocker.md#step-i1-read-the-owners-instance) says what a person does for each.

### Step L1: Watch the replacement on a listed disk

- **Effect:** READ-ONLY
- **Precondition:** a shard row whose `state` reads `Replacing`, and a shard record whose `reach:` line reads
  `instance` or `attached` (`kestrike-record 'shard#<shard>'`,
  [reading a store record](README.md#reading-a-store-record)).
- **Target proof:** the shard of the row. Keep the record's `generation:`, `active:`, `owner:`, `attempts:` and
  `label:` lines, and the receipt's `generation:`, `layout:`, `phase:` and `judged:` lines
  (`kestrike-record 'replacement#<shard>'`). A receipt drives the replacement where its generation is one above the
  record's and its mark reads as the record does, by the comparison of step 2. `no item:` or another mark says that the
  claim is still to come: it is written on a tick that holds the evidence. The listed disks and each host's instance,
  with no key of the file:
  `sudo -u {reconciler_user} jq -c '.version, (.disks // [])[], (.hosts[] | {host, instance, state})' -- {directory_file}`.
- **Action:** in a build whose gate is closed, as every build of this tree is, no write follows the row, whatever its
  blocker: escalate to `{escalation_owner}` with the row, both records and the words that the gate is closed, and stop.
  [RB-retirement](RB-retirement.md#a-single-reach-shard) says how to read which build runs. In a build whose gate
  is open read the shard's row on later ticks and take the first line of the table that fits.

  | The `Replacing` row reads | What holds the replacement | What to do |
  | --- | --- | --- |
  | Blocker `ForeignVolume` | The active volume's record names another shard | [RB-shard-unserved step 3](RB-shard-unserved.md#step-3-read-a-volume-record-that-names-another-shard) |
  | Blocker `NoEligibleHost`, class `Blocked`, at `Open` or `Issued` | No listed disk without a record holds the shard's layout, each one that does stands on a host that cannot take the role, or the volume listing shows an attached one in `error`, detached or on another instance than its host's. The shard takes no unit of `replacements_inflight_max` and holds no other shard back | [Step L2](#step-l2-list-a-disk-that-fits). Where `disks` lists an `attached` disk that fits, read its row of the volume listing first: a disk that is not attached to its host's instance yet is taken once it is |
  | Blocker `NoEligibleHost` at `Created` | The list leaves out the created disk, or it states fewer units for it than the layout needs. The loop gives the disk up on the second list in a row that omits it, where that list holds the shard's own lost disk; with neither in the list the row stands | [Step L2](#step-l2-list-a-disk-that-fits), which lists the two entries again |
  | Blocker `NoEligibleHost` at `Created`, with the created disk listed at a size that fits | The disk's host drains or runs a build below the era floor, or the volume listing shows the attached volume in `error` or on another instance than its attach event names. The shard holds no unit, and the replacement goes on once that has ended | Read the host's `state` in `{directory_file}`, its report's `build.era` and the volume's row of the listing. Where none of them ends on its own, the Deviation |
  | Blocker `ControlPlaneUnavailable` | On `attached` reach alone: this tick's volume listing failed or came late, so the loop cannot tell whether the disk is whole and on its own instance. The shard keeps its unit | Read `complete.volumes` of the same document and read the next one. False on document after document: [RB-control-plane](RB-control-plane.md) |
  | Blocker `StoreUnavailable` | The record of a listed disk did not read. At `Issued` it could be the one that this shard's create left, so the loop takes no other disk; at `Open` no other listed disk fits; at `Created`, the created volume has no record that reads | Read `kestrike-record 'volume#<volume id>'` of each `volume` that `disks` lists. A read that fails or a value that does not decode goes to [RB-route-store](RB-route-store.md) with its key. Where each one decodes, read the next document; a blocker that stands there too goes to `{escalation_owner}` with each record's `format:` line |
  | Blocker `LossUnconfirmed` | The host of the created volume reads unknown or in conflict, a failed instance listing among the causes | Read `complete.instances` and `verdicts` of the same document. `complete.instances` false: [RB-control-plane](RB-control-plane.md). True: the row's `volume` names the disk, the first `event:` line of its record names the host, and that host's silence is [RB-route-telemetry](RB-route-telemetry.md)'s |
  | Blocker `OwnerNotReady` | The host of the created volume reads live at another instance than the volume's attach event names, its report states another one, or a host move or a restart holds it | Hold the instance of the first `event:` line of `kestrike-record 'volume#<volume>'` to the `instance` of that host's row in `{directory_file}`. Equal: wait for the end of the move. Different: the Deviation |
  | No blocker | Nothing, or a free unit of `replacements_inflight_max`, at `Open` or behind a line above whose cause has ended: the receipt goes from `Open` through `Issued` to `Created`, and the shard record then takes the receipt's generation | Read on |

- **Expected invariant:** one listed disk per attempt, whose record names this shard. The end is a shard record that
  names the disk in its `active:` line at the receipt's generation, with `attempts: 0` until the new owner's first
  bump, and then a report of that owner whose entry reads `serving`.
- **Timeout:** `{replacement_wait}`, counted from the `observed_at_us` of the first document that showed the row to this
  step.
- **Deviation:** the row prints a blocker while a hold reads true: the table's line for the blocker comes first, and for
  `NoEligibleHost` that is [step L2](#step-l2-list-a-disk-that-fits), since the end of the hold gives the row no disk.
  The row prints none, and `holds.operator`, `holds.zone_host` or `holds.warm_up` reads true: the stall is hold-driven,
  as step 5's Deviation reads the three. Under the first two the loop still writes the mark, so the shard keeps its evidence, and
  it goes on from there once the hold ends. Under the warm-up hold it writes nothing, and the instance's row leaves the
  provider's listing within about an hour: escalate to `{escalation_owner}` at once with the source that holds the
  warm-up. The row reads `ReplacementHeld`: step 1. `ReplacementExhausted`:
  [an exhausted generation](#an-exhausted-generation). The row leaves `Replacing` with the record at its former
  generation: the evidence has gone and no mark stands, or the record has moved past the mark. Read `complete.instances`:
  false, the tick had no whole listing, so stay in this step and read the next document. True: take the shard to
  [step I1 of RB-blocker](RB-blocker.md#step-i1-read-the-owners-instance), whose table gives the act for each state of
  the instance. The host of the created
  volume runs at another instance than the attach event names, or the row stands past the timeout under any line of the
  table: escalate to `{escalation_owner}` with the row, both records, the created volume's record and `disks`. No line of
  this step is an act on a record: the receipt and the volume records are the loop's to write.
- **Retry or reconcile:** read the next document.
- **Rollback or roll-forward:** none.
- **Evidence:** each row with its `observed_at_us`, both records as first and last read, and the created volume's record.

### Step L2: List a disk that fits

- **Effect:** REVERSIBLE, TWO-PERSON-REQUIRED
- **Precondition:** a build whose gate is open; step L1 read `Replacing` with the blocker
  `NoEligibleHost` on the present document; and `{approver}`,
  not the requester, checked the size, the host and the disk's reading below.
- **Target proof:** at `Created`, the lines of two entries, as the evidence of the edit that took them out or changed
  them holds them ([RB-control-plane step 3](RB-control-plane.md#step-3-restart-a-stopped-service) keeps them). Hold each
  to the records: the created volume of the receipt's `phase:` line under the host of the first `event:` line of its
  record, where it has one, and the volume of the shard record's `active:` line under its `owner:`, both under its
  `reach:`. The created disk's `units` are its whole size, as the evidence of its bind or of its first listing states
  it. Where no evidence holds a line, where a line and a record differ, or where that size is below the layout's
  `units` plus 2, list nothing and escalate to `{escalation_owner}` with the row, the records and the list.
  At `Open` and `Issued`, three things, each read now.
  - The size. Take `units` of the `layout:` line of `kestrike-record 'replacement#<shard>'` or, with no receipt, of
    the active volume's record, and add 2. The step's own verdict holds the same number beside the units of the largest
    free listed disk, and no output of this tree prints it: read the largest from `disks`, over the entries whose
    `volume#<volume id>` prints `no item:`. One unit is 4,096 bytes, and a disk's units are its whole size. The disk also
    comes to no less than the `volume_bytes` that the owner process on the disk's own host is configured with, by
    [the edit rules](README.md#editing-the-directory-file).
  - The host. It is a host of this zone that the directory lists `active`, whose report is fresh and shows a free slot
    under `headroom.recovery` ([reading a host report](README.md#reading-a-host-report)), that no move of the deploy
    gate holds, and whose roles stand below `host_roles_max`. Its fencing bound follows the rule of
    [RB-retirement](RB-retirement.md#a-single-reach-shard). Where
    the largest free disk already has the units, the size is not the cause: each fitting disk stands on a host that fails
    one of these, the shard's own owner's host at its roles' cap among them, and a further disk on the same host changes
    nothing.
  - The disk. Its serial, from `/sys/class/nvme/<controller>/serial` on the host, its reading as blank by the fifth premise of
    [RB-activation step 2](RB-activation.md#step-2-the-gone-rules-settle-time-covers-every-detach-in-flight), and a
    volume ID that no record holds: `kestrike-record 'volume#<volume id>'` prints `no item:`.
- **Action:** at `Created`, bind nothing and list the two entries, each with its whole size, and every other entry that
  the same edit took out, by the edit that ends this
  Action. At `Open` and
  `Issued`, bind the disk on its host under that volume ID: `TBD - BLOCKS EXECUTION`. The tool is
  `kestrike-bind --volume <volume id> --kind <nvme|hdd> --serial <serial>`, and
  [RB-bind-volume](RB-bind-volume.md), which excludes these two kinds, holds no step for it. Then add one entry to
  `disks` with the `host`, the `volume`, the `reach` that the shard record prints and the disk's `units`, `version`
  raised by one and nothing else changed, as [editing the directory file](README.md#editing-the-directory-file) states.
- **Expected invariant:** the next document reads the new `directory_version`. In a build whose gate is open the row then
  drops the blocker, and once no hold reads true its `phase` goes on to `Created` with the disk in `volume`: go back to
  step L1.
- **Timeout:** one tick for the version, two more for the row.
- **Deviation:** `check` or `install` refuses the file: that section's rules. The row keeps `NoEligibleHost` at the new
  version: read the size and the host again, and where both hold escalate to `{escalation_owner}` with the row, the entry
  and the readings. No disk or no host of the zone fits: escalate to `{escalation_owner}` with the size and the hosts.
- **Retry or reconcile:** read `volume#<volume id>` ahead of any second edit: a record that names a shard shows that the
  loop took the disk.
- **Rollback or roll-forward:** where this run added a wrong entry, a later edit of the same run takes that entry out
  while `volume#<volume id>` still prints `no item:`, with the place of that read proved
  ([reading a store record](README.md#reading-a-store-record)): every table but the zone's own prints the same for a disk
  that the loop took. Every other entry stays until its volume record reads retired, as
  the edit rules state.
- **Evidence:** both persons, the size with its source, the disk's reading and serial, both directory versions and the
  row behind the edit.

## An exhausted generation

`replacement-exhausted` (page, from the recovery guide): a shard at the last generation a replacement can activate
has lost its disk (`ShardState::ReplacementExhausted`, `Decision::Hold(None)` in `failover/loss.rs`). Its active
volume reads lost, or, for a shard of single reach, one of the two forms of evidence that
[RB-retirement](RB-retirement.md#a-single-reach-shard) names holds while no volume
counts lost, and `volume-lost` then does not fire beside the page: its tenure's bound instance reads terminated, or
its owner, on a host that reads `Live`, is parked and refused on a device that is not the recorded one. Where the
volume and the instance both read sound, read the owner's entry for the shard in the report of its host:
`entries.phase` parked, `entries.ended` `refused` and `entries.metadata` `other-device` or, under a committed
label, `blank-device`
([RB-route-recovery](RB-route-recovery.md#an-owner-entry-that-reads-entriesmetadata-other-device-or-blank-device)). No
replacement can follow, and `ReconcileError::Exhausted` asks an operator to diagnose the shard.

### Step X1: Confirm the generation

- **Effect:** READ-ONLY
- **Precondition:** a shard row reads `ReplacementExhausted`. Where `part.blockers["replacement-exhausted"]`
  counts above 0 and no row reads so, take the shard from an earlier or later document whose row does: the count
  keeps a shard whose volume is lost through each tick that counts its volume lost and decides no loss, and that
  tick's row reads another state, and a tick that leaves a counted shard's record unread prints its row
  `Unobserved`. A shard of single reach that reads so on the evidence of its tenure while no volume is lost, a
  terminated bound instance or a parked and refused owner, keeps the
  row itself through a tick that leaves that evidence unjudged.
- **Target proof:** the shard record's generation `g` ([reading a store record](README.md#reading-a-store-record)).
- **Action:** read the record and compare `g` with `2^32 - 2`, the last generation a replacement can activate
  (`decide` in `failover/loss.rs` names a replacement at `g + 1` only below `2^32 - 1`). Take the generation from
  the record: the row's `target` in `status.json` is the census slot's and reads `null` for a shard with no slot,
  which an exhausted shard can be. `kestrike-record 'shard#<shard>'` prints `g` in its `generation:` line, and
  only that read confirms `g`. The zone's gauge `zones.budgets.generation` reads at `part.budgets.generation` of
  `status.json` ([reading the reconciler status](README.md#reading-the-reconciler-status)), and it is the highest generation over the shards the tick read, capped at
  `2^32 - 2` (`shard` and `finish` in `failover/report/status/build.rs`): it names no shard. A gauge below `2^32 - 2` on the row's tick refutes the row (the Deviation), and a gauge at `2^32 - 2`
  shows that some shard the tick read stands there, which is this shard only in a zone of one shard. Where the
  record cannot be read or decoded, this step confirms nothing beyond the row: record the row and the lines the
  read printed, the `ver:` and `val:` lines among them where the commands printed them, mark the generation not
  confirmed, and go to step X2's escalation.
- **Expected invariant:** the record's `g` is `2^32 - 2` or above; the volume stays recorded active; nothing is
  provisioned.
- **Timeout:** none.
- **Deviation:** the record's `g` is below `2^32 - 2`, or the gauge of the row's document reads below it: the
  row and the read disagree. Read the next status; if the row still reads `ReplacementExhausted`, escalate to
  `{escalation_owner}` with the row and the record or the gauge.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** the record's `ver` and its decode; where the record cannot be read or decoded, the row and the
  lines the read printed, with the generation marked not confirmed; for the Deviation, the row and the record or the gauge with the tick it was
  sealed on.

### Step X2: Exit of an exhausted shard

- **Effect:** `TBD - BLOCKS EXECUTION`
- **Precondition:** step X1, with the generation confirmed or marked not confirmed.
- **Target proof:** the shard and its generation.
- **Action:** `TBD - BLOCKS EXECUTION`: no code or owner ruling names an exit for a shard at its last generation.
  Escalate to `{escalation_owner}`.
- **Expected invariant:** nothing is provisioned.
- **Timeout:** none.
- **Deviation:** none.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** the escalation record.

## A created receipt past its window

`replacement-created-past-window` (ticket): the sealed statuses of one writer host and zone counted a created
replacement receipt, `zones.receipts.created` above zero, on 94 evaluated statuses in a row. The row's
series is the writer host and the zone, and it names no receipt: one receipt can make the run, and so can
several that follow one another (below). The window counts statuses and no time:
94 statuses span 93 intervals, 930 s at the default tick of 10 s (`tick_us`), a tick can overrun and a status can
be skipped. It is a working value and an assumed one, taken from the loop's own bounds at the default times: the
ticks that the loss stage's bound holds, 90 (three times `detach_settle_us` by `tick_us`), plus the loss run's
count, 2 (`loss_ticks`), plus one tick for the clock's two readings, plus one. It exceeds what one isolated
attempt adds to a run that starts from a clear counter on a clean schedule: the ticks come on time, the run of
healthy readings of the active volume breaks on no more than the tick of the bound, and the actuation that
withdraws succeeds. On that schedule a running loop counts the attempt's receipt on 90 statuses, or on 92 where
the healthy run breaks, and the row stays silent on both. A firing is no diagnosis of a restart and no promise
that the zone is silent otherwise: each reading of the active volume that is not available on a complete view
starts the run of healthy readings again (`Healthy::read` in `failover/zone_loop/replace.rs`), a withdrawal
whose actuation fails can be delayed, and another shard's receipt can supply the statuses ahead of an attempt's
own, so a running loop can count a receipt on the 94th status and raise the ticket ahead of its own withdrawal.
A zone that sets `tick_us`,
`detach_settle_us` or `loss_ticks` restates the window as the stage's ticks plus the loss run plus two. A status
under the warm-up hold, the zone host hold or the operator hold is held and
moves the run neither way, and so is a status that counts none while `zones.flags.store` reads false. A status
that counts a receipt is evaluated whatever that flag reads, and a status that read the store and counts none
ends the run. The issued count has a row of its own: `replacement-issued` reads `zones.receipts.issued` over a
window of its own and names the recovery guide, whose row holds its read
([RB-route-recovery](RB-route-recovery.md)).

A running loop ends such an attempt by itself. Where one loop process has read an unheld receipt that a volume's
loss opened, of a shard of shared reach, at `Created` for the loss stage's bound, three times `detach_settle_us`
(900 s at the default), and the shard's active volume read available on a complete view on each of the last
`loss_ticks` ticks, the receipt's step withdraws the attempt: it retires the created volume and opens the next
attempt (`withdraws` in `failover/zone_loop/replace.rs`). An open receipt over a volume that reads no loss holds
none of the zone's `replacements_inflight_max` units (`fn replacements` in `failover/zone_loop/plan.rs`), so
another shard's replacement starts. The stage is the loop's memory: a loop that started anew begins the interval
at its first survey of the receipt (FENCE-STAGE, same file as `withdraws`), and under its warm-up hold the plan
takes no step. So a receipt can outlast its loop: where the reconciler starts anew more often
than once in the stage's bound, no run withdraws the attempt and none raises the fence's alarm for it, and the
count that each status carries is the one signal. Inside one run a receipt stands past the bound where the
withdrawal's premise fails: the active volume reads impaired, lost or no status value, or the view is incomplete;
the shard record names another spare than the created volume (`unnamed` in `failover/zone_loop/replace.rs`); the
shard's row reads `RetirementRequested`, which gets no replace step (`assess` and `fn replacements` in
`failover/zone_loop/plan.rs`); the receipt's `cause:` line names a lost owner and no lost volume, whose exit ends
by its own steps (`ShardRecords::exit` in `failover/zone_loop/observe.rs`); or the shard record states single
reach, which has no loss stage (`staged` in `failover/zone_loop/replace.rs`). On this tree no production path
writes a receipt or withdraws an attempt: the loop's actuation is behind `StandbyGate`, and the reconciler service
runs the survey alone (step 2's Deviation). There the warm-up hold stays on for a run whose every admitted
directory listed a host in the zone ([RB-route-control-plane](RB-route-control-plane.md)), and the row holds each
status under it.

A firing shows one unheld receipt or more at `Created`, of a later generation than its shard record, on each of
those statuses (`Builder::shard` in `failover/report/status/build.rs`). It shows no receipt's identity, no
continuous time, no replacement unit in use and no second loss. The count is not one persisting receipt in five
cases: under `replacements_inflight_max` above 1, where `fn replacements` gives several receipts a unit at once;
behind an operator's release, which leaves a released receipt in flight beside another, above that bound
(`Reconciler::release_hold` in `failover/reconcile.rs`); beside a created receipt whose volume's row of the zone
listing refuses its layout, which holds no unit (`listed_layout` in `failover/zone_loop/plan.rs`); beside a receipt
that stands above a shard record of single reach, which the status counts at every reach and which `drive` in
`failover/zone_loop/succession.rs` runs only where its `judged:` line reads as the record does; and across a
status that the row held with the store unread, or one the monitor did not receive, either of which joins the
runs of two receipts: the row's `guard` in `failover/report/alarms.json` holds the first, and the second is no
part of the run, which holds the statuses the evaluator accepted. A persisting receipt fires nothing, or nothing
new, in five cases: where a
correlated hold keeps it, since the status counts a held receipt under `held` alone (`Builder::shard`), so that
its row is `replacement-held` and its procedure step 1; where each status of its stay stands under one of the
three holds, which the row's `guard` holds: a hold pauses the row and does not stop every write of a receipt,
since under the zone host hold and the operator hold the loop still writes the start of a held receipt and the
latch of a due hold for a shard of shared reach and advances no other replacement there (`fn replacements`),
and for a shard record of single reach it still claims a replacement and runs none (`succession` in
`failover/zone_loop/plan.rs`): a new claim writes the receipt at `Open` with its `judged:` line, and a claim over
the receipt of the same request can mark it again or latch its hold and otherwise returns it as it stands, with
its phase kept in each case (`Reconciler::claim` in `failover/reconcile.rs`), so that a receipt can read held at
`Created` behind a tick under such a hold, and an unchanged `ver:` does not show that no claim ran; where a
receipt that no step
advances, as one
behind a retirement request or one whose listing stops it over a volume that reads lost, already keeps the run
past the window, so that the row stands fired and a later receipt of another shard that stays created raises
nothing; where the receipt read `Issued` on fewer statuses than the
window of `replacement-issued` and `Created` on fewer than this row's, since `Builder::shard` counts it under one
phase a status; and where the directory no longer lists its shard, since the status counts the receipts of the
shards it lists: that shard adds none to the count from then on. That takes the shard's contribution away and
ends no run by itself: a run ends on a status that counts none, that the monitor accepted, under none of the
three holds and with `zones.flags.store` true.

The row can fire beside a page in one run of the loop. Where one loop process has read the created receipt
through the loss stage's bound and does not withdraw it, a wait of the receipt's step can raise the fence's
alarm from then on (`stage_bound`, FENCE-STAGE). Not every wait does: a wait under a hold, a settling wait on a
tick that holds the shard's fence inside its own bound and a wait whose read shows that the stage ended keep
their own verdict, and a shard whose row reads `RetirementRequested` gets no replace step. `fence-overdue` reads
the zone's count of such alarms as they begin (`zones.events.begun.fence`), which names no shard, so one page
can stand for several shards, and at the defaults it can come on about the same status as this row.
[RB-retirement step F1](RB-retirement.md#step-f1-find-what-stops-the-fence) is that page's procedure: it reads
every shard of the zone and finds what stops the fence. Step W1 waits for no such page and takes none for the
shard of a receipt that it names. The page's bound is the loop's memory, so a loop that restarted pages late or
not at all; the row reads the count that each status carries, and step W1 names the receipts that can stand in
that count.

### Step W1: Name the receipts the count holds

- **Effect:** READ-ONLY
- **Precondition:** `replacement-created-past-window` fired for a writer host and a zone.
- **Target proof:** the reconciler host and the zone of the alarm's series. Read `status.json` on that host
  ([reading the reconciler status](README.md#reading-the-reconciler-status)) and take from one document its
  `format`, `status_schema`, `run.invocation`, `zone`, `tick` and `observed_at_us`, its `complete.store`, its
  `holds`, its `part.flags`, its `part.receipts` and its `shards`. The counts and the rows pair only by one
  document's `tick` and `observed_at_us`: a second read can meet the next tick's document. The document is the
  host's latest local diagnostic and no input of the firing. The row fired on sealed statuses that the monitor
  accepted; a tick whose seal failed still writes the document, and the word `sealed`, which prints a part whose
  tag verifies, needs a sudo rule of its own that the read role's one rule does not give and that this step does
  not ask for. So keep what the ticket carries of the firing, its series and its time, apart from every document
  that this step reads, and where the sealed status of the firing is not at hand, record that it was not read
  and put no document in its place. Record with the document the writer and the zone of the run that wrote it,
  which the first line of that run prints in the unit's journal as `zone=<zone> name=<name> writer=<n>`: the
  document holds no member for the writer, and the alarm's series is that writer and zone. Where the shared read
  finds no proof that the run that is up has published, it reads no document: the step records what the ticket
  carries and the unit's journal, and no field of a file that an earlier run left.
- **Action:** record `part.receipts.created` and `part.receipts.held` with the document's `tick` and
  `status_schema`. A document below format 13 prints no `status_schema`: read the schema of its run as
  [the reconciler guide](../../agents/reconciler.md#the-sealed-statuss-schema) states, and where it stays unread,
  record it as unread. Under schema 11 or a later one the count leaves out a receipt that a correlated hold keeps,
  which counts under `held` alone; under an earlier schema or an unread one a held receipt at `Created` can stand in the
  count. The count takes the receipt of a shard that the document lists under `shards`, on a tick that read the
  shard's records, where the receipt's generation is above its shard record's (`Builder::shard` in
  `failover/report/status/build.rs`). A shard whose row reads `Unobserved` is one whose records the tick did not
  hold, by a read that failed or by a shard record that the store reports absent beside the shard's census slot
  (`unobserved` in `failover/zone_loop/plan.rs`), and the count of that document takes no receipt of it, at
  either reach. A row of `shards` whose `state` reads `Replacing` with `phase` `Created`
  names a counted receipt, and under schema 11 or a later one three kinds of counted receipt show in no such
  row: one behind a row that reads
  `RetirementRequested` (`assess` in `failover/zone_loop/plan.rs` returns the request ahead of the receipt), one
  over a shard record of single reach on a tick where `drive` in `failover/zone_loop/succession.rs` gives its row
  no `Replacing`, as it gives none without evidence of the shard's loss for a receipt whose `judged:`
  line does not read as that record does, and an unheld one over a shard record of shared reach whose active
  volume reads available with no flip awaited (`resumes` in `failover/zone_loop/plan.rs`), whatever cause the
  receipt names: `resumes` reads the reach, the hold, the active volume's health and the awaited flip, and no
  cause. Under an earlier schema or an unread one a held receipt at `Created` counts as well, and its row reads
  `ReplacementHeld` or shows as one of the three kinds.
  So read the receipt `replacement#<shard>` and the shard record `shard#<shard>` of each shard the document lists,
  as step 2 reads them ([reading a store record](README.md#reading-a-store-record)). Leave out a receipt whose
  `generation:` is at or below its shard record's, one whose `phase:` does not read `created` and, under schema 11
  or a later one, one whose `held:` line reads `true`: the count takes none of them. A shard whose receipt and
  whose shard record both answer `no item:` at its first read, each behind the shared read's proof of the table,
  holds no receipt to name and is no candidate; record both replies. The pair shows nothing more of the shard:
  its row reads `Initial` where the census holds no slot for it and `Unobserved` where it holds one (`plan` in
  `failover/zone_loop/plan.rs`), and a read of the store made now does not show what the survey of a tick read.
  Name each receipt that is left by its
  shard, its row's `state`, its `generation:`, its `attempt:`, its `phase:` with the volume, `held:`, `released:`
  and `cause:`, and its shard record's `reach:`, `generation:` and `active:`. Record with each read of an item the
  `table:`, `region:` and `instance:` lines that the shared read prints ahead of it, and its `ver:`. Hold the
  `namespace:` line of each receipt and each shard record to the `TableId` of that `instance:` line on every
  read, the first among them, as the Deviation's validation states it. Where the
  shard's row of the document reads `Replacing`, it prints a `phase` and, at `Created`, a `volume`: hold both
  against the receipt's `phase:` line as
  the store gives it, and record both. A row that prints another phase or another volume than the read names a
  receipt that the read does not account for, and goes by the Deviation's sentence on a difference between the
  document and the reads, also where the numbers agree. Hold each row at `Created` against the store ahead of
  the comparison of the counts: the row's volume is the receipt's (`assess` in `failover/zone_loop/plan.rs` and
  `row` in `failover/zone_loop/succession.rs`), so `no item:` for that shard's receipt, behind the shared read's
  proof of the table, is a receipt that the document names and the store lacks, which the Deviation escalates,
  and a receipt of such a row that reads `held: true` goes by its hold, step 1. A row at `Replacing` with `phase`
  `Open` asks for no receipt: `assess` gives it to a loss that holds none yet. Mark a named receipt whose shard's
  row reads `Unobserved` as not counted on that document: it stays named, it stands outside the comparison of the
  count with the receipts named, and the Deviation takes its row from a later document. A named
  receipt is a candidate for the count and no proof of it: the document and
  the reads of the items are not one snapshot, so a receipt can enter or leave the count between them. Read each
  named receipt and its shard record a second time once the row's window
  of ticks has passed behind the first read, 940 s at the default tick: that is the due time, and the reads of the
  store that are due are made then, whatever a document shows. The later document is one that the service
  published at or behind the due time: it differs, in its `tick` or its `observed_at_us`, from the file that
  stands at the due time, and comes inside the Timeout of it. A document's `observed_at_us` is the survey's
  sample of the wall clock and proves no publication, so no document is later by that member alone. A document
  that differs from the first and was published ahead of the due time is no later observation.
  Read that later document as the first: record its counts, and where it counts one or more, name by the same
  reads each receipt that can stand in its count. Where it counts none, it names no new receipt, and each second
  read that is due and each end of a named receipt stand all the same. A receipt is one request, which is the
  namespace, the shard and the `generation:`, at one `attempt:`, and a receipt that the first pass named goes
  by its two reads. One whose request or attempt the first pass did not name, also where it carries an attempt's
  number again under a later generation, is a receipt that this step has not read across
  a window: read it and its shard record a second time one window behind their first read, with a third
  document, and make that further pass once. Where the third document counts one or more as well, escalate to
  `{escalation_owner}` with the three documents and every receipt and shard record read, naming each receipt that
  can stand in its count and, for each, whether it had its second read or was first seen on that document: the
  zone's count stands past this step, which makes no fourth read of a document's receipts. That limit goes ahead
  of the Deviation's further naming where a count and its names differ. A receipt whose attempt ended or whose
  replacement completed is one receipt out of the count and no
  end of the zone's count: that end is a document that counts none, as the Deviation reads one.
- **Expected invariant:** the step writes nothing. Each named receipt is recorded with its shard record as both
  reads gave them, or with the read that failed. The step ends in one of four ways and no other: on a document
  that counts none, recorded as the observation; with each receipt that can stand in the count of the last
  document it read at one of the entries of the Deviation's dispatch, beside the step or the escalation that
  takes it; in the escalation at the limit of its passes, where the third document still counts one or more,
  with that document and the reads obtained so far, each candidate named as read twice or as first seen on that
  document; or in an escalation of a pair of reads that the dispatch does not name or of a count or a document
  that stays unread.
- **Timeout:** the row's window of ticks between the two reads, 94 ticks, 940 s at the default tick of 10 s
  (`tick_us`); for every wait of this step for a further document, the window of the alarm row `status-absent`,
  60 s, counted from the read of the last document, from the step's entry for the first document, or, for the
  later document of a second read, from the end of those 940 s; two further documents for a document that prints
  no `part`, for one that counts none beside `part.flags.store` false and for a shard whose row reads
  `Unobserved`, or `Initial` behind it; and one further pass of the same bounds
  for a receipt that the later document counts and the first pass did not name.
- **Deviation:** the document prints no `part`, or `part` reads `null`: the counts are unread; take the next
  tick's document, as the shared read states, and where two further documents in a row print none, record the
  counts as unread and escalate to `{escalation_owner}` with each document's `format`. `part.receipts.created`
  reads 0 beside `part.flags.store` true: on that tick no shard the document lists holds an unheld receipt at
  `Created` above its shard record; record the document as the observation. A first zero ends the step only on
  a document whose publication is proved behind the firing, for the ticket's writer and zone. The file that
  stands at the step's entry is not such a document: the shared read proves that the run that is up has
  published, and not that the file is the firing tick's or a later one's. So that file is the baseline: take a
  document that differs from it in its `tick` or its `observed_at_us`, inside the Timeout of the step's entry,
  from a run whose first journal line names the ticket's writer and zone, and end the step on that document's
  zero. Where none comes inside the Timeout, the first observation is unread and the sentence below on a wait
  that ends at the Timeout takes it. On a later document the zero ends the naming of new receipts alone: each
  second read that is due is
  made, and each named receipt keeps its end, as one that a hold latched between the reads, which that document
  counts under `held` and which goes to step 1. The observation is the
  document's own and shows no status that the monitor accepted. Where `part.flags["warm-up"]`,
  `part.flags["zone-host"]` or `part.flags.operator` reads true beside it, the row holds the status of that tick:
  the evaluator's state stays as it stood ahead of that status, fired or cleared by an earlier status that the
  monitor accepted, which the document does not show; record the flag with the observation. It reads 0 beside
  `part.flags.store` false, which can stand beside `complete.store` true (`Builder::finish` in
  `failover/report/status/build.rs`): the row holds such a status, and the count takes no receipt of a shard that
  the tick did not read, so take the next document, and the one behind it where the next gives no end. A document
  that counts one or more is the Action's document, whatever its `part.flags.store` reads, since the count takes
  the receipts of the shards that its tick read: start again from its counts. One that counts none beside
  `part.flags.store` true is the observation above. Where the two further documents give neither, each counting
  none beside false or printing no `part`, record the count as unread and escalate to `{escalation_owner}` with
  each document's `complete` and `part.flags`.
  For every wait of this step for a further document, a document that differs from the last one read in its
  `tick` or its `observed_at_us` is a new document: a restarted service counts its ticks from 1, so the new `tick`
  can be the lower one. The file read twice with the same pair is one document and no two ticks, and elapsed time
  counts no status: 940 s behind a read show no 94 statuses that the monitor accepted. A document that was
  published ahead of a second read's due time is no later observation, however it differs from the first. A wait
  ends at the Timeout:
  where no new document has come by then, keep the last document's `format`, `zone`, `tick` and `observed_at_us`,
  record the later observation as unread, make each second read that is due of a receipt and its shard record,
  which are reads of the store, and escalate to `{escalation_owner}` with that record and every read; the step
  ends there. Where no first document comes inside the Timeout of the step's entry, there is no last document:
  record what the ticket carries and the unit's journal, and escalate with those.
  A named receipt's shard reads `Unobserved` in the document, at either reach: the tick held no records of the
  shard, its count took no receipt of it, and the receipt stands outside the comparison that follows. Take the
  shard's row from the next document, and from the one behind it where the next reads `Unobserved` or `Initial`.
  A row that reads `Initial` proves nothing either way of what the survey read: the plan prints it for a shard
  with no record and no census slot, and for a record whose `attempts:` line reads 0 (`plan` and `assess` in
  `failover/zone_loop/plan.rs`). A row of any other state shows a survey that held the shard's records, and the
  receipt goes on as the other named receipts do. Where the next document lists the shard no longer, record it
  as unlisted: the count takes the receipts of the shards that a document lists, and the wait for its row ends
  there. Where both further rows read `Unobserved` or `Initial`, the step names no end for the shard: escalate
  to `{escalation_owner}` with the three rows and the reads of the receipt and of the shard record.
  The receipts named, without those marked as not counted, number more or fewer than the document's count, or a
  row of the document prints another phase or another volume than the store's read of its receipt: a
  receipt can move between the document and the reads, and a read of the store now shows nothing of the
  document's tick; take a later document and name again from its counts, once in the step and never past its
  third document, and where a difference
  stands there too, escalate to `{escalation_owner}` with both documents and every receipt read. `no item:` for
  a receipt at the naming of a document's receipts, of a shard whose row names no created volume: that shard
  holds none at this read and adds none to the
  receipts named, which does not show that it
  held none at the document's tick; record it. `no item:` for the receipt of a shard whose row reads `Replacing`
  with `phase` `Created` and a volume, behind the shared read's proof of the table: the document names a receipt
  that the store lacks. Escalate to `{escalation_owner}` with the document and the reply, ahead of the comparison
  of the counts and also where they agree.
  No step of this procedure ends, abandons or releases an unheld receipt, and the release of a held one
  stays step 4's. A shard's first read gives one of three replies that the step takes on: both items with their
  fields, which the Action names or leaves out by their lines; `no item:` for the receipt beside a shard record
  that prints its fields, a shard that holds no receipt at this read, which is an end only where its row names
  no created volume; and `no item:` for both, each behind the
  shared read's proof of the table, the absent pair of the Action, which is no candidate and no fault. Every
  other first reply is no end that the step names: a reply
  that ends with neither the item's fields nor `no item:` is a read that failed and leaves that shard unread,
  `no item:` for the shard record beside a receipt that prints its fields is a receipt without its shard, and an
  item whose `namespace:` line is not the `TableId` of its `instance:` line is a value of another store.
  Escalate each to `{escalation_owner}` with the replies.
  A named receipt and its shard record are validated once, ahead of the dispatch below and of every handoff.
  Each check is the code's own and holds across any number of writes, since two reads a window apart are not
  two writes in a row. A receipt that fails one has no end in the dispatch but its last entry.
  - *The place.* Both reads name the same key, print the same `table:`, `region:` and `instance:` lines, and
    the journal names one writer for the runs of both documents: the shared read holds the `TableId` to the run
    that is up at that read, so two reads can name two tables.
  - *The namespace.* On each read the `namespace:` line of the receipt and of the shard record reads the
    `TableId` of that read's `instance:` line, digit for digit without its hyphens. The decoder holds a value to
    the shard of its key and to no namespace, and the store client withdraws on a value of another store
    instance (NAMESPACE in `storage/store/client.rs`).
  - *The version.* Neither item's later `ver:` is below its earlier one, or equals it beside a decoded field
    that differs: the store commits each write of an item at the next version.
  - *The generation.* Neither item names a lower `generation:` than at first, and on each read the receipt's
    `generation:` is at most one above that of the shard record read behind it: a request is for the record's
    next generation (`next` in `failover/loss.rs`), and step 2 stops on a wider gap.
  - *What a receipt keeps* (`Receipt::succeeds` in `failover/loss.rs`). Inside one generation its `layout:` line
    reads the same, its `attempt:` is not lower, `released: true` does not read `false` again under the same
    `cause:`, and `held: true` reads `false` again only beside `released: true`. Inside one attempt that read
    `created`, the phase, the volume and the `cause:` line read the same. A later replacement's receipt starts
    at attempt 1 (`start` and `Reconciler::claim` in `failover/reconcile.rs`), so attempts are compared inside
    one request alone.
  A pair that passes is dispatched once, by the first entry of this list that it meets. The list is closed: the
  first four entries say what became of the receipt that the first read named, each by the write of the code that
  it mirrors, and the last takes every other pair. A receipt reads as at first where its `generation:`, its
  `attempt:` and its `phase:` with the volume read the same. A receipt of another request or another attempt
  than the first read's is another receipt, and the entry that names the first one's end does not route it:
  where it reads `held: true`, step 1 takes its shard; where it reads `created` and unheld and the later
  document counts it, it takes the Action's further pass; and it has no other end in this step.
  - **The replacement completed.** The shard record reads the generation that the receipt read at first, with
    the volume that it read as created in the `active:` line, beside a receipt that reads as at first or is of
    the next generation. That is the flip's own write: it commits the shard record at the request's generation
    with the created volume active, and only over a receipt at that request, attempt and volume (`fenced_flip`
    in `failover/reconcile.rs`). It changes no decoded field of the receipt, whose `ver:` can rise all the same.
    Record both reads as the observation of a replacement that completed.
  - **Another volume, or a later generation.** The shard record reads that generation beside another volume in
    its `active:` line, or reads above it: the receipt of the first read stands in no count from then on, and
    the reads do not show that its volume became active. Another spare can win the flip while the receipt keeps
    its volume (SUPERSEDED-RECEIPT in `failover/zone_loop/replace.rs`), and a record of a later generation names
    that generation's volume alone. Record what the two reads prove, the receipt's lines and the record's
    `generation:` and `active:` lines, and nothing of a completed replacement. The start of the shard's next
    replacement reads the receipt that stands at the replacement key then (`prior` in
    `failover/reconcile.rs`): while that receipt still records the created volume, the shard record names the
    volume in no role and the volume's record reads short of retired, the start is refused as a conflict and
    sends no create; where it records another volume, the first volume's state stops no start by that rule. So
    read the shard record's `spare:` line beside its `active:` line and the created volume's
    own record, `volume#<volume id>`, by the shared read, and record whether the second read of the receipt
    still records the volume, whether the shard record names it in either role and what state the volume's
    record reads. Then escalate to `{escalation_owner}` with both reads of the receipt and of the shard record
    and the volume's record, or with the read that failed. The step retires nothing and hands no volume to a
    step that retires: that act is [RB-volume-unnamed](RB-volume-unnamed.md)'s, under its own entry and
    approvals. Wait for no alarm of the volume and for no other.
  - **The attempt ended.** The shard record reads below the generation that the receipt read at first, and the
    receipt reads that generation at a higher `attempt:`. That is the withdrawal's own write: a running loop
    that withdraws an attempt writes the next attempt in the receipt's place, at `open` (`next_attempt` in
    `failover/reconcile.rs`). Record both reads as the observation of an attempt that ended. The receipt that
    now stands is another attempt's: it can open held, and it goes as the sentence ahead of this list says.
  - **The receipt stands.** The shard record reads below that generation, and the receipt reads as at first: no
    write ended the attempt between the reads. Where both documents print `run.invocation` and the two differ,
    record that the service started anew between the two publications, and read
    [RB-control-plane](RB-control-plane.md); that dates no restart between the two reads of the store, since
    the invocation names the process that wrote a document and the unit's journal alone brackets a read. The
    receipt goes one way, by the first of these that holds:
    - it reads `held: true`: its hold is this runbook's standing procedure, so step 1 takes its shard;
    - its shard's row of the later document reads `RetirementRequested`: the request is
      [RB-retirement](RB-retirement.md)'s to serve, as step 5's Deviation states, and its escalation names the
      receipt;
    - that row reads `Unobserved`: it goes as the sentences above on such a row say;
    - its shard record is of single reach, and the row reads `Replacing`: watch it by
      [step L1](#step-l1-watch-the-replacement-on-a-listed-disk); `ReplacementHeld`: open step 1 for its shard;
      `ReplacementExhausted`: go to [an exhausted generation](#an-exhausted-generation);
    - its shard record is of single reach, and the row reads any other state: `drive` in
      `failover/zone_loop/succession.rs` ran no replacement for the receipt on that tick. It runs one only by an
      unheld receipt whose generation is one above the record's and whose `judged:` line reads as the record
      does, by the comparison of step 2, over a record in a format the build writes (`marks` in
      `failover/reconcile.rs`), and it claims one anew only on a tick that holds the evidence of the shard's
      loss; that tick gave neither. Step L1, whose Precondition is a row that reads `Replacing`, does not take
      it. Escalate to `{escalation_owner}` with both documents, the row's `state` on each, and both reads of
      the receipt and of the shard record, naming the receipt's `generation:` and `judged:` lines beside the
      record's `generation:`, `owner:`, `attempts:` and `label:` lines;
    - its shard record is of shared reach: go by the receipt's `cause:` line. `cause: loss`: read the three
      holds, the loss and the created volume as step 5's Deviation reads a row that stays at `Created` past
      `{replacement_wait}`, and escalate to `{escalation_owner}` with both documents, each named receipt with
      its shard record and the `describe-volumes` reply. `cause: owner-lost-unfenced` with its owner, attempts
      and run: the replacement is the exit of a lost owner, which the loop judges by the shard record's owner
      and standby and by coverage page 0 (`ShardRecords::exit` in `failover/zone_loop/observe.rs`), so a reading
      of the volumes does not show what stops it. Read the receipt against the shard record and page 0 as
      [RB-route-ownership step U3](RB-route-ownership.md#step-u3-read-the-cause-of-a-candidates-receipts) reads
      a receipt of that cause, which changes nothing, and escalate to `{escalation_owner}` with both documents,
      both reads and that reading, or with the reads it lacks named as unread. A receipt that prints no `cause:`
      line, or another word in it: escalate to `{escalation_owner}` with both documents and both reads, and
      judge nothing by the volume.
  - **Every other pair.** Every pair of reads that this step does not name ends in the escalation with both
    replies, and the step does not close on it. Such a pair fails a check above or meets no entry of this
    list: `no item:` where the first read showed an item; a `namespace:` line that is not the table's; an equal
    `ver:` beside a changed field, as a receipt that reads attempt 2 at `created` and then attempt 3 at `open`
    under one `ver:`; a lower `ver:`; a lower `generation:`, also where the shard record by then names the
    first read's volume as active; a receipt two generations above the shard record read behind it; inside one
    generation, another `layout:` line, a lower `attempt:`, or `released: true` and then `released: false` under
    one `cause:`; inside one attempt, `created` with another volume, or `open` or `issued` behind `created`; a
    higher `attempt:` beside a shard record that reached the receipt's generation. It shows no attempt that
    ended and no replacement that completed. Report what the replies hold and no more: a reply that failed is
    an observation that stays unread and leaves the attempt's outcome unknown, and a receipt went back only
    where two replies compare and the later one reads lower. Escalate to `{escalation_owner}` with both replies
    whole.
- **Retry or reconcile:** none beyond the second read and the one further pass that the Action gives a receipt
  of the later document.
- **Rollback or roll-forward:** none.
- **Evidence:** what the ticket carries of the firing, kept apart from the documents; each document's `format`,
  `status_schema`, `run.invocation`, `zone`, `tick`, `observed_at_us`, `complete.store`, `holds`, `part.flags` and
  `part.receipts`, as the host's latest local diagnostic of its tick; where the sealed status of the firing was
  not read, that it was not; each receipt and shard record read with its `ver`; and the escalation record or the
  recorded observation.
