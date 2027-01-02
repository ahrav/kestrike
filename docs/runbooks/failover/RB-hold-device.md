# RB-hold-device: a device hold or one impaired volume

| Row | Content |
| --- | --- |
| Owner | `{runbook_owner}` |
| Revision | 140 |
| Status | DRAFT |
| Outcome | The volume stays active and retained, nothing is provisioned on host or impairment evidence, a provider case is open for an impaired volume, and the hold ends by the event the code names, or the procedure ends at an act marked `TBD - BLOCKS EXECUTION` or at an escalation. A rise of a serving owner's unanswered device commands is read, routed and recorded. |
| Applies to / excludes | A restart held at a device step (DEVICE-FAILURE-HOLD), a refusal of the restart's lineage arm, a full registrant table, and an active volume EC2 reports impaired, alone or beside other impaired volumes of its zone: an impaired volume is retained and gets no replacement receipt (`loss::decide`). Also an owner's start that the mark of the boot refuses, which ends with status 10 ([a start that the mark of the boot refuses](#a-start-that-the-mark-of-the-boot-refuses)), and a serving owner whose device held a command with no answer for 30 s or longer ([a device command that the device held with no answer](#a-device-command-that-the-device-held-with-no-answer)). Also a lab owner's lost store cycle, behind which the unit stays down until the acts of [a lost store cycle](#a-lost-store-cycle) are done. Excludes a volume EC2 reports lost: the device route's row `volume-lost`, and [RB-correlated-hold](RB-correlated-hold.md) where another volume of the zone reads impaired or lost beside it, which holds the lost volume's replacement. |
| Entry conditions | One of the entry points below. |
| Global abort | A step would create, attach or detach a volume, or re-enable I/O, before the decision step names its command and approver. |
| Required access | `{report_viewer}`; `{state_dir}` on `{reconciler_host}`; a read of the journal of the unit `kestrike-reconciler` on `{reconciler_host}` (step V1's reread); `{directory_file}` on `{reconciler_host}` (the owner host's instance, step D1); `{ec2_read_role}` in `{region}`; `{store_read_role}`; for step D2's read of a mappings record and its devices on the holding host, root on that host as the Required access of [RB-bind-volume](RB-bind-volume.md) states it for steps 1 to 4, with `{bind_state_dir}`. The access of the device registrant read (steps F0 and F1), of the registrant removal (step F2), of the enable-I/O act (step V4) and of step D1's boot ID read on the owner's host: `TBD - BLOCKS EXECUTION`. The decoder `kestrike-record`, for each store record that this runbook decodes: built from `main`'s head and put on `PATH` as [reading a store record](README.md#reading-a-store-record) states, on a host that holds the native SPDK install the crate links. A host with no such install runs a copy of that build where it holds the shared libraries that section names; on a host that lacks one the read stops, as that section states. |
| Decision authority | `{oncall}` for observations. The registrant removal (step F2) needs `{oncall}` and `{approver}`, and its issuer is a serving owner's poll, which no production binary runs: `TBD - BLOCKS EXECUTION`. The enable-I/O decision and its approver (step V4): `TBD - BLOCKS EXECUTION`, since no owner ruling names either. Behind a lost store cycle `{oncall}` says what becomes of the owner, decides the new lab store cycle ahead of step S5 with the approval of `{approver}`, and rules the end of a process that keeps its custody (step S4); the approver of step S6's platform reset is step M1's: `TBD - BLOCKS EXECUTION`. |
| Highest effect and overlays | IRREVERSIBLE, TWO-PERSON-REQUIRED among the classified steps (step F2, the registrant removal, and steps S5 and S8 of a lost store cycle; step S6, its platform reset, is HIGH-BLAST-RADIUS as well); steps S2, S3 and S9 REVERSIBLE, and step S4 where it stops a unit; every other classified step READ-ONLY; the effect of step V4 reads `TBD - BLOCKS EXECUTION`; the actions of steps F0, F1, F2 and V4 read `TBD - BLOCKS EXECUTION` |
| Execution ownership | `{oncall}` executes; `{approver}` observes step F2. Step V4 has no executor or observer until an owner ruling names its decision. |
| Verification | A hold that ends: the owner passes [the serving check](README.md#the-serving-check), or the shard record names its standby after a takeover; the shard's row in `status.json` no longer reads the blocker `DeviceFailureHold` and shows no `Replacing` state. The owner entry alone does not show it: while a slot host or every remaining candidate holds, the row keeps the blocker beside an owner that serves. A hold on a host other than the owner (step D1's Deviation) that ends: the row no longer reads the blocker `DeviceFailureHold` on a later tick, and no report of the holding host keeps an entry of phase held for the shard and its active volume. An impairment that cleared (step V1): the same active volume reads status `ok` and state `in-use`, as step V1 reads them, no replacement started, and the owner passes the serving check. An impaired volume that a flip left behind (step V1's Deviation): the shard record names another active volume at a later generation, and the new owner passes the serving check. A path that ends at an act marked `TBD - BLOCKS EXECUTION` or at an escalation: the shard record and the volume record read as before, the owner entry reads as step V1, step V2 or the hold's step read it (its hold; `serving` for an impaired volume whose owner still serves; for a hold on another host or on none, step D1's Deviation, what step D1 read: no entry, an entry short of `serving`, or `serving`), and the escalation or the provider case is recorded. For step D1's Deviation the holding host's entry, where one holds, reads as step D1 recorded it, and that entry decides that the hold stands: record whatever blocker the shard's row then reads, since `DeviceFailureHold`, or `StandbySilent` on a row that RB-zone-return referred, gives way to `MoveBound` or `OwnerNotReady` while the host still holds, both of which the plan reads ahead of the device guard (`Zone::assess` in `failover/zone_loop/plan.rs`). |
| Escalation | `{escalation_provider}` for the volume; `{escalation_owner}` for the hold. |
| Entry points | `hold-device` (page), `hold-recorded-holder` (page), `connect-slow` (ticket: [a host ID step past the driver limit](#a-host-id-step-past-the-driver-limit)), `command-unanswered` (ticket), the blocker `DeviceFailureHold` and the state `VolumeImpaired` in `status.json`, and the referral of [RB-zone-return](RB-zone-return.md#step-2-confirm-nothing-was-replaced) for a device-failure hold that a host's report shows behind the blocker `StandbySilent`, with the host, the shard and the volume of the entry it read. The row `owner-unstarted` of [RB-route-device](RB-route-device.md#decision-table) opens [step M1](#step-m1-read-the-refused-start-and-ask-for-the-reboot), with the host. A lab owner's line that opens `kestrike-owner: run: the store cycle is lost`, its supervisor's line behind status 9, and each page that sends a reader behind a lost store cycle open [step S1](#step-s1-keep-the-evidence). |
| Evidence | Report entries, `status.json` rows, the EC2 volume status reply and the provider case id, in `{evidence_store}`. |

The lineage-arm section rests on the restart's lineage arm (`failover/restart.rs`, `Check::Lineage`). The index
entry anchors `pub enum Lineage`: `check` refuses the index when the symbol is renamed or removed, and once a
rehearsal records the action digests, a change of `failover/restart.rs` reads the entry STALE.

An alarm confers no authority. `loss::decide` reads only volume health and returns `Decision::Provision` only for
an active volume EC2 reports lost with no other impaired or lost volume in the zone (`failover/loss.rs`); an
impaired volume reads `Decision::Retain`. A device hold is host evidence, which no replacement decision reads:
host loss keeps the volume (HOST-LOSS-KEEPS-VOLUME). A shard whose record states single reach
(`Reach::Instance` or `Reach::Attached`) is given no standby need and refused by the flip with `SingleReach`. The
decision retains it, and a rule of its own (`loss::single_reach`) replaces its disk on the two forms of evidence that
[RB-retirement](RB-retirement.md#a-single-reach-shard) names, of which a device hold is none.

## A device hold

Alarm `hold-device`: a restart refused at a device check (`driver`, `ready`, `host-id`, `first-report`,
`not-holding`, `preempt`, `second-report`, `not-sole`, `unobserved`, `geometry-mismatch`) and holds (`next = hold`). The hold requests
no flip, retains the volume and ends by one of these events: a rerun after the fault cleared, the named standby's
takeover (the host's health bit reads false if the agent's last accepted sync names this host owner of the shard with
this volume active and a standby on another host, the role has no takeover mark, and the agent counts the status it
kept for the role as held or silent), the fresh-host attach to the retained volume, or a replacement on control-plane
evidence of actual volume
loss (`failover/restart.rs`, DEVICE-FAILURE-HOLD). On a shard whose record states single reach, a `driver` hold is an
attach error of the single-reach sequence, which step D1 reads. Outside the crate's test build and a lab build of the measuring program no sequence reaches
the device acceptance record, so no hold stands on that record's refusal.

### Step D1: Read the hold

- **Effect:** READ-ONLY
- **Precondition:** `hold-device` fired, or a shard row in `status.json` reads the blocker `DeviceFailureHold`
  ([reading the reconciler status](README.md#reading-the-reconciler-status)), or RB-zone-return referred a
  device-failure hold that a host's report shows behind the blocker `StandbySilent`, or
  [RB-blocker step 3](RB-blocker.md#step-3-open-the-section-of-the-check) routed a held `driver`, `geometry-mismatch` or `ready`
  entry of a single-reach restart here. A stalled serving owner keeps its tenure and a true health bit
  ([RB-blocker](RB-blocker.md#an-owner-that-stalls-while-its-health-bit-reads-true)), so the stall starts no restart
  and reaches no device check. A restart that holds at a device check ends its incarnation and hands its host one
  final status with the entry of that check, where its refusal names a record at `E` above 0 (`held_status` in
  `recover.rs`). The host agent seals that entry from its latch through the next incarnation's `Starting` status,
  for at most the restart grace (the host agent's HELD-RESTART-LATCH), so a fault that stands across reruns inside
  that grace keeps one entry in every report, but for one that [leaves it out](README.md#an-entry-that-a-report-leaves-out), and fires `hold-device` once where every accepted report of that time carries it. The grace counts from the first
  `Starting` status labelled held that the agent takes behind the latched status, or from the notice that the
  supervisor of a lab build gives its agent of a later incarnation's first status it refuses for its link
  version, where the agent takes that notice first (no default build gives one), until the agent takes the next
  final status. A refused run longer than that grace
  ends the latch, and so do reruns that together outlast it where the agent takes no final status of the first
  of them, because the cell replaced that status untaken or its hand-over was abandoned. The page fires again
  only where an accepted report of the host holds no match for that shard and volume ahead of one that does: between the latch's
  end and the next final refusal the agent takes, or, while the latch stands, in a report that leaves it out. Where no
  report seals in that gap, which a report period
  longer than the gap allows, and none leaves the entry out, every report carries it and the page fires once, so a missing repeat page
  does not show recovery. A sync that supports the latch no longer and an agent restart end the entry too, and so does, on a lab host, a `reset` or another cut that leaves the supervisor's record file shorter than its supervisor's own appends left it ([RB-blocker](RB-blocker.md#a-restart-held-on-a-store-error)), so a
  report without the entry shows neither a rerun nor a cleared fault. The entry moves no health bit: the Expected
  invariant states what does.
- **Target proof:** the alarm's series (host, shard, volume) and the shard record naming that host owner of that
  active volume ([reading a store record](README.md#reading-a-store-record)). For the blocker: the shard of the row,
  the owner host and active volume its shard record names, and each host that holds. The planner raises the blocker
  from three reads (`host_side` and `holds_device` in `failover/zone_loop/plan.rs`, and `ReportMemory::unformatted`
  in `failover/zone_loop/evidence.rs`). For the owner it reads the loop's memory of an owner entry of an accepted
  report of that host that reads `entries.ended` `held` and `entries.metadata` `unformatted` for the active volume,
  the entry of a first format held back, which holds no tenure and takes the table's row on it, and the owner's
  entry for the active volume at the record's tenure, `entries.tenure` `(g, 2E)`.
  That entry raises the blocker only where it is a device hold (`device_hold`): it reads `entries.phase` held
  and is not a recorded holder's entry, a `recorded-holder` withdrawal or a held check `recorded-holder` or
  `unfenced` of another kind than `lineage` (`recorded_holder`), which raises `RecordedHolderHold` in its place, while a held check
  `recorded-holder` of kind `lineage` is a device hold and raises this blocker, not one of an `unheld` or
  `unverified` withdrawal or of a recovery check `unheld` (no entry with either withdrawal or that check raises
  `DeviceFailureHold` through `device_hold`), and not the diagnostic entry of an
  unknown bump, which reads `RestartHeld` while its host reads live, nor the diagnostic entry of an unsent bump, nor
  an entry that reads `entries.metadata` `collided` or `metadata-failed` with no `entries.load_refusal` and otherwise
  matches the final entry of a bring-up held on such a load (`entries.phase` held, owner role, activated tenure,
  `entries.ended` held, zero served, retention present, no load cause, a recovery whose `entries.recovery.outcome` is
  `completed` or `null` and whose `entries.recovery.check`, `entries.recovery.next` and `entries.recovery.store` are
  all `null`, and the field checks below), which raises no `DeviceFailureHold`. For this shard and volume, do not test
  `entries.ended_exit`, `entries.recovery.kind`, `entries.recovery.attempts` or `entries.recovery.age_us` for this
  match. Compare the remaining fields not specified above with an unobserved entry. Require `false` for
  `entries.withheld`, `entries.quarantine`, `entries.flip`, `entries.spent` and `entries.captures.side_list`. Require
  `unavailable` for `entries.enumeration`, `entries.watermark`, `entries.attaches`, `entries.invalidations`,
  `entries.suffix.blocks`, `entries.recovery_io.peak`, `entries.holdings.free_units` and every gauge in
  `entries.pressure` and `entries.coverage`. The remaining optional values must be `null`, including
  `entries.clock_class`. A field such as `entries.checkpoint` is null as a whole; in `entries.times`, `entries.store`,
  `entries.put_refusals` and `entries.get_refusals`, check each member for `null`. For every other host the planner
  reads any entry of the host's last accepted report for the
  shard and active volume that is a device hold, at whatever tenure, but a sealed refusal of a restart whose check is
  `bump`, `coverage` or `confirm`, a step of the store: the `host` of a row in state `Enrolling` (`enroll`), and on a row in
  state `NoCandidate` a host with a live attach or a pinned, fence-marked ended attach in the active volume's record
  (DEVICE-HOLD-GUARD) or every candidate left to the shard (`choose`). Another host's hold
  prints ahead of the owner's side, so a row can read this blocker beside an owner's entry that raises
  `RecordedHolderHold` or none, and a row in state `Enrolling` also prints it for the owner's device hold beside a
  `host` that holds nothing. So read the owner's entry on every row. On a row in state `Enrolling` read the row's
  `host` beside it, and on a row in state `NoCandidate` each host whose entry for that shard and volume reads phase
  held: first the hosts with a live attach in the active volume's record, then the zone's other hosts. A row that
  RB-zone-return referred carries `StandbySilent` in the blocker's place: read the host, the shard and the volume
  of the entry it read, and where the row prints no `host`, the named standby, every other host the directory
  lists and a deposed host whose mark that record keeps. `target` in
  `status.json` is the census slot's and names no owner.
- **Action:** the table points to the route of each reading, first match first among the row on the page and the
  rows on the owner's entry. The row on a host other than the owner adds that host's record beside the owner's
  route and stands in for no row below it. The sentences below the table and the
  Deviation are the rule.

  | What the reads show | Where this step sends it |
  | --- | --- |
  | The shard record names another owner of the alarm's volume at the same generation, or holds a later generation | The page is stale: record the successor, confirm that it passes [the serving check](README.md#the-serving-check), and stop (the Deviation) |
  | A host other than the owner holds: its entry for the shard and active volume reads `entries.phase` held and is a device hold other than a restart's sealed refusal at check `bump`, `coverage` or `confirm` | Record that host's entry and check and read its next reports, as the Deviation directs; the rows below are for the owner's entry |
  | The owner's entry reads `entries.flip` true | The Deviation of [RB-blocker step 1](RB-blocker.md#step-1-find-the-blocked-shard), which routes the state `RetirementRequested`; step D2 does not run |
  | The owner's entry for the active volume reads `entries.metadata` `unformatted`, or `first-format-held` fired on an entry of the active volume | [A volume whose first format is held back](RB-blocker.md#a-volume-whose-first-format-is-held-back) of RB-blocker: the zone loop keeps the shard with that owner; step D2 does not run, and open no provider case for it |
  | The owner's entry reads `entries.phase` withdrawn or parked | Its own route, by [RB-blocker step 2](RB-blocker.md#step-2-read-the-owners-recovery-fields) and [step 3](RB-blocker.md#step-3-open-the-section-of-the-check) |
  | The owner's entry reads check `recorded-holder` of kind `lineage` | [Step L1](#step-l1-read-the-arms-refusal) |
  | The owner's entry reads check `driver`, and the shard record states single reach | [A recorded acceptance output](#a-recorded-acceptance-output): retain the volume, open no provider case for it, and escalate to `{escalation_owner}` with the entry |
  | The owner's entry reads a check outside the ten, such as `bump` with a store label or `coverage`, or reads `entries.phase` held with no check | A check outside the ten: [RB-blocker step 3](RB-blocker.md#step-3-open-the-section-of-the-check), and leave this section. No check: by the entry's labels, as the Action's last sentences state |
  | The owner's entry reads check `host-id` | [Step H1](#step-h1-watch-the-starts-for-the-longest-run-that-was-read) |
  | The owner's entry reads one of the ten checks (`driver`, `ready`, `host-id`, `first-report`, `not-holding`, `preempt`, `second-report`, `not-sole`, `unobserved`, `geometry-mismatch`) and no row above matches | [Step D2](#step-d2-watch-the-hold-end) |

  Read the holding host's `entries.recovery.check`, `.attempts`, `.next` and its host part's `health`
  ([reading a host report](README.md#reading-a-host-report)). The check names the step: `driver` a held device
  address or lock, a binding other than the userspace driver, or a mappings record that the attach could not
  hold to the running host (`restart::Driver`), and on a shard whose record
  states single reach also an attach error the driver returned, the acceptance record's refusal among them (the
  route below); `ready` the controller's
  ready wait; `geometry-mismatch` an attach that refused for the recorded size: it read from the volume a size or a
  sector size other than the one the bind recorded, or it refused the record's own size lines ahead of its
  connect (`restart::Driver::GeometryMismatch`, the attach's `SpdkAttachError::Geometry`). The report
  tells that cause from `driver`, the label of the driver check's other values, and from `ready`, in a restart, in
  a takeover and in a single-reach sequence alike (`driver_check` in `failover/report/recovery.rs`). A takeover
  that refuses at it reads `next` `restart` and fires no row; the restart behind it holds. The entry carries
  neither size. An install on a withheld attachment, which a lab build of `kestrike-owner` alone calls
  (`Pending::install_restart`), hands the fencer its attach error, and the fencer reads from it a host ID that
  did not confirm and nothing else, so a size that changed between that attach and the install still reads
  `ready`. Beside a
  shard record of shared reach, a hold on `geometry-mismatch` goes to a release and a new bind on each host
  whose attach refuses, by the item on that refusal in the Deviation of
  [RB-bind-volume step 3](RB-bind-volume.md#step-3-bind), ahead of any provider case and never to a resize: the
  product repairs no changed size and refreshes no recorded capacity. Beside a shard record of single reach
  that item serves no device, since it routes a refused attach of kind `ebs` alone and that runbook's section on
  the bind of an instance's NVMe disk states no release for a refused size: make no release by that item, retain
  the volume and escalate to `{escalation_owner}` with the entry and the record. `host-id` the host ID set, whose Set Features can pass the driver's limit
  ([a host ID step past the driver limit](#a-host-id-step-past-the-driver-limit)); `first-report` and `second-report` a Report that did not complete;
  `not-holding` and `not-sole` a Report that was no observation; `preempt` the self Preempt-and-Abort, and
  where a step's command passed its deadline the owner's open line and its last line read `deadline=passed`
  behind the step's code, as in `restart::Check::Preempt failed=Failed(None) deadline=passed`;
  `unobserved` a Report that counts more than `owner.registrant_max` registrants while the recorded pairs and the
  registrations under ended keys, with the own pair, account for every listed one, so the Report is no observation
  (`Check::Unobserved`): the table counts one above the bound with this host's own pair holding
  ([a full registrant table](#a-full-registrant-table)). Beside a shard record of single reach
  (`Reach::Instance` or `Reach::Attached`) the restart issues no reservation command, and two labels name more:
  `driver` also names an attach refusal outside `restart::Driver`, a driver that states reservation limits or
  no single reach, and a driver that states another reach than the record's; `ready` also names a fence the
  device seam did not mint behind the bump (`single_reach_check` in `failover/report/recovery.rs`). The routes from
  here to the end of this Action are for the entry of the owner the shard record names: step L1, RB-blocker step 3, a held owner on a live host and step
  D2 each read the record's owner. The planner raises the blocker for another host as well, on any held entry of
  that host's last accepted report for the shard and active volume that is a device hold and no sealed refusal with
  the check `bump`, `coverage` or `confirm`, a check
  `recorded-holder` of kind `lineage` included (`holds_device` and `device_hold` in
  `failover/zone_loop/plan.rs`). For a holding host other than the owner, read its entry and its check and record them
  as this step's first Deviation directs, whatever the owner's entry reads and before a route below leaves this
  section: none of these routes applies to it. That Deviation's reads and its stop are that host's alone. Where the
  owner's entry also reads `entries.phase` held, go on with the owner's entry by the routes below. Where the
  owner's entry reads `entries.phase` withdrawn or parked, take its own route: a `recorded-holder` withdrawal
  qualifies for `RecordedHolderHold` at any phase, but the other host's blocker can mask it; `unheld` and
  `unverified` withdrawals and a park do not by themselves raise that hold.
  The reads above are the holding host's and give none of that entry's fields. Read the owner's entry as
  [RB-blocker step 2](RB-blocker.md#step-2-read-the-owners-recovery-fields) does, then take
  [step 3](RB-blocker.md#step-3-open-the-section-of-the-check)'s first matching row: `unheld`, `conflict` or
  `preempt-aborted` withdrawals match only without a check and with `entries.flip` false, and check routes use
  `entries.recovery.next`, `.store` or `.kind` where named. An entry that reads
  `entries.flip` true requests the volume's retirement, which the planner reads ahead of every hold
  (`requests_retirement`, the first return of `assess` in `failover/zone_loop/plan.rs`): a row the planner assesses
  with that entry reads state `RetirementRequested` and not this blocker, and the Deviation of
  [RB-blocker step 1](RB-blocker.md#step-1-find-the-blocked-shard) routes that state. Step D2 does not run for that
  entry. For the owner's
  entry reached through the blocker: a check `recorded-holder` of kind `lineage` is the arm's refusal or a full
  table; go to [step L1](#step-l1-read-the-arms-refusal). The route that follows is for a check `driver` on a shard
  whose record states single reach, and ends at its link to a section of this runbook;
  every other entry goes on behind that link. A check `driver` on a shard whose record states single
  reach (`Reach::Instance` or `Reach::Attached`): the single-reach sequence reports each attach error the driver
  returned but the size error as `driver` (`failover/report/recovery.rs`), a held address, lock or binding among them, which the
  entry does not tell apart. Outside the crate's test build and a lab build of the measuring program no serving sequence takes an `nvme` or `hdd` kind (`serves_kind`): the single-reach fencer's constructor refuses `SingleReachCheck::Unsupplied` before any sequence runs, and
  that refusal parks with `next` `stop`: its `driver` entry is no hold,
  [RB-blocker step 3](RB-blocker.md#step-3-open-the-section-of-the-check) sends it to its single-reach section. So it
  reaches this step by no route, and the held owner's host formed
  no device acceptance record: no record of the held owner exists to read, and a slot line
  `S4 SupplyRefusal::NoMechanism` is the cause of no `driver` hold.
  [A recorded acceptance output](#a-recorded-acceptance-output) holds what an output of the soak's acceptance mode
  meets and where the entry goes. On this tree no output routes, and the entry goes to that section's escalation:
  retain the volume, open no provider case for it, and escalate to `{escalation_owner}` with the entry.
  Any other check outside the
  ten above, such as `bump` with a store label or `coverage`, names no device step: the shard's row can name another
  blocker instead of `DeviceFailureHold`. The planner's test for a device hold matches every held entry but a recorded
  holder's, one of an `unheld` or `unverified` withdrawal, one whose recovery
  check reads `unheld` and the diagnostic entry of an unknown or unsent bump, and one that reads `entries.metadata`
  `collided`
  or `metadata-failed` with no `entries.load_refusal` and otherwise matches the final held-load form in the Target
  proof (`device_hold` in `failover/zone_loop/plan.rs`).
  Route it by [RB-blocker step 3](RB-blocker.md#step-3-open-the-section-of-the-check) and leave this section. An entry
  that reads `entries.phase` held with no `entries.recovery.check` held after the restart's or the acquisition's
  checks passed, when the bring-up ended short of `Live` (`short_of_live` in `host/serve.rs`), so no device step is
  named; read its `entries.metadata`, `entries.load_refusal`, `entries.readiness`, `entries.ended` and
  `entries.withdrawal`. A label `unsupported`, `format-mismatch`, `stale-session`, `slot-unreadable`, `unloadable` or `fault`, a label `collided` or `metadata-failed` on an entry that matches the final held-load form in the Target proof, or `foreign-format` on an entry that requests no retirement, routes by RB-blocker step 3.
  An `entries.metadata` label `other-device` or `blank-device` stands on a parked entry and is no hold: a single-reach
  open found a root pair its record's label does not admit; open [RB-blocker](RB-blocker.md#a-single-reach-device-that-is-not-the-recorded-one) and
  open no provider case by step D2 for it.
  An `entries.withdrawal` label names a withdrawal as the hold's cause, and the next incarnation's restart judges the
  holder: follow [a held owner on a live host](RB-blocker.md#a-held-owner-on-a-live-host), take that restart's check
  through RB-blocker step 3, and open no provider case by step D2 for it. With none of them, go on to step D2.
- **Expected invariant:** the shard record names the same `(g, owner)`. `health` reads `unhealthy` exactly while a role
  of the host, this one or another, meets three conditions: the agent's last accepted sync names the host owner of
  the shard with that volume active and a standby on another host; the role has no takeover mark; and the agent reads
  it [held, silent or unreported](RB-blocker.md#the-health-bit-of-a-host), by the status it kept for the role, as the
  next incarnation's `Starting` status labelled held, or, with none kept, by a wait past the restart grace. The final
  held-load form in the Target proof replaces no kept status.
- **Timeout:** none.
- **Deviation:** the blocker's hold is on a host other than the owner. The owner's entry can raise a device hold
  only in phase held; whether it reads held, withdrawn or parked, follow the Action's route for that phase.
  The blocker stops the shard's standby enrollment
  while another attached or fence-marked deposed host holds and the owner's entry is absent with no matched
  hold on a bump (`restart-held` for an unknown bump; an unsent one prints no blocker), is a device hold
  itself, reads `entries.phase`
  held with `entries.metadata` `collided` or `metadata-failed` and no `entries.load_refusal` and otherwise matches
  the final held-load form in the Target proof, or does not serve with
  `entries.phase` null, starting or recovering (DEVICE-HOLD-GUARD), withholds the steps of a slot host that holds
  (DEVICE-HOLD), or reads that every remaining candidate holds (`choose`), each in `failover/zone_loop/plan.rs`.
  Each of the three reads a hold through one predicate (`holds_at_device`, same file): a device hold as the
  Target proof states it for the owner's entry, other than a held restart's diagnostic entry whose
  `entries.recovery.check` reads `bump`, `coverage` or `confirm`, a step of the store behind the restart's first
  Report that holds no device command. The guard reads the owner's entry by the same predicate. So a refusal at one of
  those three checks, the owner's or another host's, stops no enrollment, withholds no step and leaves its host a
  candidate, while the owner's row still prints this blocker for the owner's own (`device_hold`).
  The Action's routes, the Expected invariant and step D2 describe a held owner and do not apply to that host.
  Record the holding host, its entry and its check, and read that host's next reports: the row keeps the blocker while
  a report of that host keeps the held entry. The entry still stands after `{recovery_wait}`: escalate to
  `{escalation_owner}` with the row and the entry, and stop the reading of that host. That stop ends the procedure
  where the owner has no entry that reads `entries.phase` held, withdrawn or parked; an owner's entry that reads one
  of them goes on by the Action's route for it, beside these reads and past this escalation. No host's entry for the
  shard and volume reads phase
  held: record the row and the reports read, and escalate to `{escalation_owner}`. `health` reads `healthy` with no
  standby named: no takeover ends the hold; it ends at a rerun, the fresh-host attach or a replacement on
  control-plane evidence of volume loss. The shard record names another owner of the alarm's volume at the same
  generation: a takeover ended the hold before this read; its write names the new owner, consumes one `E` and keeps
  `g` (`failover/takeover.rs`). The shard record holds a later generation: a flip to the spare ended the hold, the
  flip of a replacement's activation or of a served retirement request, and the alarm's volume is no longer the
  shard's active volume. In both cases record the successor's `(g, owner, E)`, confirm that the new
  owner passes [the serving check](README.md#the-serving-check), and stop; the page is stale. Where it does not within `{recovery_wait}`, open
  [RB-blocker at step 1](RB-blocker.md#step-1-find-the-blocked-shard) for the shard. A warm load refused with a cause
  the cold fallback covers can be followed by a cold bootstrap
  ([RB-blocker](RB-blocker.md#the-cold-fallback-behind-an-unloadable-warm-load)): where the refusing tenure's clear of
  the named checkpoint commits, a bootstrap that an incarnation reaches over the cleared record is cold.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** the owner's entry and host part; for the blocker also the row and each holding host's entry; for
  each acceptance mode output this step read, its whole standard output and the redirection that captured it,
  the run's command, exit status and standard error, the instance ID and the two boot ID reads of the session
  it ran in, the `instance` the directory gave for the owner's host with the file's `version` and the status
  document's `directory_version`, what `findmnt` printed for each ID path in each session, and the instance ID
  this step read on the owner's host with the boot ID where the step read one; for a read that a branch of the
  Action forbids or that could not be made, that it was not made and why.

### Step D2: Watch the hold end

- **Effect:** READ-ONLY
- **Precondition:** step D1.
- **Target proof:** the shard record's `(g, owner, E)` and standby across reads.
- **Action:** for a shard record of shared reach, follow
  [a held owner on a live host](RB-blocker.md#a-held-owner-on-a-live-host). The rerun is the supervisor's, the
  takeover the standby's. A shard record of single reach (`Reach::Instance` or `Reach::Attached`) names no
  standby, so no takeover ends its hold and that section's standby steps do not apply: the hold ends by the
  supervisor's rerun alone. The held entry leaves the reports when the next incarnation ends with no held
  status or publishes an entry of its own, at the restart grace behind that incarnation's `Starting` status,
  or behind the notice that a lab build's supervisor gives of that incarnation's refused status,
  while it still runs, on a sync that supports the latch no longer, on an agent restart and, on a lab host, on a cut of the supervisor's record file (step D1's
  Precondition), so an absent entry is no
  evidence that the hold ended. Read the shard record's `E` and the owner's entry on each following report
  until the owner passes [the serving check](README.md#the-serving-check), or the timeout passes. A rerun that refuses at `driver`, `geometry-mismatch` or `ready` before
  its bump leaves `E` unchanged; only a `ready` refusal of the mint behind the bump
  (`SingleReachCheck::Mint`) raises it, so read the reruns from the entry and not from `E`.
- **Expected invariant:** a rerun that bumps moves `E`, so a nomination of an earlier `E` refuses `Stale`; the
  volume stays active through every rerun.
- **Timeout:** `{recovery_wait}`.
- **Deviation:** `unobserved` recurs on every rerun: a registration above the bound stands beside this host's
  holding pair, and every takeover refuses at its Report #1 while it does; go to
  [step F0](#step-f0-tell-a-table-at-the-bound-from-one-above-it). `driver` or `ready` recurs on every rerun
  beside a shard record of single reach: an entry of another reach that the composition hands in is no hold, since
  `begin` parks it with check `records` ([RB-blocker](RB-blocker.md#a-single-reach-sequence-that-refused)). The mappings
  can have changed behind that read: first compare the record's reach with the device the holding host's
  mappings name (its recorded kind and PCI identity, which `identity_reach` classifies). On that
  host `kestrike-inspect plan --config <file>`, with the owner's configuration file and, where it states several
  owners, `--owner <k>`, prints the recorded kind
  behind `kind=` and not the PCI identity, where the file plans over that mapping. A refusal holds no kind: it goes into
  the escalation and says nothing of the record. The read of the host's
  mappings file: `TBD - BLOCKS EXECUTION`; escalate to `{escalation_owner}` for it. Where they differ, a
  refusal recurs until the mapping or the record changes, and a provider case repairs neither: escalate to
  `{escalation_owner}` with the entry and the record's reach. Where they agree, or the mappings cannot be read,
  the label does not tell the cause, and recovery keeps no typed refusal: the hold carries its target and the
  report the label alone. That sentence stands for the labels `driver` and `ready`; `geometry-mismatch` tells
  its cause. A controller that cannot state single reach, with a fatal controller status or a
  failed ready wait, reports the same `driver` or `ready` beside a right mapping, and so does a driver that
  states another reach than the record's. Escalate to `{escalation_owner}` with the entry, the record and the
  device evidence the host holds. For a volume of attached reach (`Reach::Attached`), read the volume's EC2
  status as in [step V1](#step-v1-confirm-the-impairment-and-the-hold) and take a confirmed impairment to
  [step V3](#step-v3-open-the-provider-case). Steps V1 to V3 read an EBS volume and do not apply to instance
  storage (`Reach::Instance`): escalate a suspected device there to `{escalation_provider}`.
  `geometry-mismatch` recurs on every rerun, beside a shard record of shared or of single reach: each attach
  under the bind's record refuses until that record holds a size that the attach accepts and the volume has. It is no entry of "another check"
  below, and it goes ahead of any provider case and never to a resize. Beside a shard record of shared reach,
  take it to a release and a new bind on each host whose attach refuses, by the item on that refusal in the
  Deviation of [RB-bind-volume step 3](RB-bind-volume.md#step-3-bind); a `geometry-mismatch` that reads again
  on a host behind its new bind is that item's second refusal, so run no second release and escalate to
  `{escalation_owner}`. Beside a shard record of single reach, which that item does not serve, make
  no release by that item, retain the volume and escalate to `{escalation_owner}` with the entry and the record.
  `driver` recurs beside a shard record of shared reach on a host that booted since the owner last served: the
  volume stands on the kernel's driver until its bind. Make that bind first, as
  [the bind at boot](RB-bind-volume.md#the-bind-at-boot) states, and suspect the device only where `driver`
  recurs behind it.
  `ready` beside such a record on such a host takes no bind first: it goes by the read below, to an
  escalation, to the device's route or, behind such a `function:` line, to that item on `AlreadyBound`, and
  to no bind ahead of that read. The two labels show different things of the owner's attach. `driver` is a
  refusal ahead of any device command, on one of three of the four conditions of `restart::Driver`; the
  fourth, `GeometryMismatch`, has the label `geometry-mismatch`, and a bind that succeeds ends two states
  that a reboot can leave: it puts a record of the running boot in the place of the earlier boot's, and it
  moves the controller from the kernel's driver to `vfio-pci`. `ready` (`restart::Check::Ready`) names no
  cause: the start reported none of the four, with the controller connected or with an attach error that
  has neither the label `driver` nor `geometry-mismatch`, so the label alone cannot tell whether a bind
  would help.
  `driver` or `ready` recurs on every rerun beside a shard record of shared reach: the label alone proves
  neither a fault of the device nor a cause on the host, and two causes on the holding host are no fault of
  the device. Ahead of a provider case make one read on the holding host,
  RB-bind-volume's read of the record and its devices,
  `kestrike-inspect bind-record --state-dir {bind_state_dir} --volume <volume> --address <address>`, as root
  under that runbook's Required access and with the arguments that
  [RB-bind-volume step 3](RB-bind-volume.md#step-3-bind) gives the read: the entry's volume, and the address
  of the kept `bound` line of the bind that wrote the record. The read first holds the record's `instance=`
  and `boot=` to the instance and the boot that its own shell shows, the boot in its `boot now:` line, and a
  record of another instance or of another boot ends it there, with no read of a device. Only for a record
  of the running boot that names the volume and the address given does it go on to the driver link at that
  address, the `driver:` line that opens with that address. A read that was given `--eni` prints a second
  `driver:` line, which opens with the ENI's address and is not the controller's, only where it went on to
  the ENI and the record's ENI ID is the one given. Judge the read's end
  ahead of its lines: a
  read counts only where it returned at exit 0 inside three minutes of its start and its whole output is
  kept. The word writes each line as it makes that line's read, the `driver:` line ahead of its read of the
  override, so a read that failed or stood still behind a line had printed that line: a read that does not
  count takes the sentence below on a read that confirms no cause, whatever it printed. Each line of a read
  that counts is what this reader saw at its read, by the mount table of the shell that ran it, and is not
  the attach's own view: the attach holds the record to the instance and the boot that its own thread's
  mount table shows (`Host::shown_instance_and_boot`) and judges the record's entry ahead of its look at the
  driver link. The read makes the attach's compare of the stamps, in its own view, and looks at the driver
  link of the recorded address. It runs no attach, judges no geometry, reads no queue and no custody, and
  does not show at which check the attach refused, and its `driver:` line shows what stands at the recorded
  address and not that the volume's controller stands there. So the read shows a state that can cause the
  refusal: it is no replay of the attach and names no live volume. So hold the
  read to the owner's own refusal wherever one is in hand: the cause of the held restart as the owner's
  lines name it, where the owner's operator holds those lines, the owner's error stream or its unit's
  journal. A refusal that names the cause the read shows stands with the read. A refusal that names another
  cause than the read shows, or that names a stale record or a kernel binding where the read shows neither,
  disagrees with it.
  A line `record: of another boot` or `record: of another instance` shows a record that names another boot
  or another instance than the host's, which an attach over it refuses as stale ahead of its connect
  (`Driver::StaleRecord` in `failover/restart.rs`): an owner whose restart's attach refuses the record
  reports `driver`, and an owner that refuses it at the install on a withheld attach
  (`Pending::install_restart`, which a lab build of `kestrike-owner` alone calls), or an owner of an earlier
  build, reports `ready`. A `driver:` line of the address given that names another driver than `vfio-pci`,
  as the line of a controller on `nvme` does, or that holds `unread:` and ends in
  `No such file or directory`, the line of an address with no driver link, shows the recorded address off
  `vfio-pci` at the read, which an attach over that record refuses as a kernel binding
  (`Driver::KernelBinding`). Neither
  line shows which check of the attach refused first, since the attach makes other checks ahead of each of
  the two, and neither shows that no queue lives or that no custody stands. Each of the two is a cause on
  the holding host that the read confirms, without showing that no other cause stands beside it, and where
  no refusal in hand disagrees it goes to
  [RB-bind-volume](RB-bind-volume.md#a-hold-that-rb-hold-device-routed-here) with the
  read's whole output, and with the refusal where one is in hand, as acts of `{oncall}` under that runbook's
  own decision authority: the supervisor and the owner rebind nothing, and this runbook runs no bind and no
  release and opens no provider case for either cause. A `host:` line in the place of `boot now:` says that
  this reader could not read the instance ID or the boot ID as the kernel's own, a state that the owner's
  attach, where its own thread meets it, refuses as it refuses a stale record: escalate to
  `{escalation_owner}` with the entry and the read. A read that was not made, that does not count, or that
  answers in a way that no other sentence of this passage names, a `driver:` line that holds
  `no answer inside the read's bound` among them, confirms no cause and opens no provider case: escalate to
  `{escalation_owner}` with the entry and what the read printed. A read that a refusal in hand disagrees
  with ends the same way, and its escalation carries both, the read and the refusal. A `function:` line
  that reads `another one than the bind moved`, in a read whose `driver:` line of the address given ends in
  `/vfio-pci`, is a cause on the host as well, whether it is that address's line or, behind `--eni`, the
  ENI's, whatever the ENI's own `driver:` line holds, as `/ena` behind an exchange of the interface.
  The function that the bind moved left its address: an attach refuses another one at the controller's
  (`IdentityPart::Instance`), and a start's claim refuses another one at the ENI's (`marked_eni`).
  Open no provider case, and take the
  item on `AlreadyBound` of [RB-bind-volume step 3](RB-bind-volume.md#step-3-bind). Where the read shows a
  record of this instance and boot, a `driver:` line of the address given that ends in `/vfio-pci` and no
  `function:` line that reads so,
  this reader saw none of the three
  causes, and the attach can still have met one: a mount over an ID's file in the owner's mount namespace
  alone leaves the read as it is and the attach refusing the record as stale. Where no refusal is in hand,
  the two views cannot be held to each other: the read confirms no cause and opens no provider case, and its
  escalation to `{escalation_owner}` carries the entry and the read and says that no refusal was in hand.
  Only beside a refusal in hand that positively names a cause of the device does the hold take
  the device's route. A refusal that does not goes to `{escalation_owner}` with the entry, the read and the
  line, and opens no provider case. Examples of such a refusal: a ready failure that names no cause, as
  `restart::Check::Ready failed=Failed(None)`
  is, a line `SpdkAttachError::Authority error=Instance` or `SpdkAttachError::Authority error=Binding`,
  as an earlier build printed for host IDs that did not read and for a record of another instance or boot,
  a refusal that names a holder on the host, as `restart::Check::Driver driver=LiveQueues` does for a
  held device address or lock, and a line that names `SpdkAttachError::Geometry`, which the record's own
  fields alone can raise, with no read of the namespace: an earlier build printed it beside `ready`, and this
  build reports that refusal as `geometry-mismatch` with the line
  `restart::Check::Driver driver=GeometryMismatch`, which the passage above routes. Beside a refusal that does name a cause of the device,
  read the volume's EC2 status as in [step V1](#step-v1-confirm-the-impairment-and-the-hold), and open the
  provider case of [step V3](#step-v3-open-the-provider-case) only where those reads show the impairment.
  Where they show none, or one of them gave no answer, open no provider case and escalate the recurring
  hold to `{escalation_owner}` with the entry, the refusal, the read's output and the EC2 replies or the
  error of the read that failed.
  Another check recurs on every rerun, or a
  hold with no check recurs with no check, and no standby takes over: suspect the device; read the
  volume's EC2 status as in [step V1](#step-v1-confirm-the-impairment-and-the-hold), and open a provider case
  ([step V3](#step-v3-open-the-provider-case)). A `driver` check that step D1 read as the acceptance record's
  refusal is no entry of this deviation.
- **Retry or reconcile:** none for the operator.
- **Rollback or roll-forward:** none.
- **Evidence:** the record reads; for a `driver` or `ready` that recurs beside a record of shared reach, the
  read of the mappings record and its devices as run, with its time, its whole output and its exit status, or
  that it was not made and why, the owner's refusal as the owner's lines hold it, with who gave it and
  when, or that none was in hand, and for a refusal that took the device's route the two EC2 replies, or
  the error of the read that failed.

## A host ID step past the driver limit

A restart or a takeover held at check `host-id` behind a Host Identifier command that passed the driver's admin
limit of 30 s (the plan's `timeout_admin_us`): the Set Features of the connect's install got no answer
inside the limit, the connect returned its driver unready, and the sequence refused at its host ID step with
no flip (`Check::HostId` in `failover/restart.rs`; the fencer's `connect` keeps of such a refusal that it
is one of the host identifier). A controller that read
back another host identifier than the one sent reads the same check, and the owner's open line tells the two
apart: it reads `SpdkAttachError::HostIdUnconfirmed failure=Timeout` for a command past the limit and
`SpdkAttachError::HostIdMismatch` for an identifier that differs. A mismatch is refused when the identifier
is read back, with no wait of 30 s, and the readings of this section are of the timeout alone.

What was read, on `io2` volumes and on no other kind: the wait of that Set Features doubles behind a disable of
the volume's controller that found writes open. No count of open writes bounds the doubling: a second reading,
of kills with the owner's next start at once on one volume of 16,000 operations, doubled the wait with 7 to 13
writes open. The first reading, on one volume on 2026-12-28, had shown each disable that found 16 or more writes
open double it, and 8 open writes show no doubling in ten rounds.

Two ends of an owner bring such a disable: a stop in four cases, and a kill by the start behind it. A served
owner's own stop first takes the terminals of its open commands, for at most 500 ms from its volume's first
close, and then disables the controller, which holds no command where every terminal came inside the 500 ms
(`Volume::close_for_terminals`, STOP-TAKES-TERMINALS of `host/serve.rs`): a clean stop, and the stop behind a
withdrawal that named no successor. The 500 ms are not the length of such a stop: ahead of that close it seals
the owner's journal and waits for the block that holds its acknowledged records, where one is under way at the
stop's request: for at most 15 s, half of the 30 s of the teardown's drain, where the device holds no write of the journal, and for at most 22.5 s, three quarters of it, where it holds one (`seal` of `host/serve.rs`). So over
a volume that ends no write a stop takes up to 22.5 s for the block, then the 500 ms for the terminals, then the
driver's stop, inside the 30 s of the drain and under the 150 s of the unit's `TimeoutStopSec`. A serving window
that ended closes the volume's admission and is no stop by itself. A stop still disables the controller with
commands open in four cases: a command is still out at the 500 ms, whether or not others ended in the wait; the
device shows a loss; the clock gives no sample; and the stop of a deposed owner whose withdrawal named a
successor, which does not wait. An owner that states its volume's two rates has open at most
62 writes for an `io2` volume of 32,000 operations a second or more, 49 where that volume also keeps the free slots
of 48 large PUTs, and 23 for one of 16,000. Its table
holds at most the commands its volume ends in half the Report deadline less 5 ms and at most the commands of 6
ms of its stated operations, and at least the 16 of an owner with no stated rate, and the plan refuses a rate
that ends fewer ([Under a stated rate](../../sizing.md#under-a-stated-rate)).

A killed owner and a crash make no disable at their own end, and neither does a panic that ends the process; a
panic of the owner's turn that the serving loop contains goes through the teardown and its disable. A kill whose
writes are still open at the next start's connect still makes such a disable: that connect disables the
controller with the dead owner's commands open. So a kill doubles the wait as well, by the start behind it. A
restart behind a kill rests on that disable. The kill runs that show such a restart safe behind it, 331 kills,
had one host attached to the volume each, and a restart beside a second attached host is read by other trials. A
kill is no better end for all that: on a host with no IOMMU the device goes on with the commands it holds, and
the owner's device memory stands until the host boots ([below](#what-an-ended-owner-leaves-in-the-pool)).

What the stops showed. In the stops' device case, which stops a volume as a served owner's stop does and serves
no client, on one `io2` volume of 16,000 operations a second, twenty stops each with 8, 32, 46 and 172 commands
open took every terminal ahead of a close that asked the driver's stop. The count does not show when a stop's
last terminal was taken, and this section holds no time of those terminals, so it does not show each one taken
inside the 500 ms. A run of twenty stops times the attach behind nineteen of them, each but the last, and none
of those attaches showed a wait that grew. Behind stops that disabled the controller with 16 or more writes
open, the wait read 103 ms behind the first and passed 30 s behind the tenth.

What the kills showed. In the second reading, with 7 to 13 writes open at each kill, about one kill in three
doubled the wait. The starts behind the kills waited 88, 181 and 373 ms, then 60 to 71 ms five times, 777 ms and
1.6 s, 51 to 71 ms fourteen times, and 3.2, 6.2, 12.0 and 23.8 s. The start behind the 29th kill was refused,
and the start behind that refusal came through about one second later. With 32 writes open each of the first
nine kills doubled the wait, and the tenth start was refused. An earlier reading had shown no such wait: the
start behind a kill with 188 writes open waited 106 to 127 ms in 17 of 17 rounds. In rounds of a small program
on two `io2` volumes of one host such a connect took its usual time, and the first read behind it then waited
above 1 s in 43 kills, up to 279 s: on one volume 3, 9, 23, 48, 96 and 197 s in six rounds one behind another.
No owner was started in that state.

How long a refusal lasted, and what follows one. The owner's starts were refused for minutes and then came
through with no act: in six runs, the supervisor starting again behind each refusal, the start passed 179 to 288
s behind the first refusal. Six refused starts in a row, and 216 s from a refusal to the start that passed, were
the most in one series of those first readings on one volume. That series and the six runs are two readings, and
the 216 s and the 288 s stand apart. In the second reading, with 32 writes open, the runs that followed held 2,
4, 6, at least 7 and 6 refused starts, and a start came through 73, 144, 216, 251 to 399 and 216 s behind the
kill that opened its run. The longest run of refused starts that was read so ended at most 399 s behind its
kill, and no bound is known. A detach and an attach of the volume to the same host, with the owner stopped,
cleared the wait at once: the three waits behind one read 92, 195 and 321 ms. A second host attached the same
volume 65 times, each in 96 to 127 ms, while the first host's starts were refused: the second host's attach met
no wait. Those readings are of an attach alone, and no takeover ran in them. And the volume keeps what the stops
left: a minute between two rounds did not lessen the next round's wait, and a volume that had been refused once
was refused again at its first stop with 16 or more writes open 6, 13, 40 and 80 minutes later.

The climb shows ahead of the first refusal in the ticket `connect-slow` and in a line of the owner's own. The
ticket reads `entries.connect_us` above 2,000,000, once per tenure: the microseconds from the start's reading of
the clock that times its device steps, directly ahead of the first of them, to the reading behind the connect's
answer. So it holds the wait of that Set Features, and the start's own reads of its store stand outside it. A
report of schema 14 or earlier carries no such member, and the entry of a takeover and of a start whose connect was
refused reads it null. The five times of `entries.times` count from the first tick of the volume's attach, which
stands behind the connect, and the row `first-hit-slow` reads `entries.times.first_hit_us` above 30 s from that
same tick.

The number of 2 s follows from three readings. Behind repeated kills the wait about doubles from one start to the
next, and the driver refuses a start whose wait passes 30 s. The first wait above 2 s is therefore about 4 s at the
most, and at least three starts, the one that fires among them, come through ahead of the refused one. A start with
nothing ahead of it was read at 109 to 118 ms, 17 times below the number. The catalog's check admits the basis
`derived` for no threshold, so the row states `assumed` and is a ticket.

A restart or a fresh acquisition whose connect returned its driver also writes the wait to standard error in
seconds, behind its sequence (`Composition::sink` in `host/incarnation.rs`):

```text
line=connect-wait shard=<s> volume=<id> pid=<pid> incarnation=<n> wait_s=<seconds>.<microseconds>
```

A start whose connect was refused writes no such line, and a takeover writes none. The journal of the owner's
unit holds the line beside each line that a run wrote to standard error
([step M1](#step-m1-read-the-refused-start-and-ask-for-the-reboot) reads that journal). The access of that read
on the owner's host: `TBD - BLOCKS EXECUTION`. No volume's wait was read with the member or the line yet: the case
over the simulated device, whose connect waits by the same rule, reads the ticket fire four starts ahead of the
first refusal.

The ticket says that this volume's next starts will wait longer, and that a start is refused once the wait
passes 30 s. The act is to end what makes the wait grow: no kill of this owner, no restart that is not needed and
no roll of this host's build until a later start reads under 2 s. A planned stop with no write open does
not raise the wait. Where the shard has a standby on another host that reads ready, the planned handoff of
[RB-handoff](RB-handoff.md) is the road off this attachment, under that runbook's own gates: the second host's
attaches above met no wait. Where it has none, the enrollment of a standby is the preparation, and the wait itself
asks for no act while it stays under 30 s. A refusal goes to steps H1 and H2.

The detach is a reading of the wait alone: no start was read to serve behind it, and no step of this section
orders one. On the cache's own driver the detach of a volume's last attachment was read, in one run of a forced
detach, to end the holder's registration and the reservation it held
([the row REGISTRATION-END](../../storage-assumptions.md#the-assumptions)). The owner's attachment is the
volume's last one wherever no other host is attached, as on a shard with no standby. The start behind such a
detach passes its host ID step, reads nobody holding at its first Report and parks with check `unheld`. The
service has no exit from that park, and its operator exit reads `TBD - BLOCKS EXECUTION`
([a restart that finds nobody holding](RB-blocker.md#a-restart-that-finds-nobody-holding)). A detach
can so turn a hold that ended by itself in every run that was read into a shard that no start serves.

Beside another host's attachment, as a standby's, a detach of the owner's host ends neither its registration
nor its reservation. Read on 2026-12-29 on one `io2` volume with two hosts, on the kernel's driver, by an
ordinary detach, one pass a step: behind the detach of the holder's host its registration stood and held, and
the second host's write failed and its Acquire ended in a reservation conflict; the holder's host, attached
anew, could not write, and could not once it had registered a new key either, since the volume counted the
new attachment as one more registrant beside the old registration, which still held; the second host's
preempt of the old key gave the volume a holder that writes; and the detach of both hosts left no registrant
and no reservation. On the cache's own driver the holder's row stood behind such a detach as well
([the row REGISTRATION-END](../../storage-assumptions.md#the-assumptions)). So a reservation
counts as gone only behind the detach of every host the volume is attached to and a listing of the volume
that shows no attachment left, and a standby's host that is detached for it can take over nothing until it
is attached again. Where a standby stays attached, the road is its takeover, which preempts the holder, and
no detach. No step of this runbook detaches: its Global abort holds a detach until a decision step names
its command and its approver.

### Step H1: Watch the starts for the longest run that was read

- **Effect:** READ-ONLY
- **Precondition:** [step D1](#step-d1-read-the-hold) read the owner's entry with check `host-id` and next `hold`.
- **Target proof:** the alarm's series (host, shard, volume) and the shard record naming that host owner of that
  active volume, as step D1 read them.
- **Action:** read the owner's entry on each report for 399 s behind the first refusal. The supervisor starts
  each rerun by itself, 1 to 8 s behind the refusal, and a rerun whose Host Identifier command passes the limit
  again refuses 30 s or more behind its start; one that reads back another identifier refuses without that wait.
  An owner that passes [the serving check](README.md#the-serving-check) shows a start that came through with no act, and the hold is over. An entry that
  still reads `host-id` past the 399 s goes to
  [step H2](#step-h2-escalate-with-the-owners-unit-running). Where the record names a standby on another host, the
  host's health bit reads false from the rerun's `Starting` status, and the standby's takeover ends the hold
  with no act of this procedure
  ([a held owner on a live host](RB-blocker.md#a-held-owner-on-a-live-host)). A second host's attach met no
  wait in the readings above, and no takeover was read in that state.
- **Expected invariant:** the volume stays active and retained. `E` stands behind a restart, whose refusal comes
  ahead of the bump; a takeover raises `E` ahead of its device steps.
- **Timeout:** 399 s behind the first refusal. The longest run of refused starts that was read ended at most
  399 s behind its kill, which stands ahead of its first refusal.
- **Deviation:** the entry reads another check on a rerun: route that check by step D1's table. A rerun that
  refuses `host-id` again sooner than 30 s behind its start passed no limit: where that recurs, stop the wait and
  take it to the Deviation of [step D2](#step-d2-watch-the-hold-end), as another check that recurs on every rerun.
  A report that lists no entry of the owner shows no end of the hold. The shard
  record names another owner at a later `E`: a takeover ended the hold; record the successor and stop.
- **Retry or reconcile:** the reads may repeat.
- **Rollback or roll-forward:** none.
- **Evidence:** the entries read, each with its time behind the first refusal.

### Step H2: Escalate with the owner's unit running

- **Effect:** READ-ONLY
- **Precondition:** step H1 read `host-id` past 399 s behind the first refusal, and no standby took over.
- **Target proof:** the shard record, read again at this step: it names that host owner of that active volume
  at the generation and the `E` that step H1 read.
- **Action:** escalate to `{escalation_owner}` with the entries of step H1, and keep the owner's unit running:
  the supervisor starts a rerun behind each refusal, and each such start may still come through, since no
  bound of the wait is known. Order no detach of the volume: on a volume with no other attachment a detach
  ends the owner's registration, and the start behind it parks with check `unheld`
  ([a restart that finds nobody holding](RB-blocker.md#a-restart-that-finds-nobody-holding)), and beside a
  standby's attachment it ends neither the owner's registration nor its reservation and leaves the owner's
  host, attached anew, unable to write
  ([above](#a-host-id-step-past-the-driver-limit)). Then read
  whether another host stands enrolled for the shard, since a takeover by that host is the other end of the
  hold: the shard record's
  standby and the shard's row in `status.json` (`state`, `blocker`, `target`), as
  [RB-blocker step H1](RB-blocker.md#step-h1-read-the-holds-cause-and-the-standbys-readiness) reads them. A
  standby named on another host ends the hold by its takeover, and a row that reads `Enrolling` shows a
  standby's enrollment under way. A record with no standby and a row with no enrollment leave the owner's
  starts as the one end of the hold: name that in the escalation.
- **Expected invariant:** the volume stays active, retained and attached to the owner's host, and this step
  changes no record and no attachment. A standby's enrollment and a takeover write the records by themselves.
- **Timeout:** none.
- **Deviation:** the owner passes [the serving check](README.md#the-serving-check): a start came through, and the hold is
  over; record its time behind the first refusal. The shard record names another owner at a later `E`: a
  takeover ended the hold; record the successor and stop.
- **Retry or reconcile:** the reads may repeat.
- **Rollback or roll-forward:** none.
- **Evidence:** the escalation, the shard record and the row read.

## The lineage arm refused

Alarm `hold-recorded-holder` (kind `lineage`, check `recorded-holder`): a restart whose record names this host
owner took the lineage arm after its own acknowledged bump, and its Register of the own pair, its
Preempt-and-Abort of the holder's key, or its Report #2 (unreadable bytes included) did not complete
(`fn lineage_device` in `failover/report/recovery.rs`). The refusal holds, consumed one `E`, and the rerun takes
the arm again at the next `E`. Where the host is the target of a planned handoff whose action the deploy gate
still holds, that consumed `E` leaves the gate no release of the action, unless a tick of the gate made the
reading of condition 6 before the arm's bump: after this procedure go to
[RB-handoff](RB-handoff.md#step-4-verify-the-target-serves) step 4, condition 6. The same row fires when the arm refused before its bump at a full registrant table
(`Lineage::Full`, REGISTER-ROOM in `failover/restart.rs`): that refusal consumed no `E` and recurs on every rerun
while the table stays full; go to [A full registrant table](#a-full-registrant-table). A plain restart refused on
a recorded holder (kind `restart`) fires no row: it shows as the blocker `RecordedHolderHold` on the shard's row
in `status.json` ([RB-blocker](RB-blocker.md#a-recorded-holder-hold)).

### Step L1: Read the arm's refusal

- **Effect:** READ-ONLY
- **Precondition:** `hold-recorded-holder` fired, or [step D1](#step-d1-read-the-hold) sent here an owner's entry
  that it reached through the blocker `DeviceFailureHold` and that reads check `recorded-holder` of kind `lineage`.
  On the way in from step D1, the alarm's host and volume below are the owner and the active volume of that
  entry, and the row keeps firing while that entry still reads held with kind `lineage` and check
  `recorded-holder`.
- **Target proof:** the shard record names the alarm's host owner: at an `E` one above the previous attempt's
  when the arm refused after its bump, or at the same `E` when it refused before its bump at a full registrant
  table (`Lineage::Full`).
- **Action:** read `entries.recovery.kind`, `.check`, `.next` and `.attempts` across reports; compare the record's
  `E` with the previous read. If this process kept the volume's recovery status from its standby wait, the
  count for this writer boot includes the takeovers that wait started, up to the count's maximum, even those that
  stopped without advancing `E`. `entries.registrants` reads null on this entry: the serving authority alone sets
  that label, and a refused restart builds none.
- **Expected invariant:** each rerun whose refusal follows its bump moves `E` by one, and a refusal at a full
  table leaves `E` where it was; no device command follows a refused bump or a moved record.
- **Timeout:** `{recovery_wait}`.
- **Deviation:** the shard record names another owner of the alarm's volume at the same generation: a takeover
  ended the hold, and its write keeps `g`. The shard record holds a later generation: a flip to the spare ended
  it, and the alarm's volume is no longer the shard's active volume. In both cases record the successor's
  `(g, owner, E)`, confirm that it passes [the serving check](README.md#the-serving-check), and stop; where it does not
  within `{recovery_wait}`, open [RB-blocker at step 1](RB-blocker.md#step-1-find-the-blocked-shard) for the shard. `E`
  approaches `ATTEMPTS_MAX` (`budget-attempts` tickets at 90 %): escalate to
  `{escalation_owner}`; step 1 of the restart refuses `Exhausted` at the bound and asks for a retirement. `E` stays
  where it was across reruns while the row keeps firing: the arm refused before its bump at a full table; go to
  [step F0](#step-f0-tell-a-table-at-the-bound-from-one-above-it). `E` rises
  by one on each of three reruns in a row while the row keeps firing: the arm refuses after its bump each time.
  The report does not say at which step: a refused Register, a refused preempt and a Report #2 that did not
  complete all read kind `lineage` and check `recorded-holder` with no store label
  (`failover/report/recovery.rs`). Treat it as a device hold and go to
  [step D2](#step-d2-watch-the-hold-end).
- **Retry or reconcile:** none for the operator.
- **Rollback or roll-forward:** none.
- **Evidence:** the reports and record reads.

## A full registrant table

A device's registrant table holds at most `owner.registrant_max` registrations (`N_reg`, the configuration's
`owner.registrant_max`; `failover/bounds.rs`). The restart's lineage arm checks room before its bump: a Report #1
that lists no record of the own pair and counts `N_reg` registrants refuses the arm with `Lineage::Full`
(REGISTER-ROOM in `failover/restart.rs`), with no bump, no Register, no preempt and no session. It reads kind
`lineage`, check `recorded-holder`, next `hold`, so it pages `hold-recorded-holder` and the planner reads the
blocker `DeviceFailureHold`. The check reads the Report #1 sample and reserves no slot. Nothing in the host ends
that hold by itself, since the pair drop and the reclaim need a serving owner past its fencing boundary: it ends
when the standby takes over. The one removal of a registration under an ended key the code has is the owner's, as
the sole holder of the reservation on a Report that counts at most `N_reg` (`EndedPreempt::resolve` in
`storage/device/reservation.rs`). Its hold test takes a higher count as no observation of the holder, so above
`N_reg` the removal has no issuer under any tenure. The count and the holder split the paths of this section. On
the `Lineage::Full` path at `N_reg`, another host's pair holds while the restarting host's pair is not
registered: no serving owner holds, and the removal waits for the tenure that the named standby's takeover
starts, which serves at `N_reg`. On the `Lineage::Full` path at `N_reg + 1`, another host's pair holds the same
way and every takeover refuses at its Report #1: no tenure issues the removal. On the `unobserved` path the
restarting host's own pair holds at `N_reg + 1`, and that host refused before its bump, short of its fencing
boundary: no tenure issues it there either. A fourth path comes in from
[RB-retirement](RB-retirement.md#step-4-exit-a-remove-the-cause): a serving owner that withdrew with a retirement
request on a registrant issues nothing, since it is withdrawn and its process parks. At or below `N_reg`, where
the Report shows a type-2 reservation that its pair still holds, its host ID stands on no second row, no key
stands under two host IDs, no row carries an all-zero host ID or a key whose epoch or incarnation is 0 or
`0xFFFF_FFFF`, and every other registrant is a recorded pair or a
registration under an ended key and holds nothing, that owner's own next tenure is the issuer, and RB-retirement
step 5 starts it on step F1's
classification. Where Report #1 refuses for type 1 or 3 to 6, one key under two host IDs, or an identity outside
the codec, the restart stops before its bump and asks for retirement again.
Above `N_reg`, the request on `Excess`, that owner's restart joins the `unobserved` path where
its checks admit every row, and asks for the retirement again on every other such table. So the removal has an
issuer only where a serving owner past its fencing boundary holds alone at `N_reg` or below, and no ruling or
operator act stands in for one. On this tree no production binary issues it on any path: the owner's poll
submits it (`Volume::owner_reclaim` in `storage/volume/authority.rs`) only with a `StandbyGate`, whose
constructors compile in test builds and, under the lab cfg `kestrike_lab`, in a lab build, which no shipped binary
is ([RB-activation](RB-activation.md)). The takeover's Register
has no room check (`failover/takeover.rs`, step 6): a takeover at a full table registers, leaves `N_reg + 1` until
its preempt removes the holder's registration, and completes when its preempt follows. The Report buffer holds one
row above `N_reg`, and a takeover that registered and then stopped before its preempt leaves its own registration,
holding nothing, as that row: its own restart reads Report #1 as the own Register beside the full table
(`parse_above_bound` in `storage/device/reservation.rs`), takes the lineage arm with no second Register, preempts
the holder and serves. A fresh host designated over that tenure, whose own pair the table does not list, refuses at
its Report #1, which the driver withholds for its count above the bound, after its CAS and before any Register or
preempt, and its restart reads the table one above the bound: where its checks admit every row, a recorded holder
of another host beside recorded pairs and registrations under ended keys, it refuses `Lineage::Full` before its
bump with no flip request (FULL-ABOVE-HOLDS in `failover/restart.rs`), and the volume stays retained. Read that
hold with [step F0](#step-f0-tell-a-table-at-the-bound-from-one-above-it). The predecessor designated over that
tenure while its own pair still holds the reservation reads its pair holding beside rows its checks admit and
refuses `Unobserved` before its bump with no flip request. The restart selects `Exit::Held` and hands its host
the entry of that refusal, so `hold-device` pages with check `unobserved`. At `N_reg` its rerun
takes the self preempt if its checks still admit its own pair as holder and its bump succeeds. A table above the
bound that holds an unrecorded holder, an unknown registrant or a row with this host's ID under another key, or
counts two or more above the bound, still requests the flip. The refusal is `ForeignHolder` where a pair other than
this host's own holds, an unrecorded one or a recorded one beside an unknown registrant; `ForeignRegistrant` where
the Report shows a type-2 reservation that this host's own pair holds, or that no row holds, beside an unknown
registrant; `ReservationType` where the Report shows no type-2 reservation beside an unknown registrant; and
`Excess` for a row with this host's ID under another key and for a count two or more above the bound. With no type-2
reservation and every row admitted the restart refuses `Unheld` (check `unheld`) and requests no flip. Read a
retirement request on `Excess` beside a table whose rows step F1 classes as recorded or ended as the false sign of a
volume fault that [RB-unknown-write](RB-unknown-write.md#a-reading-that-looks-like-a-volume-fault) names. A restart
whose own sequence parks on that request supplies no entry for it: its incarnation hands the request to the caller of
the driver, and no host report carries it. A serving owner's entry shows the request as `entries.registrants`
`excess`.

### Step F0: Tell a table at the bound from one above it

- **Effect:** READ-ONLY
- **Precondition:** `hold-recorded-holder` fired and `E` stays where it was across reruns (`Lineage::Full`), or
  `hold-device` fired with check `unobserved` on every rerun.
- **Target proof:** the shard record names the alarm's host owner at the same `(g, E)` across reruns.
- **Action:** read the device's registrant count: `TBD - BLOCKS EXECUTION` (no production command reads a
  reservation). That read is a Reservation Report and no other reservation command: a Register from another host
  leaves a registrant that the volume record does not list, and a serving owner whose poll reads one under a key
  that no ended attach carries withdraws, requests the flip and ends `retire` (`NotSole::ForeignRegistrant`,
  `Exit::Retire`). A count of `N_reg` is the full table REGISTER-ROOM refuses: the hold ends by itself when the named
  standby takes over, since the takeover registers into that table and preempts the holder. A count of
  `N_reg + 1` is a table above the bound: a takeover that registered into a full table and whose host stopped
  before its preempt left its registration, holding nothing, beside the holder, and this host was designated over
  that tenure. With check `recorded-holder` (`Lineage::Full`) the hold means the own Register has no room. With
  check `unobserved` the count is `N_reg + 1` and this host's own pair, registered already, holds beside that
  registration. On neither path does a row show a volume fault. Every host's takeover over this tenure refuses at
  its Report #1 while the count stays there, so no automatic step ends it.
- **Expected invariant:** no flip request; the registrant count stays the same across reruns; the stopped host's
  attach entry and recorded pair stay in the volume record.
- **Timeout:** none.
- **Deviation:** the count is `N_reg + 1` and the table holds a row the restart does not admit: a row that step
  F1's test 4 reads `Registration::Unknown`, a holder the volume record does not list, a row with this host's ID
  under another key or a second row with it, or a row that fails decoding. Or the count is `N_reg + 2` or more. The
  restart then requests the flip and this step does not apply; escalate to `{escalation_owner}`. A pair the volume
  record does not list that holds nothing and that test 4 reads `Registration::Ended` is none of these: the restart
  admits it and holds.
- **Retry or reconcile:** what clears a hold at `N_reg + 1` is a registration leaving the table. Removing the
  registrations under a key that step F1 qualifies would bring the count to `N_reg` or below, but above the bound
  that removal has no issuer under any tenure, and the hold stands at the escalation of step F2's first
  Deviation. At `N_reg` the named standby's takeover completes, and a count of `N_reg - 1` lets this host's rerun
  register and take the lineage arm. Where this host's own pair holds, a count of `N_reg` lets its rerun take the
  self preempt. The stopped host's key qualifies only once the attach entry its recorded pair pins reads `Ended`:
  while that entry reads `Attach`, as the Expected invariant has it, `EndedPreempt::target` refuses the key as
  `EndedRefusal::Live` (step F1's test 2). Go to [step F1](#step-f1-find-the-registration-under-an-ended-key).
- **Rollback or roll-forward:** none.
- **Evidence:** the registrant count, the record's `(g, E)` across reruns.

### Step F1: Find the registration under an ended key

- **Effect:** READ-ONLY
- **Precondition:** the device's table is full, at `N_reg` or one above it (step F0), and the restarting host's pair
  is not listed, or it holds and the check reads `unobserved`.
- **Target proof:** the volume record of the shard's active volume ([reading a store record](README.md#reading-a-store-record)).
- **Action:** read the device's registrants: `TBD - BLOCKS EXECUTION` (no production command reads a
  reservation). That read is a Reservation Report and no other reservation command, as in step F0's Action: a
  Register from another host can end a serving owner `retire`. Group the registrants by key and put each key through
  the four tests of `EndedPreempt::target`
  (`storage/device/reservation.rs`). The tests read the key, whatever pairs the record lists under it:
  1. No registrant under the key holds the reservation.
  2. No pair the record lists under the key pins an entry of another kind than `Ended`
     (`VolumeRecord::carries_unended` in `failover/records.rs`). The pair of a live attach, and the pair of an
     attach that a later detach or force detach of its host marks, pin an `Attach` entry: such a pair fails the
     key whether or not the device lists it.
  3. Where the key is the key of an entry number (KEY-PER-ATTACH), that number is below `next` and no live attach
     holds it (`VolumeRecord::derives_unended`). The test is on the key and not on the entry a listed pair pins:
     a listed pair can carry a key that its own entry does not derive, so a key whose listed pair pins an `Ended`
     entry can still be the key of a live attach's number or of a number at or past `next`.
  4. Every registrant under the key is a pair the record lists, or one `VolumeRecord::registrant` classes
     `Registration::Ended` (ENDED-NEVER-RETIRES): an unlisted pair whose key is that of an entry numbered below
     `next` that no live attach holds and that, where the record still holds it, reads `Attach`, `Ended` or
     `Gone` and not `Detach` or `Force`. Every other unlisted pair reads `Registration::Unknown`.

  A key qualifies only when it passes all four, and a registration under an ended key is a registrant under a key
  that qualifies. One removal names a key and ends every registration under it (`ReservationCommand::PreemptEnded`
  in `storage/device/reservation.rs`), so the result of this step is one qualifying key with the list of every
  registrant under it, by controller and host identifier, and not one registration picked from that list.
- **Expected invariant:** the own pair is not among them; no registrant under the key holds the reservation.
- **Timeout:** none.
- **Deviation:** a key that fails a test does not qualify, and step F2 removes nothing under it. A registrant
  under the key holds the reservation (test 1): `EndedRefusal::NotSoleHolder`, whatever the record shows for the
  key. A listed pair under the key pins a live or detach-marked attach (test 2), or the key is that of a live
  attach's number or of a number at or past `next` (test 3): the key belongs to an attach that is not ended
  (`EndedRefusal::Live`), and its host may still register under it. A registrant under the key reads
  `Registration::Unknown` (test 4, `EndedRefusal::Unknown`): escalate to `{escalation_owner}`. No key qualifies:
  the table holds no registration under an ended key; escalate to `{escalation_owner}` with the registrant list,
  the record and the test each key failed
  (the bound leaves no room: [RB-activation](RB-activation.md#step-6-registrant-room)).
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** the registrant list, the key and every registrant under it, and the record.

### Step F2: Remove the registration and let the restart run again

- **Effect:** IRREVERSIBLE for every registration under the key, TWO-PERSON-REQUIRED
- **Precondition:** step F1 named one key that qualifies and listed every registrant under it; `{approver}`
  checked the same evidence, that list included; and the removal has its issuer, a serving owner past its fencing
  boundary that holds alone on a Report of at most `N_reg` registrants. No ruling and no operator act stands in
  for that issuer. Without it this step ends at its first deviation: while another host's pair holds the
  reservation, while the record-named owner holds short of `serving`, while that owner is withdrawn with a
  retirement request, and above `N_reg` under every tenure.
- **Target proof:** first the issuer, which `EndedPreempt` leaves to its caller: a shard record read right before
  the removal names the issuing host owner, and that owner passes [the serving check](README.md#the-serving-check) behind that read, at the record's tenure `(g, 2E)`. The check names the tenure that reported service. What qualifies
  that owner to issue the removal is its own poll whose verdict continues, past its fencing boundary, and no report and
  no listing of registrants stands in for it. Then a Report read right before the removal, and a volume
  record read after that Report, show what `EndedPreempt::resolve` requires (`storage/device/reservation.rs`):
  the Report counts at most `N_reg` registrants; the record-named owner's pair is the
  sole holder of the type-2 reservation, with one record of its own; the key step F1 named is another key than the
  owner's; a registrant stands under that key and none of them holds; and the record ties the key to ended
  entries only (`EndedPreempt::target`: step F1's four tests on these reads, so no listed pair that pins another
  kind of entry than `Ended` carries the key, and the key is that of no live attach's number and of no number at
  or past `next`). The same Report lists the registrants under the key. Where they are not the ones step F1
  listed, this step ends and step F1 runs again: the approval covers that list.
- **Action:** remove the registrations under the key: `TBD - BLOCKS EXECUTION`. One Preempt that names the key
  ends every registration under it, and no command removes one of them alone. The protocol's issuer of such a
  removal is the record-named owner past its fencing boundary, as the sole holder, on a poll whose verdict
  continues (`Volume::owner_reclaim` in `storage/volume/authority.rs`). No production command reaches a device's
  registrants, and no production binary runs that poll: it needs an owner process whose duties hold a
  `StandbyGate` ([RB-activation](RB-activation.md)). Then let the supervisor rerun the restart.
- **Expected invariant:** the restart's next Report #1 lists no registrant under the key, and its count is lower
  by the number step F1 listed; no live attach loses its registration. One removal gives room for the restarting
  host's pair only at the counts step F0 names: `N_reg - 1` where its pair is not listed, and `N_reg` where its
  pair holds. Above them the restart holds again, and step F1 runs for another key.
- **Timeout:** `{recovery_wait}`, from the removal's return. The supervisor waits 8 s at the most behind the end
  of the refused run, then starts the rerun at its next tick. Where by the Timeout `E` stands and no report shows another entry of that owner, the restart ran
  and was refused ahead of its bump again, or its start has not ended, or no process of it runs. None of the three
  says that the removal failed: the Report behind the removal says that. Make no second removal and leave the process
  as it stands. One tick period later read that Report, the record and the entry once more, and escalate to
  `{escalation_owner}` with both readings.
- **Deviation:** the record-named owner's pair does not hold alone (the two `Lineage::Full` paths of this
  section), or it holds while its entry reads held with check `unobserved` and not `serving`: the protocol names
  no issuer for the removal; stop and escalate to `{escalation_owner}`. The hold then stands until the standby
  takes over, which a table one above the bound refuses at the takeover's Report #1 (step F0), or the volume is
  lost. A withdrawn record-named owner with `entries.flip` true requests retirement and cannot issue the removal. A
  restart whose own sequence parks on a flip request cannot issue it either and supplies no `entries.recovery.next`
  `flip` entry for that request. Do not wait for that entry:
  [RB-retirement step 1](RB-retirement.md#step-1-confirm-the-request) checks that request on a source of its own, and
  step 5 there restarts no request that has no owner entry: retain the volume and escalate to `{escalation_owner}`.
  Follow the Report count and row checks below for a
  reported request. Where a type-2 Report at or below `N_reg` shows only the owner's pair holding, no second own host
  ID, no key under two
  host IDs, no row with an all-zero host ID or a key whose epoch or incarnation is 0 or `0xFFFF_FFFF`, and only
  listed or `Registration::Ended` pairs beside it (step F1), go to
  [RB-retirement step 5](RB-retirement.md#step-5-exit-a-restart-the-owner-unit): the new tenure, if it serves,
  can remove qualifying registrations on its polls. Where the Report counts above
  `N_reg`, the request on `excess`, no tenure issues the removal: stop, and the request stands at the escalation
  of [RB-retirement step 3](RB-retirement.md#step-3-choose-the-exit). Where Report #1 refuses for type 1 or 3 to
  6, one key under two host IDs, or an identity outside the codec, the restart stops before its bump and asks
  again: leave the current request at step 3's escalation unless its loss rule applies.
  The restart still refuses after a removal:
  return to step F1.
- **Retry or reconcile:** before any second removal, read the shard record, the issuer's entry and the registrants
  again; a record that names another owner or a later tenure ends this step.
- **Rollback or roll-forward:** none; every registration under the key is gone.
- **Evidence:** both persons, the key, every registrant under it in the Report before the removal, the Report
  after it, the record version.

## An impaired volume

EC2 reports the active volume impaired: its status checks read `warning` or `impaired`, or its state reads
`creating`, `deleting`, `deleted`, or `error` on fewer than `loss_ticks` (2) complete observations in a row
(`zone_loop/evidence.rs`); `insufficient-data` reads no value in every state but `error`. The loop reads it impaired from the first such
observation. The shard reads `VolumeImpaired` with the blocker `VolumeImpaired`, and the loop
provisions nothing for it, alone or beside other impaired volumes. Beside a volume that reads lost, an impaired
volume of the zone holds that volume's replacement (CORRELATED-HOLD, `failover/loss.rs`).

### Step V1: Confirm the impairment and the hold

- **Effect:** READ-ONLY
- **Precondition:** a shard row reads `VolumeImpaired`.
- **Target proof:** the volume id is the shard record's active volume.
- **Action:** read the shard row in `status.json` and the volume's status:
  `aws ec2 describe-volume-status --profile {ec2_read_profile} --region {region} --volume-ids <volume id>` and
  `aws ec2 describe-volumes --profile {ec2_read_profile} --region {region} --volume-ids <volume id>`.
- **Expected invariant:** the shard row shows no `Replacing` state and the shard has no replacement receipt of a
  later generation ([reading a store record](README.md#reading-a-store-record), key `replacement#<shard>`).
- **Timeout:** none for the reads; `{recovery_wait}` for the reread of a clearing impairment and for the owner's
  return to `serving` (Deviation).
- **Deviation:** the row reads `ReplacementHeld`: the loop judged the volume lost beside another impaired or lost
  volume of the zone and holds the replacement; open [RB-correlated-hold](RB-correlated-hold.md). `Replacing`: the
  loop judged the volume lost alone and replaces it with no operator step; watch the row's `phase` on later ticks
  ([RB-control-plane](RB-control-plane.md) reads a row that stays at `Issued`), and beside a shard record of single
  reach by [RB-correlated-hold step L1](RB-correlated-hold.md#step-l1-watch-the-replacement-on-a-listed-disk).
  `LossUnconfirmed`: the loop is confirming a loss, or, beside a shard record of single reach, the owner's host does
  not answer; read the volume's state and status again on later ticks, read-only, and do not assume the
  loss will be confirmed ([RB-blocker step 1](RB-blocker.md#step-1-find-the-blocked-shard)).
  `ReplacementExhausted`: the volume is lost at the last generation; escalate to `{escalation_owner}`.
  `RetirementRequested`: the owner's entry holds a retirement request, which `assess` returns ahead of the receipt and
  of the volume's health (`failover/zone_loop/plan.rs`), so the volume can still read impaired behind the row; route
  the request as the Deviation of [RB-blocker step 1](RB-blocker.md#step-1-find-the-blocked-shard) does. Several
  shards of the zone read `VolumeImpaired`: note it for the correlated-hold diagnosis. A shard record read now names
  another active volume at a later generation: a flip to the spare moved the shard, the flip of a replacement's
  activation, where a `Replacing` row ends, or of a served retirement request, and the volume of this step is no
  longer the shard's active volume. Record the successor's `(g, owner, E)`, add these reads to the provider case of
  step V3 where one is open, confirm that the new owner passes [the serving check](README.md#the-serving-check), and stop; where it
  does not within `{recovery_wait}`, open [RB-blocker at step 1](RB-blocker.md#step-1-find-the-blocked-shard) for the shard. The impairment cleared, at this step or
  on a later pass through it: the row no longer reads `VolumeImpaired`, `describe-volume-status` reads `ok` and
  `describe-volumes` the state `in-use`, a shard record read now still names the same active volume, a read of
  `replacement#<shard>` made now shows no receipt of a later generation, and the owner passes [the serving check](README.md#the-serving-check) on reports issued after these reads:
  record them, and make these reads once more on the thirtieth status behind the first clear one or later. The row
  `shard-blocked` raises no second ticket for an impairment that returns ahead of it. Clear again: close the provider
  case of step V3 with both sets of reads, and stop; steps V2 to V4 do not run. Impaired again: this step starts over
  under the same ticket and the same provider case. Every one of these
  but the last holds, and the owner entry reads `entries.phase` held or parked or does not read `serving` within
  `{recovery_wait}`: `assess` goes on past a volume it no longer reads impaired to the record's `E`, the shard's need
  and the host-side blocker, and the owner's entry, if present, may name the refused check. A restart whose own
  sequence parks on a flip request supplies no entry for that request. Do not extend `{recovery_wait}` for that entry;
  route by the shard row's blocker. Add these reads to the
  provider case of step V3 where one is open; a row whose blocker reads `DeviceFailureHold` opens
  [step D1](#step-d1-read-the-hold), and any other row goes by RB-blocker step 1. The row no longer reads
  `VolumeImpaired`, or the volume reads `ok` in state `in-use` or `available`, another of these conditions stays
  short and no branch above matches: read again on later ticks for at most `{recovery_wait}`, then escalate to
  `{escalation_owner}` with the row, the EC2 replies and the owner entry, and stop. A volume that reads `ok` in state
  `creating`, `deleting` or `deleted`, or in state `error` on fewer than `loss_ticks` complete observations in a row,
  has not cleared: the loop reads a volume available only for status `ok` in state `in-use` or `available`, and
  impaired for status `ok` in each of those other states (`volume_health` in `failover/zone_loop/evidence.rs`).
  For such a volume, while the row still reads `VolumeImpaired`, neither this branch nor the two above it
  matches, and steps V2 and V3 run where no earlier branch matches.
- **Retry or reconcile:** read again on later ticks; `loss_ticks` complete `error` observations in a row make the
  volume lost. A row that stays `VolumeImpaired` over a volume that lists in state `error` on more ticks than
  that: read `complete.volumes` on each document, since a failed or incomplete volume listing starts the run
  again. Where it reads false on every second document or more often, no run reaches `loss_ticks` and the page
  `volume-lost` stays out however long the volume reads `error`: once two reads of this step in a row show state
  `error`, take the volume as that page does, by
  [RB-route-device step G1](RB-route-device.md#step-g1-read-the-alarms-series), and wait for no `{recovery_wait}`.
  Otherwise read the journal of the unit `kestrike-reconciler` on `{reconciler_host}` over the ticks on which
  the row stayed so (`journalctl -u kestrike-reconciler --since '{since}'`, a read of the journal alone) for its
  lines on a tick's timing, and read the lines of one tick together, as
  [a late status](RB-control-plane.md#a-late-status) reads them. A tick that printed an overrun line, a line on
  a slow publish or both, and no line on no progress: its observation counts and the volume's run goes on
  across it. A tick that printed a line on no progress, or the line on a failed reading of the clock in its
  place: the run starts again at that tick's listing where the listing answered behind the standstill, and it
  starts again where the next tick prints a gap line. A tick that printed a gap line: the run started again at
  that tick, so a gap line on every tick keeps the volume impaired; escalate to
  `{escalation_owner}` with the lines. A row that still reads `VolumeImpaired` over the volume in state `error` at
  `{recovery_wait}`, whatever share of the ticks printed a gap line: escalate to `{escalation_owner}` with the
  lines and each document's `complete.volumes`; steps V2 and V3 run meanwhile.
- **Rollback or roll-forward:** none.
- **Evidence:** the EC2 replies, the row; for a run that did not grow, the journal's timing lines over those
  ticks and each document's `complete.volumes`.

### Step V2: Confirm the owner's state

- **Effect:** READ-ONLY
- **Precondition:** step V1.
- **Target proof:** the owner entry of the active volume.
- **Action:** in a report of the owner's host read the shard's entry of the active volume, whatever tenure it names
  and also where it names none, as a parked fresh acquisition's does: `entries.read_defects`, `entries.flip`,
  `entries.recovery`, `entries.ended` and `entries.metadata`. Where
  `entries.metadata` reads `collided` or `metadata-failed`, also read `entries.retention` and every other field that
  the final held-load form in step D1's Target proof names. For the decision whether the owner serves take
  [the serving check](README.md#the-serving-check), which alone asks for the record's tenure.
- **Expected invariant:** the owner passes the check, or its entry reads a hold; it does not retire the volume on impairment evidence alone.
- **Timeout:** none.
- **Deviation:** the entry reads a retirement request, in one of three forms: open
  [RB-retirement](RB-retirement.md) for the first two, and
  [RB-blocker at step 1](RB-blocker.md#step-1-find-the-blocked-shard) for the third. `entries.flip` reads true: the
  request of a serving owner, or of a bring-up that withdrew short of `Live`. `entries.recovery.next`
  reads `flip` with `entries.ended` `retire` on the entry a fresh acquisition offers when it parks on its request
  before service, including a resumed first acquisition. A restart whose own sequence parks on that request supplies
  no such entry. Without a report entry, a captured `Exit::Retire` or parked status labelled `retire` tied to this
  owner, boot, volume and incarnation, or a kept handover for this run, opens
  [RB-retirement step 1](RB-retirement.md#step-1-confirm-the-request) for a read-only target check, not an exit. If no
  source gives the request's target, take that step's unconfirmed-request Deviation. On the fresh acquisition's entry,
  `entries.flip` reads false, since a refused sequence builds no serving authority. `entries.metadata` reads
  `foreign-format` with `entries.ended` `retire`: the bring-up parked on a whole root of another encoding version
  (`short_of_live` in `host/serve.rs`). [RB-blocker's step M1](RB-blocker.md#step-m1-recognise-the-refusal) reads the
  root version first and sends to retirement no entry its rule holds: such an entry keeps its request standing
  and the volume retained.
  `entries.metadata` reads `other-device` or `blank-device` with
  `entries.ended` `refused`: a single-reach open found a root pair its record's label does not admit, and the
  owner parks with no retirement request; open [RB-blocker](RB-blocker.md#a-single-reach-device-that-is-not-the-recorded-one)
  and stop this path before step V4.
  `entries.metadata` reads `unsupported`, `format-mismatch`, `stale-session`, `slot-unreadable` or `unloadable`, or `collided` or
  `metadata-failed` on an entry that matches the final held-load form in step D1's Target proof, or
  `foreign-format` with no retirement request, or `entries.ended` reads `fault`, with the entry held: the hold is
  no impairment hold. Route the owner entry read here by
  [RB-blocker step 3](RB-blocker.md#step-3-open-the-section-of-the-check), using the shard record's reach in the
  `format-mismatch` rows. Follow the first matching row's instructions, or that step's Deviation for a check not
  in the table, rather than sending this entry to step 1. Retain the root
  slots, the shard record and the volume, and stop this path before step V4. A provider case for the impairment
  (step V3) is a separate act: it resolves no root refusal and licenses no format, retirement or I/O enable.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** the entry, or that none was read, with the source that gave the request's target.

### Step V3: Open the provider case

- **Effect:** READ-ONLY
- **Precondition:** step V1 shows the impairment, or step D2's or step C2's read of the volume's EC2 status, made
  with step V1's two reads, shows it.
- **Target proof:** the volume id and `{region}`.
- **Action:** open a case with `{escalation_provider}` naming the volume id and the EC2 status events.
- **Expected invariant:** no state of the volume changes.
- **Timeout:** the provider's response time.
- **Deviation:** none.
- **Retry or reconcile:** update the case.
- **Rollback or roll-forward:** none.
- **Evidence:** the case id.

### Step V4: Decide whether to enable I/O

- **Effect:** `TBD - BLOCKS EXECUTION`
- **Precondition:** the provider's guidance.
- **Target proof:** the volume id, the provider case.
- **Action:** `TBD - BLOCKS EXECUTION`. No code re-enables I/O on an impaired volume, and no owner ruling names
  the decision or its approver (O-13).
- **Expected invariant:** the volume stays retained.
- **Timeout:** none.
- **Deviation:** stop.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** the decision record.

## A device command that the device held with no answer

Alarm `command-unanswered` (ticket): an entry shows a rise of `entries.unanswered`, or that count at its largest
value, 4,294,967,294, which fires on each report. A tenure's serving duties keep the count
(`host/duties_unanswered.rs`). The row has no filter, so it reads an entry of any role and phase, a tenure's
last status among them, which the host agent keeps and seals for a rise with a phase other than `serving` and
with any role. It fires on the first rise of a run of reports, and at the largest value on each report. Each
status the duties build takes a
sighting of the tenure's command table: the first status, each periodic one, one at a change of phase, the one
that ends the tenure, and the one built again behind a status the held cell refused. A sighting notes, by its
token, each command that the driver accepted and that has no answer. The sighting that first sees a command dates
nothing, since its turn's sample stands ahead of the poll that may have submitted the command, and it does not
know the command sent: the driver can hold an accepted command for its next pick. A sighting of a later sample
that still finds the command, on a turn whose tick proved the device's completion queue empty, knows it sent,
since that turn's pick ran behind the acceptance. The next sighting of a sample later still dates the command by
that sample, which stands behind the send. A later
sighting counts such a command, once for its life in the table, where two things hold: its own turn's tick proved
the device's completion queue empty, and that turn's sample, taken ahead of its poll, stands 30 s or more above
the date. So a counted command went 30 s or longer with no answer at its device. The 30 s are the bound that a
bootstrap gives each of its metadata commands (`BOOTSTRAP_COMMAND_BOUND_US`). The count reads 0 from the duties'
first status, starts at 0 again with each tenure, and never falls inside one. Reading the table sends no device
command and takes no reading of a clock.

The row has the catalog's standing form of a rise over one report, as `read-failed` and `write-failed` have it:

- it fires on the first rise of a run of reports, and a rise on the next report raises nothing more while that
  firing stands;
- a report whose count reads 4,294,967,294, the largest value, fires each time, also next to a firing, since a
  count that stands there cannot show a rise;
- a tenure's first known count above zero is a rise from zero where the report one sequence below held no entry
  of that tenure. Like every rise it fires where the report before it showed none. A run of rises belongs to
  the series of the host, the shard and the volume, whatever the tenure: behind a report on which the tenure
  before rose, a successor's first count below the largest value raises nothing more. A first count of zero
  fires nothing.

The count misses:

- an admin command, which the driver sends outside the table;
- a command whose driver call never returned, which the device may never have had;
- a held command for as long as no status turn proves the queue empty. No bound holds on that time: a turn
  whose pick delivers a completion or has no room proves nothing, and so does a turn whose poll ran no tick.
  The duties' knowledge that a command sent and the count each wait for such a proof; the send itself waits for
  none, and the date needs none. A command short of its count at the
  tenure's end stays uncounted, and the tenure's last status still counts one that qualifies on it. The count
  never comes ahead of a command's thirtieth second.

A counted command may still be answered later, and the count keeps it. The SPDK driver's own count of timed-out
commands is another count, which no entry carries: the driver counts only where its configuration names a
timeout for I/O commands, and a host's plan names no timeout for I/O commands for the owner it starts
(`timeout_io_us` in `host/plan.rs`).

The three steps below read and route. They change nothing of the cache, the device or the control plane. Step C2
can open a provider case, and step C3 sends that case its evidence, as
[step V3](#step-v3-open-the-provider-case) does. A stop of the owner process is
[RB-blocker step T2](RB-blocker.md#step-t2-stop-the-stalled-owner-process), under the persons that step names,
and this section adds no road to it. An operator's abort or reset of a device command, and a resend of one, have
no command on this tree: `TBD - BLOCKS EXECUTION`.

### Step C1: Read the firing

- **Effect:** READ-ONLY
- **Precondition:** `command-unanswered` fired.
- **Target proof:** the report of the firing comes from the alarm's writer host, and its entry of the alarm's
  volume names the alarm's shard and an `entries.tenure`. The row has no filter, so `entries.role` is this
  step's own reading of its target, beside `entries.serving` and `entries.phase` of the same entry. The role
  is the owner's reading of the last shard record it accepted: `owner` where that record names the host owner
  and the volume active, and `replacement` where it names the volume and the host its spare, each with no read
  of the own volume needed. Otherwise the owner's read of its own volume decides: `standby` where that volume's
  record lists a pair of the local host and the shard record names the volume active, and `unrecorded` where
  either does not hold. It reads no
  role where the owner has accepted no shard record, or where the record names it neither owner nor
  replacement and it holds no read of its own volume, which happens with no successor anywhere; a read that
  fails later takes nothing from an earlier one. Whether the tenure serves is the word of two other
  members, `entries.serving` and `entries.phase`. So a role other than `owner` shows neither that the tenure
  ended nor that another host serves, on a status of a serving tenure and on a tenure's last status, which the
  host agent keeps and seals for a rise of the count. This step concludes nothing from the role alone.
- **Action:** read that report and the earlier reports of the same writer host that the monitor accepted
  ([reading a host report](README.md#reading-a-host-report)): `entries.unanswered` on each, and beside it
  `entries.role`, `entries.tenure`, `entries.phase`, `entries.serving`, `entries.served`, `entries.read_failed`,
  `entries.write_failed` and `entries.report_age_us`. A firing at the largest value, 4,294,967,294, is shown by
  the firing's report alone and needs no report ahead of it. For any other firing, read back as far as two
  highest counts need: the highest
  count of the firing entry's tenure on the reports accepted ahead of the firing's, and, for the report accepted
  just ahead of the firing's, the highest count of its own entry's tenure on the reports accepted ahead of it.
  That report shows a rise in one of two ways. Its count stands above that highest count. Or, as its tenure's
  first count, it reads above zero, the report one sequence below it, of the same writer boot, holds no entry
  of that tenure, and no earlier accepted report holds a count of that tenure. Whether that report fired
  itself does not matter: a rise that fired nothing still latches the series. A count of 0 is never a rise, a
  count at the largest value fires with no report ahead of it, and an entry of another tenure of the shard and
  the volume shows nothing of a tenure's highest count. The entry of that report may name another tenure than
  the firing's: it then gives no count to compare with the firing's, and it can still latch the series. A
  report just ahead that holds no entry of the shard and the volume, or an entry with no count, shows no rise
  and ends a run: the counts 0, then such a report, then 1 fire at 1. For one tenure's reports of one writer
  boot, accepted in their order, the
  counts 1, 1, 2 fire at 2, and the counts 0, 1, 2 do not, since their run fired at 1. Out of that order the
  example fails: accepted counts 1 of a new boot, then a delayed 0 and 1 of the old boot, then 2, all of one
  tenure, fire at 2, where the last three read 0, 1, 2. Where the reports at hand do not reach that far for
  such a firing, the deviation below holds: the firing is not yet traced.
- **Expected invariant:** the reports show what the evaluator compares, in one of three readings. A rise: the
  count stands above the highest count of the same tenure on the reports of that writer host accepted ahead of
  it, and the report accepted just ahead of it shows no rise for the shard and the volume, whatever tenure its
  entry names. A lower count on an earlier report is not the cause by itself: a rise on the report next to a
  rise belongs to the run that fired already. The report with the lower count need not be the one one sequence
  below, since a report between can hold no count and a sequence can be missing. Or a tenure's first count: the
  report one sequence below, of the same writer boot, holds no entry of that tenure, no earlier accepted report
  holds a count of it, the count reads above zero, and the report accepted just ahead shows no rise for the
  shard and the volume. Or the count reads 4,294,967,294, which fires on each report.
- **Timeout:** none.
- **Deviation:** the entry reads another role than `owner`, or no role: the role alone shows neither that the
  tenure ended nor that another host serves. Record it with `entries.serving` and `entries.phase`, and go on at
  step C2 with the entry's volume, whose reading of the shard record says whether the record names another
  owner or another active volume. Step C3 follows another host's reports only where step C2 read a record that
  names that host owner of the same volume. None of the
  three readings can be read from the reports at hand: an earlier report is not at
  hand, or none at hand holds a lower count of the tenure. The firing is then not yet traced, which does not
  show it false: the monitor compares a count with the highest count of the tenure that it accepted, on
  whatever earlier report that stood. Read next the monitor's record of the reports it accepted from that
  writer host ahead of the firing; where the operator cannot read it, ask `{escalation_owner}` for it with each
  report read. Go on at step C2 meanwhile where the firing's entry holds a count above zero. The reports reach
  that far and show none of the three readings: record that with the reports, and bring `{escalation_owner}`
  the evaluator's build and the SHA-256 of the catalog it loaded; do not ask for the same reports again.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** each report read, with its host, boot and sequence and its entry's role, and which of the three
  readings held, or that the firing is not yet traced, or that the reports reach far enough and show none of
  the three.

### Step C2: Read the device by its kind

- **Effect:** READ-ONLY
- **Precondition:** step C1 read the firing.
- **Target proof:** the volume id is `entries.volume` of the entry that step C1 read, and the shard record names
  it the shard's active volume and states the shard's reach.
- **Action:** for a shard of shared or of attached reach, whose volume is an EBS volume, read the volume's
  status with the two reads of [step V1](#step-v1-confirm-the-impairment-and-the-hold). For a shard of instance
  reach (`Reach::Instance`) make no such read: steps V1 to V3 read an EBS volume and do not apply to instance
  storage.
- **Expected invariant:** for an EBS volume, the two replies name the volume of the entry.
- **Timeout:** none.
- **Deviation:** an EBS volume reads impaired: open the provider case as
  [step V3](#step-v3-open-the-provider-case) states it, and go on at step V1 once the shard's row in
  `status.json` reads `VolumeImpaired`. Instance storage: escalate the suspected device to
  `{escalation_provider}` with the entry. The shard record names another active volume: a flip moved the shard,
  and the volume of this step is no longer its active volume; record the successor and stop.
- **Retry or reconcile:** read again.
- **Rollback or roll-forward:** none.
- **Evidence:** the two replies, or the escalation for instance storage.

### Step C3: Follow the tenure and route

- **Effect:** READ-ONLY
- **Precondition:** step C2 read the device by its kind.
- **Target proof:** the reports that follow the firing, of the same writer host, with the entry of the same shard.
  Where step C2 read a shard record that names another host owner of the same volume, this step follows that
  host's reports too, and only there: a role other than `owner` in step C1 names no such host. Each writer
  host's reports are a history of their own: a rise on one host's reports latches nothing on the other's.
- **Action:** over those reports read `entries.unanswered`, `entries.served`, `entries.report_age_us`,
  `entries.read_failed`, `entries.write_failed` and `entries.tenure`. Where step C2 opened a provider case,
  send the entry and the volume's status into it. For instance storage, send the entry to the escalation of
  step C2, at `{escalation_provider}`. For an EBS volume whose two replies show no impairment, send nothing:
  the entry and the two replies stand with this step's evidence, and step C2's read is made again at the end
  of this step's timeout. Where it then shows the impairment, step C2's deviation opens the case and the
  entry goes into it.
- **Expected invariant:** the reports that follow show the same tenure. A count that stands shows no increment
  that a report can show. It is no proof that the device answered the counted command, and none that nothing
  more was counted: a count at 4,294,967,294 is a lower bound, and two reports can carry one status. A rise on
  the report next to a rise raises nothing more, and a report at the largest value fires each time, also next
  to a firing, so read the count itself on each report.
- **Timeout:** `{recovery_wait}`.
- **Deviation:** `entries.report_age_us` reads above 60 s on an entry whose `entries.serving` reads `serving`:
  `owner-report-stale` pages, once for the tenure, and [RB-route-device](RB-route-device.md) reads it.
  `owner-stalled` fired for the tenure: go to [RB-blocker step T1](RB-blocker.md#step-t1-confirm-the-stall),
  which tells a stalled owner from an idle one; a flat `entries.served` alone shows neither.
  The row `read-failed` or `write-failed` fired for the tenure: each opens its own reading in RB-route-device.
  A rise of `entries.read_failed` or `entries.write_failed` on the report next to a rise fires nothing, unless
  the count reads 4,294,967,294, the largest value, which fires on each report; so read
  both counts on each report here. Each row has its own latch: a rise of `entries.read_failed` latches nothing
  for `write-failed`. The entry names a later tenure: the tenure of the firing ended, and the new one
  counts from zero; a restart that holds at a device check is [step D1](#step-d1-read-the-hold).
- **Retry or reconcile:** none for the operator.
- **Rollback or roll-forward:** none.
- **Evidence:** the reports read, the provider case id where one is open, or that nothing was sent, with the
  entry and the replies of step C2's read and of that read made again, and the route taken.

## A start that the mark of the boot refuses

An owner's start reads the mark of the boot, the entry `cell-unstopped` of its state directory, under the
directory's owner lock (`bind/boot_mark.rs`). On a host that its configuration lists as one that may run with no
IOMMU (`no_iommu=1`), the start lays the mark ahead of its dataplane and lifts it behind an end that left no device
in reach of memory, so an owner that was killed between the two leaves a mark that holds the running boot's id. The
next start of that boot proves each function that its mappings record quiet (`storage/device/spdk/marked_start.rs`): under the bound
claim of the recorded device entry it disables the volume's controller while its bus mastering reads off
and reads it back as stopped, it proves the recorded network function as the passage below states, and
it removes the mark behind both. A start whose proofs removed the mark ends there, with status 10 and the line
`kestrike-owner: run: cell-unstopped held this boot's id, and the proofs of a quiet controller and of each recorded network function lifted it: this start took its memory ahead of the proofs and ends here; <what went back to the pool>; the next start goes on`,
or, over mappings that record no network function, the line
`kestrike-owner: run: cell-unstopped held this boot's id, and the proof of a quiet controller lifted it: this start took its memory ahead of the proof and ends here; <what went back to the pool>; the next start goes on`:
the start initializes its storage ahead of the owner lock and of the proof, so the supervisor's next start is
the first that takes all its memory behind the certificate. A start of
[several owners](#one-owner-of-several-that-share-a-drive) takes none ahead of its lock, and its line reads
`this start took no memory ahead of the proofs`. A second start, as one by hand, can take its
storage under the mark while the first start proves. So each start also reads the mark once ahead of its
storage, and one that read this boot's id there and reads no mark of this boot under the lock ends with
status 10 and a line that opens
`kestrike-owner: run: cell-unstopped held this boot's id before this start took its memory, and no mark of this boot was read under the owner lock`.
A start whose proof is refused ends with status 10 and one
line on standard error. The line
opens `kestrike-owner: run: cell-unstopped holds this boot's id`, names what refused behind the words
`no proof of a quiet controller lifts the mark:`, and ends `reboot the host before the next start`. Where files of
an earlier start stand in the pool, the line names them ahead of that end, as
`<n> files of <bytes> bytes in length stand in <directory> and stay while the pool stays mounted and the files are left`.
The supervisor starts the next owner behind its backoff, which is capped at 8 s
(`POLICY` in `bind/supervise/shell.rs`), and each such
start is refused again until a start's proof passes or the host boots again. Behind a lost store cycle no
supervisor runs: the unit stays down, and the proof is the one run by hand of
[a lost store cycle](#a-lost-store-cycle). The ticket `owner-unstarted` names the
host behind the third such start in a row, where a report states the count
([its row in RB-route-device](RB-route-device.md#decision-table), which says why no deployed host does).

A start that reads an IOMMU that contains its devices lays no mark, whatever its configuration says
(`DmaObserved::listed`). A mark of this boot that stands on such a host, as an owner of an earlier build left it,
still refuses the start as above, since the file names no build and no proof passes behind an IOMMU. The line asks
for the reboot once: behind it no start that reads the IOMMU lays another.

The mark stands for every function the killed owner had taken, and an owner takes two: the controller and
its network function, the ENI, whose receive queues can still name the dead process's memory. The start
proves both, the controller first, each under the bound claim of its recorded entry: the device lock of the
function's address, with the instance mark that the host shows there equal to the record's. Both claims are
taken ahead of the first call of either function, and each proof reads the function's mark once more behind
the open of its device file and ahead of its first write. The proof of the network function
(`storage/device/spdk/quiet_port.rs`) opens the function's device file, at which the kernel clears bus
mastering and resets the function, and reads bus mastering clear with no request pending. It then resets the device through the
device's own registers by two writes. An owner's start takes a device that still shows the reset of a start killed
between those two writes out of it first, by a write of 0 and a bounded wait until the reset reads off. The proof
reads back the reset seen on and then off, the three admin queue
addresses at 0, bus mastering clear and Transactions Pending clear. A function that shows no function-level
reset, one that another process holds open, and one whose reset at the open did not work are refused ahead
of every write. The mark is removed behind one certificate for each function that the mappings record and
behind nothing else. A start whose mappings record a network function therefore ends refused, with the mark
standing, wherever that function's claim or its proof is refused: the line names
`the network function's bound claim:` or `the network function at <address>:` with the step by its number
and name. No owner's dataplane starts without a network function (`DataplaneError::NoEni`). So for every
owner the ways past a mark of the running boot are a start whose proofs pass and the reboot.

The proofs have two things to show: the functions write no memory of the dead process now, and the next user
that sets bus mastering again does not go on with the queues that the dead process gave them. For the network
function both rest on the reset and on the queue addresses that read 0: a bus mastering bit that reads clear
shows neither, since such a function was seen to write on until its reset. The proofs undo no write that a
function made between the kill and that reset: the files that the ended owner leaves in the pool hold that memory, as
[the section below](#what-an-ended-owner-leaves-in-the-pool) states. That the reset makes the network
device forget its data queues rests on the device's specification, since no register shows them.

The mark names a boot and no device. While a mark holds the running boot's id, release no device of that
state directory and bind none: a proof behind a new bind would show the new record's controller quiet and
nothing of a function the mark was laid for. Behind a release, a bind of another volume would give the
proof that volume's controller, and a bind of the volume alone would give it a record that names no
network function. `kestrike-bind` holds the rule. A bind, with `--earlier-boot` or without, and a release,
with `--detached` or without, read the mark under the state directory's owner lock, ahead of the record and
of every device, and refuse with exit status 1 and the line
`kestrike-bind: Marked: cell-unstopped holds this boot's id: a process may have taken this state directory's device in this boot, and no stop of it was proven; reboot the host before the next start`,
with no driver file, no network state and no record written. An entry at a name
`cell-unstopped.<pid>.aside` that holds this boot's id refuses the same way, and so does an entry that does
not read as the mark of another boot. The mark of another boot bars neither command. `kestrike-soak`
keeps the owner's rule where it runs under `KESTRIKE_ALLOW_NO_IOMMU=1` on a host with no guest IOMMU, in its soak run
and in its device acceptance mode. It lays the mark ahead of the memory that it gives the volume's controller and lifts it
behind each end that showed that controller stopped or gave it no memory, so a soak that a signal killed or that parked
leaves a mark of the running boot. The next soak over the directory then ends with exit status 2 and the line
`kestrike-soak: cell-unstopped holds this boot's id: a process may have taken this state directory's device in this boot, and no stop of it was proven; start this state directory's owner once, whose proofs lift the mark, or reboot the host where no owner is set up here`:
a soak makes no proof of a quiet controller and lifts no mark of an earlier start in its boot. Behind a soak that was
killed, and behind one that parked once its process has been ended, start the owner whose configuration names the
state directory once: it takes the proofs above. Where no
configuration of an owner names it, or that start is refused, the reboot is the one way on. The owner's start behind the lift can end
`ended rerun: Rerun(Records)` with status 3 over the volume that the soak wrote, as it did on one host: the soak's store
holds the shard's record and none of the volume, and no start adds one beside it. That end is no fault of the proofs, and the next soak is admitted once the owner's unit is stopped. Behind an owner, the way on is the
reboot and, behind it, the bind with `--earlier-boot`
([RB-bind-volume](RB-bind-volume.md#the-bind-at-boot)), or one start of that directory's owner whose line ends
`the next start goes on`, behind which a bind, a release and a soak are open again. Behind an owner's lost store
cycle the unit stays down, that one start is the run by hand of [a lost store cycle](#a-lost-store-cycle), and
its step S7 stands ahead of every release, bind and detach of the volume. Remove no
entry `cell-unstopped` by hand inside that boot either, at its name or at a name `cell-unstopped.<pid>.aside`:
the removal skips every check of the proof, and the next start then goes on beside a function that no reset
has ended and that can still write the memory of an ended process.

A start that lays the mark keeps its memory in files of a directory under the hugepage pool, and
it is refused, with the pool's path in its line, where the group or other users can write the pool's directory
while its sticky bit is clear, because another user could then rename the directory that holds a killed
owner's pages: give the pool's directory mode 0700, or set its sticky bit, and start again.
It is refused as well where a user other than root and the owner's own owns the pool's directory, since the
sticky bit leaves a directory's owner the right to rename each entry: give the directory to root or to the owner's user.

On this tree the owner binary is a lab build ([RB-activation](RB-activation.md)). Its proof takes the mark of
the instance that the entry's bind bound from the mappings record that it holds to the boot: a bind writes
mappings format 5, which states that mark for each device. Over a record of format 4, which states none, the
proof refuses
ahead of every device access, with `the mapped device entry carries no mark of the instance its bind bound`.
Over a record of format 5 the start goes on to the claims and the proofs above. On one host of
one instance type, 29 kills of a serving owner each ended with the owner serving again and no boot behind the
kill. An owner killed inside its own proof can leave the network device in its reset: the owner's next start ends
that reset and makes a whole one of its own, as above. A device that does not end it is refused at step 6 with
`the reset that stood on entry: reset in progress stayed set in DEV_STS`, and the reboot that the line asks for is
the way on. On one Graviton host with no IOMMU, at the build `9070aec9aa38` on 2026-12-30, that first write ended
11 of 11 standing resets at the start's first look, about 1.06 ms behind the write, and the start behind each
served: six of the resets were made by hand, an earlier build had just refused one, and four were left by a kill of
the lifting start between its two writes. One card, with no load. A card that does not leave its reset is read by
cases alone.

A shard whose record states single reach (`Reach::Instance` or `Reach::Attached`) is given no standby, so
nothing serves it until a start passes.

### One owner of several that share a drive

No shipped program starts several owners over one drive. This section states what such a process leaves
([the state root](RB-bind-volume.md#the-root-of-a-drive-that-several-owners-share)).

An owner whose end gave no proof that its network function or its range of the drive stopped is held: it starts no
more in that process (`Ending::held` in `host/owners.rs`). Its function keeps bus mastering and can still write the
owner's memory, which stays mapped and counted.

What the end left decides how long the other owners serve:

- Where the network function showed its stop, the range's commands ended, and the teardown alone passed its deadline,
  the other owners of the drive serve on.
- Where the range's commands did not end within 30 s of the owner's end, the drive closes, and every owner of the
  process stops with it (`Drive::turn` in `storage/device/spdk/drive.rs`). The process ends by row 6 of
  [its table](#how-the-process-of-several-owners-ends).
- Where the network function showed no stop, each other owner serves until its own next end and starts no more in the
  process (`Ending::lost`). An owner that waits for its first or its next start at that moment starts no more either.
  One line for each such owner reads `owner <n> starts no more: the port of owner <k> is not proven stopped`, with owner
  k the one whose function showed no stop. Once the last of them has ended, a line that opens
  `every owner of this process has ended` names what each held owner still holds, and the process ends as
  [the table below](#an-owner-that-prints-no-stop-is-shown-of) states for its host.

On a host with no IOMMU an owner starts once in a process. The file of its arena stands until the drive closes, so
behind each later end of that owner, a planned roll and a lost tenure among them, its next start is refused with
`owner <k> mapped its range's arena in this process`. Its range is then out until the process starts again, and the
other owners serve on. Restart the process at the next planned restart; that ends the other owners with it.

The host report holds one entry for each owner, under its range's name and shard k + 1. An owner that starts no more
in the process keeps its entry for as long as the process lives: from about two seconds behind its last status the
entry reads `entries.phase` `parked` and `entries.ended` `fault`, with no serving state unless the tenure had
withdrawn or closed, and the counts and the recovery part of its last status. `owner-ended-fault` fires on it for that
range alone, and a refusal that the recovery part names keeps its own alarm. An owner whose starts are refused ahead
of its first status, one behind another, has the same entry until one of its starts publishes a status. An owner that
never started, since owner 0 ended for good ahead of the format, has it as well. Behind an asked stop, and where the
process ends for want of room, `entries.ended` is the label of the owner's own end, or `fault` where that end was a
served tenure's `rerun` with no plan. The word `status` of the supervisor states no phase and no withdrawal label for a
child of several owners: each `status` line of the record ends in `shard=`.

- Each start of an owner says `owner <k>: serves range <name> as shard <k + 1> through the network function <address>`.
  The address is the one that the record in `owner.<k>` holds.
- On a drive with no format yet each later owner waits for owner 0, whose start gives the first range its format. Where
  owner 0 is refused ahead of it, one line reads `owner <k> waits to start: the drive's first range has no format yet`
  and ends with the cause of owner 0's end. Mend that cause: owner 0 starts again behind its backoff, and the others
  behind its format.
- Leave the process running while an owner of it serves. A restart ends every owner of the drive.
- A line `owner <k> has not ended <n> s behind the stop of every owner: the process waits for its thread` sets no
  bound: the process waits for that thread. Where the thread ends later the process joins it and goes on to its own end.
  Where it never ends, a kill ends the process, by the unit's stop timeout or by hand, and the next start then proves
  each function quiet or asks for the reboot.
- Release nothing and bind nothing in the root or in any `owner.<k>` while the process runs. The process holds each
  function's VFIO group, and a release ends `VfioInUse`.
- Go by the act in the held owner's line: stop the process at its next planned restart. On a host with an IOMMU the
  owner starts with the process. On a host with none the next start proves each device quiet and ends, and the start
  behind it serves. Where that proof is refused, its line asks for the reboot: ask for it as
  [step M1](#step-m1-read-the-refused-start-and-ask-for-the-reboot) does. The reboot takes every owner of the host down,
  those of its other drives among them.
- Behind the process's end, read the mark of the boot in the root and in each `owner.<k>`. A mark in the root bars the
  binds and the releases of the root and of each `owner.<k>` below it, so the record of each owner names the function
  that it was served with until a start's proofs lift the mark or the host boots again. A mark in an `owner.<k>` bars
  that directory alone. Where an owner was held, release no directory of the root inside that boot, whatever the marks
  read.
- A start of the process whose line opens `owner <k> in <directory>: cell-unstopped holds this boot's id` found a mark
  in that owner's own directory: a process served there by itself, or as a client, and no stop of its function was
  proven. No start of several owners lifts that mark. The line asks for the reboot, and so does its status 10.
- Behind the reboot bind the drive and then each `owner.<k>`, each with `--earlier-boot`.
- Behind the reboot and ahead of the start, release each `owner.<k>` that the process does not serve, and remove any
  other entry of such a name: a record of an earlier boot there, a link or a file refuses the lift behind each later
  kill, so each kill would cost a boot.

#### How the process of several owners ends

The last line of a run that reached the bring-up opens `kestrike-owner: run: the owners of the drive ended:` or
`kestrike-owner: run: the start of the owners is refused:`. A start that ends ahead of the bring-up prints its cause
behind `kestrike-owner: run:`, with status 1, 2 or 10. The status names the end:

| Exit status | What ended the process | What follows |
| --- | --- | --- |
| 0 | A stop was asked, and each device is shown stopped. | Nothing. |
| 1 | The start was refused ahead of the first owner. It took no device, or each device is shown stopped. | The supervisor's next start. |
| 2 | The command line, the configuration or the key file is refused, or the build does not serve the drive. No device was taken. | Correct what the line names and start the unit by hand: it starts nothing behind status 2. |
| 3 | No owner starts again in this process, or the host's table has no room for what an owner's end kept mapped. A line of that owner names the sum. | The supervisor's next start, which starts every owner. |
| 6 | The drive closed: its controller was lost, or it closed for one owner. That is where a command of the owner's range does not end within 30 s of its stop, where a write of the owner fails, and where an owner that has served gives no status for 60 s and does not end within 30 s of its stop, each counted by the loop's turns. A line above the last names that owner by its index (`unanswered`, `unwritten` and `silent` of `host/several.rs`). Behind an owner that gave no status the last line names it too: `the owners of the drive ended: owner <k> said no status for 60 s and did not end within 30 s of its stop, so the drive closed`. | The supervisor's next start. |
| 8 | A line of the run was not written whole. The line ahead of the last one names the end. | The act of that end, and a report to `{escalation_owner}` that the unit's stream took no whole line. |
| 9 | An owner's store cycle ended. That owner started no more, and the others served until the process ended. | The unit stays down until the acts of this row are done; for one owner, [a lost store cycle](#a-lost-store-cycle) has the whole order. First keep what `kestrike-owner status` prints and a copy of the supervisor's record in `{evidence_store}`; then the operator's `reset`. It empties the store of every owner of the drive, the supervisor's record and the local records in the drive's root and in each `owner.<k>`. Ahead of the next start, do for every range of the drive the two acts that [RB-activation](RB-activation.md) states ahead of a new cycle: stop each client of the earlier cycle, and wipe the range's metadata prefix. Then start the unit by hand, since it starts nothing behind status 9. That start makes each range's first records. Over a range that was not wiped it opens `refused MetadataOutcome::OtherDevice`, and that owner parks and serves nothing. |
| 10 | The mark of the boot ended the start ahead of its bring-up: the start's proofs lifted the mark, or the mark stands. | The act that the line states: the next start where it holds `the next start goes on`, else the reboot, as [the section on the mark](#a-start-that-the-mark-of-the-boot-refuses) says. Behind a lost store cycle the unit stays down, and that start is the one run by hand of [a lost store cycle](#a-lost-store-cycle). |
| 13, or a parked process | A device is not shown stopped, or a step unwound. The line ends `a device is left in reach of memory` ahead of the act. Where a store cycle ended too, the status is 9 in the place of 13. | The act that the line states, by [the table below](#an-owner-that-prints-no-stop-is-shown-of). Behind status 9 the unit stays down, and the acts of the row above come first ([a lost store cycle](#a-lost-store-cycle)). |

#### The stop of several owners

A stop of the unit asks every owner at once. Their drains run side by side. The parts that change the libraries'
memory run one owner behind another, and the drive's controller stops behind the last of them:

| Stage | Bound | Where it stands |
| --- | --- | --- |
| Each owner's drain, side by side | 30 s | `PATIENCE_US` of `host/range_serves.rs` |
| The end of each owner's store lane, side by side | no bound: the owner waits for the store call that runs | `Lane` and its `end` |
| The proof that each range's commands ended, side by side | 120 s | `STOP_BOUND_US` of `host/several_ranged.rs` |
| The reset of each owner's network function, one behind another | no bound in the process; about 8 s each by the reset's own waits | `reset_shown`, and `PENDING_READS` of the function's configuration space |
| The holder's proof for each range that gave none, side by side | 150 s | `patience` of the trait `Owner` |
| The undo of each owner's memory, one behind another | 60 s for each owner | the teardown of `Plan::dataplane` in `host/plan.rs` |
| The disable of the drive's controller | 30 s, inside the 150 s where that wait runs | `DRAIN_BOUND_US` of `storage/device/spdk/drive.rs` |
| The release of the process's own dataplane | 60 s | the same teardown |
| The run's two streams and the supervisor's | 6 s | `DRAIN` of `run/lines.rs` and of `supervise.rs` |

The longest road through the bounds is a drive that proves its stop late: 366 s plus 60 s for each owner, which is
486 s for 2 owners, 606 s for 4 and 846 s for 8. The two rows with no bound come on top.

The owner's unit is set for one owner. It ends the process by a kill 150 s behind the stop (`TimeoutStopSec`), which is
shorter than each sum, so a stop that still runs then ends by that kill. On a host with an IOMMU the next
start goes on to its ordinary admission where no mark of this boot stands. On a host with no IOMMU a kill
leaves the mark of the boot where the process had written it and had not lifted it. Where no mark stands, the next
start is an ordinary one. Where it stands, the next start lifts it where its proofs hold, and ends; a pool file that it
could not remove stays on the host. The start behind that one is an ordinary start, which the host's free pages can
still refuse. Where the mark still stands behind it, the act is the one that the
start's line names ([the section on the mark](#a-start-that-the-mark-of-the-boot-refuses)). Ahead of the first start of several owners on such a unit, state `TimeoutStopSec` in a
drop-in of that instance: the sum, 8 s for each owner's reset and 24 s for the steps between the stages, which is 526 s
for 2 owners, 662 s for 4 and 934 s for 8. A store call that does not end outlasts each of them. The rows are
bounds and no times seen: over a scripted drive and scripted cards the stop of two owners took 12 to 13 ms in 20
runs, with no time of a device in it, and no run on a device has timed one.

Each owner's registration, its undo and its port's start and stop hold one lock of the process, since they change the
libraries' memory. A turn of the drive's holder waits 30 s for that lock (`PASSED_US` of `host/several_ranged.rs`) and
then goes on without it: it closes and disables the drive and frees no queue pair, and its next turn under the lock
frees them. At the end of a disable the library frees one small element of its own from DPDK's heap, its map of queue
numbers (`nvme_ctrlr_disconnect_done`), in such a turn as well. That heap holds a lock of its own around each call, and
it gives pages back to the system only where everything of their allocation is free.

### What an ended owner leaves in the pool

On a host that its configuration lists as one that may run with no IOMMU, and on which its start reads no IOMMU that
contains its devices, an owner takes the memory that its devices reach, the arena and the native libraries' own,
from named files in the pool of huge pages. They stand in
`kestrike-held-<device>-<inode>` under the pool's directory (`hugepages` of its configuration), which is named by the
numbers of the owner's state directory and holds one numbered directory for each start.
A start through the crate's bring-up that keeps no memory in such files, as a hosted client's, is refused ahead of the native library's start, with `<directory>: ... name the mount of the hugepage pool` in its line, where its
hugepage directory resolves to a `kestrike-held-` directory or to one below it, through a link as well, or does not resolve, since the library's
start would unlink the files a killed owner left there: give it the pool's mount.
Each start of a shipped program goes through that bring-up, whose environment stage makes the check (`Environment::initialize_placed`).
The crate's public `Environment::initialize` makes the same check, ahead of the library's start.
A start that ends with no device left in reach of memory removes its own. An owner whose process ended in any
other way leaves its files, whether a start follows it or not: by SIGKILL, by the unit's stop timeout, by the kernel
for want of memory, or by a crash. The kernel gives the pages of a standing file to no other process, and the
commands that the ended owner left open name those pages.

Such a start checks where each range lies that it lets into a device's reach, and lists it. Where it holds a range
at its frames, an arena or a page that the native library maps, it reads the process's table of mappings and lets the
range in only where every byte of it lies in a shared mapping of a file that the start's directory names at that
moment, in the directory itself or in one of its `owner.<k>` directories. Each range that it lets in stands in the file
`held-pages` of the start's directory. Its first line reads `held start <pid> <directory>`, and each further line is
one part of a range that lies in one mapping: its addresses, its offset in its file and the file's name below the
directory, in hexadecimal, and the text ends at the file's first zero byte. The list is one page of the pool, taken
ahead of the first check and the first frame read, and it goes with the start's other files. A range that the check
refuses is refused at its hold, with nothing pinned and no frame read: the initialization returns the first such
refusal of a page of the library that stands at the library's return, a registration refuses its arena, and the
line holds `step: Outside(`, or `registration: Outside` where the soak tool's registration refuses, with the range's
addresses and what the kernel reads there; a list that the start
cannot lay ends it with `step: List`, and a table of mappings that does not open with `step: Mappings`.

The list speaks for a held start alone: an owner's, and a run of the soak tool, which holds its start under an owner's
lock as an owner does. A hosted client, a cell and the test builds take no named file, so nothing installs the check
for them and they write no list. The check holds nothing against a writer with the owner's user or root, a cleaner of
temporary files or a last unmount of the pool, since nothing seals a file, and nothing against a frame that the host
moves behind the end of the process. A killed start's pages stay while four things hold:

| What holds | Who shows it |
| --- | --- |
| The mapping is shared | The start's check, of each range where it holds the range. |
| The name stays | The start's check, where it holds the range; behind that, the next start removes the names only behind its proofs of quiet devices. |
| Nobody cuts the file | No program of the owner truncates a held file or punches a hole in one ahead of those proofs. Nothing stops another hand. |
| The pool stays mounted | A start reads that its directory stands on the pool's file system, with the arena's page size, and that each file stands on the directory's device. That the mount stays is the host's setup. |

The check and the list change nothing of what the next start does behind an end that is not proven: it proves the
devices quiet or asks for the reboot, as this section and [step M1](#step-m1-read-the-refused-start-and-ask-for-the-reboot) state.

Three things follow for a person.

- **Leave the files.** Remove none, unmount no file system of huge pages, and run no program that clears its directory.
  Each of these gives the pages to other processes while a device can still write them. One road
  of the owner's removes another start's files: the start that lifts the mark of the boot removes those of the
  earlier starts of its own state directory, behind the certificates of each recorded function and ahead of the
  mark's removal, and its line counts them. It keeps the files of a start whose own lock on its directory is
  held, and of a build that takes none, and the line then holds `no lock shows that its start ended`. A start that
  finds no mark of the boot removes no file of an earlier start, for one owner and for
  [several](#one-owner-of-several-that-share-a-drive): what a lift left stays until the host boots
  or a later start lifts another mark. The boot of the host empties the pool. The last unmount of that file system gives the pages back as well, inside the boot, and the mark of the boot then stands with nothing held behind it.
- **Files that stay behind a lift can leave the host too short for the next start.** The line of the lift then holds
  `files of this owner's earlier starts under <directory> stay: <error>`. Each lift of several owners ends
  `the next start goes on where the pool has room for it`. A later start tries such files again only where
  it lifts another mark, and one of several owners that has no room names the directory in which they stand. Where the next start is short of pages, reboot the host as [step M1](#step-m1-read-the-refused-start-and-ask-for-the-reboot) does: that
  ends every such file. Remove none by hand. Keep the configuration's `hugepages` until a start has lifted the mark:
  a lift reads its own pool alone, and what stands under another mount stays until that reboot.
- **Each such end costs one owner's device memory until a start lifts the mark or the host boots.** A line on a
  short pool counts the arena's pages alone. The native library takes pages of its own beside them, 2 beside an
  arena of 21 on the one host that was read, and the start's list takes one page more, so lay the pool for all three. Each end of an owner by a kill keeps that many pages until a start lifts the mark or the host boots, so the pool needs them once more for each such end that no start has cleared. `grep HugePages_ /proc/meminfo` prints the pool's
  count and what is free, and `ls -lR` of the owner's directory, as root, prints the files. A start of any
  owner of the host that finds too few free pages is refused: its line holds `the dataplane did not start: Arena(`
  with `code: OsCode(12)` or `code: OsCode(14)`, or `the dataplane did not start: Environment(` where the pages run
  out at the native library's own memory, or at the start's list, whose line holds `step: List` with `code: 12`, or with `code: 14` where the page is refused at its fault. A line that holds `Environment(Unprobed {` gives the library's own last
  words and the count of free pages: the library ended ahead of its first call of a device's driver, so the start
  removed its files and its mark, and the next start needs more free pages and no reboot. Where files of an ended owner stand beside such a line, the reboot that
  [step M1](#step-m1-read-the-refused-start-and-ask-for-the-reboot) asks for gives them back. A line that holds
  `the dataplane did not start: Environment(Directory(` is the refusal of a hugepage directory that this section's
  opening states, which no shortage causes and no reboot ends: its act is the directory. A line that holds
  `Environment(Config)`, `Environment(Capture)`, `Environment(PreInit(`, `Environment(Core {` or
  `Environment(AlreadyInitialized)` is no shortage either, and no file of the pool causes it: give that line to
  `{escalation_owner}` as a matter of its own, apart from the reboot. A line that holds
  `the dataplane did not start: Dma(` with `no IOMMU pins a huge page here` is another refusal, which no file of the
  pool causes: the host's kernel can move a huge page by itself, and
  [the bind runbook's section on such a host](RB-bind-volume.md#a-host-whose-kernel-can-move-its-huge-pages) has its
  act.
- **A soak's files stand there too.** On a host with no guest IOMMU a `kestrike-soak` under
  `KESTRIKE_ALLOW_NO_IOMMU=1` takes its memory from files under `/dev/hugepages`, in the directory named by the numbers
  of its state directory. The owner's start that lifts the mark removes them where the owner's `hugepages` names that
  mount. Under another mount they stay until the host boots, and the line of the lift then reads
  `no file of an earlier start stood under <its pool>`. What a soak that a signal ended leaves is stated in
  [its section](RB-bind-volume.md#the-soaks-inputs-refusals-and-verdict).

### An owner that prints `no stop is shown of`

An owner's network function writes on until it is reset, so an owner that ends, and a start that is refused
behind its environment, resets the function through its own registers and then by the kernel's reset. Where
neither is shown, one line on standard error opens `no stop is shown of the function at <address>:` and names
what the reads gave. A stop of the volume's controller that is not proven, a stop that passed its deadline, a
release held behind one, and a start or an incarnation that unwound print a line that opens
`kestrike-owner: run:` with the cause. Take each by its end:

| The line ends | What it means | What it asks |
| --- | --- | --- |
| `this process ends and removes nothing more: this owner's next start proves the devices quiet or asks for a reboot of the host where it finds the mark of this boot, and goes on where it finds none` | The configuration lists the host (`no_iommu=1`), and the start read no IOMMU that contains its devices. The process has ended, as a killed owner ends: each page that a device was given lies in a file of this start. The end removes neither the files nor the mark, and the next start goes by what it finds. Status 13 is the end inside the owner's stop, at a deadline or behind an unwind; a start that was refused ends with status 1, and an incarnation whose release was held with its own status. `kestrike-owner status` shows the end by that status. | Nothing ahead of the next start, which runs the proof of quiet devices where the mark stands. Behind status 13, first make the read that [a lost store cycle](#a-lost-store-cycle) states for a lost cycle that ends otherwise. The end of a lost store cycle is no end of this row: its line opens `the store cycle is lost`, the unit stays down behind it, and the operator's `reset` comes first and that start second, as the one run by hand of [a lost store cycle](#a-lost-store-cycle), since the supervisor starts nothing ahead of the reset. That part has the whole order, and its first step keeps what `kestrike-owner status` prints and a copy of the supervisor's record in `{evidence_store}` ahead of the first `reset`, which empties that record and the shard's store records. Where that start is refused by the mark, the reboot, by the request of [step M1](#step-m1-read-the-refused-start-and-ask-for-the-reboot). Where the line holds `the probe:`, the words behind it are the driver's own: for a want of memory, or a count of free pages near zero on the run's last line, give the pool more pages first. |
| `this process keeps the memory that the function can write: the host's IOMMU contains the function, so end the process`, or `the process keeps its custody: the host's IOMMU contains its devices, so end the process` | The host has an IOMMU that contains the devices, whatever the configuration's `no_iommu` says. The process is parked for good: its unit reads active, and it serves nothing. For an owner, `kestrike-owner status` shows that start with `phase=KeepsCustody` until its `end` row, and a `line` row whose text opens `custody ` and repeats the line. The IOMMU lets the devices write this process's own memory alone, and takes that away with the process. No stop request ends it. | The end of the process, by a kill or by the timeout of its unit's stop, and its next start. No reboot. Behind a lost store cycle, which the line's opening `the store cycle is lost` or the read of [a lost store cycle](#a-lost-store-cycle) for a parked process shows, the unit stays down: the end is the stop of the whole unit alone, as that part orders it, since behind a kill of the process alone the supervisor starts its next child. |
| `that owner's own line behind this one states the act` | The function is one owner's of [several that share a drive](#one-owner-of-several-that-share-a-drive). The process goes on, and its other owners serve until their own next ends. | The act in that owner's next line, which opens `owner <k> ended with a device`. |
| `this process keeps the memory that the function can write: send it no signal, and ask for a reboot of the host by a platform reset` | A program that holds no named files, as a hosted client, is parked for good on a host with no IOMMU. A mark of the boot can be lifted by a next start whose proof passes; this process can not. | The reboot, by step M1's request, with this line. Until then leave the process, its files and the mark. A reboot of the host's system signals the process itself, and on one host its kill came about 6 s ahead of the new kernel: for those seconds only the kernel's own reset of the function, which comes with the end of the process, stands between the function and pages that the host uses again. A forced stop of the instance sends the process nothing, and it loses the bytes of a disk that leaves with its instance. |

### Step M1: Read the refused start and ask for the reboot

- **Effect:** READ-ONLY
- **Precondition:** the journal of the owner's unit on the owner's host shows runs of one volume that end with
  status 10, or the newest end of that volume's supervisor record reads `exit=10`. Where the ticket `owner-unstarted`
  opened this step, it names the host and no volume: read the record of each owner's supervisor on that host. A run
  that ended with status 1 for want of pages beside files of an earlier start comes here as well.
- **Target proof:** the run's line names `cell-unstopped`, and the state directory that the volume's
  configuration names holds an entry of that name. Behind status 1, the run's line finds too few free pages, and
  files of an earlier start stand in the owner's directory under the pool.
- **Action:** read the last line that each refused run wrote to standard error, in the journal of the owner's
  unit, and the newest end of the supervisor's record, which the owner binary's word `status` prints. The
  access of both reads on the owner's host: `TBD - BLOCKS EXECUTION`. Read the shard record's reach and its
  standby. Remove no entry `cell-unstopped` by hand inside the boot whose id it holds, at its name or at an
  aside name, as this section's opening states. Take the line by its form:

  | The line | What it asks |
  | --- | --- |
  | `cell-unstopped holds this boot's id: ... no proof of a quiet controller lifts the mark: <what refused>; [<n> files of <bytes> bytes in length stand in <directory> and stay while the pool stays mounted and the files are left;] reboot the host before the next start` | A reboot of the owner's host. `<what refused>` is the entry with no instance mark, the mappings, the bound claim of the volume or of the network function, a step of the controller's proof by its number and name, the same of the network function's proof behind `the network function at <address>:`, or the mark's removal. The part in brackets stands where files of an earlier start do ([above](#what-an-ended-owner-leaves-in-the-pool)); leave them. |
  | The first line above with `lifts the mark: owner <k> of the earlier process: <what refused>` | The same reboot. The part names owner k of [a drive that several owners share](#one-owner-of-several-that-share-a-drive): the lock of its state directory, its mappings, the bound claim of its network function or a step of that function's proof. Where it holds `release <directory>`, release that directory behind the reboot and ahead of the start, if the start serves no owner k. |
  | The first line above with `lifts the mark: the owners' records below this state directory did not list: <directory>: <error>` | The same reboot. Where the line holds `remove that entry`, a link or a file stands at the name of an owner's directory: remove it behind the reboot and ahead of the start. Escalate with the line where it names another error. |
  | `cell-unstopped holds no boot's id; reboot the host before the next start and remove the file` | A reboot of the owner's host, and behind it the removal of the entry `cell-unstopped` from the state directory. |
  | `cell-unstopped held this boot's id, and the proof of a quiet controller lifted it: ...; the next start goes on`, or the same line with `the proofs of a quiet controller and of each recorded network function` | Nothing. The proofs passed and the start removed the mark, and the supervisor's next start meets none. Record the run. Behind a lost store cycle the unit stays down, the run was by hand, and [a lost store cycle](#a-lost-store-cycle) has what follows. A start of several owners ends that line `where the pool has room for it`: [their item](#what-an-ended-owner-leaves-in-the-pool) has the act if the next start is short of pages. |
  | `cell-unstopped held this boot's id before this start took its memory, and no mark of this boot was read under the owner lock: ...; the next start reads the mark again` | No reboot by this line alone. The start read this boot's id ahead of its storage and read no mark of this boot under the owner lock, and it ended. A lift between the two reads leaves that: another start's proof, or the proven stop of the owner that laid the mark. So does an entry of other bytes, and one that did not open or read under the lock. Record the run, and take the next start's line by its form. |
  | `cell-unstopped did not read before this start took its memory (<error>), and no mark of this boot was read under the owner lock: ...; the next start reads the mark again` | No reboot by this line alone: the start's first read of the mark failed, its read under the owner lock gave no mark of this boot, and the start ended. The line does not say that no mark stands: the read under the lock gives none for an absent entry, for an entry of other bytes and for one that did not open or read, as under a file mounted over the name. Where `<error>` reads `the file cell-unstopped stands on another mount (mount ID <m>) than its directory (mount ID <n>)`, a file is mounted over the mark's name, and each start ends with this line while it is: take the mount away, and the next start reads the mark again. Leave the entry under the mount as it stands: it can be a mark of this boot, and nobody removes it by hand. With any other `<error>`, escalate with the line where the next start prints it again. |
  | One of the lines above with `cell-unstopped.<pid>.aside` in the place of `cell-unstopped` | What that line asks. The entry is a mark that a removal set aside (`bind/boot_mark.rs`). No proof lifts a mark at that name, so one that holds this boot's id asks for the reboot. |
  | `cell-unstopped stands and the host's boot id cannot be read; reboot the host before the next start`, or the same line with `is malformed` | A reboot of the owner's host. |
  | `cell-unstopped: <step>: <error>` | No reboot by this line alone: a read or a removal of the mark failed. Escalate with the line. |

  Read the unit's journal once more ahead of the request. Where a later run's line ends
  `the next start goes on`, ask for no reboot.
  Where a later run's line ends `the next start reads the mark again`, ask for none on the strength of the
  earlier line; the start behind it reads the mark again, and its line decides, taken by its form.

  Ask `{escalation_owner}` for the reboot by that word, with the host, the volume and the line: a reboot of the
  instance, which keeps the host's local disks and its attachments, by a platform reset and no kexec. A kexec
  starts a kernel under a new boot id with no reset of the platform: the next start would read the mark as
  stale and remove it, and nothing would have shown a device quiet. An owner's start reads the instance's id
  and the kernel's boot id, and neither tells a kexec from a reset, so the request has to say it. Say with
  the request that a stop and start
  of the instance, its termination and its replacement are other acts, and that each of them loses the bytes of
  a disk that leaves with its instance, as the disk of a shard of reach `Reach::Instance` does. Ask with the
  request who binds the host's devices behind the reboot, the unit `kestrike-bind.service` or an operator by
  [the bind at boot](RB-bind-volume.md#the-bind-at-boot): the reboot returns each bound device to its kernel
  driver, and the owner's start passes only behind a bind of the new boot. The reboot's
  command and its approver: `TBD - BLOCKS EXECUTION`, since no owner ruling names either, and the reboot takes
  every owner of that host down for its length.
- **Expected invariant:** every refused run leaves the mark with its bytes and takes no memory of the
  dataplane. A run whose proof removed the mark leaves none and takes no memory of the dataplane either.
  The first start under another boot id reads the mark as stale, removes it and goes on to the mappings,
  which it holds to the host's instance and the running boot. The record that the reboot kept names the
  boot that ended, so until a bind of the new boot has written its record each start ends with status 1 and
  the line `kestrike-owner: run: the mappings are not this host's from this boot: Boot`.
- **Timeout:** none for the read. A shard of single reach serves nothing while the starts are refused.
- **Deviation:** a run ends with status 10 and the line of a lifted mark, and the run behind it goes on to
  its bring-up: a start's proof lifted the mark; record both runs and stop. Behind a lost store cycle no run
  follows a lift: the unit stays down, and [a lost store cycle](#a-lost-store-cycle) has the order. The line names step 6 or step 7
  of the proof on each start: the controller does not read as stopped, or the function keeps a request
  pending; ask for the reboot and name the step. The line names
  `the network function at <address>: step 6` and reads `reset in progress stayed set in DEV_STS`: the device did
  not end a reset, the start's own or, where `the reset that stood on entry:` stands ahead of those words, one that
  a killed start left. Ask for the reboot at the first such line. The runs behind the reboot end with status 1 and the line
  of the mappings that the Expected invariant gives: no bind of the new boot stands; read the state of the
  unit `kestrike-bind.service` where the host has it, and take the bind to
  [the bind at boot](RB-bind-volume.md#the-bind-at-boot). A line that holds `this owner's earlier files keep their pages` asks for the reboot of step M1, with status 1 as well. The runs end with another status than 10 and
  another line than those: this section does not apply; read the status in the owner binary's usage text,
  and the act for the line in [RB-activation](RB-activation.md)'s paragraph on a lab host's status 1.
- **Retry or reconcile:** the supervisor repeats the start; the operator repeats the read behind the reboot.
  Behind a lost store cycle the unit stays down and nothing repeats a start
  ([a lost store cycle](#a-lost-store-cycle)).
- **Rollback or roll-forward:** none.
- **Evidence:** the lines, the supervisor record's newest start and end, the shard record's reach and standby,
  and the request for the reboot with its answer.

## A lost store cycle

A lab owner whose store cycle is lost says so in one line on standard error, which opens
`kestrike-owner: run: the store cycle is lost`, and ends with status 9. Its supervisor then ends with status 9 behind
a line that opens `kestrike-owner: supervise: the child ended with status 9, the end of its store cycle`, and the
unit starts nothing behind that status. A store request that ended unknown or failed as unavailable lost the cycle,
or no proof stands that none did (`Cycle::read` of the word `run`). The clients of that cycle can still hold what a
new cycle does not know, the volume still holds the earlier cycle's roots, and a device may still write memory. Both
lines ask one thing: start, detach, release, bind and wipe nothing on any host, except as this part orders it, until
this part is done. The lines carry no act. This part carries every act, in one order, steps S1 to S9, and each
other page sends its reader here. A drive that several owners share keeps its own lines and the acts of
[its own table](#how-the-process-of-several-owners-ends): its supervisor's line sends its reader here, steps S1
and S2 hold for it, and its table has the rest.

[What is known to fail today](../../known-failures.md#when-a-clean-stop-is-not-shown) stands above this part, and
three of its sentences bind here: leave a process that still runs as it is, start no owner again, and reset none.
An owner behind a lost cycle is unresolved as that page uses the word: escalate to `{oncall}` at once, with the
line. That role says what becomes of it. Steps S1 to S4 keep the evidence, hold starts, stop the cycle's
clients and read: they start nothing, reset nothing, and end no owner's process but on the word of `{oncall}`
(step S4). Steps S5 to S9 begin a new lab store cycle, whose `reset` destroys
records: `{oncall}` decides that cycle for this volume ahead of step S5, `{approver}` approves it, and the evidence
names both. Where that page asks that the host be contained from outside, that comes first, and step S5 waits for
the decisions that the page leaves to the on-call.

Four acts of this part have no command in this tree, and each reads `TBD - BLOCKS EXECUTION`: the platform reset
(step S6), and the wipe, the provider's detach and the attach (step S8). They stop a person who follows this part
alone. Settle who makes each of them ahead of step S5, so that nobody meets the first of them at step S6.

**A lost cycle that ends otherwise.** No text says that a lost cycle always ends with status 9. Where the halt of a
device or the stop of its port fails inside the incarnation's own stop, the process ends with status 13 or parks
([an owner that prints `no stop is shown of`](#an-owner-that-prints-no-stop-is-shown-of)), also behind a store
request that lost the cycle, and behind status 13 the supervisor starts its next child. Such a run writes no line
of the lost request: the one line that names it is the line of an end by status 9, which a run that ends so
never writes. What can still show it is the volume's entry of that run in the host's report
([reading a host report](README.md#reading-a-host-report)), where `entries.store.unknown` or
`entries.store.unavailable` reads above zero. Behind status 13, and over a parked process, make that read. A count
above zero shows a lost cycle; zero shows nothing, since the counts are of the last report that the host sealed,
and a request can end behind that report. Where either count reads above zero, go by this part from step S1.
Behind status 13 stop the unit first, `systemctl stop kestrike-owner@NAME`, which keeps its supervisor from the
next child, an owner started again; over a parked process the unit's stop is step S4's. Behind zero, and where no
report of that run can be read, say in the escalation that
[What is known to fail today](../../known-failures.md#when-a-clean-stop-is-not-shown) asks for behind a stop that
went wrong that zero shows nothing, and start nothing by this part.

### Step S1: Keep the evidence

- **Effect:** READ-ONLY
- **Precondition:** one of the two lines above, or another page's referral with its reading. No `reset` has run
  since that end: the first `reset` empties the supervisor's record and the shard's store records.
- **Target proof:** the configuration `{owner_config}` names `{bind_state_dir}` as its `state`, and the unit of the
  line is `kestrike-owner@NAME` over that file.
- **Action:** on the owner's host, as the owner's user, by the access that
  [step M1](#step-m1-read-the-refused-start-and-ask-for-the-reboot) states for its reads, keep five readings:
  1. The run's status: `kestrike-owner status --config {owner_config}`, whose `end` line reads `exit=9`.
  2. The supervisor's record: a copy of the file `supervisor` of `{bind_state_dir}`.
  3. The run's line: `journalctl -b --no-pager -u kestrike-owner@NAME`, with the line of the run whose time and
     incarnation are those of that `end`, and the supervisor's line behind it.
  4. The shard record's reach and its standby ([reading a store record](README.md#reading-a-store-record)).
  5. Both kinds of mark entry: `cat /proc/sys/kernel/random/boot_id`, `LC_ALL=C ls -la {bind_state_dir}`, and
     `od -c` of each entry named `cell-unstopped` or `cell-unstopped.<pid>.aside` in any ASCII case.
- **Expected invariant:** each read prints, and nothing changes. The `reset` keeps the marks and empties the rest.
- **Timeout:** none.
- **Deviation:** a read fails: keep its error and go on. `status` prints no `end` of this run, or the journal holds
  no whole line of it: step S4 takes the state as not known.
- **Retry or reconcile:** each read may repeat until step S5's `reset`.
- **Rollback or roll-forward:** none.
- **Evidence:** the five readings in `{evidence_store}`, with the time and the reader.

### Step S2: Hold every start

- **Effect:** REVERSIBLE
- **Precondition:** step S1's readings are kept.
- **Target proof:** each unit of `{lock_units}` on the owner's host, the owner's unit `kestrike-owner@NAME` and,
  where it is installed for `{bind_state_dir}`, the bind at boot `kestrike-bind.service` among them
  ([the bind at boot](RB-bind-volume.md#the-bind-at-boot)).
- **Action:** hold each start on this host, also across a boot, by the reads and the masks of
  [RB-wave](RB-wave.md) step 9. For each unit of `{lock_units}`, keep what
  `systemctl show -p UnitFileState -p ActiveState -p MainPID <unit>` prints. Then `systemctl mask <unit>`, with no
  `--runtime`, read back by `systemctl is-enabled <unit>`, which prints `masked`, and `sync -f -- /etc/systemd/system`,
  which exits 0. A mask stops no process: behind status 9 the owner's unit reads `failed` beside `MainPID=0`, and
  over a process that keeps its custody it reads `active` and stays so until step S4's stop. Then read the
  provider's listing of the volume's attachments,
  `aws ec2 describe-volumes --profile {ec2_read_profile} --region {region} --volume-ids {volume_id}`. On each other
  host that it lists, make the same reads and masks for that host's units of this volume, and read
  `ps -ww -C kestrike-owner -o pid,user,lstart,args`.
- **Expected invariant:** on each host of the listing every such unit prints `masked`, reads `inactive`, or `failed`
  beside `MainPID=0`, and no owner's process over this volume stands in the `ps` listing: no owner runs there, and
  none starts until step S9 takes the masks away.
- **Timeout:** none.
- **Deviation:** `Failed to mask unit: File <path> already exists.`: the unit's own file stands under
  `/etc/systemd/system`, and the mask is refused: escalate, and go on to no later step while a start is open. The
  listing's command fails, or its reply holds no volume `{volume_id}`: that is no empty listing, and no later step
  goes on until it reads. An owner runs on another host of the listing: escalate with the listing, and go on only
  once its clean stop is shown as [RB-activation](RB-activation.md) states it.
- **Retry or reconcile:** a mask may repeat: read `is-enabled` first.
- **Rollback or roll-forward:** step S9's hand-back, or, for a part given up ahead of step S5, the same
  `systemctl unmask <unit>` with its read-back.
- **Evidence:** each unit's three values, each read-back and the listing.

### Step S3: Stop each client of the ended cycle

- **Effect:** REVERSIBLE
- **Precondition:** step S2's masks stand.
- **Target proof:** each client that the operator file lists for this owner: its host `{client_host}`, its unit
  `{client_unit}` and its state directory `{client_state}`.
- **Action:** for each, as [RB-client-key](RB-client-key.md) stops a client:
  `kestrike-client stop --state {client_state} -- systemctl stop {client_unit}`, and its end read with
  `kestrike-client check --state {client_state}`. A service that links the hosted client ends its own process. A
  client of the ended cycle can hold a session and a route of that cycle, and a fill that it sends to the new owner
  is admitted where an INVALIDATE of the ended cycle had excluded it ([RB-activation](RB-activation.md)).
- **Expected invariant:** each client's stop is shown as ["The stop timeout"](../../client-host.md#the-stop-timeout)
  states it, and no client of this owner runs until step S9.
- **Timeout:** each unit's own stop time.
- **Deviation:** a stop that is not shown clean is unresolved: that client's host goes by
  [What is known to fail today](../../known-failures.md#when-a-clean-stop-is-not-shown), and this part waits.
- **Retry or reconcile:** read `check` again; send no second stop over a stop that runs.
- **Rollback or roll-forward:** step S9 starts each client again.
- **Evidence:** each client's `check` lines.

### Step S4: Read the state that the end left

- **Effect:** READ-ONLY, but for the stop of a unit whose process keeps its custody, which is REVERSIBLE and
  `{oncall}`'s to rule
- **Precondition:** steps S1 to S3.
- **Target proof:** the run's line of step S1's third reading, held to the run that the `end` names by its time
  and its incarnation.
- **Action:** take the state by the line's words, first match first:

  | The run's line | The state |
  | --- | --- |
  | It is missing, cut, or not to be told from another run's | Not known: go on as where a device is left in reach of memory |
  | It holds `keeps its custody`, and `status` prints `phase=KeepsCustody`. Its last words, `so end the process`, are the notice of every kept custody and no leave for a kill | A process that keeps its custody |
  | It holds `a device is left in reach of memory`, or it is the line of an end by status 13 that the passage above sent here | A device left in reach of memory |
  | It holds `the lift of the mark of this boot was refused` | The lift of the mark refused |
  | It holds `no device is left in reach of memory` | No device left; the mark's read says whether one stands |
  | It holds none of these words, as the line of a build without this form does | Not known, as in the first row |

  Then read both kinds of mark entry again, as step S1's fifth reading does, and take each entry by its bytes:
  - **This boot's:** `head -c 36 /proc/sys/kernel/random/boot_id | cmp - <entry>` prints nothing and exits 0.
  - **Another boot's:** the entry holds one boot id and nothing else, five groups of lowercase hexadecimal digits
    joined by hyphens with no line end behind them, and it is not this boot's.
  - **Not read:** every other entry: one of another length or of other bytes, one that does not open or read, and
    one that is no regular file. It is not "none": it goes the way of a mark that stands.

  No mark stands where no entry stands at either kind of name, or each one is another boot's. A process that keeps
  its custody is left as it is until `{oncall}` rules its end. Its end is the stop of its whole unit,
  `systemctl stop kestrike-owner@NAME`, and never a kill of that process alone: its supervisor lives, and starts its
  next child behind a child's death. Wait for the end: the unit reads `inactive` or `failed` beside `MainPID=0`,
  and `ps -ww -C kestrike-owner -o pid,user,lstart,args` lists no process of it. The record can lack that start's
  `end`, since the stop's time limit ends the supervisor with its child. Then read the marks as above.
- **Expected invariant:** one state and one reading of each entry. The reads change nothing.
- **Timeout:** none for the reads; the unit's stop time for the stop.
- **Deviation:** the line and the marks disagree, as a line of no device left beside a mark of this boot: take the
  mark's reading, and record both. The cause of a line of no device left, or of a refused lift, holds
  `its release is held`: each stop of a device is proven and the release did not run whole, so the stop is not
  shown clean as [What is known to fail today](../../known-failures.md#when-a-clean-stop-is-not-shown) asks;
  escalate with the line, and go on to step S5 on that answer.
- **Retry or reconcile:** the reads repeat; the stop does not.
- **Rollback or roll-forward:** none.
- **Evidence:** the state, each entry's name with its reading, and for a stop the answer of `{oncall}`.

### Step S5: The first reset, and the proof by hand under a mark of this boot

- **Effect:** IRREVERSIBLE, TWO-PERSON-REQUIRED
- **Precondition:** step S4's state and readings; the decision of `{oncall}` that a new lab store cycle begins on
  this volume, approved by `{approver}`, a person other than the one who runs this step; where
  [What is known to fail today](../../known-failures.md#when-a-clean-stop-is-not-shown) asks for the host's
  containment and leaves a decision to the on-call, both; every mask of step S2; each client of step S3
  stopped; no owner's process over `{bind_state_dir}`.
- **Target proof:** `{owner_config}` is the file of step S1, unchanged, and the mappings of `{bind_state_dir}`
  stand as the ended run left them: no release, no bind and no detach since its end.
- **Action:** first `kestrike-owner reset --config {owner_config}`. It prints
  `reset: <n> entries removed; the volume is neither read nor wiped` and exits 0. No start of any kind goes ahead
  of it. Then go by step S4's reading of the marks:

  | The marks | What follows |
  | --- | --- |
  | The entry at the name `cell-unstopped` is this boot's | The proof by hand, below, whatever the state |
  | No mark stands, and the state is no device left or a refused lift, or a kept custody whose process has ended on a host that whoever holds the platform has shown to hold each of its devices behind an IOMMU | Step S7, with no run |
  | No mark stands, and a device may have been left: that state, a state that is not known, or a kept custody with no such evidence of the platform, since the program's own line of an IOMMU shows none | No run: step S6. With no mark of this boot no start proves the device quiet: a start that finds no mark proves nothing, goes on and can serve, and no program resets the devices in its place (`quiet_boot`), so the platform reset is the one way on |
  | An entry set aside is this boot's, or an entry is not read, with no mark of this boot at the name `cell-unstopped` | No run: no proof lifts it. Step S6 |

  The proof by hand is one run, with every unit masked and on unchanged mappings:
  `kestrike-owner run --config {owner_config} --incarnation N --ended none --takeover unsettled`, with N any whole
  number above zero. Under a mark of this boot the run ends at the mark, ahead of the incarnation that alone reads N,
  so it serves nothing and N reaches no record.
- **Expected invariant:** the run's own last line, whole, holds `lifted it`:
  `kestrike-owner: run: cell-unstopped held this boot's id, and the proofs of a quiet controller and of each recorded network function lifted it: ...; the next start goes on`,
  or the same line with `the proof of a quiet controller lifted it`. Only that line lets its reader go on, to step
  S7. Status 10 does not: a refused proof ends with status 10 as well.
- **Timeout:** the run ends by itself.
- **Deviation:** the `reset` prints `refused: the state directory's lock is held`: a process holds the directory;
  run nothing and find it. The run's line ends `reboot the host before the next start`: step S6. Its line ends
  `the next start reads the mark again`: make step S4's read of the marks again and take this step's table anew. It
  prints `store_call_us=`: it met no mark and goes on to serve; stop it with SIGTERM, read its end, and escalate.
  Every other end: read the marks again, run nothing more, and escalate with the line.
- **Retry or reconcile:** the `reset` may repeat. The run repeats only behind a new read of the marks that finds
  this boot's mark at its name.
- **Rollback or roll-forward:** none: the `reset` empties the records for good, and a lifted mark stays lifted.
- **Evidence:** the `reset`'s line, the run's whole output with its status, and both persons.

### Step S6: The platform reset of this same instance

- **Effect:** IRREVERSIBLE, HIGH-BLAST-RADIUS, TWO-PERSON-REQUIRED
- **Precondition:** step S5 sent its reader here: a proof that was refused and asks for the reboot, a device that
  may have been left with no mark of this boot at its name, or an entry that no proof lifts.
- **Target proof:** the instance of the owner's host, by `/sys/devices/virtual/dmi/id/board_asset_tag`, and the
  boot id that step S1 kept. Every mask of step S2 prints `masked` and its sync exited 0, so that no unit and no
  bind at boot starts in the new boot.
- **Action:** ask for the reset in the form of
  [step M1](#step-m1-read-the-refused-start-and-ask-for-the-reboot), with the run's line: a reboot of this same
  instance by a platform reset, and never a kexec, which changes the boot's id and not the state of a device. Its
  command and its approver: `TBD - BLOCKS EXECUTION`, as step M1 states. Do not reboot the host from inside. A stop
  and start of the instance, its termination and its replacement are other acts.
- **Expected invariant:** three things confirm it, together: the platform's own confirmation of the reset of this
  instance; the same instance in `board_asset_tag`; and another id in `/proc/sys/kernel/random/boot_id` than step S1
  kept. The new boot id alone confirms nothing, since a kexec gives one too. In the new boot every unit of
  `{lock_units}` prints `masked` and reads `inactive`, and `ps -ww -C kestrike-owner -o pid,user,lstart,args` and
  the same read of `kestrike-bind` list no process: every start stayed kept from that boot.
- **Timeout:** none of this step's own: the request waits for its answer.
- **Deviation:** no confirmation of a platform reset, or a unit that started in the new boot: the host stays out of
  use; escalate, and go on to no later step.
- **Retry or reconcile:** none; a second reset is a new request.
- **Rollback or roll-forward:** none. Run no proof by hand in the new boot: a mark of the ended boot is another
  boot's there, and a start that meets it removes it and goes on.
- **Evidence:** the request with its answer, the platform's confirmation, both boot ids and the units' reads.

### Step S7: Read that no mark bars the detach

- **Effect:** READ-ONLY
- **Precondition:** step S5's lift, step S5's table for a state with no mark, or step S6's confirmed reset.
- **Target proof:** `{bind_state_dir}`, in the boot in which step S8 runs, and the state directory of this volume
  on each other host of step S2's listing.
- **Action:** make step S4's read of both kinds of entry once more, ahead of any detach, release or bind, on this
  host and on each of those.
- **Expected invariant:** no entry stands at the name `cell-unstopped` or at a name `cell-unstopped.<pid>.aside`, or
  each one is another boot's. A lift of the mark at its name can leave an entry that was set aside, so the read
  follows a lift as well.
- **Timeout:** none.
- **Deviation:** an entry is this boot's or is not read: detach, release and bind nothing. `kestrike-bind` refuses
  a release and a bind under it, and a detach takes away the controller that a proof reads. Ahead of a confirmed
  platform reset, go back to step S5's table with the new reading. Behind one, an entry that is not read goes by
  [step M1](#step-m1-read-the-refused-start-and-ask-for-the-reboot)'s table: the removal of an entry that holds no
  boot's id, and the escalation for one that does not read; then make this read again.
- **Retry or reconcile:** the read repeats.
- **Rollback or roll-forward:** none.
- **Evidence:** each entry's name with its reading, and the boot id.

### Step S8: The second reset, the wipe, the detach, the attach and the bind

- **Effect:** IRREVERSIBLE, TWO-PERSON-REQUIRED
- **Precondition:** step S7's reading in this boot; the decision and the approval of step S5; every mask of step
  S2; each client of step S3 stopped.
- **Target proof:** `{volume_id}` is the volume that the mappings of `{bind_state_dir}` record, and the listing of
  step S2 names each host that holds it.
- **Action:** six acts, in this order, which is the order of a new cycle's first start in
  [RB-activation](RB-activation.md) as well:
  1. The reset, a second time: `kestrike-owner reset --config {owner_config}`, which prints its line and exits 0.
  2. The wipe of the volume's whole metadata prefix, and not of its root slots alone: an earlier store's delta
     blocks lie behind the root area. Its command: `TBD - BLOCKS EXECUTION`, since no program of this tree wipes a
     volume. A wipe of the whole volume covers it.
  3. The release of the bind's record and the detach from every host of the listing. The release goes by
     [RB-bind-volume step 3](RB-bind-volume.md#step-3-bind)'s Rollback, which prints `released` over a bind of
     this boot, and by that step's Deviation for a record of an earlier boot and for a volume that is detached,
     with the line that each form prints.
     The provider's detach: `TBD - BLOCKS EXECUTION`, as
     [RB-retirement step 7](RB-retirement.md#step-7-detach-a-stray-attachment-that-no-entry-binds) states.
  4. The listing of step S2 again: it shows no attachment of `{volume_id}` left, on any host.
  5. The attach to the owner's host: `TBD - BLOCKS EXECUTION`, by the same cause.
  6. The bind: [RB-bind-volume](RB-bind-volume.md) steps 1 to 3, which print `bound` and exit 0.
- **Expected invariant:** each act ends as stated ahead of the next. Nothing reads a wipe back: no start refuses a
  volume of one owner for the roots that it kept.
- **Timeout:** `{detach_wait}` for each detach; the bind's own.
- **Deviation:** an act does not end as stated: stop there, with the masks set, and escalate. The listing still
  shows an attachment: detach it, and attach nothing until the listing is empty. Where it is on a host that step
  S2's listing lacked, make step S2's reads and masks and step S7's read on that host ahead of its detach.
- **Retry or reconcile:** the reset and the listing repeat; a release, a detach and a bind by their own steps.
- **Rollback or roll-forward:** none: the earlier cycle's records and bytes are given up.
- **Evidence:** each act's line or reply, both listings and both persons.

### Step S9: Give the starts back and start the unit

- **Effect:** REVERSIBLE
- **Precondition:** step S8's bind printed `bound`, in this boot.
- **Target proof:** the units that step S2 masked, each with the `UnitFileState` kept there.
- **Action:** `systemctl unmask <unit>` for each unit that step S2 masked, on each host, a unit that read `masked`
  at step S2 staying masked, read back by `systemctl is-enabled <unit>`, which prints the `UnitFileState` that
  step S2 kept. It enables no unit and starts none. Then `systemctl start kestrike-owner@NAME`, and behind its
  serving each client of step S3 by its own unit.
- **Expected invariant:** the owner serves: `kestrike-owner status --config {owner_config}` prints the newest start
  with `phase=Serving` and no `end` of it, the file `open` of `{bind_state_dir}` holds that start's line with
  `opened fresh`, and the owner passes [the serving check](README.md#the-serving-check).
- **Timeout:** none of this step's own.
- **Deviation:** the `open` line reads `refused fresh::Check::HostId` or `refused fresh::Check::Acquire`: a host
  still held the volume; stop the unit and go back to step S8's third act. The start is refused for the bind at
  boot: [the bind at boot](RB-bind-volume.md#the-bind-at-boot) states a start by hand. A run ends with status 9 or
  10: this part, or [step M1](#step-m1-read-the-refused-start-and-ask-for-the-reboot).
- **Retry or reconcile:** read `status` again; start no second unit.
- **Rollback or roll-forward:** `systemctl stop kestrike-owner@NAME`, and its end read.
- **Evidence:** each read-back, the `status` lines and the `open` line.

## A recorded acceptance output

[Step D1](#step-d1-read-the-hold) sends here the owner's entry whose check reads `driver` on a shard whose record states single reach.
On this tree no output of the soak's acceptance mode routes that entry: retain the volume, open no provider case for it, and escalate to `{escalation_owner}` with the entry.
Where this section says this step, it speaks of step D1.

While the boot ID read on the owner's host, which each use of an output needs, reads `TBD - BLOCKS EXECUTION` below, no output routes: route the entry as a `driver` entry whose device no record was printed for, by the escalation at the end of this route, and send no line of an output with it.
When this step uses an output, read the boot ID on the owner's host again, apart from the reads recorded with the run: in one shell session on that host read `/sys/devices/virtual/dmi/id/board_asset_tag`, which proves the host where it reads that same `instance`, and then `/proc/sys/kernel/random/boot_id`.
A tag that reads another ID proves another host: the boot ID is not read in that session, and the read counts as one that cannot be made.
The access of that session reads `TBD - BLOCKS EXECUTION`: no parameter of this runbook names a shell on a cache host.
Hold the recorded boot ID to that read, for an output that holds the device line alone as well.
That read is the kernel's boot ID of the owner's host, and the writer boot of a host report does not stand in for it.
An output whose recorded boot ID differs from that read is of an earlier boot and routes nothing, and where that read cannot be made the output routes nothing.
This step asks for no new run of the mode, which reads `TBD - BLOCKS EXECUTION` beside a held owner.
An output of another host or another boot, or one whose run was not recorded, routes nothing.
Where no output this step read routes, route the entry as a `driver` entry whose device no record was printed for, by the escalation below, and send no line of an output that routes nothing as that escalation's device line or slot line.

The soak's acceptance mode (`KESTRIKE_DEVICE_ACCEPTANCE=1` of `kestrike-soak`) forms and prints a record of the mapped device by an attach of its own, with slot lines `S1` to `S4`, each starting with its verdict.
Running it beside a held owner reads `TBD - BLOCKS EXECUTION`: no step names its target proof and lock order there.
The mode prints the record, or its attach's refusal, ahead of its stop and its teardown, so a printed record can stand while the mode still runs and holds the device.
The mode has ended once its process exits: with status 0 behind a record that accepts every supply, 1 behind a refused attach or supply, 2 behind an error and 3 behind a failed print (`device_acceptance` in `soak/acceptance.rs`).
The attach, the stop and the teardown each run under a deadline of 30 seconds, and one that outlives its deadline keeps the process parked with no exit status and with the custody its owner thread holds where it stops, which can be the device lock and the attached controller.
The watchdog thread writes its notice at the expiry, and the owner thread stops at its next check of the deadline or stays inside a native call that does not return, so a notice does not show the device lock free.
A parked thread attempts its notice on standard error at once and again one period of 60 seconds behind the return of each attempt, for as long as its process lives: two lines whose first ends `custody stays held until the host is contained` (`hold` in `storage/device/spdk/connect.rs`), and a standard error that refuses an attempt drops that attempt, so a missing notice shows no exit.
Where the host refuses the thread's timed wait, the thread keeps its custody and makes no later attempt until its park returns.
The second line names what ends the custody, SIGKILL, another fatal signal or a unit's stop timeout, and says that none of them proves the device contained; a parked process ignores SIGINT, SIGHUP and SIGQUIT.
While the process behind a printed record has not exited, read the device as held by that process: what ends a parked process reads `TBD - BLOCKS EXECUTION`, since no step names the host's containment; escalate to `{escalation_owner}` with the record, the notice where one was read and the process's state.
The mode's standard output is one report of that attach (`OpenReport` in `storage/device/acceptance.rs`), and the report's last line is the device line: `device kind=<kind> serial=<serial> volume=<volume> verdict=<accepted|refused>`, then the reasons.

The rules from here to that escalation say what an output meets once that read exists.
Use an output only with the exit status of the run that printed it (`exit_status` in `soak/acceptance.rs`), and only where that status is 0 or 1: the output of a run that exited with another status, that a signal ended or that has not exited routes nothing in this step.
The run exits 0 or 1 only behind a report whose write and flush returned no error: the output then ends with the device line and its line feed, and that line reads `verdict=accepted` under status 0 and `verdict=refused` under status 1.
Status 3 is a failed print: its standard output can hold a part of a report, or a whole one where the write outlasted its bound (`delivered` in `soak/output.rs`).
Status 2 is an error: the run printed no report, or a stop or teardown error followed a report printed whole.
The run writes that error's line to standard error and waits at most 30 seconds for the write, so status 2 stands with no line where standard error refused the line or took no byte of it inside that bound.
The line goes out through a duplicate of descriptor 2 and a thread of its own, so a status 3 behind a descriptor 1 that could not be duplicated or an output thread that could not start, and a status 2 under the same limit, can stand with no line as well.
Those 30 seconds bound the run's wait for the write and not its exit: a run whose output thread waits inside a write or a close that does not return shows no exit status until that wait ends, and it routes nothing and holds its device as any run that has not exited.
The mode keeps the lines that SPDK and DPDK log during its native startup in memory and writes them to standard error as one record under the same 30 seconds (`started_within` in `soak/bound.rs`).
A SIGTERM sent while the mode's native startup runs or while the mode writes that record does not end the mode until the startup has returned and the write has ended or met its bound, and neither does a SIGINT or a SIGHUP that the mode was not started with ignored.
A SIGQUIT or a kill ends the mode there, where it holds the owner lock and the device's claim and has attached no controller, and the lines it kept in memory end with it, so a startup that a signal ended shows none of them on standard error.
An output whose last line is not a device line that ends with a line feed, an output that lacks a line its device line stands below or holds a line beside them, and a verdict that disagrees with the status route nothing in this step.
Take an output only as the bytes of a file that the run's standard output was redirected to: a copy from a terminal, a pager or a log view can clip a line and keep its line feed, a clipped device line reads as a whole one there, and such a copy routes nothing.
Take it only where that file did not exist before the run, nothing but the run wrote it, and its bytes were kept with the run's record as soon as the run exited: neither form of the report names its run, so an output whose file another writer could have written routes nothing. The run's record shows the first of the
  three where its redirection wrote to a directory that was made for that run alone and ran in a shell with
  `noclobber` set (`set -C`), under which `>` refuses an existing regular file; an output whose record does not
  show both routes nothing. A redirection that the shell refuses starts no run: its status 1 is the shell's and
  not the mode's, and it routes nothing.
An output is evidence of one run on one host in one boot.
Record with it the command, its exit status, its standard error, the redirection that captured its standard output, and the instance ID and boot ID of the host it ran on, read on that host from `/sys/devices/virtual/dmi/id/board_asset_tag` and `/proc/sys/kernel/random/boot_id` in the shell session that ran the mode: both ahead of the run, and the boot ID again behind the run's exit.
The exit status is the one the shell reported right behind the run, saved ahead of the boot ID read behind its exit: the status of that read, of a pipeline or of a wrapper is not the run's, and an output whose status cannot be shown to be the run's routes nothing.
The mode holds the `instance` and `boot` of the mappings file to those two before it attaches, and a printed record's first line names them as `instance=<id> boot=<id>`; an output that holds the device line alone names neither, and the two boot ID reads of the run's session are what ties it to its boot.
An output recorded without one of those two reads, or with two reads that differ, routes nothing. Each read of the two paths, in the run's
  session and in this step's, counts only where `findmnt -n -o TARGET,FSTYPE -T <path>`, run in that session,
  prints one line, which holds the target `/sys` with the type `sysfs` for the tag's path and the target `/proc`
  with the type `proc` for the boot ID's. A mount that covers either path prints its own target, and a mount
  that stands on `/sys` or `/proc` itself prints a second line. A read behind no line, another line or more than
  one line is not shown to be the kernel's: it counts as a read that was not made.
Hold the instance to the `instance` that the `hosts` row of `{directory_file}` on `{reconciler_host}` gives for the host the shard record's owner names, and both IDs to the record's first line where one was printed.
Where the directory gives no such row or the file cannot be read, the output routes nothing.
Take that row only where the latest `status.json` reads a `directory_version` that is not null and equals the file's `version`, and no shard row of that document reads `Unobserved` with source `Directory` or `Succession` ([reading the reconciler status](README.md#reading-the-reconciler-status)).
Where one of them fails, the file on disk is not shown to be the directory the loop admitted, and the output routes nothing.

Read the device line first.
Its `kind`, `serial` and `volume` name the mapped device as the mappings file of the host the mode ran on records it.
The volume stands as recorded, `vol-` and hexadecimal digits.
The serial stands as one word: a backslash, `=` and each character outside `!` to `~` read `\u{<code>}` with the character's code in hexadecimal, so a backslash reads `\u{5c}` and the first `verdict=` of the line is the report's.
Hold its `volume` to the shard record's active volume before any other word of the output is used: an output that names another volume is of another device and routes nothing in this step.
Behind `verdict=accepted` stand the four supplies, and behind `verdict=refused` each refused supply, as `supply=S<n> reason=<code>` with the reading of that supply, the text its slot line holds behind `S<n>`, and then `reason=SpdkAttachError::<code>` where the attach returned a refusal that its refused supplies do not already state.
The first word behind `verdict=refused` routes: `supply=` is a supply the record refuses, and `reason=SpdkAttachError::<code>` an attach that refused with no supply refused.
`reason=SpdkAttachError::Qpair` and `reason=SpdkAttachError::Unsupplied` stand below a printed record.
Behind `Qpair` the attach formed its record and then failed to allocate its queue pair, so the record's own line can read `verdict=accepted` above a device line that reads `verdict=refused`, and the device line's verdict is the open's.
Behind `Unsupplied` the attach refused a record whose own lines refuse no supply, and the device line's verdict is the open's there as well.
Every other `reason=SpdkAttachError::<code>` stands with no record line above it: the mode's attach refused ahead of the record, and the code names the check of the driver's attach that refused, with the value it read where the check read one.
A serial or a model the attach read from the controller stands between double quotes, as `read="<text>"`, with the text's blanks and with a backslash ahead of a quote or a backslash of the text, so read `supply=`, `reason=` and `verdict=` only outside the quotes.
A whole output holds one of two forms.
Under status 1, a device line with one `reason=SpdkAttachError::<code>` other than `Qpair` and `Unsupplied`, and with no `supply=`, stands alone: that output holds no record line and routes as a device no record was printed for.
Every other device line stands below a record: a device line under status 0, one that names a `supply=`, and one that reads `reason=SpdkAttachError::Qpair` or `reason=SpdkAttachError::Unsupplied`.
Above such a line stand, in this order, the record's first line with `address=`, `kind=`, `serial=` and `nsid=` behind its `instance=` and `boot=`, the line that starts `model=`, the line `host_id=unset`, the slot lines `S1` to `S4` and the record's own `verdict=` line.
An output that lacks one of those lines above such a device line is a cut capture and routes nothing in this step, and so does an output of either form that holds any other line.

In a record that mode printed, a line starting `S4 SupplyRefusal::NoMechanism`: the build has no label-at-open mechanism for the kind and PCI pair, as for `hdd` on `1d0f:cd02` outside the crate's test build and its `measure` build, so no single-reach sequence connects to the kind, and none holds on a `driver` check for it.
A record whose own `verdict=` line reads `accepted` states that the record's four mechanisms judged the device and accepted each supply, as they can for `nvme` and for an `st1` volume of kind `hdd` in every build.
It does not state that a build serves the device: outside the crate's test build and a lab build of the measuring program no single-reach sequence connects to an accepted device of either kind.
A line starting `S3 SupplyRefusal::SharedNamespace`: the namespace's Identify data sets NMIC bit 0, sharing, which every single-reach attach of the namespace refuses once a build serves the kind.
Route by the line's start: it carries `shared_namespace=true` where the ownership reading decoded and no such text where the reading is undecodable.
For either, and for a `driver` entry of a single-reach shard whose device no such record was printed for, retain the volume, open no provider case by step D2 for it, and escalate to `{escalation_owner}` with the entry, the device line where the mode printed one and the slot line where one was read.
A line starting `S2 SupplyRefusal::BelowRootSpan` takes that route as well: the namespace holds the bytes of the line's `capacity=`, fewer than the 524,288 of its `least=`, within which a start's reads of the two root slots end, and every attach of kind `nvme` or `hdd` refuses such a device as `SpdkAttachError::Unsupplied` ahead of any root read.
A record with none of the three lines keeps the routes of [step D1](#step-d1-read-the-hold)'s Action behind its link to this section.
