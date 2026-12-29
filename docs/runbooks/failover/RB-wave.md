# RB-wave: deploy wave start, halt, hold and resume

| Row | Content |
| --- | --- |
| Owner | `{runbook_owner}` |
| Revision | 235 |
| Status | DRAFT |
| Outcome | The wave restarts its zone and color's hosts that own a shard in place under the deploy gate and reads `Done`, or it stands halted or held with no further admission, where an admitted action is released only on its evidence or by an approved `Abandon` (step 7) and an action with neither stands unreleased; or before any send step 1 cannot verify the release against its format comparison record, or a planned rollback's release against its own, or cannot read one of its two lists, or gets a verdict from no run of a comparison, or its list of the builds that ran against `{store_table}` shows a build that declares writes of volume format 4 while volume format 4 lies outside the target's declared volume read range, or a build that declares writes of shard record format 4 while shard record format 4 lies outside the target's declared shard record read range, or step 1 reads a shard record stored in a format that lies outside that range, or either of its lists shows a build that declares writes of shard record format 5, 6 or 7 while the target's declared row for the shard record reads below 7, or its list of the builds that attached a device of the zone shows a possible writer of recovery block version `0x8005`, an entry whose kind reads unknown among them, while `0x8005` lies outside the target's declared recovery block read range, or that list shows a build that declares writes of a record header or clock contract version outside the target's declared read range of that family, or a retained shard record is stored in a format that lies outside the target's declared shard record read range, or in a format that lies outside its declared shard record write range while `{approver}` has accepted no park list that holds the record's shard, or a shard record's format cannot be read, or a stored replacement receipt's format lies outside the receipt read range of the target or of a reconciler of the zone or cannot be read, or, while a stored shard record states single reach, the target, a planned rollback's artifact or a build that a host of the zone runs or can start is not shown to carry the single-reach window rule, or the record of an active volume names no shard while `{approver}` has accepted no list that holds the volume, or cannot be read, and the procedure ends there with the current artifact in place and no start sent; or a check in step 2 or on its return to step 1 stops the pending send, and the procedure ends there with that send not made; or the stop at a rebuild of unresolved result withholds a send and takes step 3's rebuild rule, and the procedure goes on from the step it left behind a recorded successful rebuild, or ends at that rule's escalation with the send not made; where a wave of the release is installed, or a `Start` or a `Rollback` of the release sent earlier has no decision read and can still install one, the procedure ends only once that wave is stopped: [RB-emergency-stop](RB-emergency-stop.md) step 1 stops its dispatch at the controller, the wave is escalated as not stopped at the gate, which can admit and deliver its restarts, and the block of step 2's end holds, whatever state the wave reads and behind a readback of its suspension (`TBD - BLOCKS EXECUTION`) as well, to its one exit: RB-emergency-stop's step 2 reads the end of the authorization the gate holds, with the decision of every command sent before the dispatch stop read and the dispatch stop standing, and from that reading that runbook goes on from its abandons (step 2's end); or a check ahead of a host's move outside the gate in step 3 leaves that host not moved and puts the installed wave under the same dispatch stop, escalation and end (step 3); or a color reads `Done` while a host of it gained a shard behind that point and stays on its build, with the host and the shard recorded and escalated (step 3), or a host of it that owns no shard stays on its build past step 3's timeout, with its move recorded as withheld, the rollout as partial, and escalated (step 3); or a refused `HostMove` keeps a host that owns no shard on its build past step 3's bound for a refused move, or at once for a refusal that stands for the gate's life, with its move recorded as withheld with the refusal's reason, the rollout as partial, and escalated (step 3); or a `Start` for a later color waits for an escalation's answer past step 3's bound and the procedure ends with that color unsent, the rollout partial, and the host, the shard and the unanswered escalation recorded (step 3). For a host's crossing (step 9): the controller stands bound under the record of the build crossed to, with the services that step stopped still stopped; or the host is withheld with its record, its binding and its services as they were; or the step stopped between its items 3 and 6, with nothing released, the record in the directory, the services item 3 stopped still stopped, each mask item 5 set still set and the escalation named; or the step stopped behind its release, with the controller on `nvme`, or with its function gone from the host behind a release that printed the skip's line, no record in the directory and the escalation named. |
| Applies to / excludes | One wave: the shards whose owners are hosts of one zone and one deployment color. One host's crossing of a mappings format step (step 9), which no wave makes: the gate refuses a `Start` and a `Rollback` between two builds whose declared mappings formats do not meet, and the host crosses with its owner stopped. Excludes a rollback ([RB-rollback](RB-rollback.md)) and a stop now ([RB-emergency-stop](RB-emergency-stop.md)). |
| Entry conditions | A release with a format set for the target and every reported digest, a matching format comparison record from RB-activation step 11 showing every listed set matched its artifact, an authorization from the controller, the zone's deploy phase open, and no emergency stop of the zone waiting at its accounts ([RB-emergency-stop](RB-emergency-stop.md) step 4). A crossing by step 9 that is opened alone takes none of these: its Precondition states its own. |
| Global abort | A safety alarm pages in the zone (a page of the ownership, recovery, store or device routes), or a step would start a second wave in the zone. Where the controller's record holds no successful rebuild of the open deploy phase, a phase with no rebuild entry in the record included, or holds behind its last successful rebuild one that the gate refused or whose result the record does not hold, stop and go to the rebuild rule of step 3, but for the reads of step 5, which send nothing, move no host and go on: the controller sends no command and moves no host outside the gate until its record holds a successful rebuild, and it then enters the step it left again and checks that step's preconditions anew. Step 9 takes the Global abort of [RB-bind-volume](RB-bind-volume.md) at every item and, for a host that a zone's directory lists, the first sentence of this row ahead of its release; a host that no zone's directory lists takes the first alone. |
| Required access | `{state_dir}`; `{report_viewer}`; `{ec2_read_role}` and `{store_read_role}` (step 7's proofs); `{directory_file}`, which step 2's target proof and the verification read for each listed host's `color`. The controller's command path and its authentication, and the read of each command's decision, of the gate's unreleased actions with their targets (for the controller's action log), of the gate's host moves (`Gate::host_moves`), and of its kept owners and its whole handover (`Gate::kept`, `Gate::handover`), which the lost-reply rule, step 3, step 4, step 5, step 7 and step 8 need: `TBD - BLOCKS EXECUTION` (O-12). The read of the controller's record of the loop's calls, which step 3 reads for each open, rebuild, command, `ZoneLoop::actuate` and outcome, with the entries written ahead of a call and the results behind it, and its access: `TBD - BLOCKS EXECUTION`. The command that prints a release's listed format sets, which step 1 reads, and its access: `TBD - BLOCKS EXECUTION`. A build's declared format set, which step 1 reads: `kestrike-inspect format-set`, run from that build (RB-activation step 11); the access to each build's `kestrike-inspect` file, the read of the declared set of a build earlier than the word, and the read that binds a listed or reported build to the build whose `kestrike-inspect` printed a set: `TBD - BLOCKS EXECUTION`. Each other program of the build prints that set by its own word `format-set`, under the SHA-256 of its own file, which RB-activation step 11 names for each program with its start, started from the build's executable by a user who may read and execute that file, on a host that shows the kernel's process files at `/proc`, with no privilege and no other file; for a build whose program answers no such word, an owner build that is no lab build and an artifact built before the word among them: `TBD - BLOCKS EXECUTION`. The records that hold the list of the builds whose reconciler has run against `{store_table}` and the list of the builds that have attached a device of the zone, each with its kind (a product build, a `measure` build or a test build of the crate, a build from outside this repository with the driver it attaches through, or kind unknown), which step 1 reads, and their access: `TBD - BLOCKS EXECUTION`. The read of a stored shard record's format, which step 1's stop on a retained shard record's format needs, and its access: the item's read under `{store_read_role}` through `{store_read_profile}` and its decode by `kestrike-record 'shard#<shard>'`, whose `format:` line is the record's format ([reading a store record](README.md#reading-a-store-record)). The format comparison record and the deployment evidence from RB-activation step 11, and their access: `TBD - BLOCKS EXECUTION`. The read that shows whether a build carries the single-reach window rule, which step 1's stop on a build without it needs, and its access: `TBD - BLOCKS EXECUTION`. The act that suspends an installed wave's admissions and restart deliveries at the gate, with its readback, which the end of step 2 and of step 3 need for a wave they stop, and its access: `TBD - BLOCKS EXECUTION`. For step 9, the Required access of [RB-bind-volume](RB-bind-volume.md) on `{bind_host}`; the files of the build installed now; and the files of the other build, held where no unit and no path starts them until item 8, from which its `kestrike-bind --version` is run. Behind a crossing the earlier build's files are kept for the return. The decoder `kestrike-record`, for each store record that this runbook decodes: built from `main`'s head and put on `PATH` as [reading a store record](README.md#reading-a-store-record) states, on a host that holds the native SPDK install the crate links. A host with no such install runs a copy of that build where it holds the shared libraries that section names; on a host that lacks one the read stops, as that section states. |
| Decision authority | `{oncall}` starts; `{oncall}` requests and `{approver}` approves a resume, an abandon, the record of a shard's removal and a reopen of the deploy phase over a gate with no halt (step 3); `{oncall}` decides a host's crossing (step 9), and `{escalation_owner}` each host that step withholds. |
| Highest effect and overlays | IRREVERSIBLE, HIGH-BLAST-RADIUS, TWO-PERSON-REQUIRED (step 7, an abandon, step 3's rebuild behind a reopen over a latched halt that ends an action its log leaves out, and step 3's reopen over a gate with no halt, which replaces the gate); IRREVERSIBLE, TWO-PERSON-REQUIRED (step 8, the record of a shard's removal); the other mutating steps REVERSIBLE, HIGH-BLAST-RADIUS, and TWO-PERSON-REQUIRED for a resume (step 6); step 9 IRREVERSIBLE where the bind of RB-bind-volume step 3 is, and otherwise REVERSIBLE |
| Execution ownership | `{oncall}` executes through the controller; `{approver}` observes a resume, an abandon, the record of a shard's removal and a reopen over a gate with no halt; `{oncall}` executes step 9 on `{bind_host}`. |
| Verification | For the `Done` ending: `gate.state` reads `Done`, the variant name `status.json` prints (`fn document` in `crates/kestrike-reconciler/src/status.rs`), and every restarted host reports the target digest and serves, and each owner the wave restarted runs the target's executable at its new tenure: the read of that executable is `TBD - BLOCKS EXECUTION` (a host's report carries the digest of the process that seals it). `Done` shows that each restarted owner named a checkpoint at a tenure of its restart, and that the gate saw at most one end of an owner by a fault or a signal behind the release's restarts since the count last started at zero: it sees at most one end for each shard in one reading. It does not show that the owners stay up: an end behind the release's last `Done` halts nothing, and a build whose owners live longer than the wave took shows none ahead of it. So at this check, and an hour behind the last `Done`, read each restarted shard's record twice, some minutes apart ([reading a store record](README.md#reading-a-store-record)): compare its owner, its generation and its `attempts:`. Where one moved with no planned roll, takeover or handoff that explains it, the recorded tenure changed, and the wave goes no further until the cause is known: during an active color, first set the operator's zone hold by [RB-zone-hold](RB-zone-hold.md#step-1-set-or-clear-the-flag) step 1 and read `holds.operator` in a document, since behind the canary's checkpoint the gate admits another host of the color with no command. Read `entries.ended` of the owner's entry beside the record: an entry that reads `fault`, or an `owner-ended-fault` ticket since the wave's first restart, goes to [RB-blocker](RB-blocker.md#an-owner-that-ended-by-a-fault-or-a-signal). A released restart shows nothing of the shards that the restarted host stands by for: ahead of a restart the gate reads both sides of each pair (`Gate::check`), and behind it the host's own shard alone (`failover/rollout/grade.rs`), so a build that puts those owners out of service goes on through the whole first color. So set the same hold behind the canary's restart in every wave, as soon as the record reads the canary's new tenure and ahead of its first checkpoint, and end it only behind this read of each shard whose record's `standby:` line names the canary's host: a fresh report of the owner's host with an entry at the record's `(g, E)` that reads `entries.serving` `serving`, `entries.withheld` false and no `entries.refusal`, and a fresh report of the canary's host, by the target digest, with an entry of the shard's active volume that reads `entries.role` `standby` and `entries.phase` `standby`. Make the same read for each other host that the gate admitted ahead of the hold, and for every host that the color restarted ahead of the `Start` of the next color. Where one reads otherwise on two reports in a row, the wave goes no further: leave the hold set, bring that owner back first by [RB-shard-unserved](RB-shard-unserved.md), and return by [RB-rollback](RB-rollback.md). Two equal reads show the owner's tenure for that span alone. Count the hosts the wave restarted. A `Done` behind which the wave restarted no host is expected in two cases, and counts for no host in either: `{directory_file}` lists a host of the wave's color for `{zone_name}` and no such host owns a shard, or the color is a planned empty wave of step 2's Target proof. Where neither holds, read each owner's color in the file of each earlier wave's `directory_version` and the release's earlier restarts: an owner that an earlier wave of this release id restarted under another color takes no second restart (`Gate::verified`). Only where that read shows none did the `Start` name a color the zone lacks. Behind the `Done` of a release's last color, and of no earlier one, compare each host that the file lists for the zone and that owns a shard with the hosts the release's waves restarted: a host left out proves no missing color by itself, and step 2's Deviation tells a missing color from a host that gained a shard behind its color's `Done`. A host of the color that owns no shard is outside the wave: read its digest apart. Where such a host stays on its build past step 3's timeout, the ending is confirmed only with step 3's record of the host, the digest it last reported or that none could be read, the withheld move and the escalation: the rollout is partial, and `Done` does not show the host on the target. Where a refused `HostMove` keeps such a host on its build past step 3's bound for a refused move, or at a refusal that stands for the gate's life, the ending is confirmed only with step 3's record of the host, the refusal's reason, the withheld move and the escalation: the rollout is partial. Where a later color stays unsent past step 3's bound, the ending is confirmed only with step 3's record of that color, the host, the shard and the unanswered escalation: the rollout is partial, and the hosts of that color stay on their builds. For the other ending: `gate.state` reads `Halted` or `Held` on each later tick, with the reason step 5 or step 4 diagnosed; a tick that reads either admitted no wave action and no retry (`Gate::advance` in `failover/rollout/gate.rs`). An admitted action can stand unreleased in this ending: its evidence has not arrived, and step 7 abandons it only under one of its proofs. `gate.unreleased` in `status.json`, from format 11 on, counts the actions that the gate which published the document holds unreleased: zero beside `gate.rebuilt` true shows that this gate holds none, and zero beside `gate.rebuilt` false is unread. Above zero or unread, the readback that names them: `TBD - BLOCKS EXECUTION` (`Gate::unreleased`, the controller's action log). Record each action that readback shows unreleased, with its id and the reason it stands. For the step 1 ending before any send: its evidence shows why the release's format comparison record, or a planned rollback's where the rollout plan names one, did not pass the check, that one of its two lists could not be read, or that a build of the first list declares writes of volume format 4 while volume format 4 lies outside the volume read range the target's set declares, or that a build of the first list declares writes of shard record format 4 while shard record format 4 lies outside the shard record read range the target's set declares, or that a shard record read in step 1 is stored in a format that lies outside that range, or that a build of either list declares writes of shard record format 5, 6 or 7 while the target's declared row for the shard record reads below 7, or that a build of the second list is a possible writer of recovery block version `0x8005`, an entry whose kind reads unknown among them, while `0x8005` lies outside the recovery block read range the target's set declares, or that a retained shard record is stored in a format that lies outside the shard record read range the target's set declares, or in a format that lies outside the shard record write range that set declares while the evidence holds no acceptance by `{approver}` of a park list that names the record's shard, or that a shard record's format could not be read, or, while a stored shard record states single reach, that no showing stands that the target, a planned rollback's artifact and each build that a host of the zone runs or can start carry the single-reach window rule, and no `Start` of the release was sent, so `gate.state` reads as it did before the step: `Idle` where no wave was installed. The current artifact stays in place. For a pending send stopped by step 2 or on its return to step 1: step 2's evidence shows which check stopped the send and that the send was not made. Where a wave of the release was installed, or a `Start` or a `Rollback` of the release sent earlier had no decision read, that evidence names the dispatch stop by RB-emergency-stop step 1, or that it could not be run or was not shown to hold, the escalation with the failed check, the `until_us` last read and each command whose decision was unread, each host that wave had restarted, and the readback of the suspension of the wave's restart admissions and of its restart deliveries or that none could be had. The wave is confirmed stopped only from RB-emergency-stop step 2's reading of the end of the authorization the gate held, with the decision of every command sent before the dispatch stop read and the dispatch stop standing. A readback of the suspension confirms no stop: the evidence says whether the wave ran to that end unsuspended or under the suspension that readback shows. Without that reading the wave is recorded as not stopped. A named dispatch stop is no such reading, and that reading accounts for no request already delivered. For a wave that step 3 takes to that end ahead of a host's move outside the gate: step 3's evidence shows which check met it and that the host was not moved, and names the same dispatch stop, escalation, hosts and readings, under the same rule. A `Done` ending is confirmed for a color in which a host gained a shard behind `Done` only with step 3's record of that host, the shard and the escalation, and with the shard's owner and its build as read at this check: where the owner read at this check runs the target, by a settled handoff of step 3 or otherwise, record it so; where it runs another build or its build cannot be read, record that, and `Done` does not show the owner on the target. For step 9: item 9's bind printed `bound` and exited 0 with the read of the record and its devices that RB-bind-volume's Verification states, and each unit step 9 masked reads the state it kept for it. |
| Escalation | `{escalation_owner}` |
| Entry points | A planned release; `wave-halted` (page) and `wave-held` (ticket) through the deploy guide `RB-route-deploy`. A host's build change across a mappings format step: a planned one, or a line of `kestrike-bind`, `kestrike-soak` or `kestrike-client` that names step 9 of RB-wave, which opens step 9 alone, at its Precondition. Such a line authorizes nothing: `{oncall}` decides a crossing. A line of the installed build that is not the writer ends at the Precondition with the host withheld, and so does each `kestrike-client` line, whose `serve` or `start-fail` counts as a hosted client's start on that boot. |
| Evidence | The `gate` field of each tick, the commands sent, the authorization, the format comparison record or why it did not pass the check, a planned rollback's format comparison record where the rollout relies on one, step 1's two lists, of the builds that ran against `{store_table}` and of the builds that attached a device of the zone, with each build's declared format set and the kind of each build of the second list, the driver of a build from outside this repository, or that the kind reads unknown, each read of those lists that step 2 or step 6 made ahead of a send, each read of them that step 3 made ahead of a host's move outside the gate, the format of each shard record as step 1 and each of those reads took it, the showing for each build that step 1's stop on the single-reach window rule reads, and step 9's Evidence for each host that crosses, in `{evidence_store}`. |

## What the code does

The deploy gate of each zone's loop admits restarts and handoffs one tick at a time (`failover/rollout/gate.rs`):

- CAPS: admissions keep the hosts in flight and the transfers in flight within the bounds; APART: for the shards
  the directory lists, no admission puts a shard's owner and its standby in flight together. The pair check reads
  the records of those shards. For a shard the directory omits, the gate refuses `inventory` a restart or a
  handoff whose host, or whose handoff's target, reports a volume of that shard whose last read record reads
  neither retired nor deleted, or that the host has not read (`Gate::check`). A host whose own fresh report lists
  no such volume is judged on a second source, the zone's volume listing as the tick's survey read it. For each
  volume that the report the loop holds of any zone host, fresh or stale, lists under a shard the directory omits
  in such a state, a host the directory retired included whatever the loop's evidence shows of that host, the
  gate refuses `inventory` where the listing shows the host's instance attached to that
  volume, in any attachment state, and where the listing cannot show that volume's attachments: it holds no row
  of the volume, a row of it names an attachment that is no instance ID, or a row of it reads the volume in use
  with no attachment record. An attachment that neither source
  can read counts as attached. A listing that failed, or whose rows of one volume differ, holds the gate
  `control-plane` ahead of this check. A host whose own fresh report lists the volume with every entry retired
  or deleted is judged by that report, and the listing is not read for it. The gate makes no listing call and
  no store read for this check: the survey reads the listing once a tick and the gate reads that copy. The
  gate keeps each volume so named, with its shard, across its ticks (NAMED in `failover/rollout/gate.rs`): a
  volume once named under a shard the directory omits stays named until the directory lists the shard again or
  a fresh report reads that shard's volume retired or deleted. A listing ends the naming only where the gate
  judges the listed shard: a tick that lists the shard with no record of it, and a tick the gate refuses at the
  bound of its kept owners (BASELINE), end no naming. An entry that leaves the reports ends no naming,
  so once the owner's next accepted report lacks the entry, as the report of a restarted owner process can, the
  gate still reads the listing for the volume and still refuses the standby the listing shows attached. The
  gate keeps at most 4,096 such names (`MAX_HOSTS`) and drops none to make room: from the tick that reads a
  name beyond them it refuses `inventory` every restart and handoff of the zone, and every removal (REMOVED),
  for its life, and a new gate, of a successor or of a phase reopened over a gate with no halt, is the way on once every named volume is read retired or deleted, or its shard is listed again by a listing the old gate judged, as the naming rule above states, that still stands at the reopen. A reopen over a latched halt keeps the names and that refusal (`Gate::succeeding`), so where a halt stands a `Resume` decided `Accepted` comes ahead of the reopen (step 6). A shard listed again with no record of it, or on ticks the gate refused at the bound of its
  kept owners alone, keeps its names on the old gate and counts as omitted here, since a new gate holds none of
  them. Fewer names in the reports are no such condition: a report can drop the entry of
  a volume that still stands, and a new gate keeps no name of it. The readback of the names the gate keeps is
  no proof of that condition either: the gate could not keep the name that latched the refusal, nor any later
  name it read while it held 4,096, and the entry of such a name can leave the reports while its
  volume stands. The proof is a read of every volume of every shard the directory omits and of every listed shard whose listing
  no tick of the old gate judged, from the volume listing by shard and the store's volume records, which is
  `TBD - BLOCKS EXECUTION`: until that read exists the reopen behind a names overflow stays blocked, and the reports
  alone reopen no phase. The readback that shows which listings a tick of the old gate judged is
  `TBD - BLOCKS EXECUTION` as well: until it exists, the read covers every shard the directory omitted on any tick of the old
  gate. A new gate keeps no reading of a volume retired or deleted either: where a
  stale or a retired host's report still lists a volume that only the earlier gate read so, the new gate names
  that volume on the first tick that holds the report and keeps the name, and where the listing holds no row of
  the volume it refuses `inventory` every restart and handoff of the zone until the directory lists the shard
  again or a fresh report reads the volume retired or deleted. The reopen therefore also waits until the loop
  holds none of those reports. The names live in the gate's memory: a new
  gate holds none, and `Gate::rebuild` restores none. A gate knows one omitted shard
  without a report, the shard of an unreleased action, whose row names the shard and the volume its record
  named active at the admission (BOUND in `failover/rollout/gate.rs`). While such an action stands and the gate's
  names lack that volume under the shard, the gate refuses `inventory` every restart and handoff of the
  zone, until its names hold that volume, the directory lists the shard again or the action ends. The names are the ones the gate keeps and the ones the reports of the tick give, a stale or a retired host's entries of a volume read retired or deleted left out (`Gate::names`); a name
  of another volume of the shard, a spare's included, ends nothing. That refusal is bounded: the action reads
  no evidence while the directory omits its shard, so the gate
  halts `progress-unverified` past `{wave_progress_us}` (step 5), unless a
  tick read the action resumed in place. The residual: the reports and the
  gate's own unreleased actions alone tell the gate of a shard the directory omits, so a volume of such a shard
  that no report a tick of this gate read lists, under no unreleased action of the gate, is outside both
  sources, and the gate admits the restart of a host attached to it, and a handoff onto that host, beside the
  shard's owner in flight, and the restart or the handoff of that shard's owner beside the shard's standby in
  flight. Beside a move outside the gate the gate asks for a verified inventory of the zone's shard records in
  place of these sources (OUTSIDE, below), so the residual stands beside an unreleased action, an exit in progress
  or an active roll, and a slot of the wave. A new gate stands so toward each volume whose entry left the reports before its
  first tick. The listing is read as the control plane returned it on that tick: an attachment it
  does not yet show, on a host whose report lists no entry of the volume, reads as detached. A stale entry,
  and a retired host's, stops naming a volume once a fresh report reads the same shard's volume retired or
  deleted. The gate keeps that reading of the volume (SUPERSEDED in `failover/rollout/gate.rs`) until the
  directory lists the shard again, so the old entry names the volume no more once the fresh entry leaves. A tick
  that holds no stale or retired report of the volume ends nothing, so a report that left the loop's view and
  returned names the volume no more, and the reading also ends the name the gate kept of the volume. A fresh
  entry that may hold a role names the volume while that entry stands and ends no reading. The gate keeps at
  most 4,096 such readings (`MAX_HOSTS`) and drops none to make room: a reading past them is not kept, and the
  old entry names that volume again once the fresh entry leaves, which refuses and admits nothing.
  The gate also holds no evidence of a device's reach for such a
  shard: the zone listing never holds an instance-store device, so while a device of an omitted
  shard of `Instance` reach is named, the gate refuses `inventory` every restart and handoff of the zone,
  until the directory lists the shard again or a fresh report reads the device retired or deleted.
- BASELINE: each tick the gate records the owner that each listed shard's record names (`Gate::remember`), and
  a tick whose record names another owner, with no transfer of the gate behind the change, halts `takeover`
  while the gate holds an unfinished wave or an unreleased action (`Gate::halt_input`, `Gate::latch`). For a
  shard the directory omits, the gate keeps the recorded owner in one record of kept owners (`Gate::kept`),
  apart from the installed wave. The record takes the shard on the first tick that omits it, on a gate with no
  wave too, and keeps it through every later tick, through an install of any wave, through a latched halt and
  through the release's last color. A kept owner ends in three ways: a tick's halt inputs compare the listed
  shard's read record with it, a handoff of the gate verifies on the shard while the owner the gate recorded is the listed one or the handoff's own source at its admitted tenure (`Gate::grade_all`), or the gate accepts the shard's
  removal (REMOVED). A gate opened anew takes every recorded owner from the controller with its rebuild
  (`Gate::rebuild`, `ZoneLoop::rebuild_deploy`), beside the action log and the standing moves: the controller reads `ZoneLoop::handover` behind each tick and hands its last read whole to the successor. Each row names
  a shard's recorded owner and whether it is kept (`Kept::marked`): the kept owners, and unmarked the owner of
  each shard the last tick listed, so the successor's tick that first omits such a shard keeps the owner its
  predecessor read. A kept row also names the host that the gate's last listing read as the shard's owner by a takeover no latch has compared (`Kept::taken`), under which the successor counts the shard as a member while its view omits it. That read and
  that hand-over are `TBD - BLOCKS EXECUTION` (O-12). `ZoneLoop::handover` reads nothing until the first rebuild of the phase's gate has succeeded, so the controller keeps its last record across an open over a gate with no halt and a failed first rebuild. The rows seed a
  gate's first successful rebuild: they replace what the gate's own ticks read, and a handed row stands over the
  tenure of an unverified action row of its shard, since the handed row is the later reading, and a shard with
  such an action row is kept. An action row
  with no handed row still sets its shard's owner. A handed row also leaves a mark that the gate's own ticks
  set ahead of that rebuild, so a gate that ticked first compares the handed owner at the listing behind its
  own omission. A gate that has rebuilt once keeps its own record through
  every later rebuild, a failed one between included, and takes no listed row again, so a row of a shard the gate compared, verified or removed brings nothing back.
  An action row that a later rebuild restores sets its shard's owner only where the gate holds none: a recorded
  owner of the shard, kept or not, stands and is kept, so the next comparison reads against the owner the gate's
  ticks read last. The gate holds the kept owners of at most 4,096
  omitted shards (`MAX_SLOTS`) and at most 8,192 recorded owners in all (`MAX_KEPT`). A tick whose directory
  omits more shards with a recorded owner, or whose records would take the gate past 8,192 owners, is refused
  whole: it reads `Held` with `inventory`, or `Halted` with the latched reason under a standing halt, or
  `Held` with `rebuilding` on a gate that has not rebuilt. It answers a `Removed` as any tick does, answers a
  copy of a command as any tick does (`Gate::replayed`: a `Handoff` under an id it holds, the highest `Start`, `Rollback` or `Resume` that the gate decided (`Gate::ordered`) and a `Start` or `Rollback` of an earlier color of the installed release under a new order, a standing `HostMove`, an ended `HostMoved`, and an `Abandon` of an action that stands unverified no more), and refuses every other command, `overtaken` for one at or below the highest decided order and `inventory` for the rest, an `Abandon` of an action that stands unverified among them. It verifies,
  releases and admits nothing, delivers no request on that tick, the tick of an
  accepted removal included (`Gate::deliverable`), and records a listed owner only where it already holds an owner of that shard and its scan compared the record, or where the record names that owner at a later tenure, which it records under a standing halt and behind its scan's stop too, with the shard's kept mark left standing, but for a shard whose handoff a rebuild ended (`Gate::refuse`); it marks each recorded owner
  the directory omits as kept and reads the tick's names as every tick does (`Gate::name`), so the gate drops
  no owner and no name at the bound. It also keeps each reading against what the gate holds: a member that
  the directory lists under another host of the wave's color is owed by that host from then on
  (`Gate::follow`); a record that
  names a moved host owner, or a view without that host, lapses the host's move, and the tick stamps no move
  (`Gate::read_moves`); and an action's exit that a fresh report reads resumed in place, and a handoff's write
  that it reads refused or its target that it reads as a takeover, stand against that action on the ticks
  behind (`Latched::against`). It latches the first halt its view shows (`Gate::passing`): an unhealthy grade of a watched action, the grade
  of a takeover that only the serving host's report shows included, a held replacement or a refused restart of a
  shard, the store client's alarm, a withdrawal or a build the release refuses. It compares each listed shard's owner with the recorded one in the order of a fitting tick's scan and latches `takeover` on a change that no handoff of the gate explains. It leaves two readings to the first tick that grades, and reads past each to the inputs behind it: an action past the progress bound and a second resume. `Gate::deliverable` reads both bounds on the view it is given, so a view past
  one that no tick has read sends no request either. The gate's ticks go on once a listing or
  an accepted removal leaves 4,096 or fewer. A rebuild that would leave the gate more than 8,192 recorded
  owners is refused `Length`; where the gate's own readings ahead of its first rebuild cause it, the refusal takes step 3's rebuild rule: the controller replays the log once and, refused again, opens no second phase, sends no command and escalates to `{escalation_owner}`. Behind that escalation step 3's `Length` branch stands: `{approver}` may have the phase opened again once, over a gate with no halt, under step 3's precondition on such a reopen, and rebuilt ahead of the new gate's first tick, once the queued commands are accounted for; under a latched halt that branch is closed, as step 3 states. The tick that lists the shard again compares its owner with the
  recorded one and halts `takeover` on a change, as it does for a listed shard, on a gate with no wave too. The
  comparison reads the owner alone: a shard listed again under the recorded owner reads unchanged, whatever
  tenures passed between. A shard listed again keeps the recorded owner until a tick compares it. A halt
  defers the comparison only where it prevents it: under a standing halt, behind a halt the same tick reads
  ahead of the shard (an action's halt, a held replacement or a refused restart of that shard or of a
  lower-numbered one, or a lower-numbered shard's takeover), and on a gate whose first rebuild has not succeeded, the comparison
  waits for the tick behind the `Resume` or the rebuild, which halts `takeover` on a change. A halt the tick
  reads behind the shard, for a higher-numbered shard, the store client's alarm, a withdrawal or a build,
  leaves the comparison made, and the gate records the listed owner on that tick. The tick that lists the
  shard again compares it also where that tick's grading released the gate's last action with no wave
  unfinished, and an install that replaces the wave on a tick that lists the shard with its record leaves the
  shard to that tick's comparison.
- COMPLETE: the install of a wave fixes the wave's membership (`Gate::members_of`): each shard whose owner is a
  listed host of the wave's color, read from the shard's record on the install's tick, or from the gate's
  recorded owner where that tick holds no record of the shard, a shard the directory omits included. A renewed
  authorization of the installed wave keeps the membership. The color reads `Done` only when every listed
  shard that a host of the color owns holds full evidence on that host, every member is complete or has left
  the membership by an accepted removal, and the release's canary holds
  full evidence (`Gate::advance`). One host owes each member's restart: the owner the install read, then the
  owner of each later tick that lists the member under a host of the wave's color (`Gate::follow`). A member is
  complete when that host holds a restart of the release with full evidence (`Gate::restarted`). A restart on
  any other host completes no member, a restart under an earlier color of the release included. A member stays
  a member where a handoff, of the gate or outside it, or a
  takeover moves it to a host of another color, a color recorded done included: its restart ahead of the move
  completes it, and without that restart the wave does not read `Done`. A member the directory omits, or lists
  under a host it retired, keeps the host recorded for it. A gate opened anew takes the wave with its members, each with the host that owes it, in the record of its rebuild (`ZoneLoop::handover`; HANDED). `ZoneLoop::handover` reads nothing while the phase is closed or the first rebuild of its gate has not succeeded, and the controller then keeps its last record; the answer of a gate whose first rebuild succeeded replaces that record, in a later rebuild wait too, also where the
  gate owes nothing. `ZoneLoop::rebuilt` tells that wait: it reads `Some(false)` while the open phase's gate waits for a rebuild, `Some(true)` while it stands rebuilt and `None` while the phase is closed. A `Start` or `Rollback` of that release id under another target or descriptor reads `authorization`, and a rebuild is refused `Release` where a logged restart of that release names another digest. A canary verified short of full evidence holds no slot and is sent to no host, and the gate grades it as the gate that admitted it did. A logged row that repeats a row the gate holds, one action logged under one admission time, leaves that row as the gate holds it, and the rebuild is refused `Conflict` if they differ in a field or in that time. Every rebuild is also refused `Conflict` where the log holds a retry
  of a row that stands verified or abandoned, a first retry at that row's first retry identity with its host, shard, kind and volume: a row that is verified or abandoned has no retry in flight. A gate rebuilt with no record holds the log's rows alone, each unverified, and no halt. With every listed shard of the color
  done and no action of the release unreleased, the gate reads `Held` with `inventory` while the directory
  omits an incomplete member, and `Held` with `moved` while a listed member is incomplete, or while the canary's shard has left its host or holds no record ahead of the canary's full
  evidence. A `Start` or `Rollback` of a later color reads `order` while an earlier color stands so
  (`Gate::start`), on every tick it is sent. A later color of the installed release also reads `order` while an earlier color of it stands unrecorded as done, one never installed included: the gate records the installed color done on the tick that publishes `Done` for it alone (`Gate::advance`), so a later color sent inside a hold installs nothing. A first install at a later color reads each earlier color the same
  way, over the membership the gate knows on that tick. A first-color install on a tick whose store reads are
  not whole reads `store` where the directory lists a shard whose owner the gate has never read. A shard whose
  owner the directory does not list as a host of the zone on the install's tick is a member of no wave.
- HANDED: the record a gate hands on is the gate's state, and the controller passes it whole (`Gate::handover`, `ZoneLoop::handover`): every row in the gate's order with its progress and what a tick read against it, a restart's evidence included, but for the row of a verified handoff; the handoffs that a rebuild ended and that wait for their first fitting tick; the recorded owners with their marks; the installed release with its colors recorded done, its hosts recorded finished and its members; the latched halt with a takeover noted under it; and the highest order that the gate decided, with its command and its answer (ORDERED). A gate opened anew takes it with its first rebuild and goes on as the gate it replaces would have (`Gate::succeed`): it holds that gate's halt, answers a copy of a `Handoff` or of an `Abandon` from the row it took, restarts no shard whose row reads full evidence, and reads a color recorded done as done. Five things it takes from elsewhere (`Gate::parted`). The clock is its own: the observation window and the spacing of each row, and the backoff of a resume, run from the rebuild on the new gate's clock, and that rebuild's time spaces each host's next admission (`Gate::check_in_place`). The progress bound counts on from the time the row stood on each earlier gate, by that gate's clock. Past the bound that time counts as the bound's end. The authorization was minted on the earlier gate's clock, so the wave stands with it lapsed: the gate reads `Held` with `authorization`, or the halt it took or the one its open presumed, and admits and delivers no restart until a `Start` or `Rollback` of that release renews it; under a halt a `Start` reads `halted`, so its renewal follows the `Resume`. The record's expiry and the new gate's clock say nothing about each other, and the gate compares neither with the other: a `Start` or a `Rollback` of that release for the held wave under a new order renews it where its authorization is current on the new gate's clock (`Gate::start_head`), and a copy of the command that the record holds as its highest reads its first answer and changes nothing, a halt included (ORDERED). A `Start` that renews the lapsed authorization reads `busy` for a restart of another release in flight and for no handoff. A `Start` or `Rollback` for another zone than the held wave's reads `authorization`, and so does every tick of a gate whose held wave names another zone than its view (`Gate::advance`): the record of another zone's gate installs nothing and publishes no `Done`. The names, the readings of a volume retired or deleted and the name-bound latch are each gate's own readings of its views. The receipt of a verified handoff is its gate's own, kept for that gate's life: a copy of that `Handoff` meets the new gate's admission checks in their order and reads `moved` where none refuses ahead of the tenure check. The moves come from the controller's list, with no ended identity. A gate that holds a presumed halt ahead of that rebuild, its own open's or one it kept through a reopen ahead of any rebuild, counts each unverified handoff of the record it takes as sent, since that record can predate the last tick of the gate that wrote it; an `Abandon` of such a handoff ends the count, and a gate with no presumed halt keeps the record's marks (`Gate::rebuild`). The gate sent no copy of such a handoff: where the record holds it with no clock of its own, its `{wave_progress_us}` begins on the gate's first tick that reads no halt and no hold, as for a handoff with no copy out. The record and the action log of that rebuild are one reading of one tick (`Gate::staged`): a logged row that repeats a row of the record changes nothing, any other logged row refuses the rebuild `Conflict` with its identity, and a row that the log leaves out stands as the record holds it. A log ends a row at the first rebuild behind a reopen over a latched halt alone, that gate's own or a new gate's that took its record in that rebuild wait (step 3). A logged action whose tenure names more than 2,147,483,646 attempts (`ATTEMPTS_MAX`) refuses the rebuild `Malformed`. A record whose gate holds a halt, an unreleased action or an installed color not recorded done is taken only under bounds it fits: under a lower host or handoff cap or a longer spacing the rebuild is refused `Unfit` with the bound's reason, and a rebuild of a phase opened under fitting bounds takes the record (`Gate::rebuild`). A gate rebuilt with no record holds the log's rows alone, each unverified, and no halt but one that its open presumed. In the place of an order it holds the floor of its loop's first open (ORDERED). A gate that has rebuilt keeps the owner it recorded for the shard of a row a later rebuild restores (`Gate::staged_kept`). The gate holds its abandoned and its unreleased actions together to 4,096 (`MAX_HOSTS`). At that count a new restart or handoff reads `receipts`, or waits `host-cap` where the unreleased actions alone reach it (`Gate::check_in_place`); an `Abandon` of an unreleased action is accepted at every count; and a rebuild is refused `Length` where its log would leave the gate more. The gate drops an abandoned action from its record on the first tick that reads each of these (`Gate::shed`, LEFT in `failover/rollout/gate.rs`): a tick read its request ended; the shard's record stands past the action's `(g, E)`, or the directory omits the shard and the gate holds no owner of it, as behind a recorded removal (step 8); for a restart of the installed release, or of any release while none is installed, the record names another owner than the action's host or another generation than the action's; the action is not its release's canary (`Gate::canary`); one spacing has passed behind its admission and behind that of an action it replaced; no report the tick holds of its host shows its exit or its cancel request in progress at its `(g, E)`; and a rebuild that ended the action has had its first fitting tick, and for a handoff each later fitting tick that reads it for a completion while its target shows no present service (step 3). Until that tick an abandoned canary holds its release, and an abandoned action's row spaces its host's next action. A row the gate dropped stands in no handover, a successor drops a row it took by the same reading on its own ticks, one spacing behind its rebuild at the earliest, and a copy of the command that admitted a dropped action is decided as a new command, by the tenure it names. A rebuild of the same gate that takes a log which still names a dropped action restores the action unreleased, as it does a verified row the gate forgot (`Gate::forget`): the controller leaves an abandoned action out of its log once a record that holds it abandoned is written (step 3), the restored action's request stays undelivered while its shard's record stands past its `(g, E)` (`Gate::deliverable` reads `moved`), and an `Abandon` under step 7 ends it. A rebuild reads at most 16,384 rows of a log, and a replaced action beside its retry counts as one unreleased action. A rebuild that would leave the gate more than 4,096 releases with a canary is refused `Length`, where the first restart of one more reads `receipts`. The rows that hold a release's evidence grow by one for each restarted tenure and end at the install of another release id (`Gate::forget`). A `Start` or `Rollback` whose release lists more than 4,096 colors reads `authorization` (`Gate::start_head`).
- ORDERED: a `Start`, a `Rollback` and a `Resume` each carry an order (`Order` in `failover/rollout/gate.rs`): the `started_s` of the deploy phase the command is sent to, and a counter, from 1, that rises with each of the three commands sent under that `started_s`. Whoever sends a command gives it its order, from the record of the opens it sent and of the highest counter it used under each. The loop refuses, ahead of its queue, a command whose order carries a `started_s` above the open phase's (`CommandRefusal::Ahead`, which names both numbers); an order of an earlier phase is queued, and the gate answers it. The gate keeps the highest order that it decided, with that command and its answer (`Gate::ordered`). A command above it is decided by the checks of this guide and becomes the highest, refused or accepted. The same command at that order is a copy: it reads its first answer, installs nothing and clears no halt. Every other command at or below it reads `Refused` with `overtaken` and changes nothing. A refused command therefore goes out again under a new order, and the same order reads the first refusal again. A gate records an order only behind its first successful rebuild: a command that it answered ahead of that rebuild, `rebuilding` as a rule, is decided there as a first send under the same order, and a copy of a command that the gate before it decided reads that gate's answer there. The highest order travels with the gate's record to a successor and over a reopen (`Gate::succeed`, `Gate::succeeding`). Two gates hold a floor, the order of their loop's first open with the counter 0, at or below which every command reads `overtaken`: a gate whose first rebuild takes no record (`ZoneLoop::rebuild_deploy`, `Gate::floor`), and a gate whose open named the gate before it unread (`Gate::presume`), which holds the higher of that floor and the order of a record it takes. Where the order is lost, the sender's record no longer holding the highest counter it used under the open phase's `started_s`, no counter is guessed: the next open of the phase, a reopen or a new loop's open, takes a `started_s` above every earlier one (step 3), and the orders under it, counted from 1, stand above every earlier order.
- REMOVED: `Command::Removed` records that a shard left the zone for good. It names the shard and the
  `directory_version` its author read ([step 8](#step-8-record-a-shards-removal-from-the-zone)). The gate
  accepts it only on a rebuilt gate, from the tick behind that gate's first tick as a rebuilt gate (`rebuilding` before), on a tick whose directory carries that version and
  omits the shard (`unknown` otherwise), while no action of the gate stands unreleased on the shard (`busy`; a tick that still lists the shard reads `busy` ahead of `unknown` while an action of the shard stands in the flight, unreleased or abandoned with no end read),
  every listed host holds a fresh report (`stale`), and the gate holds no name of a volume of the shard
  (`inventory`). The names are the ones the admission checks read, one record for both (`Gate::name`): each
  volume of the shard that a report lists with an `entries.volume_state` that reads neither `retired` nor
  `deleted`, a report the loop holds for a retired host included, and each such volume a tick of this gate
  read, kept once its entry leaves the reports. A name of the shard ends only when a fresh report reads that
  volume retired or deleted, and that reading also ends the naming by a retired host's held report
  (SUPERSEDED). The loop keeps a retired host's last report, so an entry in it refuses the removal on every
  tick until a fresh report reads the entry's volume so. A gate whose names passed their bound of 4,096
  refuses every removal `inventory` for its life, as it refuses every restart and handoff: the name it could
  not keep may be one of the shard's. A new gate holds no name, so a volume whose entry left the reports
  before its first tick refuses nothing there, and a fresh report with no entry of the shard does not show
  that its host holds no volume of the shard: step 8's proofs carry that. An accepted removal ends the
  shard's kept owner and its membership in the installed wave, and changes no name. A shard the gate holds neither an owner nor a membership for passes the same checks: the gate reads every check ahead of each `Accepted`, so a name of such
  a shard's volume refuses its removal `inventory`. A copy reads the same checks: `Accepted` while the directory
  carries the same version and omits the shard, every listed host holds a fresh report and the gate holds no
  name of the shard, `stale` or `inventory` where one of those holds no more, and `unknown` behind any later version, or `busy` where that version lists the shard again beside an action of it in the flight, so a copy removes no later omission of the shard. For a removal the gate reads reports alone: it reads no instance's
  termination and no row of the volume listing, and a retired host for which the loop holds no report shows
  it nothing. The gate of a reopened phase decides, on its first tick, the commands that the loop queued for the gate it replaces (`ZoneLoop::open_deploy`). A `Removed` queued ahead of a reopen over a gate with no halt therefore reads `rebuilding` there, with the rebuild run or not: the new gate holds none of the earlier gate's names, and the removal's proofs were read against the earlier gate. The gate of a reopen over a latched halt keeps those names: it reads the `Removed` `rebuilding` in its rebuild wait and decides it behind its rebuild as the gate it replaces would.
- POSITIVE-RELEASE: an action leaves flight only on evidence: its verified evidence or, behind an `Abandon`, a reading that ends its request; elapsed time frees
  nothing. The slot stays held until then. The gate itself ends one restart that reads no evidence, and proposes its shard again at the new tenure (`outrun`): the owner's entry in a fresh report stands at the record's tenure, above the admitted one, on the restart's host and under another digest than the target, it reads in service with nothing withheld and no refusal, and either the gate attempted no copy of the restart, or a fresh report showed the next tenure with `entries.ended` `fault`, on this tick or on an earlier one, so the admitted tenure ended by itself. Until that owner serves the restart keeps its host's place and the canary's, and a grade against it halts first. A copy binds the admitted tenure, and the owner of a later one refuses it as stale (`Ledger::admit` in `failover/planned/request.rs`). A sent restart behind any other label stands, since the owner may have taken the copy and come back on the wrong build. An `Abandon` ends the action and frees nothing by itself: the action's host stays in the flight, and a transfer in the count, until a tick reads one of five ends of its request (`spent` in `failover/rollout/gate.rs`). The ends: the shard record stands past the action's `(g, E)`, at a higher generation or at the same generation and a higher attempt counter, and names another owner than the action's host, or names that host while the host's fresh report holds an owner entry of the shard at the record's tenure that reads serving with nothing withheld and no refusal (`usable`), so a host whose restarted shard still recovers stays in the flight; a fresh report of the host reads the action's operation `resumed-*` on an entry of the action's shard at the action's tenure; such an entry reads so the operation of the request that the deploy phase sends behind the `Abandon` (`cancel_identity`, below); the directory retired the host; or, for an action whose shard the tick's view omits, the tick's whole instance listing reads the instance that the directory names for the host terminated, the loop reads the host lost, and the host's last statement names no other instance (`ZoneLoop::view_of`). Those two are the gate's readings of a lost host: a view that omits the host without that retirement is no such reading, and neither is a listing that failed, a host that still reports beside a terminated instance, nor the terminated instance of a host beside a listed shard, whose record ends the action by the takeover or the restart that moves it. A host reads lost once its reports are silent past the silence window, so a terminated host's action ends one such window behind its last report. The row keeps the instance whose termination ended its request, and the flight counts no exit of that row's operation, or of its cancel request, that this instance's last report still shows in progress (`Gate::stilled`). A reading is kept once made. Until then the gate admits no action on that host, no transfer onto it and none onto the target of an abandoned transfer, under any cap (`Gate::beside`), and each tick's outcome lists the action with its host and its id (`TickOutcome::abandoned`, read through `ZoneLoop::deployed`). An action that an `Abandon` ends on the tick that admitted it holds no host: the phase sends an action's first copy on a later tick, so no copy of it exists. The same holds for a restart that the install of another release id ends, since the gate ends there only one of which it attempted no copy (`Gate::start`). In the deploy phase that decides an `Abandon`, and in each later one while the gate lists the action, the loop sends the action's owner a transfer request whose target is the owner itself, bound to the action's `(shard, g, E)`, with a deadline of 1 microsecond and the phase's next sequence (`cancel` and `ZoneLoop::deploy` in `failover/zone_loop/deploy.rs`). Every copy names one operation, derived from the abandoned action's, so one `Abandon` takes at most one of the tenure's 64 operations. The owner's ledger binds it above every copy that an earlier send sealed, since each phase seals above every sequence before it (SEQUENCE in `failover/zone_loop/deploy.rs`), and such a copy of an operation that the tenure has not accepted then reads `LowSequence` (`Ledger::admit`). The owner resumes the request in place with no drain stage: its machine refuses a transfer toward a host that the record does not name standby (`Planned::refusal`), and no shard record names its owner standby. The loop sends it again once the resend interval has passed since its last copy, while the record stands at the action's tenure and no entry of the owner's report for the shard names its operation (`Deploy::resend`), under a halt, under a hold and in the rebuild wait of a gate that holds the row. Once the directory omits the shard the loop reads no record of it and sends no further copy, and a copy in flight at that change ends the action where its owner's fresh report then shows it `resumed-*` at the action's tenure. The gate of a reopen over no halt holds no row until its rebuild takes the handed record, and a deploy phase that reads no zone view sends nothing. Of the abandoned actions of one host, shard and tenure the loop sends one request at a time, the next behind the end of the one before it, since an owner's entry holds its last exit request alone.
- One unreleased action a shard: the gate admits, retries and delivers no action on a shard while another
  action stands unreleased on it, on whatever host (`Gate::busy`). An action whose shard another host took over
  keeps its place on the shard through the `Resume` of that change's `takeover` halt. Until its evidence or an
  `Abandon` releases it, the gate refuses a `Handoff` of the shard from its new owner `busy`
  ([RB-handoff](RB-handoff.md) step 2), and the wave's restart of the shard on its new owner waits in
  `Verifying` with `busy`, as do that owner's later shards, which the wave takes behind it; the wave's other
  hosts go on. Past `{wave_progress_us}` the older action halts the gate `progress-unverified`, where it has
  not resumed in place. Where its host is gone and its evidence can never come, that halt is what the wave
  shows, and [step 7](#step-7-abandon-an-action-that-will-not-produce-evidence)'s `Abandon` of the older
  action releases it and ends the refusal. The gate's unreleased actions therefore name one owner and tenure for each shard, which
  a rebuild requires of an action log (`Gate::rebuild`).
- Grading (`failover/rollout/grade.rs`): a restart refusal or an unhealthy result halts (`restart-refused`,
  `withdrawal`, `load-damage`, `takeover`); an omitted entry, or an unknown count of them, `omitted` null in a present `entries.retention`, at the record's tenure above the action's attempt grades `load-damage` under either clock; a read defect at that tenure, `entries.read_defects` above 0, grades `load-damage` as well, whatever the tenure has served; an entry at that tenure that reads `entries.metadata` `open` with no `entries.retention` opened cold, and it grades `load-damage` where the action's checkpoint reading is set (`Action::saved`): at the admission where the shard record named a checkpoint, at every transfer, at a retry that reads one, and by a tick that reads the record at the admitted tenure naming a checkpoint or the owner's report of the action's exit as withdrawn, waiting or exited for the plan; the gate releases such an action only on an entry that holds `entries.retention`, the account a warm load records, and releases every action only on an entry that states `entries.read_defects` 0; a restart whose warm load is refused with a cause the cold fallback covers holds and reopens cold at the next incarnation ([RB-blocker](RB-blocker.md#the-cold-fallback-behind-an-unloadable-warm-load)): the refusing tenure clears the named checkpoint, and the gate halts on the cold incarnation's entry where that reading is set or the entry carries the refusal, while a restart admitted ahead of its shard's first checkpoint, whose checkpoint and planned exit no tick read, is released on that cold open; a missing or stale report grades `Inconclusive` until
  it arrives; an unreleased action that the gate has not read resumed in place and stays
  unverified past the progress bound halts as `progress-unverified` (`Gate::action_halt`). A resumed first
  attempt is exempt from the bound and waits for its one retry (`Gate::retry`): the gate then reads `Held` with
  `resumed`, `moved`, `authorization` or the refusal of the retry's admission checks, or `Verifying` while that
  refusal is a cap, the spacing, the canary or a busy host. A host is busy for a retry in two ways. Its own report
  shows an exit or a roll in progress: the gate waits in `Verifying`. Or another unreleased action of the gate
  holds the retry's host, or the target of a handoff's retry, as its own host or as its handoff's target, or
  stands on the retry's shard: the gate
  reads `Held` with `busy` (`Gate::overlaps`). No admission leaves two unreleased actions on one host or on one
  shard; an action log that a rebuilt gate took can leave two on one host. An admission beside 4,096 unreleased actions (`MAX_HOSTS`), the most a rebuild takes, reads `host-cap` (`Gate::check_in_place`), so the gate's log fits a successor's rebuild. Where the other action resumed in place as well, each one's retry is refused
  for the other and neither is released, so the hold stands until one of the two is released on its evidence or
  by an `Abandon`. The bound runs again from the retry's admission.
  With several resumed actions the gate tries each in admission order and admits the first retry whose checks
  pass; when none passes it reads the refusal of the first (`Gate::advance`). A first refusal that waits beside a standing move outside the gate, on a view without the verified inventory of the zone's shard records, reads `Held` with `store` in place of `Verifying` (the rule beside a move, below).
- Pairs (`pairs` in `failover/rollout/grade.rs`): the gate releases a restart only where both sides of each pair of its host read whole on that tick. A pair of the host is a listed shard whose record names the host standby under another owner. It is whole where the owner's fresh report holds its owner entry at the record's tenure in present service, with nothing withheld and no refusal, and the host's own fresh report holds the wait entry of the shard's active volume. A pair short of that grades the restart `Inconclusive`: the restart keeps its slot, and past `{wave_progress_us}` the gate halts `progress-unverified`, as it does for the standby of the restart's own shard. A stale report of the owner leaves the pair short, and while a listed host's report is stale the wave admits no further restart and reads `Held` with `stale` (`Gate::unknown_build`). The reading passes over a shard whose row reads `RetirementRequested`. A withdrawal of such an owner for a cause other than the planned exit that requests no flip halts `withdrawal`: by the grade of a watched restart, and by `Gate::host_halt` for each restart of the installed release that the gate holds, unreleased or verified (step 5). Behind the release only a withdrawal's label is read there.
- The gate watches each unreleased action, and each restart of the installed release from its basic evidence to
  its full evidence while the shard's record names its host owner at the restart's generation (`Gate::watched`).
  A tick reads its watch ahead of its grading (`Gate::begin`): the tick that reads a restart's full evidence, or
  verifies an action, still reads these faults on that row's shard and compares each listed owner where the gate
  was engaged ahead of the grading.
  A fault of a watched action halts the gate: an unhealthy grade, or a retirement request, a held restart (the
  blocker `RestartHeld`), a recorded-holder hold or a device-failure hold on its shard (`restart-refused`). A
  handoff is graded on its target's report, so the blocker is the gate's one reading of a held restart of the
  handoff's outgoing owner. On each shard the gate can watch an action on (`Gate::watchable`), the gate's view
  names the owner's hold from the survey's records ahead of every other label of the shard but the correlated
  hold, which stands first where the survey names it and on the tick it comes due (`plan::owner_hold`,
  OWNER-HOLD and WATCHED-SHARDS in `failover/zone_loop/deploy.rs`), so the gate halts on the owner's hold also
  where the shard's row in `status.json` prints another blocker first (`plan::Zone::assess`): a
  volume state, `LossUnconfirmed` under `StandbyUnknown`, `OwnerNotReady` under `OwnerUnknown`, an enrollment
  blocker such as `Placement` or `CensusFull`, `StandbySilent` on a shard whose named standby the loop reads
  silent (`ShardPlan::name_silent`), a reading it makes for a standby with no wait entry only beside an owner whose report does not read `health`
  `unhealthy` and for a standby whose host stands at three unhealthy reports
  whatever the owner's report reads, once that standby's own takeover is neither due nor running or has had the
  fence's bound and one silent window, and `SelfSuspect` or `QuorumUnreachable` on a `Protected` shard
  whose owner reads lost and whose standby cannot gather a quorum (`plan::Zone::protected_blocker`). The survey
  matches a held restart only while the owner reads live (`observe::held_restart`). Under `OwnerNotReady` the
  owner reads other than live, and under those two labels of a `Protected` shard it reads lost, so the hold the
  view names there is a recorded-holder hold or a device-failure hold, read from the last report the loop holds
  for that host. The view names `RestartHeld` as well for an owner whose restart holds on a bump that was not sent
  (`entries.recovery.store` `refused`, check `bump`, next `hold`; `observe::ShardRecords::unsent`), from the
  entry of that host's last report for the active volume at the record's tenure or one attempt below it,
  whatever the host reads. The record stands one attempt above the entry where an earlier restart's bump of
  unknown outcome commits behind the hold. The view names the hold while that report holds the entry: the
  agent seals it until a later incarnation's status ends its latch, the restart grace behind that
  incarnation's `Starting` status does, a sync supports the latch no longer, one that lists no record of the
  shard among them, or the agent restarts (HELD-RESTART-LATCH in `host/agent.rs`). A later report without the
  entry shows neither a rerun nor a cleared fault. The shard's row prints no blocker for that hold
  ([the store hold](RB-blocker.md#a-restart-held-on-a-store-error)), so the gate halts `restart-refused` on it
  while no row reads `RestartHeld`. Basic evidence frees the restart's slot; the halt rule, the canary and the
  color still wait for its full evidence.
- The gate counts the ends of owners by a fault or a signal (`Gate::read_ends`). It reads each restart of the installed release that holds basic or full evidence, and the release's canary from its admission. An end is a tenure of the restart's shard, on its host and two attempts or more above the admitted one, whose owner entry reads `entries.ended` `fault` in a fresh report of the target digest. That label states an exit of the owner on a fault and, from a supervisor of this tree, a death by a signal; a planned roll and a rerun read `rerun`, a reboot and a new supervisor read no label, and none of these counts. Each tenure counts once, and one read under another build's digest counts under no later report. A report that names no build counts nothing and leaves the end to the next one that names it. A flip of the shard to a new generation on the same host is no end, and behind it the ends of a restart that read full evidence count on. The second end behind one release halts `owner-ended`, on one shard or on two and in whichever of its colors, and one end alone halts nothing. The count goes with the gate's record and stops once the release's last color is done. An accepted `Resume` and an install of another release id start it at zero. An install of the same id keeps it, a `Rollback` included: under this halt such a `Rollback` reads `Accepted`, and the gate halts again in the same tick. A gate rebuilt from its log alone starts at zero as well, and a restart that it takes from the log counts the ends behind its first reading alone. A report shows an owner's last end, so the gate counts at most one end for each shard in one reading: no halt shows that the gate saw at most one end, and more can have been. Behind owners that end within about 10 s of their open, the earlier build goes on every host ahead of the `Rollback` ([RB-blocker](RB-blocker.md#an-owner-that-ended-by-a-fault-or-a-signal), item 6).
- Basic evidence counts while the shard's record reads the restart's generation; full evidence counts at every
  generation (`Gate::verified`). When a shard with no full evidence flips to a new generation on the same host,
  the wave proposes it again at its new tenure (`Gate::candidates`): its basic evidence does not count there. A
  shard with full evidence is not proposed again. The flip alone charges the host no slot (`Gate::owes`). A
  shard that a host gains after it read finished (a verified restart of the release, no unreleased action and no
  shard holding its slot, `Gate::finish`) charges it none either: the shard takes the slot at the admission of
  its restart. A color reads done when every host of the color holds full evidence for each shard it owns
  (`Gate::color_done`). A host of the color that owns no shard takes no action and reads done at once, so `Done`
  says nothing of its build: its move to the target digest is the controller's own act outside the gate
  (`TBD - BLOCKS EXECUTION`: O-12 leaves the controller's contract to the owner).
- The gate records a host's move outside the gate from an accepted `Command::HostMove` to the
  `Command::HostMoved` of the same move identity (OUTSIDE in `failover/rollout/gate.rs`). The controller mints
  one identity for each move, above each earlier identity of the same host, and names it in both commands: a
  `HostMoved` under another identity than the standing move's ends no move and reads `unknown`, a `HostMove`
  under another identity while a move of the host stands reads `host-move`, and a `HostMove` whose identity is
  at or below the last one ended for its host, as a copy behind its own move's `HostMoved` is, reads `unknown`
  and records no move. The gate holds a standing move or an ended identity for at most 4,096 hosts
  (`MAX_HOSTS`): the `HostMove` of a further host reads `receipts`. An ended identity holds its host's place for the gate's life, a host whose ended identity is the greatest one reads `receipts` for every later `HostMove`, and a new gate, of a successor or of a phase reopened over a gate with no halt, is the way on: it holds no ended identity. It decides a first `HostMove` behind the checks that stand ahead of a handoff (the rebuild
  wait, a latched halt, a zone hold, a halt input that stands on the tick), so on whole store reads, and for a
  host the view lists (`unknown` otherwise). A hold of the wave's own step refuses no `HostMove`, and a repeat
  for a standing move answers `Accepted` ahead of every check: the move's `current` flag in `Gate::host_moves`,
  and neither the repeat's answer nor the move's time, shows that the reading is current. The flag is ownership evidence alone: the repeat runs none of the first `HostMove`'s checks of the flight and of the owners the host stands by for, and the list's `refusal` beside the flag is the gate's reading of them on its latest tick (below). It refuses the move `owns` where a shard record names the
  host owner, `inventory` where the view holds no verified inventory of the zone's shard records, and `busy`
  while an unreleased action holds the host or names it a transfer's target or the host reports an exit or a
  roll in progress. The zone loop's view lists the shards of the directory alone and holds no such inventory, so
  a gate behind the loop accepts no first `HostMove`. The move then joins the flight under the check of an
  admission (`room`): the gate refuses it `host-cap` where the flight already holds `{wave_hosts}` hosts, and
  `owner-in-flight` while an owner whose record names the host standby is in flight, by an unreleased action, an
  exit in progress or an active roll, or a slot of the wave (`Gate::host_move`). Last it reads each owner the host stands by
  for, as the restart of a standby host does: it refuses the move `stale` where that owner's report is not
  fresh, `owner-not-serving` where its entry is not serving, and `roll` where it reports a roll due or active.
  While the move stands its host is a host in flight (`Gate::flight`): the gate counts it under `{wave_hosts}`,
  refuses the restart and the transfer of an owner whose record names the host standby `standby-in-flight`, and
  refuses a `Handoff` whose record names the host standby with `host-move`, ahead of those checks
  (`Gate::handoff`). It admits, retries and delivers no action on the host or onto it, and such an action waits
  `busy`. Beside a standing move of any host the gate admits, retries and delivers an action only on a view that
  holds the verified inventory of the zone's shard records: on any other view an action that every other check
  admits reads `store`, as a `Handoff`'s decision and as the gate's reason beside `Held` (`Gate::check`). The
  move's host is in flight, and a shard record that the view omits can name that host and the action's host as
  its owner and standby. The zone loop's view holds no such inventory, so a gate behind the loop admits, retries
  and delivers nothing while a move stands, a move that its rebuild restored included, until the `HostMoved` of
  each standing move. A tick of such a gate publishes `Held` with `store`, under the hold alarm, where the first retry or the first candidate it reads is refused `store` or waits (`busy`, a cap, the spacing, the canary), and where it holds an unreleased action whose delivery that rule alone withholds (`Gate::advance`), a wave that reads done included; a first retry or candidate whose own refusal holds the zone keeps its reason in front, and so does the `inventory` or `moved` of a wave that, with its listed shards done, still owes a member or its canary's shard (COMPLETE), while such a wave that waits on its canary's full evidence alone reads `Held` with `store` beside the withheld delivery. The pair states the gate's verdict on a delivery and not that a copy is due: it stands as well for an unreleased action whose copy the transport already accepted, until the action is released or the move ends. The hold stops no progress bound (step 5). Beside every other host in flight (an unreleased action, an abandoned action whose end no tick has read, an exit in progress or an active roll, a slot of the wave) the gate asks for no inventory, and the same omitted record is the residual stated above, on the owner's side as on the standby's: where no held report names a volume of the omitted shard, the gate admits the shard's owner beside its standby in flight, and the standby beside the owner (`failover::rollout::tests::host_move::a_handoff_beside_an_unreleased_action_is_admitted_on_a_view_that_omits_a_pair_no_report_names`). A move differs in how its host came into the flight. The gate decides a `HostMove` on a view with the inventory and its rebuild restores a move with no check, so it has read neither the host's report nor the listing for a volume of an omitted shard, and the move stands until its `HostMoved` while the controller restarts the host, which can leave that host's report without its entries. An action that this gate admitted passed both sources at its admission; a row that a rebuild restored and an exit in progress or an active roll passed no check of this gate, and the residual covers them as it stands. An action leaves the flight only on its verified evidence or, behind an `Abandon`, on a reading that ends its request (POSITIVE-RELEASE): past the progress bound the gate halts and admits nothing beside the action, which keeps its place. The gate asks for the inventory beside a move alone because, asked beside every host in flight, it would keep a gate behind the loop to one host in flight, whatever the host cap reads. A verified inventory in the loop's survey is the change that closes the residual. The loop gives the host no step of an enrollment and chooses it as no new standby, fresh takeover host or
  replacement host, also where a census entry or the named standby names it (MOVE-EXCLUDED in the loop's plan),
  and defers a replacement's flip onto the host (`ZoneLoop::promote`). While the gate of an open phase has not
  rebuilt, the loop reads every host as under a move: it flips no replacement and chooses no host for a new role until `ZoneLoop::rebuild_deploy` succeeds, while a replacement whose attach event already names its host goes on to its attach and its naming as spare, as it does beside a standing move of that host, and it discards at its actuation a survey whose reading of the moves
  an `open_deploy` or a `rebuild_deploy` behind it changed. The loop's configuration states whether a deploy
  controller serves it (`controller` of the loop's `ZoneConfig`; SERVED in the loop's deploy phase). A loop whose configuration names a controller reads every host as under a move from its start, while its phase is still closed, in the same way and for the same writes, until the gate of the phase its controller opened has rebuilt; a successor loop in a new process starts so again. Such a loop chooses no host for a new standby or a fresh takeover host and takes no step of an enrollment whose census entry names a host: a shard that needs one reads `NoEligibleHost` where no earlier blocker of the plan stands, in state `NoCandidate`, or in state `Enrolling` where its census entry stands at the record's target and names a host that has not failed for that entry and that the tick's plan does not end (`Zone::enroll`), and its status holds no `gate` until the open;
  the controller's open and rebuild end that state, so refer it to the controller's owner. A survey that reads
  the owner short of live, as the first survey of a new loop does, meets such a blocker: it shows a shard that
  needs a new standby as `OwnerUnknown` with `OwnerNotReady`, since the plan reads the owner ahead of its choice
  of a candidate. A loop whose
  configuration names no controller holds no gate, reads no host as under a move and enrolls with its phase
  closed while no `ZoneLoop::open_deploy` reaches it. It refuses that open with `Unserved`, and from the
  refusal it reads every host as under a move for the rest of its process: it gives no host a new role and
  flips no replacement, and its shards read as those of a loop that waits for its controller. The refusal
  takes back no role the loop gave ahead of it. A write the loop sent ahead of the refusal whose store call
  returned unknown can commit behind it. `Gate::host_moves` lists each standing move with its host, its identity and the time of
  the last tick that read the zone's store whole, with that inventory, with the store client's alarm clear, and
  no shard record naming the host owner. It lists a flag beside the time, `current`: the tick that records the move sets it with the time, and so does each later tick of that kind for a move that has not lapsed. A tick
  with an unread record, a tick without the inventory, a tick that carries the store client's alarm, a tick the
  gate refuses at the bound of its kept owners (BASELINE) and a tick
  that formed no view each clear the flag and, for a move they do not lapse, keep the earlier time; the tick with the alarm stamps no time. A repeated `HostMove` that answers `Accepted` sets neither the flag nor the time. Two ticks can share a time,
  so the flag, and no comparison of times, shows that the latest tick gave the move its evidence. Beside the flag the list shows a refusal, `refusal`. For each move it leaves current, a tick reads, behind its own admissions, the checks that a first `HostMove` of the host runs behind its ownership reading, and lists the first refusal or none (`Gate::read_starts`): the rebuild wait, a latched halt, a zone hold and a standing halt input; `busy` for the host's own exit or roll; `host-cap`, `handoff-cap` and `owner-in-flight` from the flight, the last for an owner in flight whose record names the host standby and for an owner and its standby that stand in the flight together; and `stale`, `owner-not-serving` and `roll` from the report of each owner whose record names the host standby. A move whose flag is clear lists no refusal. The refusal is one tick's reading: an owner can begin a roll, or enter the flight by its report, on the tick after it. A gate that
  has not rebuilt stamps no move and lists each with no time and the flag clear. A move stands until its `HostMoved`. A tick that reads a record naming the host owner and a tick
  whose view does not list the host each lapse the move, a tick the gate refuses at the bound of its kept
  owners included (BASELINE), which stamps no move, and a rebuild that restores an unreleased row or
  another move lapses every move the gate held: the list shows a lapsed move with no time from then on, whatever
  later ticks read, and the host stays in the flight and refused as a handoff's target (`Gate::read_moves`,
  `Gate::rebuild`). The gate stops no takeover: a
  standby that takes over a shard while its host is under a move shows as a lapsed move on the next tick that
  reads the record. An abandoned transfer whose request is still in transit shows on no report, and until a tick reads an end of its request the gate refuses a `HostMove` of its host or of its target `busy` (POSITIVE-RELEASE); its accounts are those of [RB-emergency-stop](RB-emergency-stop.md) step 4. A new gate, of a successor or of a phase reopened over a gate with no halt, takes the controller's standing moves and the record of the gate it replaces (HANDED) with its action log (`Gate::rebuild`,
  `ZoneLoop::rebuild_deploy`). A successor's gate holds the halt that the record it takes holds, and none that the lost gate latched behind that record's reading unless its open names that gate unread: `ZoneLoop::open_deploy` then halts the opened gate under the reason `halted`, which no other halt latches, where it holds no halt (`Gate::presume`), and that halt stands over a record that holds none (`Gate::succeed`); the gate of a phase reopened over a latched halt holds that halt (`Gate::succeeding`), until a `Resume` or a `Rollback` the gate installs clears it, and is that gate under the new bounds in its rebuild wait: it holds that gate's wave, rows, recorded owners, members, names and moves, and its rebuild takes the action log and the moves alone; step 3 states
  what the controller does about a halt that a lost gate held and about a reopen over a live gate's halt. Ahead of its rebuild a new gate answers a `Handoff`, a `HostMove` and the `HostMoved` of a move it does not hold `rebuilding`, and the answer says nothing of what an earlier gate decided; the gate of a reopen over a latched halt answers a copy of a `Handoff` whose receipt it holds, and of the command of a move it holds standing or ended, as the gate it replaces would. Behind a successful rebuild the controller reconciles each such command with its own log: it sends no copy of an ended move's command and no handoff it completed or abandoned, and it sends any other again only after the command's own runbook checks ([RB-handoff](RB-handoff.md) step 1 for a `Handoff`). A restored move
  stands lapsed. A list that names a host under two identities, in either order of its rows, or under another
  identity than its standing move, refuses the rebuild, as does a list that takes the gate past 4,096 hosts with
  a move or an ended identity. The two commands and the read of the list go through the controller's command path (Required access).
- `Held` rechecks its input each tick and clears by itself once the input clears (warm-up `rebuilding`, `store`,
  `control-plane`, `hosts`, `enrolling`). `operator-hold` is the exception that no input clears by itself: the operator's zone hold is cleared by step 4's route, and a reading that leaves `operator-hold` for a halt or an earlier hold shows no clear. `own-build` stands until a reconciler whose build passes the gate's own comparison with the installed target runs the gate, or until that gate installs a release whose target passes it (step 4). `store` beside a standing move outside the gate is the third exception:   it holds while a move stands and the view holds no verified inventory of the zone's shard records, and it
  clears at the `HostMoved` of each standing move. An expired authorization (`authorization`) clears only when the
  controller supplies a current one. `moved` holds while the canary's shard record names another owner or
  another generation than the canary's before its full evidence, until a `Start` or `Rollback` of another release
  id replaces the canary's release. It also holds on each tick with whole store reads that holds no record of
  that canary's shard, and clears when a tick holds the record standing again (`Gate::check`). Such a tick holds
  no record because the directory no longer lists the shard, or lists it while the store holds neither a shard
  record nor a census slot for it (`ShardView::unread`, `ZoneLoop::gate_view`). A tick that could not read the
  record, or that reads none under a census slot, holds `store` and not `moved`: the zone inputs are read ahead
  of every check (`Gate::hold`, `Gate::advance`). The gate refuses a `Start` or `Rollback`
  of another release id `busy` while an unreleased action belongs to another release, but for a restart
  that it admitted and of which it attempted no copy, which that install ends (`Gate::start`), so an unreleased
  moved canary with a copy attempted is abandoned first (step 7). For a resumed action whose record moved, `moved` holds until an
  `Abandon` of that action. `Halted` latches until `Resume` or a `Rollback` the gate installs (`Gate::start`; a copy of the highest command that the gate decided, and a rollback of an earlier color of the installed release, read `Accepted` and keep the halt), and the tick latches it again when its cause still stands after the `Resume`. The send table (`TABLE` in `failover/rollout_tests/send.rs`) holds, for each state of the gate and for a gate ahead of its rebuild, the one entry that answers each `Start` and `Rollback` it lists, and its walk sends each to the gate itself. An
  `Abandon` releases an unreleased action only: it does not end the halt of a restart that already read basic
  evidence, which ends by a `Resume` once the fault has cleared or the restart reads full evidence, or once
  another release id is installed. An action whose owner resumes in place again on its one retry halts
  `resumed-twice`.
- A `Start` or `Rollback` with no format set or an incompatible one is refused before any restart. The refusal is
  the command's own decision (`Decision::Refused(Reason::Digest | Reason::Incompatible)`); it does not appear in
  the published `gate` (`TBD - BLOCKS EXECUTION`: no production surface prints a command's decision). A
  target and a reported build that stand on the two sides of a step of the mappings format are such a pair,
  in both orders: the family stays in the gate's comparison, no wave crosses the step, and step 9 carries a
  host across with its owner stopped.
- A build of this revision declares reads and writes of shard formats 2 to 7. Formats 5,
  6 and 7 are the layouts of formats 2, 3 and 4 in that order for a record whose cut or a suffix end lies past
  `2^32 - 1`, and the build stores one exactly for such a record. The gate admits this build, by its shard
  rows, beside a build
  that reads shard formats 2 to 7 and writes 2 to 4, and refuses it beside a build whose declared shard
  record read range ends at 4, at 5 or at 6, each in both directions
  (`failover::rollout::tests::gate::this_build_writes_shard_formats_2_to_7_and_is_refused_beside_a_build_whose_reads_end_below_7`).
  The set of an earlier revision that writes shard formats 2 to 4 is refused beside this build's all the same,
  in both directions: its `Link` and `Report` rows write versions that this build's rows do not read.
  A build of this revision reads report schemas 9 to 13 and link versions 10 to 14 and writes report schema 13 and link version 14. The build before it reads the same two ranges and writes report schema 12 and link version 13, so the gate admits the two beside each other in both directions, and a report of schema 12 reads as it did. A reconciler of a build whose `Report` row ends at 12 refuses each report of schema 13 at its schema field, and its gate refuses a `Start` onto a build that writes schema 13 as `incompatible`: while a fresh report names a build whose `Report` row ends at 12, and whatever the hosts report while its own build's row ends there (`own_build`). That wave stops ahead of its first admission. While a wave onto this build runs, an owner process of this build can stand beside an agent of the build before it: that agent seals the owner's entry at schema 12 without the members that schema 13 added. An agent of an older build that reads link version 14 leaves such a volume out of its report and counts it in `entries_refused`, and the gate grades that restart inconclusive, so the wave onto this build starts from the build before it.
  A build of this revision takes a tenure over a stored record of format 5, 6 or 7 as over one of format 2, 3
  or 4. A build that writes shard formats 2 to 4, whose journal ends at `2^32 - 2`, takes none. An owner that starts under such a build over
  one refuses it at its first record check, before the bump and before any device command, and sends no write
  (`ShardRecord::within_limit` in `failover/records.rs`; `Check::PastLimit` of the restart,
  `SingleReachCheck::PastLimit` of the single-reach sequences): it
  parks with no tenure and serves no hit, a
  nominated standby's takeover refuses the same way and stays in its wait, and the restart reads no full
  evidence. A process that parks over a record of shared reach keeps the status it published at its start, so
  no report entry carries the refusal. One that parks over a record of single reach, format 7, publishes an entry
  of check `records` with `next` `stop` where its build publishes the parked refusals of single reach, and none
  under an earlier build: the stored record's `format:` line, which reads 5, 6 or 7, identifies the
  shard on each. This end differs from the end of a record
  whose chain ends at `2^32 - 1`: that record passes this check, and a restart that passes its remaining checks
  bumps `E`, opens warm and reaches `Live`, where its suffix open stops, hits are served and every
  mutation is refused (`WriteRefused::Spent`; `entries.spent` in the host's report).
  A shard parked over a record of format 5, 6 or 7 is past that refusal under an artifact that writes shard formats 5 to 7. The act that
  starts a parked owner under such an artifact: `TBD - BLOCKS EXECUTION`. The gate refuses the candidate of an
  owner that is not serving (`owner-not-serving`), and for an owner parked over a record of format 5, 6 or 7 that refusal does not clear by itself ([RB-rollback](RB-rollback.md) states both ends).
- Three checks of this revision keep a build away from a shard whose stored record it cannot rewrite, a record
  in a format outside the shard record write range the build declares. A build of this revision writes each
  shard format it reads, so no record that it decodes meets the reconciler's check or the waiting host's. The gate's
  check still meets one: it counts a digest with no listed set for formats 2 to 4, whatever that build writes,
  except for a standby on the build that the fresh report of its record's owner names
  ([RB-handoff](RB-handoff.md) step 2). The rest of this item states the checks for a build that writes shard formats 2 to 4 beside a record of format 5, 6 or 7. The reconciler plans no step for such a
  shard (`Zone::unwritten` of the zone loop's plan): `status.json` prints the shard's row with the `state` and
  `blocker` that the shard's volume, its replacement receipt, its owner's retirement request and, for a single-reach
  record, the evidence of a lost tenure and its owner's host give a shard the build can rewrite: `VolumeImpaired`,
  `LossUnconfirmed`, `Replacing`, `ReplacementHeld`,
  `ReplacementExhausted` or `RetirementRequested`. Where none of those reads, the row's `state` is `Initial`
  at `E = 0`, `Protected` for a single-reach record and for a record whose named standby is live, attached and
  enrolled and whose last report lists the role `Standby` for the shard's active volume, and `NoCandidate` for
  every other record, and its `blocker` is the host-side one a shard the build can rewrite reads, or `null`. A
  row that reads `Replacing` or `ReplacementHeld` states the shard's condition: the reconciler sends no
  replacement step for it. An unheld issued or created receipt of such a shard still counts one of the zone's
  replacement units (`replacements_inflight_max`), so at a limit of one no other shard's replacement starts
  until a build that writes the record advances that receipt. Under a build whose journal ends at `2^32 - 2`
  `budget-lsn` fires on `zones.budgets.lsn`, whose `used` equals its `limit` of `2^32 - 1`. A
  waiting host enrolls no pair for such a shard and publishes the role `Unrecorded` for it (`standing` of the
  waiting host's status). The gate counts a named standby ready, at an admission and when it verifies an
  action, only where the shard record write range that the installed release lists for the digest in the
  standby host's report holds the record's stored format, a digest with no listed set counting for formats 2
  to 4, and for every stored format where the fresh report of the record's owner names the same digest
  ([RB-handoff](RB-handoff.md) step 2 states that exception). A completed restart beside a standby whose reported build does not write the stored format stays
  unreleased and holds the gate as the unreleased restart of the next item does. That digest names the build
  that sealed the report, and the gate's inputs hold no other build of the host: where the process that waits
  on the shard's volume runs another build, the gate counts by the sealing build. The gate refuses a restart
  of a host that owns a shard whose stored format lies outside the target's
  declared shard record write range, and of a host that stands by for such a shard while the host's own
  reported build writes the stored format, at the admission, at a retry and at the delivery (`Gate::unwritten`
  names the shard). A refused admission or retry reads `incompatible`: the wave reads `Held` with
  `incompatible`, the host keeps its build and its shards keep serving. A refused delivery sends no request,
  and the wave can read `Verifying` with no reason until the progress bound. The gate compares the stored
  format as its tick's survey read it. A record that turns to format 5, 6 or 7 behind that survey, or while a
  sent request is in transit, stops no restart: step 2's hold on builds that write shard formats 5 to 7 is
  what excludes that write. A `Handoff` of such a shard to a standby whose host reports a build that does not
  write the stored format is refused as well: `incompatible` while that standby's report still lists the role
  `Standby`, and
  `no-standby` once the shard's row reads `NoCandidate`.
- The gate compares the builds at the two ends of a restart (`ends_read` in `failover/rollout/gate.rs`). For
  each shard the restart's host owns, it takes the `build.digest` in the fresh report of the shard's standby and
  compares it with the `build.digest` in the fresh report of the restart's host, and with the restart's target
  digest. Each digest names the build that sealed its report, as for the write range above. Two equal digests
  pass. Two digests that differ pass where the installed release's format list holds one
  set for each and the two sets pass [the comparison of two builds](RB-rollback.md#the-comparison-of-two-builds). Where the two sets fail, the gate refuses the candidate,
  the retry or the delivery `incompatible`, and where a compared report names no build, `stale`. A build for
  which the list holds no one set halts the wave `digest` through the zone's build input first (step 5). So
  under a release onto a build that reads a format and does not write it, the gate restarts no host that still
  runs a build that writes that format while the standby of one of its shards runs a build that does not read
  it, and no host on the build that does not read it while the standby of one of its shards runs the writer. The
  refused host keeps its build and its shards keep serving. The zone reads `Held` with `incompatible` only where
  the wave admits no other candidate and this refusal is the first one it read; the pair names no host and no
  cause, and a withheld delivery can read `Verifying` with no reason until the progress bound. The installed
  wave restarts no host of a later color, so where the standby's host is of a later color the hold does not
  clear by waiting. Read the `build.digest` of each host of the color and of each standby of its shards, record
  them with each shard's stored format, since the write-range causes above read `incompatible` as well, and
  escalate to `{escalation_owner}`. A release of another id whose color order restarts the standby's color first
  is a way on only where that color's hosts pass the same comparison: two hosts that stand by for each other,
  one on the writer and one on the build that does not read its format, are held under every order. A `Handoff`
  compares its own two ends by the same rule, with no release installed as well
  ([RB-handoff](RB-handoff.md) step 2).
- A restart that stays unreleased holds the gate. The gate reads no evidence for a restart whose delivery it
  refuses or whose owner parked, so that restart stays unreleased: where the gate attempted a copy of it, or took it at a rebuild, it refuses the `Start` or `Rollback`
  of every other release `busy` while it stands, and past the progress bound it halts `progress-unverified`.
  Step 7's abandon releases it; the proof that step needs for a live host whose owner parked:
  `TBD - BLOCKS EXECUTION`.
- A command whose reply is lost: `status.json` prints the gate's state, reason, counts, halt and installed release, and no id of an unreleased action and no command's decision; the readback of the gate's
  unreleased action ids and of each command's decision is `TBD - BLOCKS EXECUTION` (`Gate::unreleased`, the
  controller's action log). `Abandon` is idempotent by action id and may be sent again once its target proof is
  read again (step 7): an `Abandon` of an action its retry replaced abandons the retry, the first retry of that host, shard, kind and volume, and no other row under that retry's identity. A `Start`, a `Rollback` and a `Resume` carry their order (ORDERED) and may be sent again as the same command under the same order, behind the pre-send checks and the target proof of their step read again, to the gate that was to decide them or to a gate that took its record. Where that gate decided the original and no later order since, the copy reads the first answer and changes nothing, a halt that latched since included, so the copy is the read of a lost reply; where the original never arrived, the copy is decided in its place, on the gate as it then stands. Behind a later decided order or a floor the copy reads `overtaken`, which shows that the command will not apply and not whether it applied: reconcile the original command with the controller then, and if its outcome cannot be established,
  stop and escalate. No command goes out again under a new order from `gate.state` and
  `gate.reason` alone: a `Resume` under a new order clears whatever halt is latched when it runs. A `HostMove` and a `HostMoved` carry their move's identity and may be sent again to the gate that decided them: a copy acts on that move alone, and `Gate::host_moves` shows whether the move stands. A gate in a new process, and the gate of a reopen over a gate with no halt, holds no ended identity, so the controller sends no copy of a move's `HostMove` once it sent that move's `HostMoved`.

The controller (O-12, assumed): serial per zone, pins the color map, and honors held and halted states. This
runbook relies on each of those; if the controller issues in parallel within a zone, stop the wave rehearsal and
return to the owner.

Wave values (O-3) are named parameters with no number here: `{wave_hosts}` and `{wave_handoffs}` (the caps),
`{wave_window_us}` (the observation window), `{wave_progress_us}` (the progress bound), `{wave_hold_alarm_us}`,
`{wave_retry_us}`, `{wave_spacing_us}` and `{wave_authorization_us}` (the longest life of an authorization: the most its `until_us` may lie above the gate's clock at the tick that takes its command) (`rollout::Bounds::new`). `ZoneLoop::open_deploy` refuses an open `Life` whose `{wave_authorization_us}` is at most one tick of the loop (`OpenRefusal::Life`). `Bounds::new` refuses a `{wave_hold_alarm_us}` below `{wave_window_us}`, since a good restart reads its first evidence one window behind its admission. No code holds it to the longer gap, which the site sizes: a good wave takes no step from a canary's basic evidence to its first checkpoint, so the bound stands above the longest time that an owner of the site takes from its open to that checkpoint, with one report period and one tick, and above `{wave_spacing_us}`. A bound below that raises the alarm over a good wave. Report freshness is the loop's
`fresh_periods` times `report_period_us`. A `{wave_progress_us}` below the time a standby's takeover takes behind the loss of its owner's host halts the wave `progress-unverified` ahead of that takeover, and step 5 then reads the reason whose line has the fewer ways on; one restart of the reconciler makes that takeover up to 695 s later ([RB-control-plane](RB-control-plane.md), What the code does). A rehearsal that needs an unset value reads `TBD - BLOCKS EXECUTION`.

`{wave_authorization_us}` bounds one wait, once the controller sends no renewal: that for the end of the authorization that the gate holds, which lies at most `{wave_authorization_us}` above the gate's clock at the tick that took the last command which installed one (`Gate::start_head`). It bounds no safe return. The gate refuses a `Rollback` of another release id `busy` while a sent restart stands unreleased, past that end as ahead of it. Where no proof of step 7 fits the restart, its `Abandon` goes out only behind that end, for an action whose id and target are verified ([RB-emergency-stop](RB-emergency-stop.md#step-2-let-the-authorization-lapse-and-abandon-the-unreleased-actions) step 2), and the proof behind it that the request can no longer act has no timeout (that runbook's step 4). In 656 runs of the zone loop, a probe that this tree does not hold, on `main` at `499f1ac11c4e`, the rollback brought back a shard that the target had opened cold, and that no proof fit, at 1,850 s under a life of 30 minutes and at 14,450 s under one of four hours. Proof 5 of step 7 ends that wait for a restart whose own host serves the shard at a later attempt, a cold open among them. The shorter life still shortens that wait for a restart which none of the five proofs fits, as one whose owner parked on a live host, and for [RB-emergency-stop](RB-emergency-stop.md), whose stop is no faster than the authorization's remaining life. Its price is the renewal. From the tick whose clock reads at or above `until_us`, an unfinished wave admits no restart and delivers no copy of an unreleased restart's request (`Started::current` and `fn deliverable` in `failover/rollout/gate.rs`), while the progress bound of each unreleased action runs on (step 3's Timeout), until the renewal that step 4 states for that hold. It reads `Held` with `authorization` only on a tick that reaches that check: a halt and each hold that the gate reads ahead of it show their own reason (`Gate::advance`). So under a life of 30 minutes the controller renews each 30 minutes at the latest, and a renewal that is missed stops the wave where it stands; `wave-held` tickets once the wave took no step for `{wave_hold_alarm_us}` or `Held` stood on every tick for that long (`Gate::alarm`).

Keep the count of hosts that report themselves unhealthy and `{wave_hosts}` at 2 or under in sum: a cap of 2 at the
most while no host does, and of 1 while one does. At three such hosts each standby that reads all three takes over on
no such report (`SELF_SUSPECT` in `host/agent.rs`), so a build that fails behind its first restart would leave each
shard it took with no owner. Where the sum passes 2, or the count cannot be read, send no `Start`, a renewal included,
and no `Resume`, and clear no hold behind which the gate would admit a restart or deliver one that it admitted.

A `Rollback` may install at any count, under a zone hold that a document shows read. The gate refuses each restart on
an unhealthy host (`host-unhealthy`), a rollback's as well, so behind the clear the rollback would restart the healthy
hosts alone. While the sum passes 2, clear the hold for it only where `{oncall}` and `{approver}` record why the wait
costs the shards of those healthy hosts more, as where the build that they run fails too.

The gate counts the hosts in flight and not the unhealthy ones, and an open gate keeps the cap it was opened with, so a
wave that still admits goes on past that sum. For such a wave `{oncall}` and `{approver}` weigh the operator's zone hold
([RB-zone-hold](RB-zone-hold.md)) at once. It stops the wave's restarts and each copy not yet sent, and with them each
fresh attach, each attach that a standby lacks and each replacement; it stops no copy already sent and no takeover by a
standby that is attached. Where a shard waits on such an attach, escalate to `{escalation_owner}` at once. The hold's
reason ends once the sum is 2 or under, or behind [RB-emergency-stop](RB-emergency-stop.md) step 2.

For a zone of three partitions set `{wave_hosts}` to 1. While two hosts in flight load, the zone loop has no
recovery room on them and names a standby whose possible probers stand in one partition, which stays named and
leaves its shard with no owner once the owner is lost
([the partitions a zone needs](../../agents/reconciler.md#the-partitions-a-zone-needs) gives the layout rule and
the runs behind this bound).

The host cap counts the zone's own rolls. A host whose report shows an owner in its roll, an entry with `entries.roll_active` true, is a host in flight while the report shows it, as a host with an exit in progress is (`Gate::flight`), and the gate admits a restart only where the flight with the restart's host stands within `{wave_hosts}` (`room`): the cap bounds how many hosts are down at once, whoever took them down. In a zone of `H` hosts with `n` owners a host, where each owner reads the flag for `r` seconds in each `P` seconds, its tenure, and the owners' rolls fall independently, `H x (1 - (1 - r/P)^n)` hosts stand in their own rolls on a mean tick. A `{wave_hosts}` that stands above that count by the hosts the wave itself may hold at once gives the wave its places on a mean tick. The gate holds no second cap for the wave's own hosts: on ticks that show few rolls the wave itself can hold up to `{wave_hosts}` hosts. So `{wave_hosts}` also stands at or under the count of hosts that the zone may have down at once. Where the rule asks for more than that count, the cap stays as it is and the wave is escalated. Where the zone's own rolls stand above `{wave_hosts}` on a mean tick, a wave goes on only in the ticks in which fewer hosts roll than the cap: this rule and the bound of 2 on `{wave_hosts}` above cannot both hold there, and the way on is fewer writes, which lengthen each tenure, or that escalation. At a cap of 1 the gate admits a restart only on a tick that shows no owner of the zone in its roll, a share `(1 - r/P)^N` of the ticks for the zone's `N` owners. The rule gives a zone of three partitions no higher cap: such a zone keeps its cap of 1, and a wave that waits there is escalated.

The flag reads true while the owner's roll runs, from its start to the restart of the tenure or the resume in place (`restart_active` in `host/duties_roll.rs`). A roll that takes its tenure's standing checkpoint runs no checkpoint pass, and a roll that finds no checkpoint of its tenure within half the delta blocks of the journal's head runs the pass first, so its `r` holds that pass's time ([how a tenure ends](../../sizing.md#how-a-tenure-ends)); [how many owners a rate of changes takes](../../sizing.md#how-many-owners-a-rate-of-changes-takes) gives an owner's tenure.

No cap gives an admission on a tick whose flight holds the owner's host and the standby's host of one shard record together: `room` refuses every admission there `owner-in-flight`, and the restart of that pair's owner host `standby-in-flight`. So where the zone's own rolls put such a pair in flight on most ticks, the wave waits on them at every `{wave_hosts}`, and fewer owners a host, a longer tenure or a shorter roll are the ways on, each the planner's.

A wave that waits on those rolls reads `Verifying` with `host-cap`, or with `busy` where the candidate's own host shows the exit or the roll, and `Held` with `owner-in-flight` or `standby-in-flight` on a tick whose flight holds a pair. It latches no halt for an admission it does not make: the progress bound counts an admitted action alone (step 3's Timeout). `wave-halted` reads a halt, and `wave-held` reads this wait: it fires once `{wave_hold_alarm_us}` has passed with no step of the wave, under `Held`, `Verifying` and `Admitting` alike, and once `Held` has stood on every tick for that long, whatever step the wave took under it (`Gate::alarm`). A step is the wave's install, the admission of one of its restarts, save one in the place of a restart that its owner outran, and a restart that reads basic or full evidence; a renewed authorization and a handoff are none. `status.json` prints no count of the flight: the count is the reader's own, of the hosts whose reports show an exit in progress or `entries.roll_active` true, beside the hosts that the gate holds in flight by its own actions, moves and slots (`Gate::flight`). `{wave_hosts}` is the site's value, and a gate takes it at an open of its deploy phase alone (`ZoneLoop::open_deploy`), for a standing wave at the reopen over a gate with no halt, under that reopen's approval (step 3).

The figures behind the rule are no zone's. They are of a probe that this tree does not hold, run over the gate's test fixture (`World` in `failover/rollout_tests/mod.rs`): scripted reports, a tick each 10 s, 45 hosts in two colors and 219 owners, each host's shards standing by on the next host of the other color. With each owner's entry reading the flag for the last 5.74 s of a tenure near 101 s, the flag that a simulated owner read on an earlier build, ahead of the roll that takes its tenure's standing checkpoint, 11.11 to 11.15 hosts stood in their own rolls on a mean tick, where the rule gives 11.15. At a cap of 1 the wave admitted 0, 0 and 1 of its 219 restarts in 100,000 ticks, three seeds, where the same wave with no roll ended in 659 ticks; with a place for every host it ended in 4,245 to 4,453 ticks against 236, and in 96,739 to 98,103 where a host's shards stood by on different hosts. With a flag of 0.1 s in each 300.3 s the wave at a cap of 1 ended in 672 to 675 ticks. No tick of any cell read `Halted`. No owner ran beside the gate, the scripts set an entry's roll flags and no exit in progress, so the handoff cap had no part, and no run read the flag's length on this build.

### The code at step 1

- **Action:** The descriptor's configuration digest and policy number are read by no check of the gate and by no other code of this tree (`Release::configuration` and `Release::policy` in `failover/rollout/gate.rs`): for a release today they are a part of its identity and nothing more.
  A `Start` whose target leaves a link version of a reported build unread reads `Refused` with `incompatible`: the restarted agent would take no status of the owner processes that still run.
  An agent left on the earlier build nominates no process whose statuses it refuses: each shard whose standby runs in such a process has no takeover until the agent has moved, and the standby on another host takes a shard over only where that host's agent reads its own processes.
  An agent whose build seals report schema 12 counts each status that is refused for its link version in `other_version_statuses` of its report's host part, and the row `statuses-other-version` of [RB-route-deploy](RB-route-deploy.md) fires on a rise of that count, which tells a process that is ahead of its agent from one that is absent; an agent of an earlier build states no such count. No program of this tree hands the supervisor's count of refused statuses to the agent's turn yet (`StatusCell::take_other_version` has no caller outside the cases), so on this tree the count does not rise and the row does not fire: `producer-missing` alone shows such a process.
  The gate's install check reads the digests of the fresh reports alone. On a later tick a gate that holds an unfinished wave or an unreleased action halts `digest` where a fresh report names a build that the release lists no set for, and `incompatible` where that build's listed set fails the comparison, as it does once a report that was stale at the install is fresh; a build whose listed set passes halts nothing, a halt that already stands keeps its reason, and so does a reason that the tick reads ahead of the reported builds (`Gate::latch`; the cases of `failover::rollout::tests::ways_on`).
  A rewrite keeps a single-reach shard record in format 4 under a build that declares writes of formats 2 to 3, so the record can outlast every report of the build that first wrote it.
  A build of this revision declares writes of shard formats 2 to 7, the format its owner's bump keeps on a stored single-reach record included (`failover::rollout::tests::gate::the_format_table_reads_from_the_codecs_and_admits_itself`), so the gate refuses that target beside it.
  A volume record names its shard in format 4, or in format 5 where one of its pairs states its limits, and formats 2 and 3 lie inside the volume read range a build of this revision declares, formats 2 to 5: the gate's comparison and the stops on a format pass a store whose every active volume reads so.
  No shipped binary creates a first volume on this tree (the same step), so a count above 0 shows a record that no shipped binary made.
  An owner writes the cut and the suffix ends of its shard record, and it attaches its device before it writes them, so the second list holds each build that ran as an owner.
  The target stores no record of that format, and an owner's first write over the record keeps its format, so no owner under the target takes a tenure over the record: the shard serves no hit behind its owner's restart, and each rerun ends the same way.
  An owner under a build that holds this revision's limit check against a last LSN of `2^32 - 2` parks at its first record check with no write (What the code does).
  A record whose chain ends at `2^32 - 1` is stored in format 2, 3 or 4 and is no such record: it passes the target's limit check.
  The gate judges each restart by the stored format its tick's survey read, and step 2's hold is what keeps a record from turning wide behind that survey (What the code does).
  A volume record in which a standby's pair states its limits is stored in format 5 and stays in it under every write that keeps the pair, and the gate's comparison refuses a target that reads volume formats 2 to 4 only while a reported build declares writes of format 5 (`rollout::compatible`).
  A standby that a build of this revision starts on an `ebs` volume states its limits, as it enrolls or in its first view period over a pair that is already enrolled, so the first such standby of a volume moves its record to format 5.
  No shipped build writes a format-4 record of single reach at attempt zero with a label: such bytes come from a hand-planted record, a fixture or a build of an unmerged commit.
  The suffix bound is a second row between two host builds (`Family::SuffixBound` of the declared set): a build writes the version of the most that its log records above a settled cut, 1 for the payload of 1,027 delta blocks and 2 for every delta block of the region, and reads each version whose suffix its warm start charges in full, so the gate refuses a `Start` and a `Rollback` `incompatible`, with that family, where the target or a build that a fresh report names reads version 1 alone and the other writes version 2 (`rollout::compatible`).
  A zone whose builds read version 1 alone takes no wave to a build that writes version 2, since no build that reads versions 1 to 2 and writes 1 stands between them: that zone starts anew at a build that declares the family. The line that [RB-activation](RB-activation.md) step 11 appends for a build that records every delta block of the region reads versions 1 to 2, so a zone of such builds that also read host report version 12 takes the wave.
  The comparisons with one target show nothing of a pair of reported builds, so each pair is the operator's to read in step 1.
  Where the zone's hosts run two builds, the read range of each holds the version that the other writes in the line `family=SuffixBound`, or the wave ends as it does for the generation wait's line; for a build whose printed set holds the generation wait's row and no such line, [RB-activation](RB-activation.md) step 11 states the line to append.
  The gate holds no restart and no handoff over a form that an earlier build left on a volume: it compares the builds at the two ends of one exit by their declared ranges, reads no device, and no record names the version of a checkpoint slot or the build of the process that loaded it.
  The stop on a record header or a clock contract version holds those forms by the second list: a device that the zone retains may hold a cached record, a suffix block or a root's deadlines of a version that a listed build wrote, an entry whose kind reads unknown among them, which a target that reads another range does not decode.
  Each build of this revision reads and writes record header version 3 and clock contract version 2 alone, so between two builds of this revision that stop ends no wave.
  The read of the `checkpoint:` lines: `kestrike-record 'shard#<shard>'` prints `checkpoint: slot <slot> session <session> capture <capture> units <units>`, or `checkpoint: none` ([reading a store record](README.md#reading-a-store-record)), and the record's own session is its `generation:` times 4,294,967,296 plus twice its `attempts:`.
  A line that reads `none` shows no slot. A line that names the record's own session shows a slot of the version that the running owner process's build writes. Where that build is not shown, or writes a version outside the target's read range, the shard's restart meets the start over an unread version that this section states, and no wait changes it: record the shard as one that may open cold, or restart its owner first on a build that reads that version and writes one that the target reads, and wait for its next checkpoint.
  A line that names another session shows a slot that an earlier tenure wrote, whose version no record states: that shard's restart can start the target over a slot of a version it does not read.
  Such a start loads nothing from the slot and serves no entry of it: its warm load ends `entries.metadata` `unloadable` with `entries.load_refusal` `stale-write` and the cause `saved`, over a slot of one unit at unit 0's content check and over a slot of several units the same way, and where its composition calls the cold fallback and the fallback's conditions stand, the shard record names no checkpoint behind it and the next incarnation opens cold, with the shard's warm set lost ([RB-rollback](RB-rollback.md#what-the-code-does) states both); where a condition fails, the start holds with the checkpoint named.
  Wait for the owner's next checkpoint: a serving owner whose record names another tenure's checkpoint starts a capture pass at the 60 s time ceiling of its capture policy at the latest, once it is ready (`CAPTURE_CEILING_NS` and `checkpoint_current` of the owner's capture duties), and behind its Publish the line names the record's own session.
  Where the owner's captures never publish, go on, and record the shard and that its restart may open cold.
  The read ends no wave and bars no return from a bad build.
  The gate reads no build of an owner process and holds no host to the order of its agent's restart ahead of its first owner process. An agent left on the earlier build refuses each status of a restarted owner at its version check: its report goes on with no entry of that owner's volume, `producer-missing` fires over three reports, and past the restart grace of 60 s the host's heartbeat reads unhealthy, so the standby on another host takes the shard over.
  An agent on the target that seals no report reaches every shard of its host: its move stands ahead of the host's first owner process, where the gate holds no canary. In 656 runs of the zone loop, a probe that this tree does not hold, on `main` at `499f1ac11c4e`, with four shards a host and each agent moved just ahead of its host's first restart, each shard of such a host went to its standby by a takeover while its owner served, four shards at one host, and the wave reached 16 shards at a cap of 4 and 32 at a cap of 8 ahead of its halt `takeover` at 660 s. A report's `writer.boot` is the nonce that its writer drew at its start (`WriterId`), and another boot than the host's last one ahead of the move shows no moved agent: a delayed report of an earlier boot reads fresh once (`a_delayed_report_of_another_boot_stamps_once_and_the_live_boot_stamps_again` in `failover/zone_loop_tests/evidence.rs`), and a restart of the build that the agent left draws a nonce too. `build.digest` is the digest of the executable of the process that seals the report (`BuildIdentity::running`), so the moved agent's report is the one that names the build it moved to. A report of an earlier run of the target build, sent late, names that digest too, so the digest alone shows no moved agent: `sealed_at_us` of a report is its writer's wall clock at the seal, and a report sealed behind the move reads it later than the host's clock at the move, except where that clock stepped back between the move and the moved agent's first seal: a writer stamps the higher of its wall clock and its last stamp, and a new writer has none (`Envelope::new` and `Envelope::slot`), so its reports read at or ahead of the move until the clock passes it, and the check holds the wave meanwhile. Where that clock stepped back ahead of the move, a late report passes both reads, so step 1 asks for two reports of one boot that none ahead of the move named. Two late reports of a run of the target that nobody read, sealed ahead of such a step, still pass: no program of this tree prints the boot that an agent drew at its start, which would tell them. While no owner process of the host has moved, an agent that restarts onto the build it left reads the statuses that it read ahead of the move. Those runs made no such return, and no read of this runbook shows whether a takeover that began under the silence stops behind it.
  The gate restarts a host and changes no owner file, so a host restarted with its file unchanged ends its start as a fault at the vetting of the volume record. The two plans' delta regions are equal through 128 entries alone: a plan of this revision lays out four delta blocks a key, at least 256 and at most 16,384, where the plan before it laid out at most 1,024, so a volume record of more than 128 entries that the other plan laid out has no `keys_max` under the target.
  A build can charge a sizing more than the build before it, so the target can refuse a file that states the least `engine_bytes` that the running build printed, or one that omits the key at the most keys that build admitted. The wave restarts an owner onto such a file, its start ends with status 2, and its supervisor starts it no more.
  The host's table of owner budgets came with the commit `0e6cccb429`. Owners that ran together on a host under a build from before it are each held, at their next start under the target, to `MemTotal` with the entries of the host's running owners, and one whose bytes pass it ends its start with status 1. An owner that still runs the earlier build makes no entry and is not counted.
  A displaced owner on a single-reach device serves for at most the window ceiling of its build, and its successor on another host waits the generation wait of its own build; a displaced owner of one build and a successor of another can meet while the wave stands.
  The first build whose declared row for the checkpoint unit reads version 3 declares writes of version 2, and it is the floor behind each writer of version 3.
  A build of this revision declares writes of checkpoint unit version 3, and the gate's comparison refuses it beside a build whose declared row for the checkpoint unit reads through version 2, in both directions (`failover::rollout::tests::gate::the_gate_refuses_a_wave_and_a_rollback_between_this_build_and_a_build_that_reads_through_version_2_alone`): the gate starts no host on this revision beside a host whose reported build it cannot hold to a row that reads version 3 (`failover::rollout::tests::gate::the_gate_starts_no_host_on_this_build_beside_a_host_whose_build_it_cannot_hold_to_version_3`), and a rollback from it ends at a build that reads version 3, which loads the slots of this revision warm.
  A pass of the rollback release's reads keeps no later writer out, and RB-rollback makes its own reads ahead of any `Rollback`.
  A build of this revision declares reads of watermark log formats 2 to 3 and writes of format 3, and the gate's comparison refuses it beside a build that reads format 2 alone, in both directions (`failover::rollout::tests::gate::the_watermark_writer_is_admitted_beside_the_bridge_and_refused_beside_format_2_alone`): the floor of a target behind a build that declares writes of watermark log format 3 is an artifact whose declared row for the watermark log reads format 3.
- **Expected invariant:** A build of this revision refuses to decode that record (`CodecError::Field`), at its create and at every read, and it reads an unlabelled record at attempt zero and a labelled record at a positive attempt.
  A build of this revision declares writes of shard formats 2 to 7, and the check refuses that target beside it.
- **Deviation:** The gate itself stops only some of them.
  It holds on `holds.warm_up`, `holds.zone_host` and an incomplete `complete.store`, `complete.instances` or `complete.volumes` (`ZoneLoop::gate_view` in `failover/zone_loop/deploy.rs`), and it halts on a `client` other than `Admitted`, on a shard that reads `ReplacementHeld`, and on a shard that reads `Replacing` on the tick its correlated hold comes due: a confirmed loss beside another impaired or lost volume over a receipt that is neither held nor released (`plan::hold_due`, which `ZoneLoop::gate_view` reads as the blocker `CorrelatedHold`; `Gate::halt_input` in `failover/rollout/gate.rs`).
  A retirement request or a host hold halts it only on the shard of a watched action.
  Before that, the gate refuses the candidate of a host that owns a shard in another state than `Protected`, or a shard whose record names no standby, as a record of `Instance` or `Attached` reach does (`standby_of` in `failover/rollout/grade.rs`), can admit under a host hold the restart of a `Protected` shard whose record names a standby, where the candidate's other checks pass (`standby_ready` in `failover/rollout/gate.rs`), and then halts on the tick after, and does nothing for a shard another host owns.
  The operator's zone hold of the directory that a tick admits is an input of the gate, which holds on it (`operator-hold`, step 4), and `holds.operator` publishes the last admitted directory's; `complete.reports` is none; a host with no report at all holds it `rebuilding` through another input.
  No read of that record succeeds under a build of this revision.

### The code at step 2

- **Precondition:** `Gate::delivers` asks for an installed wave of the restart's release and reads no color of it, so on a gate with no wave the accepted `Start` of a color lets the restored restart leave once its delivery checks pass. Where it is not the release's first logged restart, that one has to read full evidence first (`Gate::check`), and no logged row reads evidence inside `{wave_window_us}` of the rebuild (`graded` in `failover/rollout/grade.rs`): until then the gate reads `Verifying` with `canary`. `Gate::start` refuses a later color `order` there while a restart of the release stands unreleased, and the first color of the order meets no such check. Evidence of a finished restart comes back from its logged row alone: a shard of the first color whose row the log lacks is restarted again (`Gate::candidates`). The restored restart's bound runs from the rebuild, under a halt and under a hold too (`Gate::staged`), and no alarm comes ahead of its end. `Gate::delivers` refuses the restart `stale` while a host of the zone holds no fresh report that names a build and no other unreleased restart (`Gate::unknown_build`), and `Gate::start` reads no such host, so the `Start` then installs the wave and sends nothing while the bound runs on. A copy that left inside the bound can still verify the restart past it, and one `Resume` then ends the halt.
- **Target proof:** A release names no zone and a color order, not one color.
- **Action:** While the installed wave's authorization stands and the wave reads neither `Halted` nor `Done`, each deploy phase can admit the wave's next restart or a resumed restart's retry and deliver a restart's request (`Gate::advance`, `Gate::deliverable` in `failover/rollout/gate.rs`), and a delivered request can restart its host onto the target whose check failed or whose stop holds.
  A phase that admits nothing can still deliver: it sends the first copy or a resend of a restart that an earlier phase admitted.
  The gate's commands hold no halt and no suspension (`Command`), and a halt latches from the gate's inputs alone (`Gate::latch`).
  A build of this revision declares writes of shard record formats 5, 6 and 7, so a target built at this revision meets that condition where a reconciler build of the zone, or a reconciler executable its deployment can start, declares shard record writes that end below 7.
- **Expected invariant:** Behind that wait the canary is admitted where no hold, halt or other refusal stands ahead of it, and a later admission on its host spaces it again.

### The code at step 3

- **Action:** A `HostMove` that the gate accepts ahead of that `Done`, as one decided on the tick of the `Start` or on the tick a host finishes, takes one place in the flight, and where that place was the last one the wave's next restart waits `host-cap` until a place is free again, as the move's `HostMoved` frees its host's.
  The flag shows ownership alone, and a repeated `HostMove` answers `Accepted` ahead of every check, so neither shows that the owners the host stands by for can lose it: the list's `refusal` is the gate's reading, on its latest tick, of the checks a first `HostMove` runs for them (What the code does).
  A rebuild that the gate refused changes no row or move of the gate and returns it to its rebuild wait (`Gate::rebuild`), where a tick that fits reads `Held` with `rebuilding` ahead of a latched halt (`Gate::advance`), a tick refused at the kept-baseline bound reads `Halted` with a latched halt's reason, which is that tick's reading (`Gate::refuse`), and the loop reads every host as under a move (`ZoneLoop::moving`).
  A restart of an earlier install gives a later one no credit.
  The gate of that rebuild holds no order: it holds the floor of its loop's first open, so each command of an earlier loop reads `overtaken` there, a copy of a decided one included (ORDERED).
  Until that open and its rebuild the successor gives no host a new role, and it sends no request until the `Resume`.
  The gate of a reopen over a latched halt keeps all three, as the rule on a reopen below states.
  The loop holds the halt in code beside this procedure: the new gate takes the halt that the gate it replaces latched (`Gate::succeeding`), and keeps it until a deploy phase of the new gate decides a `Resume` `Accepted` or installs a `Rollback`, so the halt outlasts the reopen and step 6 ends it.
  Until its rebuild succeeds a deploy phase of the new gate reads `Held` with `rebuilding` (`Gate::advance`), and behind the rebuild it reads `Halted` with that reason.
  A survey's status reads the loop's cached outcome, as above: `Held` with `rebuilding` from the reopen until a deploy phase or a survey replaces it, and `Halted` with that reason, ahead of the rebuild too, from a survey whose zone view, census or required store read fails or that leaves a shard unread (`Gate::unobserved`).
  Over the presumed halt of a gate whose first rebuild never succeeded it is a new gate that holds that halt alone: its rebuild takes the controller's record and log as a first open's does, and no bounds refuse that reopen `Unfit` (`Gate::succeeding`, `Gate::fits`).
  It holds that gate's halt; its installed release with the authorization, the colors recorded done, the hosts recorded finished and the wave's members; every row in that gate's order, a handoff's receipt included; its recorded owners and their marks; its names; and each move, a standing one with no time and an ended one's identity.
  Behind its rebuild the new gate so answers each command as the gate it replaces would behind an `Abandon` of each row that the rebuild's log leaves out, but for the order: the rebuild ends such a row ahead of the next tick's grading, and an `Abandon` of that tick ends it behind that grading.
  The next fitting tick reads each handoff that the rebuild ended once more (`Gate::begin`, `Gate::grade_all`).
  A handoff among them that the phase sent explains no ownership of its target: that tick reads the target's ownership as a takeover in two cases, where the stored shard record first names the target as owner on that tick, and where the gate's own record of owners held the target as the shard's owner ahead of the rebuild and the gate had read the handoff neither refused, resumed in place nor taken over (`Gate::sent_to_owner`), so the gate of the reopen halts `takeover` once behind its `Resume` where the gate it replaces halts for none behind an `Abandon` on the tick that reads the target (`Gate::explains`).
  In the second case the gate reads no change of the stored shard record: the reading comes from the handoff's row and from the gate's record of owners, which names the target; the controller's last read of `ZoneLoop::handover` names it too where that read stands behind the tick that recorded the target, and step 6 states the way on.
  A `Resume` that the tick of the reading decides leaves that halt latched.
  An installing `Start` or `Rollback` of that tick ends it in the second case alone: a record that first names the target on that tick still halts `takeover` behind the install.
  Under a standing `takeover` halt the gate notes nothing for the second case, so a `Resume` on a later tick ends that halt with no further one.
  Where the ended handoff reads complete on that tick, the tick records the target as owner and releases the handoff as verified, so it takes no place of the handoff cap.
  It reads complete where the row holds the readings that release a transfer, the outgoing owner's reported exit and the target's lineage recovery, whichever ticks read them, no report reads against it, the record names the target at the admitted generation, two attempts or more above the admitted count, and a fresh report of the target shows its entry of the shard in present service (`Admitted::completes`).
  The row releases no slot, so that reading asks for no healthy grade, and for no standby where the record names none; a standby that the record names has to read ready and write the record's stored format on that tick.
  A tick that holds no fresh report of the target reads no completion and no wait, whatever readings the row kept, so a handoff that completed behind such a tick latches `takeover` behind the `Resume` (step 5).
  A handoff that the gate counts as sent waits where its row holds a reading of the target's lineage recovery and none against the handoff, the record names the target, the tick's grade reads nothing against the handoff, and a fresh report shows the target's entry out of present service: that tick halts for nothing of the shard, and each later fitting tick reads the handoff again, to a completion or to a takeover (`Gate::grade_all`).
  A restart that the rebuild ended is graded once on that tick, and a takeover that its host's report then first shows halts `takeover` as the handoff's reading does.
  A tick refused at the kept-baseline bound ahead of that tick halts for nothing of a row that the rebuild ended.
  It compares the owner of a shard whose handoff the rebuild ended, sent or not, with the owner that the last refused tick read for that shard, or with the owner that the gate recorded ahead of the handoff where no refused tick has read one, and latches each change as taken, but for the one step of a handoff that the phase sent, from the recorded owner to the handoff's target at a later attempt of its admission generation (`Gate::refuse`, `Gate::stepped`).
  It keeps the owner that the gate recorded ahead of the handoff, so the fitting tick judges the handoff against that owner, also where the shard's generation moved on a refused tick (`Gate::awaited`, `Gate::taken`).
  It grades the row, and where the grade reads a takeover that no earlier tick latched for that row, and for a handoff that no tick has read resumed in place either (`Admitted::clean`, where a restart asks `Admitted::unlatched` alone), it latches the row as taken: the fitting tick then latches `takeover` for it, whatever its own view shows, or, while a halt of another reason stands, takes the latch and shows the standing halt, and `takeover` latches on the tick of the accepted `Resume`, unless another reason halts that tick, and then behind the `Resume` that ends that halt (`Gate::refuse`, `Gate::grade_all`, `Gate::latch`).
  The gate reads no other report of a row that the rebuild ended, and a delivery check ahead of that tick reads the rows as that tick will (`Gate::deliverable`).
  Ahead of its rebuild a fitting tick decides an `Abandon`, a `Resume` but for one on a gate that shows `halted` and has completed no tick behind a rebuild that succeeded, which reads `rebuilding` (step 5), the `HostMoved` of a move it holds and each copy of a command it holds, and answers `rebuilding` to a `Removed` and to each `Start` and `Rollback` under a new order, an earlier color's among them.
  A gate that has completed no rebuild answers a `Resume` under a new order `rebuilding` as well, with no halt latched too, and keeps the order open (ORDERED).
  A `Resume` that it decides `Accepted` ends the halt, and behind its rebuild the wave then goes on under the authorization the gate holds, while that is current, with no new `Start` or `Rollback`.
  A `Rollback` that is a copy of the highest command the gate decided, or one of an earlier color of the installed release, installs nothing and leaves the halt, ahead of a `Resume` and behind it (`Gate::ordered`, `Gate::start`).
  The installed release's id names its descriptor, as on the gate it replaces: behind the rebuild a `Rollback` of that id under another descriptor, and behind a `Resume` a `Start` of it, reads `authorization`, and a rebuild whose log holds a restart of that release toward another target returns `RebuildError::Release`.
  A logged restart of another release id is restored beside the wave's rows, as on the gate it replaces.
  A logged row under the identity, fields and logged time of a row the gate holds changes nothing of that row.
  The gate checks each logged row's form ahead of that comparison, up to the first row it refuses: a row that carries a boot of sixteen zero bytes or the sequence 0 from the host report its admission read refuses the rebuild `Malformed`, a copy of a held row too, and a row of sound form that differs from the held row in a field or in that time refuses it `Conflict` (`Gate::staged`).
  Ahead of that rebuild the gate decides an `Abandon` and a `Resume` as the gate it replaces would, an `Abandon` of a replaced restart ending its retry.
  In the rebuild wait the latch behind a `Resume` that ended a halt reads the progress bound and a second resume as a rebuilt gate's latch does (`Gate::action_halt`), so the halt of an action that still stands unverified past that bound latches again on that tick, a further reopen keeps the gate, and one `Resume` ends that halt once the action is verified or abandoned.
  The gate of a first open that named the gate before it read holds no halt until its first rebuild, so a reopen over it gives a new gate, and one that named it unread holds a presumed halt from its open; a gate that a reopen left in its rebuild wait can hold the halt of the gate before it, since a second reopen ahead of any rebuild keeps the first one's.
  The loop holds that in code as well: `ZoneLoop::open_deploy` refuses the reopen `Queued` while one of the three waits in the queue of an open phase whose gate holds no halt, and the refused open leaves the phase, its gate and its queue as they stood (`OpenRefusal::Queued`).
  A deploy phase takes the whole queue and decides each command of it (`ZoneLoop::deploy`, `Gate::tick`); a `ZoneLoop::actuate` that runs no deploy phase leaves the queue as it stood.
  A survey can write it ahead of the first deploy phase of a reopened gate and behind a rebuild as well.
  A `ZoneLoop::actuate` that returns a `Discard`, or whose survey's zone view failed, runs no deploy phase and leaves the queued commands waiting, so `ZoneLoop::deployed` behind it returns the cached outcome as that call found it: the earlier phase's, with that phase's decisions, only where every survey since that phase read whole.
  A repeat of that log meets the same refusal while its cause stands: the gate's rows, moves, recorded owners and records, which the gate of a reopen over a latched halt holds as the gate it replaces held them.
  The status of a survey that reads whole behind that rebuild and ahead of the first deploy phase behind it shows the loop's cached outcome as it stands at that survey (`status` in the loop's deploy phase, `ZoneLoop::deployed`): the outcome of the last deploy phase, which ran ahead of the rebuild, the one that a later survey wrote where it did not read whole (`Gate::unobserved`), ahead of the rebuild or behind it, or `Held` with `rebuilding` where nothing has filled the cache since the open.
  It shows a latched halt or `Held` with `rebuilding` alike, and no outcome of a deploy phase of the rebuilt gate.
  An earlier rebuild that succeeded does not stand behind a later refusal: a refused rebuild returns the gate to its rebuild wait (`Gate::rebuild`), and until a rebuild succeeds the gate admits and delivers nothing and reads a `Start` or a `Rollback` that would install a wave `rebuilding`.
  A gate that had rebuilt keeps its rows, its wave and its records through that wait.
  While it holds an unfinished wave, an unreleased action or a restart short of full evidence, each tick of its wait, one that fits and one refused at the bound, latches the first of these that it reads: an unhealthy grade or a blocker on the shard of a row it watches, a held replacement, the store client's alarm, a withdrawal, or a build the release refuses (`Gate::latch`, `Gate::passing`), and behind a `Resume` of a standing halt the progress bound and a second resume, as below.
  A tick of the wait that fits reads `Held` with `rebuilding` ahead of that halt, and a refused or an unobserved tick reads `Halted` with its reason (`Gate::advance`, `Gate::refuse`, `Gate::unobserved`).
  A tick of the wait that fits also reads each recorded owner as a fitting tick of a rebuilt gate does: while the gate holds one of the three it compares each listed shard's owner with the recorded one and latches `takeover` on a change that no handoff of the gate explains, a gate that holds none compares its kept owners alone, and either records each listed owner (`Gate::latch`, `Gate::remember`).
  A tick of the wait refused at the bound compares each recorded owner as on a rebuilt gate and latches the takeover it reads, but for a row that a rebuild ended, which each refused tick reads as stated above: it compares the owner of an ended handoff's shard with the owner read last and latches a change, the handoff's own one step excepted, and a takeover that it grades on such a row latches `takeover` on the first fitting tick, or, under a halt of another reason, on the tick of the accepted `Resume`, unless another reason halts that tick, and then behind the `Resume` that ends that halt.
  The progress bound and a second resume are read from the first fitting tick behind the rebuild that succeeds, and in the wait by one tick alone: a fitting tick that decides a `Resume` of a standing halt reads both behind that `Resume`, and where an unreleased action stands past the bound with no resume in place, or a retry resumed in place, it latches a halt again and still reads `Held` with `rebuilding`; every other tick of the wait, one refused at the bound included, reads neither (WAIT in `failover/rollout/gate.rs`, `Gate::tick`).
  The loop holds its side of that order by itself: a loop whose configuration names the controller gives no host a new role and flips no replacement from its own start until that rebuild has succeeded (What the code does), so a host under a standing move gains no shard from a loop that has yet to take the move.
  A write the loop sent ahead of the refusal whose store call returned unknown can still commit behind it.
  A status the loop publishes shows no halt that the deploy phase behind its survey latches: `ZoneLoop::actuate` runs the deploy phase behind the survey it actuates, and the survey's status reads the gate ahead of that phase (`status` in `crates/kestrike/src/failover/zone_loop/deploy.rs`): a survey whose zone view, census or required store read fails, or that leaves a shard unread, refreshes the loop's cached outcome (`Deploy::last`) with the halt the gate holds at the survey or `Held` (`Gate::unobserved`); every other survey reads that cached outcome, the last deploy phase's or one an earlier survey refreshed, and an open phase whose cache holds none reads `Held` with `rebuilding`.
  A halt that the deploy phase of the lost gate's last tick latched therefore reaches no status: the status of a later survey would read it, and the lost process takes no later survey, whether it stopped, crashed or was killed.
- **Timeout:** The status starts no count of a retry that waits at a cap: it names no retry, and a retry that resumed under a zone hold can meet the cap with no document that read `Held` with `resumed` ahead of it, since the tick returns the hold ahead of its retries (`Gate::advance`).
- **Deviation:** The count of step 3's Deviation, 4,096 unreleased actions, blocks each admission that would add an action. A release on an action's evidence clears the count alone: the flight's caps, the spacing and the gate's other checks still decide the next admission, and each action the gate holds still waits on its own delivery checks.

### The code at step 4

- **Action:** On a shard whose record states `Instance` or `Attached` reach `no-standby` does not clear: such a record names no standby (`standby_of` in `failover/rollout/grade.rs`), so no input of the wave ends that refusal and the wave restarts no host that owns such a shard.
  The decision of a `Start` or a `Rollback` reads no hold: one that the gate installs under the hold restarts nothing until a tick reads the hold clear; a command for an earlier color of the installed release reads `Accepted` and installs nothing on every wave; a copy of the highest command that the gate decided reads its first answer and installs nothing, as with no hold, and leaves the authorization the gate holds (ORDERED); a `Start` or a `Rollback` of the held release for the held color under a new order installs under the hold as with none (step 2), on a wave lapsed at a rebuild as on one that is not; `Accepted` alone shows neither an install nor its absence; a `Start` for a later color of the installed release reads `order` while the hold keeps the installed color's `Done` unrecorded; and a `Rollback` of another release reads `busy` beside an unreleased action, or ends a restart of which the gate attempted no copy, as with no hold.
  The tick that reads the hold clear goes on to the installed release's first restart with no further command where the authorization the gate holds still stands and its other admission checks pass; where that authorization ended under the hold, which `operator-hold` hides, the wave admits no further restart, and the tick reads `authorization` where it reaches that check (a color whose owners all hold full evidence reads `Done` ahead of it).
  The gate publishes that `store` where the first retry or the first candidate it reads is refused `store` or waits, and where it holds an unreleased action whose delivery that rule alone withholds; a first retry or candidate whose own refusal holds the zone keeps its reason in front, `no-standby` for one.
  `gate` in `status.json` counts the gate's actions and moves and names no candidate, no kept name and no kept owner, so no member of it tells the causes of `inventory` apart.
  The gate keeps a name past the entry that gave it, a report can drop the entry of a volume its host still serves, as the report of a restarted owner process can, and reports with no entry of the volume show nothing of its role, so the owner may be in flight.
  The comparison comes ahead of the tick's admissions (`Gate::tick`): while a handoff whose retry the gate refused `inventory` stands unreleased, the gate keeps that owner through the omission, and on a tick that halts `takeover` it admits no retry of that handoff; the retry waits for that `Resume`, and the gate checks it again on each tick from the tick that takes the `Resume`.
  The gate keeps that owner until a tick compares it: through an install of another release id or another color, through a tick that ends with no unfinished wave and no action unreleased, through the release's last color, and through a rebuild that takes the controller's record of the kept owners (BASELINE, What the code does).
  So the comparison is made under whatever wave is installed by then, and on a gate with no wave: such a gate reads `Halted` with `takeover` on a change and refuses a `Start` `halted` until step 6's `Resume`.
  A halt defers the comparison only where it prevents it (BASELINE, What the code does): where a halt stands on the tick that lists the shard again, or that tick reads a halt ahead of the shard, the comparison waits for the tick behind step 6's `Resume`, which can halt `takeover` in its turn.
  Where that tick reads its halt behind the shard, the gate compared the shard on that tick and no comparison waits.
  Where a `Start` of another color or of another release id reaches the gate on the tick that takes the `Resume`, the gate installs it and makes the comparison on that tick: on a change it reads `Halted` with `takeover` under the new wave and admits nothing until a further `Resume`.
  A `Rollback` that replaces the wave on such a tick is installed the same way, also over a standing halt, which it clears: the gate makes the comparison behind the install, and on a change the rollback wave reads `Halted` with `takeover` and admits nothing until a `Resume`.
  The flight's checks stand ahead of that read (`room` and `owner_ready` in `failover/rollout/gate.rs`): behind a restart of the gate's own on that owner's host the tick reads `host-cap` beside `Verifying` at the host cap, or `owner-in-flight` or `standby-in-flight` for the pair the flight would hold together, and not `roll`.
  Over a record that names no standby, of any reach, the bound roll starts where the owner's duties hold a composition of its next start, and no sooner than the least period behind the tenure's open (`roll_starts` in `host/duties_roll.rs`).
  Behind a rebuild that took the wave the installed authorization is lapsed, and the same renewal installs (step 2).
  A reported exit holds a host while in progress: a `withdrawn` or `waiting` exit beside `planned` reads ended once the record names another owner at a later tenure (`in_progress` in `failover/rollout/grade.rs`).
  While the other action has not resumed in place, its `{wave_progress_us}` (step 3) bounds the hold: the action is released on its evidence, resumes in place too, or the gate halts `progress-unverified` on the first tick past it ([step 5](#step-5-a-halted-wave), `Gate::action_halt`).

### The code at step 5

- **Action:** The texts on `expired`: it counts the members that had finally ended at the load; a member that ends behind the load, or that this load's reading alone judges ended, counts in `installed` and is not told by this count.

  A tick that is not refused for exceeding a bound grades each unreleased action on its reports ahead of its commands, on a halted gate as well (`Gate::tick` and `Gate::grade_all` in `failover/rollout/gate.rs`), so the tick that reads the report releases the action and the `Resume` finds no halt to latch.

  What the gate answered in the cases of `failover::rollout::tests::ways_on`, each with the canary as the gate's one unreleased action and the cause standing in a fresh report: a `Resume` reads `Accepted`, and the gate halts again in the same tick for the same reason. For `withdrawal` and `load-damage`, a `Rollback` of another release id reads `Refused` with `busy` while the halted restart is unreleased, and `Accepted` behind an `Abandon` of that restart (step 7). For `digest` and `incompatible`, a `Rollback` of another release id whose list lacks the reported digest reads `Refused` with `digest` behind that `Abandon`, and for `digest` one whose list holds a set for the reported digest reads `Accepted` behind it. The gate decides the format list ahead of `busy` (`Gate::start`), and these answers license no send: a `Rollback` goes out through [RB-rollback](RB-rollback.md) step 2 and an `Abandon` under step 7's proof.

  Each other halt reads a state that a later tick latches again while it stands: `replacement-held` and `store-regression` on each tick of a gate that holds an unfinished wave, an unreleased action or a restart short of full evidence; `restart-refused`, `load-damage` and `resumed-twice` once the gate holds the action's row again, by the record or by the log, a second resume only where that record held the first or a report shows it again; `progress-unverified` once that row has stood unverified for `{wave_progress_us}` behind the rebuild, which stamps each row it takes with its own time; `owner-ended` at the second further end behind the `Resume`, since the `Resume` starts the count at zero and an end that was counted is not counted again; and `withdrawal`, `digest` and `incompatible` under an installed wave alone, one that the record handed on or the next install.
  A `progress-unverified` halt also stands over an owner whose entry the report's codec refused: the seal leaves that entry out of the report (`Agent::seal` in `host/agent.rs`), so the gate reads no evidence of the action's shard from a host whose process runs. For that halt read the host part's `entries_refused` beside the absence of the shard's entry, as [RB-route-telemetry](RB-route-telemetry.md) reads it for `producer-missing`: the count is the number of entries that report's seal left out, and it names no volume.
  A gate rebuilt from an empty log with no record holds no wave and no action, so behind its `Resume` no tick reads a standing cause of that list until the next install, whose own tick is the first to latch it (`Gate::latch`).
  The gate of an open that named the gate before it unread also refuses, `overtaken`, each command at or below the order of that open's `started_s` with the counter 0 (`Gate::presume`), so no `Resume` and no `Rollback` of an earlier phase ends its presumed halt.
  The reason `withdrawal` has three readings. The grade of a watched action reads the entry of its serving host (`unhealthy` in `failover/rollout/grade.rs`). `Gate::host_halt` reads every entry of a fresh host that reports the release's target. The third reading is the halt of a pair: for each host with a restart of the installed release, unverified or verified, the gate reads the owner's entry of each listed shard whose record names that host standby, and halts on a withdrawal whose cause is neither the planned exit nor one that requests a flip (`pairs_among` in `failover/rollout/grade.rs`). That halt means that the wave restarted a host and the owner that this host stands by for then left service. That owner can run the build before the target, and its shard has no host in service while the withdrawal stands. The tick names no shard, so the entry is found from the records: for each host the wave restarted under the installed release, each shard record that names it `standby` ([reading a store record](README.md#reading-a-store-record)), the lowest shard number first, then the owner's entry of that shard. A `Resume` latches the halt again while the withdrawal stands. A build whose standby takes its pair's owner out of service does so at each further restart: where the same withdrawal shows on a second pair, or its cause is the target's build, the way on is a `Rollback` ([RB-rollback](RB-rollback.md)).
  `Handover` holds the gate's record in one private field and has no stored form, so a controller that starts in a new process holds its log alone and no `ZoneLoop::handover` reading of the lost gate ([the deploy controller](../../agents/deploy-controller.md), condition 3). `Gate::command` decides an `Abandon` under any halt, a presumed one included, and the bound of a row that a rebuild took from the log runs from that rebuild under the halt (`Gate::staged`).

### The code at step 6

- **Deviation:** The gate notes such a change on a tick that it begins engaged (`Gate::engaged`, `Gate::begin`): it holds an unfinished wave or an unreleased action, or with no wave a restart verified short of full evidence, or the rebuild ahead of the tick ended an unreleased action.
  It notes a change against a kept baseline whether it is engaged or not.
  It records the new owner of a shard with no kept baseline and keeps a kept baseline for the comparison behind the `Resume`, so a shard with a kept baseline that a fitting tick under the earlier halt reads under another owner, and that reads its old owner again by the `Resume`, halts the gate as well.
  Where a sent handoff of the gate explains the other owner (`Gate::explains`), the gate records that owner as the kept baseline (`Gate::remember`): the old owner's return behind such a tick halts the gate as well, a later tenure of the handoff's target halts nothing, and the record of owners that the controller hands a successor names that owner.
  A tick that the gate refused at its kept-baseline bound notes such a change as a fitting tick does, under the earlier halt and on the tick that latched it, and records no owner for it (`Gate::refuse`, `Gate::note`): a shard that reads its old owner again by the `Resume` halts the gate as well, and where the first fitting tick that reads the shard's record comes behind the latch of that `Resume`, as behind a directory that omits the shard, that tick halts the gate `takeover` once more where the record still names the other owner.
  The gate names no shard for that halt.
  The note also stands for a takeover that a report showed: a tick under the earlier halt, one that the gate refused at its kept-baseline bound included, graded the entry of a watched action's shard a takeover, and the record can name the same owner again by the `Resume`.
  The note stands as well for an unreleased handoff that the phase sent and whose target the gate holds as the shard's owner: a later tick under the earlier halt, one that the gate refused at its kept-baseline bound included, first read that handoff refused or resumed in place (`Gate::grade_all`, `Gate::refuse`).
  And it stands for a sent handoff that the rebuild behind a reopen ended: the first fitting tick behind that rebuild reads its target's ownership as a takeover unless the handoff reads complete on that tick (`Gate::explains`).
  It stands as well for a row that the rebuild ended, a handoff or a restart, that no earlier tick latched and whose grade a tick refused at the kept-baseline bound read a takeover: the first fitting tick latches `takeover` for it, whatever that tick's own view shows, or, where a halt of another reason stands on that tick, the tick of the accepted `Resume` latches it, unless another reason halts that tick, and then behind the `Resume` that ends that halt (`Gate::refuse`, `Gate::grade_all`, `Gate::latch`).
  Where the gate's record of owners held that target as the shard's owner ahead of the rebuild, the gate read no change of the stored record.
  A shard with a kept baseline is compared behind the `Resume` and can halt the gate again.
  Three changes stay silent, of a shard with a kept baseline too where its record names its old owner again by the `Resume`: a further owner change under a standing `takeover` halt, a report read against a handoff under that halt and the ownership of an ended handoff's target that the first fitting tick behind its rebuild reads under that halt, which that halt already states, each only where a later tick than the one that read it decides the `Resume`, since a `Resume` that the tick of the reading decides leaves `takeover` latched (`Gate::tick`); a change of the record's owner that only ticks refused at the gate's kept-baseline bound read under a standing `takeover` halt, but for a shard whose handoff a rebuild ended, whether the phase sent that handoff or not (step 3); and a change noted under a halt that an installing `Rollback`, or behind its `Resume` an installing `Start` of another release or color than the held wave's, then cleared, since that install decides over the zone as it stands.
  A `Start` that renews the held wave leaves the note, and its tick halts `takeover` (`Gate::start`).
  A `Rollback`, or a `Start` of another release or color than the held wave's, that the tick of the `Resume` decides behind it and installs clears the note ahead of that tick's second latch, so that tick latches no `takeover` for the note (`Gate::tick`).
  A takeover recovery in a report of a refused tick does not show which row latched a halt of step 6's second exception. A refused tick grades the report that is fresh on it, which can be one sealed ahead of that tick, against that tick's record and volume: a takeover recovery at the restart's admitted tenure, or in an entry that does not match that record, grades no takeover (`took_over` in `failover/rollout/grade.rs`), and the grade latches a handoff only where the gate had read it neither refused nor resumed in place, and a restart where no earlier tick latched it (`Gate::refuse`). The gate publishes no row's grade and no row's latch, whose read is `TBD - BLOCKS EXECUTION`.
  The equal owners of step 6's read also stand behind an owner change of an ended handoff's shard that only ticks refused at the bound read: where such a tick read another owner than the one read last, the one step of a sent handoff excepted, the first fitting tick latches `takeover` though its record names the recorded owner again (`Gate::refuse`), and step 6 returns that halt to step 5.

### The code at step 7

- **Precondition:** A restart that read basic evidence is no longer unreleased, and an `Abandon` does nothing for it.
- **Target proof:** The write is an exact-version compare-and-swap on the record version its certify committed at the action's `(g, E)`, and every later write raises that version.
  The gate's `Held` with `moved` is the retry check of the first resumed action or the canary check of a wave candidate (`Gate::advance`, `Gate::retry` and `Gate::check` in `failover/rollout/gate.rs`).
  Under proof 3 for a handoff, the record at a later tenure that names another host owner shows both halves of the Expected invariant: no copy withdraws the tenure the record has left, as that field's item below states, and the transfer write, which is computed from a read at the action's own tenure and commits by the compare above (`flip::transferred`, `Client::transfer`), commits no more. The gate reads such a record as an end of the abandoned request (`spent` in `failover/rollout/gate.rs`).
- **Expected invariant:** A terminated instance runs nothing.
  A stopped instance that starts again runs a new process, whose restart bumps `E` before it serves (`failover/restart.rs`), so a copy bound to the earlier `(g, E)` reads stale there (`Ledger::admit` in `failover/planned/request.rs`). Where the start ended the host's registration, that restart refuses `unheld` ahead of its bump and the record does not move.
  Under a `resumed-*` report, of a `moved` hold and of a `resumed-twice` halt alike, the operation stands in its owner's ledger at that tenure, where a later copy of it reads `Repeat` or `Consumed` and starts nothing (`Ledger::admit`); the action a retry replaced resumed before its retry was admitted and stands there too.
  Under a record that names another owner or generation than the action's, no copy withdraws the tenure the record has left, for a resumed and an unresumed action alike: a request starts only at the tenure it binds and withdraws only on a record that names that tenure (`Planned::requested` and `Planned::refusal` in `failover/planned/machine.rs`).
  The abandon frees no slot by itself: the action's host stays in the flight, and a transfer in the count, until a tick reads an end of its request, and until then the gate admits no action on that host and no transfer onto it (POSITIVE-RELEASE, What the code does).
  Where the tick that decides the `Abandon` reads the same evidence in its own view, the operation `resumed-*` in the owner's fresh report at the action's tenure under proof 2 and proof 4 or the record past the action's `(g, E)` under proof 3, the action leaves the flight on that tick and the loop sends no request for it.
  Where that view holds a stale report, the action stays in the flight and the loop sends its request until a later tick reads an end; where it holds no record of the shard, the action stays in the flight and the loop sends no copy until a tick reads the record at the action's tenure again.
  A host of the wave's color that holds a verified action of the installed release stays in flight behind that end while a shard it owns holds its slot, the abandoned shard among them while its record stands at the abandoned action's generation (`Gate::owes`).
  So the slot holds, beside the proof, against the admission of the host's partner while the request could still run.
  An abandoned canary stays its release's canary, so the release admits no further action in the zone (`Command::Abandon` in `failover/rollout/gate.rs`).

### The code at step 8

- **Precondition:** While the directory lists the shard and a tick reads its record at the action's tenure, the loop sends the abandoned action's owner its cancel request (POSITIVE-RELEASE, What the code does), so a host in service ends the request by its answer; behind the change the loop sends no further copy.
- **Expected invariant:** The gate reads those checks ahead of every `Accepted`, also for a shard it holds neither a kept owner nor a membership for.
  An accepted removal ends the shard's kept owner and its place in the membership of the installed wave, with a wave installed or with none (`Gate::removed`).
  It changes no action row, no canary and no name of a volume.
  The gate refuses the removal `busy` while an action of the gate stands unreleased on the shard, so no action log brings the removed shard's owner back at a rebuild.
  On a tick that still lists the shard it reads `busy` ahead of `unknown` while an action of the shard stands in the flight, unreleased or abandoned with no end read.
  A wave that the shard alone held reads `Done` in the deploy phase that decides the removal, where no hold or halt stands.

### The code at step 9

- **Precondition:** Across a step of the frame's version, a client and an owner on its two sides take no frame of each other, so each side loses the cache at the owners of the other until both stand on one version: a client's requests at such an owner end `OwnerUnavailable`, and the owner's host counts the client's frames in `other_version_frames`, whose rise fires `frames-other-version` ([RB-route-deploy](RB-route-deploy.md)). An owner of frame version 5 answers such a frame with one header of its own version, at most one a peer in 100 ms; the client reads the two versions from it, and the answer changes no opening: an opening against such an owner ends at its spent resends, as against a silent owner. A purge from a client of the other version is not applied: the owner reads none of its INVALIDATE frames and acknowledges none, so a service on one side of the step removes no object at an owner on the other. A client that held a session with an owner when that owner moved to the other version keeps the session: each further GET on it runs its whole retry ladder, 693 ms and 32 datagrams at the engine's two defaults, and then ends `OwnerUnavailable`, so an application that needs its answer sooner during a wave gives its requests a shorter deadline. A client's build prints the frame version that it reads and writes in the line `family=Frame` of `kestrike-client --version` ([the day's lines](../../client-host.md#the-days-lines)).

  No build of format 3 on main has either word.

  The programs that read a mappings record are the owner, `kestrike-bind` with the copy `/usr/local/bin/kestrike-bind` that the unit of the bind at boot runs, `kestrike-soak`, `kestrike-client` and `kestrike-inspect`. The gate reads the build of none of the four tools: `--version` of each, run from its installed file, prints `family=Mappings reads=4-5` for a build that reads both formats.

  This revision writes mappings format 5 and reads formats 4 and 5. The gate compares declared sets and reads no record. A `Rollback` from this revision goes to a build that reads both formats, one that writes format 4 among them, also over a host whose record holds `format=5`: each program of that build reads the record as it stands, so no host takes this step, a release, a bind or a reboot for it. The release of a build that writes format 4 compares no mark, and its bind writes format 4, over which no owner's start passes its claim of the device. No `Rollback` reaches a build that reads format 4 alone. The gate refuses it, and its answer names the first family that fails: `CheckpointUnit` or a family ahead of it from this revision, and `Report` or a family ahead of it from each build of main that reads both formats and writes format 4, since the first of those wrote host report 12, which no build of main ahead of it reads. Where both sets can be read, step 1's comparison names the first family that fails for the two artifacts; where a family is missing it gives no verdict, and no rollback is sent. A host that has to go back further has no way by this runbook: withhold it and escalate to `{escalation_owner}`.
- **Expected invariant:** Between items 6 and 9 the directory holds no mappings record and the controller stands on `nvme`.
  The two builds of a crossing each refuse the other's record.
- **Rollback or roll-forward:** An entry under a `.legacy` name stays through the return: the release, the bind and the soak of each build left one byte for byte in the runs below.

### Step 1: Check the zone before the wave

Beside this step: [what the code does](#the-code-at-step-1).

- **Effect:** READ-ONLY
- **Precondition:** a release to deploy and the format set it lists for the target; the format comparison record from
  [RB-activation step 11](RB-activation.md#step-11-each-release-entry-lists-the-format-set-its-artifact-declares)
  for this release id, target digest and whole format list; where the rollout relies on a planned rollback, that
  rollback's format comparison record from the same step, for the rollback's release id, target digest and whole
  format list; the list
  of the builds whose reconciler has run against `{store_table}`, each with its declared format set; and the
  list of the builds that have attached a device of the zone, each with its declared format set and its kind: a
  product build, a `measure` build or a test build of the crate, a build from outside this repository with the driver it attaches through, or kind unknown. An entry whose kind reads unknown was read: the stop on the root versions applies to it, and the stop on a list that cannot be read does not. The record
  that holds either list: `TBD - BLOCKS EXECUTION`.
- **Target proof:** the zone `{zone_name}` and the color.
- **Action:** first read the format comparison record and the release descriptor: `TBD - BLOCKS EXECUTION`.
  If either read is incomplete or unavailable, if the record does not match the release id, target digest and
  whole format list entry by entry, or if the record does not show that every listed set matched its artifact
  in every format family, stop with the current artifact in place and send no `Start`.
  That stop, and each stop of this step behind it, ends with the current artifact in place only where no wave of the release is installed and no `Start` or `Rollback` of the release sent earlier waits with no decision read. With such a wave or such a command, as at each `Start` for a later color, the stop is step 2's end: the stop of the zone's dispatch by [RB-emergency-stop](RB-emergency-stop.md) step 1, the escalation and the block with its one exit. The installed release's id names its whole descriptor, so a `Start` or a `Rollback` of that id that carries another configuration digest or policy number reads `Refused` with `authorization`, a renewal of its authorization included (`Gate::start_head`), and a release that changes either one takes a new release id.
  Where the target's `Link` row writes a version outside the read range of a reported build's `Link` row, the gate's format check passes that family for a `Start` where the target reads every link version that build writes (`rollout::compatible`), and the format comparison record shows that family read in that one direction, which this step takes as matching: on each host the agent restarts onto the target ahead of that host's first owner process. Send no `Start` until the wave's plan holds that order for every host of the color; the record that holds it: `TBD - BLOCKS EXECUTION`. The plan moves one host's agent ahead of every other. Ahead of the next host's agent, read two fresh reports of that host, both of one `writer.boot` that no report of it read ahead of the move names and the second of a higher sequence, whose `build.digest` names the target artifact and whose `sealed_at_us` reads later than the host's clock at the move, which the plan records ([reading a host report](README.md#reading-a-host-report)); a late report of the target's earlier run names that digest too, and a changed `writer.boot` alone lets nothing move: no canary stands ahead of an agent's move ([the code at step 1](#the-code-at-step-1)). Where the two are not read inside one fresh window of the move, no further agent moves and no `Start` goes out. That host's way back is its agent's restart onto the build it left, made as the move was; behind it read the host's next two reports the same way, for the digest of the build it left, and escalate to `{escalation_owner}` with the host, the time of each move and each report read. Where those do not come either, the host is one whose agent reports nothing ([the kinds of a bad build](RB-route-deploy.md#the-kinds-of-a-bad-build)).
  The owner file's `keys_max` changes with the build, on each host just ahead of its restart, where the target's plan lays out other entries for a key than the build the host runs: a build of this revision lays out `keys_max` and 64 entries, where the plan before it laid out two entries a key ([RB-activation step 3](RB-activation.md#step-3-every-host-runs-on-storage-with-no-sequence-arena)). Where no `keys_max` of the target's plan lays out a zone's volume record, the procedure ends here: the volume has to be replaced first and starts cold. The owner file's `engine_bytes` follows the same order: a build from before the key refuses a file that states it, so the line is added on each host just ahead of its restart onto the target, and every host that owns a volume or stands by for it states the same value. An owner whose build judges its configuration file ahead of a restart reads that file by its own loader where its shard's record names no standby ([RB-blocker](RB-blocker.md#a-planned-restart-held-on-the-next-starts-composition)). There a key that only the target knows holds the restart for as long as its line stands: leave the line out, let the restart pass, then add it for the start behind that one.
  Each host with no guest IOMMU holds [its two kernel settings](RB-bind-volume.md#a-host-whose-kernel-can-move-its-huge-pages) ahead of the wave.
  The check of each owner's sizing under the target, ahead of the wave ([the code at step 1](#the-code-at-step-1)): run the target artifact's own `kestrike-inspect plan --volume-bytes <n> --keys-max <n> --object-bytes <n>`, with `--engine-bytes <n>` where the file states the key, over the values that the file of each owner and of each standby of the color holds for the target. Exit 0 with the plan's figures passes the file. Exit 1 with the plan's refusal: the wave does not start over that file. Where the refusal reads `EngineBudgetExceeded`, its `requested` is the charge the plan asked: the value of `engine_bytes` that the file states for the target becomes a count above it by the room that [the sizing page](../../sizing.md#a-larger-owner) gives, the same on every host that owns the volume or stands by for it, and the check runs again over that value. No wave starts until every file passes. Where the host's memory does not hold the larger sum ([RB-activation](RB-activation.md) step 9), or the refusal is another one, the procedure ends here. Every other status or output is no verdict, and the wave does not start. Confirm as well, for each host, the sum that [RB-activation](RB-activation.md) step 9 states, over every owner process of the host whatever build it runs.
  Between its agent's restart and the restart of each owner process and supervisor on it, a host whose agent seals report schema 10 runs processes with the eight end labels of link version 10, and a handoff onto it stays unverified ([RB-handoff](RB-handoff.md) step 4, condition 6): such a host is a handoff target once each owner process and supervisor on it that can take the shard runs a build that writes link version 11. A report of schema 11 or 12 and a build that writes link version 12 or 13 read here as schema 10 and link version 11 do.
  A rollout relies on a planned rollback where its rollout plan names a rollback release. Record the plan's answer either way, and where the plan gives none or cannot be read, stop the same way. The record that holds the rollout plan and the rollback release id it names: `TBD - BLOCKS EXECUTION`. Where it names one, make the same
  check of that rollback's release against its own format comparison record, which RB-activation step 11
  prepares before the rollout starts. That record must hold a verified set for this release's target digest,
  which no host reports before the first `Start`, and for each digest a fresh host of the zone reports, and on those verified sets this release's target and the build with each of those digests must each pass [the comparison of two builds](RB-rollback.md#the-comparison-of-two-builds) with the rollback's target as a `Rollback` asks it. Where the rollback's target does not read a link version that this release's target or the build with one of those digests writes, the gate also refuses that `Rollback` while a host that reports such a build owns two shards or more (`stalls`, [RB-rollback](RB-rollback.md) step 1): where a host of the zone owns two or more, `Link` fails that comparison. The same holds between the rollback's target and each other build of the deployment evidence of RB-activation step 11, with a verified set for each: the build with each digest a zone host may still report, the build of this zone's reconciler service, each reconciler executable its deployment can start, the build of each process a launch record binds and each build a supervisor would start. Where that record is missing or does not pass, one of those sets is missing or a
  family fails that comparison, stop the same way: a `Start` that a
  rollback would undo goes out only behind a rollback release whose listed sets are shown to match their
  artifacts and to cover the builds the `Start` leaves in service.
  The rollback's artifact is also held to the stop on the index's chain depth in
  [RB-rollback step 1](RB-rollback.md#step-1-compare-the-format-sets).
  The hosts that a wave has not moved yet stand under no such stop: where the target's plan gives the index two
  overflow links and the build that a host still runs gives one, a standby on that build that takes over a shard
  whose volume record holds more than 14,336 entries, behind an owner that the wave moved, can end every start
  `Held` with `metadata-failed` and serves the shard only once it runs the target, so the standby of each such
  shard moves ahead of the shard's owner, an order that the release's color order gives where the standby's host
  is of a color ahead of the owner's and runs the target, and gives for no standby of a later color: such a
  shard stands under this hazard from its owner's restart until its standby's host runs the target.
  Then read the two lists of the precondition. Where either list cannot be read, the
  wave ends here with the current artifact in place and no start sent: a list that was not read shows no build's
  writes. Where a build of the first list declares writes of volume format 4 and volume format 4 lies outside the
  volume read range the target's set declares, the target cannot read the volume records that build named a shard
  on: the wave ends here the same way. Where a build of the first list declares writes of shard record format 4
  and shard record format 4 lies outside the shard record read range the target's set declares, the store may
  retain a format-4 shard record that build wrote, also where the build no longer reports, and the target
  refuses that record: the wave ends here the same way. The first list's stop holds on either format. The stop on the root versions: where a
  build of the second list is a possible writer of recovery block version
  `0x8005`, as
  [RB-rollback](RB-rollback.md#a-possible-writer-of-the-sealed-root) defines one, an entry whose kind reads unknown
  among them, and `0x8005` lies outside the recovery block read
  range the target's set declares, a device the zone retains may hold a `0x8005` root that build wrote, which
  the target does not decode: the wave ends here the same way. A build of this revision declares writes of `0x8005` in every build, so each entry of one counts as a possible writer by its declared range, and while a host reports such a build the gate's own comparison refuses a target whose declared read range leaves `0x8005` out.
  The stop on a record header or a clock contract version: where a build of the second list declares writes
  of a `family=RecordHeader` or `family=ClockContract` version outside the target's read range, the wave ends
  here the same way. Where the target reads fewer `family=CheckpointUnit` versions than a build of the second
  list writes, read each shard record's `checkpoint:` line and wait or go on as
  [the code at step 1](#the-code-at-step-1) states.
  Where a listed build's declared format set cannot
  be read, the wave ends here the same way: a set that was not read shows none of that build's writes. The stop
  on a list that cannot be read holds whatever the target's set declares, also for a target that reads volume
  format 4, shard record formats up to 7 and the sealed root version, which no build of either list could stop:
  an unknown fact blocks ([the rules every runbook follows](README.md#rules-every-runbook-follows)), and this
  step's Evidence holds both lists. Otherwise
  read `status.json` ([reading the reconciler status](README.md#reading-the-reconciler-status)):
  `holds`, `complete`, `client`, `gate`, and the shard rows. In the descriptor checked above, find one distinct
  format set for the target and for each digest a host of the zone may still report, a host whose report is stale among them, as the deployment evidence of RB-activation step 11 names them. The descriptor's format sets
  are read under the marks above and in RB-activation step 11:
  `TBD - BLOCKS EXECUTION`. A build's declaration is the set that `kestrike-inspect format-set`, run from that build, prints, and `kestrike-inspect format-compare --present PRESENT --target TARGET` compares two printed sets as `rollout::compatible` does, in the direction that its `--command` word names ([the comparison of two builds](RB-rollback.md#the-comparison-of-two-builds) states the word); RB-activation step 11 states what each prints, its exit statuses and the reads it leaves marked. A comparison that gives no verdict, every status or output but exit 0 with `compatible` and exit 1 with its `incompatible` line, counts as a set that cannot be read. Ahead of the stop read the line on standard error and take the one further run that [RB-rollback](RB-rollback.md) step 1 states, behind a dispatch stop where a wave is installed; where no run gives a verdict, the wave ends here the same way: escalate to `{escalation_owner}` with each run's line. A verdict of `compatible` reads the two printed sets and no retained byte, so it is no reading of a stored record: the reads that follow decode the store's own records with `kestrike-record`, the decoder built from `main`'s head. Read the shard record of every shard row before the start
  ([reading a store record](README.md#reading-a-store-record)) and note each record's format, reach, attempt
  count and label. Where a record's format, as decoded from its bytes, lies outside the shard record read range the target's set declares, as format 4 does for a set that reads shard formats 2 to 3, the wave ends here as it does on the first list's stop, whichever builds that list shows.
  For the stop below, take the shard records from `{store_table}` itself and not from the shard rows alone:
  list every `shard#` key of the table to its last page, as [RB-orphan-cleanup](RB-orphan-cleanup.md) step 2
  lists the table's keys, and read the format of each record the listing names, the record of a shard that
  the directory or `status.json` omits among them. A listing that fails or stops short of its last page
  counts as a record that cannot be read. A shard row with no stored record is no unread record where a
  strongly consistent read shows no item under its key and the standby census holds no slot for the shard:
  record that absence. For such a shard, a missing record under a census slot and a census that cannot be read count as a record that cannot be read. A shard's census slot is the `slot:` line of `kestrike-record 'standbys#<zone>'` ([reading a store record](README.md#reading-a-store-record)) whose `shard` is the shard's number, and a census that cannot be read or decoded counts as one that cannot be read. A census whose read prints `no item` holds no slot: the reconciler reads an absent census as empty. The stop on a retained shard record's format: compare the `format:` line of every record the listing names, the record of a shard that the directory or `status.json` omits among them, with the two shard record ranges the target's set declares. Where a record's format lies outside the declared read range, as format 4, which every record of `Instance` or `Attached` reach holds (`failover::records::reach_tests::a_single_reach_record_encodes_format_4_and_round_trips_for_both_reach_values`), does for a set that reads shard formats 2 to 3 and as formats 5 to 7 do for a set that reads 2 to 4, the target does not decode that record, and the wave ends here as it does on a
  list, with the current artifact in place and no start sent. Where a record's format lies inside the declared read range and outside the declared write range, as formats 5 to 7 do for a set that reads shard formats 2 to 7 and writes 2 to 4, the target cannot rewrite that record: put the shard on the park list below, and the wave ends here the same way unless `{approver}` has accepted, on record, a park list that holds that shard. A decode by `kestrike-record` is no pass of either comparison. Each later read of this step's stops, ahead of a send, a renewal, a `Resume` and a host's move outside the gate, applies this stop again and reads the acceptance again: a shard that the accepted list does not hold ends the pending act until `{approver}` accepts a list that holds it. This stop reads the stored record and neither list
  nor any report: the build that wrote the record can have left the fresh reports, and a build that reads shard
  formats 2 to 4 and declares writes of 2 to 3, as a build before this revision's format table does, keeps the record in format 4
  at each rewrite, so the two list stops and the gate's comparison of present builds pass a target that reads
  shard formats 2 to 3 beside such a build. Where a shard record or its format cannot be read, the wave ends here the same way: a
  record that was not read shows no format.
  `kestrike-record 'shard#<shard>'` prints a stored shard record's format in its `format:` line ([reading a store record](README.md#reading-a-store-record)),
  and a record it refuses shows no format.
  The stop on a stored receipt's format: the same listing names every `replacement#` key of the table. Read each with
  `kestrike-record 'replacement#<shard>'` ([reading a store record](README.md#reading-a-store-record)) and take its
  `format:` line: 1 for a receipt with no mark, 2 for one with the loss fence's mark, 3 for one with a judged tenure, 4 for one with a stated cause.
  Hold each to the receipt read range that the target's set declares and to that of each reconciler of the zone, the build
  of its reconciler service and each reconciler executable its deployment can start. Where a receipt's format lies
  outside one of them, that build refuses the receipt, and a loop it runs takes no step for its shard and decides no
  isolated loss of a shared volume in the zone ([RB-rollback](RB-rollback.md#what-the-code-does)): the wave ends here the same way. It ends so as well where a
  receipt or its format cannot be read, since a receipt that was not read shows no format. A decode by
  `kestrike-record` is no pass: `main`'s decoder reads formats that the target may not. The wave of the first build that
  writes format 2 or 3 takes this stop like every other, and each later read of this step's stops makes it again.
  The stop on a build without the single-reach window rule, while a shard record that the listing names prints
  `reach: instance` or `reach: attached` or cannot be read: where the target, the artifact of the rollback that the
  rollout plan names, or a build that a host of the zone runs or can start is not shown to carry the rule that
  [RB-rollback](RB-rollback.md#what-the-code-does) states for such a shard, the wave ends here the same way. The
  deployment evidence of RB-activation step 11 names those builds, on a host with a stale report or none as well. The
  rule came in with the commit `b30788b80f`, which shows it for no build: the showing is about the exact build, by the
  read that [RB-rollback](RB-rollback.md#step-1-compare-the-format-sets) step 1 marks `TBD - BLOCKS EXECUTION`, and a
  build that is not shown to carry the rule counts as one without it. The row `family=GenerationWait` of a build's
  printed set shows the two numbers that the build declares, and a build with no such row is not shown to carry the
  rule. The road forward therefore ends at the last build with no row: a wave crosses that commit between two builds
  with no row, and no wave crosses from such a build to one that has the row (this Action's paragraph on the
  generation wait). The zone starts at a build that has the row ahead of its first shard record of single reach: each
  host of the zone runs such a build, a host that owns no shard too, each artifact kept for a rollback has the row,
  and only then is the record created
  ([RB-activation step 2](RB-activation.md#step-2-the-gone-rules-settle-time-covers-every-detach-in-flight), row 1 of
  its table). Behind the first such record no wave makes that crossing: it restarts no host that owns such a shard, so
  a build without the rule stays in service beside the target. Escalate to `{escalation_owner}` with each build that is
  not shown to carry the rule and each host that runs it. Each later read of this step's stops makes this one again.
  Where a volume record prints `format: 5` in `kestrike-record` and the target's set reads volume formats 2 to 4, the wave ends here the same way, whichever builds report.
  The stop on an active volume whose record names no shard reads what no stop on a format reads. For every
  shard record the listing names, read the record of the volume its `active:` line names
  (`kestrike-record 'volume#<volume id>'`, [reading a store record](README.md#reading-a-store-record)) and count
  each whose `shard:` line reads `none`. A build of this revision refuses such
  a volume at the fresh acquisition, the owner's poll, the restart and the takeover, by the judgment the four
  share (`judged_volume`), so an owner the wave restarts over it ends `Deposed` at each start on shared
  reach, and on single reach it parks on the volume's state, and its shard stays
  unserved under the target. Where the count is above 0, record each such
  volume with its shard and escalate to `{escalation_owner}`. The wave goes on where `{approver}` has
  accepted, on record, a list that holds each such volume with its shard: a shard of another zone, a shard
  that the directory omits, or a shard whose owner already runs a build that holds the refusal. A volume the
  list lacks ends the wave here the same way.
  [RB-activation step 8](RB-activation.md#step-8-a-retirement-proves-that-its-volume-is-its-shards) states the
  order, each such record named under its shard ahead of the install of a build that holds the refusal, and no
  production command reaches that naming on this tree. Where the record of an active
  volume cannot be read or decoded, the wave ends here the same way: a record that was not read shows no name.
  The stop on a writer of a wide shard format reads both lists: where a build of either list declares
  writes of shard record format 5, 6 or 7 and the shard record read range the target's set declares ends below
  7, as it does for a set that reads shard formats 2 to 4, the store
  may come to hold a shard record of format 5, 6 or 7 that build wrote, and the target serves no shard over
  that record: the wave ends here the same way, also where no stored shard record reads format 5, 6 or 7 at this
  step. The floor of a target behind such a build is an artifact whose declared row for the shard record reads
  up to 7. The floor of a target behind a build that declares writes of checkpoint unit version 2 is an artifact
  whose declared row for the checkpoint unit reads version 2, and behind a build that declares writes of
  version 3, one whose row reads version 3. The gate refuses a target below that floor while a
  host reports such a build, and a start below it by a road around that refusal, as a host started from an
  older image makes one, can be final for the warm set of the volume it opens, so an emergency return begins
  with a build at or above the floor: the artifact's warm load ends
  `entries.metadata` `unloadable` with `entries.load_refusal` `stale-write` and the cause `saved` over a slot
  that states a pair or a hand, and where its composition calls the cold fallback the shard
  record names no checkpoint behind it, for the build that wrote the slot as for every other, until a tenure
  publishes a checkpoint of its own
  ([RB-rollback](RB-rollback.md#what-the-code-does) states both). An entry that reads those labels under a build below that floor says nothing of the device either way and shows that no clear committed: the record still names the checkpoint, and that artifact starts no more over the volume. The park over a wide shard record: where the target's set declares reads of shard record formats up to 7,
  record each shard whose stored record reads a format of 5, 6 or 7 that lies outside the shard record write
  range that set declares, as format 6 does for a set that writes shard formats 2 to 5. The gate restarts no host that owns a recorded shard, and no host
  that stands by for one while that host's reported build writes the shard's stored format: the wave reads
  `Held` with `incompatible` at that host, the host keeps its present build and the shard keeps serving. The
  wave ends in part on that host: record the host, the shard and its stored format, and escalate to
  `{escalation_owner}`. An owner of a recorded shard that starts under the target outside the gate, behind a
  crash, a host replacement or a move outside the gate, parks. The reconciler under the target plans no step
  for a recorded shard, and a waiting host under it publishes `Unrecorded` for the shard, so the shard gains
  no standby under the target. The list
  names the shards that cannot serve under the target and does not show
  that a shard left off it serves: a declared row states formats and no last LSN. Where the list holds a
  shard, send no `Start` until `{approver}` has accepted the list on record; with no such acceptance the wave
  ends here with the current artifact in place. The acceptance covers the shards the accepted list names and
  no other. Ahead of each send, each renewal, each `Resume` and each move of a host outside the gate,
  `{oncall}` reads the stored shard records again, makes the list again and compares it with the accepted one;
  where the new list holds a shard the accepted one lacks, `{oncall}` withholds that act until `{approver}`
  has accepted the new list on record. The park's repair is an artifact whose declared shard record write
  range holds the stored format of each listed shard, and the act that starts a parked owner under it is
  `TBD - BLOCKS EXECUTION`: escalate to `{escalation_owner}` with the list. Where
  the rollout plan names a rollback release, apply [RB-rollback](RB-rollback.md) step 1's two history-list
  stops, its stop on a writer of a wide shard format and its stop on a retained shard record's format, and the stop on a
  stored receipt's format above, to that rollback's artifact as well, on the reads this step has made: where one holds, or a read it needs was not
  made, do not start. A pass shows that those reads met no stop for the rollback's artifact. The stop on the clock, ahead of this wave's first restart of an owner:
  where a host of the zone that runs an owner process runs on AArch64, run on each such host the probe built
  from the new artifact's revision, `kestrike-inspect clock-probe`, with a bound, as [RB-activation check
  12.2](RB-activation.md#step-12-a-warm-restart-reads-a-trusted-clock) states its run and takes a read's result
  from it. The new artifact's reader trusts a reading there only behind a daemon executable whose digest its own
  table of audited executables holds. Where read 3 of a run does not pass as check 12.2 passes it, or does not end
  in `writer=admitted`, or a run cannot be made, the new artifact would hold, at its next start, each volume of
  that host whose entries carry a deadline, with the clock named as its cause: the procedure ends here the same
  way. The way on is an artifact whose table holds the running daemon's digest. Where the probe of the present
  build reads no trusted clock there either, the daemon or its record is what is missing, and
  `crates/kestrike/clock-daemon/README.md` reads which.
  This step uses the release's listed sets as compared with their artifacts
  in the format comparison record. The gate compares the target's listed set with the listed set of each build that a fresh report names, compares no two reported builds with each other at a `Start` or a `Rollback`, compares the target's set with its own build in eight rows (`own_build`), and reads no artifact. Ahead of the first `Start` of a release the zone's reconciler runs the target's build or a later one: the first line of `kestrike-reconciler --version`, run from the executable that the reconciler's unit starts, prints its revision, and the read that binds the running process to that file is `TBD - BLOCKS EXECUTION` ([RB-activation](RB-activation.md) step 11). A reconciler of an earlier build grades each restart by its own build's rules (`graded` in `failover/rollout/grade.rs`) and can release a restart that the target's gate halts as load damage; the gate refuses the `Start` only where the target lists a later wave grade or takeover fence than the reconciler's build keeps. The generation wait is a row between two host builds (`Family::GenerationWait` of the declared set): the gate refuses a `Start` and a `Rollback` `incompatible`, with that family, where the wait of the target or of a build that a fresh report names does not cover the other's ceiling (`rollout::compatible`). The gate reads the build of no host with a stale report or none, and a host that is cut off can still run a displaced owner: [RB-activation](RB-activation.md) step 11 compares the target with the build of each digest that a zone host may still report, on such a host as well. Where the zone's hosts run or can start two builds or more, on a host with a stale report or none as well, each pair of them is the operator's to read. The reading is the one line `family=GenerationWait` in the printed set of each build, where the read range of each of a pair holds the version that the other writes, and it takes no order of the two builds and no command word. Where a read range of any pair leaves the other's version out, or one set of a pair prints such a line and the other none, the wave ends here the same way: escalate to `{escalation_owner}` with the builds of each failed pair and each host that runs or can start one. From a build with no such row to one with it there is no crossing: its printed set states no ceiling and no wait, [RB-activation](RB-activation.md) step 11 appends no row for it, and the zone starts at a build that has the row. For the same pair read the line `family=SuffixBound` as well, in the copy that RB-activation step 11 states (The code at step 1). An owner admits a planned restart by the charge that its own build states for the next start's owner (`NextStart::owner_bytes`), and the start that follows charges its own build's (`Owner::charges`): no row of the declared set holds that charge, so where the target's owner charges more than the present build's, a restart that the present owner admitted can end in a fault at the owner's start or in a refused warm load, and no shipped owner composes a next start (the host's plan states `next_start: None`). The link is a second ground since link version 11: the direction in which the gate's format check reads the link at a `Start` and at a `Rollback` (`rollout::compatible`), and its refusal of a `Rollback` over a host that owns two shards or more and reports a build whose link version the target does not read (`stalls` in `failover/rollout/gate.rs`), are rules of the build that runs the gate, so a reconciler of an earlier build can accept a `Rollback` that this build refuses, and the wave then halts `progress-unverified` at the first such host. The order also holds a rule that the zone's loop and a host's agent keep between them under no family of the format table, where the gate has nothing to compare: this revision's agent turns no health bit for a shard that its host took over until the role serves or the agent restarts (`Agent::healthy` in `host/agent.rs`) and its loop bounds the shard behind that one move and pages `moved-unserved` while the new owner's report stays short of service (the shard row's blocker `MoveBound`), so a loop of a build that bounds a shard behind its second move sees no second move beside hosts of this revision and bounds and pages nothing. On one host the agent moves ahead of the host's first owner process, the one direction in which `rollout::compatible` passes a step of the `Link` row at a `Start`, as this step's paragraph on that row states.
  Where this step is entered on a return from step 2 with a wave of the release installed, each end it gives
  on the record, on its two lists, on a retained shard record, on a stored receipt or on a build without the
  single-reach window rule is taken by step 2's end, whose rule for that
  wave applies first.
- **Expected invariant:** no hold, every source complete, `client` `Admitted`, no shard `ReplacementHeld`,
  `RetirementRequested` or blocked on a host hold, `gate.state` `Idle` or `Done`. The release lists one format
  set for the target and one for each reported digest, and each such set and the target's pass
  [the comparison of two builds](RB-rollback.md#the-comparison-of-two-builds) for a `Start`: the gate refuses the start `digest` or `incompatible` otherwise (`Gate::start` in
  `failover/rollout/gate.rs`). That comparison reads the release's format sets and no stored record: it is a
  range check and no scan of the records the wave's builds read. A build's read range is a statement about
  formats: it says which versions the build's decoders accept, and a record of an accepted version can still fail
  its decoder's field rules. One retained record does: a format-4 shard record of single reach (`Reach::Instance`
  or `Reach::Attached`) at attempt zero that carries a pending or committed label. No retained shard record has
  that shape. The target reads volume format 4 where a build that declares writes of it has run
  against `{store_table}`: the gate reads no list of such builds, and its format check passes the volume record
  family for a target whose declared read range leaves format 4 out once every reported build's writes lie
  inside that range and the target's writes inside each of theirs. The target reads shard record format 4 where
  a build that declares writes of it has run against `{store_table}`, and it reads the format of every shard
  record the zone stores: the gate reads no list of such builds, its format check reads no stored record, and that check passes the shard record
  family for a target that reads shard formats 2 to 3 once every reported build declares writes of 2 to 3, as a
  build before this revision's format table does while it keeps a retained record in format 4.
  The target's declared row for the shard record reads up to 7 where a build that declares writes of shard
  record format 5, 6 or 7 has run against
  `{store_table}`: the gate reads no list of such builds, and its format check passes the shard record family
  for a target that reads shard formats 2 to 4 once every reported build declares writes of 2 to 4.
  The target reads recovery block version `0x8005` where a possible writer
  of it has attached a device of the zone: the gate reads no list of such builds, and its format check passes that
  family for a target whose declared read range leaves `0x8005` out once every reported build's writes lie inside
  that range and the target's writes inside each of theirs. The target reads the format of every retained shard record, and its declared shard record write range holds
  the format of every stored shard record whose shard the accepted park list does not name: the gate reads no stored record of a shard its view omits, and its format check passes the shard record
  family for a target whose declared read range leaves format 4 out once every reported build declares writes
  of shard formats 2 to 3. The target and each reconciler of the zone read the format of every stored replacement
  receipt: the gate reads no stored receipt. While a stored shard record states single reach, the target, the artifact
  of a planned rollback and each build that a host of the zone runs or can start is shown to carry the single-reach
  window rule and prints the row `family=GenerationWait`, and each pair of those builds passes the Action's reading of that row: at a `Start` and at a `Rollback` the gate compares that
  row of the target's listed set with the row of each build that a fresh report names, and it reads there no build
  of a host with a stale report or none, no pair of two reported builds and no artifact of a planned rollback.
- **Timeout:** none.
- **Deviation:** any of these fails: do not start. Where the failed item is a stop of the Action, on the record, the plan, a list, a listed set, a build, a stored shard record, a stored receipt or the record of an active volume, and a wave of the release is installed or a `Start` or a `Rollback` of the release sent earlier has no decision read, take step 2's end, as the Action's first stop states. A failed zone input alone, as a hold or an incomplete source, withholds the `Start` and is read again (Retry or reconcile).
  Every check of the candidate of a host that owns a shard of `Instance` or `Attached` reach ends in a refusal,
  `no-standby` where no earlier check of the candidate refuses (`Gate::check`), and no input of the wave clears
  that refusal; a gate that is rebuilding holds the wave first, ahead of any candidate. The gate makes that
  check on the shards its observation holds: a shard the directory omits is outside it, unless a report or an
  unreleased action names its volume (the residual of What the code does). The wave restarts no such host among
  those shards and can stand `Held` on it (step 4). Record
  the host and the shard row and escalate to `{escalation_owner}` before the start. Read the owner and the
  reach on the stored shard records as well ([reading a store record](README.md#reading-a-store-record)), and
  escalate the same way a host that owns a shard of `Instance` or `Attached` reach of which `status.json` lists
  no row, and send no `Start` for that host's color until `{escalation_owner}` answers.
  A shard of shared reach holds its host the same way while its row reads another state than `Protected` or
  its record's `standby:` line reads `none`: the gate refuses that host's candidate `no-standby`, or `enrolling`
  for a row that reads `Enrolling`, whatever the host's other shards read, and it accepts the `Start` of the
  host's color all the same. The wave then restarts the color's other hosts and reads `Held` with that reason
  on every tick, the color reads no `Done`, and a `Start` of each later color reads `order`, until a tick reads
  the row `Protected` under a named standby and passes the candidate's other checks: that tick goes on with no
  command. So read each shard row of the color's hosts ahead of the `Start`. Where a row reads so and the
  standby guide routes it by its `blocker` to a person's act
  ([RB-route-standby-capacity](RB-route-standby-capacity.md)), as `Closed` with `AttachClosed` goes to
  [RB-attach-slots](RB-attach-slots.md), no wait clears it: take that runbook first, or record the host and
  the shard row, escalate to `{escalation_owner}` and send no `Start` for that host's color until the row
  reads `Protected` or `{escalation_owner}` answers.
  Where the gate does not stop a start, this step is the only stop.
  A retained format-4 shard record of single reach at attempt zero that carries a pending or committed label: do
  not start, and escalate to `{escalation_owner}` with the record.
- **Retry or reconcile:** read again later, and run once more a comparison that gave no verdict.
- **Rollback or roll-forward:** none.
- **Evidence:** the document, the two lists of the precondition with each build's declared format set, the kind
  of each build of the second list, the driver of a build from outside this repository, or that the kind reads unknown, the
  listing of the stored shard records, each record's format as read, each absence confirmed and each record
  whose format could not be read, the listing of the stored receipts with each one's `format:` line or that it could not
  be read, and the rollout plan's answer on a planned rollback. Keep the command line of each `format-compare` run the step made, which holds the command word and the file given as PRESENT, with its exit status, its line and the `executable-sha256=` line of each of its two files. Keep the exit status and the lines of each run of the target's `kestrike-inspect plan`, with the file it read the values from and each value of `engine_bytes` that was changed for it.
  Keep each shard record's format as decoded from its bytes, with the shard of a record whose format ended
  the wave. Keep the count of active volumes whose record names no shard, each such volume with its shard, the accepted
  list where the wave went on, and
  each record of an active volume that could not be read. Keep the list of the shards that the park over a wide shard record names, each with its stored format.
  Keep the format comparison record with the release id, target digest and whole format list, or record
  why it did not pass the check; where the rollout relies on a planned rollback, keep that rollback's
  format comparison record the same way. Keep each clock-probe run of the stop on the clock, its exit status
  and its lines, or that the run could not be made. While a stored shard record states single reach, keep the showing
  that each build read by its stop carries the single-reach window rule, or record that none was made.

### Step 2: Start the wave

Beside this step: [the controller's rules](../../agents/deploy-controller.md#step-2-of-rb-wave-start-the-wave) and [what the code does](#the-code-at-step-2).

- **Effect:** REVERSIBLE, HIGH-BLAST-RADIUS
- **Precondition:** one precondition governs each send. For a `Start` sent while `gate.state` reads `Idle` or
  `Done`, step 1: the first `Start` of a release, and a `Start` for a later color of a finished wave, whose
  `Done` step 1's invariant fits and whose restarted shards pass the Verification row's two reads. A first `Start` behind a rebuild that took a wave (HANDED, What the code does) stands under step 1's checks apart from its invariant on `gate.state`, since behind a recorded successful rebuild that gate reads `Held` with `authorization`, or ahead of it the halt it took or `Done` for a color recorded done: the wave stands and no restart is admitted or delivered until a `Start` renews it, while handoffs and their retries are admitted and logged as on any gate. It names one of two releases: the held release under its own descriptor, for the held color, under a new order and any current authorization, which renews the wave whatever expiry the record holds, or another release id, whose install ends the held wave's evidence. The read of the held wave (`Gate::members`) is `TBD - BLOCKS EXECUTION`. Where the held release is a rollback, each `Start` that renews it, behind a rebuild or behind none, is a send of [RB-rollback](RB-rollback.md) step 2, under that step's approval, its step 1 stops, its pre-send checks and its hold, and no send of this step. For every other `Start`, the precondition of the step that sends the operator
  here, in place of step 1's invariant on `gate.state`: step 4 for a send under a wave that reads `Held` with
  `authorization`: the renewal of the installed
  release's authorization, and, where that wave's canary is abandoned, the one `Start` of another release id that
  replaces it, sent under a current authorization for the replacement, behind step 7's proof that the canary is
  abandoned and behind the Action's pre-send checks for the replacement, with no renewal of the
  abandoned release sent, since such a renewal admits nothing behind its abandoned canary; and step 7 for a `Start` of
  another release id behind an abandoned canary under a wave that reads neither `Held` with `authorization` nor
  halted. Step 4 also governs, under a wave that reads `Held` with `moved` for a listed member that moved ahead of its
  restart, the `Start` of another release id, behind the settling of each action that stands. Step 7 states which release id such a `Start` may carry in each of these and is a second entry in none. Step 6 governs one further `Start`: the `Start` of another release id in its replacement batch under a wave halted `digest` or `incompatible`, sent with that step's `Resume` behind this Action's pre-send checks for its release.
  For every send, the Action's pre-send checks of the format comparison record, current deployment and two
  history lists; an authorization the controller minted for this release, zone and color.
  [RB-emergency-stop](RB-emergency-stop.md) step 4 governs one further `Start`: the `Start` of another release
  id behind a stop of the installed wave where an action other than that wave's canary stands abandoned in the
  zone, a transfer included, as it can behind the stop ahead of a directory change in step 4. That step rules
  out a `Start` of the stopped release, whose
  wave proposes an abandoned shard again only once its record moves to a new tenure, so no renewal of the
  stopped release is sent. The `Start` of the other release id goes out under a current authorization for that
  release id, under a stopped wave that reads `Held` or `Done` (a latched halt is cleared first by step 6),
  behind that step's account of each action abandoned in the zone, as that step states it for a restart and
  for a transfer, and behind the
  Action's pre-send checks for that release id. The same entry takes the `Start` of another release id behind
  step 4's stop where no action stands abandoned and a re-listed shard's owner is a host of a color the stopped
  release recorded done: a `Start` of the stopped release proposes no restart in such a color. `Done` shows no lasting build (Verification): with one `owner-ended-fault` ticket since the release's first restart, the `Start` for a later color waits for `{approver}`. Where the controller's record holds no successful rebuild of the open deploy phase, a phase with no rebuild entry in the record included, or holds behind its last successful rebuild one that the gate refused or whose result the record does not hold, stop and go to the rebuild rule of step 3: the controller sends no command and moves no host outside the gate until its record holds a successful rebuild, and it then enters the step it left again and checks that step's preconditions anew. A gate rebuilt from the log with no record holds no wave. Where it reads `Verifying` beside `gate.release` `null` and `gate.unreleased` above `gate.transfers`, send the `Start` of the restored restart's release inside `{wave_progress_us}` of the rebuild, under that release's own descriptor and under step 1's checks apart from its invariant on `gate.state`. It names the first color of the release's order, also one that was done or one that the Target proof's first check would withhold ([the code at step 2](#the-code-at-step-2)). That `Accepted` shows no copy sent: a host with no fresh report withholds it, under `Held` with `stale` or `rebuilding`, or under `Verifying` where the restart is that host's own (step 4). Past the bound no `Start` leads on: take step 5. For a rollback's release it is the `Rollback` of [RB-rollback](RB-rollback.md) step 2. A return to another release sends neither and takes [RB-emergency-stop](RB-emergency-stop.md).
- **Target proof:** the authorization names `{zone_name}` and the wave's color, its target is the release's target
  digest, its `until_us` lies above the gate's clock and no more than `{wave_authorization_us}` above it, and the release's color
  order holds that color and names each color once. These are the checks of `Gate::start` in
  `failover/rollout/gate.rs`, which refuses the start `authorization` when one fails. The gate's clock is the loop's, on which the controller mints the end: `observed_us` of `status.json` prints it at the tick's start (`fn document` in `crates/kestrike-reconciler/src/status.rs`), and the document and the end come from one run of the loop, as [RB-emergency-stop](RB-emergency-stop.md) step 2 states. `observed_at_us`, which the document prints beside it, is the wall clock, no input of the gate and never a base for `until_us`. The gate compares one difference and reads no clock's name: it refuses an end minted on the wall clock only where that end lies more than `{wave_authorization_us}` above its own clock, which holds for a wall clock of the present day while `{wave_authorization_us}` lies far below that clock's reading in microseconds. Two checks stand ahead of the send that the gate does not make, each against `{directory_file}` and the release: the wave's color is the `color` of a host that the file lists for `{zone_name}` short of `retired`, and each color that a shard-owning host of the zone holds stands in the release's color order. The file is the one the running loop admitted, its `version` equal to the `directory_version` recorded with the last shard record read of this step's Action, and the owner of a shard is the owner its record names in that read; a file of another version, or a record that cannot be read, withholds the send as a list that cannot be read does. The first check has one exception, the planned empty wave: a color that stands in the installed release's order, that the file lists for no host of the zone short of `retired` and that no shard's recorded owner is a host of, by a whole read of the shard records, is sent in its turn, since the gate reads a later color of the installed release `order` until each earlier color is recorded done (`Gate::start`); its `Start` reads `Accepted` and `Done` with no restart, and that `Done` is recorded ahead of the next color. A release id that is not installed, a repair release included, is sent first for the first color of its order that a host the file lists for the zone short of `retired` holds, and a color ahead of that one is passed over only under the same two conditions ([RB-rollback](RB-rollback.md) step 2's target proof): a color with a listed host that owns no shard is present and takes its own wave, and the gate holds none of this, since it records each earlier color whose hosts in its view own no shard done. A color that stands in no order of the installed release, or that the file cannot show absent, stays under the check. The gate reads the color order against the authorization alone (`Gate::start_head`): a `Start` for a color that no listed host of the zone holds reads `Accepted` and `Done` on its own tick with no restart, and a release whose order lacks a color of the zone reads `Done` with that color's hosts on their build. A release for several zones may list a color that this zone lacks, so the second check reads the zone's colors against the order and not the order against the zone.
- **Action:** before any send, apply step 1's format comparison record check to the release this send carries
  and, where the rollout relies on a planned rollback, to that rollback's release against its own record, with step 1's comparison of the rollback's target with each build the `Start` leaves in service, made again with the last deployment check below on the deployment as then read.
  Confirm that the current deployment revision, listed hosts, reported digests, process builds, the build
  each supervisor would start, the build of this zone's reconciler service and each reconciler executable its deployment can start match the deployment evidence of RB-activation step 11: `TBD - BLOCKS EXECUTION`. The
  process builds are those of every process that evidence binds on a listed host: the report-sealing process,
  each owner process and each other process that reads or writes a format family, with no such process running
  beyond those it binds. With that check, make the check of that step's retired-host evidence rule for the release this send carries, on the set of retired hosts and each retired host's deployment record as read again then. A mismatch there counts as a difference from that evidence. Where they differ from that evidence,
  as a reported digest does on each host a wave restarted after that evidence was read, repeat the deployment
  and compatibility checks under that step's per-release entry: the deployment check passes where the
  repeated checks pass and the current deployment matches their evidence. If either check fails or cannot be
  completed, take the end below. Then, before each send of a `Start`,
  the first included, read step 1's two lists again and apply its stops on those lists. Each read of the two
  lists ahead of a send takes in every stored shard record and every stored receipt, listed and read again as step 1 states, with step 1's stop on
  a stored receipt's format and its stop on a retained shard record's format applied to the send's target and to the reconciler read ranges RB-activation step 11 names, with `{approver}`'s acceptance of the park list read again against the list this read makes and, where the rollout plan names a rollback release, step 1's stops for that rollback's artifact: a record or a format that cannot be read counts as a list that cannot be read, and that stop as a stop on a list. Step 1's stop on a build without the single-reach window rule is made again with that read, as a stop on a list. With that read, under
  the hold below, read again the shard record of every shard row of the current directory and apply step 1's
  stored-format stop to the target of the release this send carries, a replacement `Start` of another release
  id included. A record that cannot be read, or a shard row that read did not reach, withholds the send as a
  list that cannot be read does, and a change of the directory's shard list behind that read takes it again
  before the send. Record the `directory_version` and the shard list of the shard record read. That read
  counts for the send only with the controller's evidence that both stay in force, and that each record it
  read stays in a format inside the target's shard record read range, and inside its shard record write range or under a shard of the accepted park list, until the hold below ends:
  `TBD - BLOCKS EXECUTION`. Where that evidence cannot
  be shown, withhold the send and take the end below. One edit of the directory leaves this read in force,
  and step 3's and step 6's reads that record a `directory_version` with it: an edit of `zone_hold` alone, by
  the rule of [RB-rollback](RB-rollback.md) step 2's Action.
  Where a list changed and `gate.state` reads `Idle` or `Done`, return to step 1. Where a list changed and it
  reads another state, as for the renewal of an authorization under a `Held` wave (step 4), do not return to step 1, whose invariant asks `Idle` or `Done`: read each changed list whole
  with each build's declared format set, apply step 1's two history-list stops, its stop on a stored receipt's format, its stop on a build without the single-reach window rule, its stop on a writer of a wide shard format and its stop on a retained shard record's format to the send's target and to the reconciler read ranges RB-activation step 11 names, with `{approver}`'s acceptance of the park list read again, under the hold below, and, where the rollout plan names a rollback release,
  step 1's stops for that rollback's artifact, and where none of those stops holds, and the shard record read above read every shard row's
  record and met no stored-format stop, go on to the last
  deployment check below and send behind
  it, under the precondition that governs the send (this
  step's precondition). Example:
  a wave stands `Held` with `authorization`, and the first list shows a build it did not show at the last send.
  Where that build declares writes of volume formats 2 to 3 and of shard record formats 2 to 3 alone, every
  stored shard record lies inside the target's shard record read range and none of those stops
  holds: the read, then the last
  deployment check, then the `Start`
  under the renewed authorization. Where it declares writes of volume format 4 and volume format 4 lies outside
  the target's volume read range, or writes of shard record format 4 and that format lies outside the target's
  shard record read range, or a shard record is stored in a format outside that range, or the list cannot be
  read: the read, then no `Start`, then the end below for the installed wave.
  Where step 1 is entered on a return from this step with a wave of the release installed, as at `Done` ahead of
  a later color, and a check there stops the procedure, this step's end applies with its rule for that wave,
  ahead of step 1's own end, which stops no wave. If a pre-send check fails, withhold the pending send and
  take this end: record the check and why it failed.
  This end goes on in two cases, whatever the outcome of an earlier send reads at the controller: a wave of this release is installed, by a `Start` or by a `Rollback`, or a `Start` or a `Rollback` of this release sent earlier has no decision read. A command with no decision read counts as waiting in the loop's queue (`ZoneLoop::command`), and the next deploy phase can install its wave (`Gate::start`), so this end, its Timeout and its Evidence name that wave an installed wave as well. A send that `ZoneLoop::command` refused, with the refusal recorded for that send, was never queued and is no such command ([RB-emergency-stop](RB-emergency-stop.md) step 2's Precondition). A record of the controller's sends that cannot rule such a command out counts as one with no decision read: the record writes no `Start` ahead of its call (step 3), and the proof that it holds every send is `TBD - BLOCKS EXECUTION` (O-12). A failed check other than the format comparison record check of the descriptor this send carries, and other than the checks of the planned rollback's release that this rollout's plan names, reads the target and no release id: a wave of another release id toward the same target digest, and a `Start` or a `Rollback` of such a release with no decision read, take this end as this release's do. The installed wave goes on past that end: stop its dispatch at once by step 1 of
  [RB-emergency-stop](RB-emergency-stop.md), and record each host it restarted toward the target. That stop
  follows a failed format comparison record check or current deployment check as it follows a stop on a list.
  That step 1 ends the controller's commands for the zone, which keeps the controller from sending a new
  renewal of the wave's authorization and suspends nothing at the gate: the installed wave goes on with no
  command. A command sent before that stop whose decision is unread counts as waiting in the loop's queue
  (`ZoneLoop::command`), where the next deploy phase decides it: a `Start` or a `Rollback` of the release
  can still install a later authorization (`Gate::start`), and a `Resume` can still clear a latched halt.
  The
  suspension of the installed wave's admissions and of its restart deliveries at the gate, with the readback
  that it took effect: `TBD - BLOCKS EXECUTION`. The gate ticks only inside
  the loop's actuation (`ZoneLoop::actuate` in `failover/zone_loop/actuate.rs`, which runs the deploy
  phase), and the abort of the restoration that the game-day catalog's
  entry GD-12 states stops that actuation behind the dispatch stop, so that the gate admits and delivers
  nothing more. A stop of
  actuation also withholds every other step the loop runs for the zone and leaves each queued command
  undecided, and outside the drill its command, its approvals, its readback and those effects are not fixed:
  they stand under the same `TBD`, and this step licenses no stop of actuation. A send under a shorter
  authorization is a rollout send, which this end withholds, and no suspension. The end of the wave's
  authorization is the end of that authorization and no suspension: up to it the gate admits and delivers
  restarts toward the target, and RB-emergency-stop's step 2 states the reading that shows it passed.
  Take that end in this order. First, run RB-emergency-stop's step 1 at once, under its own precondition
  and approval. Second, escalate to `{escalation_owner}` at once, waiting for no readback of that step and
  for no read below, with the failed check, the `until_us` last read, each command sent before the stop
  whose decision is unread and each host the wave restarted, and report each unknown as unknown: where that
  step's stop command or its authority is missing, or the controller is not shown to have stopped
  dispatching, the escalation says that the dispatch is not shown stopped and that a renewal is not ruled
  out. While a command sent before the stop stays undecided, that `until_us` is not the wave's end.
  Third, hold the block. While the gate can still admit a restart toward the target or deliver a restart's
  request, and no readback shows the suspension, the wave is not stopped: go on to no later step of this
  runbook and to no step of RB-emergency-stop behind its step 1, send no `Abandon`, and take from
  RB-emergency-stop's step 2 two reads alone, of the decision of each command sent before the stop and of
  `observed_us` against `until_us`, beside step 3's reads of `gate` and of the hosts' reports, which show
  each host the wave restarts meanwhile. A tick that admits nothing is no such readback, and neither is a
  `Held` or a `Verifying`. That bar stands to the exit below whatever state the wave reads, a `Halted` or a
  `Done` included, and behind a readback of the suspension as well: a command sent before the stop can
  still clear a halt or install an authorization, and RB-emergency-stop's step 2 sends no `Abandon` ahead
  of that exit. The block has one exit, the end of the authorization the gate holds as RB-emergency-stop's
  step 2 proves it: `observed_us` at or above its
  `until_us`, in a document that
  RB-emergency-stop step 2 counts, with the decision of every command sent before the stop read and the dispatch stop standing. On a gate that took its wave at a rebuild and on which no command has installed an authorization since, that `until_us` stands on the earlier gate's clock and is compared with no `observed_us`: the exit there is the controller's record of that rebuild's success with no install behind it, of any release or color, where an `Accepted` that installed nothing is no install (RB-emergency-stop step 2); behind such an install the exit is the reading of the end of the authorization that it left. The read of a command's decision is `TBD - BLOCKS EXECUTION` (the Required access row): while a decision is unread or the document's run is
  unproved the exit is not shown, the block stands and the
  escalation stays open. Where each `Start` and each `Rollback` sent before the stop reads `Refused` or holds a recorded refusal by `ZoneLoop::command`, on a record shown to hold every send, and the gate holds no wave of any release, the exit's reading of `observed_us` has no `until_us` to meet: the exit is then shown by those decisions and by the readback that the gate holds no wave: from format 11 on, `gate.release` `null` beside `gate.rebuilt` true in a document that RB-emergency-stop step 2 counts, behind the deciding phase; below format 11, `Idle` with `NoWave` in such a document, and `TBD - BLOCKS EXECUTION` under any other pair, since it prints `state` and `reason` alone, with the dispatch stop standing. Record them in the place of the wave's end; RB-emergency-stop then goes on from its step 2. Where the gate holds a wave of another release, the exit stays the reading of the end of the authorization the gate holds. From that reading the gate admits no restart of the release and delivers none, and
  the wave counts as stopped for the hold below: record that it ran to its authorization's end and was not
  suspended or, where a readback of the suspension exists, that readback with its time, keep the escalation
  open, and go on in RB-emergency-stop from its step 2's abandons to its end, under each step's own proofs
  and approvals. This procedure goes no further behind that exit: a later send is RB-emergency-stop step 4's
  choice and passes this step's pre-send checks again. A request already delivered is not recalled. Where
  that end
  is met with the installed wave at `Done`, as on a return ahead of a later color, send no rollout command and
  move no host. `Done` settles the release's restarts and not the zone: an installed wave that reads `Done` holds
  no unreleased action of its release, and an unreleased `Handoff`, which belongs to no release and does not by
  itself keep the wave from `Done` (`Gate::advance`), can still stand. So enter
  [RB-emergency-stop](RB-emergency-stop.md) for
  the installed release also where no host is in flight: its step 1 stops the zone's dispatch, its step 2 reads
  the zone's unreleased actions and abandons each handoff still unreleased, and its step 4 accounts for each,
  under their own proofs and approvals, and dispatch stays stopped until then. The end counts as quiet only once
  the zone's dispatch is stopped and a readback of the zone shows no command without a decision, no action in
  flight or unreleased and no abandoned action left to account for; that readback is `TBD - BLOCKS EXECUTION`,
  and where it cannot be shown the procedure is not ended and the operator escalates. In either case record the
  read, the stop it met and each host the wave restarted toward the target, keep the hold below to its end, and
  move no host of the color outside the gate (step 3). That read excludes no later writer. A controller's hold,
  taken
  before the last read of the two lists ahead of a send and standing until the end this action states for it, is
  `TBD - BLOCKS EXECUTION`: on runs against `{store_table}` by builds that declare writes of volume
  format 4, where volume format 4 lies outside the volume read range the target's set declares, on runs against
  it by builds that declare writes of shard record format 4, or that create a single-reach shard record
  whatever writes they declare, where shard record format 4 lies outside the
  shard record read range the target's set declares, on runs against it, as a reconciler or as an owner, by
  builds that declare writes of shard record format 5, 6 or 7, where the target's declared shard record write
  range ends below 7, whether or not step 1's lists showed such a build, and on attaches
  by possible writers of `0x8005` ([RB-rollback](RB-rollback.md#a-possible-writer-of-the-sealed-root)), an entry
  whose kind reads unknown among them, where the target's declared recovery block read range leaves `0x8005`
  out. While a stored shard record states single reach, the hold stands as well on a run against `{store_table}`, as an
  owner, and on an attach of a device of the zone, by a build that is not shown to carry the single-reach window rule.
  Where a build that step 1's stop on that rule reads is not shown to carry it, the hold stands on the create of a shard
  record of single reach. The same hold stands on writes of a shard record in format 4 to `{store_table}`, where shard format 4
  lies outside the shard record read range that the target's set declares, that a reader of the zone declares
  or, where the rollout plan names a rollback release, that the rollback's artifact declares, and on writes of
  a shard record in format 5, 6 or 7 for a shard that the accepted park list does not name, where that format
  lies outside the target's declared shard record write range, and the read of the shard records counts for a
  send only where each such write admitted before the hold had ended before that read. A reader of the zone is
  a build that runs or can be started on a host of the zone, the build of this zone's reconciler service or a
  reconciler executable its deployment can start. The reconciler leaves a shard alone by the write
  range its own build declares (`ShardRecord::storable` in `failover/records.rs`, which the zone loop's plan
  reads ahead of `Zone::unwritten`). So where the target's declared range holds a format of 5, 6 or 7 that lies
  outside the shard record write range of this zone's reconciler build, or of a reconciler executable its
  deployment can start, a record can turn to that format behind the read of the shard records, under the hold,
  and that reconciler then plans no step for a shard that the accepted park list does not name (What the code
  does). For such a target the park list stands as that read made it and no longer. Record the two ranges with
  the list ahead of the send. The read of the stored shard records ahead of each later send, renewal, `Resume`
  and move makes the list again, with RB-activation step 11's comparison of each stored format with the
  reconciler's write range, and withholds that act until `{approver}` has accepted a list that holds the shard
  (step 1). A write has ended once the store shows its commit or its
  refusal, or a fence shows that it can no longer commit; a timeout, an unknown outcome, an exited process and
  a read that does not show the write are no such showing. The proof that each such write had ended:
  `TBD - BLOCKS EXECUTION`; without it, do not send. The hold names the target's digest, the build of each
  reader of the zone, `{store_table}` and each device the zone retains, and it stops only a run, an attach, a
  write of a format-4 shard record or a write of a shard record in format 5, 6 or 7 that begins while it
  stands: a run against `{store_table}` or an attach of a device of the zone that was admitted before the hold
  can complete behind the read. That read counts for a send only where each such run and each such attach had
  ended before it or stands, by its build, in the list as read, and each such run by a build that creates a
  single-reach shard record had ended before it. The proof of that is `TBD - BLOCKS EXECUTION`; without it, do
  not send. The hold has one end where a wave of the release is installed, and both of its parts must hold:
  the wave reads `Done` with no host of the color that owns no shard left for the controller to move outside
  the gate (step 3), or it is stopped with no restart toward the target left unreleased; and each abandoned
  restart toward the target holds one of the three proofs of [RB-emergency-stop](RB-emergency-stop.md) step 4.
  At a `Done` and at a stop alike, the hold also stands while the controller's record holds a move outside the
  gate whose host's restart began and has not ended, or whose restart's status cannot be established, whatever
  shard the host owns since. The end of the authorization and the gate's action list do not show that end. An
  `Accepted` decision does not end the hold, and neither does a `Done` or a stop that meets one part alone. A `Done` of an earlier color and the refusal of one send end no hold either while another `Start` or `Rollback` of the release sent under the hold has neither a decision read nor a recorded refusal by `ZoneLoop::command`: that command can still install the wave of a later color.
  The hold's part on writes of a format-4 shard record stands past that end, at a `Done` and at a stop alike,
  until every reader of the zone reads shard format 4 on its declared set; the proof of that is
  `TBD - BLOCKS EXECUTION`. Where the wave ends on a refusal with no wave of the release installed, no wave is
  left to finish or stop, and the hold ends with that refusal. Where a send is withheld before any command is
  queued and no wave of the release is installed, the hold taken for that send ends once the controller shows
  that no command was queued and that no installed wave, pending move or abandoned restart relies on it:
  `TBD - BLOCKS EXECUTION`. Record that end. A later send takes the hold again ahead of its last read. An
  `Abandon` cancels no request: a copy still in transit can reach its owner at the action's tenure. There the
  owner's ledger answers, in the order `Ledger::admit` checks (step 7): a repeat for the latest operation the
  tenure accepted and consumed for an earlier one, each of which starts nothing; busy while another operation
  or a roll runs; and accept where no check refuses, which makes the request the running operation. An
  accepted operation can still resume in place and restart nothing. So neither the arrival of a copy nor its
  admission proves a restart toward the target or rules one out: the hold stands until each abandoned restart
  holds its proof, and a proof that waits on a read RB-emergency-stop marks `TBD - BLOCKS EXECUTION` is
  missing. Example: an accepted wave is stopped, and one abandoned restart shows none of the three proofs; a
  host whose build is a possible writer of `0x8005` is then about to attach a device of the zone. The hold still
  stops that attach: the abandoned request can yet move its owner to a target that decodes no `0x8005` root.
  Last, behind the reads of the two lists and any return to step 1, make the current deployment check again
  for the command about to be sent, under the last deployment check rule of RB-activation step 11's
  per-release entry. Where the controller's evidence that the checked deployment holds through the tick that
  decides the command cannot be shown, withhold the send and take this step's end. Queue a command only once
  every check of this Action has passed. The send: `TBD - BLOCKS EXECUTION`. The start is
  `Command::Start { release, authorization, order }` through `ZoneLoop::command`, its order given as ORDERED states (What the code does); the reconciler service never opens
  the deploy phase (`ZoneLoop::open_deploy` needs `StandbyGate`).
- **Expected invariant:** `gate.state` moves to `Admitting`, then `Verifying`; the first admission is the canary. Within `{wave_spacing_us}` of the gate's first successful rebuild the gate admits no canary, and where no hold, halt or other refusal stands ahead it reads `Verifying` with `spacing`: that rebuild's time spaces each host's next admission (HANDED, What the code does), and a later rebuild of the same gate starts no such wait.
- **Timeout:** two ticks, or, while the gate reads `Verifying` with `spacing` inside that wait, the rest of `{wave_spacing_us}` behind the gate's first successful rebuild on the gate's clock and two ticks more; any other state or reason takes its own step. For an installed wave under this step's end, the block has the bound of
  RB-emergency-stop's step 2 for its reading: the remaining life of the authorization the gate holds plus one
  tick, for a document whose `observed_us` reads at or above that `until_us`, and no wait for a wave that step
  reads lapsed at a rebuild. The bound is for that reading
  and shows no suspension: where the reading is not had by then, as behind a command whose decision stays
  unread or a renewal that installed, the block stands and the escalation stays open.
- **Deviation:** the command's decision reads `Refused` with `digest` or `incompatible`: the release is refused
  before any restart; stop. The tick's outcome names the cause beside that decision (`Detail::Digest` and `Detail::Incompatible` in `failover/rollout/gate.rs`): the digest, the host whose fresh report names it and, for `incompatible`, the first family that fails the comparison with the side, the reported build or the target, whose read range does not hold every version the other writes, below its lowest as above its highest (`rollout::FormatRefusal`). A `digest` detail with no host names the release's own target, for which the list holds no one set. An `incompatible` detail with no host is the gate's own comparison (`Detail::OwnReads` and `Detail::OwnWrites`): it names the family and the side whose read range is too short, the reconciler's own build or the build of the digest it carries. `Refused` with `busy`: an unreleased action is not a restart of this release. It is a restart of another release or a handoff, which belongs to no release (`Action::release` in `failover/rollout/gate.rs`), and behind a `Start` that renews a wave that lapsed at a rebuild a restart of another release alone, since a handoff refuses no such `Start` (`Gate::start`); release it on its evidence or by step 7, then send again behind the action's read of
  the two lists and its other pre-send checks. Example: the `Start` reads `Refused` with `busy`, and before it goes out again a build that
  declares writes of volume format 4 runs against `{store_table}` and its host leaves the fresh reports. The read
  ahead of that send shows the build in the first list: where volume format 4 lies outside the target's volume
  read range the `Start` is not sent again, though the release's set for every fresh report's digest passes the
  gate's check. `halted`: a `Start` is
  refused while a halt is latched; clear it by step 6 and send the `Start` behind the decision of that `Resume`.
  The `Resume` of a halted installed wave goes out alone, never in a batch with a `Start` of another release
  id, with one exception: for a halt `digest` or `incompatible`, step 6 sends the `Resume` and the `Start` of another release id as its replacement batch. Apart from that batch, for a `Start` the halt clears only by the installed release's own `Resume`, under step 6's
  precondition, target proof and approval (TWO-PERSON-REQUIRED); a `Rollback` of another release id that the
  gate installs clears it as well (step 7's Deviation). Where the installed release's fault stands, a `Resume` latches
  again in its own tick: repair the cause first (step 5) or roll back ([RB-rollback](RB-rollback.md)).
  `authorization` (the release's
  color order lacks the wave's color or repeats one, or the release id is bound to another target or descriptor, as well as an expired authorization and one whose `until_us` lies more than `{wave_authorization_us}` above the gate's clock), `rebuilding`, `store` or `order`: correct the named input and send again, under a new order,
  behind the Action's pre-send checks: the same order reads the first refusal again (ORDERED). `overtaken`: the command's order lies at or below the highest order that the gate decided, or at or below its floor, and the command is no copy of the one decided there; it installed nothing. Take the next counter under the open phase's `started_s` from the controller's record, or where that record does not hold it the `started_s` of the phase's next open (ORDERED), and send again behind the Action's pre-send checks.
  The state does not move: read the command's decision before a resend.
  The state reads `Done` and a host of the zone that owns a shard reports another build than the target: compare that host's `color` in `{directory_file}` with the installed release's color order and with the place of the installed color in it, which the controller's record of the last `Start` or `Rollback` that installed gives (the gate's own read of the colors recorded done is `TBD - BLOCKS EXECUTION`, step 3, and an `Accepted` that installed nothing is no such install). A color that stands behind the installed one in the order has yet to run and is no deviation: it goes on under the installed release id, by this step's next `Start`, while no shard-owning color is missing from that order. Each color ahead of the installed one is recorded done, one for which no `Start` was sent included: a first install at a later color records an empty earlier color done, and a `Start` for it reads `Accepted` and installs nothing. A color recorded done whose host gained the shard behind that `Done` takes step 3's record and escalation for such a host. A wave color that the file of the send's `directory_version` showed for no host of the zone restarted nothing: as a planned empty wave of the Target proof that is expected, and otherwise the send named a wrong color and the `Start` for the intended color goes out under this step's checks. Only a color that the order lacks is a missing color. For a missing color the installed release id takes no other color order (`authorization`), and the way on is a repair release: a `Start` of another release id, under this step's pre-send checks and hold, whose color order holds, each once, the missing colors and each color of the installed release's order that is not recorded done, sent first as the Target proof states for a release id that is not installed and then color by color. Example: the order is A, B, color A is recorded done, and a host of color C gains a shard before B is sent: the repair release's order is B, C. It restarts the hosts of the colors its order holds, those the earlier id already moved in a color not recorded done included, since the install of another release id ends the earlier evidence (`Gate::forget`), and no host of a color recorded done. The Target proof's second check reads a repair release against the colors its order holds, and only where a fresh report shows each shard-owning host of every color the order leaves out on the target digest at the send; the Verification row's count adds its restarts to those of the earlier release id, each under its own id, since the gate carries no evidence from one release id to another (`Gate::verified`). A release id whose order lists a finished color as well restarts each shard of that color a second time, as [RB-rollback](RB-rollback.md) step 2 states for a release that changed in a field.
- **Retry or reconcile:** as the lost-reply rule above. Repeat the pre-send checks for each `Start` sent again;
  one wave per zone.
- **Rollback or roll-forward:** a rollback wave ([RB-rollback](RB-rollback.md)).
- **Evidence:** the command and the next documents, the two lists and the shard record read, with its
  `directory_version`, its shard list and each record's format, as read ahead of each send and, for a send
  withheld at that read, the stop it met and each host that an installed wave of the release had restarted.
  Keep the format comparison record for the release this send carries, and a planned rollback's where the
  rollout relies on one, or record why it did not pass the
  check. Keep the proof of the current deployment or the reason it could not be shown. For an installed wave
  under this step's end: the time of
  the dispatch stop, or that it could not be run or was not shown to hold, the
  escalation with the failed check, the `until_us` last read and each command whose decision was unread, the
  readback of the suspension of the wave's restart admissions and of its restart deliveries or that none
  could be had, the reading of RB-emergency-stop's step 2 that ended the block, with each command's decision,
  the `until_us` it read against and the proof that its document came from that authorization's run of the loop, whether the wave ran to that end unsuspended or under the suspension
  that readback shows, and each host the wave restarted up to that reading. Keep the version of `{directory_file}` that the two color checks read, each listed host's `color` with the owner of each shard as that read gave them, and both results, with no key of the file.

### Step 3: Watch the wave

Beside this step: [the controller's rules](../../agents/deploy-controller.md#step-3-of-rb-wave-watch-the-wave) and [what the code does](#the-code-at-step-3).

- **Effect:** READ-ONLY for the watch and for every other read of this step. IRREVERSIBLE, HIGH-BLAST-RADIUS, TWO-PERSON-REQUIRED for the first rebuild behind a reopen over a latched halt, that gate's own or a new gate's that took its record in that rebuild wait, that succeeds with a log that leaves out an unreleased action the gate holds, meant or not: that rebuild ends the action as an `Abandon` ends it, under step 7's proofs and approval, where neither the action's retry nor the action its retry replaced stands in the log. IRREVERSIBLE, HIGH-BLAST-RADIUS, TWO-PERSON-REQUIRED for a reopen of the deploy phase over a gate with no halt, which puts a new gate in the live one's place and stands under the Action's precondition on the loop's queue: nothing returns the replaced gate's names, its readings of a volume retired or deleted, its name-bound latch, the receipts of the handoffs it verified or its ended moves' identities (`Gate::parted`); and a new gate whose rebuild takes no record holds no wave and no evidence of a restart the replaced gate verified, so a wave on it restarts those shards again (`Gate::candidates`). REVERSIBLE, HIGH-BLAST-RADIUS for every other replay of the rebuild log, for a reopen over a latched halt, which keeps the gate and whose bounds alone a further reopen returns, where they are no tighter than the gate's own (Rollback or roll-forward), and for a host's move outside the gate with its `HostMove` and `HostMoved`
- **Precondition:** step 2; or a stop at a rebuild of unresolved result (Global abort, step 2, 6, 7 or 8, or the first send behind step 5's reads), which enters this step's rebuild rule alone, ahead of any send of the step it left, and returns to that step once the controller's record holds a successful rebuild.
- **Target proof:** the zone's `gate`.
- **Action:** read `gate` in `status.json`, or `zones.gate.state` and `zones.gate.reason` in the sealed status,
  each tick, and each admitted host's report: `entries.exit.status`, `entries.recovery`, the digest it reports.
  `status.json` prints the gate's state and reason under their variant names, such as `Halted` and
  `ProgressUnverified` (`fn document` in `crates/kestrike-reconciler/src/status.rs`); the sealed status reads
  the same values as kebab-case labels, such as `halted` and `progress-unverified` (the `gate.state` and
  `gate.reason` labels of `failover/report/status_contract.json`). This runbook writes a state as `gate.state`
  prints it and a reason as its label: `gate.reason` prints `ControlPlane` where a step reads `control-plane`.
  This step reads the gate and the fresh reports and neither list of step 1: the hold of step 2's action stands
  while the wave admits and delivers restarts. A host of the color that owns no shard takes no restart of the
  wave: its move to the target digest is the controller's act outside the gate (What the code does), and that act
  reads neither list. Ahead of each such move read step 1's two lists again and apply its stops to the target,
  with the hold of step 2's action standing from before that read until the move has ended; where a list cannot
  be read, a stop holds or the hold is not shown to stand, the host is not moved. A hold shown to have ended as step 2's action states counts as standing for that read and that move: the move is withheld, and the wave taken to the end below, only at a hold that is neither shown to stand nor shown to have ended so. That read takes in every stored shard record and every stored receipt, listed and read again as step 1 states, with step 1's stop on a stored receipt's format and its stop on a retained shard record's format applied to the target and to the reconciler read ranges RB-activation step 11 names, and with `{approver}`'s acceptance of the park list read again against the list this read makes: a record or a format that cannot be read counts as a list that cannot be read, and that stop as a
  stop on a list. Step 1's stop on a build without the single-reach window rule is made again with that read, as a
  stop on a list. That read takes with it,
  under the same hold, the read of every shard row's shard record and step 1's stored-format stop for the
  target; where a record cannot be read, a shard row of the current directory is not reached or that stop
  holds, the host is not moved, and a change of the directory's shard list behind that read takes it again
  before the move. Record the `directory_version` and the shard list of the shard record read. That read
  counts for the move only with the controller's evidence that both stay in force, and that each record it
  read stays in a format inside the target's shard record read range, and inside its shard record write range or under a shard of the accepted park list, until the move has ended:
  `TBD - BLOCKS EXECUTION`. The read of the two lists and of the shard records counts for the move only
  under the rule step 2's Action states for a send on each run and each attach admitted before the hold,
  with that rule's proof. Where that evidence or that proof cannot be shown or the hold is not shown to stand, the host
  is not moved, and the read counts as one that could not read a list. Where the read of the two lists and of the shard records met a stop, could not read a list or a
  record or did not reach a shard row, the installed wave takes the end below for a move as well, also where it
  reads `Done`: keep the hold, stop the wave's dispatch at once by step 1 of
  [RB-emergency-stop](RB-emergency-stop.md), escalate to `{escalation_owner}` at once, and record the stop
  it met, the shard and its stored format where a stored record met it, and each host the wave restarted
  toward the target. That end's rule for the gate holds for this stop as it holds for a move: that step 1
  does not stop the wave, and the block and its one exit apply. Behind that read and under
  the same hold, each such move has four more preconditions, taken in this order: step 1's format comparison
  record check passes for the installed release; the host's report is fresh and the record holds a verified
  set for the digest the host reports now and for every digest a fresh host of the zone reports now; each of
  those sets and the target's pass [the comparison of two builds](RB-rollback.md#the-comparison-of-two-builds) in the direction of the command that installed the release; and last, the
  current deployment check of step 2's Action passes for the installed release, with the controller's
  evidence that the checked deployment holds until the move has ended, as the last deployment check rule of
  RB-activation step 11's per-release entry states for a move. Where a check fails or cannot be completed, the
  report is not fresh, the record lacks a verified set for one of those digests, a family
  fails that comparison or that evidence cannot be shown, the host is not moved.
  Where the move ends at a list that cannot be read, at a stop on a list, at a hold that is not shown to
  stand, at a family whose comparison fails or cannot be shown, or at a format comparison
  record check or a current deployment check that fails or cannot be
  completed, the installed wave stands past that end and can go on admitting and delivering restarts: stop
  its dispatch at once by step 1 of [RB-emergency-stop](RB-emergency-stop.md), also where it reads `Done`
  and no host is in flight, record each host it restarted toward the target, keep the hold of step 2's
  action to its end and escalate to `{escalation_owner}` at once, as step 2's end states for a failed
  pre-send check. That end's rule for the gate holds here, in that end's order: RB-emergency-stop's step 1
  stops the controller's dispatch and suspends nothing at the gate, a command sent before it whose decision
  is unread can still install a later authorization, the suspension of the installed wave's admissions and
  of its restart deliveries at the gate, with the readback that it took effect, is
  `TBD - BLOCKS EXECUTION`, a mark that covers the stop of the loop's actuation (`ZoneLoop::actuate`) as
  that end states, and the end of the wave's authorization is the end of that authorization and no
  suspension. While the gate can still admit a restart toward the target or deliver a restart's request, and
  no readback shows the suspension, the wave is not stopped: go on to no later step of this runbook and
  to no step of RB-emergency-stop behind its step 1, send no `Abandon`, and take from RB-emergency-stop's
  step 2 the two reads alone that step 2's end names, beside
  this step's reads of `gate` and of the hosts' reports. The block stands, whatever state the wave
  reads, to the one exit of step 2's end: RB-emergency-stop's step 2 reads the end of the authorization the
  gate holds, with the decision of every command sent before the stop read and the dispatch stop standing,
  and that runbook then goes on
  from its abandons. The deployment check fails where it finds an owner the wave restarted onto a build other than the release's target, and it cannot be completed
  where the controller's evidence that the checked deployment holds until the move has ended cannot be
  shown. A report that is not fresh, a fresh report whose digest is absent or cannot be read, and a record that lacks a verified set for a reported digest keep the host in place and stop no wave by this step. That wait has a bound: where the report stays stale or without a readable digest, or the set unverified, past this step's timeout, counted from the check that first kept the host, or a verified set for its digest cannot arrive, record the move as withheld and the rollout as partial, with the host and the digest it last reported or that none could be read, and escalate to `{escalation_owner}`. From that record on the host is taken out of the hosts left for the controller to move outside the gate, which the end of the hold of step 2's action counts.
  Last of all, read again that the host still owns no shard, and hold that reading through the move as the
  deployment check is held: the controller's evidence that the gate admits no transfer onto the host until the
  move has ended is the gate's record of the move, `Gate::host_moves` (What the code does), which also holds the
  gate's last whole reading that the host owns no shard. That record is a reading and no fence: the evidence
  that no other writer of ownership, a standby's takeover or a replacement's flip, gives the host a shard
  between that reading and the end of its restart is `TBD - BLOCKS EXECUTION` (O-12). The controller mints an
  identity for the move, records the move under it before any send, and sends `Command::HostMove` for the host under that identity ahead of the move, and the send for a later color waits until the first `HostMove` of each host left to move has its decision. It moves the host only on an `Accepted` decision and while
  `Gate::host_moves` lists the move under that identity with its `current` flag set, which the gate's latest
  tick alone sets, and with no `refusal` beside the flag. The controller reads the list behind the gate's latest tick as its last act before the restart starts. Where the list shows a refusal, whatever its reason, the controller does not start the restart, keeps the move standing and reads the list again behind a later tick, under the bound below: on that tick the zone holds or is halted, the flight stands above a cap or holds an owner and its standby together, the host reports an exit or a roll, or an owner whose record names the host standby is in flight, stale, not serving or due to roll. That reading narrows the window and closes none: an owner can begin a roll after it, and the evidence that none does until the host's restart has ended is `TBD - BLOCKS EXECUTION` (O-12). Where the `HostMove` is refused,
  the host is not moved: it stays in place, on its build, and the refusal stops no wave by this step. That wait has a bound: from the controller's recorded time of the first refusal of a `HostMove` for the host in this rollout, under any identity, which is the time of the tick that refused it, the `observed_us` of that tick's document, `{wave_progress_us}` later with no `HostMove` for the host accepted, and at once for a refusal that stands for the gate's life (`inventory` from a gate behind the zone loop, whose view holds no inventory, and `receipts`), record the move as withheld and the rollout as partial, with the host and the refusal's reason, and escalate to `{escalation_owner}`. A later refusal of a `HostMove` for the host, under the same identity or a new one, does not restart the count, and an accepted `HostMove` ends it. A refusal `owns` takes the path of a host that gained a shard, below, and not this bound. From that record on the host is taken out of the hosts left for the controller to move outside the gate, which the end of the hold of step 2's action counts. Where the list shows the move with a time and the flag clear, the gate's latest tick gave the move no evidence: the controller does not move the host on that reading and reads the list again behind a later tick. A later reading that shows the flag set and no refusal ends that wait, under this step's other preconditions; elapsed time and a repeated `Accepted` are no evidence. That wait and the wait on a listed refusal share one bound: `{wave_progress_us}` on the gate's clock from the controller's recorded time of the tick behind the first reading, behind the acceptance, that showed the move with a time and the flag clear, or with a refusal, the `observed_us` of that tick's document; the time the list shows is an earlier tick's and starts no count, a reading that lists the move with no time starts none either and is read by the rule on such a move, below, and a repeated `HostMove` neither ends the count nor starts it again. Past it with no reading that shows the flag set and no refusal, record the rollout as partial, with the host, the move's identity, that first reading and the last one, each with the time of its tick, and escalate to `{escalation_owner}`. Where the controller's own record shows that the host's restart never began and that it starts none later, it records the move as withheld and sends the move's `HostMoved`, and from that record on the host is taken out of the hosts left for the controller to move outside the gate, which the end of the hold of step 2's action counts. Where the restart began, or its status cannot be established, the controller records the move as unresolved and sends no `HostMoved`: the move stays standing under the rule for a lost reply, below, and the host stays among those hosts, so the hold of step 2's action stands, until the controller's record shows that the restart has ended, or that it never began and that none starts later. The controller reads a move that `Gate::host_moves` lists with no time by its own record of the phase's rebuilds, whatever reason the gate reads: the list hides every move's time while the gate has not rebuilt, and a successful rebuild restores each move it lists with no time (`Gate::rebuild`) on a gate that can then read `Held` with `rebuilding` through the loop's warm-up. The controller writes each rebuild of the phase into that record ahead of its `ZoneLoop::rebuild_deploy` call and the call's result behind it, as it writes each `Resume` and `Rollback` ahead of its `ZoneLoop::command` call. A rebuild whose result the record does not hold, as behind a crash between the call and the result's entry, counts as a refused rebuild behind the last successful one, whatever state the gate reads. Where that record holds no successful rebuild of the phase, or a refused rebuild behind its last successful one, the move's time is unread and the move stands: the controller rebuilds the phase, as below, with the same log rows, logged times and move identities, which the gate takes again as repeats of what it holds (`Gate::rebuild`), and neither moves the host nor ends the move until a rebuild succeeds. The gate takes that replay as repeats only while it still accounts the log's rows: where the controller's record cannot rule out that a deploy phase behind the unresolved rebuild installed a `Start` or a `Rollback` under another release id than the gate held, a first install on a gate that holds no wave included, the gate can have forgotten verified rows of that log (`Gate::forget`). A gate that never took the log and a gate that took it and forgot its verified rows list the same unreleased actions. Where the controller's record tells the two apart, the controller first reconciles its log with the gate's unreleased actions; where it cannot, the controller does not bring its log into line with the gate, sends no replay and escalates to `{escalation_owner}`. The controller reconciles against a reading of those actions that it takes behind the loop's last `ZoneLoop::actuate`, and sends the replay with no `ZoneLoop::actuate`, `open_deploy` or other rebuild between that reading and the `ZoneLoop::rebuild_deploy` call, as its own record of the loop's calls shows; where one ran between them, or the record cannot show that order, it reconciles again ahead of the replay, and where it cannot, sends no replay and escalates to `{escalation_owner}`. A `Start` or a `Rollback` whose decision the record does not hold can have installed, one queued ahead of the rebuild or carried across a reopen included; one that `ZoneLoop::command` refused, or that a deploy phase decided `Refused`, installed nothing. A replay that holds a row the gate has forgotten is no repeat of it: where an unreleased row of the row's shard stands under another owner or tenure at the replay, the gate refuses the rebuild `Predecessor` and returns to its rebuild wait (`Gate::rebuild`); otherwise it restores the row as an unreleased action, which stands in the flight until a tick verifies it or, behind an `Abandon`, reads an end of its request (POSITIVE-RELEASE), and which the gate grades and bounds as any unreleased action (the grading rule of What the code does and this step's Timeout). An `Abandon` releases the row and ends no halt: where the gate latched one it stands until a `Resume` or a `Rollback` that the gate installs ends it (steps 5 and 6), and the `Accepted` of an `Abandon` shows neither that a halt stands nor that none does (`Command::Abandon`). Where the record's last rebuild of the phase succeeded, a move listed with no time has lapsed and stands, also while the gate reads `Held` with `rebuilding` in its warm-up: the controller starts no restart of the host on that move and asks no rebuild for it. Where its own record shows that the host's restart never began and that it starts none later, it ends the move with a `HostMoved` under the move's own identity, which the gate takes in any state on a tick that fits (`Gate::host_moved`). A tick that the gate refuses at its kept-baseline bound answers that `HostMoved` `Refused` with `inventory`, and the move stays (`Gate::refuse`): the controller first clears that bound, by a listing or an accepted removal that leaves 4,096 or fewer omitted recorded owners, and sends the `HostMoved` again. The host stays under the move, and out of every new role the loop gives, until the controller reads that `HostMoved` decided `Accepted` in the outcome of `ZoneLoop::deployed`; the warm-up holds neither the command nor its decision. Where the move lapses after the host's restart began, the lapse ends the gate's evidence alone: the restart goes on to its end, and the move stays standing and the host stays among the hosts left for the controller to move outside the gate until the controller's record shows that the restart has ended. The controller records the host and escalates to `{escalation_owner}`, and the `HostMoved` follows that end. Where the controller cannot establish whether the host's restart began, as behind a lost reply or for a move that a successor's rebuild restored, it sends no `HostMoved` and keeps the host among those hosts: record the host and escalate to `{escalation_owner}`. The gate refuses a first `HostMove`
  `inventory` on a view that holds no verified inventory of the zone's shard records, and the zone loop's view
  holds none, so the acceptance of a move through the loop is `TBD - BLOCKS EXECUTION` (O-12). While the move
  stands the gate counts its host in the flight, so the wave admits no restart that the move's host would join
  in the flight until the move has ended: a restart of an owner whose record names that host standby holds
  `standby-in-flight` (step 4), and a restart that would add a host to a flight that already holds
  `{wave_hosts}` hosts waits `host-cap`.
  A host that gained a shard is not moved outside the gate: it stays in place. Where the host's own color is
  the installed color and has not read `Done`, the host takes the gate's path: the shard is a candidate of
  the wave, which restarts the host once its checks pass. Where the host's color is recorded done, also
  while a later color of the release is installed, it stays done (`Started::done`) and the gate proposes no
  restart for a host of that color (`Gate::advance`, `Gate::candidates`): record the host and the shard it gained and escalate to `{escalation_owner}`. `gate.release` in `status.json` prints, from format 11 on, the installed color as `color` and the colors recorded done as `done`; a color of the release's color order that is neither is still to run. A `Start` for a later color of the release waits for that
  escalation's answer. That wait has the same bound, counted from the escalation's record: past `{wave_progress_us}` with no answer, the procedure ends with the later color unsent and the rollout partial, and records the host, the shard and the unanswered escalation. A later run of this procedure sends that color only behind the escalation's answer. This bound and the bound of a refused `HostMove` read the gate's clock, on which this step's other timeouts run: the zone loop's elapsed clock, in microseconds, which never steps back and counts suspended time. A count does not carry across a controller restart or a rebuilt gate, whose clock may be another host's or another boot's: the new run starts it again from its first reading of the standing refusal or escalation, and the earlier refusal's record stands as evidence, so each restart lengthens the wait by up to one bound. A restart in place moves that shard's owner to the target only through a `Start` of
  another release id under step 2. Where the shard's record names an enrolled standby whose host runs the target or belongs to a color that stands behind the installed one in the release's order, whose wave is still to run, a handoff of the shard by [RB-handoff](RB-handoff.md), under that runbook's own checks, is the escalation owner's other path, and a send for a later color waits until that transfer has settled onto that standby. The read of the build that the standby's host runs, and that its supervisor would start, for the process that takes the shard: `TBD - BLOCKS EXECUTION`. The condition is read on the transfer's target, which the gate takes from the record's standby at the tick that admits the handoff (`Gate::handoff`), and RB-handoff step 2 marks a handoff that must reach a named standby `TBD - BLOCKS EXECUTION`, a mark this path carries: read the admitted action's target, and where it is another standby than the one read here, the path ends there and the escalation stands, with that target recorded. Where the admitted handoff ends with no transfer, at a refusal, an `Abandon` or an outcome unresolved at RB-handoff's bound, the path ends there the same way, with the shard and the action's state recorded.
  The order at the controller's start: a controller that finds the loop it serves with no open phase, a loop in
  a new process or one never opened, first opens the deploy phase, naming the gate before it read or unread as
  the rule below states (`Predecessor`), and rebuilds it from its action log, its standing moves and the whole last `ZoneLoop::handover` reading, passed unfiltered (`ZoneLoop::open_deploy`, then `ZoneLoop::rebuild_deploy` until it succeeds or the rebuild rule below ends the replay of its log), and sends a command or moves a host outside the gate only behind a rebuild whose success its record holds; where the rebuild rule ends the replay with no such success, it sends neither and escalates. A log that names a row outside the record refuses the rebuild `Conflict` with that row and changes nothing (HANDED). The way on is one of two, and the controller takes one only where its record shows that way's condition. The first is the record, only where no copy left and commands ended no action behind that reading: the controller passes it with the rows that `ZoneLoop::unreleased` gave at the place of that reading, and no other row. An empty log stands for those rows only where the record is not that of a gate in a reopen's rebuild wait: the rebuild that takes such a record ends each unreleased action that its log leaves out, as an `Abandon` ends it and under none of step 7's proofs. The second is the log with no record, only where the log names each action that the lost gate can still have in flight and none that a command ended, since a rebuild restores each logged row unreleased and its copy can leave again, a restart's once this gate decides a `Start` or a `Rollback` of its release `Accepted` (step 2), and, behind an open that passed `Read`, only where the record holds no halt, since a rebuild that takes no record takes no halt and that open presumed none; it costs what a lost record costs, and the gate counts the ends for `owner-ended` from zero, so an end counted ahead of it is forgotten. Where the record shows neither, the controller sends no further rebuild, leaves the phase in its rebuild wait and escalates to `{escalation_owner}`. The controller passes that open a `started_s` strictly
  above every one an earlier loop of the zone opened with (SEQUENCE in the loop's deploy phase): an owner that
  outlives the earlier loop refuses a request at or below the sequence it has seen `LowSequence`, and a
  copy that the phase sends again carries a higher counter under the same `started_s` (`Deploy::send`), which that owner refuses the same way. Where the controller cannot establish such a value, as behind a clock that
  went back, it leaves the successor's phase closed and escalates to `{escalation_owner}`, who has the value taken from the controller's record of the earlier opens, one above the greatest `started_s` it holds, and the open sent; this step gives that repair no bound, since the read of that record is `TBD - BLOCKS EXECUTION` (Required access). The controller makes that choice from its own record of the open it sent to this process of the loop, and from no published status: a status published ahead of an open still reads no `gate`, and one an earlier process published still reads that process's gate. It sends no
  command and no rebuild as a probe: `ZoneLoop::rebuild_deploy` answers `None` for a loop with no open phase,
  and on an open phase whose gate has not rebuilt it is a rebuild as any other: one that the gate refuses
  (`RebuildError`) changes no row or move and leaves the gate in its rebuild wait, and one that the gate takes
  gives the loop the moves of the lists it carries, an empty list included. A read of the loop that tells a closed phase from an open one and changes
  nothing is `TBD - BLOCKS EXECUTION`. A loop in a new process holds a halt of the gate its predecessor lost only where the record it takes holds it or its open names that gate unread: with neither, behind a halt latched later than the record, a rebuild restores the unreleased actions without it, and the loop sends a restored action again where its delivery checks pass. A status shows no halt that the lost gate's last deploy phase latched (the code at step 3). So the controller tells the open what it holds of the gate before it (`Predecessor`, the last argument of `ZoneLoop::open_deploy`). It passes `Read` where no gate of the zone stood before, and where its record holds the earlier gate's last state: a reading counts as that state only where the controller takes it behind the earlier loop's last deploy phase, from `ZoneLoop::deployed`, with no `ZoneLoop::actuate` behind the reading, as a loop ended in order leaves it, and takes the `ZoneLoop::handover` reading that it hands the rebuild at the same place. Where `ZoneLoop::handover` gave no record at that place while `ZoneLoop::rebuilt` read `Some(false)`, as for a gate whose first rebuild never succeeded, the controller passes `Unread`, whatever `ZoneLoop::deployed` read, and hands the rebuild the last record it holds: an older record shows no halt that such a gate held, a presumed one among them. The loop checks none of this, since `ZoneLoop::open_deploy` reads no record: a `Read` that the controller's record does not bear opens a gate with no halt. A reopen names no predecessor: the loop reads the open phase's gate itself, the new gate takes that gate's halt (`Gate::succeeding`), and the argument bears on a first open alone, so a reopen passes `Read`. The successor's gate then opens with the halt that record holds or with none (`Gate::succeed`), as the gate of a reopen takes the halt of the gate it replaces (`Gate::succeeding`). It passes `Unread` behind every other end of the earlier loop, a process that crashed or was killed, a reading whose place among the loop's calls its record cannot show and a reading of `Held` with `rebuilding` among them: no reading of its record then counts as the lost gate's last state, and the successor's gate opens halted under the reason `halted` (`Gate::presume`), a presumed halt that stands over a record with no halt and gives way to the halt of a record that holds one. The controller opens that phase at once, records what its record holds of the lost gate and escalates to `{escalation_owner}`. Behind its rebuild the successor's loop gives hosts their roles again, a new standby and a fresh takeover host among them (What the code does), but for a shard whose restored handoff stands unreleased: while its record names the outgoing owner at the admitted tenure and that owner does not read lost, the plan gives that shard no reservation until the action ends, or until the transfer's standby can serve it no longer while a live owner's report holds its entry of the shard at that tenure with no exit of the action in progress (TRANSFER-HOLDS-RECORDS and `held` in `failover/zone_loop/deploy.rs`; [RB-handoff](RB-handoff.md) step 3). A shard whose owner's host and whose new standby's host both hold an unreleased action is a second exception: its row reads `Enrolling` in phase `Enrolled` with no blocker until one of the two actions ends (`withhold` in `failover/zone_loop/deploy.rs`). The halted gate admits no restart, no handoff and no move and delivers no request: a `Start`, a `Handoff` and a first `HostMove` read `halted` (`Gate::start_head`, `Gate::open`), and no copy of a restored action leaves (`Gate::deliverable`), until a deploy phase decides a `Resume` or installs a `Rollback`. The gate reads `Halted` from the first deploy phase behind its rebuild, the loop's warm-up included, with `halted` or, where the record its rebuild took held a halt, with that halt's reason, so `wave-halted` pages and step 5 reads the halt; step 5 names what the person looks for ahead of the `Resume`, which step 6 sends. Where the controller's record
  reads the lost gate `Halted` in a reading that shows the gate behind the decision of each `Resume` and
  `Rollback` the controller sent to that gate, step 5 reads that halt's reason: the gate holds a latched halt until a `Resume` or a `Rollback` that the gate installs clears it, at the deploy phase that decides the command (`Command::Resume`, `Command::Rollback`), and that phase can latch another halt behind the command (`Gate::tick`). A `Rollback` that the gate refuses installs nothing and leaves the halt, and so does one that the gate answers `Accepted` with no install: a copy of the highest command that it decided, or one of an earlier color of the installed release, on the gate of a reopen as on the gate it replaces (`Gate::ordered`, `Gate::start`). A reading shows the gate behind a decision where it is the outcome of `ZoneLoop::deployed`
  that holds the decision, an outcome `ZoneLoop::deployed` returns later, or the status of a survey taken
  behind the deploy phase that decided the command; the status of the survey that phase actuates shows the
  gate ahead of the decision, also where the controller reads it behind the phase. The controller shows which
  of these a reading is from its own record of the loop's calls; a reading whose place in that record it
  cannot show counts as one ahead of the decision. Where the record holds no such reading of a halt, the lost
  gate's cause is unknown: it shows the lost gate no halt, or shows a halt only ahead of the decision of a
  `Resume` or a `Rollback` sent to that gate, a command whose decision it does not hold included. A `Resume` or
  a `Rollback` that `ZoneLoop::command` refused (`Closed`, `Ahead`, `Full`, `Oversized`) reaches no deploy phase and has
  no decision: the controller's record holds the refusal in the command's place, and the command counts as one not sent to that gate. A `Resume` or a `Rollback` that still waited in the loop's queue at a reopen passed to the gate that reopen installed (`ZoneLoop::open_deploy`) and counts as sent to that gate: its deploy phase decides the command, which can clear the halt that gate took from the gate it replaces. Where the record cannot show that it
  holds every `Resume` and `Rollback` passed to the lost gate, as behind a gap in its sends, a part of it that
  cannot be read or a send it did not write ahead of its call, the lost gate's cause is unknown. Record the lost gate's last published state and any halt its record holds, where one exists, as evidence of the lost gate; the read that shows whether the lost gate latched a halt behind its last published status is `TBD - BLOCKS EXECUTION`, which is why the successor's gate opens halted. Step 6's precondition and target proof are read on the `gate` that the successor's open phase publishes. The rebuild restores each unreleased action of the record it takes, or of the controller's log where it takes none, and the presumed halt keeps its request from leaving: ahead of the `Resume` the controller queues an `Abandon` of each such action, under step 7's or, for a restart, step 5's proofs and approval, at most 64 ahead of one deploy phase, the bound past which `ZoneLoop::command` answers `Full` (`COMMANDS_MAX`), and reads it `Accepted`, or records why the gate sends it again or that step 5 leaves it to its evidence, which the `Resume` then waits for; where the rebuild takes a record, leaving an action out of the log ends none (HANDED), but for the record of a gate in a reopen's rebuild wait, whose first rebuild ends each unreleased action that the log leaves out. The progress bound of a restored action runs from the rebuild while the halt withholds its copies: a `Resume` decided later than `{wave_progress_us}` behind the rebuild halts the gate `progress-unverified` for an action that was kept and never sent (`Gate::action_halt`), but for a row of the record whose count had not begun (Timeout), and that action then ends by step 5's `progress-unverified` line.
  A controller that restarts and finds the loop's phase still
  open does not open it again: an open over a gate with no halt replaces the gate, and the new gate holds the earlier one's wave and verifications as the handover it takes holds them; an open over a latched halt keeps the gate with its wave and its rows and returns it to its rebuild wait, as the rule on a reopen below states. It reads `gate.state` and `gate.reason` and keeps the live gate. Where its record holds no successful rebuild of that gate it brings no row of its log into line with the gate and rebuilds the phase from its log under the replay rule below; where it holds one, it reconciles its log with the gate's unreleased actions only where its record tells a gate that forgot rows of the log from one that never took it, and otherwise escalates to `{escalation_owner}`; a latched halt stays latched for step 5 and step 6.
  A controller that keeps running holds a reopen to that halt as well: `ZoneLoop::open_deploy` on an open
  phase installs a new gate in the live one's place. A new gate, of a successor's open or of a reopen over a gate with no halt, holds none of the lost or replaced gate's names, of its readings of a volume retired or deleted, or of its name-bound latch (`Gate::succeeding`): toward each volume whose entry left the reports before its first tick it stands in the residual that What the code does states. Where the controller's record holds a volume of a shard the directory omits with an attachment to a zone host, one the record shows neither retired nor deleted, the controller sends no `open_deploy` and escalates to `{escalation_owner}` with that record. Where the record shows that gate refusing `inventory` past its name bound, the open waits on step 4's fourth-cause condition, whose proof is `TBD - BLOCKS EXECUTION`. A gate that passed its name bound while it read `Idle`, `Halted`, or `Held` with `rebuilding` published no `inventory` for it, so a record without that refusal does not rule the bound out. Ahead of every `open_deploy` on an open phase the controller rules it out: where its record shows that the directory omitted no shard on any tick of the live gate, that gate named nothing; otherwise by a read of the live gate's latch, which is `TBD - BLOCKS EXECUTION`, and until that read exists the open waits on the same condition. Over a latched halt the new gate is the gate it replaces, under the new bounds and in its rebuild wait (`Gate::succeeding`). The first rebuild behind the reopen that succeeds ends each unreleased action that its log does not hold as an `Abandon` ends it (step 7), so the controller ends an action by leaving it out of that log; a rebuild that the gate refuses ends none. The row stays, abandoned, until the tick that drops it (HANDED), with its identity, its admission time and, for a handoff, its receipt, but for a handoff that reads complete on the first fitting tick behind the rebuild, whose row that tick releases as verified (`Gate::grade_all`): the wave proposes the shard again only once its record moves to a new `(g, E)`, and a canary so ended stays its release's canary, so that release admits no further restart and the way on is a `Start` or `Rollback` of another release id (step 7's Deviation); a controller that wants neither keeps the row in its log. The log holds a retry by the retry's own row or by the row of the action it replaced, and holds a replaced action by the row of its first retry, where the two rows name one host, shard, kind and volume: an action whose retry the log holds ends as replaced, as on the gate it replaces, and not as an `Abandon` ends it. A reopen over a latched halt clears neither the refusal of a name past the bound nor the gate's recorded owners. A reopen over no halt, which a `Resume` decided `Accepted` allows, ends the first alone: the new gate takes the recorded owners back with the record, and a refusal at their bound goes to step 8's removals or to listings that name the shards again. An `Accepted` `Resume` shows no clear halt: a copy of a `Resume` that the gate already decided reads its first `Accepted` and clears nothing (ORDERED), the deploy phase that decides it can latch a halt again (`Gate::tick`), and a fitting tick of the rebuild wait reads `Held` with `rebuilding` whether a halt stands or not. The loop refuses a reopen over a latched halt `Unfit`, and leaves the phase, its queue and its gate as they stood, where the new bounds are tighter than the gate's own (`Gate::fits`, `ZoneLoop::open_deploy`): with `host-cap` or `handoff-cap` for a cap below the gate's own, under which its flight entered, and with `spacing` for a wider spacing than the gate's, since the gate spaces a host from the rows it still holds. The operator then reopens under the gate's own caps and spacing, which the loop takes whatever the gate holds and which keeps the gate and its wave, or ends the halt by step 6 and then reopens, which gives a new gate that takes the controller's record.
  **A reopen over a gate with no halt:** every such reopen, whichever branch of this runbook or of [RB-rollback](RB-rollback.md) asks for it, stands under one precondition on the loop's queue, and `{approver}` approves it at `{oncall}`'s request on the record of that precondition. The reopened phase takes the open phase's queued commands (`ZoneLoop::open_deploy`), and the new gate holds no row and no receipt of the gate it replaces until its first rebuild takes the controller's record, which holds no receipt of a handoff that gate verified (`Gate::succeeding`, `Gate::parted`). By itself the new gate turns a queued `Handoff` away in these cases: ahead of its rebuild it answers `rebuilding` (`Gate::open`); behind its rebuild it answers a copy of a handoff whose row its record or its log restored from that row and admits nothing (`Gate::staged`, `Gate::replayed`); and it answers `moved` where the shard record has left the copy's `(g, E)`, as the record of a completed handoff has (`Gate::handoff`). A copy that meets none of the three goes to the gate's holds and admission checks as a new handoff (`Gate::handoff`, `Gate::check`): a copy of a handoff that the replaced gate held abandoned, whose shard record still stands at the copy's `(g, E)`, is admitted where they pass and the rebuild took no record that holds the handoff's row. A queued `Start` or `Rollback` crosses as well: on a new gate that took the record a `Start` of the earlier gate's release renews the wave that the gate holds lapsed (`Gate::start_head`), and a new gate rebuilt with no record holds no wave, so it installs a renewal of that release as a first wave, over shards the earlier gate had verified (`Gate::start`). So no `Handoff`, no `Start` and no `Rollback` waits in the queue at the reopen. The operator sees that in the controller's record of the loop's calls. Each `Handoff`, `Start` and `Rollback` that the controller passed to `ZoneLoop::command` has in that record either the refusal that its own call returned, `Closed`, `Full` or `Oversized`, which shows that it never entered the queue, or its decision in the outcome of a deploy phase that the record names, as the reading rule below counts a phase's decisions. The record holds none of the three passed behind that phase, and a call whose result the record does not hold counts as a command that waits. From the reading that counts to the `open_deploy` the controller passes none of the three to `ZoneLoop::command`. Where one of them waits, or the record does not show that none waits, the live gate stays in place: the controller passes no further command, lets one deploy phase of the live gate run, which decides each queued command and answers a copy of a handoff it settled from that handoff's receipt (`Gate::replayed`), records that phase's outcome, takes a reading that counts again and reopens behind it. That drain is bounded by this step's Timeout. On a gate in its rebuild wait the reading has another form, since `Held` with `rebuilding` counts as no reading. A gate that has never rebuilt, by a record that holds no successful rebuild of it and none whose result is missing, and whose open named its predecessor `Read` and was no reopen over a halt, holds no halt, and the recorded outcome of the drain phase ends the drain there, with none of the three passed from that phase's actuation to the `open_deploy`. A gate that rebuilt earlier and stands in its rebuild wait, as in the receipts branch below, can latch a halt on the drain phase that `Held` with `rebuilding` does not show: behind a drain there the controller sends no `open_deploy` and escalates to `{escalation_owner}`. Where the record can show neither an empty queue nor that phase's outcome, as behind an outcome that a survey or a later phase displaced, the controller sends no `open_deploy` and escalates to `{escalation_owner}`. The precondition covers a command that waits in the loop and one not yet passed to it; a request already sent to an owner stays outside it. The read of that record is `TBD - BLOCKS EXECUTION` (Required access).
  A reading of the live gate's state counts for a reopen only where the controller takes it behind the loop's
  last deploy phase, from `ZoneLoop::deployed` or from the status of a survey taken behind that phase, with no
  `ZoneLoop::actuate` between the reading and the `open_deploy`: the deploy phase of an actuation can latch a
  halt that no status published ahead of it shows, so every other reading counts as no reading. An outcome that `ZoneLoop::deployed` returns is the loop's cached outcome: the outcome of the last deploy phase, or, where a survey behind that phase did not read whole, the one that survey wrote in its place (`Gate::unobserved`), which holds the gate's state at that survey and no decision. The controller therefore records each phase's outcome behind its actuation and ahead of the loop's next survey. Its record names, for each outcome it reads from `ZoneLoop::deployed`, the deploy phase that gave it or the survey that wrote it; it counts a phase's decisions for the commands that phase took and for no command passed to `ZoneLoop::command` behind that actuation, counts no decision from an outcome a survey wrote, and leaves unknown each decision and each admission of an outcome that a survey, or the deploy phase of the next `ZoneLoop::actuate`, displaced before the record took it: each deploy phase writes its outcome over the cached one (`Deploy::last`), and a tick with no command can admit an action, so such an outcome can hold an admission that the controller's log lacks. Behind such an outcome the controller reads the gate's unreleased actions from the loop (`ZoneLoop::unreleased`), behind the survey or the deploy phase that displaced the outcome and ahead of the loop's next `ZoneLoop::actuate`, writes into its log each action of that read that the log lacks, and goes on; it passes no further command to `ZoneLoop::command` and sends no `open_deploy` ahead of that entry. The read gives the admissions of the displaced phase and none of its decisions: the gate holds unreleased each action that phase admitted and that no deploy phase has verified or ended since, an action that an `Abandon` of the same phase ended stood in that phase's admissions no longer (`Command::Abandon`), and each command decision of the displaced outcome stays unknown until the controller reads it or sends the command again under the checks of that command's own step. No step of this runbook orders a stop of the loop's `ZoneLoop::actuate` for a displaced or unnamed outcome: while no actuation runs the loop carries out no step of its plan, so a shard whose owner is lost and that names no standby is planned a host on every survey and given none. An outcome whose source the record cannot name counts as no reading and takes the path of a displaced outcome: the controller reads the gate's unreleased actions the same way, writes into its log each action of that read that the log lacks, and records the read. The controller shows that order from its own record of the loop's calls, which holds the reading, the `ZoneLoop::actuate` whose deploy phase the reading stands behind, each `ZoneLoop::actuate` behind that one and the `open_deploy` with its time on the gate's clock. The proof reads the loop's calls from that actuation on and none ahead of it: where the record does not hold every `ZoneLoop::actuate` of the loop from that actuation to the `open_deploy`, the read that shows the order is `TBD - BLOCKS EXECUTION` and the reading counts as no reading. A state of `Held` with `rebuilding` counts as no reading: a gate whose rebuild is refused reads `Held` with `rebuilding` ahead of a halt it still holds on a tick that fits (`Gate::advance`) and `Halted` on a tick refused at the kept-baseline bound, which is that tick's reading (`Gate::refuse`), and a rebuild that
  succeeds keeps that halt (`Gate::rebuild`). On such a gate, where the controller's record holds no successful
  rebuild of the open phase or a refused rebuild behind its last successful one, a rebuild whose result the
  record does not hold counting as such a refused one, the controller rebuilds the phase with the same log rows, logged times and move identities, once more at most as the replay rule below bounds it, lets a deploy phase run behind the rebuild that succeeds, and takes a reading that counts, as above, ahead of any reopen. The record decides that rebuild and no reading of the gate does: a rebuild whose result the record does not hold can have succeeded, and its gate then reads as a rebuilt gate reads, which through the loop's warm-up can be `Held` with `rebuilding`, the state a gate behind a refused rebuild reads. No state that the gate publishes therefore shows whether the record still owes the replay, and `ZoneLoop::rebuilt` shows less than that: it answers `Some(true)` while the open phase's gate stands rebuilt and `Some(false)` in its rebuild wait (`Gate::rebuilt`), which tells a rebuild that the gate refused from one that succeeded where no rebuild followed it, and names no log that the gate took. `ZoneLoop::handover` answers for a gate whose first rebuild succeeded, in that wait too, and tells neither. So the controller sends the replay on its record, whatever state the gate reads, and records what `ZoneLoop::rebuilt` answers behind an unresolved rebuild as evidence of it. That replay stands under the limit that the move rule above states: the gate takes the log as repeats only while it still accounts the log's rows, so where the record cannot rule out such an install behind the unresolved rebuild (`Gate::forget`), as where it holds no entry written ahead of a `Start`'s call, the controller reconciles its log with the gate's unreleased actions only where its record tells a gate that forgot rows of the log from one that never took it, on a reading that still holds at the `ZoneLoop::rebuild_deploy` call as the move rule above states, and otherwise sends no replay and escalates to `{escalation_owner}`. A replay that the gate refuses is refused for the log itself or for a row, a move or a release that the gate holds otherwise (`RebuildError`), and it leaves the phase in its rebuild wait, which admits nothing and reads every host as under a move. A replay whose result the record does not hold is shown by no state that the gate publishes: it can have succeeded, as can a rebuild ahead of it whose result the record does not hold, and its gate then ticks as a rebuilt gate does, decides queued commands and delivers restored actions. `ZoneLoop::rebuilt`, read behind that replay, answers `Some(true)` for a gate that stands rebuilt and `Some(false)` for one in its rebuild wait; the controller records that answer beside the missing result and takes the end below on either answer, since the answer names no log that the gate took. In either case the controller sends no third rebuild of that log, records each result it holds and each it does not, sends no command, moves no host outside the gate and escalates to `{escalation_owner}`. A later rebuild of that phase goes out only on that escalation's answer: `{approver}` records which input of the rebuild the answer changed, the log's row, the move or the release that the refusal named, and the controller then sends the changed rebuild once, under this rule from its start, with its entry written ahead of the call; where the answer changes no input it sends none. A gate whose first rebuild has succeeded takes of a later rebuild the action log and the moves alone (`Gate::rebuild`), so a corrected record reaches no such gate by a rebuild: it goes out through a `Resume` decided `Accepted` and a reopen over a gate with no halt, whose first successful rebuild takes both. Behind a missing result the answer names the reading that settled it, and that branch is one call: where `ZoneLoop::rebuilt`, read behind the last rebuild call, answers `Some(false)`, the gate stands in its rebuild wait and admits nothing, and the controller sends the rebuild once, with its entry written ahead of the `ZoneLoop::rebuild_deploy` call, and that call's result ends the branch, a success in the record and a refusal or another missing result by a further escalation with no further call; where it answers `Some(true)`, the reading that names the log a rebuilt gate took is `TBD - BLOCKS EXECUTION`, and the controller sends no rebuild. Two branches lead on from that escalation, the `Length` branch and the `Unfit` branch: where the gate refused the log `Length` for its own readings ahead of its first rebuild, or refused the record `Unfit` under its bounds (What the code does), `{approver}` may have the controller open the phase again once, over a gate with no halt and for `Unfit` under bounds the record fits, under the precondition on such a reopen above, and rebuild it ahead of the new gate's first tick, once the controller's record accounts for each other command still queued, which the new gate takes (`ZoneLoop::open_deploy`); where the phase holds a latched halt the reopen keeps the gate's readings (`Gate::succeeding`), a gate that never rebuilt excepted, over which a reopen gives a new gate that holds its presumed halt and none of its readings, so both branches are closed there: the controller sends no command, records the refusal and the halt, and escalates, and the way on is a successor, the loop in a new process, under this step's rule for a lost gate's halt; a refusal of that rebuild escalates again and opens no further phase. A `Length` refusal has further causes that these branches do not serve, and the refusal names none of them. One is the log's own length: the gate reads 16,384 rows of a log, four times `MAX_HOSTS`, and refuses the log at its next row, whatever the rows hold (`Gate::staged`), so a row that repeats a held row counts and an action and its retry count as two. A new gate reads as many rows, so a reopen changes nothing there: the controller brings its log to one row for each unreleased action, a retry standing for the action it replaced, and sends the changed rebuild once under the rule above, and it escalates a log that still holds more rows. The rebuild's other bounds, the unreleased and abandoned actions of the gate's rows merged with the log's and the recorded owners of a record past their own bound among them, take the escalation above, and the controller drops no unreleased action from its log to make a count fit. Another is the receipts: the gate refuses a log that would take it past 4,096 handoff receipts (`MAX_HOSTS`). It counts receipts over the rows it holds merged with the log's: each handoff once, a retry with the handoff it replaced as one receipt in whichever of the two the rows stand, and a logged row that repeats a held row as none. So a gate at the bound refuses a log that adds one receipt and a gate one below it a log that adds two; it holds every handoff it admitted (RECEIPTS in `failover/rollout/gate.rs`, `Gate::staged`, `receipts_of`). The refusal names no row and no cause, so the controller shows the cause from its own record alone: the handoffs that this gate decided `Admitted` with no receipt mark, the handoffs that an earlier rebuild of this gate restored from its log or took with its record, which stand in no `Handoff` decision of it, and the logged handoffs that are none of them. The controller takes such a row out of the log it gives this gate only where its record shows that the action ended, on its evidence or by an approved `Abandon` (step 7), and then sends the changed rebuild once under the rule above; a handoff that its record shows unreleased stays in the log, and the rebuild stays refused. Where the controller's record shows that the gate holds no halt, as the reopen rule above reads it, `{approver}` may then have the phase opened again once, over that gate, and rebuilt ahead of the new gate's first tick from the whole handover, the log of its reading and the standing moves, under the precondition on such a reopen above, once the record accounts for each other command still queued and for each `Handoff` whose copy can still be sent: the new gate holds the handover's unreleased and abandoned handoffs as receipts, a replaced one with its retry once, so the reopen goes out only where those and the refused handoffs, which a second rebuild of the new gate adds (`Gate::staged`), number 4,096 at most, and a copy of any other handoff is admitted as new. Under a latched halt the reopen keeps every receipt (`Gate::succeeding`), and the branches' rule for a latched halt holds: the controller sends no command, a `Resume` to gain a new gate included, and escalates. Where the record cannot show the cause, the controller sends no further rebuild and escalates. A gate whose last rebuild in that record succeeded reads a latched halt ahead of the
  warm-up hold (`Gate::advance`): a deploy phase that runs behind that rebuild reads `Halted` with the halt's
  reason also while the loop's warm-up runs or a zone host that the directory has not retired has no report the
  loop accepted (`Reason::Rebuilding`), so a deploy phase behind that rebuild that reads `Held` with `rebuilding`
  shows that warm-up, or such a host, and no latched halt, and it still counts as no reading for a reopen. The
  controller sends that gate no
  further rebuild, which ends no warm-up, since a rebuild supersedes the loop's latest survey
  (`ZoneLoop::rebuild_deploy`) and a refused one returns the gate to its rebuild wait (`Gate::rebuild`). It takes
  a reading behind each deploy phase that runs behind that rebuild, from `ZoneLoop::deployed`, and a reading that
  counts and shows `Halted` takes step 5's path at once, while the warm-up still runs, as below: the warm-up
  delays no halt that the gate has latched.
  Where the controller holds no reading of the live gate's state that counts, it reopens no phase, the two branches above excepted: it records
  the reading it holds, or that it holds none, and why that reading does not count, and takes a reading that
  counts, as above, ahead of any reopen; where no reading can count, as where the read that shows the order is
  `TBD - BLOCKS EXECUTION`, the phase stays as it stands. A reading that counts and shows `Halted` takes step
  5's path: the controller reopens no phase until step 5's cause of that halt is repaired and `{approver}`
  agrees, and the reading must still count at the `open_deploy`. Where a `ZoneLoop::actuate` ran behind it, the
  controller takes a reading that counts again ahead of the reopen: the deploy phase of that actuation can clear the halt by a `Resume` or a `Rollback` that the gate installs and latch another (`Gate::tick`), and a halt that the later
  reading shows takes step 5's path of its own, since a repair and approval of an earlier halt give no leave to
  reopen over it. The later reading shows the approved halt, and no later one, only where no `Resume` and no `Rollback` can have cleared that halt between the two readings: the gate latches no halt over one it holds (`Gate::latch`), so the halt stands as approved while no command clears it. A command that `ZoneLoop::command` refused, or that a deploy phase decided `Refused`, clears nothing, and neither does a command whose decision the outcome of the first reading already holds. Every other `Resume` and `Rollback` that a deploy phase can have decided between the two readings counts as one that cleared the approved halt, whether the controller passed it to `ZoneLoop::command` between the readings or ahead of the first one, where it still waited in the queue at that reading: a command whose decision the record does not hold, since a deploy phase can have decided it; a `Resume`; and a `Rollback` decided `Accepted`, since that decision reads the same for an install, which clears the halt, and for a copy or an earlier color, which install nothing (`Gate::ordered`, `Gate::start`). A halt read behind such a command counts as a later halt, whatever its reason, and takes step 5's path of its own. The interval in which the reading must still count runs from
  the reading's time to the `open_deploy`'s on the gate's clock, both in the controller's record, and holds no
  `ZoneLoop::actuate`. Record the halt and escalate to `{escalation_owner}`. Before that reopen it takes each
  action that the halt withheld out of the log it gives the rebuild, under step 7's proofs and approval, or
  records why it sends it again. A loop whose configuration names no controller refuses the open
  `Unserved`; the controller serves no such loop and moves no host of its zone outside the gate. From that
  refusal the loop gives no host a new role and flips no replacement for the rest of its process. The process
  alone holds that state: a loop that starts again under a configuration that names no controller reads no
  host as under a move until the controller's next `open_deploy` reaches it, so the remedy is a start of the loop
  under a configuration that names the controller. Record the refusal and refer the loop's configuration to
  `{escalation_owner}`. The refusal guards nothing ahead of the open it answers, so a zone leaves the
  configuration that names the controller only while the controller's record holds no standing move: the
  controller ends each move of the zone's hosts with its `HostMoved` and starts no further one before a loop
  of the zone starts under a configuration that names no controller. The evidence
  that the loop's configuration names the controller is `TBD - BLOCKS EXECUTION`: the reconciler service's
  configuration file takes no field for a controller, and the service opens no deploy phase (step 2). Four ends of this step can leave a loop that the controller serves with its phase closed or its gate in the rebuild wait, and while that state stands the loop gives no host a new role: no `started_s` above every earlier loop's can be established; the controller's record cannot tell a gate that forgot rows of its log from one that never took them, so it sends no replay; a replay was refused or its result is not held, so no third rebuild, no command and no move follows; and the loop refused the open `Unserved`. The person for each is `{escalation_owner}`. The act is the one this step states at that end: the `started_s` taken from the controller's record of the earlier opens; for a replay that is not sent, a reading of the controller's record that tells the two gates apart, which this step leaves to the escalation's answer; for a refused or unresolved replay, the rebuild with the input that the answer changed, or one of the two branches above; and for `Unserved`, a start of the loop under a configuration that names the controller. This step gives none of the four a bound: each waits on a read of the controller's record or a change of the loop's configuration that is `TBD - BLOCKS EXECUTION` (Required access), so no time can be set for it here. While the phase stands closed or the gate waits for its rebuild, a shard of the zone that needs a host can read `NoCandidate` with `NoEligibleHost`. The standby guide routes that row back to this step beside a `status.json` that holds no `gate`, as while the phase stands closed, and beside one that holds a `gate` it refers the zone to the controller's owner, who reads `ZoneLoop::rebuilt` and takes this step where it reads `Some(false)` ([RB-route-standby-capacity](RB-route-standby-capacity.md)).
- **Expected invariant:** each admitted restart is a same-host restart that loads warm; an owner and its standby
  are never in flight together, beside the residual of a shard the directory omits that What the code does states.
- **Timeout:** `{wave_progress_us}` per unreleased action that has not resumed in place, from the first tick behind its admission on which the gate stands rebuilt with no halt and no zone hold, and across successors (HANDED); a row that a rebuild adds from the log counts from that rebuild, a refusal of the action's own delivery stops no count, and a gate halts no row inside `{wave_window_us}` of taking it and no restart of the installed release while the wave grade's row holds it `own-build` (step 4). A resumed first attempt has no bound, and its retry's bound runs so from the retry's admission. A retry that the gate refuses `host-cap` or `handoff-cap` waits on an exit outside the gate, and the gate shows `Verifying` for it, which is no step of the wave (`Gate::advance`, `Gate::alarm`): such a retry has `{wave_progress_us}` from the controller's recorded time of the first report of the action's host whose entry of the shard shows the action's exit resumed in place, whatever the status read (The code at step 3), and at that bound the wait is escalated to `{escalation_owner}`. A host kept in place ahead of its move outside the gate at a stale report, a report with no readable digest or an unverified set has `{wave_progress_us}` from the check that first kept it. A refused `HostMove` has `{wave_progress_us}` from the controller's recorded time of the first refusal of a `HostMove` for its host, and a refusal that stands for the gate's life ends the wait at once. An accepted move that the list shows with its flag clear or with a refusal has `{wave_progress_us}` from the tick of the first such reading behind its acceptance. A `Start` for a later color that waits for an escalation's answer has `{wave_progress_us}` from the escalation's record. The refused-move, standing-move and later-color bounds read the gate's clock, and a controller restart or a rebuilt gate starts each of them again. A wave that this step takes to step 2's end has the bound of step 2's Timeout for the block's reading. The drain ahead of a reopen over a gate with no halt has a bound from the controller's recorded time of the drain's first `ZoneLoop::actuate`, on the controller's clock, for which the tree fixes no value: `TBD - BLOCKS EXECUTION`. An actuation that runs no deploy phase is no drain; at the bound with no recorded outcome of a deploy phase the controller sends no `open_deploy`, keeps the live gate and escalates to `{escalation_owner}`, and a drain phase whose counted reading shows `Halted` takes step 5.
- **Deviation:** `Held`: [step 4](#step-4-a-held-wave). `Halted`: [step 5](#step-5-a-halted-wave). A wave under the block of step 2's end goes to neither while the block stands: the block bars every later step whatever state the wave reads, a `Held` and a `Halted` included, to its one exit (step 2's end). `Verifying` with `host-cap`, or a `Handoff` refused `host-cap`, while the controller's log of the actions in flight holds 4,096 unreleased actions: the gate admits no action beside 4,096 unreleased ones (`MAX_HOSTS`, `Gate::check_in_place`), whatever the flight holds, so that its log fits a successor's rebuild. The reason names the flight's cap and this count alike, and the controller's log tells the two apart (its read: `TBD - BLOCKS EXECUTION`, Required access). An approved `Abandon` (step 7) frees no place: the gate holds its abandoned and its unreleased actions together to 4,096, so behind it an admission that would add an action reads `receipts` (What the code does). A wait of `{wave_progress_us}` with no restart admitted under `busy` or `host-cap`: first read `entries.tenure` beside `entries.roll_active` of each host that shows the flag, on two of its reports sealed more than 10 s apart, the cap of a roll and a constant of the build (`ROLL_US`, which `Duties::rolling` in `host/duties_roll.rs` takes as the roll's deadline), inside which a roll withdraws its tenure or resumes it in place. The same serving tenure with the flag true in both shows the host busy at both samples, and they can be two rolls: leave `{wave_hosts}` as it is, stop no serving owner for it, and escalate to `{escalation_owner}` with the host, the shard and both reports. No halt and no restart admitted for `{wave_progress_us}` under `host-cap`, `busy`, `owner-in-flight` or `standby-in-flight`: record each reason and the count of hosts in flight, then have `{wave_hosts}` set by the cap's rule, under its upper end, through the site's own change, or escalate to `{escalation_owner}` (What the code does, the host cap).
- **Retry or reconcile:** the controller may send a refused `HostMove` again under the same identity, and after a
  refusal `unknown` it mints a new identity above the host's last ended one; after a lost reply of a `HostMove`
  it reads `Gate::host_moves` first, and a lost reply of a `HostMoved` follows the lost-reply rule of What the
  code does.
- **Rollback or roll-forward:** none for the watch. Nothing returns an action that a rebuild ended by leaving it out of its log: the row stays abandoned, and step 7's Deviation is the way on; the one such row that does not stay abandoned is a handoff that reads complete on the first fitting tick behind the rebuild, which that tick releases as verified. Nothing returns the gate that a reopen over a gate with no halt replaced: the new gate holds what its first rebuild takes from the controller's record. A further reopen over the latched halt returns the earlier bounds alone, and only where those are no tighter than the gate's own: while the halt stands the loop refuses a lower host cap, a lower handoff cap and a wider spacing `Unfit` (`Gate::fits`), and behind the halt's end a reopen under them replaces the gate. No reopen returns what each reopen ends: the loop's record of the copies it sent (`ZoneLoop::open_deploy`) and the time of each standing move's evidence (`Gate::succeeding`). A host that a move outside the gate restarted on the target returns to its build by an approved rollback ([RB-rollback](RB-rollback.md)); its `HostMoved` returns no build.
- **Evidence:** the documents, and the two lists and the shard record read, with its `directory_version`,
  its shard list and each record's format, as read ahead of each move of a host outside the gate. For
  each such move, keep the checks made ahead of it with the digest the host reported, or the check that kept
  the host from moving; for a wave that such a check takes to step 2's end, the stop it met and each host the wave had
  restarted toward the target; and for a host that gained a shard in a color recorded done, the host, the shard and the escalation; and for a host kept in place past this step's timeout, the host, the digest it last reported or that none could be read, the withheld move and the escalation; and for a refused `HostMove`, the host, the refusal's reason and the controller's recorded time of the first refusal on the gate's clock, and past the bound or at a refusal that stands for the gate's life the withheld move, the partial rollout and the escalation; and for an accepted move, the list's reading of its time, flag and refusal behind the gate's latest tick ahead of the restart's start, and for one kept from its start past this step's bound, the host, the move's identity, the first and the last such reading with the time of each one's tick, the move's record as withheld or as unresolved with what the controller's record shows of the host's restart, the partial rollout and the escalation; and for a later color left unsent past this step's bound, the color, the host, the shard and the unanswered escalation. For a wave that the read of the lists and the shard records takes to that end, the stop it met,
  the shard and its stored format where a stored record met it, and each host the wave restarted toward the
  target. For a wave that a restarted owner found on a build other than the release's target takes to that
  end, the owner, the build it ran and each host the wave restarted toward the target. For each wave that
  this step takes to step 2's end, also what step 2's Evidence field names for an installed wave under that
  end: the dispatch stop, the
  escalation, the suspension's readback or that none could be had, the reading that ended the block and the hosts restarted up to it.
  For a lost gate whose recorded
  halt step 5 reads, the reading of that halt, its source, and the outcome of `ZoneLoop::deployed` that holds
  the decision of each `Resume` and `Rollback` sent to that gate, with the order of those readings, of each
  `ZoneLoop::actuate` and of each command among the loop's calls as the controller's record holds it; for each
  `Resume` and `Rollback` that `ZoneLoop::command` refused, the refusal and that the command has no deploy
  decision; and the record's entry of each `Resume` and `Rollback` passed to that gate, written ahead of its `ZoneLoop::command` call, a command that still waited in the loop's queue at a reopen counting as sent to the gate that reopen installed. For a lost gate whose cause
  this step's Action reads as unknown, its last published state and any halt its record holds, where one
  exists, with that halt's place among the loop's calls or that the record cannot show it, the order of its readings, of each `ZoneLoop::actuate` and of each command among the loop's calls as the controller's record holds it, or that the record holds no such order, each gap in the record's sends, each `Resume` and `Rollback` sent to that gate whose decision the record does not hold or that
  `ZoneLoop::command` refused, that its cause is unknown, the successor opened `Unread` with its presumed halt, and the escalation. For a successor opened `Read`, the reading of `ZoneLoop::deployed` and of `ZoneLoop::handover` that the controller counted as the earlier gate's last state, each with its place behind that loop's last `ZoneLoop::actuate` among the loop's calls. For a reopen, the reading of the live gate it counted, its source, the deploy phase that gave the outcome or the survey that wrote it where `ZoneLoop::deployed` gave it, and the survey's tick where a survey gave it, each outcome that a survey or the deploy phase of the next `ZoneLoop::actuate` displaced before the record took it or whose source the record could not name, with the read of the gate's unreleased actions taken behind it (`ZoneLoop::unreleased`), the place of that read among the loop's calls and each action it added to the log, the times on the gate's clock of that reading, of the loop's last `ZoneLoop::actuate`
  and of the `open_deploy`, and the order of the reading, each `ZoneLoop::actuate` and the `open_deploy` among
  the loop's calls as the controller's record holds it; the record's entries of the phase's rebuilds ahead of
  that reading, each with its result or that the record holds none; where a counted reading showed `Halted`,
  that reading, the repair of its cause and `{approver}`'s agreement; each `Resume` and `Rollback` that still waited in the loop's queue at the `open_deploy`, which the new gate takes and which can clear the halt it keeps, with its entry in the record and its decision on the new gate or that the record holds none; and the outcome of the new gate's first deploy phase behind its rebuild, which shows the halt it keeps unless such a command cleared it: a survey ahead of that phase shows the loop's cached outcome and no outcome of that phase, which is `Held` with `rebuilding` where nothing has filled the cache since the open. For a phase opened again on the `Length` branch, the refusal, `{approver}`'s leave, each command still queued at that open and each `Resume` that ended a halt the phase held ahead of it. For a reopen withheld, the reading the controller held,
  or that it held none, and why that reading did not count; or the counted reading that showed `Halted`, with
  its source and its reason, and the escalation. For each reopen over a gate with no halt: `{oncall}`'s request and `{approver}`'s approval of that reopen, what the controller's record showed of each `Handoff`, `Start` and `Rollback` passed to the loop, the refusal or the decision it counted for each, the outcome of the drain phase where one ran, and for a reopen withheld the proof that was missing and the escalation. For each rebuild of the phase, the record's entry written ahead
  of its `ZoneLoop::rebuild_deploy` call and its result behind it, or that the record holds no result and the
  rebuild counted as refused; for a replay that the gate refused, each refusal and the escalation; for a replay whose result the record does not hold, each result the record holds, each it does not, what `ZoneLoop::rebuilt` answered behind it and the escalation; for a later rebuild behind either escalation, the answer, the input it changed and `{approver}`'s record of it; and for a replay where the record cannot rule out an install under another release id behind the unresolved rebuild, a first install on a gate that holds no wave included, each `Start` and `Rollback` it could not rule out, with its decision or that the record holds none, the reconciliation of the log with the gate's unreleased actions, with the order of its reading, each `ZoneLoop::actuate` and the `ZoneLoop::rebuild_deploy` call among the loop's calls, or that none could be made and the escalation.

### Step 4: A held wave

Beside this step: [what the code does](#the-code-at-step-4).

- **Effect:** READ-ONLY
- **Precondition:** `gate.state` `Held`. The Action's two handoff routes for `inventory` read their own
  preconditions in its place, whatever `gate.state` reads, since a refused `Handoff` is a command's decision
  and moves no state. So does its order for a tick that the gate refused whole at its bound on omitted shards:
  the decision of an `Abandon` or of a `Resume` reads `Refused` with `inventory`, and the pair reads `Halted`
  with the halt's reason under a latched halt and `Held` with `rebuilding` on a gate that has not rebuilt
  (`Gate::refuse`). For a refused handoff: the decision of [RB-handoff](RB-handoff.md) step 2's `Handoff`
  reads `Refused` with `inventory`, and the gate admitted no action for it. For an admitted handoff: the
  handoff's shard record stands at the owner, the tenure and the standby its action was admitted at, the gate's
  record of that action shows its retry not admitted, a shard-record read issued after the read of the gate's
  record names the same owner at the same `(g, E)` with the same standby, and a fresh report of its owner host
  or of its target holds an entry for which the gate's check refuses a retry `inventory`. A record whose owner,
  `(g, E)` or standby differs between the two shard-record reads takes this step's `moved` path
  (`Gate::retry`) where `gate.state` reads `Held` with `moved`; where the pair reads `Halted`, `Held` with
  another reason, `Verifying` or `Admitting`, [RB-handoff](RB-handoff.md) step 3 holds that referral until the pair reads so; a change of another field moves nothing, and a record that cannot be read is no proof of a
  move. Those reads show a possible blocker,
  and no reading shows the refusal itself ([RB-handoff](RB-handoff.md) step 3).
- **Target proof:** `gate.reason`, with `gate.moves`, `gate.rebuilt`, `gate.halt` and `gate.unreleased` of the
  same document of `status.json`, from format 11 on
  ([reading the reconciler status](README.md#reading-the-reconciler-status)).
- **Action:** read the reason. The zone inputs `store`, `control-plane`, `hosts` (the zone host hold or a
  self-suspecting host) and `enrolling`, `rebuilding` from warm-up or a host with no report, `resumed` (an action
  resumed in place waits `{wave_retry_us}` for its one retry), `standby-in-flight` and `owner-in-flight` (the
  candidate's partner host is in flight), and a candidate's refusal (`no-standby`, `stale`, `host-unhealthy`, `headroom`,
  `placement`, `owner-not-serving`, `roll`), clear by themselves once their input clears. `control-plane` and `enrolling` are a candidate's refusal as well as a zone input: for each shard that the candidate's host owns, the gate refuses the candidate `control-plane` where the tick's volume listing holds no row of that shard's active volume that reads whole, and `enrolling` where that row lacks the instance of that shard's standby (`standby_ready` in `failover/rollout/gate.rs`), so one row that does not read holds that host's candidate under a listing that reads for every other volume. `host-unhealthy` is the refusal of a restart, of its retry and of its delivery, under a wave that a `Start` or a `Rollback` installed: a fresh report of the restart's host states its `health` unhealthy (`Gate::check`), as a host does for a process that holds or went silent on a shard whose record names a standby on another host (`Agent::healthy` in `host/agent.rs`; the `producer-missing` row of [RB-route-telemetry](RB-route-telemetry.md)). The refusal reads no mark of the command that installed the wave: a restart toward either build ends the tenure of a serving shard on that host, so a rollback's restart waits as a rollout's does. This reason does not clear by an input of the wave: it stands while a process of the restart's host holds or is silent on a shard whose record names a standby on another host. A handoff that takes a serving shard off the host passes the check ([RB-handoff](RB-handoff.md)) and leaves the health bit as it was, since the bit follows the shard whose process holds or is silent and a handoff moves another. So find that shard: in the host's report ([reading a host report](README.md#reading-a-host-report)) it is the entry whose `entries.phase` reads `held`, or whose `entries.ended` reads `held` outside the serving phase, and where no entry reads so it is a shard whose record names the host as owner and a standby on another host and of which the report holds no fresh entry (the `producer-missing` and `shard-silent` rows of [RB-route-telemetry](RB-route-telemetry.md)). Take that shard's own page by its row, from step 2 of [RB-shard-unserved](RB-shard-unserved.md#step-2-open-the-runbook-of-the-cause), and where the reason still stands at this step's timeout, escalate to `{escalation_owner}` with the host and the shard. The reason clears on the first tick whose fresh report of the host states another health; where the standby of the stalled shard takes it over under the installed wave, the gate halts `takeover` on that owner change (step 5). A restart that the gate admitted ahead of the unhealthy report keeps its slot, and the deploy phase withholds its first copy for this refusal (`ZoneLoop::deploy` in `failover/zone_loop/deploy.rs`): the row reads `Verifying` with no reason, and the host's own report states its `health` unhealthy ([reading a host report](README.md#reading-a-host-report)). Its progress bound runs on under the refusal, from the first tick that reads no hold (step 3), so `{wave_progress_us}` behind that tick the gate halts `progress-unverified` (step 5), and once a fresh report of the host states another health one `Resume` sends it (step 6). `operator-hold` is the operator's zone hold of the directory the tick admitted, which `holds.operator` publishes and which the gate reads ahead of `hosts`, so the tick that reads one of the two holds clear answers with the other, and the next document publishes it. Under it the gate admits no restart, handoff or host move and sends no copy of an admitted request until [RB-zone-hold](RB-zone-hold.md) step 1 clears the hold. A set or a clear raises the `directory_version` that step 2's read is bound to, and that read carries on by the rule of [RB-rollback](RB-rollback.md) step 2's Action. The hold spends none of the progress bound of an action of which no copy left: its `{wave_progress_us}` runs from the first tick that reads no zone hold (step 3). An action with a copy out counts on and halts the gate `progress-unverified` on the first tick that reads its age past the bound (step 5; a tick refused whole reads no age, and a tick of the rebuild wait reads it only behind a `Resume` of a standing halt), and the cleared hold leaves that halt latched. While the owner's host runs, step 7 holds a proof for such an action only where it is a restart whose shard record names another owner or another generation (proof 3), or its own host at a later attempt that serves (proof 5). Where no proof of step 7 holds, escalate to `{escalation_owner}` ahead of any `Abandon`. An action whose count began ahead of the hold, and one that a rebuild took from the log with no record, spend their bound under the hold with no copy out (step 3). `own-build`: the build of the reconciler that runs the gate fails the gate's own comparison with the installed release's target (`own_build` in `failover/rollout/gate.rs`: its build reads the target's shard record, volume record, report, coverage page and attachment era, and the target reads its build's shard record, volume record, request and takeover fence; a `Start` compares the wave grade as well, and so does this hold over a release that a `Start` installed). The gate reads it ahead of every zone input and admits, retries and delivers nothing, whatever `Resume` it takes, and the progress bound of each action with a copy out runs on (step 5). Where the row that fails is the wave grade's, the gate verifies no restart of the installed release while the hold stands and halts none of them `progress-unverified`: a restart that completes under the hold stays unreleased, and the gate of a reconciler whose build keeps the grade reads its evidence on its first tick past `{wave_window_us}` that holds a fresh report of the restart's host. Past that bound the gate reads `Halted` with `progress-unverified` in the place of `own-build`, but for such a restart under the wave grade's row: where the reading ahead of the halt was `own-build`, the cause is the reconciler's build, and where that reading was not kept, escalate to `{escalation_owner}` ahead of any `Abandon`. The way out is the start of a reconciler whose build passes the gate's own comparison (`own_build`), or the install of a release whose target passes it. Under the wave grade's row the second way reads `busy` while a restart of the installed release stands unreleased, and this gate releases none on evidence: [RB-emergency-stop](RB-emergency-stop.md) steps 1, 2 and 4 go first, and the `Abandon` of a restart that completed ends on the raised record with its host serving (`spent` in `failover/rollout/gate.rs`). Its gate takes the wave as HANDED states (What the code does): the wave goes on behind a `Start` or a `Rollback` of that release under a new order and a current authorization (step 2), and behind a latched halt a `Start` waits for a `Resume` first. Read the installed release first, since the renewed `Start` admits its canary as soon as the zone reads again. `store` has a second cause, which the store's reads do not
  clear: the gate holds a move outside the gate (`gate.moves` reads above zero) and its view holds no verified
  inventory of the zone's shard records, as the zone loop's view never does, so the gate refuses `store` each
  restart, retry and delivery that every other check admits (`Gate::check`). That hold ends at the
  `HostMoved` of each standing move (step 3); where the controller cannot send it, as for a move that a
  successor's rebuild restored, record the hosts under a move and escalate to `{escalation_owner}`. The store's own input holds ahead of that rule, so a failed read, or a record read absent under a census slot, beside a standing move is the first cause and the move a second one: the `HostMoved` then clears nothing until the store's reads answer. Whenever a wave admits nothing, read `gate.moves`, whatever reason stands: above zero a move outside the gate stands, which can be the second cause of `store`. The count names no host and no cause: those read from the controller's record of its moves (Required access). The hold stops no progress bound, whose halt (step 5) outlasts the `HostMoved`. A `no-standby` for a
  host that owns a shard of `Instance` or `Attached` reach has no input that clears: step 1's Deviation names
  the act. For a shard of shared reach the input is the shard's own row: `gate` names no host and no shard, so
  read the shard rows of the same document for a host of the installed color (`gate.release.color`) that owns a
  shard whose `state` reads another than `Protected` or whose record's `standby:` line reads `none`. The
  refusal ends on the tick that reads that row `Protected` under a named standby, and step 1's Deviation names
  the act for a row that no wait clears.
  `incompatible` as a hold is a refused candidate or retry: a shard's stored format against a
  write range, or the builds at the two ends of a restart or of a resumed handoff's retry (What the code does).
  `digest` as a hold is a resumed handoff's retry between two hosts on two builds on a gate that holds no release
  ([RB-handoff](RB-handoff.md) step 3). For a shard's stored format step 1's park list names the act for that shard, listed or not. Neither clears by waiting while those builds stand: record the digests
  and escalate to `{escalation_owner}`. Step 5's entries for `digest` and `incompatible` are the halt's. `inventory` on a restart or a retry has four causes (`Gate::check`). One: a fresh report of the
  candidate's host, or of a handoff's target, lists a volume of a shard the directory omits whose
  `entries.volume_state` reads neither `retired` nor `deleted`, an unread state included, so the gate cannot read
  whether that shard's owner or standby is in flight. Two: such a volume is named, and the zone's volume listing
  shows the instance of the candidate's host, or of a
  handoff's target, attached to that volume, or cannot show that volume's attachments (it holds no row of the
  volume, a row of it names an attachment that is no instance ID, or a row of it reads the volume in use with
  no attachment record), which counts as an attachment of every
  host. The report the loop holds of any zone host, fresh or stale, a retired host's included whatever the
  loop's evidence shows of that host, names each such volume it lists, and the gate keeps the name once no
  report lists the volume, until the directory lists the shard again or a fresh report reads that shard's
  volume `retired` or `deleted`. A host whose own fresh report lists that volume with every entry `retired` or
  `deleted` is outside the second cause. Three: the gate holds an unreleased action on a shard the directory
  omits and its names lack the action's own shard and volume (BOUND), which refuses every
  host until its names hold that volume under the shard, the directory lists the shard again or the action ends, a name
  of another volume of the shard ending nothing; the gate halts `progress-unverified`
  past `{wave_progress_us}` (step 5), unless a tick read it resumed in place.
  Four: a tick read a name while the gate already kept 4,096 of them
  (`MAX_HOSTS`), which refuses every host, and every removal of step 8, for the gate's life; a new gate, of a successor or of a phase reopened over a gate with no halt, which a latched halt allows only behind a `Resume` decided `Accepted`, is the way on once every named volume is read retired or deleted, or its shard is listed again by a listing
  the old gate judged (What the code does) that still stands at the reopen, and that reopen is the controller's
  owner's. A reopen sent for any other cause meets this condition too: step 3's rebuild rule has the controller rule this cause out ahead of every `open_deploy` on an open phase, since a gate that latched it while `Idle`, `Halted` or unrebuilt shows no `inventory`. A shard listed again with no record of it, or on ticks the gate refused whole alone, counts as
  omitted for this condition. Fewer names in the reports are no such condition: a report can
  drop the entry of a volume that still stands, and a new gate keeps no name of it. The readback of the names
  the gate keeps is no proof of that condition either, since the gate could not keep the name that latched the
  refusal, nor any later name it read while it held 4,096. The proof is a read of every volume of every shard the directory omits and of every listed shard whose listing
  no tick of the old gate judged, from the volume listing by shard and the store's volume records, which is
  `TBD - BLOCKS EXECUTION`: until that read exists, send no reopen behind this cause and escalate. The readback that
  shows which listings a tick of the old gate judged is `TBD - BLOCKS EXECUTION` as well: until it exists, read
  every shard the directory omitted on any tick of the old gate. The reports show the entries
  they hold now, so the reports alone reopen no phase. A new gate keeps no reading of a volume retired or
  deleted either: where a stale or a retired host's report still lists a volume that only the earlier gate read
  so, the new gate names that volume on the first tick that holds the report and keeps the name, and where the
  listing holds no row of the volume it refuses every host until the directory lists the shard again or a fresh
  report reads the volume retired or deleted. The reopen therefore also waits until the loop holds none of those
  reports. Read the report the loop
  holds of each of the zone's hosts, fresh or stale, a host the directory
  retired included, for an entry whose
  `entries.shard` the directory's shard list lacks and whose `entries.volume_state` reads neither `retired` nor
  `deleted`, and read the attachments of each volume such an entry names
  (`aws ec2 describe-volumes --profile {ec2_read_profile} --region {region} --volume-ids <volume id>`): each
  instance that an `Attachments` record names, in any `State`, is a host the gate refuses, and where the read
  returns no such volume, or returns the volume `in-use` with an empty `Attachments` list, the gate refuses
  every host, as it does for the instance-store device of an omitted
  shard of `Instance` reach, which no listing holds: such a hold ends only when the directory lists the shard
  again or a fresh report reads the volume retired or deleted. A later accepted report of the naming host
  without the entry ends no naming, and a volume that only a report which no longer advances names stays named
  as well, so name that host in the escalation. This read shows the entries the reports hold now: the readback
  of the names the gate keeps from earlier ticks, and of its unreleased actions, is `TBD - BLOCKS EXECUTION`,
  so a read that finds no such entry rules out none of the second, third and fourth causes, and the escalation
  then records `inventory` with no entry found. The readback of the refused candidate is `TBD - BLOCKS EXECUTION`. This step only reads
  and escalates, at once for `inventory`, whose input clears by no act of the gate: the way on is
  `{escalation_owner}`'s, by a procedure of its own, either a directory change that
  lists the shard again, under the README's rules for editing the directory file and, where a wave is installed,
  made only once the installed wave admits nothing, stopped by
  [RB-emergency-stop](RB-emergency-stop.md), whose Entry conditions take this stop also where the wave reads `Held`
  and no host is in flight and whose step 1 takes this step's read as its target proof, with its actions accounted
  for, and followed by a new `Start` under
  step 2 (for a rollback wave, a new `Rollback`, or the `Start` that renews a held rollback release, under [RB-rollback](RB-rollback.md) step 2), whose pre-send
  checks read the amended directory's `directory_version` and shard list. With no wave installed, a handoff that
  [RB-handoff](RB-handoff.md) step 2 refused `inventory`, for which the gate admitted no action, starts again at
  RB-handoff step 1 under a fresh lock and target proof; an admitted handoff
  whose retry the gate refuses `inventory` (RB-handoff step 3) starts nothing again: its action stands unreleased,
  the gate admits the retry by itself on the first tick past the change whose checks pass (`Gate::retry`), and
  RB-handoff step 3 waits for that admission and watches the retry under its own id, with no new `Handoff`. Or the
  end of
  that volume's attachment to the host, for a volume that holds no serving owner role. The detach is
  `{escalation_owner}`'s act, by a procedure of its own, and this step shows its end by two reads, each kept as
  evidence, beside the gate's own confirmation, which it records as unread. Read 1, the role: read the shard
  record of the volume's shard ([reading a store record](README.md#reading-a-store-record)) and record the time
  of that read and the host the record names owner; then read the report
  the loop holds of each zone host, fresh or stale, a host the directory retired included.
  A listing of the volume whose `entries.serving` reads `null` counts as no listing for read 1. Such listings
  include a waiting standby's entry, whose `entries.phase` reads `standby`; the entry of a process that has entered
  no tenure, as the `entries.phase` `starting` entry of a held restart's rerun (`Agent::began_short` in
  `host/agent.rs`); and the final entry of an owner process that ended held, with `entries.role` `owner`,
  `entries.phase` `held` and `entries.ended` `held` (`VolumeEntry::held_shape`):
  a held restart's diagnostic entry, or the final entry of a bring-up held on a warm
  load, one whose `entries.metadata` reads `collided` or `metadata-failed` among them. A standby's entry is its
  waiting process's own and shows nothing of an owner on another host. The final entry shows that
  one process ended held and shows no serving state of the process behind it: the host agent seals it from its
  latch through the next incarnation's `Starting` status (HELD-RESTART-LATCH in `host/agent.rs`) and can seal
  that incarnation's `starting` entry once the latch ends, and that
  incarnation can recover and serve while a held report still carries either entry.
  Read 1 closes only where the report the loop holds of the host that the shard record names owner, with a
  `sealed_at_us` later than the time recorded for the read of that record, gives a listing of the volume that
  counts, and no held report lists the volume with `entries.serving` `pre-boundary` or `recovering`, or with
  `entries.role` `owner` and `entries.serving` `serving`; where one lists it `serving` under the role `owner`,
  the volume holds a serving owner
  role, the end of its attachment is outside this step, and the escalation names that entry. A shard record
  that is absent or cannot be read names no owner and leaves read 1 open. Read 1 does not close while the gate holds the volume's name and no held report lists the volume.
  Where read 1 stays open the escalation names each listing of the volume that the held reports give, records
  read 1 as open, and the detach route stays closed for that
  volume. Read 2, the control
  plane: `aws ec2 describe-volumes --profile {ec2_read_profile} --region {region} --volume-ids <volume id>`
  returns the volume with a readable `Attachments` list, in which every record carries an
  `InstanceId` that reads as an instance ID and none is the instance the directory names for the host, in any
  `State`; an empty `Attachments` list counts only beside a `State` of the volume other than `in-use`, since the
  gate reads a volume in use with no attachment record as an attachment of every host
  (`ListedVolume::attachments_of`); a record that reads `detaching` is an
  attachment still, since the gate counts every attachment record
  the listing holds, a record with a missing or unreadable `InstanceId` leaves the read inconclusive, since the
  gate reads such a row as an attachment of every host, and a read that fails or returns no such volume shows
  nothing. The gate's confirmation: the gate's own answer for this host is the readback of the refused
  candidate, which is `TBD - BLOCKS EXECUTION`. Until that readback exists no tick confirms the end for this
  host: a later tick that reads a zone hold, a halt, `authorization`, `stale`, an earlier refusal of the same
  candidate, another candidate's admission or `Idle` with `no-wave` shows nothing of it, and neither does
  `inventory` again, which another host or another volume can cause. Record with reads 1 and 2 that the gate's
  confirmation is unread; the escalation stays open until `{escalation_owner}` closes it on those two reads.
  The bound is `{detach_wait}` from the time `{escalation_owner}` records for the
  detach request: past it without both reads showing the end, whether read 2 still shows a record of the host's
  instance, a read keeps failing or the request's time was never recorded, the end is not shown, and the
  escalation stands with the last result of each read added. The end shown for one host clears that host alone: while the
  volume stays named, each other host the listing shows attached to it stays refused. The hold also clears
  by itself once a fresh report reads that shard's volume retired or deleted and no fresh report lists it in a
  state that counts;
  once no such name stands, the installed wave goes on. That reading has one exception: where the gate holds an unreleased action bound to that volume on the omitted shard, the reading ends the name and starts the third cause's refusal of every host of the zone. An entry that leaves a report while its volume's record
  reads neither retired nor deleted and the shard stays omitted ends no naming and closes no escalation: the gate
  goes on reading the listing for the volume, and the escalation stands until
  the shard is listed again, the volume's record reads retired or deleted, or the end of its attachment is shown. The same check withholds the first copy, a resend or a rebuilt
  row's send of an admitted action not yet delivered whose host or target comes to list such a volume, or comes
  to stand attached to one by the listing, and of every such action while the third or the fourth cause stands
  (`Gate::deliverable`): the gate reads no `inventory` for it, and past
  `{wave_progress_us}` the action can halt
  `progress-unverified` (step 5). On the tick that lists an omitted shard again, the gate compares the shard's
  owner of record with the owner it recorded at the shard's last listing (BASELINE, What the code does): where
  the record names another owner and no transfer of the gate explains the change, the gate halts `takeover` on
  that tick ([step 5](#step-5-a-halted-wave)) and refuses the new `Start` `halted` until step 6's `Resume`.
  Where the tick of a first-color `Start` or `Rollback` of
  another release id lists the shard with its record unread, the gate installs it and the shard keeps the
  recorded owner. A `Start` or `Rollback` of a later color on a tick whose store reads are not whole reads
  `store` (`Gate::start`), the recorded owner stands, and the send goes out again through step 2 once the
  record reads. Either way the tick that reads its record compares it and halts `takeover` on a change. The input of `roll` is
  the report of the owner that the candidate's host stands by for, whose entry reads `entries.roll_due` true, or
  `entries.roll_active` true where no earlier check of the candidate refuses first. `entries.roll_active` reads true while a roll or a requested restart of that owner runs, and clears when the exit restarts the tenure or resumes it in place.
  `entries.roll_due` clears by itself only
  where that owner's duties hold a capture policy and a roll cap: the owner starts its bound roll, and the tenure
  the roll starts reports the flag unavailable or false until it reaches a bound of its own. That roll starts
  over a record that names a standby. An owner built
  without `Duties::capturing` or `Duties::rolling` starts no roll, and no turn of its tenure lowers
  `entries.roll_due` (ROLL-START in `host/duties_roll.rs`), so a `roll` on that flag stands until the tenure ends.
  An owner whose duties also hold the composition of its next start starts its bound roll only once its next
  composition and the clock pass its start admission, which judges that composition and one reading of a
  clock reader opened for the next start: while the admission refuses, the owner starts no roll and asks again
  once per view period, so a `roll` on that flag stands until both pass or the tenure ends. The section of
  [RB-blocker](RB-blocker.md#a-planned-restart-held-on-the-next-starts-composition) runs the clock probe and
  judges its lines ahead of any change of the configuration.
  The `handoff-due` row of the deploy guide [RB-route-deploy](RB-route-deploy.md) tells an owner with no capture
  policy by its `entries.captures.refused`, which reads unavailable; no report field shows a missing roll cap.
  [RB-activation](RB-activation.md#step-9-serving-duties-hold-a-capture-policy-a-roll-cap-and-the-request-intake)
  admits no owner of the second kind to a deployed host. `rebuilding` from a gate that has not yet taken the
  controller's action log (after `open_deploy` or a refused rebuild) clears only when
  `ZoneLoop::rebuild_deploy` succeeds; refer it to the controller's owner. `gate.rebuilt` tells that gate from
  the inputs that clear by themselves: false beside `rebuilding` is the gate with no rebuild, and true is the
  warm-up, a host with no report or a phase that has run no deploy phase yet. Beside `rebuilding` read
  `gate.halt` too: a reason there is a halt that the gate holds under `rebuilding` on each tick that reads its
  view, and [step 5](#step-5-a-halted-wave) reads it. A survey that read no zone and a tick refused at the
  bound of the kept owners publish that halt as `Halted` ahead of the rebuild. None of these calls for `Resume`. For
  the rest: fix the input by its own runbook ([RB-store-degraded](RB-store-degraded.md),
  [RB-control-plane](RB-control-plane.md)). `stale` behind a host that reads lost stands until the directory reads that host retired: take [RB-host-replacement](RB-host-replacement.md), whose step 4 retires it once no shard record names it owner or standby, an `active` host with `--lost <host>` behind its read. The `takeover` halt of its shards takes steps 5 and 6 first. `authorization` clears only when the gate installs a current
  authorization (`Gate::start`): an accepted `Start` or `Rollback` of the installed release for the wave's color
  or a later one, or of another release id, which the gate refuses `busy` beside an unreleased handoff and beside another release's restart that was sent or that this gate cannot know unsent, as each row a rebuilt gate took from a record or a log. On a gate whose held wave names another zone than its view no send clears it: no `Start` and no `Rollback` installs there (`Gate::start_head`), and a `Handoff` and a `HostMove` read `authorization` (`Gate::open`), so send none and escalate to `{escalation_owner}` with the record that the gate's rebuild took. Each such send goes through
  step 2, or for a `Rollback` through [RB-rollback](RB-rollback.md) step 2, whose action makes its format
  comparison record check, its current deployment check and its read of the two lists ahead of it. Behind an abandoned canary the way forward is the replacement's `Start` under a current
  authorization for that release, through step 2, or a `Rollback` of another release id, which
  [RB-rollback](RB-rollback.md) step 2 alone governs; a renewal of the installed release admits nothing. A `Start` of an earlier color of the installed release reads `Accepted` and leaves the installed authorization, so the hold stays. So does a copy of the highest command that the gate decided, where that command read `Accepted` (ORDERED). The renewal that clears an `authorization` hold is a `Start` or `Rollback` of the installed release for the installed color under a new order and a current authorization, whatever expiry the installed one holds, a `Start` only while no halt is latched (`Gate::start_head`). Where the installed release is a rollback, that `Start` is a send of [RB-rollback](RB-rollback.md) step 2, under its approval, checks and hold. `moved` clears when another release id
  replaces the canary's release, after an `Abandon` of a sent canary still unreleased (step 7; until then
  the gate refuses the other release `busy`), or, for a resumed action whose record moved, by an `Abandon` of
  that action (step 7). That other release brings no evidence with it, and a `Start` of it restarts every shard of its color, those that already run the target included. Its color order names each color of a shard owner, as step 2 asks: first those that still hold an owner on another build, a color recorded done whose host gained such a shard among them. Send a `Start` for these alone, under this hold too and behind the settling of each action that stands. Where a color behind them stays unsent, the gate reads the release unfinished: record that color, and the release as partial, with each owner's build as the Verification row reads it. Where no color holds one, send none: the hold ends with the next release. An owner counts as on the target only where the controller's record shows its restart there, since a host's digest names the build of its agent. A `moved` that stands because the tick holds no record of the canary's shard clears by
  itself once a tick holds the record again: step 7's proof 3 fails for it, so do not abandon. While the record
  is unread the gate reads `store`, not `moved`, and this step's `store` input applies. `gate.unreleased`
  tells these apart in part: at zero the gate holds no action that an `Abandon` could release, so the resumed
  action and the unreleased canary are ruled out, and `gate.release.canary_released` reads whether the canary is
  released. Above zero the count names no action: the readback that names one stays
  blocked (Required access). `busy` beside `Held`
  is the refusal of a resumed action's retry for another unreleased action of the gate on the retry's host, on
  its handoff's target or on its shard (`Gate::retry`). It clears by itself when that other action is released on its evidence.
  Where the other action resumed in place as well, neither retry is admitted while both stand, and the gate's
  retries release neither.
  The gate's action list shows which action holds the host (its readback:
  `TBD - BLOCKS EXECUTION`). `gate.unreleased` counts those actions and names none, so this reading stays
  blocked. Step 7 holds no proof for an abandon of either: escalate.
  Where a wave is installed, the route that lists an omitted shard again runs in one order. First the stop by
  [RB-emergency-stop](RB-emergency-stop.md) and that runbook's step 4 account of each action abandoned in the
  zone, with the zone's dispatch stopped and the directory unchanged until the account is whole. Then the
  directory change, and the document that reads the amended `directory_version`. Then the end of the
  controller's stop, as RB-emergency-stop step 1's Rollback or roll-forward states it. Only then the `Start`,
  through step 2. The account is that step's own: its proofs 1 and 2 account for an abandoned transfer's write
  by themselves, and its proof 3 counts for a transfer only with the read that shows the write committed,
  refused or fenced. The transit bound of
  [RB-activation](RB-activation.md#step-7-a-planned-request-in-transit-has-a-bound) replaces no part of that
  account (RB-emergency-stop step 4's Timeout). With no wave installed, the two handoff continuations above
  take no stop and send no `Start`. The `Start` is the one step 2's Precondition admits behind that stop: of
  the stopped release where no action stands abandoned in the zone and every re-listed shard's owner is a host
  of a color the stopped release has not recorded done, which is the installed color while it is not recorded
  done or a color behind it in the order, which the release has yet to run, and of another release id otherwise. A color
  ahead of the installed one is recorded done, one that a first install passed over included. The
  gate answers a `Start` of the stopped release `Accepted` and proposes no restart in a color it recorded done
  (`Gate::start`, `Gate::candidates`), so a re-listed shard whose owner is a host of such a color stays on its
  build under the stopped release: record the host and the shard and escalate, as step 3 states for a host that
  gained a shard behind `Done`, and restart it by the `Start` of another release id.
  `inventory` beside `Held` has two further causes, neither with a refused candidate (COMPLETE and BASELINE,
  What the code does). First, every listed shard of the installed color holds full evidence, no action of the
  release stands unreleased, and the directory omits a member of the wave: the wave reads no `Done`, and a
  `Start` or `Rollback` of a later color reads `order`, until the directory lists the shard again and the wave
  restarts it, by the route above, or [step 8](#step-8-record-a-shards-removal-from-the-zone) records its
  removal. Second, the directory omits more than 4,096 shards with a recorded owner: the gate refuses each tick
  whole, sends no request, and answers each command `inventory` but a `Removed` and a copy of a command it
  already holds, until a directory change that lists shards again or step 8's removals leave 4,096 or fewer.
  Where the reports name a volume under each of those shards, the same ticks take the names past their own
  bound of 4,096 (the fourth cause above): that gate refuses every host and every removal for its life, and step 8's removals wait for a new gate, of a successor or of a phase reopened over a gate with no halt, whose reopen the fourth cause's proof blocks. A
  reopen proves no removal: step 8 still proves each shard's removal on the new gate, by its own reads.
  Under a latched halt such a tick reads `Halted` with the halt's reason, and a `Resume` reads `Refused` with `inventory` and leaves the halt: read the command's decision, not the state, and clear the bound first. Where a latched halt stands on a gate past both bounds, no removal clears the first bound and a reopen keeps both (`Gate::succeeding`), so no `Resume` is decided `Accepted` in the running process until the directory lists shards again: the way on is then a successor, the loop in a new process, under step 3's rule for a lost gate's halt. The list of the kept owners (`Gate::kept`) names
  each omitted shard with its recorded owner; its readback through the controller is `TBD - BLOCKS EXECUTION`
  (O-12). Escalate both at once, as above.
  Under that second cause the order above, the stop first and the directory change behind its account, cannot
  run as written: the gate answers the `Abandon` of an unreleased action `Refused` with `inventory`
  (`Gate::refuse`), so RB-emergency-stop step 2 releases nothing and its step 4 account cannot become whole
  while the bound stands. Run RB-emergency-stop step 1 and step 2's wait for the end of the authorization the gate holds, which a `Start` or a `Rollback` sent before the stop can install later than the `until_us` that step 1 recorded. Where
  the gate holds no unreleased action, step 2 sends no `Abandon` and this order reads no decision of one. RB-emergency-stop step 4 still accounts for each earlier `Abandon` that its step 1's read of the controller's action log finds, under an earlier authorization or wave included, and the order above goes on only once that account is whole; the gate's list of unreleased actions shows nothing of it. Where it holds one, read
  the decision of the first `Abandon`: behind an `inventory` decision send no further `Abandon` until the
  removals below are decided. Then bring the
  count to 4,096 or fewer by [step 8](#step-8-record-a-shards-removal-from-the-zone), under its own
  Precondition and proofs, for omitted shards that left the zone and hold no unreleased action: a `Removed` is
  the one new command the gate decides under the bound. The tick that accepts the removal that leaves 4,096 or
  fewer still answers the `Abandon` of an unreleased action `inventory` and sends no request, and the next deploy phase is the first that can fit the bound: it
  takes its queue, at most 64 commands of every kind (`COMMANDS_MAX`), ahead of its sends, and then sends a due copy of each
  handoff that stays unreleased and deliverable where no halt is latched (`ZoneLoop::deploy`). One queued
  `Abandon` holds its own action alone. So ahead of the removal that would leave 4,096 or fewer, count the unreleased handoffs against the places the queue has free for that phase: where they do not all fit, withhold that removal, keep the controller's stop and escalate to `{escalation_owner}` with both counts. Where they fit, queue behind that accepted removal an `Abandon` for every unreleased
  action ahead of that phase, the handoffs first, and read each decision; an `Abandon` answered `Full` was never queued, and a handoff that the phase reaches
  unabandoned can have a copy under way, and RB-emergency-stop step 4 accounts for it. Once no action stands unreleased and no `Abandon`'s
  decision reads
  `inventory`, the order above goes on from RB-emergency-stop step 2's abandons. Where step 8 cannot bring the
  count down, because the omitted shards are still the zone's, a proof of step 8 fails or the gate refuses the
  removal, the directory change is the one act that clears the bound, and where an action stands unreleased no
  whole account can precede it: keep
  the controller's stop, change nothing, and escalate to `{escalation_owner}` at once with the decision of each
  `Abandon` sent, the unreleased actions as far as read and the count of omitted shards with a recorded owner as far
  as read. A directory change ahead of a whole account is `{escalation_owner}`'s decision, recorded with its
  reason.
  `moved` beside `Held` with every listed shard of the installed color done (COMPLETE): a listed member of the
  wave holds no restart of the release with full evidence, as behind a handoff or a takeover that moved it to
  a host of another color ahead of its restart, or the canary's shard left its host or the zone ahead of the
  canary's full evidence. No act of the gate clears it under the installed release: record the shard and its
  owner, escalate, and restart the shard by the `Start` of another release id through step 2, as for a
  re-listed shard of a color recorded done.
  `receipts` beside `Held` reads one of two bounds (`Gate::check_in_place`). One is the budget of rows: the gate's
  abandoned and unreleased actions together number 4,096 (`MAX_HOSTS`), which `gate.unreleased` and
  `gate.abandoned_rows` show beside `gate.rows_max`. An unreleased action leaves the count when it verifies, and an abandoned one on the tick that drops its row (HANDED). At the bound the gate admits no new restart and no new handoff. An abandoned row then leaves as a writer outside the gate moves its shard's record, a takeover for any row and an owner's restart for a handoff's row, as the install of another release id ends the slot and the canary that hold a restart's row, or as the shard's removal is recorded (step 8): read the two counts on each status, and escalate where they stand at the bound past this step's Timeout. The other is the bound of releases with a canary
  (HANDED), under which the two counts read below `gate.rows_max`: escalate at once with both counts.
- **Expected invariant:** the gate rechecks the input each tick and resumes admissions by itself when a zone input
  clears.
- **Timeout:** `{wave_hold_alarm_us}`. `gate.hold_alarm` reads true once the wave took no step or `Held` stood unbroken for that long, and `wave-held` fires on that status ([RB-route-deploy](RB-route-deploy.md)).
- **Deviation:** the hold outlasts the bound: escalate. For `host-unhealthy`, name in the escalation the host and the shard whose entry holds or is silent, with the page taken for that shard. For `operator-hold`, name in the escalation the run that set the hold and its reason, as [RB-zone-hold](RB-zone-hold.md) step 1 records them; where that step names no setter, say so and give the reason as unknown. For `own-build`, name the installed release; the read of the reconciler's running build is `TBD - BLOCKS EXECUTION` ([RB-activation](RB-activation.md) step 11). For `roll`, name in the escalation the owner whose entry
  reads the flag, with what the `handoff-due` row read on it. For `busy`, name the host and each
  unreleased action that holds it or stands on the retry's shard (the gate's action list and each action's admission time:
  `TBD - BLOCKS EXECUTION`, the readback the code section names), with what `entries.exit.status` reads for each
  in its owner's report. Where the other action has not resumed in place, its step 3 timeout can run past this
  step's: the escalation says when it ends, by the same readback. For `inventory`, name
  the host, the shard, `entries.volume`, `entries.volume_state`, `entries.role` and `entries.serving` of each
  entry the read found, and for each volume such an entry names, each instance its attachment listing shows, with
  the attachment's `State`, or that the read returned no such volume; where the read found no entry, say so,
  since a name the gate keeps, an unreleased action on an omitted shard and the bound on the gate's names each
  refuse with no entry in the reports.
  For `no-standby` and `enrolling`, name the host and the shard, the row's `state`, `blocker` and `closed`, and
  the `standby:` and `reach:` lines of the shard's stored record.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** the reason over time; for `inventory`, each entry the read found, with its host and the report's
  `writer.boot` and sequence, and the attachment listing of each volume such an entry names, with the time of the
  read; for an end of attachment shown, its two reads, the host's instance, the recorded time of the detach
  request and that the gate's confirmation is unread.
  For a shard the directory lists again, the `gate` field of the first tick that
  lists it and each `Start` or `Rollback` sent while the directory omitted it. For a wave held on an omitted
  member or on a member that moved, the shard, its recorded owner and the `gate` field over time.

### Step 5: A halted wave

Beside this step: [what the code does](#the-code-at-step-5).

- **Effect:** READ-ONLY
- **Precondition:** `gate.state` `Halted` (`wave-halted` pages), or `gate.halt` names a reason beside `Held` with `rebuilding` (step 4): `gate.reason` holds the halt's reason on the first path and `gate.halt` on the second. Where the controller's record holds no successful rebuild of the open deploy phase, a phase with no rebuild entry in the record included, or holds behind its last successful rebuild one that the gate refused or whose result the record does not hold, this step's reads go on, since they send nothing and move no host: the controller reads the reason and the host entries, and it takes the rebuild rule of step 3 ahead of the first send of any step behind this one, sending no command and moving no host outside the gate until its record holds a successful rebuild.
- **Target proof:** `gate.reason`.
- **Action:** read the reason and take its line below. Each of the eleven reasons has one line, which names the runbook behind each case. The reason `halted` of a presumed halt, which no tick latches, has the last paragraph of this field.
  - `restart-refused`:
    - A restart that ended refused: open [RB-blocker](RB-blocker.md) for the host.
    - A retirement request or a hold on the shard of an unreleased action, or of a restart that read basic evidence and not yet full evidence: open [RB-blocker](RB-blocker.md) for that shard, whose step 1 holds the branches of `RetirementRequested` and of a hold in neither row nor report.
    - A held restart on the shard of a watched action, a handoff's outgoing owner included: open
      [RB-unknown-write](RB-unknown-write.md). That shard's row reads the blocker `RestartHeld`, or another blocker
      the plan prints first while the owner's report holds the hold: read the owner's host report entry of each
      watched action's shard to find it. Where that other blocker is `OwnerNotReady`, or is `SelfSuspect` or
      `QuorumUnreachable` in state `Protected`, the owner no longer reads live, and the hold is a recorded-holder
      hold or a device-failure hold of the last report the loop holds for that host. Where that entry reads
      `entries.phase` held with `entries.recovery.store` `refused`, check `bump` and next `hold`, the restart holds
      on a bump that was not sent: the shard's row prints no `RestartHeld` for it, and its procedure is
      [the store hold](RB-blocker.md#a-restart-held-on-a-store-error) in the place of RB-unknown-write.
  - `withdrawal`: an owner withdrew its tenure for a cause other than the planned exit. In order, read a watched action's host, each fresh host on the target, then the owner of each shard whose record names a restarted host `standby` ([the code at step 5](#the-code-at-step-5)). Read `entries.withdrawal`, `entries.flip` and `entries.hold` of that entry ([reading a host report](README.md#reading-a-host-report)) and open the procedure [RB-route-ownership](RB-route-ownership.md) names: [RB-retirement](RB-retirement.md) where `entries.flip` reads true, otherwise the section of [RB-blocker](RB-blocker.md) for the withdrawal's label, or for `suspend` its two rows in step 3. Where no entry shows the withdrawal, or the guide names no procedure for its label, escalate to `{escalation_owner}` with the host and the entry.
  - `load-damage`: four readings of the entry of a watched action's serving host, a restart's own host or a handoff's target, at the record's tenure give this reason (`unhealthy`). Read `entries.metadata`, `entries.load_refusal`, `entries.retention` and `entries.read_defects` of that one entry: `entries.load_refusal` beside `entries.metadata` `unloadable`, a warm load that ended refused and holds, with its `entries.load_cause`; `entries.retention` with `first_damage` set, `suffix_damage` above 0 or `omitted` above 0, which beside `open` is a warm load that committed and lost or omitted entries, as the load of a host whose recovery clock is refused omits every saved entry while the shard record keeps its checkpoint, and beside another outcome is the account of a load that ended with no commit; `entries.read_defects` above 0, a read of the tenure that failed its header or chunk check or met another key's record at its extent, which is every read of a saved object where the tenure runs under another record chunk length than the one that wrote it; and `entries.metadata` `open` with no `entries.retention`, a cold open under a set checkpoint reading of the action (`Action::saved`), where the saved set is gone. That last entry reads the dropped load's `entries.load_refusal` only where its incarnation was handed the recovery status of the one that cleared the checkpoint ([RB-blocker](RB-blocker.md#the-cold-fallback-behind-an-unloadable-warm-load)). None of the four clears within the tenure, and a `Resume` latches the halt again while a fresh report holds the reading. Open the recovery guide [RB-route-recovery](RB-route-recovery.md) at the row the entry fits, `retention-damage`, `load-refused` or `load-refused-clock`. Where no row fits the entry, as for a read defect and for a cold open, where that row names no procedure, as `retention-damage` names an observation, or where no entry shows the damage any longer, escalate to `{escalation_owner}` with the host, the shard, the entry, the shard record and the action, and record the cause of a cold open as unconfirmed while the controller's action log, which holds the action's reading, is unread. `omitted` counts the entries the warm load's conversion left out for an absent portable pair or for the tenure's fenced coverage. An entry whose own deadline had finally passed at the load, under a clock reading the recovery trusts, counts in `expired` beside it and halts nothing, whatever its share of the load: at the canary and at each later action read `expired` beside `omitted` and record both. The gate therefore does not see a fault that ends most members early, or all of them where a client reads a refill, and no alarm row reads the count: a trusted clock that runs ahead on the recovering host by more than the members' lives, or one that ran behind on the host that wrote them, ends every member at the load, and one completed read of a refill then releases the shard. So at the canary and at each later action, where the lifetimes that the shard's clients set and the time since the shard's last writes do not explain `expired`, send no further `Start` and escalate to `{escalation_owner}` with the entry and the shard record. Where `expired` reads null the count is unknown: `omitted` then holds those entries too, and above 0 it halts as before. A load whose members have all ended halts for want of progress and not as load damage where nobody reads the shard: the paragraph on such a shard, below the reasons, has its reading and its act.
  - `takeover`: escalate to `{escalation_owner}`. The reason has five cases.
    - A shard record changed owner with no transfer of the gate behind it,
      also on the tick that lists again a shard the directory had omitted, read against the owner of the shard's
      last listing (step 4), and behind a `Resume` for a change that a tick read under the halt that `Resume`
      ended, for which the gate names no shard (step 6's Deviation).
    - An unreleased handoff that the phase sent and whose target the gate holds as the shard's owner reads refused or resumed in place for the first time: the handoff keeps its slot and the reading latches once (`Gate::grade_all`), so behind the escalation of [RB-handoff](RB-handoff.md) step 3's Deviation one `Resume` through step 6 ends that halt with the handoff still unreleased, where a refused handoff past `{wave_progress_us}` of the start of its count (step 3's Timeout) halts `progress-unverified` on the tick of that `Resume`, and a refused handoff whose target's entry reads a takeover halts `takeover` behind every `Resume` and stays with its escalation (`Gate::action_halt`).
    - A row that the rebuild behind a reopen ended: a sent handoff whose target's ownership the first fitting tick behind that rebuild reads as a takeover, or a handoff or a restart that no earlier tick latched and whose grade a tick refused at the kept-baseline bound ahead of that tick read a takeover: that fitting tick halts `takeover` for it whatever its own view shows, or, under a standing halt of another reason, the tick that accepts that halt's `Resume` does (step 3, step 6's Deviation).
    - A handoff's target holds the shard by a takeover: [RB-handoff](RB-handoff.md) step 4's Deviation.
    - A watched
      restart's own host holds the shard by a takeover: its entry at the record's tenure reads `entries.recovery.kind` `takeover` while the
      record names it owner at the restart's generation and above the attempt counter the restart was admitted at, so
      the host took the shard back after another host held it; a restart the gate had not released keeps its slot,
      and an entry that reads `restart`, `lineage` or no kind there is graded on its evidence (`took_over` in
      `failover/rollout/grade.rs`).
  - `replacement-held`: open [RB-correlated-hold](RB-correlated-hold.md). The gate latches this reason from the survey on
    the tick a `Replacing` shard's correlated hold comes due, ahead of the hold's write. Where that write did not
    commit and the other volume recovered, the row still reads `Replacing` and the receipt `held: false`:
    RB-correlated-hold step 2 then stops with nothing to release, and step 6 applies once no row reads
    `ReplacementHeld` and no other volume of the zone reads impaired or lost.
  - `store-regression`: open the store guide `RB-route-store`.
  - `digest`: a fresh host of the zone reports a build for which the installed release lists no format set. Its act is the act below.
  - `incompatible`: a fresh host of the zone reports a build whose listed set fails [the comparison of two builds](RB-rollback.md#the-comparison-of-two-builds) with the target's, in the direction of the command that installed the release. Its act is the act below.
  - `progress-unverified`: where the gate's reading ahead of the halt was `Held` with `own-build`, the cause is the reconciler's build and step 4's `own-build` line gives the way out; the
    gate can also withhold the delivery of an action not yet delivered for a volume of a shard the directory omits,
    and its readback of that verdict is `TBD - BLOCKS EXECUTION`: for every `progress-unverified`, read the reports
    and the attachment listings as step 4 reads them for `inventory` and escalate each entry found at once as step 4
    escalates it; the read neither shows nor rules out a withheld delivery, and a found entry releases no action of
    the halted gate; an unreleased action on a shard the directory omits reads no evidence, so it halts the gate
    so once it stands unverified past `{wave_progress_us}`, behind the `inventory` of step 4's third cause; a
    delivery that the gate withheld `store` beside a move outside the gate ends at the same halt (step 4), so for
    every `progress-unverified` read `gate.moves` as well: above zero a move stands, under which the gate withheld each copy it had yet to send while its view held no verified inventory, and the count shows nothing of a copy sent before the move stood; an owner that refuses a copy, `Busy` under a roll, `NotServing` or `LowSequence`, leaves no entry of it in its report, and the deploy phase sends the operation again under a new sequence once the resend interval has passed, while the record stands at the admitted tenure, no entry of the owner's report for the action's shard at that tenure names the operation and the gate reads the action deliverable and holds no resume of it (`Deploy::resend`), so the halt shows that no verification was read inside the bound and proves the outcome of no copy. A restart whose first copy the gate withheld past the bound, as under `host-unhealthy` (step 4) or under `host-cap` where the zone's own rolls fill the cap, halts here as well, with no copy sent: where this gate admitted it and the deploy phase attempted no copy of it, step 6's `Resume` gives it a new progress bound, and a handoff of which no copy left takes none. Where none of these reads shows the cause, read the host and the shard of each unreleased action from the gate's action list (its readback: `TBD - BLOCKS EXECUTION`, step 7). A shard whose members have all ended takes the paragraph on such a shard below. An action for which one of step 7's proofs holds takes step 7, a host whose instance reads terminated by proof 1 among them. A restart that this gate admitted and of which no copy left takes step 6 once the cause that withheld its copy has cleared. A restart that a rebuild gave this gate takes no new bound from a `Resume`. Where its shard record stands at the action's owner and `(g, E)`, and the owner's entry at that tenure in a fresh report names no exit of the action, in `entries.ended_exit` either, and is no held restart's (`entries.phase` `held`), [RB-emergency-stop](RB-emergency-stop.md) step 2 sends its `Abandon`: on the proof of its step 4's Timeout where the gate holds no wave, else on its proof for an installed wave. Every other restored restart, a finished one of the log among them, takes the next sentence, and one `Resume` by step 6 follows its evidence, which a halted gate reads too. For every other action send no `Abandon`, and no `Resume` ahead of its evidence: take the shard's own page by its row, from step 2 of [RB-shard-unserved](RB-shard-unserved.md#step-2-open-the-runbook-of-the-cause), and escalate to `{escalation_owner}` with the host, the shard and the owner's last entry of it.
  - `owner-ended`: two owners, or one twice, ended by a fault or a signal behind restarts of the installed release. Take [RB-blocker](RB-blocker.md#an-owner-that-ended-by-a-fault-or-a-signal) for each shard whose owner entry reads `entries.ended` `fault`. The act is [RB-rollback](RB-rollback.md), except where its reads name a cause outside the build: then step 6.
  - `resumed-twice`: the act is step 6's Deviation: abandon the retry by step 7 under its `resumed-twice` proof. Ahead of any rollback that Deviation opens [RB-blocker](RB-blocker.md#a-planned-restart-held-on-the-next-starts-composition): an owner whose duties hold the composition of its next start resumes a restart that its start admission refuses, for a line of the next configuration or for the clock that the next start's reader reads, that section's first act reads the clock at the probe's own minute, which names no cause of the earlier refusal, and that section states the evidence a rollback needs.

  Under `progress-unverified` and `takeover`, an owner that serves nothing on the wave's build has one act: [RB-blocker](RB-blocker.md#an-owner-that-no-rollback-restarts). Proof 3 of its step B1 reads `TBD - BLOCKS EXECUTION` today: rename and restart nothing, escalate to `{escalation_owner}`; a decided return is judged apart, under RB-rollback.

  Beside each reason read `gate.unreleased` and `gate.transfers` of the same document: at zero beside `gate.rebuilt` true a `Rollback` of another release id meets no `busy` at that reading; `gate.transfers` above zero is an unreleased handoff, which refuses, and a higher `gate.unreleased` shows no `busy`, as [RB-rollback](RB-rollback.md) step 2 reads them. The counts are of the actions unreleased at that reading: which retry latched `resumed-twice`, and the id that step 7 abandons, read from the gate's action list, whose readback stays blocked (step 7).

  The act for `digest` and for `incompatible`. First read the host whose fresh report carries the build, its `build.digest` ([reading a host report](README.md#reading-a-host-report)), and record the host and the digest. The installed release is not repaired under its id: a `Start` of that id with another list reads `Refused` with `halted`, and behind a `Resume` in its batch it reads `Refused` with `authorization`, since the id is bound to its descriptor. The way on is a release of another id, and the reason says which. For `digest`, its format list holds a verified set for each digest a host of the zone may still report, the offending host's among them (step 1). For `incompatible`, a longer list repairs nothing, since a build has one set: its target is another artifact, whose set passes that comparison, in its own command's direction, with the set of each digest a host may still report. As a return to an earlier build that release goes out as a `Rollback` ([RB-rollback](RB-rollback.md)). As a forward wave it goes out as the replacement batch of step 6, the `Resume` and behind it the `Start` of that release id, which that step allows for these two reasons alone. This step sends nothing. Where the offending host leaves that build, a `Resume` alone goes out by step 6 behind a fresh report of that host that names a digest the installed release lists with a set that passes the comparison: a stale report is no repair, since the gate reads the fresh reports alone.

  A shard whose members have all ended. Nothing is built for this state, and the gate reads it by its standing clauses. A restarted shard whose load installed nothing and omitted nothing is released behind one completed read at its current tenure, `entries.served` above 0 in the entry at the record's tenure (`graded` in `failover/rollout/grade.rs`), which may be a read of a refill, where every other clause of the release holds. A shard that nobody reads keeps `entries.served` at 0, reaches no evidence and halts `progress-unverified` on the first tick past `{wave_progress_us}` from the start of its action's count (step 3's Timeout); `entries.retention.expired` above 0 beside `installed` 0 and `omitted` 0 says that its members had ended. Record the three counts and `entries.served` with that halt. The same account with `omitted` above 0 halts `load-damage` as above, whatever the tenure served. The act behind the `progress-unverified` halt of such a shard, in this order:

  1. Ahead of any put, read `expired` against the lifetimes that the shard's clients set. Where those lifetimes and the time since the shard's last writes explain that every member had ended, go on. Where they do not, escalate to `{escalation_owner}` with the entry and the shard record, and send no put and no `Resume`.
  2. A read of the shard at its current tenure, by its clients or by the operator's own put and get. The put names one key that the operator file keeps for the shard, the same key at every use, which no client names; it carries a life of one minute or more, and it ends `Published`. The get of that key ends `Complete`. The command of the put and the get reads `TBD - BLOCKS EXECUTION` (`Lent::put` and `Handle::get` of the hosted client, `native::hosted`). The put is this act's one write, of one object of the operator's to the shard's cache, and no command of the gate goes out in this step. The put stores the object's deadline as the pair that `Volume::portable_expiry` (`storage::volume::clock`) converts from the owner's trusted clock reading. The conversion of a later warm load counts an entry in `omitted` for two causes (`storage::volume::warm::convert`): it stores the absent pair, or that load's fenced coverage excludes its key, which it does for a key and version it covers, for a key at version 0 that it touches and for each key of a page it holds saturated ([RB-route-store](RB-route-store.md)). So read `entries.absent_pairs` in a report ahead of the put and in one behind it: a count that rose says that a publication of that span stored the absent pair for a cause of the clock, the put possibly among them, and the shard's next restart then halts `load-damage` on its `omitted`; record the rise and escalate. A put whose life had less than a whole millisecond left at its publication stores the absent pair as well, in no part of that count, which is why the life is a minute or more. And send no INVALIDATE of the kept key, at this tenure or at a later one.
  3. A sealed report of the shard's owner that shows `entries.served` above 0 in the entry at the record's current tenure. A get that ends `Missing`, a put that is refused and a read that an entry at an earlier tenure counts release nothing.
  4. The `Resume`, through step 6 and behind that report. A `Resume` ahead of that report halts `progress-unverified` again on its own tick.

  For a load that installed members the gate reads the same clause, one completed read at the tenure, of a recovered entry or of a refill. This step states that as the gate's behavior on this tree: the put and the get above are the act for a load that installed nothing and omitted nothing, and for no other. A release behind a read of a refill is recorded as that, and it is no warm recovery of the shard and counts as none. The cost in a wave: each restarted shard needs one completed read at its new tenure inside `{wave_progress_us}`, so a zone with many quiet shards needs one read a shard in each wave, from its clients or by this act. An ended member is no ground for an `Abandon` (step 7).

  The reason `halted`. `gate.reason` reads `halted` beside `Halted` for a presumed halt alone, which no tick latches: the gate's open named the gate before it unread (step 3), or the record its rebuild took holds the presumed halt of an earlier such open, so this gate holds a presumed halt for the halt that an unread gate may have latched behind the controller's last reading of it. The halt names no cause and a `Resume` reads none, so ahead of step 6 look for the two causes that no later tick of this gate is sure to show. One is an owner that changed with no transfer of the gate: the tick that latches `takeover` records the new owner, and this gate compares a shard's owner with the record it took only while it holds an unfinished wave, an unreleased action or a restart short of full evidence, or holds that shard's owner as a kept owner (BASELINE), so read each shard record's owner and tenure against the controller's log of the lost gate's transfers and its last `ZoneLoop::handover` reading, and escalate a change that neither explains. The other is the store client's alarm of the lost process, which a loop in a new process reads only once its own client raises it: read the lost process's last report of that alarm by the store guide `RB-route-store`. Where that report shows the alarm, the record of the procedure that the store guide names for the alarm's label has to show the repair complete ahead of step 6; an alarm whose label cannot be read goes to that guide's escalation, and a clear alarm of the running loop's own client shows no repair. Step 6's `Resume` goes on those two reads: a presumed halt has no cause of its own to repair. Read the shard rows ahead of that `Resume` as well: where one reads another class than `Served`, take that shard's page first ([RB-shard-unserved](RB-shard-unserved.md#step-2-open-the-runbook-of-the-cause)), since a takeover behind the `Resume` halts the gate again. A gate that shows `halted` answers a `Resume` and a `Rollback` under a new order `Refused` with `rebuilding` until it has completed one tick behind a rebuild that succeeded (`Gate::command`, `Gate::start_head`), so one that waited in the loop's queue ahead of the first rebuild ends no presumed halt, and that refusal is the answer of its order: the command goes out again under a new one (ORDERED). A gate owes the two reads where it shows `halted`, and where the controller's record shows an `Unread` open that no `Resume` decided `Accepted` and no `Rollback` that installed has ended since, the gate's own open or the open of a gate before it on the chain of reopens and handed records that leads to it, however many stand between and whatever reason the gate shows: where the record its rebuild took held a halt, the gate shows that halt's reason, which its own line of the list above reads as well and which is no proof of the lost gate's last state. A command ends such an open only where a gate of that chain, at or behind the open, decided it as a new command: a copy reads the answer of an earlier decision and ends none, and a command of a phase ahead of the open reads `overtaken` on each gate behind it, since the open's floor travels with the gate's record and over a reopen (ORDERED). The reads are owed once for each such open, the open of a gate that was lost ahead of its first rebuild and handed on no record included: each pair is of the gate and the process that were lost ahead of that open, a predecessor that ended in order and a gate that a reopen replaced stand for neither, a clear report of a later process stands for no earlier one, and an open whose lost process the controller's record cannot name counts as a read that cannot be made. The set rests on the controller's record alone, since a gate shows no mark of a presumed halt once the reason of a record's halt stands over it. On a gate that owes them the two reads go ahead of a `Resume` and ahead of a `Rollback` that would install, one of another release id included. The read of the controller's log of transfers and of its `ZoneLoop::handover` reading is `TBD - BLOCKS EXECUTION` (Required access): where either read cannot be made, the controller holds no such reading, a shard's owner changed and neither source explains the change, or the lost process's last report shows the store client's alarm and no record shows its repair complete, send no `Resume` and no `Rollback` that would install, and escalate to `{escalation_owner}`. A loop in a new process meets this stop on this tree, since its controller holds no `ZoneLoop::handover` reading of the lost gate ([the code at step 5](#the-code-at-step-5)): the stop stands. The halted gate still reads each restored restart's evidence, a finished one's `{wave_window_us}` behind the rebuild at the earliest: send no `Abandon` before `{wave_progress_us}` behind the rebuild, and then only as the `progress-unverified` line above states. The stop for a change of owner ends when the escalation's answer explains the change, and the stop for the alarm ends when the record of the store guide's procedure shows the repair complete; an approval and a filed escalation end neither.
- **Expected invariant:** a halted gate admits nothing; the actions already in flight stay until their evidence or
  an `Abandon`.
- **Timeout:** none for the reason and the host entries. The wait for either read of the Action's last paragraph has no bound here: its access is `TBD - BLOCKS EXECUTION`, `{escalation_owner}` holds it, and time that passes releases no stop.
- **Deviation:** on a gate that owes the two reads of the Action's last paragraph, a read that cannot be made, one that shows a change of owner that neither source explains, or a last report of the lost process that shows its store client's alarm with no record of a complete repair: that paragraph's stop and escalation apply.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** the reason and the host entries. For a `progress-unverified` halt whose reads show no cause: the host and the shard of each unreleased action, the owner's last entry of the shard, and the escalation. For a gate that owes the Action's two reads, whatever reason it shows, and once for each `Unread` open that owes them: the entry of the controller's record that shows that open, each shard record's owner and tenure as read, the log of transfers and the `ZoneLoop::handover` reading they were compared with, each change that neither explains with its escalation and the answer that explained it, and the lost process's last report of the store client's alarm with its source and, where it shows the alarm, the record that shows the repair complete or that none was found, or which of these could not be read. Where the acts of this step ran the clock probe, its four lines and its exit status. The same record is kept ahead of a `Rollback` that would install ([RB-rollback](RB-rollback.md) step 2). It records the two reads and is no proof of the lost gate's last state.

### Step 6: Resume

Beside this step: [the controller's rules](../../agents/deploy-controller.md#step-6-of-rb-wave-resume) and [what the code does](#the-code-at-step-6).

- **Effect:** REVERSIBLE, HIGH-BLAST-RADIUS, TWO-PERSON-REQUIRED
- **Precondition:** step 5's cause is repaired, so the halt does not latch again in the same tick: an unreleased
  action that halted the gate reads verified or was abandoned, but for a handoff whose first refusal or first resume in place latched `takeover`, which latches for that reading once and may stand unreleased (step 5), a refused one only inside `{wave_progress_us}` of the start of its count (step 3's Timeout) at the tick that decides the `Resume`: past it that tick latches `progress-unverified`, and the case stays with its escalation, as does a refused handoff whose target's entry reads a takeover, which latches `takeover` behind every `Resume`, inside that bound and past it, since the gate reads the grade ahead of the age (`Gate::action_halt`); a restart that this gate admitted and of which the deploy phase attempted no copy may stand unreleased past its bound as well, once the cause that withheld its copy has cleared: a `Resume` that the gate accepts gives that restart a new progress bound from the first tick behind it that reads no hold (`Gate::renew` in `failover/rollout/gate.rs`), so a canary whose first copy the gate withheld `host-unhealthy` is sent behind one `Resume` once a fresh report of its host states another health (step 4), and a `Resume` under the operator's hold spends none of that bound, while a handoff of which no copy left takes no new bound and is abandoned first (step 7); a restart that halted it after its basic evidence
  shows its fault cleared or reads full evidence (an `Abandon` does not release it); where a wave is installed,
  the action's read of step 1's two lists and of every shard row's record ahead of the `Resume` meets no stop
  and no abandoned restart of it
  lacks a proof of [RB-emergency-stop](RB-emergency-stop.md) step 4, and the Action's format comparison record check and current deployment check pass for the installed release and, where the rollout relies on a planned rollback, its format comparison record check passes for that rollback's release; `{approver}` agrees. On a gate that owes step 5's two reads, whatever reason it shows, step 5's Evidence holds both of that step's reads, for each `Unread` open that owes them, as made ahead of this `Resume`, with no change of owner left unexplained and no alarm of the lost process left without its record of a complete repair, and `{approver}` reads them there. A stale report is no repair of a `digest` or `incompatible` halt: the `Resume` goes out only behind a fresh report of the offending host that names a build the installed release lists, with a set that passes the comparison. The Action's replacement batch is the one exception to the repaired cause, to the pass of the installed release's two checks and to that report: it goes out on its own condition, a fresh report of the offending host that names a digest the new release lists. The halt names no host: the offending host is the one whose report names a digest that the installed release lacks or lists with a set that fails the comparison, read from the host reports ([reading a host report](README.md#reading-a-host-report)), and fresh means fresh to the running loop, by its own report window. Where the host or the freshness of its report cannot be read, send no `Resume`, leave the halt latched and escalate to `{escalation_owner}`. A `Resume` sent while that host's last accepted report is stale ends the halt and repairs nothing: the gate admits no restart on a tick that reads the host's build as unknown, which holds for a host with no unreleased restart and for a host under restart once a tick has read a report of it under another boot than the restart's admission read that names a build (`Gate::unknown_build` in `failover/rollout/gate.rs`). Such a tick reads `Held` with `stale` where no earlier hold stands: an authorization that lapsed at a rebuild or expired under the halt reads `authorization` first. A fresh report of that host that still names a build the release lacks or finds incompatible latches the halt again. Where the controller's record holds no successful rebuild of the open deploy phase, a phase with no rebuild entry in the record included, or holds behind its last successful rebuild one that the gate refused or whose result the record does not hold, stop and go to the rebuild rule of step 3: the controller sends no command and moves no host outside the gate until its record holds a successful rebuild, and it then enters the step it left again and checks that step's preconditions anew.
- **Target proof:** `gate.state` `Halted` with the reason step 5 diagnosed, read now.
- **Action:** behind this `Resume` the wave goes on, on the gate of a reopen as on the gate it replaced. Before the `Resume`, where a forward wave is installed, read the rollout plan again as step 1 states and record its answer either way (the record that holds the plan: `TBD - BLOCKS EXECUTION`): a plan that names a rollback release brings that rollback's checks below, a plan that states none leaves them out, and a plan that gives no answer or cannot be read withholds the `Resume` as a failed check does, with the read below and its stop still made. Before the `Resume`, where a wave is installed, apply step 1's
  format comparison record check and the current deployment check of step 2's Action to the installed release
  and, where the rollout relies on a planned rollback, step 1's format comparison record check to that rollback's release against its own record, with step 1's comparison of the rollback's target with each build the resumed wave leaves in service, made again with the last deployment check below on the deployment as then read;
  for an installed rollback, apply the same two checks of [RB-rollback](RB-rollback.md) steps 1 and 2 to the
  rollback's release (its step 3). Where a check fails or cannot be completed, send no `Resume`,
  leave the halt latched, move no host of the color outside the
  gate and escalate to `{escalation_owner}`. The read below and the stop it can call for are made in both
  cases, whether or not these checks withheld the `Resume`. That read counts only while the hold of step 2's
  action is shown to stand, from before the read until the `Resume` is decided, or is shown to have ended as step 2's action states: a hold that is neither shown to stand nor shown to have ended so counts as a list that cannot be read. Then,
  before the `Resume`, where a wave is installed, read step 1's two
  lists again and apply its stops to the installed release's target and, where the rollout plan names a rollback release, step 1's stops for that rollback's artifact; for an installed rollback, read both lists of [RB-rollback](RB-rollback.md)
  step 1 and apply its two history-list stops and its stop on a writer of a wide shard format to the earlier
  artifact, its stop on a receipt format to each reconciler of the zone as well, where a range that cannot be
  read counts as a list that cannot be read, and each other stop that its step 3 names ahead of this `Resume`. With that
  read, make step 1's stop on a build without the single-reach window rule again, as a stop on a list. That read takes with it,
  under the hold of step 2's Action, the read of every shard row's shard record and step 1's stored-format
  stop for the same target and, where the rollout plan names a rollback release, for that rollback's artifact, for an installed rollback those of RB-rollback step 1; a record that cannot be
  read, or a shard row of the current directory that read did not reach, counts as a list that cannot be
  read, and a change of the directory's shard list behind that read takes it again before the `Resume`. Record
  the `directory_version` and the shard list of the shard record read. That read counts for the `Resume` only
  with the controller's evidence that both stay in force, and that each record it read stays in a format
  inside that target's shard record read range, and inside its shard record write range or under a shard of the accepted park list, until that hold ends: `TBD - BLOCKS EXECUTION`. Where that
  evidence cannot be shown or the hold is not shown to stand, the read counts as one that could not read a
  list. Where a list cannot be read or a stop
  holds, send no `Resume`, leave the halt latched and escalate to `{escalation_owner}`: a `Resume` reads neither
  list, and while the wave stood halted a build that declares writes of volume format 4 or of shard record
  format 4 can have run against the
  store, or a possible writer of recovery block version `0x8005` ([RB-rollback](RB-rollback.md#a-possible-writer-of-the-sealed-root)) attached a device of the zone. That
  read takes in every stored shard record and every stored receipt, listed and read again as step 1 states, with step 1's stop on a stored receipt's format and its stop on a retained shard record's format
  applied to the installed release's target and, where the rollout plan names a rollback release, to that rollback's artifact, or RB-rollback step 1's applied to the earlier artifact, and in either case to the reconciler read ranges RB-activation step 11 names, and with `{approver}`'s acceptance of the park list read again against the list this read makes: a record
  or a format that cannot be read counts as a list that cannot be read, and that stop as a stop on a list.
  The stop below applies in two cases and in no other: that read could not read a list or met a stop, or an
  abandoned restart of the installed wave holds none of the proofs of [RB-emergency-stop](RB-emergency-stop.md)
  step 4. In either case send no `Resume` and, with the halt left latched, stop the installed wave by RB-emergency-stop, whose step 2 abandons each unreleased action and whose step 4 accounts for it, and record each host the wave restarted toward the target: the latched halt admits nothing and sends no further copy of a request (`Gate::deliverable`), and it recalls no copy already sent, so a request in transit for an unreleased action can still restart its host toward the target. Where both lists and every shard row's record are read,
  no stop holds and no
  abandoned restart lacks such a proof, the stop does not apply. The current deployment check is then made
  again last, behind that read, as the last deployment check rule of
  RB-activation step 11's per-release entry states, for an installed rollback with the receipt stop of
  RB-rollback step 2's last check: where it fails or its evidence cannot be shown, send no
  `Resume`, leave the halt latched, move no host of the color outside the gate and escalate to
  `{escalation_owner}`, as at the first check. Behind that check the `Resume` goes out alone, with no `Start` of
  another release id in its batch, under
  this step's precondition. The replacement batch is the one exception, for a halt `digest` or `incompatible` alone (step 5): the `Resume` and behind it the `Start` of another release id, the `Start` under the higher of two new orders. It stands under this step's Effect, approval and rebuild rule. The `Start` passes step 2's precondition, target proof and pre-send checks for its own release, with the last deployment check behind the read of the lists. The installed release keeps this step's read of step 1's two lists and of every shard row's record with its stop, and its proofs of abandoned restarts. Of its format comparison record check and its current deployment check, the batch goes out over one failure alone, the reported build that halted the wave: any other failure withholds the batch as it withholds a `Resume`. The batch goes out only behind a fresh report of the offending host that names a digest the new release lists, and only where every unreleased action of the gate is a restart of the new release id: beside a sent restart of another release id, or an unreleased handoff, the `Start` reads `Refused` with `busy` where no earlier check refuses it. Release that action first, by its evidence or by step 7 with its proof. An `Abandon` shares no batch with the two: the gate would take all three in one tick, and the `Abandon` is the one that cannot be taken back. Two limits stand on the send. First, `ZoneLoop::command` takes one command a call, so a deploy phase can run between the two commands and the queue can refuse the second: the batch goes out only through a controller operation that queues both in order ahead of one deploy phase or queues neither, and that operation is `TBD - BLOCKS EXECUTION` (O-12). Second, the gate clears the halt at the `Resume` whether or not the `Start` then installs (`Gate::command`): a refused `Start` installs nothing, and the halt latches again in that tick only where the tick's fresh reports still show a fault (`Gate::latch`). So read both decisions and the deciding tick's `gate` pair before any other act (the Deviation).
  A `Resume` behind a halt with no wave installed takes neither those two checks nor that read nor that stop: no
  installed release has a record or a target to read them against. The send: `TBD - BLOCKS EXECUTION`. The resume is `Command::Resume { order }`, under a new order (ORDERED), through
  `ZoneLoop::command`. The controller writes the `Resume` into its record of the loop's calls ahead of that
  call, and a gap in that record's sends reads as an unknown cause of a lost gate (step 3).
- **Expected invariant:** the next admission runs the gate's checks again on the tick's fresh reports and reads
  neither list of step 1; clearing only the halt admits the same waiting restart, which inside `{wave_spacing_us}` of the gate's first successful rebuild waits `spacing` as step 2's canary does.
- **Timeout:** two ticks, or step 2's bound inside that wait.
- **Deviation:** the replacement batch's `Resume` reads `Accepted` and its `Start` reads `Refused`, or the `Resume` alone was queued or decided: the new release is not installed. Where the gate reads `Halted` again with the reason step 5 diagnosed, the installed wave stands halted: return to step 5, and a `Start` decided behind that halt reads `Refused` with `halted`. Where it reads any other state, the `Resume` ended the halt and repaired nothing: where the offending host's report is stale on that tick the gate reads `Held` with `stale` and admits no restart (the cases of `failover::rollout::tests::release` on a stale offending report), and a fresh report that still names the build halts it again. Stop that wave by [RB-emergency-stop](RB-emergency-stop.md) and escalate to `{escalation_owner}`. Send neither command again on a lost reply: read both decisions first.
  The `Resume`'s decision reads `Refused` with `inventory`: the gate refused the tick whole at its bound on omitted shards and the `Resume` changed nothing (`Gate::refuse`); send no second `Resume` as it stands and take [step 4](#step-4-a-held-wave)'s order for that bound.
  The gate reads `Halted` again with the same reason: the cause still stands; return to step 5, and for a handoff that resumed in place and whose target then took the shard over, which latches `takeover` behind every `Resume`, abandon it first by step 7's proof 2. It
  reads `resumed-twice`: the action's owner resumed in place again on its retry. The retry stays unreleased, so a
  `Resume` latches again (`Gate::tick`) and a `Rollback` of another release id is refused `busy` (`Gate::start`
  in `failover/rollout/gate.rs`). Where the owner's duties hold no composition of its next start,
  no start admission ran and
  [RB-blocker](RB-blocker.md#a-planned-restart-held-on-the-next-starts-composition) does not apply: read the
  drain's capture pass as this item's last sentences state, and where it is not the cause abandon
  the retry by step 7 under its `resumed-twice` proof, then roll back. Where they hold one, open that section
  ahead of any rollback and
  take its acts in their order. Its first act, the clock probe, reads the clock at the probe's own minute and
  names no cause of the two resumes. Where the probe reads the clock failing, abandon the retry by step 7 under
  its `resumed-twice` proof and roll nothing back: a rollback's restart would be refused on the same clock,
  and that section states the way on behind the abandon. Where that section shows a differing line of the
  configuration refused, abandon the retry by step 7 under its `resumed-twice`
  proof, then roll back. Where that section shows no cause, read the drain's capture pass, and where it is not
  the cause abandon the retry by step 7 under its
  `resumed-twice` proof, roll nothing back and escalate as that section states.
  The drain's capture pass outlasted its deadline where the owner's
  `entries.exit.status` read `resumed-deadline` at both tries, and `entries.checkpoint` of its reports names a
  capture of the owner's tenure whose number rose behind the first try, with `entries.captures.abandoned` as it
  was. That pass ran on behind the resume and published, and a further request takes its checkpoint with no pass
  while the tenure's log stands at most half its delta region above that checkpoint's cut (`publication_stands` in
  `host/duties_roll.rs`): abandon the retry by step 7 under its `resumed-twice` proof, roll nothing back, and hold
  the next request to the floor that [RB-handoff](RB-handoff.md#step-2-request-the-handoff) states for
  `{handoff_deadline}`.
  The gate halts `resumed-twice` for a handoff's retry too (`Gate::action_halt`), and a handoff belongs to no
  release (`Action::release`): there no release is at fault and no rollback follows. Its case ends at the abandon
  of the retry by step 7 and an approved `Resume` after it.
  The gate reads `Halted` with `takeover` behind a `Resume` that ended a halt of another reason. This is one of
  two halts. The first is a noted change: a tick under the earlier halt, the tick that latched it included,
  read a listed shard under another owner with no transfer of the gate behind it, the
  gate noted it, and it halts one time, however many shards changed, ahead of any
  admission (`Gate::note`, `Gate::latch`, `Gate::open`). The note stands for three more states, which the code at step 6 lists; where the rebuild behind a reopen ended a sent handoff, read that shard's owner once more ahead of the `Resume`. The second is
  a fresh change that the tick of the `Resume` read, such as a watched restart that reads a takeover. Read
  each shard record ([reading a store record](README.md#reading-a-store-record)) against the owners that the
  controller's record holds from ahead of the tick that latched the earlier halt, since that tick's own change
  is noted too, and where halts of other reasons than `takeover` followed one another, from ahead of the tick
  that latched the first of them: a standby's takeover during that halt is the common cause, as [RB-blocker](RB-blocker.md)
  describes for a held restart. Where the controller's record holds no such reading, escalate to
  `{escalation_owner}`. Equal owners clear nothing, since a change and a change back leave equal owners: where
  the read shows no changed owner, return to step 5, with two exceptions. Where the controller's record of the rebuild behind a reopen names a sent handoff that the rebuild ended, its last read of `ZoneLoop::handover` ahead of that rebuild names the handoff's target as the shard's owner at the handoff's admitted generation and above its attempt counter, the former owner's reports ahead of the rebuild show the handoff neither refused nor resumed in place and its target's entry no takeover, the handoff did not read verified on the first fitting tick behind the rebuild (the row's own progress in the gate, whose read is `TBD - BLOCKS EXECUTION`; the row's absence from the gate's two lists shows neither reading, since `Gate::unreleased` leaves out every ended row and `Gate::abandoned` a spent one, which a handoff is once its target owns the shard), a fresh report of that tick shows the target's entry of the shard in present service, since a handoff whose target's entry reads out of present service can wait on that tick and the gate reads nothing against a waiting handoff (`Gate::grade_all`), this `takeover` is the gate's first behind that rebuild with no `Rollback` and no `Start` of another release or color installed between, which would clear the handoff's note (`Gate::start`, `Gate::latch`), and the read shows every shard under the owner it is compared with, the ended handoff contributed to the halt. That shows no more: the read cannot rule out a change and a change back of another shard under the earlier halt, and the gate names no shard. `{approver}` decides on that record whether one further `Resume` goes out through this step, as a new send under this step's checks, or the case goes to `{escalation_owner}`. Where the record cannot show one of those conditions, the cause is unknown: send no further `Resume` and escalate to `{escalation_owner}`. The second exception is a row that a rebuild ended, a handoff or a restart, that no earlier tick latched and whose grade a tick refused at the kept-baseline bound read a takeover: the first fitting tick behind those ticks latches `takeover` for it with no changed owner in the read and no takeover in that tick's own reports, or, where a halt of another reason stood on that tick, the tick of the `Resume` that ended that halt latches it, unless another reason halts that tick, and then behind the `Resume` that ends that halt. No record at hand shows that such a row latched the halt (The code at step 6), so the cause is unknown: send no further `Resume` and escalate to `{escalation_owner}`, with the reports sealed on the refused ticks where they can be read. Where the read shows a changed owner, a second `Resume` is a new send through this step, under a new order, and no resend of the first: it goes out behind that read, behind this step's deployment
  check read again and behind `{approver}`'s agreement.
- **Retry or reconcile:** a lost reply: read the Target proof again and send the same `Resume` again, under its own order and ahead of any later command: where the original was decided it reads its first answer and clears no halt that latched since, and where the original never arrived it is decided in its place (ORDERED). Send no `Resume` under a new order in its place: that one clears any halt latched when it runs. If the
  original `Resume` applied and `gate.state` reads `Halted` again, even with the same reason, it is a new halt:
  return to step 5 for a new diagnosis and approval.
- **Rollback or roll-forward:** [RB-rollback](RB-rollback.md).
- **Evidence:** the command and the next documents, and the two lists and the shard record read, with its
  `directory_version`, its shard list and each record's format, as read ahead of the `Resume`; for a
  `Resume` withheld at that read, the stop it met and each host the installed wave had restarted toward the
  target. Keep the rollout plan's answer on a planned rollback as read ahead of the `Resume`, or that the plan gave none or could not be read; the installed release's format comparison record, a planned rollback's where the rollout relies on one, and the proof of the current deployment as
  checked ahead of the `Resume`, or the check that withheld it. For a gate that owes step 5's two reads, step 5's record of the two reads that licensed this `Resume`, or of the read, the unexplained change of owner or the unrepaired alarm that withheld it. Behind a halt that read `takeover`: the shard records read, the `ZoneLoop::handover` reading and the reports that the Deviation compares, each condition of its two exceptions as shown or as not shown, and `{approver}`'s decision or the escalation. Where the acts ahead of this `Resume` ran the clock probe, its four lines and its exit status.

### Step 7: Abandon an action that will not produce evidence

Beside this step: [the controller's rules](../../agents/deploy-controller.md#step-7-of-rb-wave-abandon-an-action-that-will-not-produce-evidence) and [what the code does](#the-code-at-step-7).

- **Effect:** IRREVERSIBLE, HIGH-BLAST-RADIUS, TWO-PERSON-REQUIRED
- **Precondition:** an unreleased action whose host will not report again; or a resumed action that holds the
  gate `Held` with `moved`; or a handoff that resumed in place and holds the gate `Halted` with `takeover` behind each `Resume`, its target having taken the shard over; or an unreleased restart whose shard record names another owner or another generation
  than the restart's, the canary among them: under such a canary the gate then refuses every candidate of its release `moved` and reads `Held` with `moved`
  unless a halt or an earlier hold stands (`Gate::check`); or an unreleased handoff whose shard record names another host owner at a later tenure than the action's; or a retry that halted the gate `resumed-twice`; or an unreleased restart under a latched halt whose own host serves the shard at a later attempt (proof 5);
  `{approver}` checked the target proof. A resumed action under a latched halt shows no `moved` hold: a halted gate reads `Halted` and reaches no retry (`Gate::advance`). So proof 2 waits there: the halt takes steps 5 and 6 first, and behind the `Resume` the gate reaches the action's retry again (`Gate::retry`), where a `moved` hold brings the action to this step. Proofs 1, 3, 4 and 5 need no such hold and stay open under a latched halt, each with its own reads and approval. One latched halt gives proof 2 no such `Resume`: a handoff that resumed in place and whose target then took the shard over grades `takeover` on every tick while the target's entry at the record's tenure reports that takeover (`took_over` in `failover/rollout/grade.rs`, `Gate::action_halt`), so each `Resume` latches again and the gate reaches no retry. Proof 2 stands under that latched `takeover` halt too, on its two reads, and step 6 follows the abandon. A handoff whose owner reports `restarting-transfer-refused` and stays live meets none of the five proofs below: the target proof of its `Abandon` reads `TBD - BLOCKS EXECUTION`, as [RB-handoff](RB-handoff.md) step 3's Deviation states, so this step sends no `Abandon` for it and escalates to `{escalation_owner}`. Where the controller's record holds no successful rebuild of the open deploy phase, a phase with no rebuild entry in the record included, or holds behind its last successful rebuild one that the gate refused or whose result the record does not hold, stop and go to the rebuild rule of step 3: the controller sends no command and moves no host outside the gate until its record holds a successful rebuild, and it then enters the step it left again and checks that step's preconditions anew.
- **Target proof:** the action's id in the gate's action list (its readback: `TBD - BLOCKS EXECUTION`); for an
  action its retry replaced, the `Abandon` releases the retry, so the proof names the retry's operation id. Then
  one of these proofs, read now:
  1. The host's instance reads terminated, or stopped with hibernation ruled out, in
     `aws ec2 describe-instance-status --profile {ec2_read_profile} --region {region} --include-all-instances --instance-ids <instance id>`
     (a hibernated instance reads stopped there too and resumes the same process and tenure: rule it out with
     `aws ec2 describe-instances --profile {ec2_read_profile} --region {region} --instance-ids <instance id> --query 'Reservations[].Instances[].HibernationOptions.Configured'`
     reading `false`, and read any other answer as a running host).
  2. For a resumed action under a `moved` hold, and for the resumed handoff under a latched `takeover` halt that the Precondition names, two reads. First the owner's report
     ([reading a host report](README.md#reading-a-host-report)) names the action's operation id in
     `entries.exit.operation` with a status `resumed-*`. The gate's `Held` with `moved` names no action,
     and a latched `takeover` names none either, so this read alone shows that the action to
     abandon resumed. Under any other status, or a report that does not name the operation, the proof fails: do
     not abandon. Then a shard-record read ([reading a store record](README.md#reading-a-store-record)) names
     another owner, generation or attempt counter than the action's, or, for a transfer, another standby than its
     target. A record at the action's own `(owner, g, E)` that names another standby is a proof only together
     with the report read: a transfer that never resumed goes on once the record names its target standby again
     (`Planned::refusal` in `failover/planned/machine.rs`). The same record can stand for a transfer whose
     request reached no owner: while its owner reads live and its entry of the shard at the admitted tenure shows
     no exit of the action in progress, the
     zone loop takes the shard's standby steps again where the target reads lost, its attach ended or the record
     names another standby (`held` in `failover/zone_loop/deploy.rs`), so a shard-record read can name another
     standby while the action waits for its `Abandon`, and that record with no `resumed-*` report is no proof.
     The final entry of an incarnation that ended held shows nothing of the action's exit (`VolumeEntry::held_shape`): under a report that holds it in that entry's place the loop keeps the shard's standby steps held.
  3. For an unreleased restart whose record moved, the canary among them, a shard-record read
     ([reading a store record](README.md#reading-a-store-record)) names another owner or another generation than
     the restart's, the two fields the canary check compares (`Gate::check`). An attempt counter that alone
     differs is no proof: the restart's own run raises it (`grade` in `failover/rollout/grade.rs`). For an
     unreleased handoff, the read names another host owner at a tenure later than the action's `(g, E)`, and that
     owner's entry in a fresh report reads `entries.recovery.outcome` `completed` and `entries.serving` `serving`
     at the record's tenure. This proof needs no stop of the former owner's instance, and its record read is the
     transfer write's read below.
  4. For a retry under a `resumed-twice` halt, the owner's report
     ([reading a host report](README.md#reading-a-host-report)) names the retry's operation id in
     `entries.exit.operation` with a status `resumed-*`: the retry ended in place at that tenure. Under any other
     status, or a report that does not name the retry, the proof fails: do not abandon.
  5. For an unreleased restart under a latched halt, two reads. A shard-record read
     ([reading a store record](README.md#reading-a-store-record)) names the restart's own host as owner at the
     restart's generation and a higher attempt counter than the restart's. Then a fresh report of that host, issued after
     that read, shows its owner entry for the shard and the record's active volume at the record's tenure, `(g, 2E)` for
     the record's `(g, E)`, with `entries.serving` `serving`, `entries.phase` neither `held` nor `parked`, nothing
     withheld and no refusal: a parked owner's entry keeps `serving` from its last turn. The tenure that the
     request named is over, so no copy of it withdraws an owner (`Planned::refusal` in
     `failover/planned/machine.rs`). The counter alone shows a start that committed, not one that serves. Where one of
     these reads or their order cannot be shown, do not abandon on this proof.

  For a transfer, the proof also accounts for the transfer write its former owner may have submitted: the
  withdrawal and the transfer write are one turn ([RB-handoff](RB-handoff.md), What the code does), so an owner
  that withdrew may have that write in transit to the store, whatever its instance reads now. Before the abandon,
  show that write committed, refused or fenced: a shard-record read
  ([reading a store record](README.md#reading-a-store-record)) issued after the proof's own reads names a tenure
  later than the action's `(g, E)`, a higher generation or the same generation at a higher attempt counter,
  which shows that the write can no longer commit: it
  committed, or a later write fenced it, and the record does not say which
  ([RB-unknown-write](RB-unknown-write.md) step 3). A record at or below the action's tenure is no proof. Or the owner's
  report names the transfer's operation id in `entries.exit.operation` with
  `restarting-transfer-refused`. Each report read of these proofs, `resumed-*` and
  `restarting-transfer-refused` alike, counts only from the former owner's entry for the action's shard whose
  `entries.tenure` stands at the action's tenure, `(g, 2E)` for the action's `(g, E)`; the same id on another
  shard's entry or at another tenure is no proof. Proofs 2 and 4 read the operation as `resumed-*`, which ends the request in place
  before its withdrawal and so before any transfer write. Proof 1 shows nothing of such a write: for a transfer it
  counts only together with one of those reads. Where none shows the write committed, refused or fenced, do not
  abandon: escalate to `{escalation_owner}`.

  A missing record or the `moved` label alone is no proof. Where no proof holds, do not abandon: escalate to
  `{escalation_owner}`.
- **Action:** `TBD - BLOCKS EXECUTION`. The act is `Command::Abandon { id }` through the controller's command
  path. An `Abandon` of a resumed action under proof 2, and its lost-reply resend, is also
  `TBD - BLOCKS EXECUTION`: the gate can admit that action's retry between the proof's read and the `Abandon`'s
  decision, and the `Abandon` then releases the retry, whose request the proof does not cover. It waits for an
  `Abandon` that the gate refuses once the proved operation is replaced.
- **Expected invariant:** the gate ends the action and keeps its host in the flight until a tick reads an end of its request (POSITIVE-RELEASE, What the code does), and under each proof the action's request can
  no longer withdraw its owner and no transfer write its former owner submitted can still commit. The `Abandon`
  frees no row of the gate's budget of 4,096 (HANDED): the action leaves `gate.unreleased` for
  `gate.abandoned_rows`, and its row leaves that count on the tick that drops it. Under proof 1 the gate reads no instance while the directory lists the action's shard: the action stands until the record moves past the action's `(g, E)`, by the takeover of its standby or by the bump of the process that starts next on the host, or until the directory retires the host. Behind a takeover the host stays in the flight all the same, and a transfer in the count, while its last report shows an exit in progress in another status than `withdrawn` or `waiting`, as `draining`, until the directory retires it. Where the directory omits the action's shard, the tick whose instance listing reads the host's instance terminated, once the loop reads the host lost, ends the request (step 8). The wave proposes the abandoned shard again only once its record moves to a new `(g, E)` (`Gate::candidates`). Behind an accepted `Abandon` the controller's record holds the abandoned action: the controller takes the gate's handover (`ZoneLoop::handover`) behind the deploy phase that decided the `Abandon` and keeps it whole, so the record holds the action's row abandoned, with its id, host, shard and `(g, E)`. A successor's first rebuild then holds the action abandoned, also where the controller's action log still holds its row (HANDED, What the code does); a record without it lets a successor restore that logged row unverified and send it again. The read of the controller's record that shows the action there is `TBD - BLOCKS EXECUTION`.
- **Timeout:** two ticks.
- **Deviation:** the canary was abandoned: go forward only by a `Start` or `Rollback` of another release id
  ([RB-rollback](RB-rollback.md)). Send that `Start` through step 2 and that `Rollback` through RB-rollback
  step 2: each Action's pre-send checks apply to the release being sent. Where the wave is halted, the replacement's
  `Start` goes behind the installed release's `Resume`, which goes out first and alone, behind step 6's checks
  and read for the installed release's target: the gate refuses a `Start` `halted` while a halt is latched
  (`Gate::start`). For a halt `digest` or `incompatible` the two go out as step 6's replacement batch, behind this step's proof and the decision of the `Abandon`. A `Rollback` of another release id waits for no `Resume`: it goes out directly through
  RB-rollback step 2 under the latched halt, which the gate clears where it installs that rollback
  (`Gate::start`), so an installed release that cannot pass step 6's checks keeps no valid rollback from
  being sent. Where the wave reads `Held` with
  `authorization`, the replacement's `Start` stands under step 4's precondition, and a `Rollback` of another
  release id stands under [RB-rollback](RB-rollback.md) step 2's precondition alone, also at `Held` with
  `authorization`; this step supplies the proof and the release id for both. The `Abandon`'s own decision reads `Refused` with `rebuilding`: the gate has not rebuilt and holds no action under that id, and its rebuild may restore the action (`Gate::command`). The refusal released nothing. Take the rebuild rule of step 3 and, behind a recorded successful rebuild, read the target proof again and send the `Abandon` again. `Refused` with `unknown`: the rebuilt gate holds no action under that id. Send no `Abandon` under that id again: read the action's id in the gate's action list again, and where the controller's log holds a row that the gate does not, escalate to `{escalation_owner}` with both. The `Abandon`'s decision reads `Refused` with `inventory`: the gate refused the tick whole at its bound on omitted shards and the action stands unreleased (`Gate::refuse`); take [step 4](#step-4-a-held-wave)'s order for that bound, which states when the `Abandon` goes out again.
- **Retry or reconcile:** a lost reply: read the target proof again and, while it holds, send the `Abandon` of
  the same id again; it is idempotent by action id while the gate holds the action's row (`Command::Abandon`); behind the tick that drops the row (HANDED) a resend reads `Refused` with `unknown`, the Deviation's decision, or with `rebuilding` from a gate in its rebuild wait. From format 11 on, a row of
  `gate.abandoned` with the released operation's `id`, the retry's where a retry had replaced the action, in a
  document of a tick above the one whose deploy phase took the send, shows that the gate holds that operation
  abandoned. A missing row settles
  nothing: the list leaves out an operation whose record moved and is cut at 32, and a lower `gate.unreleased`
  can be another action's release. The readback that settles it: `TBD - BLOCKS EXECUTION`.
- **Rollback or roll-forward:** none; a `Start` or `Rollback` of another release id is the way forward, sent as
  the Deviation states.
- **Evidence:** both persons, the action id, and the proof as read, with the time of each read. For each report
  read: the entry's `entries.shard` and `entries.tenure` with the report's boot and sequence. For proof 1: the
  instance state, and for a stopped instance the hibernation answer. For proof 2: the report entry
  (`entries.exit.operation` and `entries.exit.status`) and the shard record. For proof 3: the shard record, and for a
  handoff its owner's report entry. For
  proof 4: the report entry (`entries.exit.operation` and `entries.exit.status`). For a transfer under proof 1: the
  report entry, or the shard record with its item's `ver`, its decoded `(g, owner, E)` and standby and the read's
  time, that shows its former owner's transfer write committed, refused or fenced.

### Step 8: Record a shard's removal from the zone

Beside this step: [what the code does](#the-code-at-step-8).

- **Effect:** IRREVERSIBLE, TWO-PERSON-REQUIRED
- **Precondition:** the shard left the zone for good and the directory omits it: `{escalation_owner}` recorded
  the change that removed it. The gate's list of kept owners names the shard (`Gate::kept`; its readback is
  `TBD - BLOCKS EXECUTION`), or its record of members names the shard under the installed wave,
  as it does for an owed member of which the gate keeps no owner (`Gate::members`; the same readback),
  or step 4 read `inventory` over it, beside `Held` or, on a tick refused whole under a latched halt, in a
  command's decision beside `Halted`. No action of the gate stands unreleased on the shard: settle or abandon it first (step 7). Where the directory's change is still to be made, it waits behind an `Abandon` until the outcome of the deploy phase that decided the `Abandon`, or of a later one, lists no abandoned action of the shard (`TickOutcome::abandoned`; in `status.json` from format 11 on, a document of a tick above that phase whose `gate.rebuilt` reads true, in which no row of `gate.abandoned` names the shard and `gate.abandoned_omitted` reads 0). Between that outcome and the directory's change the gate can admit a new action of the shard, so hold the zone's admissions first: set the operator's zone hold by [RB-zone-hold](RB-zone-hold.md) step 1 ahead of that reading, read under it that no action of the shard stands unreleased or abandoned, and keep it until a deploy phase has read the directory without the shard. The loop sends its cancel requests under that hold, and each edit of the hold raises the `directory_version`, so the removal names the version read behind the last edit. Where step 7's proof 1 read the action's owner terminated and no standby has taken the shard over, the change does not wait: have it made at once, while the instance listing still holds the terminated row, since the gate reads that instance only behind the change and a listing that dropped the row ends nothing. Where the directory already omits the shard beside an abandoned action, the removal goes out all the same: the gate accepts it, and a removal withheld leaves the wave `Held` with `inventory` (Deviation). `{approver}` checked the target proof. A shard the directory will list again takes step 4's route and no removal. Where the controller's record holds no successful rebuild of the open deploy phase, a phase with no rebuild entry in the record included, or holds behind its last successful rebuild one that the gate refused or whose result the record does not hold, stop and go to the rebuild rule of step 3: the controller sends no command and moves no host outside the gate until its record holds a successful rebuild, and it then enters the step it left again and checks that step's preconditions anew.
- **Target proof:** three reads, made now by `{oncall}` and again by `{approver}`.
  1. The `directory_version` of the latest `status.json`
     ([reading the reconciler status](README.md#reading-the-reconciler-status)), whose `shards` hold no row of
     the shard, read twice a tick apart with the same version. That version is the removal's identity: the
     record and the command name it, and a tick time names nothing.
  2. Every listed host of the zone holds a fresh report
     ([reading a host report](README.md#reading-a-host-report)), and no report holds an entry of the shard whose
     `entries.volume_state` reads neither `retired` nor `deleted`. A report with no entry of the shard is no
     proof that its host holds no volume of it: the volume listing shows no volume of the shard attached to
     any listed host's instance. The read of the volume listing by shard is `TBD - BLOCKS EXECUTION`.
  3. For each host the directory reads retired, two checks, and both hold. The report check: the last report
     the loop holds for that host holds no such entry, or for each such entry a listed host's fresh report
     reads that entry's volume `retired` or `deleted` under the shard. The instance check: the retired host's
     instance reads terminated, as step 7's proof 1 reads it, or the volume listing shows no volume of the
     shard attached to the retired host's instance. The gate applies the report check alone: it reads the
     reports the loop holds for retired hosts and no instance state. So the instance check is the operator's
     for every retired host, one with no held report and one whose entry a fresh reading ended included, and
     a retired host whose last report holds an entry that no fresh report reads retired or deleted refuses
     the removal whatever its instance reads.
- **Action:** `TBD - BLOCKS EXECUTION`. The act is `Command::Removed { shard, directory }` through the
  controller's command path, with `directory` the version of proof 1.
- **Expected invariant:** the gate accepts the removal only where its own tick reads the directory at that
  version without the shard, every listed host fresh, and no name of a volume of the shard: none that a
  fresh report of the tick lists as able to hold a role, none that a retired host's held report lists so,
  unless a fresh report read that volume retired or deleted under the shard on this tick or on an earlier
  one whose reading the gate kept, and none that the
  gate kept from an earlier tick (REMOVED, What the code does). Beside an abandoned action of a shard that the directory omits the gate accepts the removal: a refusal there would hold the installed wave `inventory` for a shard whose record no tick reads again. That action keeps its host in the flight until a tick reads one of three ends, and no passage of time is one: the host's fresh report shows the action's operation, or its cancel request, `resumed-*` on an entry of the shard at the action's tenure; the tick's whole instance listing reads the host's instance terminated while the loop reads the host lost and its last statement names no other instance; or the directory retires the host (`spent` in `failover/rollout/gate.rs`). Where the removed shard is the shard of the release's canary and the canary holds no
  full evidence, the color reads `Held` with `moved` behind the removal, and the way on is the `Start` of
  another release id (step 4).
- **Timeout:** the decision of the tick that takes the command.
- **Deviation:** `unknown`: the directory stands at another version or lists the shard. Read proof 1 again and
  make a new record under the version read; never resend the earlier command. `stale`: a listed host holds no
  fresh report; repeat the three reads once it does. `inventory`: the gate holds a name of a volume of the
  shard, or its names passed their bound. In a listed host's fresh report that lists the volume as able to
  hold a role the shard has not left the zone: send no removal and escalate to `{escalation_owner}`. In a
  retired host's last report, or where no report of the tick lists the volume and the gate kept its name from
  an earlier tick, the name stands until a listed host's fresh report reads that volume `retired` or
  `deleted` under the shard: repeat the reads once one does. Where no listed host reports the volume, no
  report can read it so, and the way on is `TBD - BLOCKS EXECUTION`, so escalate. Where step 4 read the names
  past their bound, no removal is accepted on this gate: escalate, and repeat the reads on the gate that
  replaces it, once step 4's proof for that reopen exists. `busy`: an action of the gate stands in the flight on the shard: an unreleased one, or, on a tick that still lists the shard, an abandoned one whose end no tick has read. Where the directory stands at another version than the command names, the command is a stale copy: take the `unknown` route, and abandon no action and have no directory changed for it. Otherwise settle or abandon an unreleased action by step 7 and, where the directory omits the shard, then repeat the three reads and send the removal under the version read. For an abandoned one the directory still lists the shard: wait until a tick's outcome lists no abandoned action of the shard, have the directory's change made behind that tick, then repeat the reads and make a new record under the version read; where step 7's proof 1 read its owner terminated and no standby took the shard over, have the change made at once (Precondition). An accepted removal whose tick's outcome still lists an abandoned action of the shard: the directory omitted the shard ahead of the action's end, and the action's host stays in the flight and under both caps until a tick reads one of the Expected invariant's three ends. Read the host's fresh report for the operation and step 7's proof 1 for its instance. The gate reads the terminated state alone, one silence window behind the host's last report. Where the instance runs, or reads stopped, or the listing holds no row of it, and no entry of the shard at the action's tenure in a fresh report shows the operation or its cancel request `resumed-*`, no command ends the action: escalate to `{escalation_owner}`. `rebuilding`: the gate has not rebuilt, or the deciding tick is its first as a rebuilt gate, which a removal queued ahead of a reopen over a gate with no halt meets (`Gate::removed`). Wait for `ZoneLoop::rebuild_deploy` and for one deploy phase behind it, then repeat the three reads and make a new record: the earlier command was approved against the gate that the reopen replaced, whose names a new gate does not hold.
- **Retry or reconcile:** behind a lost reply, read the list of kept owners and the gate's record of members before any resend
  (`TBD - BLOCKS EXECUTION`): the list of kept owners never named a member of which the gate kept no owner, so the color's member list is the read for such a shard, and either read shows where the gate stands and not what the lost command was decided. A resend carries the same shard and version and reads the gate's checks again: it reads `Accepted` and changes
  nothing where the first was accepted, the directory stands at that version, every listed host holds a fresh
  report, the gate holds no name of the shard and its names stand within their bound, and it reads `stale` or `inventory` where a report went stale,
  a report named a volume of the shard or the gate's names passed their bound behind the first, which changes nothing either.
- **Rollback or roll-forward:** none. The gate holds no owner's baseline of the shard behind an accepted removal, and no membership of it. Its
  action rows of the shard stay, the release's canary among them. A shard
  listed again later is read as a first listing: the gate compares its owner with no earlier one. The
  installed wave can restart it where its owner is a host of the installed color and that color has not read
  `Done`; a color recorded done proposes no restart for it.
- **Evidence:** the requester and the approver, the shard, the `directory_version`, the three reads with their
  times, the command, its decision and the `gate` field of the deciding tick. Behind an `Abandon` of an action of the shard: the tick whose outcome listed no abandoned action of the shard, and the time of the directory's change behind it.

### Step 9: Cross a host over a mappings format step

Beside this step: [what the code does](#the-code-at-step-9).

- **Effect:** IRREVERSIBLE where the bind of [RB-bind-volume](RB-bind-volume.md) step 3 is, and for a crossing
  from a build that cannot pass that runbook's steps 2 and 3, each build of format 3 among them, since such a
  crossing has no return by this runbook; otherwise REVERSIBLE by the return this step states, which a hosted
  client that ran on the build crossed to bars for that boot.
- **Precondition:** one host changes its build, and the two builds stand on the two sides of a step of the
  mappings format that no build reads on both sides: main's history holds one, from format 3 to format 4. A
  step whose reader landed ahead takes no crossing: where a build reads both formats and writes the earlier
  one, as the revision before this one did for format 4 and format 5, every program that reads a mappings record, on
  each host of the zone and of a hosted client, is of such a build before a build that writes the later format
  is installed on any host ([the code at step 9](#the-code-at-step-9)). The
  build installed now wrote the mappings record of `{bind_state_dir}`, and the Target proof's reads show it.
  The deploy gate refuses a `Start` and a `Rollback` whose target and a reported build stand on the two sides
  (`Decision::Refused(Reason::Incompatible)`, What the code does), in both orders, and this step sends the gate
  no command: no wave carries a host across. Every condition below is read ahead of item 3, and a host that
  fails one is withheld with no service stopped and nothing released, and escalated to `{escalation_owner}`:
  - The other families. The two builds are compatible in every family but `Mappings`, each family compared by
    its two rows in both directions, and so is the build crossed to with each build another host of the zone
    reports, runs or can start and, as [the comparison of two builds](RB-rollback.md#the-comparison-of-two-builds) reads a reconciler's build, with the build of the zone's reconciler. A build's rows are what `kestrike-inspect format-set`
    prints, run from that build, and a build before `Family::CheckpointUnit` is read at form 0, as
    [RB-activation](RB-activation.md) step 11 reads it. `kestrike-inspect format-compare` names the first
    family that fails and no other, so its one refusal is no such comparison. The read of the rows of a build
    with no `format-set` word is `TBD - BLOCKS EXECUTION`. A build of format 3 on main differs from this
    revision in the link, the report and the frame as well, so no host crosses from such a build to this
    revision by this step.
  - The host's shards. When item 3 stops its owner the host owns no shard and is named standby for none: its
    shards moved first by [RB-handoff](RB-handoff.md). The gate holds no unreleased action that names the host
    or one of those shards, a read that Required access marks `TBD - BLOCKS EXECUTION`.
  - The record. It is of this boot, names `{volume_id}`, a device of kind `ebs` and no network interface, as
    the Target proof's read of its lines shows. A record of an earlier boot is no binding of this boot, and
    this step releases none: one of format 4 is cleared first by the item on `AlreadyBound` of RB-bind-volume
    step 3, with the build that wrote it. That item ends in a new bind, which is not made here: the operator
    stops behind the read-back of the clear, the line `cleared the record of the earlier boot <boot>` with
    exit 0 and a listing of `{bind_state_dir}` with no entry `mappings`, and ahead of that item's bind, and
    the host then crosses as a host with no record; one of format 3
    has no crossing, since no build of that format clears such a record and its release keeps it with
    `Mappings(Boot)`. A record with an `eni.` line is withheld until a run has shown that such a host binds
    again behind a release. A record of kind `nvme` or `hdd` is withheld, since item 9 binds by
    RB-bind-volume, which binds kind `ebs` alone.
  - The volume. The first read of RB-bind-volume step 1 prints `io2`, a tab and `True` for `{volume_id}`.
  - The other owners. Each `{other_state_dir}` holds no mappings record. Where one does, the host has no
    crossing by this step; a departed owner's directory is removed first
    ([RB-bind-volume](RB-bind-volume.md#the-bind-at-boot)).
  - The tools of the build crossed to. That build passes steps 2 and 3 of RB-bind-volume: its
    `kestrike-bind --version` prints a revision and its `kestrike-inspect` has the word `bind-record`.
  - The unit of the bind at boot. Where `{lock_units}` holds `kestrike-bind.service`, the unit of
    [RB-bind-volume](RB-bind-volume.md)'s section on the bind at boot, that unit reads `inactive`, or
    `failed` beside `MainPID=0`, by the read of item 5. Behind a run of this boot that exited 0 it reads
    `active`, which item 5 does not admit, so such a host is withheld here, ahead of the stops of item 3.
  - The units' files. `systemctl show -p FragmentPath <unit>` prints a path outside `/etc/systemd/system`
    for each unit of `{lock_units}` that is not masked already: `systemctl mask` sets its link at the unit's name there and refuses a
    unit whose own file stands there, with `Failed to mask unit: File <path> already exists.` and exit 1.
  - No `reset` unfinished (item 2), and no hosted client on this boot (item 1).
  - The entry. An operator who comes by a line of the build that is installed and is not the writer, a
    refusal that names another format, has no Precondition to meet: the installed build did not write the
    record. Keep the line, release nothing and install nothing. The run that printed it took the directory's
    owner lock where it was a release, a soak or a client's start of that directory, so it can have removed
    a staging entry: keep a listing of the directory with the line.
  A host whose directory holds no mappings record, read as an absent entry and not as an unread one, has no
  binding to carry. Under the conditions above on the other families, the host's shards, the other owners
  and the tools, it takes items 1, 2, 4 and 5, then items 7 and 8, and then the hand-back of item 9 with no
  bind.
- **Target proof:** reads that take no lock. The format each build holds: `kestrike-bind --version`, run
  from the build's file, installed or not, prints a line `family=Mappings reads=<n>-<n> writes=<n>-<n>`; a
  build with no such word holds the format that the `format=` line of a record it wrote names. The record,
  as root:
  `LC_ALL=C grep -E '^(format|boot|nvme\.volume|nvme\.bdf|nvme\.kind|eni\.id)=' {bind_state_dir}/mappings`
  prints one `format=` line, which names the installed build's format; a `boot=` line equal to what
  `cat /proc/sys/kernel/random/boot_id` prints; `nvme.volume={volume_id}`; one `nvme.bdf=` line, whose
  address is kept in the evidence, since the release removes the record that holds it; in a record of
  format 4 `nvme.kind=ebs`, a line that a record of format 3 does not hold; and no `eni.id=` line. A read
  that fails, or that prints another count of one of those lines, shows nothing: the host is withheld. The
  other owners: `LC_ALL=C ls -la {other_state_dir}` lists no entry `mappings`, for each. The read fixes
  nothing for the release, which reads the record anew under its lock: every other bind, release and client
  start stays off the directory from this read on. No release, bind, soak run or client start is a read
  of a format: each takes the directory's owner lock, and a build that sweeps staging names can remove a
  staging entry as it does. A line such a run printed earlier is evidence as printed. A build of this
  revision prints `kestrike-bind: Mappings(OtherVersion { record: <n>, build: <m> })`,
  `kestrike-soak: mappings: OtherVersion { record: <n>, build: <m> }`, a `kestrike-client` line with both
  formats and `record: unread: OtherVersion { record: <n>, build: <m> }` from the inspector; an earlier
  build prints `Version` in each place, for a record of another format and for a damaged one alike. Neither
  line names the build that wrote the record: the record's `format=` line and the deployment's record of
  the host's builds do.
- **Action:** nine items in this order, each recorded with its time, output and exit status. "The rule" is
  the rule of RB-bind-volume's Entry conditions on a hosted client, with its reads made afresh each time.
  1. The rule, and the boot ID, `cat /proc/sys/kernel/random/boot_id`, kept for the reads behind an
     interruption. The bar on hosted clients runs from this read to the return of item 9's bind and covers a
     run in the foreground and a service that hosts the client through the library, which no mask stops.
     `{evidence_store}` holds the operator's account that no hosted client ran on this boot, with its
     ground; an empty `ps` is no ground. A `kestrike-client` line of this boot that names another format
     came from a `serve` or a `start-fail`, which is a hosted client's start. Where one ran, holds
     `bind.lock` or cannot be ruled out: release nothing, bind nothing, withhold the host and escalate.
  2. No `reset` may be unfinished: the deployment's record of `{bind_state_dir}` shows no `reset` of a lab
     build of `kestrike-owner` that ended with another status than 0, or whose end was not read, behind the
     last one that exited 0. Where one may be unfinished, withhold the host: no owner starts over the
     directory until a `reset` has exited 0 under [RB-activation](RB-activation.md).
  3. Stop the services that open the volume's namespace, each by its own procedure and each as an item of
     the evidence with its name: the owner process of `{bind_state_dir}` and a `kestrike-soak` run over it
     among them. The stop of an owner process is `TBD - BLOCKS EXECUTION`: no production surface of this
     tree stops one. A holder that belongs to another owner stays as it is, and the step escalates.
  4. The rule again.
  5. Each read that writes nothing: the mount reads of `{bind_state_dir}`, its `absolute` read and the type
     read of each `{other_state_dir}`, as RB-bind-volume's entry conditions state them, and
     `systemctl show -p UnitFileState -p ActiveState -p MainPID <unit>` for each unit of `{lock_units}`,
     each of which reads `inactive`, or `failed` beside `MainPID=0`, and whose three values are kept; for a unit
     that an earlier try of this step masked, the `UnitFileState` which that try kept stands in the place of
     `masked`, and the hand-back unmasks it. A unit
     of a hosted client that passes this read and ran in this boot still bars the release and the bind, by
     the rule. Where a read fails, release nothing and escalate with the record and the binding as they
     were. Then the masks, on every unit of `{lock_units}` or on none, each one persistent:
     `systemctl mask <unit>`, with no `--runtime`; the read-back `systemctl is-enabled <unit>`, which prints
     `masked`, for each; and `sync -f -- /etc/systemd/system`, which exits 0. The read-back shows the mask
     in this boot alone; the sync makes it stand across a power cut. Behind the masks, each unit's
     state is read again, by the same `systemctl show`, which prints `masked` and the state it printed
     before, and the rule's reads are made again. Where a mask, its read-back, the sync or one of these
     reads fails, the release does not run: install nothing and bind nothing, leave the masks that were
     set, keep the services stopped and escalate.
  6. The release, by the build that wrote the record: that build's
     `kestrike-bind --release --state-dir {bind_state_dir}`, with `--other-state-dir {other_state_dir}` for
     each one the operator file names now, under the conditions of RB-bind-volume step 3's Rollback. It prints
     `released` and exits 0, `readlink /sys/bus/pci/devices/<address>/driver` ends in `/nvme` for the address
     the Target proof kept, and `LC_ALL=C ls -la {bind_state_dir}` lists no entry `mappings`.
  7. The move of RB-bind-volume's step U1, ahead of the first process of the other build that can take the
     directory's owner lock: `kestrike-bind --move-kept --state-dir {bind_state_dir}`, run by the
     `kestrike-bind` of the build that has `--move-kept`, from the place its build left it. On a crossing
     from a build without the word, that is the other build. It ends at exit 0 with its last line
     `move-kept: <count> moved; "<dir>" synced`. The move is made on every crossing, since the
     build that wrote the record can be older than the line that names a kept entry. The masks of item 5
     stay until this step lifts them. Where the move ends otherwise, install nothing and bind nothing: each
     entry and each mask stays, the services stay stopped, and the step escalates.
  8. The install of the other build. Its command, its bound and the read that the installed files are
     that build's are `TBD - BLOCKS EXECUTION`: the deployment holds them, and this tree names none. An
     install that did not complete, or whose result is unread, stops the step with the masks set.
  9. The rule, then steps 1 and 2 of RB-bind-volume and its step 3, the bind by the installed build of
     `{volume_id}` with `{wc_manifest}`, with that step's own retries of a refused bind. It prints `bound`
     and exits 0. The masks of item 5 stay until then. The hand-back follows as an
     item of its own: `systemctl unmask <unit>` for each unit this step masked, a unit that read `masked`
     at item 5 staying masked, each read back by `systemctl is-enabled <unit>`, which prints the
     `UnitFileState` item 5 kept. It enables no unit and starts none.
- **Expected invariant:** a release counts on `released` and exit 0, and a bind on `bound` and exit 0, with
  the read of the record and its devices that RB-bind-volume step 3 states. The services that item 3 stopped
  stay down until the hand-back of item 9, or until the way out of the Deviation has handed the units
  back. The step ends with the controller
  bound under the installed build's record and the services of item 3 stopped: it starts none, the start of
  each is that service's own procedure, made where the rule admits a start, and the start of an owner
  process is `TBD - BLOCKS EXECUTION`. The step runs no `reset`, removes no store entry, no local record and
  no saved state, and takes no other state directory: the directory's saved state stays byte for byte, and
  the one change of a name is item 7's move to a `.legacy` name, which keeps the entry's bytes; that move's
  lock also sets the mode of `bind.lock` to `0600`, where a build of format 3 left `0644`.
- **Timeout:** `{bind_wait}` for the release and for the bind, each from its start to its return, on the
  operator's clock.
- **Deviation:** output that is missing or cut proves no success and no refusal, and it does not prove that no
  entry was kept. Run nothing again on it: keep the operation and its holders as they are, read the
  controller's driver link and the directory, `readlink /sys/bus/pci/devices/<address>/driver` and
  `LC_ALL=C ls -la {bind_state_dir}`, and escalate to `{escalation_owner}` with both. A release that prints
  anything but `released`, or exits with another status than 0, follows RB-bind-volume step 3's Rollback for
  its line, and the step stops there with the build that wrote the record still installed and the masks
  set. A release by that
  build that prints `Wc(Kernel)`, `Wc(Loaded("<name>"))` or `Wc(Interface("<symbol>"))` refused before any
  restore: the host's kernel or modules are no longer the ones its record names, the record stays, and the
  host is withheld and escalated. For a line of a release that the Rollback does not name, run no second
  release, leave the record and the binding as they stand, and escalate with the output and the driver link's
  read; such a line can follow a driver write. A release that prints `cleared the record of the earlier boot`
  met a record that the Target proof's read did not show: stop and escalate. A release that prints
  `skipped the controller` or `skipped the network interface`, each with its address, wrote nothing at it and
  removed the record: the function left the host behind the Target proof's read, as behind a detach of the
  volume. Run no bind and no second release, and escalate to
  `{escalation_owner}` with the output, the driver link's read and the directory's listing, and name each
  service that item 3 stopped and each unit that item 5 masked: the services stay stopped and the masks
  stay set until the escalation rules. A release or a bind by the other
  build over the record, made out of order, moves no device and keeps the mappings record: a build of this
  revision prints `Mappings(OtherVersion { record: <n>, build: <m> })` at a release and `AlreadyBound` at a
  bind. Such a run took the directory's owner lock, and a build that sweeps staging names can have removed a
  staging entry with no line printed: keep a listing of the directory behind it, and read no staging name as
  unchanged. Where the build that wrote the record is no longer installed, the host has no crossing by this
  step and is escalated, and the escalation rules whether that build is installed again. A failure behind
  the release leaves each mask and each staging entry where it is. The way out of a crossing given up ahead
  of the release: `systemctl unmask <unit>` for each unit this step masked, a unit whose kept
  `UnitFileState` read `masked` staying masked, each read back one unit at a time:
  `systemctl is-enabled <unit>` prints the `UnitFileState` item 5 kept. The record and the binding stand as
  they were, and the services that item 3 stopped start again by their own procedures where the rule admits
  a start. `{oncall}` gives a crossing up, or the escalation does; a step that stopped on a failed mask,
  read-back or sync keeps its masks until then. An interruption inside item 5's masks, inside item 7 or
  inside item 8 stops the step: move nothing further, start no process that takes the lock, keep the units
  masked and escalate. A boot in any stretch of the step asks for the reads below and an escalation, and
  for no second try, and so do missing output, an exclusion that was lost and a holder that nobody
  explains. The reads: the boot ID against the one item 1 kept; `systemctl is-enabled <unit>` and item 5's
  `systemctl show` for each unit this step masked; `LC_ALL=C ls -la {bind_state_dir}` and, where it lists an
  entry `mappings`, the Target proof's read of the record's lines; the driver link; and the rule. What a
  boot leaves, by the stretch it falls in. Ahead of the masks' sync: each mask can be gone, one whose
  read-back printed `masked` among them, and each unit of `{lock_units}` can have started; where that is the
  unit of the bind at boot, it can have bound again over the record: the driver link then ends in
  `/vfio-pci`, and the record's `boot=` line holds the ID of this boot. Behind the masks' sync and ahead of
  the release: the masks
  stand. In both, where no such bind ran, the binding is gone with the boot: a boot between the masks and
  the release makes the record one of an earlier boot,
  which the Precondition's rule on such a record alone crosses, and this step releases none. Behind the
  release, with no move made: the masks stand, the directory holds no record, and each staging entry
  stands as the release left it. Around the move: a move that had not ended at exit 0 can stand or be
  undone, so an entry can be back under its staging name. Behind a move that ended at exit 0 and ahead of
  the bind: the masks stand, the directory holds no record, and each moved entry stands under its `.legacy`
  name. Behind the bind and
  ahead of the hand-back: the masks stand, and the record is the installed build's and of an earlier boot;
  where that build is of format 3, as behind a return, no command of it ends such a record, and the host
  has no crossing by this step.
  An operator who takes the step up between two items makes four reads ahead of the next item: the boot ID
  equals the one item 1 kept; `systemctl is-enabled <unit>` prints `masked` for each unit this step masked;
  behind item 6, `LC_ALL=C ls -la {bind_state_dir}` lists no entry `mappings` and the driver link ends in
  `/nvme`; and the rule. Where one differs, the step stops with the build that is installed and escalates.
  A bind that returned `bound` with the masks still set, with no boot between, leaves the hand-back of item
  9 to make. A host on which the unit of the bind at boot bound in this boot is withheld until an
  operator's bind stands: that unit reads `active` wherever its own run bound, and `inactive` or `failed`
  in a boot whose bind an operator made. Where this step masked that unit, the unit's own copy of the tool
  is installed anew from the build crossed to, as item 1 of the install in RB-bind-volume's section on the
  bind at boot copies it, ahead of that unit's unmask in item 9's hand-back.
- **Retry or reconcile:** an item is made once, but for the retries of a refused bind that RB-bind-volume step
  3 states inside item 9. Behind an interruption that the Deviation lets go on, an item whose result stands, a
  release that printed `released` or a move that ended at exit 0, is read and not made again.
- **Rollback or roll-forward:** the return is this sequence run back, under the same Precondition: the build
  installed now wrote the record and releases it, the move of item 7 precedes the install of the earlier build,
  and that build binds. On the return the move stands ahead of the earlier build's install,
  as item 7 orders it, and the release of item 6 is the later build's own: it takes the directory's owner
  lock ahead of that move, and its sweep there removes its own whole or empty staging files and a regular
  file of the tool's user with one name at `mappings.tmp` whose first line reads `format=1`, `format=2`
  or `format=3`, with one line printed for each removal, and keeps every other entry and every `.legacy`
  name. The crossing to the later build moved each such file to
  a `.legacy` name ahead of that build's first lock, so none stands at a staging name on the return: an
  entry that stands at a staging name ahead of the later build's release is read and escalated, with
  nothing released. The read is made behind the masks of item 5 and ahead of item 6:
  `LC_ALL=C ls -la {bind_state_dir}`, which lists each entry of the directory. The earlier build's tool names no act for a record
  of a later
  format, so this field and [RB-rollback](RB-rollback.md) carry it. The return holds only where the earlier
  build passes steps 2 and 3 of RB-bind-volume. No build
  of format 3 on main does, so a crossing from such a build has no return by this runbook: decide it as one
  with none. A hosted client that ran on the build crossed to bars the return for that boot, by the rule.
  Behind item 6 the directory holds no record, so a stop there has no release to undo: the step goes on, or
  the build that released binds again by RB-bind-volume where it passes that runbook's steps 2 and 3;
  otherwise the host stays unbound and is escalated.
- **Evidence:** the two builds and the format each holds, the Target proof's reads with the controller's
  address, each item's reads, commands, output, exit status and time, the operator's account of item 1 with
  its ground and the boot ID, the unit states item 5 kept with each mask's read-back and each hand-back's, and
  the output and the exit status of item 7's move, in `{evidence_store}`.

## What has been run of step 9

The crossing first ran on one `ebs` host, on 26 December 2026: the bind and the release of a build of
format 3 and of a build of format 4, in both directions, seven commands. The build of format 3 is commit
`a6887b8829ef`, 33 landings ahead of `fb7eb6773d`, the first parent of the merge that moved the format
to 4; `binder.rs`, `mappings.rs` and `lock.rs` of the bind module and the tool's `kestrike-bind.rs` are
the same bytes at both. That build released its own record behind the newer build's refusal: `released`, exit 0, the
controller on `nvme`, no record in the directory. Each build refused the other's record and left the
record and the device as they were. It was the bind and the release alone: no install, unit stop, mask,
listing, move or saved state was part of it, and no hosted client had started on that host or that boot.
It did not show: a release under a namespace that something holds, an ENI in the record, a record of an
earlier boot, a second owner's directory, a bind without `--allow-no-iommu`, the kinds `nvme` and `hdd`.
The tool of format 3 was built with another commit's lock file.

On one aarch64 worker with no cache device and no VFIO module, as root of a user namespace for
`kestrike-bind` and as an unprivileged user for the other programs, the release, the bind and the soak of
those two builds ran over hand-written records of each format, with the client's start and the inspector
of the build of format 4. Each build's release over its own record of this boot passed its format check
and refused at `Wc(Loaded("vfio_pci"))` with the record kept. Each build refused the other's record and
kept it, and the build of format 4 named both formats. The build of format 3 kept its record of an
earlier boot with `Mappings(Boot)`. Each build's soak opened the store the other left. An entry named
`mappings.tmp.legacy` stood byte for byte under both builds, and the build of format 4 removed a whole
record of format 3 that stood at `mappings.tmp` when it took the directory's lock, which is what item 7's
move guards. Over a fixture kernel, a release of each build ran to its end beside entries at the four
staging names and under `.legacy` names: the build of format 3 removed its record and no other entry, and
the build of format 4 removed its record and its own empty staging file and kept each `.legacy` entry
and the staging entry its sweep keeps. The Target proof's read of the record's lines ran over one record
of each format and printed the lines that field states. No mask was set in those runs, and no boot fell
in one.

On 28 December 2026 the masks, the release, the move, a copy in the place of the install, the bind and the
hand-back ran in both directions on one aarch64 `ebs` host (Linux 6.12, systemd 252, `/etc` and the state
directories on one XFS), with the build of format 3 above and a build of format 4, commit `c399a0bb0ec9`,
which stands on a branch and not in this file's history.
Two stand-in units stood for `{lock_units}`, and in two histories the unit of the bind at boot beside them.
It was thirteen histories, eleven of them with one boot each: behind the masks and ahead of their sync,
behind the sync, behind the release, behind the move, and behind the bind. Each state behind a boot was one
that the Deviation states. No release, move or bind of the sequence failed: 19 binds printed `bound`, 18 by
hand and 1 by the unit of the bind at boot, 11 releases printed `released`, and 6 moves ended at exit 0.
The masks that were synced stood in 8 of 8 boots, 4 of them resets behind the release or the move. Of the
3 resets ahead of the sync, each one second behind the last read-back `masked`, 2 left no mask and the
units had started; one of the 2 held the unit of the bind at boot, and that unit had bound again over the record: the
driver link ended in `/vfio-pci` and the record was of the new boot. The resets were `reboot -f -n`, which
made no `sync` ahead of its reboot call under `strace`; one reset more, by
`systemctl reboot --force --force`, which made one, kept both masks and shows nothing of a power cut.
`systemctl mask` refused, once, a unit whose own file stood in `/etc/systemd/system`, with the line the
Precondition quotes and exit 1. Behind the orderly boot that followed the sync, the release of the build of
format 3 kept its record of the earlier boot with `Mappings(Boot)` and exit 1, once; it was not run over
such a record behind a return. The move of the build of format 4 set `bind.lock` from mode `0644` to
`0600`. In both directions, in the history with no boot, `systemctl unmask` gave each unit back as
`enabled`, the value item 5 kept, and started none. It did not show: a cut inside an act, since each reset
fell one second behind an act's end; an orderly boot between the masks and their sync; a rate at which a mask is lost, the count being of one host; a boot
between the install and the bind; an `io2` volume, the volume being `gp3`, which the Precondition
withholds; steps 1 and 2 of RB-bind-volume, or a bind without `--allow-no-iommu`; an owner process, a
hosted client, saved state, a second owner's directory, an ENI, the kinds `nvme` and `hdd`; on the return,
a staging entry ahead of the later build's release. The tool of format 3 was built with a lock file
resolved on that day, since its commit holds none. Step 9 as a whole stays unrehearsed at every rung:
items 1 to 4 and the install of item 8 had nothing to act on in that run.

## Rehearsal (game day GD-12)

GD-12 makes one restart of the wave fail, then shows that the latched halt alone holds a waiting restart and that
`Resume` alone admits it. Choose the failure so the drill can reach both:

- **The failure leaves the failed host the recorded owner of its shards**: a refusal that parks, and no hold that
  its standby takes over. A restart grades healthy only while the shard record names the serving host owner
  (`grade` in `failover/rollout/grade.rs`). A hold with a standby named turns the host's health bit false
  (`Agent::healthy` in `host/agent.rs`), the standby can take the shard over, and the action then never reads
  verified. The drill's repair then never comes: after each `Resume` the gate latches the halt again, at once
  on the action's unhealthy grade and otherwise once the action is older than the progress bound
  (`Gate::action_halt`), until an `Abandon` releases the action (step 7), and the `Abandon` itself leaves the
  halt latched until a `Resume` or a `Rollback` the gate installs (`Command::Abandon` in
  `failover/rollout/gate.rs`).
- **The repair runs to full evidence**: the failed restart reads verified with full evidence (a checkpoint of the
  new session). When the failed host is the wave's canary, every other action of the release waits `canary` until
  the canary reads `Verified { full: true }` (the canary check of `Gate::check` in `failover/rollout/gate.rs`).
- **A slot is free for the waiting restart after the repair**: the filled package pins the wave's host cap and
  hosts so that a waiting restart fits under the cap once the failed restart reads verified (`room` in
  `failover/rollout/gate.rs`). The failed action keeps its host's slot until it reads verified or, behind an `Abandon`, until a tick reads an end of its request
  (POSITIVE-RELEASE), and a host that holds a verified action of the release stays in flight while a
  shard it owns holds its slot (`Gate::flight`), so under a one-host cap no slot is free before the repair.
- **The latch alone holds it**: after the repair, one tick that takes no command reads `Halted` and admits nothing,
  since `Gate::advance` returns on a latched halt before any candidate (`failover/rollout/gate.rs`). The
  tick that takes only `Resume` clears the halt before its admission step, so that tick admits the waiting restart
  (`Gate::tick` in `failover/rollout/gate.rs`). The gate's status is the evidence of both ticks; the command
  log shows the signed `Resume` and no command before it since the latch.
