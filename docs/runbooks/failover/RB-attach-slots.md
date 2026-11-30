# RB-attach-slots: attach-slot stalls

| Row | Content |
| --- | --- |
| Owner | `{runbook_owner}` |
| Revision | 11 |
| Status | DRAFT |
| Outcome | The stall's cause is named and removed by the act its section states, and the loop's own reclamation frees the slot; this runbook has no reclaim command. |
| Applies to / excludes | A shard whose standby attach is closed by an attach bound, and the three stalls an operator can act on. Excludes a full census ([RB-census](RB-census.md)). |
| Entry conditions | One of the entry points below. |
| Global abort | A step would detach, end or release an attach by hand while the loop's reclamation can still do it, or edit a volume record. |
| Required access | `{state_dir}`; `{report_viewer}`; `{ec2_read_role}`; `{store_read_role}`; `{config}` (the zone's `owner.registrant_max`, `detach_settle_us` and `attach_stuck_us`); for step K2, `{directory_file}` on `{reconciler_host}` (the host's instance) and the host's instance control `{instance_control}` or control of its supervisor. The stop itself: `TBD - BLOCKS EXECUTION`. |
| Decision authority | `{oncall}` |
| Highest effect and overlays | REVERSIBLE (the recovery of an owner through its own runbook) |
| Execution ownership | `{oncall}` executes. |
| Verification | The shard row leaves `Closed`; `zones.attaches.ended_unpaired` falls in the sealed status, whose read is `TBD - BLOCKS EXECUTION`. |
| Escalation | `{escalation_provider}` for a detach EC2 does not confirm; `{escalation_owner}` otherwise. |
| Entry points | `attach-closed` (ticket, standby-capacity route), `attach-failed` (ticket, control-plane route), `registrant-ended` (ticket, ownership route; stall 3). |
| Evidence | The shard rows, the volume record and the EC2 attachment listing, in `{evidence_store}`. |

## What the code does

A volume holds at most `MAX_ATTACHED` (3) live attaches: the owner and two standbys (`failover/records.rs`). The
loop reclaims slots itself (SLOT-RECLAMATION in `failover/standbys.rs`, `failover/zone_loop/reclaim.rs`): it ends
the attach of a host outside the owner and standby roles that reads lost, draining, retired or stuck; the serving
owner drops the ended pair once a Report it submitted past its fencing boundary shows the pair's key absent; the
loop detaches the entry once its latest entry is ended with no pair, and marks it gone after two settled listings
without its instance, `detach_settle_us` (300 s) apart; a full record sheds a gone entry at the next standby
attach. On a full volume that holds `MAX_ATTACHED` live attaches and reads `Closed`, the plan also ends one
reclaimable attach outside the owner and standby roles so that a chosen candidate can attach (`Zone::crowded` in
`failover/zone_loop/plan.rs`). The plan withholds that end while `holds.operator` or `holds.zone_host` reads true
in `status.json`, since either hold withholds the new attach the end serves: [RB-zone-hold](RB-zone-hold.md) for
the operator hold, and the `fresh-held-zone-host` row of [RB-route-standby-capacity](RB-route-standby-capacity.md)
for the zone host hold. The loop's other ends, and its detach and release of an ended entry, read no hold and
run under both (`Zone::ends`, `Zone::unwinds`). A shard whose candidates all read closed reads `Closed` with the blocker `AttachClosed` and the bound in
`closed`: `LiveCap`, `EntryCap`, `PairCap`, `OwnEntry` or `KeyTaken` (`Closed` in `failover/standbys.rs`).

The figures this runbook states for `detach_settle_us` (300 s) and `attach_stuck_us` (900 s) are the defaults.
`owner.registrant_max` has no default: the configuration file must set it, and the pair cap is
`min(owner.registrant_max, 8)` (`Bounds::pair_cap`), so only a value below 8 lowers it. Before a step judges a
pair cap, a settle time or a stuck attach, read the zone's values from `{config}` and use them: a zone that
overrides a timer reaches that bound earlier or later than the default says.

On this tree the reconciler service runs no reclaim step (they are behind `StandbyGate`); the owner's pair drop
runs on the host.

### Step 1: Name the bound

- **Effect:** READ-ONLY
- **Precondition:** `attach-closed` fired, or a shard row reads `Closed`.
- **Target proof:** the shard row and the shard record's active volume.
- **Action:** read `closed` of the row ([reading the reconciler status](README.md#reading-the-reconciler-status)),
  the volume record (`volume#<volume id>`, [reading a store record](README.md#reading-a-store-record)) and the
  volume's attachments: `aws ec2 describe-volumes --profile {ec2_read_profile} --region {region} --volume-ids <volume id>`.
- **Expected invariant:** the record's live attaches, entries and pairs match the bound named.
- **Timeout:** none.
- **Deviation:** `attach-failed` fired instead: a rise in `zones.events.attaches.failed`, an attach request EC2
  refused (`AttachRefusal` `State`, `Limit` or `Other` in `failover/zone_loop/sources.rs`), not a `Closed` shard.
  Read the volume's and the instance's attachment listings. The loop retries by itself; do not retry the attach by
  hand. The refused request's class and target are in the sealed status's counts only (reading it:
  `TBD - BLOCKS EXECUTION`); while the count keeps rising, escalate to `{escalation_provider}`.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** the row, the record and the listing.

### Step 2: Choose the stall

- **Effect:** READ-ONLY
- **Precondition:** step 1.
- **Target proof:** the volume record.
- **Action:** match the record to a stall:
  - `PairCap` with ended pairs recorded: [stall 1](#stall-1-the-pair-cap-is-reached).
  - an `Ended` entry whose pair the record still holds, because its host keeps registering under its key:
    [stall 3](#stall-3-a-host-keeps-registering-after-its-attach-ended). This check comes first: such an entry
    also reads `OwnEntry` for its host, and its detach cannot begin before the owner drops the pair.
  - an `Ended` entry with no pair, or `OwnEntry` with a retained `Ended` entry of that host that has no pair, for
    longer than two settle times: [stall 2](#stall-2-an-ended-entry-waits-for-its-detach).
  - `OwnEntry` where the record holds no `Ended` entry of that host and the host's latest event is a format-2
    detach or force-detach (`Closed::of` in `failover/standbys.rs`): only an `Ended` entry turns gone, so no
    reclaim frees that host and stall 2 has no entry to read; no operator act frees it on this tree; escalate to
    `{escalation_owner}` with the record. The loop moves a census entry off such a host to another candidate, so a
    shard reads this bound only while no other candidate takes a new attach.
  - `KeyTaken`, or `EntryCap` with no gone entry the record can shed: the volume record's entry space blocks the
    attach; no operator act frees it on this tree; escalate to `{escalation_owner}` with the record.
  - `LiveCap` with three live attaches, each the owner's or a named standby's: no stall; the volume is full by
    design. `LiveCap` with a live attach of a host in neither role: the loop ends it once the gate opens. Where
    that host reads lost, is draining or retired, or holds a stuck entry, the end runs under both holds
    (`Zone::ends`). Where it does not, the plan ends the attach only to free the slot for a candidate's new attach
    (`Zone::crowded`), and withholds that end while `holds.operator` or `holds.zone_host` reads true in
    `status.json` ([RB-zone-hold](RB-zone-hold.md) for the operator hold). On this tree both ends are behind
    `StandbyGate`.
- **Expected invariant:** one stall per shard.
- **Timeout:** none.
- **Deviation:** none of these: escalate.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** the match.

## Stall 1: the pair cap is reached

Ended pairs leave only by the owner's drop, so successors that each enroll and end with no owner past its fencing
boundary fill the pair cap `min(owner.registrant_max, 8)`, and the next attach refuses `PairCap`. The detach waits
too, since it needs the entry ended with no pair.

### Step P1: Recover the owner

- **Effect:** REVERSIBLE
- **Precondition:** stall 1.
- **Target proof:** the shard record's owner and its entry.
- **Action:** read why the owner does not serve past its fencing boundary, and recover it by its runbook
  ([RB-blocker](RB-blocker.md), [RB-hold-device](RB-hold-device.md)); or, once the gate opens, a host that already
  holds a live attach of the volume with its pair enrolled is designated and takes over
  (`TBD - BLOCKS EXECUTION` on this tree). At `PairCap` the record refuses a new attach, fresh or standby, for
  every other host, and a live attach with no enrolled pair reads `PairCap` too, since its enrollment would be
  refused at the full pair set (`Closed::of`); with no host whose pair is enrolled and no way to recover the
  owner, escalate to `{escalation_owner}`.
- **Expected invariant:** once an owner serves past its fencing boundary, its Reports drop the ended pairs and the
  loop's detach follows.
- **Timeout:** `{recovery_wait}`.
- **Deviation:** the owner serves and the pairs stay: see stall 3.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** the record's pairs before and after.

## Stall 2: an ended entry waits for its detach

The loop marks an entry gone only after two settled listings omit its instance. While EC2 keeps listing the
instance attached, or the listings fail, the entry stays `Ended`, that host reads `OwnEntry` for a new attach, and
the ended entries count toward `MAX_EVENTS` (16).

### Step E1: Read EC2's view of the detach

- **Effect:** READ-ONLY
- **Precondition:** stall 2.
- **Target proof:** the volume id and the ended entry's instance.
- **Action:** read the attachment state of the instance in `describe-volumes`; read `zones.attaches.ended_unpaired`
  and the reclaim events (`zones.events.reclaims.detach-requested`, `detach-unknown`) in the sealed status:
  `TBD - BLOCKS EXECUTION` (no command shows an operator a field of the sealed status;
  [reading the reconciler status](README.md#reading-the-reconciler-status)). Until it exists, the detach cadence
  is unverified and the EC2 listing is the step's one observation.
- **Expected invariant:** the loop requests the detach at most once per `detach_settle_us`.
- **Timeout:** two settle times.
- **Deviation:** EC2 lists the attachment `detaching` for longer than `{detach_wait}`: open a case with
  `{escalation_provider}`. Force-detaching: `TBD - BLOCKS EXECUTION` (no production command sends it, O-13).
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** the listings.

## Stall 3: a host keeps registering after its attach ended

A registrant under the key of an ended attach keeps the key present in the owner's Reports, so the pair is never
dropped and stalls 1 and 2 follow for that entry. The owner reads such a registrant as `ended-registrant`. One
reading is expected while a detached host's registration lapses; the row `registrant-ended` tickets the repeat: a
serving owner whose `entries.registrants` reads `ended-registrant` over 6 reports (an assumed window).

### Step K1: Find the registering host

- **Effect:** READ-ONLY
- **Precondition:** `registrant-ended`, or an ended entry whose pair stays recorded while its host is no longer
  attached.
- **Target proof:** the entry's host and instance in the volume record.
- **Action:** take the host from the volume record's ended entry whose pair stays recorded; read the owner's
  `entries.registrants` over several reports (one judgment label per entry, `ended-registrant` while that pair
  registers); read the host's own process state for the volume: `TBD - BLOCKS EXECUTION` (no production command
  lists a host's registrations).
- **Expected invariant:** the host holds no live attach of the volume under the ended entry.
- **Timeout:** none.
- **Deviation:** the host holds a live attach again under a new entry: the old pair is still the stall. It stays
  recorded, counts toward the pair cap and keeps `registrant-ended` firing, since the label judges a recorded pair
  with no live attach of its own entry. Go on to step K2 for the registration by the old entry's key, and leave
  the host's new attach as it is; the stop of step K2 also pauses the role the host holds under its new entry
  until its process starts again. The volume record lists no pair
  for the registrant and the record retains no entry of its number: the label's second producer, a registration
  under the key of an ended attach whose entry the record has shed (`entries.registrants` in
  `failover/report/contract.json`). The record then names neither host nor instance, and the command that lists a
  device's registrants with their host IDs reads `TBD - BLOCKS EXECUTION`: stop here, keep step K2 unrun and
  escalate to `{escalation_owner}` with the volume, the owner's reports and the volume record.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** the reports.

### Step K2: Stop the host's registrations

- **Effect:** REVERSIBLE
- **Precondition:** step K1 named the host.
- **Target proof:** the host and its instance, against `{directory_file}`, and a host report issued right before
  the stop that still shows the same incarnation registering; the stop addresses that incarnation only.
- **Action:** stop the process on that host that registers for the volume: `TBD - BLOCKS EXECUTION` (no owner
  process or supervisor ships on this tree).
- **Expected invariant:** the next owner Reports show the key absent and the owner drops the pair.
- **Timeout:** `{recovery_wait}`.
- **Deviation:** the key stays: escalate.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** start the process again.
- **Evidence:** the reports before and after.

## A displaced shard's slot host

When the shard record names a live, attached standby and the census entry names another host, the shard is
displaced (SLOT-HOST in `failover/zone_loop/plan.rs`). Its exposure clock stays closed while the standby is live and
attached with its pair enrolled, so its status reads `named` or `enrolling`, never `past`, and no row of its own
fires. While the standby's live attach holds no enrolled pair the clock runs. The shard then reads `enrolling`
while the plan reads it `Enrolling` in phase `Reserved` or later, which the entry host's enrollment gives it, and
`within`, then `past`, only otherwise, where `no-standby-past-target` counts it. A slot host whose
live, unenrolled entry the loop never requested is stuck after `attach_stuck_us` (900 s) of surveys that read the
shard displaced; the plan ends that entry and the named standby takes the census entry back. A displaced shard that
stays so shows only as its blocker.
