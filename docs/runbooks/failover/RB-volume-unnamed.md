# RB-volume-unnamed: a displaced volume stranded by a crash

| Row | Content |
| --- | --- |
| Owner | `{runbook_owner}` |
| Revision | 42 |
| Status | DRAFT |
| Outcome | The stranded volume reads retired, the receipt its count latched is released, and the zone's later losses are judged on their own evidence again; or the procedure ends at an act marked `TBD - BLOCKS EXECUTION` or at an escalation, with the volume recorded as it is. |
| Applies to / excludes | A volume whose record is short of retired, which EC2 lists impaired or lost, and which no shard record names active or spare and no pending replacement receipt names created (a receipt is pending while its request's generation is above its shard record's, whatever reach that record states): the displaced volume of a flip that committed and whose retirement did not finish, the displaced volume of a completed generation change of a single-reach shard that its own record names, or a volume that a create left `Provisioning` with no receipt to record it ([RB-orphan-cleanup](RB-orphan-cleanup.md) names that class and holds the delete of a retired volume). A volume that [RB-correlated-hold step 2](RB-correlated-hold.md#step-2-read-the-held-receipt) names by its shard's receipt is in scope whatever EC2 lists it as: the created volume of a receipt at or below its shard record's generation, which refuses that shard's replacement until the volume reads retired. Excludes an orphan that no volume record holds (the orphan cleanup procedure [RB-orphan-cleanup](RB-orphan-cleanup.md)), and the volume of a replacement create still in flight: one whose `kestrike:create-token` names a generation above its shard record's, or the generation and attempt of a receipt that reads `Issued`. The loop's retry of that create records the volume only where the receipt is pending, its request's generation one above the shard record's (`replace` in `failover/zone_loop/replace.rs`, `pending` in `failover/zone_loop/plan.rs`); a receipt at or below its shard record's generation gets no retry, and the call that settles its token, `Reconciler::create_replacement`, has no production command (step 2's Deviation). A volume that a create left `Provisioning` is in flight only while its shard's receipt reads `Open` or `Issued` at the token's own generation and attempt: once that receipt has moved past the token (step 2), no retry records the volume, and it is in scope whatever generation its shard record reads. |
| Entry conditions | Alarm `volume-unnamed`, or `unnamed_volumes` above 0 in `status.json`, or the referral of [RB-correlated-hold step 2](RB-correlated-hold.md#step-2-read-the-held-receipt), which names the volume by its shard's receipt. |
| Global abort | A shard record names the volume active or spare, or a replacement receipt whose request's generation is above its shard record's names it created; or the shard's replacement receipt reads `Open` or `Issued` under the token's generation and attempt; or the volume's create token names a generation above its shard record's, unless a create left the volume `Provisioning` and that shard's receipt has moved past the token (step 2); or, before step 3 has started for this volume, its record already reads retired. A retired record after step 3 began is the partial result that step 3's retry settles, with the same shard and volume. |
| Required access | `{state_dir}`; `{store_read_role}`, with the scan of `{store_table}` that step 1 runs; `{ec2_read_role}`; `{directory_file}` on `{reconciler_host}`, for its list `disks` (step 1's Deviation); for step 1's own read of the volume listing, the sudo rule on `{reconciler_host}` that [RB-control-plane](RB-control-plane.md)'s Required access row names, which allows exactly `/usr/local/bin/kestrike-reconciler verdict --config {config}` as `{reconciler_user}`, and without which step 1 classes the two listings by its own sentences. The retire and release commands' access, and the read of the provider's audit record that step 2's receipt test needs: `TBD - BLOCKS EXECUTION`. Step 3's lab word `kestrike-owner retire` is no such command: it takes a lab build of `kestrike-owner`, on the lab host that built it alone ([RB-activation](RB-activation.md)), and the user that owns the state directory its configuration names, and a default build refuses it. The decoder `kestrike-record`, for each store record that this runbook decodes: built from `main`'s head and put on `PATH` as [reading a store record](README.md#reading-a-store-record) states, on a host that holds the native SPDK install the crate links. A host with no such install runs a copy of that build where it holds the shared libraries that section names; on a host that lacks one the read stops, as that section states. |
| Decision authority | `{oncall}` requests both acts; `{approver}` approves each. |
| Highest effect and overlays | IRREVERSIBLE, TWO-PERSON-REQUIRED (steps 3 and 4) |
| Execution ownership | `{oncall}` executes; `{approver}` observes steps 3 and 4. |
| Verification | The volume step 3 retired reads retired and has left the unnamed set: `unnamed_volumes` fell by one on a complete tick. Once every candidate of step 1 has gone through steps 2 to 4, a repeated step 1 on a complete tick lists no candidate; the count can stay above 0 for a volume step 1 dropped, such as the active volume of a shard the directory file omits. No shard of the zone reads `ReplacementHeld` on a retired volume's account. A path that ends at an act marked `TBD - BLOCKS EXECUTION` or at an escalation, step 2's stop for a volume whose record names no shard included: the volume record reads as before, short of retired, the count still includes the volume, and the escalation is acknowledged. |
| Escalation | `{escalation_owner}` |
| Entry points | `volume-unnamed` (ticket). |
| Evidence | The volume id, its record before and after, the receipt before and after, in `{evidence_store}`. |

## What the code does

The loop retires each displaced volume right after the flip it committed, keeps the volume in its process memory,
and schedules a retry of a failed retirement on each later actuation: the retry writes where a write is left at
its turn and the shard record names another active volume (RETIRE-DISPLACED in
`failover/zone_loop/replace.rs`). A restarted loop starts with empty memory, so a displaced volume whose
retirement the earlier process did not finish stays recorded active and named by no shard. While it lists impaired
or lost it counts beside every loss of the zone (CORRELATED-HOLD): from the next loss in the zone, that loss reads
`ReplacementHeld` with the blocker `CorrelatedHold`. A receipt of an earlier replacement can still record such a
volume as created. The loop names a receipt's created volume only while the receipt's generation is above the shard
record's, at every reach. A receipt at or below its shard record's generation therefore leaves
its volume unnamed, and that receipt refuses the start of a later replacement of its shard until the volume reads
retired (SUPERSEDED-RECEIPT in `failover/zone_loop/replace.rs`). A displaced volume that stands in the list `disks`
of the directory file is the exception to the empty memory: the first survey behind each version of that file that the
loop admits reads the record of each listed disk, and a loop that actuates takes such a volume up again and retires it
with no act of a person.
`zones.unnamed_volumes` counts such volumes on a complete tick
and reads null when the tick's store reads or volume listing were incomplete (`zone_loop/observe.rs`). A stranded volume that lists healthy is not counted.
The row `volume-unnamed` fires once, at the third status in a row whose `zones.unnamed_volumes` counts a volume,
and fires no second time while each later status counts one; a status that holds no count beside
`zones.flags.store` or `zones.flags.volumes` false is skipped, and the row fires again once a status has ended
the firing, as one that counts none with both flags true does (`run` of the reference evaluator in
`failover/report/alarm_tests/mod.rs`).

A replacement create writes the new volume's record before its receipt names the volume:
`Reconciler::create_replacement` asks the provider under the receipt's token, creates the record in state
`Provisioning` (`Reconciler::provision`), and only then moves the receipt from `Issued` to `Created`
(`failover/reconcile.rs`). A create that stops between the two writes leaves a record short of retired beside a
receipt that still reads `Issued` and names no volume, so a listing that reads the volume `creating` or `error`
counts it as unnamed too. That volume is not stranded: the retry of the create, under the same token, gets the
token's volume from the provider and records it in the receipt. Over a retired record that retry would refuse
`Conflict` on every repeat, the receipt would stay `Issued`, and no later replacement of the shard starts over
an `Issued` receipt. So for a volume record short of active, `Reconciler::retire` reads the receipt of the shard
the record names, after its check of that name, and refuses `Conflict` before any write while that receipt reads
`Issued` (RETIRE-AFTER-ISSUED-CREATE in `failover/reconcile.rs`). An `Issued` receipt names no volume, so the
act cannot tell the volume of that create from another one: beside an `Issued` receipt it refuses every volume
short of active that names the receipt's shard and that the shard record names in no role, until the create's
retry has recorded its volume. A record at or past active, as a flip leaves the volume it displaces, meets no
receipt read. Step 2's read of the receipt stays the procedure's own check ahead of the act.

Once EC2 has dropped the token, the next retry can make another volume, and the receipt records at most one of the
token's volumes; where it records another than the first, the first keeps its `Provisioning` record with no
receipt to record it. No later retry records it: the create step returns the
volume a `Created` receipt records and calls no provider (`create_at` in `failover/reconcile.rs`), and a receipt
keeps its generation and attempt or raises them and keeps the volume an attempt recorded (`Receipt::succeeds` in
`failover/loss.rs`). The first volume counts as unnamed while it lists impaired or lost, as a displaced volume
does, and it counts beside the loss of its own shard too, once that shard's receipt reads other than `Issued`: a
shard's own volumes are its active volume, the volume its pending receipt records and, while that receipt reads
`Issued`, the one volume whose `Provisioning` record names the shard (`judge` in `zone_loop/observe.rs`). The loop
then latches that shard's
pending receipt held (`hold_due` in `zone_loop/plan.rs`) and waits on it (`replace` in `zone_loop/replace.rs`),
so the flip that would raise the shard record to the token's generation waits for the release of that hold.
Steps 2 to 4 therefore take such a volume once its shard's receipt has moved past its token, whatever generation
the shard record reads: step 3 retires it, and step 4 releases the receipts its count latched, its own shard's
among them.

`Reconciler::retire` reads the volume record and the record of the one shard it is given, and for a volume
record short of active that shard's receipt, as the paragraph above states. For a shard of single reach it reads
the receipt for every volume record short of retired, and refuses `Conflict` while the receipt for the next generation reads
`Issued`, records the volume or can still adopt it. There it writes the shard record back at the version it read and
then the volume's retired state, and a record that reads retired takes no write. It refuses `Named`
while that shard names the volume, and then refuses `ForeignVolume`, before any write, unless the volume record
names that shard (RETIRE-UNDER-NAMED-SHARD in `failover/reconcile.rs`). A volume record names a shard where
its create or a flip wrote it: a create names the shard of its receipt, of its successor write or, for a shard's
first volume, of the shard record that follows it (`provision_first`, which `Reconciler::create_first` calls ahead
of the coverage pages and of that record), and a flip names its shard on the
volume it displaces where that record names none and activates only a spare whose record names that shard
already. So the record of a stranded
displaced volume names the shard that displaced it, `retire` under any other shard writes nothing, and a shard
typed by hand cannot retire a volume that a flip of another shard made active. A record that names no shard is
refused under every shard: no retire act exists for it. That is a record that a build ahead of the creates'
naming stored: the record of a shard's first volume that no
flip displaced, which its shard names active, and of a replacement whose create finished under a build that
names no shard, which no flip activates. A shard of single reach (`Reach::Instance` or `Reach::Attached`)
displaces its volume with no flip, so a first volume whose record names no shard keeps no name behind it
([RB-retirement](RB-retirement.md#a-single-reach-shard)). A successor of single reach names its shard from its
create, and `retire` takes it once a later generation displaced it. The name is no permission to retire: steps 2
and 3 keep their shard and receipt checks, their approvals and their command gate. No flip activates a replacement whose record names no shard:
`Reconciler::add_spare` names no volume spare whose record names another shard or none, and the flip refuses
`ForeignVolume`, before any write, a spare that its shard record names and whose record names another shard or
none (NAME-UNDER-NAMED-SHARD). The check reads the volume's own record and
no other shard's record. It does not show that no shard record names the volume: `Reconciler::create_shard`
names a volume under the witness of its own flow's create, a writer of the store that reads no volume record
can name any volume in a shard record, a shard record can name a spare that a build without the check of
`add_spare` named, and the `kestrike:create-token` tag is the
volume's own text, which can be stale or copied from another volume. So the proof that no shard names the
volume stays a read of every shard record and receipt of the store table, the ones of a shard the directory
file omits among them.

`Reconciler::retire` and `Reconciler::retire_spare` refuse a volume that names no shard and that the shard record
names in no role. `Reconciler::retire_spare` also refuses a spare that the shard record names, short of retired,
whose record names another shard or none: an admitted request for it returns `ForeignVolume` before any write,
since a first volume of an earlier build that another shard serves names no shard until a flip of that shard displaces it
(ACTIVE-NOT-RETIRED in `failover/reconcile.rs`). It removes and retires a named spare only where the volume record names that shard
too. A named spare whose record already reads retired it clears from the slot whatever the
volume record names. A shard of single reach takes no spare.

A spare that the shard record names, short of retired, whose record names no shard has no retire act, no
abandon and no flip in this build. The loop's rejection of it, its abandon of it, once it lists lost, and its
flip to it each raise `Step(ForeignVolume)` with no store write. A loop that actuates (`ZoneLoop::actuate`)
counts each of these refusals in `zones.events.errors.foreign-volume` of its status, whose unit in
`failover/report/status_contract.json` lists every refusal that count holds. The reconciler service of this tree
surveys only (`ZoneLoop::tick`): it runs none of these steps, and its sealed status counts none of these
refusals. The spare's receipt stays `Created`, so no next attempt
opens for the shard, and the loop flips the shard to no spare. While that receipt reads pending and unheld it keeps
one unit of `replacements_inflight_max`, so at a limit of 1 no other shard of the zone starts work that needs a
free unit, and the shard's `Replace` step still counts as a designation for the deploy gate, which holds the
handoffs a designation holds. A named spare that already reads retired is cleared by one settling write; where
that write's reply is lost, the retry refuses `ForeignVolume` and an abandon that waited on it does not move
the receipt. A restarted loop holds no rejection of it, and once the spare's listings read clean its flip
refuses the spare on the spare's record, as above. Collect the shard record, the volume record and the
receipt with their versions, leave the volume as it is, and escalate to `{escalation_owner}`. This build has no
command that clears the slot and moves the receipt.

On this tree the loop retires only the displaced volumes in its own memory, through `ZoneLoop::actuate`, which no
production command calls, so the operator retires a stranded volume by the steps below (`Reconciler::retire`). The
displaced volume of a shard of single reach comes to them only where step 1's Deviation sends it on.

An owner can still run on the volume that `retire` is given. While the shard record names the volume active, the
act refuses `Named` and writes nothing, so it retires no volume that the shard's own owner serves. Behind a flip it
writes, whether or not the displaced owner has stopped. That owner's next poll that reads the shard record is
deposed by it, with or without the retired state: it ends its I/O and requests nothing. A poll whose shard read
fails deposes the owner only behind the retirement, by the volume record's state (`judge` in `failover/poll.rs`).
The write also ends each live attach that binds an instance in the volume record (RETIRE-ENDS in
`failover/reconcile.rs`), and it detaches nothing. The owner that serves the shard on another volume keeps its
tenure: the settling write stores the shard record as it was, a spare slot that named the volume aside, one version
on. A write that this owner made over an earlier read is then refused on its version condition, and its duties read
the record again (`stepped` in `host/duties.rs`).

### Step 1: Find the stranded volume

- **Effect:** READ-ONLY
- **Precondition:** `unnamed_volumes` above 0, or a referral of RB-correlated-hold step 2.
- **Target proof:** the zone `{zone_name}`.
- **Action:** a volume that a referral names is a candidate whatever it lists: leave the two listings and the
  class out for it and begin at the read of every shard record below. For the count, list the zone's cache
  volumes that read impaired or lost, as the loop classes a listed volume
  ([RB-correlated-hold step 1](RB-correlated-hold.md#step-1-list-the-zones-impaired-and-lost-volumes) states the
  rule). A volume in state `error` reads impaired or lost whatever its status checks read. In every other
  state, status checks `insufficient-data`, or a volume the status listing leaves out, read no value,
  and such a volume is no candidate. Among the volumes with a value, state `creating`, `deleting`
  or `deleted`, or status checks `warning` or `impaired`, read impaired. A candidate can therefore list
  `in-use` or `available` under `warning`, or `creating`, `deleting` or `deleted` under `ok`: state `error` and
  status `impaired` are two of the listings that count and not the whole class. Make the two listings:
  `aws ec2 describe-volume-status --profile {ec2_read_profile} --region {region} --filters Name=availability-zone,Values={zone_name}` and
  `aws ec2 describe-volumes --profile {ec2_read_profile} --region {region} --filters Name=availability-zone,Values={zone_name}`
  (a shard's first volume can carry no `kestrike:layout` tag, so the listing is not filtered by tag). The form of
  [joining the zone's two volume listings](README.md#joining-the-zones-two-volume-listings) makes both listings and
  prints them joined by volume id, one line a volume.
  The service's own read prints that class for each listed volume, where the sudo rule the Required access row
  names is at hand: `sudo -u {reconciler_user} /usr/local/bin/kestrike-reconciler verdict --config {config}` on
  `{reconciler_host}`, run and captured as
  [RB-control-plane step 2](RB-control-plane.md#step-2-confirm-static-behavior-during-a-control-plane-outage)
  states. Each volume line reads `volume=<id> state=<state> status=<status> verdict=<Available|Impaired|Lost|none>`,
  and the lines name every volume of the account in the zone, as the two listings do. The candidates are the
  lines that read `verdict=Impaired`: one run holds one observation, so a lost volume prints `Impaired` as well
  and no run prints `Lost`. A line that reads `verdict=none` is no candidate. A first line that reads
  `volumes=incomplete` carries no volume line: it names no candidate and shows no volume healthy. Take
  candidates only from a run that exits 0 and whose volume lines count to the `listed` of its first line: a
  standard output that took a part of the report can end at a line's end. The command
  opens no store record, so it names candidates and proves no volume unnamed; the store reads below decide
  that. Where the rule is not at hand, leave the run out and class the joined listing by the sentences above.
  Read every shard record and every replacement receipt of the store table once for this pass
  ([reading a store record](README.md#reading-a-store-record)). List their keys from the table itself, to its
  last page, with the scan of
  [RB-orphan-cleanup step 2](RB-orphan-cleanup.md#step-2-prove-the-target-by-the-stores-records), and not from
  the directory file or from `status.json`: both hold the shards of the current directory alone, and the store
  keeps the record and the receipt of a shard the directory omits. Collect the named set over all of them, as the
  loop does over the directory's shards (`fn created` in `zone_loop/observe.rs`): the volume ids the shard
  records name active or spare, and the created volume of each receipt whose request's generation, the
  receipt's `generation:` line, is above its shard record's `generation:`. Drop the listed candidates in that set,
  then read the volume record (`volume#<volume id>`) of
  each remaining candidate. Run the scan as that step writes it and add no option to it. A scan that fails, that
  ran with an option added, or whose output is cut short (it carries `NextToken` or `LastEvaluatedKey`), an
  incomplete read or an undecodable record proves no volume unnamed.
  Of the remaining candidates keep only those the loop counts (`count_unnamed` in `zone_loop/observe.rs`): those
  whose record reads short of retired. Drop a candidate the store holds no volume record for. It is another
  workload's volume, an orphan, or the volume of a create that has not written its record yet, and
  [RB-orphan-cleanup](RB-orphan-cleanup.md) tells those apart by the volume's token tag and its shard's receipt.
  Drop a candidate whose record reads retired or deleted: the loop does not count it, and RB-orphan-cleanup takes
  a retired volume that EC2 still lists.
- **Expected invariant:** at most as many candidates as `unnamed_volumes`, and beside them the one a referral
  names, which the count leaves out while it lists healthy; each with a record short of retired,
  named active or spare by no shard record and created by no receipt of a later generation than its shard record.
  The count is higher by each listed volume that the record of a shard the directory omits names, or that a
  receipt of such a shard, of a later generation than its shard record, names created: the scan puts it into the
  named set, and the tick, which builds its named set over the directory's shards alone, still counts it. Name
  each such volume with its shard and the record or receipt that names it in the evidence; a difference they do
  not explain proves no volume unnamed.
- **Timeout:** none.
- **Deviation:** a candidate is in the named set: it is not stranded; drop it. A candidate's record reads
  `Provisioning` and holds no attachment event, and the receipt of the shard it names reads `phase: issued`: the
  volume can be the product of a create in flight, which the count holds as well and which is not stranded. Set
  it aside from the stranded candidates and take it to step 2, whose Deviation reads its token against that
  receipt. A receipt at or below its shard
  record's generation still records a candidate as created, and the shard record names it in no role: the
  candidate is stranded and stays in the list (SUPERSEDED-RECEIPT). A receipt of a later generation than its
  shard record records a candidate as created, beside a record of single reach (`Reach::Instance` or
  `Reach::Attached`) as beside one of shared reach: the volume belongs to a replacement that goes on, so drop it. A
  candidate whose record names a shard whose own record reads `reach: attached` or `reach: instance` is the displaced
  volume of a shard of single reach. A loop whose gate is open
  ([RB-retirement](RB-retirement.md#a-single-reach-shard) says how to read it) retires it by itself while the list
  `disks` of the directory file holds it: leave it to the loop, and where the count still holds it past
  `{replacement_wait}` escalate to `{escalation_owner}` with both records. Where the gate is closed or the list does not
  hold it, no loop retires it: it stays in the list and goes on to step 2. A
  candidate is the active or spare volume
  of a shard the directory file omits, or the created volume of that shard's receipt of a later generation than
  its record: the scan's record or receipt of that shard names it, so it is in the named set and not stranded;
  the tick reads only the directory's shards, so the count includes it until the directory lists that shard.
  The listed volumes outside the named set outnumber `unnamed_volumes`: the loop counts neither a volume with no
  volume record nor one whose record reads retired or deleted; drop each as the Action states.
- **Retry or reconcile:** read again on a later tick if the count changed.
- **Rollback or roll-forward:** none.
- **Evidence:** the candidates and the records read.

### Step 2: Find the shard it was displaced from

- **Effect:** READ-ONLY
- **Precondition:** step 1 named one or more candidates. Steps 2 to 4 take one candidate at a time, each under
  its own approvals; repeat them for every candidate of step 1.
- **Target proof:** the shard number the volume's own record names, and a shard record of that shard that names
  another active volume: at a later generation than the one the stranded volume was active at, or, for a volume a superseded receipt created,
  at or above the generation its token names (SUPERSEDED-RECEIPT; `fn created` in `zone_loop/observe.rs` names a
  receipt's volume only while the receipt's generation is above the shard record's), or, for a volume a create
  left `Provisioning`, at any generation, with that shard's receipt moved past the token: the receipt's generation
  is above the token's, or at the token's generation its attempt is above the token's or it reads `Created` with
  another volume. The record names that shard, and the tag names the receipt's generation and attempt; neither
  proves anything of the other shards: that no shard record of the table names the volume active or spare, and no
  receipt of a later generation than its shard record names it created, is step 1's scan, on the
  same pass.
- **Action:** read the shard from the volume record step 1 read (`volume#<volume id>`). A record names its shard
  where its create or the flip that displaced the volume wrote it (a
  record in format 4), and step 3's act writes only under that shard. A record that names no shard (format 2 or
  3) has no retire act: `retire` refuses it `ForeignVolume` under every shard, so stop for that volume and
  escalate to `{escalation_owner}` with the volume record. A volume that a replacement created carries the tag `kestrike:create-token`
  (`TOKEN_TAG`, `crates/kestrike-aws/src/ec2/actions.rs`), whose value is the receipt's token: the namespace,
  then the shard, the generation and the attempt, each in hexadecimal and joined by `-` (`Receipt::token` in
  `failover/loss.rs`). The tag stands among the `Tags` of the volume's entry in step 1's `describe-volumes`
  listing, and
  `AWS_IGNORE_CONFIGURED_ENDPOINT_URLS=true command aws ec2 describe-volumes --profile {ec2_read_profile} --region {region} --volume-ids <volume id> --query 'Volumes[].Tags'`
  prints it for one volume. The token's namespace must equal the namespace the store's shard record carries; a token of
  another namespace, or one that does not parse, names no shard of this store: stop for that volume and escalate
  to `{escalation_owner}` with the tag value and the volume record. Read the shard, the generation and the attempt
  from it, each converted to decimal: a store key's numbers are decimal with no leading zero, so for the token's
  eight hexadecimal digits `<shard>`, `printf 'replacement#%d\n' 0x<shard>` prints the receipt's key and
  `printf 'shard#%d\n' 0x<shard>` the shard record's. The token's shard must equal the shard the volume record names; a tag that
  names another shard is stale or copied: stop for that volume and escalate the same way. Then read that shard
  record (`shard#<shard>`) and that shard's replacement
  receipt (`replacement#<shard>`), as [reading a store record](README.md#reading-a-store-record) states, and hold
  the decoded receipt's `token:` line to the volume's tag in its namespace and shard fields, the first 32 digits
  and the eight behind them: a shard field that differs shows a key converted wrongly, so convert and read
  again, and a namespace field that differs is the token of another namespace above. Each of the two reads ends
  in one of these outcomes, and each has its act. Decoded fields: go on by them. `no item:` and the key, for the
  receipt: the shard has no receipt item and so no `Issued` receipt; for the shard record: the shard that the
  volume record names has no record, which proves nothing: stop for that volume and escalate the same way.
  `key refused`: read the key again from its source, the volume record's `shard:` line or the
  tag's digits, and read once more. `no decoder`: correct the decoder's build or its place on `PATH`, as the
  store read's section states, and read once more. Where either outcome stands, stop for that volume and escalate with the
  printed lines. `read failed` whose message on standard error names a fault of the operator's side: correct it
  and read once more, as the store read's section states. A `read failed` that stands or that names the store or
  the read's deadline, or `item unreadable`: stop for that volume and escalate with the output. A `ver:`
  line with a `val:` line and no field: the decoder refused the value or ended on another status or a signal,
  and its message, where it printed one, says why; stop for that volume and escalate with the output. A volume without the tag (a shard's first volume) has
  no token and is no product of a replacement create: its record names the shard it was created for, or, for a
  first volume of a build ahead of that naming, the shard whose flip displaced it. Read
  that shard record and that shard's receipt the same way.
- **Expected invariant:** the volume record names a shard; no shard record of the table names the stranded volume
  active or spare, the record of that shard among them; and that shard's receipt does not read `Open` or `Issued` with the token's generation and
  attempt as its own. For a volume without the tag that is the whole invariant: the record of the shard its own
  record names holds another active volume, and no create's token made the volume. For a volume with the tag, one
  of two tests also holds, and either is enough. The token's generation is at or below
  that shard record's; a superseded receipt that records the volume at its own token meets this one. Or the
  volume's record reads `Provisioning` with no attachment event and no pair, as `Reconciler::provision` wrote it,
  and its shard's receipt has moved past the token. The second test reads the receipt of the shard the tag
  names, and neither the record nor the scan ties the volume to that tag's token: the record holds no token, and
  the shard it names ties it to no generation and attempt, a tag can be stale or copied, and a receipt that reads
  `Issued` under the volume's real token names no volume. That receipt's retry would still get this volume.
  Step 3's act refuses while the receipt of the shard the record names reads `Issued`, by its own read at the
  time of the act; that read names no token and is no proof, ahead of the approvals, of which create made the
  volume. So the
  second test also needs the provider's audit record of the volume's `CreateVolume` to name the reconciler's
  principal and the tag's token as its client token. The read of that audit record and its access:
  `TBD - BLOCKS EXECUTION`; without it, stop and escalate to `{escalation_owner}` with the tag value, the
  receipt and the volume record. The first test rests on the same tag, so a record that reads `Provisioning` as
  `provision` wrote it needs the same tie under it, as
  [RB-orphan-cleanup step 4](RB-orphan-cleanup.md#step-4-retire-a-volume-left-provisioning) states it: the
  receipt of the token's shard records this volume, as a superseded receipt does, or the audit record names the
  tag's token. A settlement can have written that receipt, whatever layout the adapter admits now, so under
  either tie step 4 takes the audit record as the proof of who created the volume. A record that holds an attachment event, a pair or a state past `Provisioning` needs neither: the
  loop records a replacement's attach only behind a receipt that reads `Created` with that volume (`replace` in
  `failover/zone_loop/replace.rs`), so the create that made the volume is settled and no receipt reads `Issued`
  under its real token.
- **Timeout:** none.
- **Deviation:** a shard record names it, the token's shard or another: the global abort holds; stop. A volume
  that another shard than the token's names carries a stale or copied tag: escalate to `{escalation_owner}` with
  the tag value and that shard record. The receipt reads `Open` or `Issued` under the token's generation and
  attempt: the volume is the product of a create still in flight and the global abort holds. Stop, leave the
  volume record as it is, and escalate to `{escalation_owner}` with the tag value, the shard record and the
  receipt. Where the receipt is pending, its request's generation one above the shard record's, the loop's
  retry of the create records the volume in the receipt (`replace` in `failover/zone_loop/replace.rs`), and the
  count keeps the volume until then. The reconciler service of this tree surveys only and runs no such retry, as
  "What the code does" states, so under it nothing ends that count and the escalation above stands. A receipt that then reads `Created` at or below its shard record's
  generation makes the volume a stranded one, and this procedure starts again at step 1 for it. Where the
  pending receipt also reads `held`, no retry runs: the create step refuses `Held` before its provider call
  until the hold is released (`create_at`). The release of a pending receipt is
  [RB-correlated-hold](RB-correlated-hold.md)'s and does not wait for this volume, which is the held receipt's
  own create in flight and is not retired. After the release of that pending receipt the retry gets this volume
  and records it while EC2 keeps the token; where EC2 has dropped the token, the retry can make another
  volume, and once the receipt records another of the token's volumes this one is a volume a create left
  `Provisioning`. A receipt at or below its shard record's
  generation gets neither a retry nor that release: the loop's replace step takes a receipt only while it is
  pending (`pending` in `failover/zone_loop/plan.rs`), and `Reconciler::create_attempt` refuses it before the
  provider call, `Held` under a hold and otherwise `Stale` once the shard record holds the receipt's generation;
  RB-correlated-hold releases no such receipt (its step 2's Deviation); and the call that settles the token,
  `Reconciler::create_replacement`, has no production command: `TBD - BLOCKS EXECUTION`. The token names a generation above the shard record's: the global
  abort holds and the escalation is the same, with one exception. A volume a create left `Provisioning`, whose
  shard's receipt has moved past the token as the target proof states, is no create in flight: no retry records
  it, the flip that would raise its shard record can wait on the hold this volume's count latched, and it goes on
  to step 3. A shard with no receipt item, a receipt of an earlier generation than the token's and a receipt that
  does not decode have not moved past the token: stop and escalate.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** the tag value, the shard record and the receipt.

### Step 3: Retire the stranded volume

- **Effect:** IRREVERSIBLE, TWO-PERSON-REQUIRED
- **Precondition:** steps 1 and 2 hold on a fresh read; `{approver}` checked them.
- **Target proof:** the shard number of step 2 and the volume id of step 1, and step 1's scan repeated right
  before the act: no shard record of the table names the volume active or spare. For the lab word below, the scan is held to the account, the Region and the table that the word's FILE names, by its `region` and `table` lines, and it is repeated against that table right before the word: a scan of another table, or of that name in another account or Region, shows nothing of the records the word writes. `retire` reads the volume
  record and the record of the shard it is given, and no other shard's record.
- **Action:** `TBD - BLOCKS EXECUTION`. The act is `Reconciler::retire(shard, displaced)`
  (`failover/reconcile.rs`), which takes no gate; no production command reaches it. The act proves the pairing
  of volume and shard that `retire` requires: it writes only where the volume's own record names the shard
  it is given, and refuses `ForeignVolume` before any write for a record that names another shard or none
  (RETIRE-UNDER-NAMED-SHARD). It proves nothing of another shard's record, which step 1's scan reads.
  [RB-activation step 8](RB-activation.md#step-8-a-retirement-proves-that-its-volume-is-its-shards) holds the
  command that reaches it.
  A lab build of the owner's program runs the act by one word,
  `kestrike-owner retire --config FILE --shard ID --volume ID`. It runs only on the lab host that built it
  ([RB-activation](RB-activation.md)). The word works on the table that FILE names, under the watermark log of
  FILE's state directory, and a default build refuses it with status 2, so the mark stands. The word does not refuse a
  volume that a pending receipt records as created on a shard of shared reach; the Global abort does. It takes that
  directory's owner lock, which is this host's alone: beside a running owner of that state directory, or a second word on it, it ends with status 1 and reads no record, and it holds out no process of another host that reads the same table. A table
  that holds no record of the volume ends it with status 1 and `failed Store(Absent)`. A state directory that holds no
  watermark log, as one in which no `reset --config FILE` has come as far as its last act, ends it with status 1 and a line that
  names that word, with no record read. A state directory whose mappings another instance wrote, as one copied
  from another host, ends it with status 1 and `the mappings were written on another instance than this host's`,
  ahead of the table's open: run the word on the host whose bind wrote that state directory. That host's
  instance stands in the line `record: instance=` of the read of
  [RB-bind-volume step 3](RB-bind-volume.md#step-3-bind), which prints it ahead of every comparison, so its
  volume and its address need only be well formed: as root,
  `kestrike-inspect bind-record --state-dir DIR --volume vol-0123456789abcdef0 --address 0000:00:00.0`,
  with DIR the state directory's absolute path. Escalate to `{escalation_owner}` with its output where it
  prints no such line, as over a record that is refused, unread or none, and where no host of that instance
  stands, as behind a replaced instance over a restored disk. Where `kestrike-inspect bind-record` has not returned three minutes
  behind its start, leave that shell as it is and escalate as well. A state directory whose assignment names another instance than the host, as one carried to another host with its key and bound there anew, ends it with status 1 and `the assignment names another instance than this host`, and one whose mappings map another volume than the assignment's, or no volume, ends it with status 1 and `the mappings map another volume than the assignment's, or none`, each ahead of the table's open: run the word on the host whose `init` signed that assignment, over the volume it was signed for. A host whose
  instance or boot does not read ends `kestrike-owner retire` with status 1 and `the host's instance or its boot cannot be read`: run the
  word again in the host's own mount namespace, and escalate where the line stays. The word holds the mappings
  to no boot: behind a restart of the host it runs with no new bind. Its line gives the version at which it read
  each record and the version at which it wrote it, `not written`
  for a record that it did not write, and `already retired` for a volume that was retired before. Status 0 is an act
  that ran to its end, 1 a refusal or a failure that left no write open, 2 a refused command line or configuration, 8
  an act that ran to its end whose line standard output refused, and 12 a write whose outcome stayed open, which the
  word does not send again. Behind status 1 the volume may already be retired: the line's `written at` shows it, and a
  repeat of `retire` settles it.
- **Expected invariant:** `retire` refuses `Named` while the record of the shard it is given names the volume
  active, or spare before the volume reads retired; it then refuses `ForeignVolume` unless the volume record
  names that shard, for a volume already retired too; for a volume record short of active it then reads that
  shard's receipt and refuses `Conflict` while the receipt reads `Issued`; it settles a volume already retired,
  and otherwise writes the volume's retired state and the settling shard write. A refusal writes nothing. The
  volume stays attached. Under a shard of single reach the order of the two writes and the causes of `Conflict` are
  those of "What the code does": a write of the retired state that is refused or unknown leaves the shard record at
  its value and one version on, and a repeat starts from fresh reads.
- **Timeout:** one store request per write.
- **Deviation:** `Named`: stop and reread step 2. `ForeignVolume`: the volume record does not name the shard the
  act was given; nothing was written. Stop and reread step 2: a record that names another shard takes that
  shard, and a record that names none has no retire act, so escalate to `{escalation_owner}` with the volume
  record. `Conflict`: the receipt of the shard the volume record names reads `Issued`, and the volume record
  reads short of active; nothing was written. A create of that shard is in flight, and the act refuses every
  such volume until the receipt records the volume that create made. Stop and reread step 2, whose Deviation
  states what the retry of a create in flight needs: the loop retries it only for a pending receipt, the
  release of a pending receipt that reads `held` is [RB-correlated-hold](RB-correlated-hold.md)'s and does not
  wait for this volume, and a receipt at or below its shard record's generation has no production command that
  settles it. Once the receipt reads `Created`, this procedure starts again at step 1 for the volume.
- **Retry or reconcile:** reread the volume record; a repeat over a record that reads retired settles the shard
  write the first attempt may have left undone.
- **Rollback or roll-forward:** none: a retired record stays retired (RETIRED-IS-FINAL).
- **Evidence:** the volume record before and after, and the volume's EC2 state and status checks as step 1
  listed them: a retired volume leaves the count, and step 4's diagnosis of the holds it latched needs them.

### Step 4: Release the latched receipt

- **Effect:** IRREVERSIBLE, TWO-PERSON-REQUIRED
- **Precondition:** step 3 committed both its writes (a retired volume record and the settled shard write; under a
  shard of single reach the retired volume record alone shows both); one or
  more shards of the zone read `ReplacementHeld` from a loss judged beside the stranded volume. For a volume a
  create left `Provisioning`, its own shard can be one of them.
- **Target proof:** the list of every shard of the zone whose row reads `ReplacementHeld`, read on a complete tick
  after step 3; for each, its receipt names the replacement the operator diagnosed.
- **Action:** for each shard of the list in turn, follow [RB-correlated-hold](RB-correlated-hold.md) from its step
  1, under that procedure's approvals for each receipt: the release is `Reconciler::release_hold`,
  `TBD - BLOCKS EXECUTION` on this tree. After each, read the list again: a receipt the same retired volume
  latched stays held after another's release, and the step ends when no shard of the zone reads `ReplacementHeld`
  on a retired volume's account, or at the first escalation.
- **Expected invariant:** as in that runbook.
- **Timeout:** as in that runbook.
- **Deviation:** no shard reads `ReplacementHeld`: nothing latched; stop after step 3. A receipt whose generation
  its shard record already reached holds nothing, whatever its `held` flag reads: the loop reads a receipt only
  while its generation is above the record's (`pending` in `zone_loop/plan.rs`), so its row does not read
  `ReplacementHeld` and this step does not apply to it. A held receipt beside a shard record of single reach goes
  to the release as one beside a record of shared reach does, behind the comparison of its mark that
  [RB-correlated-hold](RB-correlated-hold.md) step 2 makes.
- **Retry or reconcile:** as in that runbook.
- **Rollback or roll-forward:** none.
- **Evidence:** as in that runbook.
