# RB-census: census full and the standby cap

| Row | Content |
| --- | --- |
| Owner | `{runbook_owner}` |
| Revision | 10 |
| Status | DRAFT |
| Outcome | A shard that needs only a standby keeps serving without one, in a named state. A shard with a fresh need, whose owner was lost, has no serving owner until the census admits a fresh host for it: that outage is the expected reading and no part of a met outcome. The census admits each once the cap is raised or an entry is released by its recorded rule; no entry is evicted. A shard whose candidates fail another of the planner's checks then reads that blocker, which the full census had masked, and [RB-blocker](RB-blocker.md) takes it from there. |
| Applies to / excludes | A zone whose standby census lists `population_cap` shards, and a configured cap below the zone's shard count. Excludes a shard with a slot that cannot attach ([RB-attach-slots](RB-attach-slots.md)). |
| Entry conditions | One of the entry points below. |
| Global abort | A step would remove a census entry by hand or edit the census record. |
| Required access | `{state_dir}`, `{config}` and control of the unit `kestrike-reconciler` on `{reconciler_host}`; for step 3 the zone's directory lock `{directory_lock}` and the modification time of `{directory_file}`; `{store_read_role}` (the census read of steps 1 and 2); `{report_viewer}` (the owner entries of step 2); for step 3's check that no deploy work is in flight, the read of each command's decision and of the gate's unreleased actions, as [RB-wave](RB-wave.md)'s row names it: `TBD - BLOCKS EXECUTION`. |
| Decision authority | `{oncall}` reads; `{oncall}` and `{approver}` change the cap. |
| Highest effect and overlays | IRREVERSIBLE, TWO-PERSON-REQUIRED (step 3) |
| Execution ownership | `{oncall}` executes. |
| Verification | By the branch taken. A cap raise (step 3): `census-refused-full` and `census-cap-below-shards` stop; the shard rows move from `NoCandidate` with `CensusFull` to `Enrolling` or `Protected`, or to another blocker that the full census had masked: any blocker the plan names once the census no longer stops the shard, such as `Placement`, `Headroom`, `DeviceFailureHold`, `PerHostCap`, `AttachClosed`, `ControlPlaneUnavailable` or `NoEligibleHost` (`fn choose` in `failover/zone_loop/plan.rs`), which is that blocker's reading and no failure of the raise. Each goes to its own procedure: `AttachClosed` to [RB-attach-slots](RB-attach-slots.md), `DeviceFailureHold` to [RB-hold-device](RB-hold-device.md#step-d1-read-the-hold), `ControlPlaneUnavailable` to [RB-control-plane](RB-control-plane.md), and every other one is an observation, recorded as the `no-standby-past-target` row of the standby-capacity guide reads it ([RB-route-standby-capacity](RB-route-standby-capacity.md)). A cap kept below the shard count by choice (step 4): the recorded decision, `cap_below` reading true and `census-cap-below-shards` still firing, and each shard past the cap reading a named state with its owner entry `serving` unless its need is fresh. |
| Escalation | `{escalation_owner}` |
| Entry points | `census-refused-full`, `census-cap-below-shards`, `census-near-cap` (ticket). |
| Evidence | `status.json` before and after, the configuration versions, in `{evidence_store}`. |

## What the code does

- POPULATION-CAP: the census of a zone lists at most `population_cap` shards (and at most `MAX_SLOTS`, 4096)
  whenever it adds one; every reconciler reserves by an exact-version write of the one census record, so
  concurrent reconcilers share the cap (`failover/standbys.rs`). The cap is exact: `Population::admit` refuses
  `Refusal::Full` for an unlisted shard once the census holds the cap.
- No entry is evicted. An entry leaves only by `Census::released`: the census lists it, the shard record names no
  standby, the record holds another `(g, owner, E)` than the entry, and the entry's host is the owner or has no
  live attach of the active volume (CENSUS-COVERS).
- `population_cap` defaults to the directory's shard count when the service starts. A lower configured cap is
  accepted and reported as `cap_below`; a census that already lists more than a lowered cap keeps its entries.
- A shard with no slot reads `NoCandidate` with the blocker `CensusFull`; FRESH-FIRST may withhold a standby
  re-reservation so a fresh need takes the freed place, and that shard reads `CensusFull` too
  (`failover/zone_loop/plan.rs`). So does a standby re-reservation that the tick leaves out because that fresh
  need took the in-flight unit or the start credit it needed, when the tick releases its entry. Both read
  `Enrolling` in phase `Unreserved` with `CensusFull`, ahead of the shard's host-side blocker.

### Step 1: Read the census

- **Effect:** READ-ONLY
- **Precondition:** an entry point fired.
- **Target proof:** the zone `{zone_name}`.
- **Action:** read `census`, `cap`, `cap_below` and `inflight`, and the shard rows whose `blocker` is
  `CensusFull` ([reading the reconciler status](README.md#reading-the-reconciler-status)). Read the census record
  `standbys#<zone number>` if its entries are needed ([reading a store record](README.md#reading-a-store-record)).
- **Expected invariant:** `census` at most `cap`, unless the cap was lowered under it.
- **Timeout:** none.
- **Deviation:** `census` reads null: the census was unread; read the store guide `RB-route-store`.
- **Retry or reconcile:** read again; the counts change as tenures move.
- **Rollback or roll-forward:** none.
- **Evidence:** the document.

### Step 2: Confirm each shard still serves

- **Effect:** READ-ONLY
- **Precondition:** step 1.
- **Target proof:** the shards with `CensusFull`.
- **Action:** read each one's owner entry ([reading a host report](README.md#reading-a-host-report)):
  `entries.serving` `serving`.
- **Expected invariant:** a full census changes no owner. A shard that needs only a standby runs without one and
  its exposure clock runs (`no-standby-past-target` after `standby_target_us`, 600 s); a shard with a fresh need has
  a lost owner and no serving owner until a fresh host takes over.
- **Timeout:** none.
- **Deviation:** an owner does not serve and the shard's need is not fresh: open [RB-blocker](RB-blocker.md).
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** the entries.

### Step 3: Raise the cap

- **Effect:** IRREVERSIBLE, TWO-PERSON-REQUIRED
- **Precondition:** `cap_below` holds, or the zone's shards exceed the cap by the owner's decision; `{approver}`
  agrees to the new value, its load and the census entries it admits, which a later lower cap leaves listed.
  The plan names `CensusFull` before it tries a candidate, so the row does not show whether a candidate passes the
  planner's other checks; since the raise is irreversible, read them first for each shard the raise is meant to
  help, as the capacity proof of [RB-host-replacement](RB-host-replacement.md#the-capacity-proof-of-step-4) lists
  them. A shard with no such candidate stays without a standby after the raise, under its own blocker.
  No deploy work is in flight in the zone: no wave is installed (`gate` in `status.json` reads `idle`, or the
  service opened no deploy phase, as on this tree), no action is unreleased, and every command the controller sent
  has its decision read. The restart discards the loop's command queue and starts a new gate, which rebuilds the
  admitted actions from the action log and restores no wave, halt or verification state. With a wave in flight,
  stop here and return once it has ended.
- **Target proof:** the service's configuration `{config}` for `{zone_name}`. The unit runs:
  `systemctl status kestrike-reconciler` reads active and new documents keep arriving; a `status.json` alone
  does not show it, since the file stays after the service stops. The directory on disk is the one the loop
  admitted: under `{directory_lock}`, held until the first document after the restart, the latest `status.json`
  comes from a tick whose `observed_at_us` is later than the last modification of `{directory_file}`, and no shard
  reads `Unobserved` with source `Succession` or `Directory`. A restart starts the directory succession chain again
  from the file on disk ([the reconciler guide](../../agents/reconciler.md#commands)), so it admits a file
  the running loop refuses.
- **Action:** set `population_cap` in the configuration file to the new value, or remove it so the service takes
  the directory's shard count at its start; then `sudo systemctl restart kestrike-reconciler`. The service reads
  its configuration once, at its start ([the reconciler guide](../../agents/reconciler.md#configuration-file)).
- **Expected invariant:** the new value is above 0 and at most 4096 (`ZoneConfig::validate`); `cap` in the next
  document reads it.
- **Timeout:** two ticks after the restart.
- **Deviation:** the unit is inactive or failed before the restart: do not restart it here; a `restart` starts a
  stopped unit, and [RB-control-plane](RB-control-plane.md) step 3 decides by its exit status whether it may start.
  The directory proof fails: stop; follow the rule of
  [editing the directory file](README.md#editing-the-directory-file) for a refused file first. The service exits 2
  after the restart: the value failed a check; restore the previous file and start.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none for the census: from the first entry the raised cap admits, the step cannot
  be returned. The previous file and a restart return the configured value alone; each entry the raised cap
  admitted stays listed under the lower cap until `Census::released` frees it by its own rule. A restart resets
  the service's process memory: follow [RB-control-plane](RB-control-plane.md) step 4 after it.
- **Evidence:** both configuration values.

### Step 4: A cap below the shard count by choice

- **Effect:** READ-ONLY
- **Precondition:** the owner keeps a cap below the shard count.
- **Target proof:** `cap_below` in the document.
- **Action:** record the decision; `census-cap-below-shards` keeps firing while it holds, and `census-near-cap`
  fires once the census reaches 90 % of the cap.
- **Expected invariant:** the shards past the cap run without a standby, in a named state.
- **Timeout:** none.
- **Deviation:** none.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** step 3.
- **Evidence:** the decision.
