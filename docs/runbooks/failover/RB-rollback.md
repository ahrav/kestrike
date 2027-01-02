# RB-rollback: rollback and rollback refusal

<!-- figures: bound -->
| Row | Content |
| --- | --- |
| Owner | `{runbook_owner}` |
| Revision | 246 |
| Status | DRAFT |
| Outcome | A compatible earlier artifact is deployed by a forward wave; or before any send step 1 cannot verify the release against its format comparison record, lacks a verified set for a fresh reported digest, cannot read one of its two lists or gets a verdict from no run of a comparison, or step 1's list of the builds that ran against `{store_table}` shows a build that declares writes of volume format 4 while volume format 4 lies outside the earlier artifact's declared volume read range, or a build that declares writes of shard record format 4 while shard record format 4 lies outside the earlier artifact's declared shard record read range, or a build that declares writes of a receipt format, 2, 3 or 4, that lies outside the declared receipt read range of the earlier artifact or of a reconciler of the zone, or step 1 cannot read that range of a reconciler of the zone, or step 1 reads a shard record stored in a format that lies outside the earlier artifact's declared shard record read range, or either of step 1's lists shows a build that declares writes of shard record format 5, 6 or 7 while the earlier artifact's declared row for the shard record reads below 7, or step 1's list of the builds that attached a device of the zone shows a possible writer of recovery block version `0x8005`, an entry whose kind reads unknown among them, while `0x8005` lies outside the earlier artifact's declared recovery block read range, or that list shows a build that declares writes of a record header, clock contract or suffix run version outside the earlier artifact's declared read range of that family, with [one exception for version 7 of the suffix run](#the-reading-that-shows-a-zone-free-of-them), or a retained shard record is stored in a format that lies outside the earlier artifact's declared shard record read range, or in a format that lies outside its declared shard record write range while `{approver}` has accepted no park list that holds the record's shard, or a shard record's format cannot be read, or the earlier artifact, a build of either of step 1's lists or a fresh reported digest is not shown to carry the closed-end rule, or, while a stored shard record states single reach, the earlier artifact or a build that a host of the zone runs or can start is not shown to carry the single-reach window rule, or a build of step 1's second list carries the unit total's rule and the earlier artifact's source revision does not, or one of those source revisions is unread, or step 1 finds a volume of the zone that the earlier artifact's plan refuses, by its entries, by its keys under the absent `engine_bytes` or by the limit that artifact holds the warm load's guard to, or step 1's run of the earlier artifact's clock probe on an AArch64 host does not pass or cannot be made, or step 1's comparison fails, and the procedure ends there, with the current artifact in place and no command sent; or a check in step 2 or on its return to step 1 stops the pending send, and the procedure ends there with that send not made; or the stop at a rebuild of unresolved result withholds a send and takes step 3's rebuild rule, and the procedure goes on from the step it left behind a recorded successful rebuild, or ends at that rule's escalation with the send not made; where a wave of the rollback's release is installed, or a `Rollback` or a `Start` of that release sent earlier has no decision read and can still install one, the procedure ends only once that wave is stopped: [RB-emergency-stop](RB-emergency-stop.md) step 1 stops its dispatch at the controller, the wave is escalated as not stopped at the gate, which can admit and deliver its restarts, and the block of step 2's end holds, whatever state the wave reads and behind a readback of its suspension (`TBD - BLOCKS EXECUTION`) as well, to its one exit: RB-emergency-stop's step 2 reads the end of the authorization the gate holds, with the decision of every command sent before the dispatch stop read and the dispatch stop standing, and from that reading that runbook goes on from its abandons (step 2's end); or a check ahead of a host's move outside the gate in step 3 leaves that host not moved and puts the installed wave under the same dispatch stop, escalation and end (step 3); or a color reads `Done` while a host of it gained a shard behind that point and stays on its build, with the host and the shard recorded and escalated (step 3), or a host of it that owns no shard stays on its build past step 3's timeout, with its move recorded as withheld, the rollout as partial, and escalated (step 3); or a refused `HostMove` keeps a host that owns no shard on its build past [RB-wave](RB-wave.md) step 3's bound for a refused move, or at once for a refusal that stands for the gate's life, with its move recorded as withheld with the refusal's reason, the rollout as partial, and escalated (step 3); or a `Rollback` for a later color waits for an escalation's answer past that step's bound and the procedure ends with that color unsent, the rollout partial, and the host, the shard and the unanswered escalation recorded (step 3); or the gate holds the wave `Held` with `incompatible` on a host that owns a shard of the accepted park list, and the procedure ends with that host on its build and its shards serving, the rollout partial, and the host, the shard and its stored format recorded and escalated (step 1); or the gate refuses an incompatible format set and the procedure ends before the rollback restarts any host. Where the procedure ends with no rollback installed, a wave already in flight goes on unless [RB-emergency-stop](RB-emergency-stop.md) stops it. |
| Applies to / excludes | A return of one zone and color to a retained earlier artifact. Excludes a stop now ([RB-emergency-stop](RB-emergency-stop.md)), and the return of one host over a step of the mappings format: the gate refuses a `Rollback` between two builds whose declared mappings formats do not meet, step 1 reads the hosts' records where the gate admits one, and [RB-wave](RB-wave.md) step 9 carries that host's return, in which a build that reads the record's format releases it, since the earlier build's tool names no act for a record of a later format. |
| Entry conditions | A release targeting the retained earlier artifact, with a matching format comparison record from RB-activation step 11 showing every listed set matched its artifact; a halted or finished wave, or an operator's decision to return, with the operator's zone hold set first where a wave of another release still admits restarts (step 2's Precondition); after an emergency stop, a proof for each action it abandoned ([RB-emergency-stop](RB-emergency-stop.md) step 4); on an `ebs` or NVMe zone, the read of [a client behind an owner's step back](#a-client-behind-an-owners-step-back). |
| Global abort | The gate refuses the rollback (its decision reads `Refused` with `digest` or `incompatible`): the procedure ends. A step would restart hosts outside the gate, restart the fleet cold or rewind a counter. One act stands apart from the first of these, step B1 of [RB-blocker](RB-blocker.md#step-b1-put-the-earlier-build-in-the-file-that-the-hosts-owner-units-start), for two owners and for no other: an owner that a fresh report shows out of service on the build a wave gave it, which is down already and which its supervisor starts again outside the gate on that build, and an owner that ends again and again on that build, whose next start stands outside the gate whatever build the file holds. Proof 3 of that step reads `TBD - BLOCKS EXECUTION` today: rename and restart nothing, and escalate to `{escalation_owner}`; a decided return is judged apart, by this runbook. Where the controller's record holds no successful rebuild of the open deploy phase, a phase with no rebuild entry in the record included, or holds behind its last successful rebuild one that the gate refused or whose result the record does not hold, stop and go to the rebuild rule of step 3, but for the reads of [RB-wave](RB-wave.md) step 5, which send nothing, move no host and go on: the controller sends no command and moves no host outside the gate until its record holds a successful rebuild, and it then enters the step it left again and checks that step's preconditions anew. |
| Required access | As [RB-wave](RB-wave.md). The operator's zone hold of step 2's Precondition: as [RB-zone-hold](RB-zone-hold.md). A build's declared format set, which step 1 compares: `kestrike-inspect format-set`, run from that build (RB-activation step 11); the access to each build's `kestrike-inspect` file, the read of the declared set of a build earlier than the word, and the read that binds a listed or reported build to the build whose `kestrike-inspect` printed a set: `TBD - BLOCKS EXECUTION`. Each other program of the build prints that set by its own word `format-set`, under the SHA-256 of its own file, started from the build's executable by a user who may read and execute that file, on a host that shows the kernel's process files at `/proc`, with no privilege and no other file; for a build whose program answers no such word, an owner build that is no lab build and an artifact built before the word among them: `TBD - BLOCKS EXECUTION`. The record that holds the list of the builds whose reconciler has run against `{store_table}`, which step 1 reads, and its access: `TBD - BLOCKS EXECUTION`. The record that holds the list of the builds that have attached a device of the zone, each with its kind (a product build, a `measure` build or a test build of the crate, a build from outside this repository with the driver it attaches through, or kind unknown), which step 1 reads beside it, and its access: `TBD - BLOCKS EXECUTION`. The read of a stored shard record's format, which step 1's stop on a retained shard record's format needs, and its access: the item's read under `{store_read_role}` through `{store_read_profile}` and its decode by `kestrike-record 'shard#<shard>'`, whose `format:` line is the record's format ([reading a store record](README.md#reading-a-store-record)). The format comparison record and the deployment evidence from RB-activation step 11, and their access: `TBD - BLOCKS EXECUTION`. The read that shows whether a build carries the closed-end rule, which step 1's stop on a build without it needs, and its access: `TBD - BLOCKS EXECUTION`. The read that shows whether a build carries the single-reach window rule, which step 1's stop on a build without that one needs, and its access: `TBD - BLOCKS EXECUTION`. |
| Decision authority | `{oncall}` requests; `{approver}` approves. |
| Highest effect and overlays | IRREVERSIBLE, HIGH-BLAST-RADIUS, TWO-PERSON-REQUIRED (an abandon by RB-wave step 7, which step 2's `busy` deviation and step 3 reach); the same for a rebuild of step 3 behind a reopen over a latched halt that ends an action its log leaves out (RB-wave step 3); the same for a reopen of step 3 over a gate with no halt, which replaces the gate and stands under RB-wave step 3's precondition on the loop's queue; the other mutating steps REVERSIBLE, HIGH-BLAST-RADIUS, and TWO-PERSON-REQUIRED for step 2 and for a resume in step 3 (RB-wave step 6) |
| Execution ownership | `{oncall}` executes through the controller; `{approver}` observes. |
| Verification | `gate.state` reads `Done`, the variant name `status.json` prints (`fn document` in `crates/kestrike-reconciler/src/status.rs`), behind it the two reads of each restarted shard's record that [RB-wave](RB-wave.md)'s Verification row asks for, with every host of the wave reporting the earlier artifact's digest, a host that gained a shard behind `Done` being the one exception, confirmed by its record below (a host of the color that owns no shard takes no restart and reads done whatever build it reports, `Gate::color_done`: read its digest apart, and one that still reports the newer artifact is not rolled back; its move is the controller's act outside the gate, as [RB-wave](RB-wave.md) states; where it stays on its build past step 3's timeout, the ending is confirmed only with step 3's record of the host, the digest it last reported or that none could be read, the withheld move and the escalation, the rollout partial; where a refused `HostMove` keeps it on its build past [RB-wave](RB-wave.md) step 3's bound for a refused move, or at a refusal that stands for the gate's life, only with step 3's record of the host, the refusal's reason, the withheld move and the escalation, the rollout partial), and with each owner the wave restarted running the earlier artifact's executable at its new tenure, whose read is `TBD - BLOCKS EXECUTION` (a host's report carries the digest of the process that seals it), and, for a color in which a host gained a shard behind `Done`, with step 3's record of that host, the shard and the escalation and with the shard's owner and its build as read at this check: where the owner read at this check runs the earlier artifact, by a settled handoff of step 3 or otherwise, record it so; where it runs another build or its build cannot be read, record that, and `Done` does not show the owner on the earlier artifact; or a later color stayed unsent past [RB-wave](RB-wave.md) step 3's bound for a later color's wait, counted from the escalation's record, and the ending is confirmed only with step 3's record of that color, the host, the shard and the unanswered escalation, the rollout partial; or the procedure ended in step 1 before any send and its evidence shows why the format comparison record did not pass the check, which fresh reported digest lacked a verified set, or that one of its two lists could not be read, with the current artifact in place and no rollback command sent; or step 1's recorded list of the builds that ran against `{store_table}` shows a build that declares writes of volume format 4 while volume format 4 lies outside the volume read range the earlier artifact's set declares, and no rollback command was sent; or that list shows a build that declares writes of shard record format 4 while shard record format 4 lies outside the shard record read range the earlier artifact's set declares, or a build that declares writes of a receipt format, 2, 3 or 4, that lies outside the receipt read range that set or the set of a reconciler of the zone declares, or step 1's evidence shows that the receipt read range of a reconciler of the zone could not be read, or step 1's read shows a shard record stored in a format that lies outside the shard record read range the earlier artifact's set declares, and no rollback command was sent; or either of step 1's recorded lists shows a build that declares writes of shard record format 5, 6 or 7 while the earlier artifact's declared row for the shard record reads below 7, and no rollback command was sent; or step 1's recorded list of the builds that attached a device of the zone shows a possible writer of recovery block version `0x8005`, an entry whose kind reads unknown among them, while `0x8005` lies outside the recovery block read range the earlier artifact's set declares, and no rollback command was sent; or step 1's evidence names a build of that list by its digest, the family of the record header, the clock contract or the suffix run whose declared writes pass the earlier artifact's reads, both ranges and, where version 7 of the suffix run alone stopped it, how the listing of [the reading](#the-reading-that-shows-a-zone-free-of-them) ended and each shard record that it read, as printed or with its error, and no rollback command was sent; or step 1's read of the shard records shows a retained record stored in a format that lies outside the shard record read range the earlier artifact's set declares, or one stored in a format that lies outside the shard record write range that set declares while the evidence holds no acceptance by `{approver}` of a park list that names the record's shard, or a record whose format could not be read, and no rollback command was sent; or the wave reads `Held` with `incompatible` on a host that owns a shard of the accepted park list, and the ending is confirmed only with step 1's record of that host, the shard, its stored format and the escalation, with `status.json` showing the host on its build and the shard's owner serving, the rollout partial; or step 1's evidence holds no showing that the earlier artifact, each build of either list and each fresh reported digest carry the closed-end rule, and no rollback command was sent; or, while a stored shard record states single reach, that evidence holds no showing that the earlier artifact and each build that a host of the zone runs or can start carry the single-reach window rule, and no rollback command was sent; or step 1's evidence shows a build of the second list that carries the unit total's rule while the earlier artifact's source revision does not, one of those source revisions unread, or a run of the earlier artifact's clock probe on an AArch64 host that did not pass or could not be made, and no rollback command was sent; or step 1's evidence shows a volume of the zone that the earlier artifact's plan refuses, with the volume record's `entries` and `units`, the owner file's `volume_bytes` and the two rounded counts, or with the exit status and the line of that artifact's `kestrike-inspect plan`, and no rollback command was sent; or step 1's recorded comparison shows a family that fails in a direction, and no rollback command was sent; or for a pending send stopped by step 2 or on its return to step 1, step 2's evidence shows which check stopped the send and that the send was not made, and, where a wave of the rollback's release was installed or a `Rollback` or a `Start` of that release sent earlier had no decision read, names the dispatch stop by RB-emergency-stop step 1, or that it could not be run or was not shown to hold, the escalation with the failed check, the `until_us` last read and each command whose decision was unread, each host that wave had restarted, and the readback of the suspension of the wave's restart admissions and of its restart deliveries or that none could be had: the wave is confirmed stopped only from RB-emergency-stop step 2's reading of the end of the authorization the gate held, with the decision of every command sent before the dispatch stop read and the dispatch stop standing, a readback of the suspension confirms no stop, the evidence says whether the wave ran to that end unsuspended or under the suspension that readback shows, without that reading the wave is recorded as not stopped, and a named dispatch stop is no such reading and that reading accounts for no request already delivered; or for a wave that step 3 takes to that end ahead of a host's move outside the gate, step 3's evidence shows which check met it and that the host was not moved, and names the same dispatch stop, escalation, hosts and readings, under the same rule; or the rollback command's decision reads `Refused` with `digest` or `incompatible` and no host restarted toward the earlier artifact (a wave in flight before the command keeps admitting its own restarts). The step 1 endings above apply only before any rollback send and keep the current artifact in place. The count of the hosts the rollback's waves restarted, the reading of a `Done` with no restart and of a host left out behind the last color's `Done`, are those of [RB-wave](RB-wave.md)'s Verification row and step 2's Deviation, with the earlier artifact in the target's place and a `Rollback` of another release id, under step 2's approval, pre-send checks and hold, in the place of the repair release's `Start`. The command's decision is not in the published `gate`; the surface that prints it: `TBD - BLOCKS EXECUTION`. |
| Escalation | `{escalation_owner}` |
| Entry points | A planned rollback; `wave-halted` through the deploy guide `RB-route-deploy`. |
| Evidence | The artifact digests, both format sets, the format comparison record or why it did not pass the check, step 1's list of the builds that ran against `{store_table}` and its list of the builds that attached a device of the zone, with the format set of each and the kind of each build of the second list, the driver of a build from outside this repository, or that the kind reads unknown, each read of those two lists that step 2 or step 3 made ahead of a send or of a host's move outside the gate, the format of each shard record as step 1 and each of those reads took it, the showing for the earlier artifact, each listed build and each fresh digest that it carries the closed-end rule, the showing for each build that the stop on the single-reach window rule reads, the source revisions that step 1's stop on the unit total read, the receipt read range of each reconciler of the zone, each run of the earlier artifact's clock probe, the `layout:` line of each volume record and the `volume_bytes` of each owner file that step 1's stop on the warm load's guard read, with the two rounded counts or the exit status and the lines of each run of the earlier artifact's `kestrike-inspect plan`, the gate's documents, in `{evidence_store}`. |

## What the code does

The way back returns the build and not the contents. What a build ended or lost of a shard's kept objects stays gone, and the first checkpoint that its owner named is the saved set that the returning owner loads. The gate makes no reading of the hits under a `Rollback` (`Gate::read_hits`), so a `Done` of this procedure says nothing of them and carries no reason.

A rollback is a forward wave whose target is a retained earlier artifact (`Command::Rollback` in
`failover/rollout/gate.rs`). It clears a latched halt when the gate installs it (`Gate::start`). One rollback reads
`Accepted` and changes nothing, a latched halt included: a rollback of an earlier color of the installed release. The gate of a phase reopened over a latched halt is the gate it replaces and holds that gate's installed release (`Gate::succeeding`), so it answers the same way (`Gate::start_head`). That `Accepted` shows no compatibility and no install. A `Rollback` carries an order, as a `Start` and a `Resume` do ([RB-wave](RB-wave.md), ORDERED): the `started_s` of the deploy phase it is sent to and a counter, from 1, that rises with each of the three commands sent under that `started_s`. The gate keeps the highest order that it decided, with that command and its answer (`Gate::ordered`). A `Rollback` above it is decided by the checks of this guide and becomes the highest, refused or accepted. The same command at that order is a copy: it reads its first answer, installs nothing and clears no halt. Every other command at or below it reads `overtaken` and changes nothing. The order travels with the gate's record to a successor and over a reopen, so a late copy reads the same there. So a renewal that is to install, and to clear a halt, is a `Rollback` under a new order, whose expiry may lie below, at or above the held one, and a `Rollback` that the gate refused goes out again under a new order: the same order reads the first refusal again. Behind a rebuild in a new process the new loop's clock starts near zero, and a `Rollback` under a new order installs at once where its expiry is current on that clock and inside `{wave_authorization_us}`: the gate compares it with no expiry of the earlier loop's clock. A rollback of a later color of the installed release reads `order` until the gate has recorded each earlier color done, one never installed included, which a latched halt withholds until a `Resume` ([RB-wave](RB-wave.md), `Gate::start`). The send table (`TABLE` in `failover/rollout_tests/send.rs`) holds, for each state of the gate and for a gate ahead of its rebuild, the one entry that answers each `Start` and `Rollback` it lists, and its walk sends each to the gate itself. The gate installs a rollback only when the target and
every digest a fresh zone host reports pass
[the comparison of two builds](#the-comparison-of-two-builds) over each build's `FormatSet` (`rollout::compatible` in `failover/rollout/formats.rs`), and when the target passes the gate's comparison with the build that runs it (`own_build` in `failover/rollout/gate.rs`). An
incompatible set is refused before any restart toward it is admitted: the command's decision reads
`Refused(Incompatible)`, or `Refused(Digest)` for a missing set. The refusal changes no gate state, so a latched
halt stays latched and an installed wave stays installed. A refusal stops nothing: the tick that refuses the command
still runs the wave installed before it (`Gate::tick`), and while that wave is unfinished, not halted and not held,
the tick can admit its next restart. The gate's commands carry no halt; a wave that must not go on is stopped by
[RB-emergency-stop](RB-emergency-stop.md). The check
compares version numbers only, so it admits builds whose ranges match even where a layout changed under an unchanged
version.

The gate compares no owner's configuration file. An owner's file may state its volume's two rates,
`volume_iops` and `volume_bytes_per_sec`, and a build from before those keys refuses a file that holds either
one, as a key it does not know, at its load and ahead of any device or store access (`ConfigError::Unknown` in
`crates/kestrike/src/host/config.rs`). A build that reads the two keys and whose start refuses a stated rate on
every kind refuses a file that holds both at its plan and a file that holds one of them at its load, each by
both keys and ahead of any device or store access: the
builds from the keys' first landing up to the one that starts an `ebs` owner from them hold that refusal
(`Plan::starting` in `crates/kestrike/src/host/plan.rs`, which this build keeps for `hdd` and `nvme` alone). So
before a rollback restarts a host toward a build of either kind, both keys are
taken out of each owner's file on that host. The owner then plans the command table of an owner with no stated
rate, over the volume's own layout, which no rate enters
([Under a stated rate](../../sizing.md#under-a-stated-rate)).

The check reads the format sets the release holds and no record of the store (`formats` in
`failover/rollout/gate.rs`), so an `Accepted` rollback does not show that the earlier artifact reads every record
the store holds. A build's write range for the volume record holds every version its writers give a record
(`FormatSet::current` in `failover/rollout/formats.rs`). A build of this revision declares writes of volume formats
2 to 5: its reconciler
names the shard on the volume record that a replacement's create makes and on the record of the volume that a flip
displaces, and a flip writes the record of the spare it activates, which already names the shard, as it read it
(`Reconciler::create_replacement`, `Reconciler::flip_to`, `Reconciler::flip_for`). A volume record that names a shard is stored in format 4, or in format 5 where one of its pairs states its
limits, and keeps the shard in every
later write, by every build that reads it. The gate refuses an artifact that reads volume formats 2 to 3 while a
present build declares writes of format 4, and one that reads volume formats 2 to 4 while a present build declares
writes of format 5. The hosts' comparison passes that artifact once every reported build declares writes of 2
to 3, as a build that reads formats 2 to 4 and names no shard does, and the gate's own comparison still refuses it where the build that runs the gate writes format 4, with a detail that names no host (`Detail::OwnWrites`). The artifact's decoder refuses each
stored record that names a shard at its length check; an owner that cannot decode its active volume's record ends
its tenure. So once a build that declares writes of volume format 4 has run a reconciler against a store, no
artifact whose declared volume read range leaves format 4 out is compatible with that store's records, whatever the comparison of two
format sets reads. Step 1 excludes such an artifact before it compares. The same stored records rule out
an artifact whose declared volume read range leaves format 5 out, behind a build that declares writes of format 5.

The shard record's write range holds every version a build's writers give a record, as the volume record's
does (the same table). A build of this revision declares writes of shard formats 2 to 7: its create introduces
formats 2 to 4, format 4 for a record of single reach at generation 1 alone, a successor write keeps a stored shard record of single reach in format 4, as the
owner's bump does (`Client::bump_bound` of the store client), and a successor write of a record whose cut or a
suffix end lies past `2^32 - 1` stores the wide format of the record's length. The gate refuses an artifact that reads
shard formats 2 to 3 while a present build declares writes of format 4, a build of this revision among them, as
the target and as the present build, and that refusal rests on the declared ranges alone: the comparison reads no
stored record, so it states no premise about which formats the store holds. A build before this revision's
format table reads shard formats 2 to 4 and declares writes of 2 to 3 while it keeps a format-4 record at each
rewrite, and a build that created such a record can have left the fresh reports: the comparison of present
builds then passes an artifact that reads shard formats 2 to 3 beside builds that declare writes of 2 to 3.
Step 1's stop on a retained shard record's format reads the stored records and excludes such an artifact before it
compares.

The replacement receipt's write range leaves out three formats that a build of this revision reads and keeps
(the same table). The build declares reads of receipt formats 1 to 4 and writes of format 1. Format 2 carries
the loss fence's mark, format 3 the tenure whose device was judged lost and format 4 the cause of a replacement
that follows the loss of an unfenced generation's owner. The build gives no receipt any of the three:
a ceiling of its own holds the writer of each (`RECEIPT_WRITE_MAX`, `RECEIPT_JUDGED_WRITE_MAX` and
`RECEIPT_CAUSE_WRITE_MAX`), so no receipt holds one of them until a later build writes it. The build keeps a stored receipt's format at each rewrite
inside one attempt. A raise of the attempt clears the fence mark and keeps the judged tenure, so it writes a
receipt of format 2 in format 1 and one of format 3 in format 3. It keeps a stated cause as well and writes a
receipt of format 4 in format 4, but for a replacement that its owner's fence ended, whose next attempt is a
receipt of format 1. The comparison admits an artifact that reads receipt format 1 alone, formats 1 to 2 or
formats 1 to 3, beside a build of this revision, whatever receipts the store holds.
Once a later build has written a mark, a rollback goes only to an artifact that reads that mark's format,
format 3 for a judged tenure. The same holds of format 4 once a build has written a cause. The zone's reconciler reads the receipts, so that format has to lie as well in the
receipt read range of each reconciler of the zone: the build of its reconciler service and each reconciler
executable its deployment can start. A build that does not read it, as the second artifact of two rollbacks in a
row, refuses a marked receipt at its length check. Its loop then reads the receipt's shard as `Unobserved`
(`ZoneLoop::shard_records`), runs no step for that shard, and decides no isolated loss of any shard of the zone
while it reads so (`Zone::assess`): it starts no replacement in the zone. The way back is an artifact that
reads the marked receipt's format, which reads the receipt as it stands. Step 1 excludes an artifact whose
declared receipt read range leaves out format 2, 3 or 4 once a build that declares writes of that format has run
against the store, before it compares, and ends as well where the range of a reconciler of the zone leaves that
format out.

The checkpoint unit's write range holds every version a build's captures give a slot, as the shard record's
does (the same table). A slot of version 2 is one whose unit 0 states the index key pair of its writer. A slot of
version 3 is one whose unit 0 also states the eviction hand, and the first row of each of its members holds that
member's read mark. A build
of this revision declares reads of checkpoint unit versions 0 to 3 and writes of version 3: each capture states
the index key pair of its storage, the pair the storage opened warm from or the pair it drew
(`Storage::capture_key_pair` of the cache storage), and states the eviction hand with its slot and its session
written as zero. It loads a slot of version 3 warm,
with each member's read mark. It loads a slot of version 2 warm, with every read mark clear. Each load puts
its entries in groups by the clock readings of their publications, the oldest group first, or orders them all by
place on a device of kind `hdd`, and its eviction begins at the first of them, whatever hand the slot states. Inside
a group a younger entry can stand ahead of an older one. A build that reads
versions 0 to 3 and writes version 2 takes a stated slot as its list's start only where the stated session is the
checkpoint's capturing session; a slot of this revision states session zero, so behind a rollback that build loads
it warm, with each member's read mark, and takes no start from it. The gate admits a build of this revision beside a build that
reads versions 0 to 3 and writes version 2, as the target
and as the present build. The gate refuses an artifact that reads checkpoint unit
versions 0 to 2 while a present build declares writes of version 3, a build of this revision among them, as
the target and as the present build
(`failover::rollout::tests::gate::the_gate_refuses_a_wave_and_a_rollback_between_this_build_and_a_build_that_reads_through_version_2_alone`),
and that refusal rests on the declared ranges alone: the comparison reads no volume, so it stands also where no
slot of the zone states a hand. So the floor of a rollback behind a build of this revision is
an artifact whose declared row for the checkpoint unit reads version 3, and the build that reads versions 0 to 3
and writes version 2 is the first such: an artifact that reads through version 2 alone refuses a
slot that states a hand at unit 0's content check and loads nothing from it. Where the conditions of
[the cold fallback](RB-blocker.md#the-cold-fallback-behind-an-unloadable-warm-load) hold and the clear of that
artifact's refusing tenure commits, a bootstrap that an incarnation of it reaches over the cleared record is cold. The
floor is a build of the commit
that brought the read of version 3, or of a later commit. Between
builds that read through version 2 alone, the floor of the keyed form stands: a build that reads version 2 and
states no pair that its storage drew declares writes of versions 0 to 2, since a storage that opened warm from a
slot that states a pair keeps that pair and states it again in each checkpoint it writes, and the gate refuses an
artifact that reads checkpoint unit versions 0 to 1 beside a build that declares writes of version 2. That floor
is a build of the last commit of the change that brought the read of version 2, or of a later commit: a build
that reads version 2 under a row that declares writes of version 0 alone keeps a stated pair that its row
leaves out.
The comparison reads formats and not the index's chain depth. Above 14,336 object slots the floor is a build whose plan gives the index two overflow links: a build with one link can end every start `Held` with `metadata-failed` over a checkpoint that states its writer's key pair, and serves the shard again only by a roll forward.

A start below that floor can cost the volume it opens its whole warm set, and it reads as another fault. An
emergency return begins with a build at or above the floor: an artifact below it reads a slot of the later
version as a stale write, and its cold fallback drops the checkpoint as it drops one.
Such a start comes by a road around the gate's refusal: a host started from an older image, a host moved
outside the gate, or a return of every host to such an artifact over kept volumes. The warm load of an artifact
that reads through version 2 alone, over a slot that states a hand, ends `entries.metadata` `unloadable` with
`entries.load_refusal` `stale-write` and, where its report carries the field, `entries.load_cause` `saved`.
Those labels name a stale write in the saved
state, and here they say nothing of the device either way: such an artifact refuses every slot that states a hand, a
whole one among them, and a start of a build at or above the floor reads whether the slot is whole. An entry
that reads `unloadable` with them shows that no clear committed: the shard record still names the
checkpoint. Let that artifact start no more over the volume and start a build at or above the floor. No run
has shown that start open warm. The cause
`Saved` is one the cold fallback drops for
([RB-blocker](RB-blocker.md#the-cold-fallback-behind-an-unloadable-warm-load)). Where the artifact's
composition calls the fallback, its conditions hold and its one write commits, the refusing tenure, whose open ends with
the reason
`LoadRefusal::StaleWrite cause=Saved`, clears the checkpoint, the cut and
the suffixes from the shard record. Where the next incarnation reaches its bootstrap and opens, it opens cold with an
empty index: its entry reads
`open`, with the refusal and the cause of the last drop that its recovery status recorded beside it, `stale-write` and
`saved` for this one, or with neither. The record then
names no checkpoint for any build, until a tenure publishes a checkpoint of its own: a build at or above the floor that starts behind the clear opens cold as
well where it opens, so a return to the later build brings back nothing of the warm set, and the index refills from the
origin. Where no entry is at hand, read the checkpoint of `kestrike-record 'shard#<shard>'`. Where the artifact's composition holds, each of its starts refuses the same way and the shard record
keeps the checkpoint's name.

A build of this revision holds over a slot of a later version than its row reads. Where unit 0 of the named slot
passes its identity and crc checks and states a form above the forms this build reads, or a part above the
eviction hand, the load refuses with the cause `Later`: the open ends with the reason
`LoadRefusal::StaleWrite cause=Later`, the entry reads `unloadable` with `stale-write` and no
`entries.load_cause`, the cold fallback answers `Hold(Cause)`, and the shard record keeps the checkpoint at each
start. Start the build that wrote the slot, which loads it. The gate refuses a build whose row reads below a
version that a reported build declares in its writes, ahead of any start. So this hold meets a build started
around the gate, a unit 0 damaged under a crc that holds, and the return from the reader of a shared page that
[the forms of a shared page](#the-forms-of-a-shared-page) states, which the gate admits.
Where no build that reads the slot can start, escalate the hold with the volume
retained, as [step K1 of RB-blocker](RB-blocker.md#step-k1-read-the-hold-and-escalate) escalates a held load.

A build of this revision declares reads of shard formats 2 to 10 and writes of 2 to 7. Formats 8, 9 and 10 mark a
record whose journal can hold runs: this build brings none into a store and keeps each that it reads
([the runs of a journal block](#the-runs-of-a-journal-block)).
Formats 5, 6 and 7 are the three wide formats, each the layout of one record length for a record whose cut or a
suffix end lies past `2^32 - 1`: format 5 at the 259 bytes of format 2, format 6 at the 267 bytes of format 3
and format 7 at the 313 bytes of format 4
(`failover::records::width_tests::each_version_from_2_to_7_decodes_at_its_own_length_alone`).
Its store client writes such a record exactly where a cut or a suffix end passes `2^32 - 1`, and a record whose
values fit keeps the bytes of format 2, 3 or 4
(`failover::records::width_tests::the_store_client_writes_each_golden_s_bytes_and_the_wide_version_exactly_past_two_to_the_32_less_one`). The gate
admits this build, by its shard rows, beside a build that reads shard formats 2 to 7 and writes 2 to 4, in both
directions. The set of an earlier revision that writes shard formats 2 to 4 is refused beside this build's all
the same, in both directions: its `Link` and `Report` rows write versions that this build's rows do not read.
The gate refuses this build beside a build whose declared shard
record read range ends at 4, at 5 or at 6, in both directions
(`failover::rollout::tests::gate::this_build_writes_shard_formats_2_to_7_and_is_refused_beside_a_build_whose_reads_end_below_7`).
A build of this revision reads report schemas 9 to 17 and link versions 10 to 18 and writes report schema 16 and link version 17. The build before it reads report schemas 9 to 16 and link versions 10 to 17 and writes the same schema and version, so the gate admits a rollback between the two in either direction, and a report of schema 13 reads as it did. A rollback from a build that writes report schema 16 onto an artifact whose `Report` row ends at 15 is refused `incompatible`, since that artifact's reconciler refuses each report of schema 16 at its schema field. This build is the first that reads schema 17 and link version 18 and writes neither, so a rollback from a later build that writes them can name no artifact earlier than this one. The first build that reads schema 16 and link version 17 stands two builds ahead of this one, so where the release lists each build's own set a rollback from this build can name no artifact earlier than that one: how a build that writes another report schema than a zone's readers accept rolls out is the open question of step 10 of [RB-activation](RB-activation.md).
A build whose shard decoder stops at format 4 refuses a record of format 5, 6 or 7 as `Version` at every read. A build that
declares writes of shard formats 5 to 7, as a build of this revision does, can store such a record. So once such a build has run against a store,
the floor of a rollback is an artifact whose declared row for the shard record reads up to 7: no artifact whose
declared shard record read range ends below 7 can be shown to read every record that store comes to hold, also
where no stored record reads format 5, 6 or 7 when step 1 runs. Step 1 excludes such an artifact before it compares.

A build that declares reads of shard formats 2 to 7 and writes of 2 to 4, whose journal ends at `2^32 - 2`,
decodes a shard record of format 5, 6 or 7 and takes no tenure over it. Its restart, its takeover,
its fresh first acquisition and its single-reach sequences refuse the record at their first record check, before
the bump or the compare-and-swap and before any device command, and send no write (`ShardRecord::within_limit`
in `failover/records.rs`; `Check::PastLimit` of the
restart, the takeover and the fresh first acquisition, `SingleReachCheck::PastLimit` of the single-reach
sequences). The refusal names the shard, the generation, the session of the record's
`(g, E)`, the stored format and that build's last LSN, `2^32 - 2`. An owner that starts under that build over
such a record parks with no tenure and serves no hit, a nominated standby stays in its wait, and the record
stands as it was, so each rerun under that build parks again. The stored record identifies the park:
`kestrike-record 'shard#<shard>'` prints `format: 5`, `format: 6` or `format: 7`. A process that parks over a record of shared reach keeps the
empty entry field of the status it published at its start, so no owner report entry carries this refusal.
One that parks over a record of single
reach, format 7, publishes an entry of check `records` with `next` `stop`
([RB-blocker](RB-blocker.md#a-single-reach-sequence-that-refused)) where its build publishes the parked refusals of
single reach, and none under an earlier build. This
end differs from the end of a record whose chain ends at `2^32 - 1`: that record passes this check, and a
restart that passes its remaining checks bumps `E`, opens warm and reaches `Live`, where its suffix open stops,
hits are served and every mutation is refused
(`WriteRefused::Spent`; `entries.spent` in the host's report). A shard parked over a record of format 5, 6 or 7 is past that refusal under an artifact that writes shard formats 5 to 7. The act that starts a parked owner under
such an artifact: `TBD - BLOCKS EXECUTION`. The gate restarts only an owner that serves (`owner-not-serving`
in RB-wave), so a wave of that artifact does not reach the parked owner.
A build of this revision holds the same check against its own last LSN, `2^48 - 2`, one below the highest cut
or suffix end its decoder admits, so it takes a tenure over each record it decodes: over a record
of format 5, 6 or 7 its restart bumps `E` and stores the record in the wide format of its length
(`failover::restart::tests::a_restart_over_a_chain_past_the_last_lsn_refuses_before_its_bump_and_any_device_command`,
whose last arm runs this build's check), and its sequence ends at `2^48 - 1` as that build's ends at `2^32 - 1`.

Three checks of this revision keep a build away from a shard whose stored record it cannot rewrite, which is a
record in a format outside the shard record write range the build declares. A build of this revision writes
each shard format it reads, so no record that it decodes meets
the reconciler's check or the waiting host's. The gate's check still meets one: it counts a digest with no
listed set for formats 2 to 4, whatever that build writes, except for a standby on the build that the fresh
report of its record's owner names ([RB-handoff](RB-handoff.md) step 2). The checks bind
a build whose declared shard record writes end below a stored format, and the rest of this paragraph states them for a build that
writes shard formats 2 to 4 beside a record of format 5, 6 or 7.
The reconciler plans no step for such a shard: no reservation, attach entry, attach request, designation, end,
release or replacement (`Zone::unwritten` of the zone loop's plan), and each of its guarded entries refuses
behind its shard read with no write, `Conflict` over a record of format 5 or 6, where `enroll_standby` refuses
`Tenure`, and `SingleReach` over one of format 7. Over a record of format 7 each write of a single-reach shard's own replacement refuses `Conflict` (`Reconciler::claim`, `create_attempt`, `record_attach_bound`, `supersede`, `retire_created` and `abandon`), as the retirement of a volume the record names in no role does over each of the three formats (`failover/reconcile.rs`). `status.json`
prints the shard's row with the `state` and `blocker` that the shard's volume, its replacement receipt, its
owner's retirement request and, for a single-reach record, the evidence of a lost tenure and its owner's host give a
shard the build can rewrite: `VolumeImpaired`, `LossUnconfirmed`,
`Replacing`, `ReplacementHeld`, `ReplacementExhausted` or `RetirementRequested`. Where none of those reads,
the row's `state` is `Initial` at `E = 0`, `Protected` for a single-reach record and for a record whose named
standby is live, attached and enrolled and whose last report lists the role `Standby` for the shard's active
volume, and `NoCandidate` for every other record, and its `blocker` is the host-side one a shard the build can
rewrite reads, or `null`. A row that reads `Replacing` or `ReplacementHeld` states the shard's condition: the
reconciler sends no replacement step for it. An unheld issued or created receipt of such a shard still counts
one of the zone's replacement units (`replacements_inflight_max`), so at a limit of one no other shard's
replacement starts until a build that writes the record advances that receipt. The sealed status counts the
shard `silent` where its owner
publishes no entry at the record's tenure, as beside the parked entry of single reach, whose tenure is null, and under a build whose journal ends at `2^32 - 2` `zones.budgets.lsn` reads `used` equal
to its `limit` of `2^32 - 1`, so `budget-lsn` fires
([RB-route-ownership](RB-route-ownership.md)). A waiting host enrolls no pair for such a shard and publishes
the role `Unrecorded` for it (`standing` of the waiting host's status). It enrolls at its first role read of a
record its build writes, and publishes `Standby` at the role read that shows its enrolled pair. The gate reads
each record's stored format against the declared write range of the build it would send to the shard. It
counts a named standby ready, at an admission and when it verifies an action, only where the shard record
write range that the installed release lists for the digest in the standby host's report holds the stored
format; a digest with no listed set counts for formats 2 to 4, and for every stored format where the fresh
report of the record's owner names the same digest ([RB-handoff](RB-handoff.md) step 2 states that exception).
A completed restart beside a standby whose
reported build does not write the stored format stays unreleased and holds the gate as the unreleased restart
of the next paragraph does. That digest names the build that sealed the report, and the gate's inputs hold no
other build of the host: where the process that waits on the shard's volume runs another build, the gate
counts by the sealing build. It refuses a restart of a host that owns a
shard whose stored format lies outside the target's declared shard record write range, and of a host that
stands by for such a shard while the host's own reported build writes the stored format, at the admission, at
a retry and at the delivery, and `Gate::unwritten` names the shard (`failover/rollout/gate.rs`). A refused
admission or retry reads `incompatible`: the wave reads `Held` with `incompatible`, the host keeps its build
and its shards keep serving. A refused delivery sends no request, and the wave can read `Verifying` with no
reason until the progress bound. The gate compares the stored format as its tick's survey read it. A record
that turns to format 5, 6 or 7 behind that survey, or while a sent request is in transit, stops no restart:
step 2's hold on builds that write shard formats 5 to 7 is what excludes that write. So under that hold a
rollback to an artifact that writes shard formats 2 to 4 restarts no serving owner of a record of format 5, 6
or 7, and an owner parks under that artifact only where it starts outside the gate: behind a crash, a host
replacement or a move outside the gate. For a host's move outside the gate, the gate runs the owner checks of
the shards that host stands by for and, under a release it holds, refuses the move `incompatible` where the
host's reported build writes such a shard's stored format and the release's target does not.

A restart of the rollback that stays unreleased holds the gate. The gate reads no evidence for a restart whose
delivery it refuses or whose owner parked, so that restart stays unreleased. While it stands and is a sent one, the gate refuses
the `Start` or `Rollback` of every other release `busy` (step 2's Precondition), the repair's among them, and
past the progress bound it halts `progress-unverified`. The abandon of [RB-wave](RB-wave.md) step 7 releases
it; the proof that step needs for a live host whose owner parked: `TBD - BLOCKS EXECUTION`.

The recovery block's read range holds the root versions a build's decoders read (the same table). A build of this
revision declares reads of the root versions `0x8004` and `0x8005`. Its attach writes
the sealed root `0x8005` only on a device admitted as sealed blocks, a device of kind `nvme` or `hdd`, and the crate's SPDK driver returns a driver for a device of kind `nvme` and for an `st1` volume of kind `hdd` (PCI pair `1d0f:8061`) in every build of this revision, and for a directly attached disk of kind `hdd` (`1d0f:cd02`) in its `measure` build and its test build alone. A volume's attach, the step that writes a root, runs over a driver of kind `nvme` and over a driver of kind `hdd` on an `st1` volume in every build of this revision: `kestrike-soak` opens an instance's NVMe disk, kind `nvme` on the controller `1d0f:cd01`, and an `st1` volume, kind `hdd` on the controller `1d0f:8061`, by a rule of its own (`soaks_kind`, which `soak::policy::admitted` and the soak's attach ask), and its format seals the roots of a device whose atomic unit lies below 4,096 bytes, as the NVMe disk's does. Over a driver of kind `hdd` on a directly attached disk (`1d0f:cd02`) it runs in the `measure` build and the test build alone: the soak refuses that mapping ahead of its store, and the host gate refuses a driver of kind `nvme` or `hdd` ahead of the volume's attach (`AttachShape::admit_serving`). Every build of this revision declares writes of `0x8004` and `0x8005` (`FormatSet::current`), whatever its Cargo features, and a soak of any build of this revision can seal a root. A test build of an earlier revision built without the Cargo feature `measure` declares writes of `0x8004` alone, and so does a `measure` build from before the declared range followed that feature, so each of those two can seal a root above the range it declares
([a possible writer of the sealed root](#a-possible-writer-of-the-sealed-root) names them). The gate admits a rollback to a build of this revision from a build that
reads `0x8004` and `0x8005` and declares writes within those two, a writer of `0x8005` included. That decision
shows no attach, and the wave it installs restarts no host that owns a shard of `Instance` or `Attached` reach
among the shards the gate's observation holds:
the shard's record names no standby, so every check of that host's candidate ends in a refusal, `no-standby`
where no earlier check refuses. The owner of a single-reach shard that the gate's observation holds keeps running the other build with its `nvme` or `hdd` device attached,
and the wave can stand `Held` on it ([RB-wave](RB-wave.md) step 1's deviation). A shard the directory omits is outside that check unless a report or an
unreleased action names its volume (step 1's Deviation). A host that comes to run this build with such a device refuses it ahead of any root read, with its
roots unwritten by this build, until an artifact that serves its kind runs. The gate refuses an artifact whose declared recovery block read range leaves `0x8005` out beside a build of this revision, in both directions, since the writes this revision declares hold `0x8005`. It admits such an artifact once every reported build's writes lie inside that range and the artifact's writes inside each reported build's read range, as beside builds of an earlier revision that declare writes of `0x8004` alone, and that artifact decodes no `0x8005` root. So once a possible writer of `0x8005` has attached a device of the zone, that device may hold a `0x8005` root, and no
artifact whose declared recovery block read range leaves `0x8005` out can be shown to read
every root the zone's devices hold, whatever the comparison of two format sets reads. Step 1 excludes such an
artifact before it compares.

An earlier artifact that reads volume format 4 and names no shard reads every record of the store, and one create
can wait under it. A create of this build stores the volume's record naming the receipt's shard and then records
the volume in the receipt (`Reconciler::create_at` in `failover/reconcile.rs`); where that second write is lost,
the receipt still reads `Issued`. A create that names no shard takes a stored record only where it equals the
record it creates (`Reconciler::provision`), so under the earlier artifact each retry of that receipt refuses
`Conflict`. The provider returns the same volume for the receipt's token, so the attempt does not rise; the loop
counts the step's error, waits (`ZoneLoop::failed` and `verdict_of` in `failover/zone_loop/actuate.rs`) and
retries when its settle wait (`create_settle_us`) has passed. No record changes. The
shard's row in `status.json` stays `Replacing` with `phase` `Issued`, and the replacement waits until an artifact
of this revision or later runs the create, which takes the record as its own and records the volume. No
production build makes a `StandbyGate` on this tree (`StandbyGate::qualified` is compiled for tests alone, and
`StandbyGate::lab` under the lab cfg `kestrike_lab` alone, which no shipped binary is built with), so no
production caller reaches the create yet.

A build of this revision seals the reconciler status in schema 13 (`report::status::SCHEMA`). The status is no
family of the gate's comparison and no row of a build's format set: the reconciler seals each status whole at its
tick, no build of the fleet reads one, and its reader is the operators' evaluator, built from the status contract
of the build that seals it. That reader accepts its own schema alone and refuses a status of another by name. So
a step of the status schema stops no rollback and no wave: the gate admits one, in either direction, between this
build and a build that seals status schema 12 wherever it admits the format sets of the two, and step 1 compares
no status. Whatever status a build seals, the gate judges its report schema and its link version by
`rollout::compatible`. It refuses the build unless each of the two builds reads every report schema the other
writes. For the link it asks
one direction, by the command
([the comparison of two builds](#the-comparison-of-two-builds)). The status schema's steps, each from one number to the next from 1 up to 13, are recorded breaks, each with no reader of both sides, and their migration is the evaluator's: before the
install of a reconciler executable at the path its unit starts, the evaluator holds a reader for the schema that executable seals, built from
the status contract of its build, with the alarm catalog of that build, which pins that contract, beside its
reader for the schema the running service seals, and it keeps the
earlier reader until no reconciler process that runs seals its schema, a process started from a file that was
since replaced or removed among them, no reconciler executable that a zone's deployment can start seals it, the
installed
executable of a unit that is stopped, held after an exit or between two restarts and a retained rollback
executable among them, and the evaluator has read each status sealed in it or that status is discarded on
record, the `status.sealed` that an ended or failed run left in its state directory and a copy the collector
holds among them, on a step up of the schema and on a return to the earlier one alike
([the sealed status's schema](../../agents/reconciler.md#the-sealed-statuss-schema)). The reads of the
collector's queue and of the evaluator's acceptance: `TBD - BLOCKS EXECUTION`. The check gates the
install of an executable and holds no start. An equal schema waives no check for an executable whose service opens a deploy phase, since a gate reason appended at an unchanged schema reads in no earlier contract of that schema. A waived check covers the reader alone: it reads no alarm
catalog at an equal schema. Where the evaluator holds no reader of the schema a run seals, the service keeps
running, and `status-late` and `status-absent` fire, each at the evaluator's first evaluation past its own configured window behind the last accepted status (20 s and 60 s as shipped; `evaluate` of the reference evaluator in `failover/report/alarm_tests/mod.rs`), only for a writer and zone of which the
evaluator accepted a status ahead of the silence; both rows are tickets. At a zone's first start with no reader
the two rows stay quiet: their silence shows no reader, and the check ahead of the install is the one guard.
[RB-activation step 11](RB-activation.md#step-11-each-release-entry-lists-the-format-set-its-artifact-declares)
makes that check its own, states in its status reader entry when the check is waived and what a missing
reader does, and leaves the status row of an artifact built while the status was a family out of
its comparison of a listed set with that artifact, so the format comparison record holds that row as left out
and step 1 reads no mismatch in it.

A build of this revision reads the zone's fleet directory file in formats 2 and 3, and format 3 alone admits the
list `disks` ([the zone's local disks](../../agents/reconciler.md#the-zones-local-disks)). The file is no family
of the gate's comparison and no row of a build's format set: a person writes it and the reconciler reads it, so an
`Accepted` rollback shows nothing of it and step 1 compares no format of it. `kestrike-reconciler --version` prints
the formats an executable reads: `family=directory reads=2-3` for a build of this revision, and
`family=directory reads=2-2` for an earlier one, which refuses a file of format 3 whole, whether or not it lists a
disk. A running loop of the earlier build then prints `format 3, expected 2` at each tick, reads no shard and takes
no step. A start of it ends with status 2, and the unit is not started again (`RestartPreventExitStatus` lists 2).
So every loop of the zone runs a build that reads format 3 ahead of the first edit that writes it. A rollback of
the reconciler to a build that reads format 2 alone first writes the file in format 2 without `disks`, by
[the directory-file edit rules](README.md#editing-the-directory-file), and installs that build once the running
loop has admitted the file.

A zone that runs builds on both sides of the closed-end rule is unsupported, in either direction, while a shard
record of the zone holds a suffix that another session's suffix follows with a certified end below its recorded
end, or can come to hold one. A build with the rule reads a suffix that a later suffix of another session follows
in the record's ancestry below its certified end alone, and applies no record at or above that end at any later
start ([RB-blocker](RB-blocker.md#a-warm-load-held-on-a-unit-or-block-the-device-cannot-read)). A build without
the rule reads such a suffix over its recorded range: it applies the blocks at or above the end that read whole,
among them a deposed owner's late blocks and blocks an earlier load took for the tail, and its certification can
then record a higher end, behind which builds with the rule apply those blocks as well. No record version and no
row of a format set names the rule, so a comparison that passes shows nothing of it: a later build that lost the
rule can pass beside one that has it. A build from before the rule declares no `Family::GenerationWait`,
`Family::SuffixRun` or `Family::SuffixBound`, and the `kestrike-inspect` of a build of this revision refuses such
a set, so no comparison of that pair passes.

A read of the shard records shows that state for its own moment alone. A tenure certifies its predecessor's end
and then commits its own reservation (`checkpoint::open_suffix`), and from that write the record
holds a followed suffix. A reservation changes no format, so the hold of step 2 stops no reservation, and a
restart that the gate has delivered is not recalled. A zone therefore crosses the rule in two ways alone: with
every shard of the zone stopped from the first host's change of build to the last host's, or from shard records
in which no suffix is followed, with no reservation committed until the last host has started. This tree holds a
command for neither: each restart of a wave starts a tenure, and nothing holds a tenure's reservation. Both read
`TBD - BLOCKS EXECUTION`, and this runbook runs neither. A full stop keeps the builds apart in time and changes no
stored record. So on the way back to a build without the rule the full stop counts only where, besides, a read
behind the stop shows no shard record of the zone with a followed suffix whose certified end lies below its
recorded end: the older build reads such a suffix over its recorded range.

No production build exists at this revision: a default build compiles no constructor of the host gate, so no
build has run as an owner against a production store ([RB-activation](RB-activation.md): "On this tree no
production path reaches an owner process"). The rule therefore binds the first deploy. The first artifact that
runs as an owner or a standby in a zone carries the rule, and so do every later artifact and every retained
rollback artifact, and such a zone never stands on both sides of the rule. Step 1 holds a rollback to that by its
stop on a build without the closed-end rule, which takes a build that is not shown to carry the rule as one
without it and reads no suffix, and each later read of step 1's stops applies that stop again.

While a shard record of the zone states single reach (`Reach::Instance` or `Reach::Attached`), no build of the
zone, running or kept for a rollback, is older than the commit that brought the single-reach window rule. The rule
has two halves. An owner of a device that one host reaches refuses, ahead of every store write, to start with
a serving window above 10 s (`WINDOW_MAX_US`, module `failover::single_reach`). An owner that opens a later
generation on such a device under no label admits nothing for 20 s behind its own fencing boundary
(`GENERATION_WAIT_US`, applied by `gate_step`, module `storage::volume::fence`). The displaced owner of the earlier
generation can still run, cut off from the store, and it answers GETs until its last serving window ends: the wait
covers that window.
A build without the rule knows neither number. As the displaced owner it can run a window that outlasts its
successor's wait, and as the successor it waits for nothing. In both cases the displaced owner can answer a GET
behind its successor's first answer, with a value that the successor has replaced or invalidated since. No record
version tells the two builds apart. A build that declares `Family::GenerationWait` prints the row
`family=GenerationWait` in its format set, and that row shows the two numbers that the build declares: its write
range names the version whose ceiling bounds its serving window, and its read range the versions whose ceilings its
wait outlasts. A build with no such row is not shown to carry the rule, and the `kestrike-inspect` of a build that
declares the family refuses its printed set ([RB-activation](RB-activation.md) step 11). Where neither build of a
pair declares the family, the gate admits the pair and step 1's comparison passes it. The first shard record of
single reach therefore waits until every build of the zone carries the rule:
[RB-activation step 2](RB-activation.md#step-2-the-gone-rules-settle-time-covers-every-detach-in-flight) holds the
zone to that by row 1 of its table, and [RB-wave step 1](RB-wave.md#step-1-check-the-zone-before-the-wave) states
the road forward.

A rollback below a build that holds a warm load's unit total to the entries it restores is unsupported while a
shard record holds a history that only such a build opens. A build with that rule counts no unit for an entry
its conversion omits, one with the absent expiry pair, one whose deadline lies at or below the earliest bound of
the load's reading, less one second on a stepped scale, or one that the
coverage covers, so its tenure fills the units the omission freed, and a later load that omits the entry again
restores those fills, and the omitted entry adds no unit to that load's total
([RB-blocker](RB-blocker.md#the-cold-fallback-behind-an-unloadable-warm-load)).
A build without this rule counts the units of every entry of the final set ahead of its conversion, the entries
its conversion then omits among them. Over a history that a build with the rule opens, one whose final set, the
checkpoint rows that the suffix neither removed nor superseded together with the suffix's live inserts, holds more
units than the pool's capacity while the entries the load restores fit it,
such a build refuses `Units` with the cause `limit`. No record version tells the two builds apart. Where no
composition drops, each start of that build is refused the same way and the checkpoint stays named; where the cold
fallback runs and its conditions hold, the refusing tenure clears the checkpoint, and the fills that the record
held are lost with it.

The unit rule binds the first deploy as the closed-end rule does: no build has run as an owner against a
production store, so the first artifact that runs as an owner or a standby in a zone carries the rule, and so do
every later artifact and every retained rollback artifact. A zone that holds a build without the rule takes the
rule by a wave with no build order of its own, since a build without the rule makes and refuses such a history by
itself: a host of that zone without the rule can refuse one when it starts warm or takes over, until every build
that can start warm on a shard of the zone, the owners, the standbys and the retained rollback artifact, carries
the rule. This holds for the unit rule alone, and the closed-end rule keeps its two crossings.

The state ends for a shard at a read that shows its record naming a checkpoint of the session of the tenure the
record names: that tenure published the checkpoint over the membership it restored and its fills. It ends for the
history that checkpoint replaces and for no later one. Each later warm load that omits an entry, at a restart or
a takeover, under a build with the rule as under one without it, leaves its tenure to fill the freed units, and
where a fill stands beside the omitted entry's row in the final set the record holds such a history again until
that tenure publishes a checkpoint of its own. A read shows that state for its own moment alone, so this runbook
takes no read of it as a release: step 1 ends the procedure by its stop on the unit total, where a build of its
second list carries the rule and the earlier artifact's source revision does not, and each later read of step
1's stops applies that stop again.

A rollback below a build that orders the refusals of a warm load's conversion can drop a checkpoint that the
later build holds. A build with that order ends a load in which a kept entry carries a pair that the clock
withholds with the cause `clock`, whatever else the conversion refuses, and holds. A build without it ends the
same load with the cause of its first refused entry or piece, which can be `saved` or `limit`, and where its
composition drops and the fallback's other conditions hold, the refusing tenure clears the checkpoint. No record
version tells the two builds apart. No deployed composition drops at this revision
([RB-blocker](RB-blocker.md#the-cold-fallback-behind-an-unloadable-warm-load)), so the order binds a zone from its
first composition that drops: from then on every build that can start warm on a shard of the zone, the retained
rollback artifact among them, carries it.

An owner build whose table of audited clock daemons holds the entry stores a deadline with each fill of an AArch64
volume whose portable conversion succeeds: the conversion needs a trusted reading behind the audited daemon and can
still fail, and a fill whose conversion fails is published with no deadline. A start of such a volume with no trusted
reading holds it where the state that it loads holds an entry with a deadline, or a part that it cannot read. A cut of power
behind a fill's reply can take that fill, and its deadline with it. A volume that only builds without the entry filled
holds no deadline and opened empty.
A rollback to an owner build whose table holds no entry therefore holds each AArch64 volume whose
entries carry a deadline at its next start. The reader of that build trusts no reading on AArch64, so a warm load
that holds a present expiry pair is refused with the clock named as its cause
([RB-activation check 12.12](RB-activation.md#step-12-a-warm-restart-reads-a-trusted-clock)). The same hold stands on
a build with the entry while the writer's record cannot be made. The volume's state is kept and nothing is
deleted. Step 1 stops ahead of the send where the earlier artifact's probe reads no trusted clock on an AArch64
host. The way back is the build whose table holds the entry or, where the record alone is missing, the cause that
`crates/kestrike/clock-daemon/README.md` reads under "A record that cannot be made": a restart of the record's
unit (`systemctl restart kestrike-clock-record.service`) helps only where the record was removed behind a start
that made it. Where the daemon's own start is refused,
`systemctl status kestrike-clock.service` shows it and that unit's journal names the check that failed: correct
chronyd's configuration and restart chronyd, and the unit tries again each second.

A rollback rewinds nothing: each restart bumps `E`, and the store client's watermark refuses a lower version,
`(g, E)` or page fence (`storage/store/watermark.rs`). Attempt counters, record versions, coverage fences and
generations only rise across it. A shard record that names no checkpoint where the client adopted one is no `Checkpoint` regression when it is the cold fallback's clear ([RB-blocker](RB-blocker.md#the-cold-fallback-behind-an-unloadable-warm-load)): no checkpoint, cut 0 and no suffix, where the adopted checkpoint's capturing session is one a tenure activates (a generation below `2^32 - 1` and a nonzero even epoch `2E`) and the record's `E` is above that `E`. The client keeps the adopted checkpoint as its floor, so an older checkpoint, or the adopted one under another slot or unit count, still withdraws it. This admission is in a build whose `Watermark::check_checkpoint` asks `cleared`; no record format and no watermark format carries it. A store client of an earlier artifact that adopted a checkpoint at the record's generation reads the cleared record as a `Checkpoint` regression and withdraws. Step 1 compares the format ranges the two builds declare and reads no stored record and no watermark log, so an `Accepted` rollback does not show that the earlier artifact admits a cleared record the store holds, nor that it keeps what a log holds: before a composition that drops runs in a zone, every store client that can hold a checkpoint as adopted (owners, standbys, former owners that restart from their logs, the reconciler) and the retained rollback artifact run a build with the admission, and a rollback below that build is unsupported while a cleared record stands or a drop is unanswered. The watermark log's formats add these rules to that order. Every process that opens a watermark log, the reconciler and the soak's store among them, and the retained rollback artifact run a build that reads format 3 before one that writes it starts in the zone. A writer that first opens a log of format 2 records its marks with no presence, and its client then writes one slot under one data sync at its first read of each shard record, one write behind another and once a log: one for an owner's restart or a standby's takeover, which read their one shard, and one for each shard of the zone in the reconciler's first pass. That first open writes the format 3 file, twice the format 2 file's length, beside the file it reads, and each later open writes the log once more beside itself; an open that finds no room for that file ends with its error and the log as it stood. Once a writer has run on a host, step 1 ends the procedure for an artifact that does not read format 3: the floor of a rollback behind a build that declares writes of watermark format 3 is an artifact whose declared row for the watermark log reads format 3, and the comparison refuses the writer beside a build that reads format 2 alone in both directions (`failover::rollout::tests::gate::the_watermark_writer_is_admitted_beside_the_bridge_and_refused_beside_format_2_alone`). No log is removed, reset or replaced to start an artifact. A writer's log holds the checkpoint presence its client last observed, and a build that reads format 3 and writes format 2 strips it at its open. So a log that holds a known observation is not rolled back to a build that writes format 2 while the observation must be kept: the gate admits that rollback, since step 1 finds compatible ranges, and the stop is the operator's. Those clients and the retained artifact therefore run the writer before a composition that drops runs, and a rollback below the writer is unsupported while a cleared record stands or a drop is unanswered. The stop of [RB-activation](RB-activation.md) step 9 stays in force where the inventory of those processes is incomplete. At this revision no deployed composition drops ([RB-blocker](RB-blocker.md#the-cold-fallback-behind-an-unloadable-warm-load)).

### A possible writer of the sealed root

A possible writer of `0x8005` is a build that can have sealed a root of recovery block version `0x8005` on a
device it attached. It is any of four builds:

- a build whose declared recovery block write range holds `0x8005`;
- a `measure` build of the crate, built with the Cargo feature `measure` that the binary `kestrike-measure`
  requires, whatever write range it declares: one built before the declared range followed that feature declares `0x8004` alone;
- a test build of the crate, whatever write range it declares: one of an earlier revision built without that feature declares `0x8004` alone;
- a build from outside this repository that attaches a volume through a driver of its own whose attach facts
  state sealed blocks (`BlockWrite::Sealed`), whatever write range it declares: the volume's attach takes the
  block write that the driver's facts state.

A build of this repository attaches through the crate's own drivers alone. Outside the crate's tests and its
measurement cell the crate compiles one implementation of the trait `Disk`, the SPDK driver's `SpdkDisk`, which states sealed blocks for an `nvme` or `hdd` device alone. A build of this revision declares writes of `0x8005` in every build, so it counts under the first of the four, and its soak seals a root on an instance's NVMe disk in every build; in a build of an earlier revision those kinds attach in a `measure` build or a test build alone. So the declared range or the kind of such a build tells whether it can seal a root, and its entry in a list names no driver. The entry of a build from outside this repository names the driver it attaches through, and that build
counts as a possible writer where the driver states sealed blocks or the entry names none.

An entry whose kind reads unknown counts as a possible writer. It is an entry that was read: the stop on the
root versions applies to it, and the stop on a list that cannot be read does not. Step 1's stop on the root versions, step 2's hold on attaches and each later read of the two lists
take a writer of `0x8005` by this definition, and so do [RB-wave](RB-wave.md) step 1's stop on the root versions, its step 2's hold
and its step 6's read, step 11 of [RB-activation](RB-activation.md#step-11-each-release-entry-lists-the-format-set-its-artifact-declares) for the roots a build left on a host's devices, and the rollback summary of
[RB-blocker](RB-blocker.md#a-volume-whose-stored-format-this-build-refuses). The stop on a writer of a wide shard format reads both lists by declared writes and takes nothing from this definition. The gate's comparison reads the
declared ranges alone (`rollout::compatible`): beside an artifact that reads and writes `0x8004` alone, it
refuses the set a build of this revision declares, in both directions, and passes this family for the set that an earlier test build without the feature or an earlier `measure` build declares. A pass there shows no device
free of a `0x8005` root.

**A disk bound under a range's name.** No stored form tells a build that a volume's name means a range of a disk:
the volume record holds no base and no length. A build of an earlier revision that is bound under a range's name
plans the whole disk from byte 0 under that range's label, and only its own `volume_bytes` bounds its writes. So a
return to such a build binds no disk under a range's name: `vol-`, 14 digits, a count of 2 to 8 and an index below
the count. No shipped program binds or serves a range, and the bind of this revision refuses such a name for the
kind `nvme` ([RB-bind-volume](RB-bind-volume.md)).

### The forms of a shared page

A build can store the last bytes of several objects in one page that they share. Such an object takes three stored forms, each a version of one row of a build's declared set:

| Stored form | Row | Version |
| --- | --- | --- |
| The header of a data record, version 4. A journal block and a checkpoint unit keep header version 3. | `family=RecordHeader` | 4 |
| A checkpoint slot whose unit 0 states form 2 | `family=CheckpointUnit` | 4 |
| A journal record of kind 4 or 5, an INSERT or a REPLACE with the place of the shared page | `family=SuffixRun` | 5 |

Their reader is the build whose `family=SuffixRun` row reads 0 to 7 and writes 2 to 3: its start opens a volume that holds the forms (the next paragraph says what it serves of it), its three read ranges hold their versions, and it declares no write of them. A build of this revision reads the forms as well. It lays no new shared page and writes no journal record of kind 4 or 5, and its checkpoint keeps form 2 while an object that it holds still lies on such a page. It does not stand in for that reader: its `family=SuffixRun` row declares writes of 2 to 7, one range that ends at [the short removals](#the-short-removals), so the gate refuses it beside a build whose row reads less than 7. The writer is a later build. The gate refuses a `Start` and a `Rollback` `incompatible` where the target or a build that a fresh report names, an owner's or a standby's, writes one of the versions and the other does not read it, and it admits the reader beside a build that reads none of the three and beside the writer (`rollout::compatible`). The refusal names the host, the digest that it reports, the side that does not read and the first row that fails, in the order of the declared set. Where the rows ahead of it pass, that is `RecordHeader` for the writer beside a build that reads none of the three, and `SuffixRun` for this revision beside a build whose row reads less than 7. Behind a refused `Start` the next act is a wave of the reader over every host of the zone, and behind a refused `Rollback` a rollback to the reader.

What the reader keeps of such a volume depends on the tables of shared pages in its plan (`AttachShape::reads_tails`). An owner on `nvme` or `hdd` whose `plan` output reads `tails_lack_bytes=-` holds them in its plan, and its load takes each object of the volume. One whose `engine_bytes` has no room for them reads a number there, 0 where no figure is known. Its load ends at the first object that has bytes on a shared page, it serves nothing, and the checkpoint stands ([a plan with no room for the tables](RB-blocker.md#a-plan-with-no-room-for-the-tables-of-shared-pages)). No build of this repository writes a shared page (`AttachShape::SHARES_TAILS` is `false`), so no rollback from a writer stands today, and none is sent on this text. The release that turns the writer on states its rollback with it: the reader that it goes to by [the comparison of two builds](#the-comparison-of-two-builds), the check of each owner's and each standby's file for the tables ahead of the send, the count of hosts that go at once, and what shows that an owner serves. A comparison that passes says nothing of the tables, and `tails_lack_bytes=-` is the plan's word and no evidence of service. An owner on `ebs` holds no tables: its start leaves out each object that has bytes on a shared page, counts it at `omitted-places` in its recovery line, serves no wrong byte and takes no fill until its first checkpoint is published. The writer writes such a page on `nvme` alone.

The floor of a rollback from the writer is the reader. The reader keeps form 2 in each checkpoint that still names a shared page, and its declared set does not show it. So the gate admits a second return, from the reader to a build that reads none of the forms, while volumes of the zone still hold form 2. Step 1 ends that return while its second list holds a writer: the artifact's `family=RecordHeader` row does not read header version 4 ([the code at step 1](#the-code-at-step-1)). Behind that stop the return starts only behind a yes of every shard to [the read of a slot's version](#the-read-of-a-slots-version). The gate makes no such read: it admits the return also where a slot of form 2 stands, and that start then holds.

Where that return was made all the same, each start over a slot of form 2 holds with the cause `Later`, ahead of any write to the volume: the volume and the checkpoint that the shard record names stay as they were. The wave halts at the first such host with the reason `load-damage` ([RB-wave](RB-wave.md) step 5). No command of the gate brings that host back to the reader. A `Rollback` to the reader reads `Refused` with `busy` while the halted restart is unreleased. Behind the `Abandon` of that restart ([RB-wave](RB-wave.md) step 7) it reads `Accepted`, and the gate then stands `Verifying` with `busy` for as long as the held owner has the shard. Two ways bring the shard back:

- **Its standby.** Where the standby's host still runs the reader, as in the first color that the return restarts, the standby takes the shard over with no person. The gate then halts `takeover`, and [RB-wave](RB-wave.md) step 5 states the way on for the wave.
- **A person.** Where the return already restarted the standby's host, as it can have for a shard of a later color, the standby's start holds over the same slot and the shard stands with no owner. The act is [step B1 of RB-blocker](RB-blocker.md#step-b1-put-the-earlier-build-in-the-file-that-the-hosts-owner-units-start) with the reader as the build that it puts in the file. That step's precondition does not name `load-damage` and its third proof reads `TBD - BLOCKS EXECUTION`, so escalate to `{escalation_owner}`.

What the gate's refusal protects is the saved objects that share no page and a start that needs no person. No acknowledged INVALIDATE rests on it: a build that does not read one of the forms installs nothing from it, and each load leaves out what the fenced coverage names ([the durability guarantees](../../durability-guarantees.md)). A journal record of kind 4 or 5 behind a checkpoint of an earlier form is damage to such a build, whose cold fallback may then drop the checkpoint, and the saved objects of that volume are lost with it.

A fourth form follows the three: a journal record of kind 6, a MOVE, which gives a stored object another shared page. It is version 6 of `family=SuffixRun`. Its reader reads the three forms as well, and its writer is a later build than that reader. A build of this revision reads a MOVE and puts none on a volume, though its declared writes of 2 to 7 span version 6. A build whose `family=SuffixRun` row reads up to 5 takes a MOVE for damage, also behind a checkpoint of form 2, and its cold fallback may then drop that checkpoint. The gate refuses the writer of a MOVE and a build of this revision beside such a build, as target and as present. It admits the build whose row reads 0 to 7 and writes 2 to 3 beside each of the three.

### The short removals

Two journal records, of kinds 7 and 8, name the stored object that went by its allocation and its session in place of its whole identity. They are version 7 of `family=SuffixRun`. In a build of this revision an owner of a local NVMe drive writes them, and an owner on `ebs` or `hdd` writes the long records alone. The declared set names no kind, so the build's read range and its write range both hold version 7. A build whose `family=SuffixRun` row reads up to 6 takes a block with such a record for damage, its start refuses the saved objects with the cause `StaleWrite`, and its cold fallback may then drop the checkpoint. The gate refuses the writer of these records beside such a build, as target and as present, also in a zone with no local drive. It admits beside both the build whose row reads 0 to 7 and writes 2 to 3, so a wave of that reader stands between such a build and this revision.

The reader has read these records in cases that run in one process, over a simulated device. No run has shown a start of the reader over a local drive that the writer left behind a crash. No setting of an operator turns the writer off: a build that writes the long records alone is a build of its own.

The floor of a rollback from the writer is a build that reads version 7. Behind the return to the reader a drive can still hold the writer's blocks, and the shard record still names the writer's suffix: a start of the reader removes neither, and the reader's own published checkpoint moves the record's cut past that suffix. The gate compares builds and reads no volume, so it admits a second return, from the reader to a build that reads up to 6, also ahead of that checkpoint. Step 1 ends that return while its second list holds a writer ([the code at step 1](#the-code-at-step-1)), until each shard that an owner on `nvme` served under the writer is shown to have its cut at or above the end of the writer's last suffix, with no start under the writer since. `kestrike-record 'shard#<shard>'` prints the `cut:` line and the `suffix:` lines, but no shard record, host report or line of an owner names the build that wrote a suffix, so no read of this page shows it and the floor stays. Where every shard record of the zone reads another reach than a local drive's, [a reading](#the-reading-that-shows-a-zone-free-of-them) shows that none of them had such an owner.

#### The reading that shows a zone free of them

A zone of `ebs` and attached `hdd` volumes holds no such record, and each shard's own record shows it; a direct `hdd` reads `instance` and gets no yes. List every `shard#` key of the table to its last page, as [RB-orphan-cleanup](RB-orphan-cleanup.md) step 2 lists the table's keys: the store keeps the record of a shard that the directory omits, and that shard can return with its device. Read the record of each key with `kestrike-record 'shard#<shard>'` ([reading a store record](README.md#reading-a-store-record)) and take its `reach:` line. The answer is yes only where each of these holds:

- Every record reads `reach: shared` or `reach: attached`.
- Each build of step 1's second list that declares writes of suffix run version 7 is a product build of this revision, by its digest.
- The earlier artifact's `family=SuffixRun` row reads each version below 7 that a build of that list writes.

Then no start over a shard of the table meets one of these records. A build of this revision writes them for a device of kind `nvme` alone (`AttachShape::shortens_removals`). Its driver admits such a device by the identity table alone, whose row states the reach `instance` (`IDENTITIES`). An owner takes no shard whose record states another reach than its device's (`Plan::vet`), and each later write of a record keeps the reach. So a record that reads `shared` or `attached` never had an owner on a local drive.

The answer is no where the listing fails or stops short of its last page, where one record reads `reach: instance` or cannot be read, or where an entry of the list is a build of a later revision or of kind unknown: the stop then stands. Keep the listing and each record as printed with their times. No person's word about the zone's drives takes the place of a record. A listing is no picture of one instant, and the reading says nothing of a later attach. So a yes counts for one act alone, and only where all of this is shown: a hold on attaches by writers of version 7, as step 2 sets it, stood ahead of the listing's first page; each attach of theirs that began ahead of the hold had ended by then; and the hold still stands once the act has ended. A hold that has ended takes the yes with it, also where it ended as step 2's action states, and no text of this page or of [RB-wave](RB-wave.md) that counts such a hold as standing speaks of this reading. The acts are a send, a renewal, a `Resume`, a host's move outside the gate, and in [RB-activation](RB-activation.md) the signature of step 13 and each per-release entry. Each takes the reading anew, also where nothing changed since the last one, for the zone and for each build whose stop it lifts: the act's target, and a rollback's artifact that the plan names, by a reading of its own under a hold that covers it. The rollback itself takes the reading again. Where a term is not shown, the answer is no.

### The runs of a journal block

A journal block can hold its records in runs: a part of kind 9 whose shared fields stand once ahead of the records. It is version 8 of `family=SuffixRun`. A build of this revision is its reader: its read range holds version 8, and it declares no write of it. A build whose `family=SuffixRun` row reads up to 7 takes a block with a run for damage, its start refuses the saved objects with the cause `StaleWrite`, and its cold fallback may then drop the checkpoint. The gate refuses the writer of a run beside such a build, as target and as present. It admits its reader beside that writer, and beside a build whose row reads less than 8 where that row reads version 7, since this revision writes [the short removals](#the-short-removals). A block of runs holds more records than a block without them, so the reader's warm start charges each journal block by the least bytes a record takes in a run, and its row `family=SuffixBound` reads version 3, the bound of a log that writes runs.

Where a build that writes runs served a volume, the shard record marks the suffix whose blocks can hold them, and a record with a mark is of version 8, 9 or 10 in the row `family=ShardRecord`. A build whose row reads up to 7 refuses that record at its role read, ahead of any device command, and its process starts again: the record, the checkpoint and the journal stay as they lie. The reader keeps each mark in every record it writes, until a checkpoint passes the marked suffix, so over such a record it stores version 8, 9 or 10. Its declared writes end at version 7: they name what a build can bring into a store, and a declared write of version 8 would refuse the reader beside every build that reads up to 7.

So the gate's check of a stored record counts version 8, 9 or 10 as one that a build can store where the build's read range holds it and its write range holds the wide version of the same length, 5, 6 or 7 in that order, and where its rows `family=SuffixRun` and `family=SuffixBound` read versions 8 and 3, since it has to take the blocks that the mark stands for (`writes` in `failover/rollout/gate.rs`). By it a return from the writer of runs to its reader restarts each host, and a wave from the reader to the writer is verified beside standbys on the reader. Read the same rule where step 1 of this runbook, step 1 of [RB-wave](RB-wave.md) or step 11 of [RB-activation](RB-activation.md) holds the format of a stored record against a declared write range.

A second return, from the reader to a build that reads no mark, is accepted as a command, since the comparison of two sets reads no stored record. It then restarts no host that owns a shard with a marked record or stands by for one (`incompatible`). Ahead of that return, read each shard record by `kestrike-record` and wait for the reader's checkpoint where it is of version 8 or above. A start of such a build around the gate ends at the role read until the reader has the host again.

### The read of a slot's version

Two reads answer for one shard, in this order:

1. The shard record, by `kestrike-record 'shard#<shard>'` ([reading a store record](README.md#reading-a-store-record)). Its `checkpoint:` line names the one slot that a start reads. A record moves to a later checkpoint alone, so no start reads the volume's other slots.
2. The owner's line, on the host that the record names as owner, as the owner's user: `kestrike-owner status --config <file>`, with `<file>` the volume's configuration file. Take the last line that holds `checkpoint: slot`:

```text
line volume=<id> incarnation=<n> at_us=<t> text=kestrike-owner: run: checkpoint: slot <slot> session <session> capture <capture> units <units> version <version> published
```

An owner prints that line behind its open, where it ends `opened, none published yet`, and behind each acknowledged Publish whose session or version differs from the line before (`Duties::named_version` in `host/duties_capture.rs`). So the last line holds for every later capture of its session. `<version>` is the slot's version in the row `family=CheckpointUnit`. The word `status` is a lab build's, the one build that holds an owner; on every other build the second read is `TBD - BLOCKS EXECUTION`.

| What the two reads show | Answer | The next act |
| --- | --- | --- |
| The line ends `published`, its session is the one of the record's line, its capture is not above the record's, and the artifact's row `family=CheckpointUnit` reads its version | Yes | `{oncall}` records both lines and their time. |
| The record's line reads `checkpoint: none` | Yes: a start reads no slot | The same. |
| The line ends `opened, none published yet` | No | `{oncall}` waits for the owner's next checkpoint, which a serving owner starts at the 60 s time ceiling of its capture policy at the latest, and makes both reads again. |
| The artifact's row does not read the version | No: a saved object still names a shared page | `{oncall}` keeps the shard on the reader and makes both reads again later. The code bounds no such wait. |
| The two sessions differ, or the line's capture is above the record's | No: the reads show two checkpoints | `{oncall}` makes both reads again, on the host that the record names now. |
| No such line, `version unread`, a read that failed, or no running owner: `status` prints an `end` line of the newest start's incarnation | No: nothing shows the slot | `{oncall}` escalates to `{escalation_owner}`. An owner of the reader's build has to serve the shard and publish ahead of the next read. |

The zone's answer is yes where every shard of the current directory's shard list reads yes on one day, and none of them was started under the writer since its read. A start under the reader takes no yes back, since the reader makes no shared page. The two reads show the slot alone: step 1's stop on a record header stands beside them, since a slot of version 3 can name an object whose header has version 4 and that shares no page.

### The comparison of two builds

`rollout::compatible` (`failover/rollout/formats.rs`) compares the declared format sets of two builds, a present build and a target, family by family, and leaves out the takeover fence and the wave grade. In every compared family but `Link`, each build reads every version the other writes. In `Link` one direction passes, by the command that installs the release, and a later command of an installed release keeps it (`rolls_back`): at a `Start` the target reads every link version the present build writes, and at a `Rollback` the present build reads every link version the target writes (`Gate::start`, `Gate::host_halt` and `format_fault` in `failover/rollout/gate.rs`). A command that the gate reads in a `Rollback`'s direction stands under a second check on `Link`, which this comparison does not make: where the target does not read a link version that a reported build writes, the gate refuses the command `incompatible` while a host that reports that build owns two shards or more (`stalls`, which `Gate::start` calls for each reported build). `kestrike-inspect format-compare` answers the first check alone: for the second, read the `family=Link` line of the two printed sets and the owner that each stored shard record names. The word that `--command` takes is the direction in which the gate reads the command: where the command names the release that the gate holds installed, the word of the command that installed that release over another release or over none, `start` where a `Start` did, as the controller's record of its commands and their decisions shows it, and for every other release the command's own word, a `Rollback` of another release id that names the same target digest among them. The two files stay as they are, the host's build as PRESENT and the release's target as TARGET. Where that record does not show which command installed it, run the comparison under both words: the pair passes where both runs print `compatible`, and has no verdict otherwise. Between the builds that two hosts report, the two ends of a handoff or of a restart, `Link` passes where either build reads every link version the other writes (`ends_read`), a restart's target digest apart, which takes the direction of the command that installed the release. The reconciler reads and writes no link, and the generation wait and the suffix bound are rules between two hosts (`own`), so a comparison with a build that runs as a zone's reconciler alone leaves `Link`, `GenerationWait` and `SuffixBound` out: where a run of `format-compare` names one of the three for such a pair, that run judged none of the compared families behind it in `Family::ALL`, so read the lines of those families in the two printed sets, each read range over the other set's write range, with the three still left out. A set that is missing or unread, an exit 2 over a set read as [RB-activation](RB-activation.md) step 11 states and each other family fail the pair. A build that a zone host also reports, runs or can start is compared as a host's build: in `GenerationWait` and `SuffixBound` in both directions, and in `Link` as this section states for two hosts' builds. Between two builds on one host, the build of the agent and that of each owner's supervisor read every link version that each owner process's build writes (`link::decode`, `Shell::framed`). No command of the gate takes that direction: one run of `format-compare` answers it with the owner process's set as PRESENT, the agent's or the supervisor's as TARGET and no `--command`. Each sentence of these runbooks that asks two builds to pass this comparison takes these directions.

A pair that passes states nothing of the time of a start. An owner of the earlier build starts over the journal that the later build left, and that journal can stand further above its checkpoint than a restart of the earlier build leaves it. The start's work grows with that length and with the size of the table (the journal's region in `docs/sizing.md`). So the wave steps from host to host by the status, as [RB-wave](RB-wave.md) has it, and no hour is planned from the starts of the earlier build over its own journal.

### A client behind an owner's step back

An owner states in the READY of each session how many fragments of an upload it takes ahead of its own answer (`put_ahead`). On `ebs` and NVMe an owner whose `AttachShape::facts` holds `put_ahead` states 1, and an owner of an earlier source revision states 0. A client whose source revision lacks the change that writes this word at each session keeps the earlier word where the new session has the earlier session's number, and an owner numbers the sessions of a client from 1 at each start. So behind the restart that takes such an owner back, that client still sends ahead to an owner that takes nothing ahead:

- Each PUT of an object of up to 8,192 bytes ends `Unknown`.
- A GET of that key gets no answer until the owner ends the upload, at the client's next request or at the upload's deadline. It can end `Failed` ahead of that.
- PUTs of larger objects and GETs of other keys go on. No wrong byte is served and no acknowledged PUT is lost.

It lasts until that client opens a session of another number with the owner, or starts again. No line of the owner or of the gate names it, and [the comparison of two builds](#the-comparison-of-two-builds) reads such a pair `compatible`, since no declared set holds the number.

Ahead of the `Rollback`, compare the source revision of the build that the hosts run with the earlier artifact's, as step 1's stop on the unit total reads them. Where the first holds `put_ahead` and the second does not, each client of the zone runs a build in which `UploadCore::owner_takes` writes the word at each session, ahead of the first restart. Where one cannot, record it, and restart that client behind the restart of each owner that it uses: its first session then takes the owner's own word. A revision that cannot be read counts as such a pair and as such a client. A step forward needs neither act: such a client sends nothing ahead until a session of another number, and each PUT publishes.

The word for larger bodies, the high byte of the same count (`put_ahead_large`), adds no such pair. A client that reads the two bytes apart writes the word at each session (`UploadCore::owner_takes`). A client of an earlier source revision reads them as one count and asks only whether it is zero, for a body of one fragment.

### The code at step 1

- **Precondition:** No record of this repository collects the format set that a build's own program prints by its word `format-set`, but for the build record that `bash scripts/tool.sh build-record write` writes of the one build it makes: that record holds the set that each output of the build printed under the SHA-256 of its file, with the inspector's print for the owner's file, which prints none, and it collects no set of a host's deployed build and none of a release's list.
- **Action:** The check reads the ownership of the tick that takes the command alone: a host that gains a second shard behind it stops at that shard's restart, and the gate halts `progress-unverified`.
  An owner writes the cut and the suffix ends of its shard record, and it attaches its device before it writes them, so the second list holds each build that ran as an owner.
  `kestrike-inspect format-set`, which prints a build's declared format set, prints no line of the rule and would have to print one, as a line `closed-end-rule` read from the artifact itself: no row of a format set and no record version names the rule.
  The reconciler status is none of them: the comparison reads no status schema, as the paragraph on the status schema above states.
  The earlier artifact stores no record of that format, and an owner's first write over the record keeps its format, so no owner under the earlier artifact takes a tenure over the record: the shard serves no hit behind its owner's restart, and each rerun ends the same way.
  An owner under a build that holds this revision's limit check against a last LSN of `2^32 - 2` parks at its first record check with no write (What the code does).
  A record whose chain ends at `2^32 - 1` is stored in format 2, 3 or 4 and is no such record: it passes the earlier artifact's limit check.
  The stop on a record header, a clock contract or a suffix run version: where a build of the second list declares writes of a `family=RecordHeader`, `family=ClockContract` or `family=SuffixRun` version outside the earlier artifact's read range, the procedure ends at step 1 as it does on the stop on the root versions, since a device that the zone retains may hold a cached record, a suffix block or a root's deadlines of that version, which the artifact does not decode. The one exception is [the reading that shows a zone free of the short removals](#the-reading-that-shows-a-zone-free-of-them): where it answers yes, version 7 ends no procedure.
  The read of the `checkpoint:` lines: where a build of the second list writes a `family=CheckpointUnit` version that the earlier artifact does not read, read each shard's record with `kestrike-record 'shard#<shard>'` ([reading a store record](README.md#reading-a-store-record)).
  The record's own session is its `generation:` times 4,294,967,296 plus twice its `attempts:`, and a `checkpoint:` line that names another session shows a slot that an earlier tenure wrote, whose version no record states: that shard's restart can start the artifact over a slot of a version it does not read, which it reads as a stale write, as the paragraph on the floor above states, with the shard's warm set lost where its cold fallback drops the checkpoint and the start held where a condition of that fallback fails or the artifact knows the version as a later one ([RB-wave](RB-wave.md#the-code-at-step-1)).
  Wait for the owner's next checkpoint, which a serving owner starts at the 60 s time ceiling of its capture policy at
  the latest, once it is ready; where the owner's captures never publish, go on, and record the shard and that its
  restart may open cold or hold.
  A line that names the record's own session shows a slot of the version that the running owner process's build writes. Where that build is not shown, or writes a version outside the artifact's read range, the shard's restart meets the start over an unread version that this paragraph states, and no wait changes it: record the shard as one that may open cold or hold, or restart its owner first on a build that reads that version and writes one that the artifact reads, and wait for its next checkpoint.
  The read ends no rollback: it bars no return from a bad build.
  The gate compares the builds at the two ends of one exit by their declared ranges and holds no restart over a stored form: no record names the version of a checkpoint slot or the build of the process that loaded it.
  `compatible` reads the generation wait as it reads a stored form, since a displaced owner on a single-reach device and its successor are two hosts: the wait that a build's new generation keeps covers the longest serving window that the other build starts an owner with, in both directions.
  `compatible` reads the suffix run as a stored form: a build that writes journal runs is refused beside one that reads single blocks, which takes a torn run for damage and clears the checkpoint. A build that writes run form 2, whose blocks name their write command, is refused as well beside a build that reads run forms 0 to 1: that build reads a block at a distance above 0 from its command's first block as damage and refuses the load. Over a journal of runs on a rotating disk that build so refuses the load, or it reads the tail that the writer's own build reads: where a torn command is the first above the replay's start, no block at a distance above 0 stands below the first hole, and that build reads no content behind a tail. Where the device lost a block behind its acknowledged write and a block of a later command stands whole behind it, which the row DURABLE of `docs/storage-assumptions.md` excludes, that build reads the tail there and the writer's build refuses the load; the gate's refusal keeps that build off such a volume.
  The rows of [a shared page's forms](#the-forms-of-a-shared-page) read as stored forms too: toward an artifact that reads none of them, a build of the second list that declares writes of record header version 4 ends the procedure at the stop on a record header.
  A printed set with no line `family=SuffixRun` is refused at its read, as a set with any family missing is, so toward an artifact that prints none there is no crossing: a zone starts at a build that prints the line.
  The suffix bound is a row between two host builds (`Family::SuffixBound`): a build writes the version of the most that its log records above a settled cut, 1 for the payload of 1,027 delta blocks, 2 for every delta block of the region and 3 for every delta block of it where a block can hold runs, and reads each version whose suffix its warm start charges in full. A build of this revision reads versions 1 to 3 and writes version 2.
  An earlier artifact that reads version 1 alone would start warm over a suffix of a build that writes version 2 with the records of 1,027 blocks charged and hold the rest uncharged, so the comparison fails with that family and the gate refuses the `Rollback` `incompatible`; this tree holds no command that opens such a volume cold under the earlier artifact, so each host stays on its present build and the way on is a roll-forward.
  Where the zone's hosts run two builds, the line `family=SuffixBound` of that pair reads as the generation wait's line does, since a host of one build can take over a volume that a host of the other wrote; for an earlier artifact whose printed set holds the generation wait's row and no such line, [RB-activation](RB-activation.md) step 11 states the line to append.
  Every host that owns a volume or stands by for it states the same `engine_bytes`, and under an artifact from before the key none of them states one.
  The warm load's guard holds a bit for each object slot and each payload unit, in words of 64, and an owner whose plan refuses its guard exits 2 ahead of the device. A volume of exactly 2 TiB that a build of this revision laid out is refused so from a `keys_max` of 17,044 on and at one of 16,984 to 17,031, which a sum with no rounding passes.
  The format sets hold no key of an owner's configuration. A build's loader refuses a file that holds a key it does not know (`ConfigError::Unknown`), so an earlier artifact that reads no `engine_bytes` refuses each owner's file that holds the key, and that owner starts no tenure under it.
  The key `owners` stands under the same rule: an earlier artifact that reads no `owners` refuses each owner's file that holds the key, and a file without the key names one owner. Where the file states one owner, the line is taken out ahead of the host's restart, as the line `engine_bytes` is. Where it states more, each of its owners serves a range of the disk, and the return ends for that disk, as it does for a disk bound under a range's name. The rule is one for every key: each key that the target build lacks comes out of each owner's file before that build starts. The key `clock` is such a key for each artifact from before it, an artifact that reads `engine_bytes` among them. Where the line read `clock=segment`, a lab owner under the earlier artifact reads the fixture, which is a change of its clock over a kept volume: that volume is wiped and a `reset` is run ahead of that owner's next start ([RB-activation](RB-activation.md) names the two acts ahead of its step 1).
  `kestrike-inspect plan` with no `--engine-bytes` plans under the 268,435,456 bytes of an absent key, and with `--kind nvme` or `--kind hdd` under the bytes of the tables of shared tail pages beside them. Where it exits 1, the file without the key has no plan, and a start on it ends with status 2, which neither the supervisor nor the unit starts again, under the build that serves now as well.
  An earlier artifact that enters no processor in the host's table of owner budgets places each owner's memory on NUMA node 0, where a host of more than one node must hold the arena's hugepages for that owner's start ([RB-activation](RB-activation.md), step 9).
  Each of the two files is a set that a program of the build compared printed by its own word `format-set`, which [RB-activation](RB-activation.md) step 11 names for each program with its start.
  The comparison's status binds the result to no digest.
  Where the write failed part way, standard output holds the first part of a set.
  The owner's program answers the word in a lab build alone (`kestrike-owner format-set`), and an artifact built before the word has none.
  The gate restarts a host and changes no owner file, so a host restarted with its file unchanged ends its start as a fault at the vetting of the volume record.
  A volume that a build of this revision lays out new holds, above its `keys_max` and 64 entries, a slot for each 16 of them up to 7,016, and a start of this revision plans either layout by the volume's record. An artifact from before those slots starts over a record that holds them under the `keys_max` that its refusal names, the record's `entries` less 64. In runs of another session on simulated parts the earlier artifact under that value opened the new volume warm, and this revision then opened it warm again, on `ebs`, `nvme` and `hdd`, in 72 starts of 72. The refusal names such a value where the record's delta region stands at a limit that artifact admits: on `nvme` and `hdd` at 4,096 keys, where 8 cells of 8 planned the record under 4,356, and from 16,384 keys on, and on `ebs` from 4,096 keys on. At the other counts of 58 keys or more the record's region follows its keys and no `keys_max` of that artifact plans the record; no cell ran there.
  The plans' delta regions, which the stop on a volume's entries reads: a plan of this revision lays out four delta blocks a key, at least 256, and at most 16,384, 65,536 or 262,144 by the volume's kind, its keys, its stated rates and its bytes (`AttachShape::new_delta_region`): never under 65,536 on `nvme` and `hdd`, and 262,144 on a volume of 64 GiB or more alone. An artifact from before the commit `cc3880686c` lays out at most 16,384 on every kind, and an earlier artifact whose plan lays out at most 1,024 has a region equal to a later one through 128 entries alone.
  The layouts of this revision and of an artifact from before `cc3880686c` are equal on every `ebs` volume of 16,387 delta blocks or fewer and on each `nvme` and `hdd` volume of 4,096 keys or fewer. An artifact that plans no region of 65,536 blocks on `ebs`, or none of 262,144 on any kind, ends its start over a volume of that region refused, ahead of every write, and a return to it takes a new volume, which starts cold. An artifact of the commit `57913167b1`, or of a later commit that holds it, starts over each of the three regions by the volume's record, also where its `kestrike-inspect plan` prints another region for a new volume, so step 1 compares no `units` for it. In runs of another session on simulated parts such an artifact opened a volume of 262,147 delta blocks that this revision had laid out, with 103,871 of them above the checkpoint, and read each acknowledged version. Over an `nvme` or `hdd` volume of 4,097 keys or more that a build of this revision laid out, no `keys_max` of that artifact's plan lays out the volume record: the record's `entries` fix the key count, and at that count the artifact's plan holds fewer `units`.
  That artifact's start over such a volume ends as a fault at its vetting of the volume record (`Plan::vet`), ahead of every write, and each later start of it ends the same way. Its line opens `the volume record holds another layout than the plan's:`, gives both layouts, and says that no `keys_max` plans the recorded layout and how many blocks the record's delta region holds. The volume, its record and its checkpoint stay as they were, and a build of this revision opens the volume warm.
  The way forward needs no step: a start of this revision plans by its volume's record (`Plan::recorded`) and admits a region of 16,384 blocks on every kind, so a volume that the earlier artifact laid out keeps its layout for its life.
  No family of the format set states the delta region's length, so the comparison reads no such difference by that name. So neither the gate nor a `format-compare` tells of one return: a zone that went back to an artifact that holds `57913167b1`, and goes from there to one that does not. Each volume of 262,144 blocks stays behind there, and step 1's compare of `units` is the read that says so. The two builds part in the family `Frame`, whose version 5 came with the same commit, and the gate refuses a `Rollback` between them `incompatible` by that family. An owner that is started on the earlier artifact outside the gate meets the fault: a volume of the kind `nvme` or `hdd` binds at single reach, so the owner is its own host's and no standby is in it.
  Runs of another session over the two builds, on simulated devices, stores and clocks, one run a cell. At 4,096 keys of 32,768 bytes both builds laid out 16,808 units, and each served the other's volume. At 4,097 keys the later build laid out 16,812, and the earlier build's start refused in 8 starts of 8 on `hdd` and in 8 of 8 on the NVMe device, with the device's bytes the same ahead of and behind each start; in the fleet's harness a restart that refused at the vetting step made 2 store requests and no device command. The later build then opened the volume as its own restart does, in 10 cells of 10. Both builds' `kestrike-inspect format-compare` refused the pair in 8 calls of 8, with `incompatible refusal=PresentReads(Frame)`.
  In those runs the zone showed the fault by its silence alone. The host's health bit stayed true and its other shard stayed with it, the zone's loop read the shard protected with no blocker and took no step for it, `producer-missing` fired on the host and `shard-silent` on the zone, and the page `shard-unserved` fired once, on the tick that counted 1,090 s. No row and no status named the cause: the owner's line on its host is the one text that does.
  A volume record in which a standby's pair states its limits is stored in format 5 and stays in it under every write that keeps the pair, and the gate's comparison refuses an artifact that reads volume formats 2 to 4 only while a reported build declares writes of format 5 (`rollout::compatible`).
  A standby that a build of this revision starts on an `ebs` volume states its limits, as it enrolls or in its first view period over a pair that is already enrolled, so the first such standby of a volume moves its record to format 5.
  An agent on the earlier artifact whose build does not read the link version of a process still on the later build refuses each status of that process and nominates no process whose statuses it refuses, so each shard whose standby runs in such a process has no takeover until the agent reads that process's statuses again; an agent whose build seals report schema 12 or later counts each refused status in `other_version_statuses`, and the row `statuses-other-version` of [RB-route-deploy](RB-route-deploy.md) fires on a rise of that count. The lab build's supervisor alone hands its count of refused statuses to the agent's turn (`Sealer::turn`), and no production build runs a supervisor, so in a deployment the count does not rise and the row does not fire: `producer-missing` alone shows such a process.
- **Deviation:** The wave restarts no host that owns a shard of `Instance` or `Attached` reach and can stand `Held` on it, so such a host keeps running its build with the device attached (What the code does).
  The rollback changes no record of it.

### The code at step 2

- **Precondition:** A gate that shows `halted` answers each `Rollback` under a new order `Refused` with `rebuilding` until it has completed one tick behind a rebuild that succeeded (`Gate::start_head`).
  A tick grades the gate's actions ahead of its commands and admits behind them (`Gate::tick`), so a `Rollback` finds a restart released on the tick that reads its basic evidence, and the next host's restart unreleased on the tick behind it.
  The count reads zero ahead of `Done` while nothing unreleased stands, as where the next restart waits for the canary's full evidence or for a host's spacing.
  The decision of a `Rollback` reads no hold (`Gate::start`).
  A restart's first copy leaves on a later tick than its admission (LOGGED-FIRST in `failover/zone_loop/deploy.rs`), so a hold first read on the tick behind the admission withholds that copy, and the count stays above zero for as long as the hold stands.
  A `Rollback`, or a `Start`, that installs another release id ends each restart of which the gate attempted no copy (`Gate::start`): it holds no host from then on, and no copy of it leaves later.
  A restart of which the gate attempted a copy, or that it took from a log or a record at a rebuild, is a sent one here: it stands, and until it reads verified or is abandoned the gate answers `busy` and ends no restart, one with no copy attempted included. So the count need not reach zero for an install: the answer can change each time the count falls.
  The hold comes first because it stops the admissions: with no hold and a host cap above one, a sent restart can stand on every tick, and the gate can answer `busy` for the rest of the color.
- **Target proof:** A shorter margin can read `Refused` with `authorization`, which the deviation below corrects.
  A restart that an install ended keeps its row until the shard's record leaves the tenure that the restart named (`Gate::shed`). The restart's identity holds its release id, its host and that tenure, and the gate proposes no restart whose identity a row holds (`Gate::candidates`). So an artifact that returns under the id of its earlier installation finds that shard's host with no restart to take while the tenure stands: the wave reads `Verifying` with nothing unreleased, and no renewal ends it (`a_restart_that_a_rollback_ended_leaves_the_log_and_no_later_gate_delivers_it` in `failover/rollout_tests/unsent.rs`). A new release id names other identities. A renewal installs nothing anew and keeps the installed id.
- **Action:** While the installed wave's authorization stands and the wave reads neither `Halted` nor `Done`, each deploy phase can admit the wave's next restart or a resumed restart's retry and deliver a restart's request (`Gate::advance`, `Gate::deliverable` in `failover/rollout/gate.rs`), and a delivered request can restart its host onto the earlier artifact whose check failed or whose stop holds.
  A phase that admits nothing can still deliver: it sends the first copy or a resend of a restart that an earlier phase admitted.
  The gate's commands hold no halt and no suspension (`Command`), and a halt latches from the gate's inputs alone (`Gate::latch`).
  A build of this revision declares writes of shard record formats 5, 6 and 7, so an earlier artifact built at this revision meets that condition where a reconciler build of the zone, or a reconciler executable its deployment can start, declares shard record writes that end below 7.
- **Deviation:** The gate of a phase reopened over a latched halt answers both the same way, as the gate it replaces would (`Gate::start_head`): the halt and the installed release stay.
  A wave that was installed before the command admits nothing while the bound stands.
  A restart of the rollback whose owner ended by itself ahead of the copy ends once that owner serves again, and the gate proposes the shard anew at its new tenure (`outrun`; [RB-wave](RB-wave.md#what-the-code-does)). Until then it holds its host's place, and an owner that never serves again brings it to the halt at the progress bound.
  A rollback from a build whose owners end within about 10 s of their open does not end by the gate alone: the gate restarts an owner only on a tick whose fresh report shows it serving. There the earlier build goes on every host first, and the `Rollback` behind it ([RB-blocker](RB-blocker.md#an-owner-that-ended-by-a-fault-or-a-signal), item 6).

### An owner that is out

**A shard that a root of its volume holds goes by these rules, and no sentence below them says otherwise.**

1. Which shard: its owner's entry reads `entries.phase` parked, `entries.ended` `refused` and `entries.metadata` `stale-session`, or a firing of `store-went-back` for it stands that nobody has closed. An entry that cannot be read counts as one, and the question names it as unread. An owner with no entry in a fresh report of its host is not one by that alone. Where no page came, the question carries the shard, its two hosts and the last report of its owner's host.
2. Which target: one without the check that holds it. The alarm catalog of the commit that the target was built from then has no row `store-went-back`, and a catalog that cannot be read counts as such. A target with the check needs none of this.
3. What lets that target go out: the recorded permission of `{escalation_owner}`, asked with [that section](RB-store-degraded.md#a-start-that-its-volumes-root-holds), for each such shard and for this target by its digest, with every condition that it names met. It covers each send and each rename of that return, unless it names fewer. It lifts no other check of this page. A no, an acknowledgment, silence, an `Accepted` and a later report without the entry are none.
4. What waits for it: every send to that target, a renewal and a `Resume` among them, and every rename that puts that target's owner file onto a host that such a shard's record names, as owner or as standby: now, at its turn and by a move outside the gate.
5. Where such a shard first shows behind the send: set the operator's zone hold by [RB-zone-hold](RB-zone-hold.md) step 1, ask behind it, and keep the hold until the permission stands or the stop of rule 6 has ended the wave, whatever else would clear it. Where that target's owner file already lies on one of that shard's two hosts, the question says so and asks whether the file of the build with the check goes back there: an owner that starts there by itself opens past the root, and no zone hold stops that. The rename back starts and stops nothing.
6. Where the answer is no, or none has come by the hold's review (`{zone_hold_review}`, [RB-zone-hold](RB-zone-hold.md) step 2): nothing goes out, and what was sent ends under that hold by the stop of step 2, [RB-emergency-stop](RB-emergency-stop.md). So silence ends the wave and permits nothing.
7. Such a shard comes back by no act of this page, neither by its cause's page nor by step B1, and it names no color of the order.

A build that is bad for the whole zone can weigh more than one shard, so a permission is a fair answer.

The return waits beside an owner that is out and then goes on. Take a host that runs another build than the rollback's target, and stands by for a shard whose owner serves nothing. The gate refuses that host `owner-not-serving` until the owner has read so for `{wave_progress_us}`, counted over the ticks that hear the owner from the first tick of the gate that read it out, ahead of the `Rollback` or behind it. That is the time in which the standby can take the shard over. Meanwhile the wave reads `Held` with `owner-not-serving`, and it begins no host that runs the target already. `{wave_hold_alarm_us}` can lie below that bound: `wave-held` can then rise while the count runs, and it asks for no act ahead of the bound. Behind that bound the gate takes the hosts off the build one behind another under `{wave_hosts}`. An owner that was out ahead of a host's admission keeps that restart from no release and holds the wave for no other host (`WayBack` in `failover/rollout/gate/way_back.rs`). For the length of that one restart the shard has no standby that could take it over.

The owner itself comes back by its cause's page ([RB-shard-unserved](RB-shard-unserved.md)), and the tick that reads it serving admits its standby's host by the ordinary rule and ends the count. Where the standby takes the shard over first, the gate halts `takeover` as in every wave.

The gate reads a host's build from the digest in its report, and that digest is the agent's (`BuildIdentity::running`): no report names the build of an owner or a standby process. So a host goes back in this order: the earlier artifact's files; the gate's admission of the host's first restart; then the host's agent, at any time behind that admission and inside `{wave_progress_us}` of the restart's copy. From that admission on the release counts the host as one that leaves the build, whatever its report names (`WayBack::leaves`), so an agent that moves ahead of the copy withholds nothing, and the host's further shards keep the rules of this section. The owner program's file of the earlier build does not wait for that turn: put it on every host that reports the build once step 2's command reads `Accepted`, by the rename of [step B1](RB-blocker.md#step-b1-put-the-earlier-build-in-the-file-that-the-hosts-owner-units-start), and leave each agent's file to its own host's admission. Two conditions of that step's third proof stand ahead of the rename on each host. No shard whose record names the host, as owner or as standby, is on the accepted park list: the gate leaves that owner on its build, and the file would park it at its next end. The hold of step 2's action on the records' formats is shown to stand. Where either is not shown, the file goes onto the host at its turn. The rules at the head of this section stand ahead of the rename as a third condition. An owner that is out and starts again by itself then starts on the earlier build, and the gate restarts it once more in its turn. One agent does not wait either: that of a host that reports the build and on which no owner serves. Send it back at once, on each read that shows such a host, but where the `Link` row asks for the agent behind the host's last owner process. The gate admits no restart there, so the agent has no admission to wait for, and the host's report can be what keeps its neighbours' owners out. In two simulated zones of 24 hosts and 96 shards with hosts of both colors on the build, at a host cap of 1, the two acts returned every host and every shard in the forward order alone, behind one `Resume`, in 277 to 290 ticks of 10 s for the 211 of a sound return, whether a host kept its neighbours' owners out by its report or by its owner processes, and the wave stood `Held` with `moved` at its end (below). In a third, at a host cap of 3 behind a forward wave that halted with two restarts unreleased, they returned every host and every shard as well, and the wave stood `Held` with `moved` at its end (below). In zones of one color neither act moved a tick or a halt. The simulated hosts hold no waiting process, so no run says what becomes of a waiting process of the build on a host whose agent went back. A host whose agent moved ahead of the admission reads as returned while its processes still run the build, and beside an owner that stays out the gate refuses it `owner-not-serving` or `no-standby` on every tick (`a_start_and_a_host_on_the_target_keep_the_refusal_past_the_bound` in `failover/rollout_tests/way_back.rs`). A host whose agent does not follow keeps its restart unreleased, and the gate halts `progress-unverified`. The way out is the agent on the build that the host's owner runs, and behind a halt one `Resume`: in simulated zones each such return then read `Done`. Where the `Link` row asks for the agent behind the host's last owner process ([the comparison of two builds](#the-comparison-of-two-builds)), a host of one shard alone can hold both orders, and over a host of two shards or more the gate refuses that `Rollback`.

A build can take owners out on three hosts or more. An owner that is out makes its own host state its `health` unhealthy, each shard whose standby is that host then reads `StandbyUnhealthy`, and a standby that itself counts three such hosts nominates no owner on such a report (`SELF_SUSPECT` in `host/agent.rs`); it can still nominate a silent one, and each takeover waits for the mark of a fence on the owner. Those are the standbys of the hosts that run the build. Under a `Rollback` the gate takes such a standby for one where its own wait entry stands in a fresh report and its attach is enrolled (`WayBack::eases`): for the first restart of a host that runs the build and stands by for an owner that has been out for `{wave_progress_us}`, and from that admission on for each shard of the host. Ahead of the bound the wave can read `Held` with `no-standby`. A `Start`, a host on the target, a record that names no standby, a standby that still enrolls or whose host has no recovery slot, and a host that states its own `health` unhealthy keep each refusal.

Expect three things of such a return. First, one color order alone works: the color of the hosts that run the build first, as the next paragraph names it. In the zone loop's fixture, 24 hosts with four shards each and 12 to 36 of 96 shards out, that order returned every host and every shard, and the other order returned none and stood `Held` with `owner-not-serving`. It took 208 to 282 ticks of 10 s where the `Rollback` followed the halt at once, and 174 to 231 where it came 60 ticks or more behind it, since the gate first waits until the owners have been out for `{wave_progress_us}`. Second, a halt `takeover`, two at most: as the hosts return, fewer than three hosts read unhealthy, and the standbys take some of the shards over. Take [the serving check](README.md#the-serving-check) of each shard whose owner changed. Where each passes, send one `Resume` for each halt ([RB-wave](RB-wave.md) step 6). Where one does not within `{recovery_wait}`, send none and open [RB-blocker at step 1](RB-blocker.md#step-1-find-the-blocked-shard) for that shard. At a host cap above 1 the wave can then stand `Held` with `moved` and every host off the build: the takeover moved a shard of the wave onto a host whose restart was done, and no restart of the release covers that shard. Take the same check of each shard, and where each passes send a `Rollback` of a new release id. Name in it alone the colors that hold an owner for which the controller's record shows no restart of this release ([RB-wave](RB-wave.md) step 4). In the fixture that was the one color that had gained the shards: the release read `Done` with 56 of 96 owners restarted, and one that named both colors in the same order read `Done` with all 96. Third, the gate restarts owners that serve and that no healthy standby covers: while such an owner restarts, its shard is out, and it stays out where the owner does not come back. Such a restart keeps its place under `{wave_hosts}`, so no more owners than that can fail to come back, and past `{wave_progress_us}` the gate halts `progress-unverified`. Record ahead of the `Rollback` which shards are out. Behind that halt an owner that did not come back is the one of a shard that is out and stands outside that record, where the `owner:` line of its record names a host of the rollback's color whose report names the target. Take step 5 of [RB-wave](RB-wave.md#step-5-a-halted-wave) for each. In the fixture one restarted owner in ten that did not come back left 6 to 21 shards out, 1 to 3 of them shards that served ahead of the `Rollback`, and where no owner of the first host came back the gate made one restart. The fixture's health bit, fault and takeover are a model's: no host agent ran, and no device.

What keeps a build from going so far is the operator's zone hold behind a release's first restart ([RB-zone-hold](RB-zone-hold.md)), which bounds it to one host where the fault shows while the hold stands. Where the gate still refuses a host of the build in this state, escalate to `{escalation_owner}` with the hosts and the shards: the act is by hand ([an owner that no rollback restarts](RB-blocker.md#an-owner-that-no-rollback-restarts)).

The way back stops as well at a host that owns a shard whose stored record no host can complete on, a shard record that names a checkpoint the layout of its active volume's record cannot hold or a `page_cap` below the empty coverage page (`restart::record_fits`): the gate refuses that host's restart `no-standby` under a `Rollback` as under a `Start`, since the returning owner would park on that record and no standby could take the shard, the host stays on the build it runs, and a person's rewrite of that shard record ([RB-blocker](RB-blocker.md#a-record-that-no-host-can-complete-on)) is the one way out.

Choose the color order by the owners that are out. A wave restarts hosts of its own color alone, and no owner that is out, so the gate takes the host beside such an owner off the build only in that host's own color. Leave out each shard that goes by the rules at the head of this section. For each other shard whose owner is out, read the `standby:` line of its record ([reading a store record](README.md#reading-a-store-record)), that host's color in `{directory_file}` and the digest in its report. Name first in the rollback's color order the color of the hosts that report the build and stand by for such an owner. With the other color first the wave can return every owner of its color that serves and then read `Held` with `owner-not-serving` for good, with the shard out of service, since the color of the host that keeps the owner out waits for that color's `Done`.

A rollback that stands so takes one more release: a `Rollback` of a new release id with the other color first, by step 2 ([its case](../../../crates/kestrike/src/failover/rollout_tests/way_back.rs)). Behind its install the gate restarts such a standby's host in its turn, ahead of each host on the target, where the owner has been out for `{wave_progress_us}`. A new id carries no evidence of the old one, so the release restarts every host again. In simulated zones of 24 hosts whose thirteenth restart took out an owner of the first color, the forward order stood `Held` for good, and the other order returned every host and every shard in 49 to 70 ticks of 10 s.

Where hosts of both colors keep owners out, count in each color the hosts that report the build, stand by for an owner that is out and whose own owners all serve, since the gate restarts no host that states itself unhealthy, and one owner that is out makes its host state so. Name the color with more of them first. A shard that goes by those rules counts for neither color. Behind each `Held` with `owner-not-serving`, `host-unhealthy` or `owner-in-flight` count again, and where the other color holds such a host, send the next `Rollback` of a new id with that color first: in one simulated zone with eight such hosts in one color and two in the other, the first order left two shards out and the second rollback returned both. Where neither color holds one, no order returns the shards that are left, and they are the last paragraph's of this section. Expect that with several shards a host: in three simulated zones of 24 hosts and 96 shards with 15 to 18 hosts of both colors on the build, no order of two rollbacks returned the zone, and 7 to 16 hosts stayed on it, while each host kept the build's owner file and agent up to its turn. Where an owner that is out asks for one color and a roll past its time for the other ([below](#an-owner-whose-roll-stands-past-its-time)), take the color that the owner that is out asks for: its shard is out of service, and the rolling owner serves. No run played that pair.

Three readings keep the ordinary rule past the bound. A withdrawal label halts the rollback `withdrawal`, since a label asks for a person. An owner whose entry requests a flip (`entries.flip`), or a shard whose row reads `Replacing`, keeps its standby's host on the build. An owner that goes out behind a host's admission counts against that restart as in a rollout: the restart stays unreleased, and past `{wave_progress_us}` the gate halts `progress-unverified`.

A gate that takes the record of the one it replaces, behind a reopen or in a successor, goes on where that gate stood. The record holds the hosts that the release counts as leaving the build, the owners that were out ahead of each restart and how long each of them has been out. Beside an abandoned restart whose owner stays out it restarts no further host at a full host cap until it has itself heard that owner out for `{wave_progress_us}` (below). A gate rebuilt from its log alone knows none of these. It counts each pair of a restart that it took from the log, one whose owner was out ahead of it included, and its count of that owner starts with its own first tick. The log names each restart of the release up to the last color's `Done`, one that had read its evidence included ([the controller's rules](../../agents/deploy-controller.md)), and the gate takes each of them for unreleased. Beside owners that stay out it so restarts no further host, also where no restart was in flight at the loss: it reads `Held` with `owner-not-serving` or `no-standby`, or `Halted` with `progress-unverified` on a restart from the log. No `Resume` leads on there, since the hosts of those owners state themselves unhealthy for as long as the build keeps the owners out. The way on is a `Rollback` of another release id in the same color order, once no sent restart stands unreleased (step 2): the gate refuses it `busy` ahead of that. In 48 simulated losses that release freed the zone in 47. Where the log holds an abandoned restart whose owner stays out, bring that owner back on its own host first (the paragraph below): without it the new release left 4 to 5 of 24 simulated hosts on the build and up to 17 of 96 shards out. The `Abandon` that ends such a restart asks for a proof ([RB-wave](RB-wave.md) step 7), and in 32 of the 48 none stood, since the owner still served at the tenure that the restart was to end. There the person waits for the end of the wave's authorization first ([RB-emergency-stop](RB-emergency-stop.md) step 2). The new release's wave takes the rest of the hosts off the build, and it reads `Done` once the owners beside the hosts that returned earlier serve, since it restarts each of those hosts again by the ordinary rule. Where one host's agent moved and its owner's restart never left, give that host its agent back on the build that the owner runs ahead of that `Rollback`: the new release else reads the host as returned.

A restart of the halted wave whose owner never came back does not stop the return. Behind its `Abandon` it takes no place in the flight of the `Rollback`'s wave once the gate has heard that owner out for `{wave_progress_us}` ([RB-wave](RB-wave.md), OUTLIVED), on at most `{wave_hosts}` hosts at once. So the gate restarts the other hosts of the build, the ones that the owner's shards are paired with among them, and on some ticks both hosts of such a pair are out. The owner's own host stays on the build: the gate admits nothing there. Behind the last of the others the wave reads `Held` with `owner-not-serving`, and `gate.abandoned` names each such host. In simulated zones of 24 hosts one was left at a cap of 1, and three at a cap of 3. Bring that owner back on its own host by [step B1](RB-blocker.md#step-b1-put-the-earlier-build-in-the-file-that-the-hosts-owner-units-start), ahead of the `Abandon` where the halted wave shows such an owner, since the step's reads are then that `Abandon`'s proof. An owner that hangs in its start does not take the file by itself, since its supervisor waits on it. Three such restarts keep their place, and there the owner's own host comes first: one whose shard's record names no standby, one whose host's report still shows the exit in progress, and one that a gate which lost its record took from the log. With as many of them as the host cap the wave restarts nobody and the hold alarm runs. It reads `Verifying` with `host-cap` or `busy`, and `Held` with `owner-not-serving` for the exit in progress: at a cap of 1 one owner that hung in its exit left 12 of 24 simulated hosts on the build.

Where hosts of two colors run a build that takes out the owners its hosts stand by for, the first host back can lose its own owner to its standby's host, which still runs the build. The rollback then halts `progress-unverified` at every host cap, and the act is by hand ([an owner that no rollback restarts](RB-blocker.md#an-owner-that-no-rollback-restarts)).

### An owner whose roll stands past its time

An owner can serve with `entries.roll_active` true at one `entries.tenure` for longer than the longest roll of the host's plan (`ROLL_US`) and one report period. Under a wave that a `Rollback` installed, such a roll in a fresh report makes the owner's host neither `busy` nor a place under `{wave_hosts}`, and the gate restarts that owner in its turn (`Gate::outlasted`). Under a `Start` it does both. The gate counts the time from its own first tick that reads the roll. For the restart it counts anew behind a report that leaves the owner out, since the owner can have resumed inside that gap and begun another roll, and it asks once a report first read past the time shows the roll still (`Gate::overran`).

Name first in the rollback's color order the color whose hosts show such a roll. The pair rule reads that host in flight and refuses the restart of the host that stands by for its owner (`room`), so with the other color first the wave can wait `owner-in-flight` or `standby-in-flight` for good. A person reads the roll in two reports of the host, `entries.roll_active` beside `entries.tenure` ([RB-wave](RB-wave.md#step-3-watch-the-wave) step 3).

Two owners stay on the build ([an owner that no rollback restarts](RB-blocker.md#an-owner-that-no-rollback-restarts)). The first refuses the request, as an owner that is really held up in its roll does, and the rollback halts `progress-unverified` on it. The second belongs to a pair whose two hosts both show such a roll, as where the build stands in both colors, and no color order frees it. For either leave the wave halted or held and escalate to `{escalation_owner}` with the host, the shard and its reports. No act by hand is open: Proof 3 of step B1 of that page reads `TBD - BLOCKS EXECUTION`, and nobody goes around it.

The exception reads rolls alone. A `Rollback` that the format comparison refuses `digest` or `incompatible` stays refused ([the comparison of two builds](#the-comparison-of-two-builds)), and a `Start` of a fix frees no such owner.

### The code at step 3

- **Action:** A `HostMove` that the gate accepts ahead of that `Done`, as one decided on the tick of the `Rollback` or on the tick a host finishes, takes one place in the flight, and where that place was the last one the wave's next restart waits `host-cap` until a place is free again, as the move's `HostMoved` frees its host's.
  The flag shows ownership alone, and a repeated `HostMove` answers `Accepted` ahead of every check, so neither shows that the owners the host stands by for can lose it: the list's `refusal` is the gate's reading, on its latest tick, of the checks a first `HostMove` runs for them ([RB-wave](RB-wave.md), What the code does).
  Behind a `Resume` that it decides `Accepted` the wave goes on under the authorization the gate holds, with no new `Rollback`.

### Step 1: Compare the format sets

Beside this step: [what the code does](#the-code-at-step-1).

- **Effect:** READ-ONLY
- **Precondition:** the rollback release and the format comparison record from
  [RB-activation step 11](RB-activation.md#step-11-each-release-entry-lists-the-format-set-its-artifact-declares)
  for this release id, target digest and whole format list; the digests the zone's hosts report; the list of the
  builds whose reconciler has run against `{store_table}`, each with its declared format set; and the list of
  the builds that have attached a device of the zone, each with its declared format set and its kind: a product
  build, a `measure` build or a test build of the crate, a build from outside this repository with the driver it attaches through, or kind unknown. An entry whose kind reads unknown was read: the stop on the root versions applies to it, and the stop on a list that cannot be read does not. The record that holds
  either list: `TBD - BLOCKS EXECUTION` (no production command prints a build's kind, and the gate keeps
  no record of the builds that ran).
- **Target proof:** the artifact digest and the zone and color.
- **Action:** first read the format comparison record and the release descriptor: `TBD - BLOCKS EXECUTION`.
  If either read is incomplete or unavailable, if the record does not match the release id, target digest and
  whole format list entry by entry, or if the record does not show that every listed set matched its artifact
  in every format family, stop with the current artifact in place and send no `Rollback`.
  That stop, and each stop of this step behind it, ends with the current artifact in place only where no wave of this rollback's release is installed and no `Rollback` or `Start` of that release sent earlier waits with no decision read. With such a wave or such a command, the stop is step 2's end: the stop of the zone's dispatch by [RB-emergency-stop](RB-emergency-stop.md) step 1, the escalation and the block with its one exit.
  Where the earlier artifact's `Link` row reads no version that a reported build's `Link` row writes, the gate's format check passes that family for a `Rollback` where that build reads every link version the earlier artifact writes (`rollout::compatible`): on each host the agent restarts onto the earlier artifact behind that host's last owner process, the reverse of [RB-wave](RB-wave.md) step 1's order for a wave, and until it has restarted the host's report names the later digest and the gate verifies none of that host's restarts, since a restart verifies on the digest that its host's report names. A host holds one unreleased action, so that unverified restart holds back the restart of the host's next shard: the gate refuses such a `Rollback` with `incompatible` while a host that reports such a build owns two shards or more (`stalls` in `failover/rollout/gate.rs`), and the procedure ends as at a family that fails (Deviation). For this family the comparison tool takes `--command rollback`.
  Then read the two lists of the precondition. Where either list cannot be read, the procedure ends
  here with the current artifact in place: a list that was not read shows no build's writes. Where a build of the
  first list declares writes of
  volume format 4 and volume format 4 lies outside the volume read range the earlier artifact's set declares, as
  it does for a set that reads volume formats 2 to 3, the artifact cannot read the volume
  records that build named a shard on: the procedure ends here with the current artifact in place, as it does for a
  family that fails the comparison, whatever the comparison below and the gate would read. Where a build of the
  first list declares writes of shard record format 4 and shard record format 4 lies outside the shard record
  read range the earlier artifact's set declares, as it does for a set that reads shard formats 2 to 3, the
  store may retain a format-4 shard record that build wrote, also where the build no longer reports, and the
  artifact refuses that record: the procedure ends here the same way. Where a build of the first list declares
  writes of a receipt format, 2, 3 or 4, that lies outside the receipt read range the earlier artifact's set
  declares, as format 2 does for a set that reads receipt format 1 alone and format 3 for a set that reads
  receipt formats 1 to 2, the store may retain a marked receipt that build wrote, and the artifact refuses that
  receipt: the procedure ends here the same way. The first list's stop holds on each of the five formats. Its
  stop on a receipt format holds as well on the receipt read range that the set of each reconciler of the zone
  declares, whatever the earlier artifact reads, since that reconciler's loop reads the receipts: the build of
  this zone's reconciler service and each reconciler executable its deployment can start. Where that range of
  one of them cannot be read, the procedure ends here the same way. The read of those sets is the one that
  [RB-activation step 11](RB-activation.md#step-11-each-release-entry-lists-the-format-set-its-artifact-declares)
  marks blocking. Read
  too the shard record of every shard row
  ([reading a store record](README.md#reading-a-store-record)) and note each record's format: where a record's
  format, as decoded from its bytes, lies outside the shard record read range the earlier artifact's set
  declares, as format 4 does for a set that reads shard formats 2 to 3, the procedure ends here as it
  does on the first list's stop, whichever builds that list shows, since a rewrite keeps a single-reach shard
  record in format 4 under a build that declares writes of formats 2 to 3. The stop on the root versions: where a build of the
  second list is a possible writer of recovery block version `0x8005` ([a possible writer of the sealed root](#a-possible-writer-of-the-sealed-root)), an entry whose kind reads unknown
  among them, and `0x8005` lies outside the recovery block read
  range the earlier artifact's set declares, as it does for a set that reads `0x8004` alone, a device the zone
  retains may hold a `0x8005` root that build wrote, which the artifact does not decode: the procedure ends here
  the same way.
  Two more checks stand under [the code at step 1](#the-code-at-step-1): the stop on a header, clock contract or
  suffix run version, and the read of each shard record's `checkpoint:` line.
  The stop on a writer of a wide shard format reads both lists: where a build of either list declares
  writes of shard record format 5, 6 or 7 and the shard record read range the earlier artifact's set declares
  ends below 7, as it does for a set that reads shard formats 2 to 4,
  the store may come to hold a shard record of format 5, 6 or 7 that build wrote, and the artifact serves no
  shard over that record: the procedure ends here the same way, also where no stored shard record reads format
  5, 6 or 7 at this step. The floor of the
  rollback is an artifact whose declared row for the shard record reads
  up to 7.
  The stop on the unit total, which no version shows: a build that counts a warm load's units over the entries it
  restores can leave a shard record that an artifact without that rule refuses at each start
  ([What the code does](#what-the-code-does)). The rule came with the commit `9e2579bfaa`. Where a build of the
  second list carries the rule and the earlier artifact's source revision does not, the procedure ends here the
  same way: no declared set names the rule, and
  no read of this step shows that every shard's checkpoint has ended that state. A source revision that is unread,
  the artifact's or a listed build's, ends the procedure too.
  Where a volume record prints `format: 5` in `kestrike-record` and the earlier artifact's set reads volume formats 2 to 4, the procedure ends here the same way, whichever builds report.
  The stop on the index's chain depth, which no format shows: where a volume record of the zone holds more than
  14,336 entries and the earlier artifact is not shown to plan two overflow links for its index, the procedure
  ends here the same way ([What the code does](#what-the-code-does)).
  Read each volume record of the zone with `kestrike-record 'volume#<volume id>'`: the count is `entries` in its
  `layout:` line. A build of commit `14276dce6e`, or of a later commit that holds it, plans two links.
  The owner file's `keys_max` changes with the build, on each host just ahead of its restart: an earlier artifact
  whose plan lays out two entries a key vets a volume record against twice its `keys_max`, where a build of this
  revision vets it against its `keys_max` and 64
  ([RB-activation step 3](RB-activation.md#step-3-every-host-runs-on-storage-with-no-sequence-arena)).
  Over a volume that a build of this revision laid out, the earlier
  artifact's key is half of the record's `entries`, a record with an odd count of entries, or with more than 128,
  has no such key, and that artifact's maintenance evicts down to its key
  ([the code at step 1](#the-code-at-step-1)). Under an artifact from before `57913167b1`, `units` of the record's `layout:`
  line equal those of its `kestrike-inspect plan` over the owner file's values, or the
  procedure ends for that volume. Where no `keys_max` of the earlier artifact's plan
  lays out a zone's volume record, the procedure ends here: the volume is replaced first and starts cold. An earlier artifact refuses an owner file with a key it lacks (`engine_bytes`, commit `0e6cccb429`, or `clock`), so the line is taken out on each host that owns the volume or stands by for it, ahead of that host's restart, as `keys_max` is changed, and `clock=segment` with a wipe and a `reset`. A volume of more keys than the absent key's budget admits has no plan under that artifact, its `kestrike-inspect plan`, on the three sizing values, exits 1 for it, and the procedure ends here for the whole color: the wave restarts every owner of the color whose shard is of shared reach, and this step has no way to leave one volume out.
  The stop on the warm load's guard, which no format shows ([the code at step 1](#the-code-at-step-1)): an earlier artifact of the commit `fe6101e9db`, or of a later commit that holds it and does not hold the commit `872ec90201`, holds the guard to 67,108,864 bytes and refuses an owner file whose volume passes it. The two counts are read from the volume record that this step has read for the chain's depth and from the owner file. The object slots are `entries` of the record's `layout:` line; `slots` on that line is the count of checkpoint slots and is not the count meant. The payload units are the owner file's `volume_bytes` over 4,096, less `units` of that line: the count meant is the units behind the layout's prefix and not the volume's bytes or its units. Round each of the two counts up to a multiple of 64. Where the two rounded counts sum to more than 536,870,912, the artifact refuses the volume, and the procedure ends here. The check without arithmetic, for an artifact of the commit `0007f3cafe` or a later one that holds it: run the earlier artifact's own `kestrike-inspect plan --volume-bytes <n> --keys-max <n> --object-bytes <n>` over each owner's values under that artifact, with `--engine-bytes <n>` where the file states it, and `--kind <kind>` on `nvme` or `hdd`; where `plan` lacks that flag, the two counts decide. Exit 0 with the plan's figures passes that volume, exit 1 with the plan's refusal ends the procedure here, and every other status or output is no verdict and ends it too. `volume_bytes` is not lowered for it: a load over the smaller payload can drop the checkpoint. One refused volume ends the rollback for the whole color, as at the absent key's budget above.
  Where a listed build's declared format set cannot be read, the procedure ends here the same way: a set that
  was not read shows none of that build's writes. The stop on a list that cannot be read holds whatever the
  earlier artifact's set declares, also for an artifact that reads volume format 4, receipt formats up to 4, shard record formats up to 7
  and the sealed root version: a listed build can still end the procedure on the receipt read range of a
  reconciler of the zone, and an unknown fact blocks
  ([the rules every runbook follows](README.md#rules-every-runbook-follows)), and this step's Evidence holds
  both lists.
  The stop on a build without the closed-end rule: where the earlier artifact, a build of either list or a digest
  that a fresh host of the zone reports is not shown to carry the rule that What the code does states for a
  followed suffix, the procedure ends here the same way, with no `Rollback` sent and no host moved outside the
  gate. A build that is not shown to carry the rule counts as one without it. The read that shows it
  finds the rule in the source of the build's commit. The rule stands whole from the commit `66a48c888c`. The commit says where the rule came
  in and shows it for no build: a later revision can have taken the rule out, and a build can come from a tree with
  changes that no commit holds. The showing is about the exact build, whose digest is bound to sources that hold
  the rule; the read that binds the two is the one that
  [RB-activation](RB-activation.md) step 11 states. This stop reads the builds and no shard record, so it holds whatever suffix a record holds
  at the read. Each later read of this step's stops, ahead of a send, a renewal, a `Resume` and a host's move
  outside the gate, applies this stop again.
  The stop on a build without the single-reach window rule, while a stored shard record of the zone, by the listing
  below, prints `reach: instance` or `reach: attached` or cannot be read: where the earlier artifact, or a build that
  a host of the zone runs or can start, is not shown to carry the rule that What the code does states for such a
  shard, the procedure ends here the same way, with no `Rollback` sent and no host moved outside the gate. The
  deployment evidence of [RB-activation](RB-activation.md) step 11 names those builds, on a host with a stale report
  or none as well: a host that is cut off can still run the displaced owner. A build that is not shown to carry the
  rule, and one that cannot be read, counts as one without it. The read that shows it: `TBD - BLOCKS EXECUTION`. Both
  halves of the rule came in with the commit `b30788b80f`. The commit shows them for no build, for the two reasons
  that the stop above gives, and the showing is about the exact build here as well, whose digest is bound to sources
  that hold both. `kestrike-inspect format-set` prints one line of this rule from a build that declares
  `Family::GenerationWait`: the row `family=GenerationWait` shows the two numbers that the build declares (What the
  code does), and a build whose printed set holds no such row is not shown to carry the rule. Each later read of this
  step's stops applies this stop again, beside the one above.
  Then read `status.json` ([reading the reconciler status](README.md#reading-the-reconciler-status)) and the shard record of every shard row ([reading a store record](README.md#reading-a-store-record)). Then read the stored shard records: list every `shard#` key of `{store_table}` to its last page, as
  [RB-orphan-cleanup](RB-orphan-cleanup.md) step 2 lists the table's keys, read each record the listing
  names ([reading a store record](README.md#reading-a-store-record)), the record of a shard that the
  directory or `status.json` omits among them, and note each record's format. A listing that fails or stops
  short of its last page counts as a record that cannot be read. A shard of the directory with no stored
  record is no unread record where a strongly consistent read shows no item under its key and the standby
  census holds no slot for the shard: record that absence. For such a shard, a missing record under a census slot and a census that cannot be read count as a record that cannot be read. A shard's census slot is the `slot:` line of `kestrike-record 'standbys#<zone>'` ([reading a store record](README.md#reading-a-store-record)) whose `shard` is the shard's number, and a census that cannot be read or decoded counts as one that cannot be read. A census whose read prints `no item` holds no slot: the reconciler reads an absent census as empty.
  The stop on a retained shard record's format: compare the `format:` line of every record the listing names,
  the record of a shard that the directory or `status.json` omits among them, with the two shard record ranges
  the earlier artifact's set declares. Where a record's format lies outside the declared read range, as format 4
  does for a set that reads shard formats 2 to 3 and as formats 5 to 7 do for a set that reads 2 to 4, the artifact
  does not decode that record: the procedure ends here the same way. Where a record's format lies inside the
  declared read range and outside the declared write range, as formats 5 to 7 do for a set that reads shard
  formats 2 to 7 and writes 2 to 4, the artifact cannot rewrite that record: put the shard on the park list
  below, and the procedure ends here the same way unless `{approver}` has accepted, on record, a park list that
  holds that shard. A decode by `kestrike-record` is no pass of either comparison. This stop reads the stored record and
  neither list nor any report, so it holds also where the build that wrote the record no longer reports. Each
  later read of this step's stops, ahead of a send, a renewal, a `Resume` and a host's move outside the gate,
  applies this stop again and reads the acceptance again: a shard that the accepted list does not hold ends the
  pending act until `{approver}` accepts a list that holds it. Where
  a shard record or its format cannot be read, the procedure ends here the same way: a record that was not read
  shows no format. `kestrike-record 'shard#<shard>'` prints a stored shard record's format in its `format:` line
  ([reading a store record](README.md#reading-a-store-record)), and a record it refuses shows no format. The stop on the clock: where a host of the zone that runs an owner process runs on AArch64, run on each such host the probe built from the earlier artifact's revision, `kestrike-inspect clock-probe`, with a bound, as [RB-activation check 12.2](RB-activation.md#step-12-a-warm-restart-reads-a-trusted-clock) states its run and takes a read's result from it. The earlier artifact's reader trusts a reading there only behind a daemon executable whose digest its own table of audited executables holds. Where read 3 of a run does not pass as check 12.2 passes it, or does not end in `writer=admitted`, or a run cannot be made, the earlier artifact would hold, at its next start, each volume of that host whose entries carry a deadline, with the clock named as its cause: the procedure ends here the same way. The way on is an artifact whose table holds the running daemon's digest. Where the probe of the present build reads no trusted clock there either, the daemon or its record is what is missing, and `crates/kestrike/clock-daemon/README.md` reads which. Where no stop above applies, check that the format comparison record holds a verified set for every digest a
  fresh host of the zone reports. If a digest has no verified set, record the digest, stop with the current
  artifact in place, send no `Rollback` and move no host outside the gate. Apply this stop also when a late
  report is checked in this step's Deviation. A missing set is a failed proof, so the GD-13 exception for a
  demonstrated incompatibility does not apply. Then compare the earlier artifact's set with the set of every
  digest a fresh host of the zone reports,
  family by family, as [the comparison of two builds](#the-comparison-of-two-builds) states it for this command, with each
  present build as the present build and the earlier artifact as the target (`rollout::compatible`; `Family` in
  `failover/rollout/formats.rs`: shard record, volume record, coverage page, census, receipt, host record,
  activation, record header, recovery block, checkpoint unit, watermark, assignment, frame, clock contract, mappings, link, report,
  request, heartbeat, probe, attachment era, takeover fence, wave grade, generation wait, suffix run, suffix bound). `compatible` reads neither the takeover fence nor the wave grade, the rules that the zone's loop keeps toward a host: the gate's own comparison holds them. Where the zone's hosts run or can start two builds or more, on a host with a stale report or none as well, read each pair of them too, since the comparisons with one artifact show nothing of a pair: the one line `family=GenerationWait` in the printed set of each build, where the read range of each of a pair holds the version that the other writes. That reading takes no order of the two builds and no command word. Where a read range of any pair leaves the other's version out, or one set of a pair prints such a line and the other none, the procedure ends here the same way, with no `Rollback` sent and no host moved outside the gate. Toward an earlier artifact whose printed set holds no such row there is no crossing from a build whose set holds one: that set states no ceiling and no wait, and [RB-activation](RB-activation.md) step 11 appends no row for it. Ahead of a `Rollback` to a build that reads mappings format 4 alone, make [RB-wave step 9](RB-wave.md#the-code-at-step-9)'s read. The comparison tool: `kestrike-inspect format-compare --present PRESENT --target TARGET --command rollback`, or `--command start` for an installed release that a `Start` installed ([the comparison of two builds](#the-comparison-of-two-builds)), over the printed set of a present build as the file PRESENT and the earlier artifact's as the file TARGET (RB-activation step 11 states the command, the printed form, the exit statuses and the copy that stands for a set it appends a line to): exit 0 with the one line `compatible` passes the pair for a `Rollback` by that comparison, and says nothing of the takeover fence or the wave grade; exit 1 with the one line `incompatible refusal=PresentReads(FAMILY)` or `incompatible refusal=TargetReads(FAMILY)` names the first family that fails and the side that cannot read; every other status or output, exit 2 and a version answer among them, is no verdict, and the pair counts as a set that cannot be read and as no demonstrated incompatibility. Ahead of the stop read the line on standard error: where it names an argument, a path, a text that does not end in a line feed, the write of the answer or a family that the inspector's build alone holds or alone lacks, correct the command line or print the set again from its build, and run the comparison once more, with the `kestrike-inspect` of one of the two builds: one further run for each set at most, and no other line is changed by hand. With a wave of this rollback's release installed, stop the zone's dispatch first ([RB-emergency-stop](RB-emergency-stop.md) step 1). Where no run gives a verdict, the procedure ends here with the current artifact in place, no `Rollback` sent and no host moved outside the gate: escalate to `{escalation_owner}` with each run's line. This step uses the earlier artifact's declared set and the reported
  digests' sets from the format comparison record, which shows the comparison of each listed set with its artifact. The gate compares the earlier artifact's listed set with the listed set of each build that a fresh report names, compares no two reported builds with each other at a `Rollback`, and compares the earlier artifact's set with its own build in seven rows (`own_build` in `failover/rollout/gate.rs`: its build reads the artifact's shard record, volume record, report, coverage page and attachment era, and the artifact reads its build's shard record, volume record, request and takeover fence), and reads no artifact; it compares the wave grade at a `Start`, and at a `Rollback` that names an installed release which a `Start` installed. Where the earlier artifact passes that comparison, the zone's reconciler stays on the later build through the rollback: the gate admits a `Rollback` whose target keeps an earlier takeover fence than its own build and compares no wave grade at a `Rollback` of another release than the installed one, and a reconciler put back to the earlier build ahead of the zone's hosts marks and grades by that build's rules beside hosts that require the later ones. The link is a second ground since link version 11: the direction in which the gate's format check reads the link at a `Rollback`, and its refusal of a `Rollback` over a host that owns two shards or more and reports a build whose link version the artifact does not read (`stalls`), are rules of the build that runs the gate, so a reconciler put back to an earlier build can accept a `Rollback` that this build refuses, and the wave then halts `progress-unverified` at the first such host. Where the reconciler is put back as well, it goes back last, behind the last host of the zone: the other order stands hosts of the later build beside a loop of the earlier one, which [RB-wave](RB-wave.md) step 1 describes. Across a step of the `Link` row one host's agent goes back behind its last owner process, as this step states; otherwise behind the gate's admission of its first restart ([An owner that is out](#an-owner-that-is-out)). Where this step is entered on a return
  from step 2 with a wave of this rollback installed, each end it gives is taken by step 2's end, whose rule
  for that wave applies first.
  The park over a wide shard record: where the earlier artifact's set declares reads of shard record formats up
  to 7, record each shard whose stored record reads a format of 5, 6 or 7 that lies outside the shard record
  write range that set declares, as format 6 does for a set that writes shard formats 2 to 5, from the listing
  and the reads above. The gate
  restarts no host that owns a recorded shard, and no host that stands by for one while that host's reported
  build writes the shard's stored format: the wave reads `Held` with `incompatible` at that host, the host
  keeps its present build and the shard keeps serving. The rollback ends in part on that host: record the
  host, the shard and its stored format, and escalate to `{escalation_owner}`. An owner of a recorded shard
  that starts under the earlier artifact outside the gate, behind a crash, a host replacement or a move
  outside the gate, parks. The reconciler under the earlier artifact plans no step for a recorded shard, and a
  waiting host under it publishes `Unrecorded` for the shard, so the shard gains no standby under the earlier
  artifact. The gate judges each restart by the stored format its tick's survey read, and step 2's hold is
  what keeps a record from turning wide behind that survey (What the code does). The list names the shards
  that cannot serve under the earlier artifact and does not show that a
  shard left off it serves: a declared row states formats and no last LSN. Where the list holds a shard, send
  no `Rollback` until `{approver}` has accepted the list on record; with no such acceptance the procedure ends
  here with the current artifact in place. The acceptance covers the shards the accepted list names and no
  other. Ahead of each send, each renewal, each `Resume` and each move of a host outside the gate, `{oncall}`
  reads the stored shard records again, makes the list again and compares it with the accepted one; where the
  new list holds a shard the accepted one lacks, `{oncall}` withholds that act until `{approver}` has accepted
  the new list on record. The park's repair is an artifact whose declared shard record write range holds the
  stored format of each listed shard, and the act that starts a parked owner under it is
  `TBD - BLOCKS EXECUTION`: escalate to `{escalation_owner}` with the list. Ahead of the send hold each arena's
  hugepages at that artifact's count ([Sizing](../../sizing.md)), on node 0 where it enters no processor in the table.
- **Expected invariant:** the earlier artifact passes
  [the comparison of two builds](#the-comparison-of-two-builds) for a `Rollback` against every reported digest, it reads volume format 4 and shard
  record format 4, each where a build that declares writes of it has run against
  the store, its declared row for the shard record reads up to 7 where a build that declares writes of shard record format 5, 6 or 7 has run against the store, it and each reconciler of the zone read each of receipt formats 2, 3 and 4 where a build that declares writes of that format has run against the store, it reads the format of every shard record the zone stores, its declared shard record write range holds the format of every stored shard record whose shard the accepted park list does not name, it reads recovery block version `0x8005` where a possible writer of it has
  attached a device of the zone, and it reads the format of every retained shard record. The earlier artifact,
  each build of either list and each digest a fresh host reports is shown to carry the closed-end rule.
  While a stored shard record states single reach, the earlier artifact and each build that a host of the zone runs
  or can start is shown to carry the single-reach window rule. Each pair of the builds that hosts of the zone run or can start passes the Action's reading of `family=GenerationWait`.
  Read 3 of its probe passes as check 12.2 passes it and ends in `writer=admitted` on each AArch64 host of the
  zone that runs an owner process.
  Each volume of the zone plans under the earlier artifact: where that artifact holds the warm load's guard to 67,108,864 bytes, the volume record's `entries` and the volume's payload units, each rounded up to a multiple of 64, sum to at most 536,870,912.
- **Timeout:** none.
- **Deviation:** a host of the zone has no fresh report, so its digest is not compared here: the gate holds the wave
  `stale` while a zone host's build is unknown (`rebuilding` while a host of the zone has sent no report). Once
  that host's report shows its build, the gate halts `digest` for a build whose format set the release lacks, and
  `incompatible` for a build that fails
  `rollout::compatible` against the target (`Gate::advance`, `Gate::halt_input`), so no restart is admitted on the missing comparison. Where no host of
  the color owns a shard the gate gives no `stale` hold: the wave reads `Done` ahead of it (`Gate::advance`). Where
  that color is also the last of the release's color order the gate gives no halt either: it latches none for a
  finished wave with no unreleased action (`Gate::latch`), so a later report of a build whose format set the
  release lacks, or of one that fails `rollout::compatible`, halts nothing. The gate restarts no host there and
  has compared nothing for the host with no fresh report: wait for that host's fresh report and compare its set by
  this step before the controller moves a host of the color outside the gate. Stop without moving the host if
  the format comparison record lacks a verified set for that fresh digest. Step 3 bounds that wait and records the move it withholds past the bound. Move it only behind step 3's read
  of both lists and of the shard records under the hold, and behind its record and deployment checks. A family fails the comparison: the procedure
  ends here with the current artifact in place. The gate refuses that artifact `incompatible` where the tick that takes the command reads,
  from a fresh report, a digest whose entry in the release fails the comparison against the target's entry: its
  refusal follows the release's entries. It makes that check for every command that reaches its install checks,
  ahead of `busy`, `store`, `order` and `inventory`. Two commands read `Accepted` ahead of it and change nothing: a copy of the highest command that the gate decided, where that command read `Accepted`, which reads so ahead of every check (`Gate::ordered`), and a rollback of an earlier color of the installed release under a current authorization (`Gate::start`); the gate of a phase reopened over a latched halt holds the installed release and the highest order of the gate it replaces and answers both the same way (`Gate::start_head`). An `Accepted` there shows no compatibility and no install.
  The format comparison record shows that those entries equal the
  sets the builds declare. A wave in flight goes on past that end: stop it by
  [RB-emergency-stop](RB-emergency-stop.md) where it must not go on. With a wave of this rollback's release installed, or a `Rollback` or a `Start` of that release sent earlier with no decision read, each stop of this step that would end with the current artifact in place is step 2's end, as the Action's first stop states. A partial end of this field keeps its record and its escalation and calls for no dispatch stop.
  The one exception is [the rehearsal](#rehearsal-game-day-gd-13), which goes on to step 2 to observe that
  refusal, behind the rehearsal's three showings.
  An earlier artifact whose declared read range holds recovery block version `0x8005` passes the stop on the root
  versions whatever kinds it attaches, and the stop on a writer of a wide shard format by its shard record read range alone; the comparison of that family must still pass in both directions. Where it serves no `nvme` or `hdd` device, as a build of this revision outside the crate's test build and its `measure` build, record each such device a build of the second list attached, with its host; the read that lists those
  devices: `TBD - BLOCKS EXECUTION`. A device that comes under the earlier artifact is refused under it ahead of any root read, with
  its roots unwritten by that artifact, and serves again only under an artifact that serves its kind.
  A color whose wave stands `Held` on a host that owns a shard of `Instance` or `Attached` reach does not read
  done, so the rollback ends there in part: the hosts the wave restarted run the earlier artifact, that host runs
  its own build, and a send for a later color is refused `order` (step 2's deviation).
  Whenever the gate evaluates the candidate of a host that owns a shard of `Instance` or `Attached` reach, the
  check ends in a refusal, `no-standby` where no earlier check of the candidate refuses (`Gate::check`), and no
  input of the wave clears that refusal ([RB-wave](RB-wave.md) step 1's
  Deviation): record the host and the shard row and escalate to `{escalation_owner}` before the send, whatever
  reason the gate reports. The gate makes that check on the shards its observation holds: a shard the directory
  omits is outside it, unless a report or an unreleased action names its volume (the residual of
  [RB-wave](RB-wave.md), What the code does). So read the owner and the reach on the stored shard records
  ([reading a store record](README.md#reading-a-store-record)) ahead of the send, and escalate the same way a
  host that owns a shard of `Instance` or `Attached` reach of which `status.json` lists no row, and send no
  `Rollback` for that host's color until `{escalation_owner}` answers.
  An earlier artifact that reads volume format 4 and names no shard clears only the first list's volume-format
  stop. The stop on a receipt format, the stop on the root versions, the stop on a writer of a wide shard format and the comparison still apply. Where a shard's row of
  `status.json` reads `Replacing` with `phase` `Issued`, or whose receipt reads `Issued` and unheld at a later
  generation than its record behind a row in another state (`replacement#<shard>`: an active volume that reads
  available hides it, `resumes` in `failover/zone_loop/plan.rs`), record the row: a create of the present build can have
  stored that volume's record naming the shard with its receipt still `Issued`, and the earlier artifact's create
  refuses that record on every retry (What the code does). Where a
  recorded row stays `Replacing` at `Issued` under the earlier artifact, that create is one cause, beside creates
  that keep failing or return an unknown outcome, and `status.json` does not tell them apart: its row prints no
  volume at `Issued`. Such a create goes on only under an artifact of this revision or later: roll forward.
- **Retry or reconcile:** where the step ended on a list, a listed build's format set, the receipt read
  range of a reconciler of the zone, a shard record or a record's format that could not be read, read it again once it can be read and take the Action again from its
  start; where it ended on a comparison that gave no verdict, run that comparison once more as the Action states; every other end of this step has no retry.
- **Rollback or roll-forward:** roll forward to a newer compatible artifact instead, by [RB-wave](RB-wave.md),
  whose step 1 reads the same two lists and shard records: where this step ended on a list, a listed build's
  format set, a shard record or a record's format that it could not read,
  that wave ends at its step 1 as well until the read can be made. Those reads take in no receipt read range of
  a reconciler: on an unread one the deployment check of that wave's step 2 withholds the `Start`. Where this step ended
  on the single-reach window rule and the build without it is one that a host of the zone runs or can start, that wave
  ends at its step 1 as well: escalate to `{escalation_owner}` with the build and the host.
- **Evidence:** the two lists of the precondition with each build's declared format set, the kind of each build
  of the second list, the driver of a build from outside this repository, or that the kind reads unknown, the listing of the
  stored shard records, each record's format as read, each absence confirmed and each record whose format
  could not be read, the receipt read range that the set of each reconciler of the zone declares or that it
  could not be read, the source revision of the earlier artifact and of each build of the second list or that it
  is unread, each run of the earlier artifact's probe on an AArch64 host with its exit status, or the signal that ended it, and the lines it printed, the comparison where the
  step made it, with the command line of each `format-compare` run, which holds the command word and the file given as PRESENT, its exit status, its line and the `executable-sha256=` line of each of its two files, each shard row that read `Replacing` at `Issued`, and each `nvme` or `hdd` device the deviation
  records. Keep the format comparison record with the release id, target digest and whole format list,
  or record why it did not pass the check. If a fresh digest has no verified set, keep that digest. Keep the
  list of the shards that the park over a wide shard record names, each with its stored format, and
  `{approver}`'s acceptance of it with the list it names. Keep, for the earlier artifact, each build of either
  list and each fresh digest, the showing that it carries the closed-end rule, or record that none was made.
  While a stored shard record states single reach, keep the showing for the single-reach window rule the same way,
  for each build that its stop reads. Keep, for each volume of the zone, the `layout:` line of its record and the
  `volume_bytes` of each owner file with the two rounded counts and their sum, or the exit status and the lines of
  each run of the earlier artifact's `kestrike-inspect plan`.

### Step 2: Submit the rollback

Beside this step: [the controller's rules](../../agents/deploy-controller.md#step-2-of-rb-rollback-submit-the-rollback) and [what the code does](#the-code-at-step-2).

- **Effect:** REVERSIBLE, HIGH-BLAST-RADIUS, TWO-PERSON-REQUIRED
- **Precondition:** step 1 and the Action's pre-send checks of the format comparison record, current deployment and two
  history lists for each send; for a later color, [RB-wave](RB-wave.md)'s two reads of each shard record that the
  color ahead of it restarted (its Verification row); `{approver}` agrees; RB-wave's rule on `{wave_hosts}` and the
  unhealthy hosts holds, or the send goes out under a zone hold that a document shows read; the
  controller's authorization for this release.
  No send goes out while [the rules on a held shard](#an-owner-that-is-out) keep this target back.
  The gate refuses the rollback `busy` while a sent
  restart of another release or a handoff stands unreleased. `gate.unreleased`
  in `status.json`, from format 11 on, counts the gate's unreleased actions and `gate.transfers` the handoffs
  among them ([reading the reconciler status](README.md#reading-the-reconciler-status)): at zero beside
  `gate.rebuilt` true the gate that published the document holds none, under a latched halt too, and beside
  `gate.rebuilt` false a zero is unread. A count above zero names no restart and no release: the gate's action list does,
  and its readback stays blocked ([RB-wave](RB-wave.md) Required access). Under a wave of another release that still admits restarts the count can read no zero ahead of `Done` ([the code at step 2](#the-code-at-step-2)). For a return decided under such a wave, set the operator's zone hold by [RB-zone-hold](RB-zone-hold.md) step 1 first, ahead of step 1's comparison. From the decision on, send no `Start` of the release that the return leaves. Behind the other checks, send the `Rollback` under the hold, behind a document that reads `holds.operator` and `gate.rebuilt` true, whatever its `gate.state` and `gate.unreleased`; on `busy` nothing ended: send again under a new order whenever `gate.unreleased` falls. Clear the hold by RB-zone-hold step 1 only behind the stop below or behind a document of a later tick whose `gate.release.id` and `gate.release.target` read this rollback's release, and there only where the newest document at the clear reads them so and [RB-wave](RB-wave.md)'s rule on `{wave_hosts}` and the unhealthy hosts admits the clear. Where the count stands above zero beside a reason in `gate.halt`, take [RB-wave](RB-wave.md) step 7 first for each counted action that its proof 1, 3, 4 or 5 serves: those proofs stay open under a latched halt. Where the count still stands above zero beside that reason, or past `{wave_progress_us}` from the first document that reads the hold, or where no rollback installs, keep the hold and stop the wave by [RB-emergency-stop](RB-emergency-stop.md): the hold then stands until that runbook's step 2 has read the end of the wave's authorization and each `Abandon` of that step is decided `Accepted`. Clear it then by RB-zone-hold step 1, ahead of that runbook's step 4, whether or not a rollback follows. Where the count reads zero and no `Rollback` has gone out by `{zone_hold_review}` behind the set, take the same stop, which RB-zone-hold step 2 weighs as well for a shard that waits on the hold. Where that end or the decision of an `Abandon` cannot be read, or an `Abandon` cannot be sent, name the hold in that step's escalation. A gate that holds no authorization has no end to wait for: there the accepted abandons, or a count of zero, end the hold.
  A restart of this release may stand. A first `Rollback` behind a rebuild that took a wave names one of two releases: the held release under its own descriptor, which renews the wave, or another release id, whose install ends the held wave's evidence ([RB-wave](RB-wave.md) step 2). Either goes out under a new order and an expiry minted on the new gate's clock: the record's expiry stands on the earlier gate's clock, and the gate compares the two with nothing. A copy of the command that the record holds as its highest reads its first answer, installs nothing and clears no halt, so the wave stays lapsed and the gate still reads `authorization`, or the halt it holds. A `Start` of the held release for the held color renews the wave as well, compared with each host's build in the direction of the command that installed the wave, a mark that the renewal leaves as it stands, unless the release's target lists a later wave grade than the gate's build keeps, which a `Start` compares and the `Rollback` that installed the wave did not. That `Start` is a send of this step and no forward wave, as is each later `Start` that renews an installed rollback with no rebuild behind it: it goes out under this step's approval, step 1's stops, this step's pre-send checks and its hold, as the `Rollback` it stands for does. It clears no halt: under a latched halt the gate refuses it `halted`, and the halt is ended first by a `Resume` under step 3 and [RB-wave](RB-wave.md) step 6, with their checks and approval. A `Rollback` of another release id is no renewal: it carries no evidence of the held release and restarts each finished owner again. A `Rollback` of another release id behind an abandoned canary ([RB-wave](RB-wave.md) step 7)
  is governed by this precondition alone, also where the installed wave reads `Held` with `authorization` or is
  halted: it goes out under a current authorization for its own release, behind that step's proof that the canary
  is abandoned and behind the Action's pre-send checks for its own release, and no renewal of the abandoned release is sent, since such a renewal admits nothing behind its abandoned canary. On a gate that owes the two reads of [RB-wave](RB-wave.md) step 5, as that step's Action defines it, the two reads go ahead of each `Rollback` that would install, whatever reason the gate shows and for a `Rollback` of another release id as well: each shard record's owner and tenure against the controller's log of the lost gate's transfers and its last `ZoneLoop::handover` reading, and the lost process's last report of the store client's alarm, each as that step reads it. Where either read cannot be made, the controller holds no such reading, a shard's owner changed and neither source explains the change, or that report shows the alarm and no record shows its repair complete, send no such `Rollback` and escalate to `{escalation_owner}`; each stop ends as that step's Action states. That step's account of the requests in doubt goes ahead of such a `Rollback` as well. RB-wave step 5's Evidence holds both reads and that account, for each `Unread` open that owes them, as made ahead of this `Rollback`, and `{approver}` reads them there; where that record is missing, send nothing. Where the controller's record holds no successful rebuild of the open deploy phase, a phase with no rebuild entry in the record included, or holds behind its last successful rebuild one that the gate refused or whose result the record does not hold, stop and go to the rebuild rule of step 3: the controller sends no command and moves no host outside the gate until its record holds a successful rebuild, and it then enters the step it left again and checks that step's preconditions anew.
- **Target proof:** the release names the earlier artifact's digest as its target and holds one format set for it
  and one for every digest a fresh host of the zone reports (the digests step 1's comparison reads), and the format comparison record
  from RB-activation step 11 names this release id, target digest and format list and shows that every listed
  set matched its artifact in every format family. The release id is bound to no other target or descriptor: the gate holds no restart of that id toward another digest, and the installed release, which the gate of a reopen over a latched halt holds as the gate it replaces did, carries that id only where it equals this release in every field (`Gate::start`); a release that changed in a
  field, its target, configuration, policy, color order or format list, takes a new release id, and so does a return whose earlier id left an ended restart at a standing tenure. A new release id
  carries no evidence of the old one (`Gate::verified` reads evidence by release id): send it for the first color
  of its color order that a host the file lists for the zone short of `retired` holds. A color ahead of that one
  is passed over only where `{directory_file}` lists no host of it short of `retired` and no shard's recorded
  owner is a host of it, by a whole read of the shard records; once the id is installed, a color that meets the
  same two conditions is sent in its turn as a planned empty wave and read `Done`. Sent for a later color it reads `Refused`
  with `order` while a host of an earlier color owns
  a shard, and over each color its wave restarts again each host that owns a shard and whose shards' records each name a
  standby, the hosts the old id already moved included. The authorization names this zone,
  the release's target digest and a color of the release's color order, which names each color once, and its
  `until_us` lies ahead of the gate's clock at the tick that takes the command (`Gate::start`). That clock is the
  loop's at the tick's actuation (`ZoneLoop::actuate` in `failover/zone_loop/actuate.rs`, which runs the deploy
  phase): at or after the tick's start, which `observed_us` in `status.json` prints (`document` in
  `crates/kestrike-reconciler/src/status.rs`), and less than one tick period (`tick_us`) past it. A queued
  command waits for the first tick whose actuation reads the zone view. So an `until_us` that only passes the
  newest `observed_us` proves nothing: the proof needs it ahead of that `observed_us` by every tick the command
  can wait and one tick period more. The end also lies no more than `{wave_authorization_us}` above that `observed_us` ([RB-wave](RB-wave.md), wave values): the gate refuses `authorization` an end further above its clock than that longest life (`Gate::start_head`). `observed_at_us`, which the document prints beside `observed_us`, is the wall clock, no input of the gate and never a base for `until_us`: the gate refuses an end minted on it only where that end lies more than `{wave_authorization_us}` above the gate's clock ([RB-wave](RB-wave.md) step 2's target proof). The two checks of [RB-wave](RB-wave.md) step 2's target proof against `{directory_file}` stand ahead of this send as well: the wave's color is the `color` of a host that the file lists for the zone short of `retired`, and each color that a shard-owning host of the zone holds stands in the release's color order. The gate makes neither: a `Rollback` for a color that no listed host of the zone holds reads `Accepted` and `Done` with no restart, and an order that lacks a color of the zone leaves that color's hosts on their build behind `Done`. The first check keeps RB-wave's exception for a planned empty wave of the installed release's order, and the checks read the file and the owners as RB-wave step 2 binds them.
- **Action:** before any send, apply step 1's format comparison record check to the release this send carries.
  Confirm that the current deployment revision, listed hosts, reported digests, process builds, the build
  each supervisor would start, the build of this zone's reconciler service and each reconciler executable its deployment can start match the deployment evidence of RB-activation step 11: `TBD - BLOCKS EXECUTION`. The
  process builds are those of every process that evidence binds on a listed host: the report-sealing process,
  each owner process and each other process that reads or writes a format family, with no such process running
  beyond those it binds. With that check, make the check of that step's retired-host evidence rule for the release this send carries, on the set of retired hosts and each retired host's deployment record as read again then. A mismatch there counts as a difference from that evidence. Where they differ from that evidence,
  as a reported digest does on each host a wave restarted after that evidence was read, repeat the deployment
  and compatibility checks under that step's per-release entry: the deployment check passes where the
  repeated checks pass and the current deployment matches their evidence. If either check fails or cannot be
  completed, take the end below. Then, before each send of the rollback, the first included, read step 1's two
  lists again and apply its stops on those lists here, ahead of any return to step 1. Where either list
  cannot be read, withhold the send: a list that was not read shows no build's writes. With those stops apply
  step 1's stop on a build without the closed-end rule, to the earlier artifact, to each build of either list as
  read here and to each digest a fresh host reports: a build that is not shown to carry the rule withholds the
  send as a list that cannot be read does, and so does a reconciler of the zone whose receipt read range cannot
  be read. Step 1's stop on the unit total is one of the stops on those lists:
  where a build of the second list as read here carries the rule that holds a warm load's unit total to the
  entries it restores and the earlier artifact's source revision does not, or either source revision is unread,
  withhold the send.
  Apply step 1's stop on a build without the single-reach window rule with them, to the earlier artifact and
  to each build that the deployment as read here runs or can start. Each read of the two
  lists ahead of a send takes in every stored shard record, listed and read again as step 1 states, with step 1's stop on
  a retained shard record's format applied to the earlier artifact and to the reconciler read ranges RB-activation step 11 names, and with `{approver}`'s acceptance of the park list read again against the list this read makes: a record or a format that cannot be read counts as
  a list that cannot be read, and that stop as a stop on a list. With that read, under
  the hold below, read again the shard record of every shard row of the current directory and apply step 1's
  stored-format stop to the earlier artifact. A record that cannot be read, or a shard row that read did not
  reach, withholds the send as a list that cannot be read does, and a change of the directory's shard list
  behind that read takes it again before the send. Record the `directory_version` and the shard list of the
  shard record read. That read counts for the send only with the controller's evidence that both stay in
  force, and that each record it read stays in a format inside the earlier artifact's shard record read
  range, and inside its shard record write range or under a shard of the accepted park list, until the hold below ends:
  `TBD - BLOCKS EXECUTION`. Where that evidence cannot be shown, withhold the send and take the end below. One
  edit of the directory leaves such a read in force: an edit by
  [RB-zone-hold](RB-zone-hold.md) step 1 in which the `version` and `zone_hold` alone differ, a set as well as a
  clear. The proof is taken behind that edit's rename and under its directory lock: the two lines that the
  edit's `kestrike-reconciler install` prints behind its rename, in part 5 of that edit's commands. `install` judges the bytes it
  installs against the directory file as it stands under its locks, by the function `check` calls. Its first
  line holds, behind `admits it:`, `version N -> N+1`, where N is the
  `directory_version` in force for the read, then `zone_hold true -> false` or `zone_hold false -> true`, then
  the count of listed hosts that ends every such line, and no other phrase
  ([the reconciler guide](../../agents/reconciler.md#commands) lists the phrases), its second line reads
  `installed as directory file` with `{directory_file}`, and a document reads the new
  `directory_version` ahead of the lock's release. The controller records those two lines and that document,
  and the new version as the one in force for the read, with the shard list as recorded. Every other edit of the
  directory ends the read, and so does an edit for which the record holds the line of part 4's `check` alone,
  which `check` prints ahead of the rename, an edit whose admission no
  document shows, and one whose lines the controller's record does not hold. The proof covers no writer that
  ignores that lock. The rule holds for each read of this runbook and of
  [RB-wave](RB-wave.md) that records a `directory_version`, ahead of a `Rollback`, a `Start`, a `Resume` and a
  host's move outside the gate. If a pre-send check
  fails, withhold the pending send and take this end: record the check and why it failed. This end goes on in two cases, whatever the outcome of an earlier send reads at the controller: a wave of this rollback's release is installed, by a `Rollback` or by a `Start`, or a `Rollback` or a `Start` of that release sent earlier has no decision read. A command with no decision read counts as waiting in the loop's queue (`ZoneLoop::command`), and the next deploy phase can install its wave (`Gate::start`), so this end, its Timeout and its Evidence name that wave an installed wave as well. A send that `ZoneLoop::command` refused, with the refusal recorded for that send, was never queued and is no such command ([RB-emergency-stop](RB-emergency-stop.md) step 2's Precondition). A record of the controller's sends that cannot rule such a command out counts as one with no decision read: the record writes no `Start` ahead of its call ([RB-wave](RB-wave.md) step 3), and the proof that it holds every send is `TBD - BLOCKS EXECUTION` (O-12). A failed check other than the format comparison record check of the descriptor this send carries reads the earlier artifact and no release id: a wave of another release id toward the same target digest, and a `Rollback` or a `Start` of such a release with no decision read, take this end as this release's do. The installed wave goes on past that end: stop its dispatch at once
  by step 1 of [RB-emergency-stop](RB-emergency-stop.md), and record each host it restarted toward the
  earlier artifact. That stop follows a failed format comparison record check or current deployment check as
  it follows a stop on a list. That step 1 ends the controller's commands for the zone, which keeps the
  controller from sending a new renewal of the wave's authorization and suspends nothing at the gate: the
  installed wave goes on with no command. A command sent before that stop whose decision is unread counts
  as waiting in the loop's queue (`ZoneLoop::command`), where the next deploy phase decides it: a
  `Rollback` or a `Start` of the release can still install a later authorization (`Gate::start`), and a
  `Resume` can still clear a latched halt.
  The suspension of the installed wave's admissions and of its restart deliveries at the gate,
  with the readback that it took effect: `TBD - BLOCKS EXECUTION`. The gate ticks
  only inside the loop's actuation (`ZoneLoop::actuate`), and the abort of the rehearsal's restoration
  ([the rehearsal](#rehearsal-game-day-gd-13)) stops that actuation behind the dispatch stop, so that the
  gate admits and delivers nothing more. A stop of actuation also withholds every other step the loop runs
  for the zone and leaves each queued command undecided, and outside the drill its command, its approvals,
  its readback and those effects are not fixed: they stand under the same `TBD`, and this step licenses no
  stop of actuation. A send under a shorter authorization is a rollout send, which this end withholds, and
  no suspension. The end of the wave's authorization is the end of that authorization and no suspension: up
  to it the gate admits and delivers restarts toward the earlier artifact, and RB-emergency-stop's step 2
  states the reading that shows it passed.
  Take that end in this order. First, run RB-emergency-stop's step 1 at once, under its own precondition
  and approval. Second, escalate to `{escalation_owner}` at once, waiting for no readback of that step and
  for no read below, with the failed check, the `until_us` last read, each command sent before the stop
  whose decision is unread and each host the wave restarted, and report each unknown as unknown: where that
  step's stop command or its authority is missing, or the controller is not shown to have stopped
  dispatching, the escalation says that the dispatch is not shown stopped and that a renewal is not ruled
  out. While a command sent before the stop stays undecided, that `until_us` is not the wave's end.
  Third, hold the block. While the gate can still admit a restart toward the earlier artifact or deliver a
  restart's request, and no readback shows the suspension, the wave is not stopped: go on to no later step
  of this runbook and to no step of RB-emergency-stop behind its step 1, send no `Abandon`, and take from
  RB-emergency-stop's step 2 two reads alone, of the decision of each command sent before the stop and of
  `observed_us` against `until_us`, beside the reads of `gate` and of the hosts' reports that
  [RB-wave](RB-wave.md) step 3 makes, which show each host the wave restarts meanwhile. A tick that admits
  nothing is no such readback, and neither is a `Held` or a `Verifying`. That bar stands to the exit below
  whatever state the wave reads, a `Halted` or a `Done` included, and behind a readback of the suspension as
  well: a command sent before the stop can still clear a halt or install an authorization, and
  RB-emergency-stop's step 2 sends no `Abandon` ahead of that exit. The block has one exit, the end of the
  authorization the gate holds as RB-emergency-stop's step 2 proves it: `observed_us` at or above its
  `until_us`, in a document that
  RB-emergency-stop step 2 counts, with the decision of every command sent before the stop read and the dispatch stop standing. On a gate that took its wave at a rebuild and on which no command has installed an authorization since, that `until_us` stands on the earlier gate's clock and is compared with no `observed_us`: the exit there is the controller's record of that rebuild's success with no install behind it, of any release or color, where an `Accepted` that installed nothing is no install (RB-emergency-stop step 2); behind such an install the exit is the reading of the end of the authorization that it left. The read of a command's decision is `TBD - BLOCKS EXECUTION` (the Verification row): while a decision is
  unread or the document's run is unproved the exit is not shown, the block stands and the escalation stays
  open. Where each `Rollback` and each `Start` sent before the stop reads `Refused` or holds a recorded refusal by `ZoneLoop::command`, on a record shown to hold every send, and the gate holds no wave of any release, the exit's reading of `observed_us` has no `until_us` to meet: the exit is then shown by those decisions and by the readback that the gate holds no wave: from format 11 on, `gate.release` `null` beside `gate.rebuilt` true in a document that RB-emergency-stop step 2 counts, behind the deciding phase; below format 11, `Idle` with `NoWave` in such a document, and `TBD - BLOCKS EXECUTION` under any other pair, since it prints `state` and `reason` alone, with the dispatch stop standing. Record them in the place of the wave's end; RB-emergency-stop then goes on from its step 2. Where the gate holds a wave of another release, the exit stays the reading of the end of the authorization the gate holds. From that reading the gate
  admits no restart of the release and delivers none, and the wave counts as stopped for the hold below:
  record that it ran to its authorization's end and was not suspended or, where a readback of the
  suspension exists, that readback with its time, keep the escalation open, and go on in RB-emergency-stop
  from its step 2's abandons to its end, under each step's own proofs and approvals. This procedure goes no
  further behind that exit: a later send is RB-emergency-stop step 4's choice and passes this step's
  pre-send checks again. A request already delivered is not recalled. Only
  where both lists are read and neither history-list stop holds, and a list changed, return to step 1 for its
  comparison, which asks no state of the gate. If a check in step 1 then stops the procedure and a wave of
  this rollback is installed, this step's end applies: the pending command is withheld and the installed
  wave is stopped before the procedure counts as ended. Where that end is met with the installed wave at `Done`, as on a
  return ahead of a later color, send no rollout command and move no host. `Done` settles the release's restarts
  and not the zone: an installed wave that reads `Done` holds no unreleased action of its release, and an
  unreleased `Handoff`, which belongs to no release and does not by itself keep the wave from `Done`
  (`Gate::advance`), can
  still stand. So enter [RB-emergency-stop](RB-emergency-stop.md) for the installed release also where no host is
  in flight: its step 1 stops the zone's dispatch, its step 2 reads the zone's unreleased actions and abandons
  each handoff still unreleased, and its step 4 accounts for each, under their own proofs and approvals, and
  dispatch stays stopped until then. The end counts as quiet only once the zone's dispatch is stopped and a
  readback of the zone shows no command without a decision, no action in flight or unreleased and no abandoned
  action left to account for; that readback is `TBD - BLOCKS EXECUTION`, and where it cannot be shown the
  procedure is not ended and the operator escalates. In either case record the read, the stop it met and each
  host the wave restarted toward the earlier artifact, keep the hold below to its end, and move no host of the
  color outside the gate (step 3). That
  read excludes no later writer. A controller's hold, taken before the last read of the two lists ahead of a send
  and standing until the end this action states for it, is `TBD - BLOCKS EXECUTION`: on runs against
  `{store_table}` by builds that declare writes of volume
  format 4, where volume format 4 lies outside the volume read range the earlier artifact's set declares, on
  runs against it by builds that declare writes of shard record format 4, or that create a single-reach shard
  record whatever writes they declare, where shard record format 4 lies
  outside the shard record read range the earlier artifact's set declares, on runs against it, as a reconciler or owner, by builds that declare writes of shard record format 5, 6 or 7, where the earlier
  artifact's declared shard record write range ends below 7, whether or not step 1's lists showed such a
  build, and on
  attaches by possible writers of `0x8005`
  ([a possible writer of the sealed root](#a-possible-writer-of-the-sealed-root)), an entry whose kind reads unknown
  among them, where the earlier artifact's declared recovery block read range leaves `0x8005` out, and by builds whose `family=RecordHeader`, `family=ClockContract` or `family=SuffixRun` writes lie outside the artifact's reads, and on runs against `{store_table}` by builds that declare writes of a receipt format, 2, 3 or 4, that lies outside
  the receipt read range that the earlier artifact's set or the set of a reconciler of the zone (step 1)
  declares, a reconciler that becomes startable while the hold stands among them. The
  hold stands as well on a run against `{store_table}`, as an owner or as a standby, and on an attach of a device
  of the zone, by a build that is not shown to carry the closed-end rule, whether or not step 1's lists showed
  such a build: a tenure of such a build reads a followed suffix over its recorded range. While a stored shard record
  states single reach, the hold stands on such a run and such an attach by a build that is not shown to carry the
  single-reach window rule too. Where a build that step 1's stop on that rule reads is not shown to carry it, the hold
  stands on the create of a shard record of single reach. Where the earlier
  artifact's source revision does not carry the unit total's rule, the hold stands as well on an attach of a
  device of the zone by a build that carries it or whose source revision is unread, whether or not step 1's second
  list showed such a build: a tenure of such a build can leave a shard record that the earlier artifact refuses at
  each start. The
  same hold stands on writes of a shard record in format 4 to `{store_table}`, where shard format 4 lies outside the shard record read range that the earlier artifact's set declares or that a reader of the zone declares, and on writes of a shard record in format 5, 6 or 7 for a shard that the accepted park list does not name, where that format lies outside the earlier artifact's declared shard record write range, and the read of the shard records counts for a send only where each such write admitted before the hold had ended before that read. A reader of the zone is a build that runs or can be started on a host of the zone, the build of this zone's reconciler service or a reconciler executable its deployment can start. The reconciler leaves a shard alone
  by the write range its own build declares (`ShardRecord::storable`, which the zone
  loop's plan reads ahead of `Zone::unwritten`). So where the earlier artifact's declared range holds a format
  of 5, 6 or 7 that lies outside the shard record write range of this zone's reconciler build, or of a
  reconciler executable its deployment can start, a record can turn to that format behind the read of the
  shard records, under the hold, and that reconciler then plans no step for a shard that the accepted park
  list does not name (What the code does). For such an artifact the park list stands as that read made it and
  no longer. Record the two ranges with the list ahead of the send. The read of the stored shard records ahead
  of each later send, renewal, `Resume` and move makes the list again, with RB-activation step 11's comparison
  of each stored format with the reconciler's write range, and withholds that act until `{approver}` has
  accepted a list that holds the shard (step 1). A write
  has ended once the store shows its commit or its refusal, or a fence shows that it can no longer commit; no timeout, unknown outcome, exited process or read that misses the write shows it.
  The proof that each such write had ended: `TBD - BLOCKS EXECUTION`; without it, do not send. The
  hold names the earlier artifact's digest, the build of each reader of the zone, `{store_table}` and each
  device the zone retains, and for each kind of run, attach and write "before the hold" means before it stopped that kind. It stops only a run, an attach, a write of a format-4 shard record or a write
  of a shard record in format 5, 6 or 7 that begins while it stands: a run against `{store_table}` or an
  attach of a device of the zone that was admitted before the hold can complete behind the read. That read
  counts for a send only where each such run and each such attach had ended before it or stands, by its build,
  in the list as read, and each such run by a build that creates a single-reach shard record, with each create
  that it sent, had ended before it, the create as a write ends: a run can exit while its create is still on the way. The proof of that is `TBD - BLOCKS EXECUTION`; without it, do not send. The hold has one end where a
  wave of this rollback is installed, and both of its parts must hold: the wave reads `Done` with no host of
  the color that owns no shard left for the controller to move outside the gate (step 3), or it is stopped
  with no restart toward the artifact left unreleased; and each abandoned restart toward the artifact holds
  one of the three proofs of [RB-emergency-stop](RB-emergency-stop.md) step 4. At a `Done` and at a stop
  alike, the hold also stands while the controller's record holds a move outside the gate whose host's restart
  began and has not ended, or whose restart's status cannot be established, whatever shard the host owns
  since. The end of the authorization and the gate's action list do not show that end. An `Accepted` decision
  does not end the hold, and neither does a `Done` or a stop that meets one part alone. A `Done` of an earlier color and the refusal of one send end no hold either while another `Rollback` or `Start` of the release sent under the hold has neither a decision read nor a recorded refusal by `ZoneLoop::command`: that command can still install the wave of a later color. The hold's part on
  writes of a format-4 shard record stands past that end, at a `Done` and at a stop alike, until every reader
  of the zone reads shard format 4 on its declared set; the proof of that is `TBD - BLOCKS EXECUTION`. Where
  the procedure ends on a refusal with no wave of this rollback installed, no wave is left to finish or stop,
  and the hold ends with that refusal. Where a send is withheld before any command is queued and no wave of
  this rollback is installed, the hold taken for that send ends once the controller shows that no command was
  queued and that no installed wave, pending move or abandoned restart relies on it: `TBD - BLOCKS EXECUTION`.
  Record that end. A later send takes the hold again ahead of its last read. An `Abandon` cancels no request:
  a copy still in transit can reach its owner at the action's tenure. There the owner's ledger answers, in the
  order `Ledger::admit` checks ([RB-wave](RB-wave.md) step 7): a repeat for the latest operation the tenure
  accepted and consumed for an earlier one, each of which starts nothing; busy while another operation or a
  roll runs; and accept where no check refuses, which makes the request the running operation. An accepted
  operation can still resume in place and restart nothing. So neither the arrival of a copy nor its admission
  proves a restart toward the artifact or rules one out: the hold stands until each abandoned restart holds
  its proof, and a proof that waits on a read RB-emergency-stop marks `TBD - BLOCKS EXECUTION` is missing.
  Last, behind the reads of the two lists and any return to step 1, make the current deployment check again
  for the command about to be sent, under the last deployment check rule of RB-activation step 11's
  per-release entry. The deployment check made last, here and ahead of a `Resume` or a host's move outside the
  gate (step 3), applies step 1's stop on a receipt format to each reconciler of the zone that it has just
  read. For a reconciler that the last read of step 1's first list did not cover, as one that became startable
  behind that read, the check reads that list again and holds that reconciler against the list as it then reads.
  The check fails where the stop holds, or where that list, the format set of a build it lists or the receipt
  read range of a reconciler of the zone cannot be read. Where the
  controller's evidence that the checked deployment holds through the tick that
  decides the command cannot be shown, withhold the send and take this step's end. Queue a command only once
  every check of this Action has passed. The send: `TBD - BLOCKS EXECUTION`. The rollback is `Command::Rollback { release, authorization, order }` through `ZoneLoop::command`, and the renewal that the Precondition gives to a `Start` is `Command::Start { release, authorization, order }` with the held release and the held color. Each goes out under a new order ([RB-wave](RB-wave.md), ORDERED). The controller writes a `Rollback` into its record of the
  loop's calls ahead of that call, and a gap in that record's sends reads as
  an unknown cause of a lost gate ([RB-wave](RB-wave.md) step 3). The record writes no `Start` ahead of its call,
  the renewing `Start` included, so a renewal with no decision read counts as queued.
- **Expected invariant:** the command's decision reads `Refused` with `digest` or `incompatible` and the rollback
  admits nothing, or it reads `Accepted` and the tick that took the command runs the wave (`Gate::tick`,
  `Gate::advance`
  in `failover/rollout/gate.rs`), so that `gate.state` reads one of five states, each under its variant name and
  its reason as a label, as [RB-wave](RB-wave.md) step 3 states. `Admitting`: the tick admitted a
  restart or the retry of a resumed action. `Verifying`: an action is unreleased, a restart of this release lacks
  full evidence, or the next candidate waits out a cap, the spacing, the canary or a busy host.
  That wait can last for the life of a hold: an exit still reported as `waiting` beside a withdrawal other
  than `planned` can account for `busy` on the candidate's own host or, on another host, count against a cap.
  `Held` with its
  reason: a zone hold input stands, a zone host's build is unknown (`stale`), a resumed action waits for its
  retry, a candidate's refusal does not wait, a first retry or candidate waits or a delivery is withheld beside a standing move outside the gate, on a view without the verified inventory of the zone's shard records, which reads `store` ([RB-wave](RB-wave.md), What the code does), or, on a later tick, the authorization has expired. `Halted` with
  its reason: a halt input stands; the tick latches again after it takes the command, so a rollback that cleared a
  halt reads `Halted` in the same tick while an input stands. `Done`: every host of the color holds full evidence
  of this release for each shard it owns, which holds at once where no host of the color owns a shard
  (`Gate::color_done`), there ahead of the `stale` hold (step 1's deviation).
- **Timeout:** two ticks. For an installed wave under this step's end, the block has the bound of
  RB-emergency-stop's step 2 for its reading: the remaining life of the authorization the gate holds plus one
  tick, for a document whose `observed_us` reads at or above that `until_us`, and no wait for a wave that step
  reads lapsed at a rebuild. The bound is for that reading
  and shows no suspension: where the reading is not had by then, as behind a command whose decision stays
  unread or a renewal that installed, the block stands and the escalation stays open.
- **Deviation:** `Accepted` for the artifact that step 1 showed incompatible, which only
  [the rehearsal](#rehearsal-game-day-gd-13) submits: the gate decided without reading the incompatible set for
  that host and installed the release. Do not go on to step 3: the drill ends there by the abort of its
  restoration, in the order the rehearsal states: the zone's dispatch and the reconciler's actuation stop first,
  each command the drill sent and each restart delivered is accounted for, and only then are the installed wave's
  unreleased actions abandoned and accounted for by [RB-emergency-stop](RB-emergency-stop.md). A command whose
  decision stays unread stops that order ahead of the abandons: dispatch stays stopped and the operator escalates
  (the rehearsal). For the drill's
  first artifact the same end holds for every other decision than `Refused` with `incompatible` and for a
  decision that cannot be read.
  `Accepted` with `Held` or `Halted`: the gate
  admits no restart while the hold or the halt
  stands. Go on to step 3 and read the state there by [RB-wave](RB-wave.md) step 4 or step 5. A `Held` with
  `no-standby` on a host that owns a shard of `Instance` or `Attached` reach has no input that clears: the
  rollback ends there in part (step 1's deviation); escalate to `{escalation_owner}` as RB-wave's step 4 does for
  a hold that outlasts its bound. A hold on a zone
  input clears by itself, `operator-hold` excepted, and a wave that the gate installed then admits restarts with no further command where the authorization the gate holds still stands, so watch an installed rollback
  from this tick on. An `Accepted` that installed nothing (below) leaves the wave and the authorization the gate
  held, and where that authorization ended under the hold the wave admits no further restart once the input clears, and reads `authorization` where its tick reaches that check. Those admissions read neither list of step 1 again: the hold of this step's action stands
  through them. Under `operator-hold` the rollback restarts nothing: the operator's zone hold is cleared first, by
  [RB-zone-hold](RB-zone-hold.md) step 1 under its rules for a hold that another run set, and a hold whose reason
  is unresolved, or on which another run relies, is no step to pass by. That clear raises the
  `directory_version`, and the Action's rule for an edit of `zone_hold` alone carries the shard record read
  across it. Do not send it again to move the state: a rollback sent again can clear whatever halt is
  latched (`Gate::start`) before step 5 has read its cause.
  `Refused` with `digest` or `incompatible`: **the procedure ends**. The rollback restarts no host; do not
  restart hosts by hand. The tick's outcome names the cause beside that decision as it does for a `Start` ([RB-wave](RB-wave.md) step 2's Deviation): the digest, the host whose fresh report names it and, for `incompatible`, the family and the side whose read range does not hold every version the other writes. An `incompatible` with no host is the gate's own comparison: the way on is a reconciler whose build passes it with this artifact, by [RB-activation](RB-activation.md) step 11, or a roll-forward. No refusal of this step stops a wave that was installed before the command: where the
  return was decided during a wave in flight, that wave goes on and can admit its next restart in the tick of the
  refusal (`Gate::tick`). Stop it by [RB-emergency-stop](RB-emergency-stop.md), as the Precondition states where no rollback
  installs.
  `Refused` with `busy`: nothing ended. A sent
  restart of another release or a handoff stands unreleased; release it on its
  evidence or by an approved `Abandon` ([RB-wave](RB-wave.md) step 7: IRREVERSIBLE, TWO-PERSON-REQUIRED), then send
  the rollback again behind the action's read of the two lists and its other pre-send checks, under a new order. Where that action is a restart of a wave that still admits, take the Precondition's zone hold first: the tick that verifies the restart can admit the next host's. The abandon's
  target proof is that step's. For a live host it holds a proof for a resumed
  action under a `moved` hold, for an unreleased restart whose shard record moved and for a retry that halted the
  gate `resumed-twice`; for a live host that none of its proofs, its proof 5 for a restart whose own host serves at a later attempt among them, covers, the target proof reads
  `TBD - BLOCKS EXECUTION`: do not abandon, and escalate to `{escalation_owner}`. Where that action is a wave's canary that went dark, its host's reports refused for their schema, `busy` is the first answer to a `Rollback` whose target passes the format checks, and the reconciler goes first ([RB-route-deploy](RB-route-deploy.md), `report-schema`). Example: the rollback reads
  `Refused` with `busy`, and before it goes out again a build that declares writes of volume format 4 runs
  against `{store_table}` and its host leaves the fresh reports. The read ahead of that send shows the build in
  the first list: where volume format 4 lies outside the earlier artifact's volume read range the rollback is not
  sent again, though the set of every fresh report passes the comparison. `Refused` with `authorization`, `rebuilding`, `store` or `order`: the gate and any latched halt are unchanged; correct the named input and send again, under a new order, behind the Action's pre-send checks: the same order reads the first refusal again. `Refused` with `overtaken`: the command's order lies at or below the highest order that the gate decided, or at or below its floor, and the command is no copy of the one decided there; it installed nothing and cleared no halt. Take a new order as [RB-wave](RB-wave.md) ORDERED gives it and send again behind the Action's pre-send checks.
  `authorization` also reads for a release id bound to another target or descriptor (the target proof), where the
  authorization itself can be in order: send the changed release under a new release id, behind the Action's pre-send checks for that release,
  for the color the target proof names for a new release id, since the new id carries no evidence of the old one. `order` reads where a
  color ahead of the command's in the release's color order is not done under this release id (`Gate::start`):
  send the release for that color first, behind the Action's pre-send checks. Where that color's wave
  stands `Held` with `no-standby` on a host that owns a shard of `Instance` or `Attached` reach, a send for it
  changes nothing: do not send, and escalate the held wave to `{escalation_owner}` ([RB-wave](RB-wave.md) step 4).
  A rollback clears the halt only when the gate installs it. A copy of the highest command that the gate decided, where that command read `Accepted`, and a rollback of an earlier color of the installed release, read `Accepted` and change nothing, a
  latched halt included (`Gate::start`): the installed wave and its color stay. Read that halt by
  [RB-wave](RB-wave.md) step 5 and clear it by step 6 behind step 3's format comparison record check,
  its current deployment check and its read of both lists.
  `Refused` with `inventory`: the gate installed nothing and changed nothing, a latched halt included. One
  rule answers a `Rollback` so (`Gate::refuse`;
  [RB-wave](RB-wave.md), What the code does): the tick that first decided it was refused whole, because the directory omits more
  than 4,096 shards with a recorded owner or its records would take the gate past 8,192 recorded owners; such
  a tick answers each command `inventory` but a `Removed` and a copy of a command the gate already holds, and
  it admits nothing and delivers no request but the one that ends an abandoned action. A copy reads that answer again on a later tick that fits, which can admit and deliver for an installed wave (`Gate::ordered`): `TickOutcome::admitted` shows what the deciding tick admitted, and the request sink's record which request left: each read is `TBD - BLOCKS EXECUTION`. Do not repeat the rollback as it stands: it meets the same refusal until an input changes.
  Record the decision, read the deciding tick's `gate` pair, and escalate to `{escalation_owner}` at once, as
  [RB-wave](RB-wave.md) step 4 does for `inventory`. The pair reads `Held` with `inventory`, or the latched
  halt's reason, or `rebuilding` on a gate that has not rebuilt; the count of kept owners
  is the readback of `Gate::kept` through the controller, `TBD - BLOCKS EXECUTION`. The
  way on is RB-wave's: its step 8 removals of shards that left the zone, or a directory change that lists
  shards again, in that step 4's order where a wave is installed. Then take this step again from its pre-send
  checks.
- **Retry or reconcile:** a lost reply: the readback of the command's decision is `TBD - BLOCKS EXECUTION`. The
  published `gate` prints the installed release from format 11 on. Where the gate held another release id or
  none before the send, a document of a later tick whose `gate.release.id` and `gate.release.target` read this
  rollback's release shows a `Rollback` of that release installed. Where the gate already held that id, as for
  a later color or a renewal, the two show nothing of this command. A document that reads another release or
  none shows neither a refusal nor an empty queue; send the command again under a new order, a `Start` for the renewing `Start` and a `Rollback` for every other send, only once that readback shows it neither applied nor remains queued. The same command under its own order may go out ahead of that readback: where the gate decided the original and no later order since, the copy reads its first answer and changes nothing, where the original never arrived, the copy is decided in its place, and behind a later decided order or a floor it reads `overtaken`, which shows that the command will not apply and not whether it applied ([RB-wave](RB-wave.md), ORDERED). Repeat the pre-send checks for the command sent again.
- **Rollback or roll-forward:** none needed after a refusal.
- **Evidence:** the documents, the two lists and the shard record read, with its `directory_version`, its
  shard list and each record's format, as read ahead of each send and, for a send withheld at that read, the
  stop it met and each host that a wave of an earlier send had restarted. Keep the format comparison record
  for the release this send carries or record why it did not pass the check. Keep the proof of the current
  deployment or the reason it could not be shown. For an installed wave under this step's end: the time of
  the dispatch stop, or that it could not be run or was not shown to hold, the escalation with the failed check, the
  `until_us` last read and each command whose decision was unread, the readback of the suspension of the
  wave's restart admissions and of its restart deliveries or that none could be had, the reading of
  RB-emergency-stop's step 2 that ended the block, with each command's decision, the `until_us` it read
  against and the proof that its document came from that authorization's run of the loop, whether the wave ran to that end unsuspended or under the suspension that readback shows, and
  each host the wave restarted up to that reading. For a gate that owes the two reads of [RB-wave](RB-wave.md) step 5: that step's record of the two reads that licensed this `Rollback`, or of the read, the unexplained change of owner or the unrepaired alarm that withheld it. For a return decided under a wave that still admits restarts: the set and the clear of the operator's zone hold, each with its `directory_version`, the hold's reason, the document behind which the `Rollback` went out and the document that read this rollback's release ahead of the clear.

### Step 3: Run it as a wave

Beside this step: [the controller's rules](../../agents/deploy-controller.md#step-3-of-rb-rollback-run-it-as-a-wave), [what the code does](#the-code-at-step-3) and [an owner out](#an-owner-that-is-out).

- **Effect:** REVERSIBLE, HIGH-BLAST-RADIUS; each step of [RB-wave](RB-wave.md) it follows keeps its own class and
  overlays: a resume (step 6) is TWO-PERSON-REQUIRED, and an abandon (step 7) is IRREVERSIBLE, HIGH-BLAST-RADIUS,
  TWO-PERSON-REQUIRED, as is the first rebuild behind a reopen over a latched halt that succeeds with a log that leaves out an unreleased action the gate holds (RB-wave step 3), and so is a reopen over a gate with no halt, which stands under RB-wave step 3's precondition on the loop's queue.
- **Precondition:** step 2's command reads `Accepted`, whatever state the gate reads; or a stop at a rebuild of unresolved result (Global abort, step 2, or the first send behind the reads of [RB-wave](RB-wave.md) step 5), which enters this step's rebuild rule alone, ahead of any send of the step it left, and returns to that step once the controller's record holds a successful rebuild.
- **Target proof:** as [RB-wave](RB-wave.md) step 3.
- **Action:** follow [RB-wave](RB-wave.md) from step 3. Its steps read neither list of step 1 while the wave
  admits and delivers restarts: the hold of step 2's action stands until the end that step 2's action states for
  it. Behind a `Resume` of this wave the wave goes on, on the gate of a reopen as on the gate it replaced. Ahead of a `Resume` of this wave, apply step 1's format comparison record check and the current deployment check of step 2's Action to this rollback's release, as [RB-wave](RB-wave.md) step 6
  states; where either check fails or cannot be completed, send no `Resume`,
  leave the halt latched, move no host of the color outside the gate and escalate to
  `{escalation_owner}`. The read below and the stop it can call for are made in both cases, whether or not
  these checks withheld the `Resume`. That read counts only while the hold of step 2's action is shown to stand, from before the read until the `Resume` is decided, or is shown to have ended as step 2's action states: a hold that is neither shown to stand nor shown to have ended so counts as a list that cannot be read. The read below applies step 1's stop on a build without the closed-end rule with its other stops: an earlier artifact, a build of either list or a fresh digest that is not shown to carry the rule is a stop that holds. It applies step 1's stop on a build without the single-reach window rule in the same way, over the builds which that stop reads. It applies step 1's stop on the unit total as well, to the earlier artifact against each build of the second list as read here: where a listed build carries that rule and the earlier artifact's source revision does not, or one of those revisions is unread, that stop holds. Ahead of a `Resume`,
  read both lists of step 1 again and apply its two history-list stops, its stop on a header, clock contract or suffix run version and its stop on a writer of a wide shard format to the earlier artifact, as [RB-wave](RB-wave.md) step 6 states, and its stop on a receipt format to each reconciler of the zone as well,
  where a range that cannot be read counts as a list that cannot be read, and with that read, under the hold of step 2's action, step 1's read of
  every shard row's shard record and its stored-format stop for the earlier artifact, where a record that
  cannot be read, or a shard row of the current directory that read did not reach, counts as a list that
  cannot be read and a change of the directory's shard list behind that read takes it again before the
  `Resume`. Record the `directory_version` and the shard list of the shard record read. That read counts for
  the `Resume` only with the controller's evidence that both stay in force, and that each record it read
  stays in a format inside the earlier artifact's shard record read range, and inside its shard record write range or under a shard of the accepted park list, until that hold ends:
  `TBD - BLOCKS EXECUTION`. While the hold stands, it counts only under step 2's rule for a send on what was admitted before the hold, with that rule's proof. Where that evidence or proof cannot be shown, the read
  counts as one that could not read
  a list. Where a
  list cannot be read or a stop holds, send no `Resume`, leave
  the halt latched and escalate to `{escalation_owner}`. That read takes in every stored shard record, listed and read again as step 1 states, with step 1's stop on a retained shard record's format applied to the earlier artifact and to the reconciler read ranges RB-activation step 11 names, and with `{approver}`'s acceptance of the park list read again against the list this read makes: a record or a
  format that cannot be read counts as a list that cannot be read, and that stop as a stop on a list.
  The stop below applies in two cases and in no other: that read could not read a list or met a stop, or an
  abandoned restart of the wave holds none of the proofs of [RB-emergency-stop](RB-emergency-stop.md) step 4. In
  either case send no `Resume` and, with the halt left latched, stop the wave by RB-emergency-stop, whose step 2
  abandons each unreleased action and whose step 4 accounts for it, and record each host the wave restarted
  toward the earlier artifact: the latched halt recalls no request already sent, so a copy in transit for an
  unreleased action can still restart its host toward the earlier artifact. Where both lists and every shard
  row's record are read, no
  stop holds and no abandoned restart lacks such a proof, the stop does not apply, and where the two checks above also pass the `Resume` goes out by [RB-wave](RB-wave.md) step 6, behind that step's last deployment check, with the receipt stop of step 2's last check.
  [The rules on a held shard](#an-owner-that-is-out) stand ahead of that `Resume` and of each host's move below.
  A host of the color that owns no shard takes no restart
  of the wave: its move to the earlier artifact is the controller's act outside the gate
  (`TBD - BLOCKS EXECUTION`), and that act reads neither list. Ahead of each such move read both lists of step 1 again and apply its two history-list stops, its stop on a header, clock contract or suffix run version and its stop on a writer of a wide shard format to the earlier artifact, and its stop on a receipt format to each reconciler of the zone as well, where a range that cannot
  be read counts as a list that cannot be read, with the hold of step 2's action standing from
  before that read until the move has ended; where a list cannot be read, a stop holds or the hold is not shown to stand, the host is not moved. Step 1's stop on a build without the closed-end rule is one of those stops: where the earlier artifact, a build of either list or a fresh digest is not shown to carry the rule, the host is not moved. Step 1's stop on a build without the single-reach window rule is one as well, over the builds that it reads. Step 1's stop on the unit total is another of them: where a build of the second list as read here carries that rule and the earlier artifact's source revision does not, or one of those revisions is unread, the host is not moved. A hold shown to have ended as step 2's action states counts as standing for that read and that move: the move is withheld, and the wave taken to the end below, only at a hold that is neither shown to stand nor shown to have ended so. That read takes in every stored shard record in the same way. That read takes with it, under the same hold, step 1's read of every shard
  row's shard record and its stored-format stop for the earlier artifact; where a record cannot be read, a
  shard row of the current directory is not reached or that stop holds, the host is not moved, and a change
  of the directory's shard list behind that read takes it again before the move. Record the
  `directory_version` and the shard list of the shard record read. That read counts for the move only with
  the controller's evidence that both stay in force, and that each record it read stays in a format inside the
  earlier artifact's shard record read range, and inside its write range or on the park list `{approver}`
  accepted, until the move has ended: `TBD - BLOCKS EXECUTION`. The
  read of the two lists and of the shard records counts for the move only under the rule step 2's Action
  states for a send on each run, attach and write admitted before the hold, with that rule's proof. Where
  that evidence or that proof cannot be shown or the hold is not shown to stand, the host is not moved, and the read
  counts as one that could not read a list. Where the read
  of the two lists and of the shard records met a stop, could not read a list or a record or did not reach a
  shard row, the installed wave takes the end below for a move as well, also where it reads `Done`: keep the
  hold, stop the wave's dispatch at once by step 1 of [RB-emergency-stop](RB-emergency-stop.md), escalate to
  `{escalation_owner}` at once, and record the stop it met, the shard and its stored format where a stored
  record met it, and each host the wave restarted toward the earlier artifact. That end's rule for the gate
  holds for this stop as it holds for a move: that step 1 does not stop the wave, and the block and its one
  exit apply.
  Behind that read and under the same hold, each such move has four more
  preconditions, taken in this order: step 1's format comparison record check passes for this rollback's
  release; the host's report is fresh and the record holds a verified set for the digest the host reports now
  and for every digest a fresh host of the zone reports now, and for each of those digests the showing that it
  carries the closed-end rule; step 1's comparison of each of those sets with the earlier artifact's passes,
  family by family; and last, the current deployment check
  of step 2's Action passes for this rollback's release, with the receipt stop of step 2's last check and with
  the controller's evidence that the checked deployment holds until the move has ended, as the last deployment
  check rule of RB-activation step 11's per-release entry states for a move. Where a check fails or cannot be completed, the report is not fresh,
  the record lacks a verified set or that showing for one of those digests, a family fails that comparison or that
  evidence cannot be shown, the host is not moved.
  Where the move ends at a list that cannot be read, at a stop on a list, at a hold that is not shown to
  stand, at a family whose comparison fails or cannot be shown, or at a format comparison
  record check or a current deployment check that fails or cannot be
  completed, the installed wave stands past that end and can go on admitting and delivering restarts: stop
  its dispatch at once by step 1 of [RB-emergency-stop](RB-emergency-stop.md), also where it reads `Done`
  and no host is in flight, record each host it restarted toward the earlier artifact, keep the hold of
  step 2's action to its end and escalate to `{escalation_owner}` at once, as step 2's end states for a
  failed pre-send check. That end's rule for the gate holds here, in that end's order: RB-emergency-stop's
  step 1 stops the controller's dispatch and suspends nothing at the gate, a command sent before it whose
  decision is unread can still install a later authorization, the suspension of the installed wave's
  admissions and of its restart deliveries at the gate, with the readback that it took effect, is
  `TBD - BLOCKS EXECUTION`, a mark that covers the stop of the loop's actuation (`ZoneLoop::actuate`) as
  that end states, and the end of the wave's authorization is the end of that authorization and no
  suspension. While the gate can still admit a restart toward the earlier artifact or deliver a restart's
  request, and no readback shows the suspension, the wave is not stopped: go on to no later step of
  [RB-wave](RB-wave.md), whose steps 4 to 7 this step follows, a resume (step 6) and an abandon (step 7)
  among them, and to no step of RB-emergency-stop behind its step 1, send no `Abandon`, and take from
  RB-emergency-stop's step 2 the two reads alone that step 2's end names, beside the reads of `gate` and of the hosts' reports that RB-wave step 3 makes. The block stands, whatever state the wave
  reads, to the one exit of step 2's end: RB-emergency-stop's step 2 reads the end of the authorization the
  gate holds, with the decision of every command sent before the stop read and the dispatch stop standing,
  and that runbook then goes on
  from its abandons. The deployment check fails where it finds an owner the wave restarted onto a build other than the earlier artifact, and it cannot be
  completed where the controller's evidence that the checked deployment holds until the move has ended
  cannot be shown. A report that is not fresh, a fresh report whose digest is absent or cannot be read, and a record that lacks a verified set for a reported digest keep the host in place and stop no wave by this step. That wait has a bound: where the report stays stale or without a readable digest, or the set unverified, past this step's timeout, counted from the check that first kept the host, or a verified set for its digest cannot arrive, record the move as withheld and the rollout as partial, with the host and the digest it last reported or that none could be read, and escalate to `{escalation_owner}`. From that record on the host is taken out of the hosts left for the controller to move outside the gate, which the end of the hold of step 2's action counts.
  Last of all, read again that the host still owns no shard, and hold that reading through the move as the
  deployment check is held: the controller's evidence that the gate admits no transfer onto the host until the
  move has ended is the gate's record of the move, `Gate::host_moves` ([RB-wave](RB-wave.md), What the code
  does), which also holds the gate's last whole reading that the host owns no shard. That record is a reading
  and no fence: the evidence that no other writer of ownership, a standby's takeover or a replacement's flip,
  gives the host a shard between that reading and the end of its restart is `TBD - BLOCKS EXECUTION` (O-12). The
  controller mints an identity for the move, records the move under it before any send, and sends `Command::HostMove` for the host under that identity ahead of the move, and the send for a later color waits until the first `HostMove` of each host left to move has its decision. It moves the host only on an `Accepted` decision and while `Gate::host_moves` lists the move under that identity with its `current` flag
  set, which the gate's latest tick alone sets, and with no `refusal` beside the flag. The controller reads the list behind the gate's latest tick as its last act before the restart starts. Where the list shows a refusal, whatever its reason, the controller does not start the restart, keeps the move standing and reads the list again behind a later tick, under the bound below: on that tick the zone holds or is halted, the flight stands above a cap or holds an owner and its standby together, the host reports an exit or a roll, or an owner whose record names the host standby is in flight, stale, not serving or due to roll. That reading narrows the window and closes none: an owner can begin a roll after it, and the evidence that none does until the host's restart has ended is `TBD - BLOCKS EXECUTION` (O-12). Where
  the `HostMove` is refused, the host stays in place, on its build, and the refusal stops no wave by this step. That wait has the bound of [RB-wave](RB-wave.md) step 3: from the controller's recorded time of the first refusal of a `HostMove` for the host in this rollout, under any identity, which is the time of the tick that refused it, the `observed_us` of that tick's document, `{wave_progress_us}` later with no `HostMove` for the host accepted, and at once for a refusal that stands for the gate's life (`inventory` from a gate behind the zone loop, whose view holds no inventory, and `receipts`), record the move as withheld and the rollout as partial, with the host and the refusal's reason, and escalate to `{escalation_owner}`. A later refusal of a `HostMove` for the host, under the same identity or a new one, does not restart the count, and an accepted `HostMove` ends it. A refusal `owns` takes the path of a host that gained a shard, below, and not this bound. From that record on step 2's hold counts the host no longer, as above. Where the list shows the move with a time and the flag clear, the gate's latest tick gave the move no evidence: the controller does not move the host on that reading and reads the list again behind a later tick. A later reading that shows the flag set and no refusal ends that wait, under this step's other preconditions; elapsed time and a repeated `Accepted` are no evidence. That wait and the wait on a listed refusal share the bound of [RB-wave](RB-wave.md) step 3: `{wave_progress_us}` on the gate's clock from the controller's recorded time of the tick behind the first reading, behind the acceptance, that showed the move with a time and the flag clear, or with a refusal, the `observed_us` of that tick's document; the time the list shows is an earlier tick's and starts no count, a reading that lists the move with no time starts none either and is read by the rule on such a move, below, and a repeated `HostMove` neither ends the count nor starts it again. Past it with no reading that shows the flag set and no refusal, record the rollout as partial, with the host, the move's identity, that first reading and the last one, each with the time of its tick, and escalate to `{escalation_owner}`. Where the controller's own record shows that the host's restart never began and that it starts none later, it records the move as withheld and sends the move's `HostMoved`, and from that record on step 2's hold counts the host no longer. Where the restart began, or its status cannot be established, the controller records the move as unresolved and sends no `HostMoved`: the move stays standing under the rule for a lost reply, below, and the host stays among those hosts, so the hold of step 2's action stands, until the controller's record shows that the restart has ended, or that it never began and that none starts later. The controller reads a move that `Gate::host_moves` lists with no time by its own record of the phase's rebuilds, whatever reason the gate reads, as [RB-wave](RB-wave.md) step 3 states: the list hides every move's time while the gate has not rebuilt, and a successful rebuild that adds a move or unreleased row lists every move with no time, where repeats alone keep each time (`Gate::rebuild`), on a gate that can then read `Held` with `rebuilding` through the loop's warm-up. The controller writes each rebuild of the phase into that record ahead of its `ZoneLoop::rebuild_deploy` call and the call's result behind it, as it writes each `Resume` and `Rollback` ahead of its `ZoneLoop::command` call, and a rebuild whose result the record does not hold counts as a refused rebuild behind the last successful one. Where that record holds no successful rebuild of the phase, or a refused rebuild behind its last successful one, the move's time is unread and the move stands: the controller rebuilds the phase, as below, with the same log rows, logged times and move identities, and neither moves the host nor ends the move until a rebuild succeeds. The gate takes that replay as repeats only while it still accounts the log's rows: where the controller's record cannot rule out that a deploy phase behind the unresolved rebuild installed a `Start` or a `Rollback` under another release id than the gate held, a first install on a gate that holds no wave, a command whose decision the record does not hold and a `Start` that the record holds no entry written ahead of included, the gate can have forgotten verified rows of that log (`Gate::forget`). A gate that never took the log and a gate that took it and forgot its verified rows list the same unreleased actions. Where the controller's record tells the two apart, the controller first reconciles its log with the gate's unreleased actions; where it cannot, the controller does not bring its log into line with the gate, sends no replay and escalates to `{escalation_owner}`. The controller reconciles against a reading of those actions that it takes behind the loop's last `ZoneLoop::actuate`, and sends the replay with no `ZoneLoop::actuate`, `open_deploy` or other rebuild between that reading and the `ZoneLoop::rebuild_deploy` call, as its own record of the loop's calls shows; where one ran between them, or the record cannot show that order, it reconciles again ahead of the replay, and where it cannot, sends no replay and escalates to `{escalation_owner}`. Where the record's last rebuild of the phase succeeded, a move listed with no time has lapsed and stands, also while the gate reads `Held` with `rebuilding` in its warm-up: the controller starts no restart of the host on that move and asks no rebuild for it. Where its own record shows that the host's restart never began and that it starts none later, it ends the move with a `HostMoved` under the move's own identity, which the gate takes in any state on a tick that fits (`Gate::host_moved`). A tick that the gate refuses at its kept-baseline bound answers that `HostMoved` `Refused` with `inventory`, and the move stays (`Gate::refuse`): the controller first clears that bound, by a listing or an accepted removal that leaves 4,096 or fewer omitted recorded owners, and sends the `HostMoved` again. The host stays under the move, and out of every new role the loop gives, until the controller reads that `HostMoved` decided `Accepted` in the outcome of `ZoneLoop::deployed`; the warm-up holds neither the command nor its decision. Where the move lapses after the host's restart began, the lapse ends the gate's evidence alone: the restart goes on to its end, and the move stays standing and the host stays among the hosts left for the controller to move outside the gate until the controller's record shows that the restart has ended. The controller records the host and escalates to `{escalation_owner}`, and the `HostMoved` follows that end. Where the controller cannot establish whether the host's restart began, as behind a lost reply or for a move that a successor's rebuild restored, it sends no `HostMoved` and keeps the host among those hosts: record the host and escalate to `{escalation_owner}`. The gate
  refuses a first `HostMove` `inventory` on a view that holds no verified inventory of the zone's shard records,
  and the zone loop's view holds none, so the acceptance of a move through the loop is `TBD - BLOCKS EXECUTION`
  (O-12). While the move stands the gate counts its host in the flight, so the wave admits no restart that the
  move's host would join in the flight until the move has ended: a restart of an owner whose record names that
  host standby holds `standby-in-flight`, and a restart that would add a host to a flight whose `{wave_hosts}`
  places are taken waits `host-cap` ([RB-wave](RB-wave.md) step 4).
  A host that gained a shard is not moved outside the gate. Where the host's own color is
  the installed color and has not read `Done`, the host takes the gate's path: the shard is a candidate of
  the wave, which restarts the host once its checks pass. Where the host's color is recorded done, also
  while a later color of the release is installed, it stays done (`Started::done`) and the gate proposes no
  restart for a host of that color (`Gate::advance`, `Gate::candidates`): record the host and the shard it gained and escalate to `{escalation_owner}`. `gate.release` in `status.json` prints, from format 11 on, the installed color as `color` and the colors recorded done as `done`; a color of the release's color order that is neither is still to run. A `Rollback` for a later color of the release waits for that
  escalation's answer. That wait has the same bound, counted from the escalation's record: past `{wave_progress_us}` with no answer, the procedure ends with the later color unsent and the rollout partial, and records the host, the shard and the unanswered escalation. A later run of this procedure sends that color only behind the escalation's answer. This bound and the bound of a refused `HostMove` read the gate's clock, on which this step's other timeouts run: the zone loop's elapsed clock, in microseconds, which never steps back and counts suspended time. A count does not carry across a controller restart or a rebuilt gate, whose clock may be another host's or another boot's: the new run starts it again from its first reading of the standing refusal or escalation, and the earlier refusal's record stands as evidence, so each restart lengthens the wait by up to one bound. A restart in place moves that shard's owner to the earlier artifact only through a
  `Rollback` of another release id under step 2. Where the shard's record names an enrolled standby whose host runs the earlier artifact or belongs to a color that stands behind the installed one in the release's order, whose wave is still to run, a handoff of the shard by [RB-handoff](RB-handoff.md), under that runbook's own checks, is the escalation owner's other path, and a send for a later color waits until that transfer has settled onto that standby. The read of the build that the standby's host runs, and that its supervisor would start, for the process that takes the shard: `TBD - BLOCKS EXECUTION`. The condition is read on the transfer's target, which the gate takes from the record's standby at the tick that admits the handoff (`Gate::handoff`), and RB-handoff step 2 marks a handoff that must reach a named standby `TBD - BLOCKS EXECUTION`, a mark this path carries: read the admitted action's target, and where it is another standby than the one read here, the path ends there and the escalation stands, with that target recorded. Where the admitted handoff ends with no transfer, at a refusal, an `Abandon` or an outcome unresolved at RB-handoff's bound, the path ends there the same way, with the shard and the action's state recorded.
  The order at the controller's start is that of [RB-wave](RB-wave.md) step 3: a controller that finds the loop
  it serves with no open phase, a loop in a new process or one never opened, first opens the deploy phase, naming the gate before it read or unread as the rule below states (`Predecessor`), and rebuilds it from its action log, its standing moves and the whole last `ZoneLoop::handover` reading, passed unfiltered (`ZoneLoop::open_deploy`, then `ZoneLoop::rebuild_deploy` until it succeeds or the rebuild rule of that step ends the replay of its log), and sends a command or moves a host outside the gate only behind a rebuild whose success its record holds; where that rule ends the replay with no such success, it sends neither and escalates. A rebuild that the gate refuses `Conflict` for a logged row outside the record takes one of the two ways on of [RB-wave](RB-wave.md) step 3 only where the controller's record shows that way's condition, and otherwise the controller sends no further rebuild and escalates. A controller that restarts and finds the loop's phase still open does not open it again: an open over a gate with no halt replaces the gate, and a rebuild then gives it the wave and the verifications that the handover holds; an open over a latched halt keeps the gate with its wave and its rows and returns it to its rebuild wait (`Gate::succeeding`), but for the presumed halt of a gate whose first rebuild never succeeded, over which the open gives a new gate that holds that halt alone ([RB-wave](RB-wave.md) step 3); it keeps the live gate, rebuilds the phase from its log, once more at most as the replay rule below bounds it, with no row brought into line with the gate where its record holds no successful rebuild of that gate, and otherwise reconciles its log with the gate's unreleased actions only where its record tells a gate that forgot rows of the log from one that never took it, escalating where it cannot. The controller passes that open a `started_s` strictly above every one an earlier loop of the zone opened
  with, and leaves the successor closed and escalates where it cannot establish such a value. The controller reads whether the phase is open from its own record and from no
  published status, sends no command and no rebuild as a probe, passes the open `Read` where no gate of the zone stood before and where its record holds the earlier gate's last state, a reading of `ZoneLoop::deployed` in another state than `Held` with `rebuilding` and a present `ZoneLoop::handover` record taken behind the earlier loop's last deploy phase with no `ZoneLoop::actuate` behind it, so that the successor's gate opens with that record's halt or with none, passes it `Unread` behind every other end of the earlier loop, one whose `ZoneLoop::handover` gave no record among them, since a published status shows no halt that the deploy phase behind its survey latches and the read that shows whether the lost gate latched one is `TBD - BLOCKS EXECUTION`, so that the successor's gate opens halted under the reason `halted`, admits and delivers nothing until a `Resume` or a `Rollback` that it installs and pages `wave-halted` to [RB-wave](RB-wave.md) step 5, while its loop gives hosts their roles again behind the rebuild, ends each action that the rebuild restored under that halt by an `Abandon` under that runbook's step 7, or step 5 for a restart, or records why the gate sends it again or that RB-wave step 5 leaves it to its evidence, which the `Resume` then waits for, ahead of the `Resume`, and rebuilds an open phase that its record holds no successful rebuild of
  before any command or move,
  each as [RB-wave](RB-wave.md) step 3 states. The controller writes each `Resume` and `Rollback` into its record
  ahead of passing it to `ZoneLoop::command`, and where that record cannot show every such command passed to a
  lost gate, as behind a gap in its sends, it reads the lost gate's cause as unknown. A `Resume` or a `Rollback` that still waited in the loop's queue at a reopen counts as sent to the gate that reopen installed, as [RB-wave](RB-wave.md) step 3 states. A controller that keeps running holds a reopen to the reopen rule of [RB-wave](RB-wave.md)
  step 3 as that step states it, each reading that it counts as no reading included, and this step restates its
  frame alone: a reading counts only where the controller takes it behind the loop's last deploy phase, from `ZoneLoop::deployed`, under the deploy phase that gave that outcome or the survey that wrote it, counting no command decision from an outcome a survey wrote and no reading from an outcome whose source its record cannot name, since a `ZoneLoop::actuate` that ran no deploy phase leaves the cached outcome as it found it and a survey that did not read whole writes one with no decision in its place, or from the status of a survey taken behind that phase, with no `ZoneLoop::actuate` between the reading and the reopen that its own record of the loop's calls from that actuation on shows, a state of `Held` with
  `rebuilding` counts as no reading, and where no reading can count the phase stays as it stands. Behind an outcome that a survey or the deploy phase of the next `ZoneLoop::actuate` displaced before its record took it, or whose source its record cannot name, the controller counts that outcome's decisions as unknown, reads the gate's unreleased actions from the loop (`ZoneLoop::unreleased`) behind the survey or the deploy phase that displaced the outcome and ahead of the loop's next `ZoneLoop::actuate`, writes into its log each action of that read that the log lacks, under its logged admission time, marks released each row of the log that the read lacks where its record shows that this gate took the row, makes that entry ahead of the loop's next `ZoneLoop::actuate` behind a displacing survey and at once behind a displacing deploy phase, which can already have sent the action, with no further command passed to `ZoneLoop::command` and no reopen sent ahead of that entry, and goes on, as that step states: no step orders a stop of the loop's `ZoneLoop::actuate` for such an outcome, since a loop that runs no actuation gives no shard a host. It
  records each rebuild as
  the move rule above states and rebuilds the phase, with the same log rows, logged times and move identities and once more at most as the replay rule below bounds it, where its record holds no successful rebuild of it or a refused rebuild behind its last successful one, on that record and whatever state the gate reads, since a rebuild whose result it does not hold can have succeeded, and its gate then reads as a rebuilt gate reads, which through the loop's warm-up can be `Held` with `rebuilding`, the state a gate behind a refused rebuild reads. That replay stands under the limit of the move rule above: where its record cannot rule out that a `Start` or a `Rollback` installed under another release id behind the unresolved rebuild, as where it holds no entry written ahead of a `Start`'s call, the controller reconciles its log with the gate's unreleased actions only where its record tells a gate that forgot rows of the log from one that never took it, on a reading that still holds at the `ZoneLoop::rebuild_deploy` call as the move rule above states, and otherwise sends no replay and escalates. A replay that the gate refuses leaves the phase in its rebuild wait, and a repeat of it meets the same refusal while its cause stands, the gate's rows, moves, recorded owners and installed release, and a log that would take its handoff receipts past their bound, among the causes, which a reopen over a latched halt keeps; [RB-wave](RB-wave.md) step 3 states the way on for the receipts and for a record refused `Unfit`. Behind a replay whose result the record does not hold it records what `ZoneLoop::rebuilt` answers, `Some(true)` for a gate that stands rebuilt and `Some(false)` for one in its rebuild wait, and takes the end below on either answer, since that replay can have succeeded and the answer names no log that the gate took. In either case it sends no third rebuild of that log and no command, moves no host outside the gate and escalates. A later rebuild of that phase goes out only on that escalation's answer, once, with the input that the answer changed and `{approver}` recorded, as [RB-wave](RB-wave.md) step 3 states. The two branches on from that escalation are the `Length` branch and the `Unfit` branch of [RB-wave](RB-wave.md) step 3: behind a `Length` refusal that the gate's own readings ahead of its first rebuild caused, or an `Unfit` refusal of the record under the gate's bounds, `{approver}` may have the phase opened again once, over a gate with no halt and for `Unfit` under bounds the record fits, under [RB-wave](RB-wave.md) step 3's precondition on such a reopen, and rebuilt ahead of the new gate's first tick, once the other queued commands are accounted for; where the phase holds a latched halt the reopen keeps the gate's readings, so that branch is closed there and the way on is a successor, as that step states. It sends no rebuild to a gate whose
  last rebuild succeeded, which reads a latched halt ahead of the loop's warm-up (`Gate::advance`): a counted
  reading of `Halted` that such a gate reports takes [RB-wave](RB-wave.md) step 5's path at once, as below,
  while the warm-up still runs, and a deploy phase behind that rebuild that reads `Held` with `rebuilding` shows
  the warm-up, or a zone host that the directory has not retired with no report the loop accepted, and no
  latched halt. Where a reading that counts shows
  `Halted`, it reopens no phase until that halt's cause is repaired and `{approver}` agrees, on a reading that
  still counts at the reopen, a halt that a later reading shows taking that path of its own, and before that
  reopen it takes each action that the halt withheld out of the log it gives the
  rebuild or records why it sends it again, as that step states. The loop holds the halt in code beside this
  rule: a reopen installs a new gate that keeps the halt the gate it replaces latched (`Gate::succeeding`) until a deploy phase of the new gate decides a `Resume` `Accepted` or installs a `Rollback`; a `Rollback` that the gate refuses, or answers `Accepted` with no install, as a copy of the highest command it decided or for an earlier color, installs nothing and leaves the halt (`Gate::ordered`, `Gate::start`). Over a latched halt the new gate is the gate it replaces in its rebuild wait and, behind its rebuild, answers each command as that gate would behind an `Abandon` of each row that the rebuild's log leaves out, as [RB-wave](RB-wave.md) step 3 and [the code at that step](RB-wave.md#the-code-at-step-3) state. The first rebuild behind that reopen that succeeds ends each unreleased action that its log leaves out as an `Abandon` ends it: the row stays abandoned, but for a handoff that reads complete on the first fitting tick behind the rebuild, whose row that tick releases as verified ([RB-wave](RB-wave.md) step 3), and a canary so ended stays its release's canary, so that release admits no further restart and the way on is a `Rollback` of another release id. The loop refuses a reopen over a latched halt under a host cap or a handoff cap below the gate's own, or under a wider spacing, and the operator then reopens under the gate's own caps and spacing, which keeps the gate and its wave, or ends the halt and then reopens, which gives a new gate that takes the controller's record, under the precondition on a reopen over a gate with no halt and with `{approver}`'s approval, as [RB-wave](RB-wave.md) step 3 states. A reopen over a latched halt clears neither the refusal of a name past the bound nor the gate's recorded owners. A `Resume` decided `Accepted` and then a reopen clears the first alone: the new gate takes the recorded owners back with the record ([RB-wave](RB-wave.md) step 3). A loop whose configuration names the controller gives no host a new role and flips no replacement
  from its own start until that rebuild has succeeded, and a loop whose configuration names no controller
  refuses the open `Unserved`: the controller serves no such loop and moves no host of its zone outside the
  gate. From that refusal the loop gives no host a new role and flips no replacement for the rest of its
  process, which alone holds that state; the remedy is a start of the loop under a configuration that names
  the controller, and a zone leaves that configuration only while the controller's record holds no standing
  move ([RB-wave](RB-wave.md) step 3). The evidence that the loop's
  configuration names the controller is `TBD - BLOCKS EXECUTION`.
- **Expected invariant:** no generation, attempt or fence goes back; no volume is created.
- **Timeout:** as that runbook, with a `Rollback` in place of a `Start`.
- **Deviation:** as that runbook.
- **Retry or reconcile:** as that runbook.
- **Rollback or roll-forward:** roll forward.
- **Evidence:** as that runbook, and both lists and the shard record read, with its `directory_version`,
  its shard list and each record's format, as read ahead of each `Resume` and ahead of each move of a host
  outside the gate; for a `Resume` withheld at that read, the stop it met and each host the wave had restarted
  toward the earlier artifact; for a wave that a check ahead of a move takes to step 2's end, the stop it met and each host
  the wave had restarted; and for a host that gained a shard in a color recorded done, the host, the shard and the escalation; and for a host kept in place past this step's timeout, the host, the digest it last reported or that none could be read, the withheld move and the escalation; and for a refused `HostMove`, the host, the refusal's reason and the controller's recorded time of the first refusal on the gate's clock, and past the bound or at a refusal that stands for the gate's life the withheld move, the partial rollout and the escalation; and for an accepted move, the list's reading of its time, flag and refusal behind the gate's latest tick ahead of the restart's start, and for one kept from its start past this step's bound, the host, the move's identity, the first and the last such reading with the time of each one's tick, the move's record as withheld or as unresolved with what the controller's record shows of the host's restart, the partial rollout and the escalation; and for a later color left unsent past this step's bound, the color, the host, the shard and the unanswered escalation. For each `Resume` and each such move, keep the format comparison record and the
  proof of the current deployment as checked ahead of it, and for a move the digest the host reported, or the
  check that withheld the `Resume` or kept the host from moving. For a wave that the read of the lists
  and the shard records takes to that end, the stop it met, the shard and its stored format where a stored
  record met it, and each host the wave restarted toward the earlier artifact. For a wave that a restarted
  owner found on a build other than the earlier artifact takes to that end, the owner, the build it ran and
  each host the wave restarted toward the earlier artifact. For each wave that this step takes to step 2's
  end, also what step 2's Evidence field names for an installed wave under that end: the dispatch stop, the
  escalation, the suspension's readback or that none could be had, the reading that ended the block and the hosts
  restarted up to it.

## Rehearsal (game day GD-13)

GD-13 submits two rollbacks: first one whose artifact cannot read the present formats, then a compatible one.
Both releases first pass step 1's format comparison record check, then its reads of the two lists:
the list of the builds that ran against `{store_table}` and the list of the builds that attached a device of
the zone, each with every build's declared format set (step 1's precondition; the record that holds either list
reads `TBD - BLOCKS EXECUTION`). If the format comparison record check fails, a fresh digest lacks a verified set, a list, the receipt
read range of a reconciler of the zone or a shard record's format cannot be read, or a stop on a list or on a retained shard record's format holds, stop the drill at step 1 and submit nothing. The exception of step 1's deviation covers only a failed
compatibility comparison between the two builds. For the first release, keep the format comparison record
from RB-activation step 11 with all the listed set-to-artifact comparison results, the release id, target digest
and whole format list. This evidence satisfies the drill's format comparison record check if every entry
matches its artifact; the failed compatibility comparison still blocks activation. For the first release, step 1's compatibility comparison is the drill's reach: it
shows the family and the direction that fail. The drill then goes on to step 2 on purpose, under step 2's
approvals, its format comparison record check, its current deployment check and its read of the two lists, to observe the gate's own decision, `Refused(Incompatible)`.
The drill counts that refusal only where its detail names a host, the hosts' comparison (`Detail::Incompatible`). Ahead of the submission it judges the first artifact against the declared set of the zone's running reconciler build in the seven rows that the gate's own comparison reads at a `Rollback` (step 1): an artifact that fails there is not submitted, since the gate refuses it on its own build (`OwnReads`, `OwnWrites`) and the hosts' comparison stays untested.
The first submission carries a release id the gate has neither installed nor holds a restart of, and it goes out
only where the gate holds no unfinished wave, no latched halt and no unreleased action and the controller has no
command undecided (`gate.state` reads `Idle` or `Done`; the readback of the unreleased actions and of each
command's decision is `TBD - BLOCKS EXECUTION`): the gate answers a copy of the highest command that it decided by that command's first answer, and a rollback of an earlier color of the installed release `Accepted`, ahead of its format check (`Gate::ordered`, `Gate::start`), and an `Accepted` there
shows nothing of the formats.
The gate decides on the reports that are fresh at the tick that takes the command, so that refusal holds only
while the report of the host whose build fails the comparison is fresh at that tick; where it is not, the gate
decides without that build: the decision can read `Accepted`, where the gate installs the drill's release and
clears a latched halt, or `Refused` for another reason, in the order the gate checks them: `rebuilding`,
`authorization`, `digest`, `busy`, `store` or `order` (`Gate::start`).
So the first artifact is submitted only behind three showings, each a readback this guide marks
`TBD - BLOCKS EXECUTION`; without any one of them, the first artifact is not submitted and the drill ends at
step 1. The first: at every tick from the submission through the last tick that can take the command, the fact of
that host, the drill's witness, stands in the gate's view of the zone, is fresh and its report names the
incompatible digest, so that the gate reads that digest for that host at whichever tick takes the command. The
gate's view holds the hosts the directory has not retired (`ZoneLoop::gate_view`): a host retired from the zone
is no witness, however fresh its last report. A fact is fresh where the loop has accepted an
advance of the host's
reports, the host's silence on the loop's clock lies within `fresh_periods` times `report_period_us`
([RB-wave](RB-wave.md)), and its evidence reads no conflict. A witness that is stale at an earlier tick, which
can take the command, and fresh again at the last one does not meet the showing; a fresh report that names no
digest is skipped and not compared.
The second: the format set the release lists for that digest equals the set the build of that digest declares.
The third: the format set the release lists for the target's digest equals the set the target's build declares.
Step 1 reads both showings in the format comparison record for the drill's release. The record must show
that each listed set equals its own artifact's declaration even where the two builds are incompatible. The gate
compares the release's sets and reads no artifact.
Behind those three showings the submission is safe to make: the gate checks the format sets before it installs
the release, so the refused command admits nothing, no host restarts toward that artifact, and the gate's state,
a latched halt and an installed wave included, stays as it was (`Gate::start` in `failover/rollout/gate.rs`).
Step 2's deviation then ends the procedure for that artifact.
Only a decision read as `Refused(Incompatible)` whose detail names a host completes the first submission: one that the gate's comparison with its own build gives, ahead of any host, does not. Every other outcome ends the
drill there, with the first artifact not sent again and the second not submitted: an `Accepted`; a refusal for
another reason, which is no refusal of the formats (`rebuilding` and then `authorization` are decided ahead of
the format check, `digest` at it for a set the release lacks, and `busy`, `store` and `order` behind it, so one
of those three shows that every fresh report passed the check); and a decision that cannot be read. The drill
then
ends by the abort of the restoration that the game-day catalog's entry GD-13 states, in that restoration's order.
First the deploy dispatch for the zone is stopped at the controller ([RB-emergency-stop](RB-emergency-stop.md)
step 1), and then the reconciler's actuation, so that the gate admits and delivers nothing more and decides no
command. Then each command the controller sent is listed with its decision, a command with no decision read
counting as queued, and each delivered request's outcome is read. Actuation starts again only after those reads,
with no sent command left queued and the drill's authorization lapsed with dispatch still stopped. Only then are
the unreleased actions of an installed wave abandoned (RB-emergency-stop step 2) and each accounted for (its
step 4). Where a sent command's decision stays unread, that command counts as queued and the order stops there:
actuation is not started again, also where a restart of the reconciler's process has emptied the loop's queue,
and RB-emergency-stop's step 2, whose precondition asks the decision of every sent command read, is not entered.
Dispatch stays stopped and the operator escalates to `{escalation_owner}`; what settles such a command without
its decision is `TBD - BLOCKS EXECUTION`. RB-emergency-stop's step 2 by itself waits for the end of the authorization the gate holds, which a `Rollback` or a `Start` sent before the stop can install later than the `until_us` that step 1 recorded,
with actuation running, where a restart can still be delivered: in the drill it runs only inside this order
(step 2's deviation). Do not go on to step 3.
The second, compatible artifact runs steps 1 to 3 as
written. Outside this drill an operator never
submits an artifact that step 1 shows incompatible.
