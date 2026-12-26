# RB-route-deploy: investigation guide for the deploy route

| Row | Content |
| --- | --- |
| Owner | `{runbook_owner}` |
| Revision | 22 |
| Status | DRAFT |
| Outcome | The operator knows what the deploy alarm means and has opened the procedure its row names, or has recorded an observation. |
| Applies to / excludes | Every alarm row whose `route` is `deploy`. |
| Entry conditions | A deploy alarm fired. |
| Global abort | A step would act: every action is a step of the procedure the table names. |
| Required access | `{report_viewer}`; `{state_dir}`; `{directory_file}` on `{reconciler_host}` for the directory's entry that the `handoff-due` row's escalation carries; `{store_read_role}` for the shard record that the `exit-stuck` row reads and that the `handoff-due` row's escalation carries where it is read. The decoder `kestrike-record`, for each store record that this guide decodes: built from `main`'s head and put on `PATH` as [reading a store record](README.md#reading-a-store-record) states, on a host that holds the native SPDK install the crate links. How a built decoder reaches a host with no such install: `TBD - BLOCKS EXECUTION`. |
| Decision authority | `{oncall}` |
| Highest effect and overlays | READ-ONLY |
| Execution ownership | `{oncall}` |
| Verification | The procedure the table names is open, or the observation is recorded. |
| Escalation | `{escalation_owner}`; `{escalation_security}` for a refused schema that no host on another release explains. |
| Entry points | `wave-halted` (page); `handoff-due`, `exit-restarting`, `exit-stuck`, `report-schema`, `report-label` (ticket). |
| Evidence | The alarm record and the fields read, in `{evidence_store}`. |

An alarm confers no authority. A page never licenses a takeover, a replacement, a retirement or a hold release.

## Decision table

| Alarm | Severity | Means | Read first | Procedure |
| --- | --- | --- | --- | --- |
| `wave-halted` | page | The zone's deploy gate latched a halt, whatever its reason; `zones.gate.reason` names it, `progress-unverified` for an unreleased action past the progress bound that the gate has not read resumed in place. | `gate` in `status.json` (`gate.state` and `gate.reason`, variant names such as `Halted` and `ProgressUnverified`); the sealed status holds the same values as `zones.gate.state` and `zones.gate.reason`, the labels this row uses. The labels `host-move`, `owns` and `inventory` of `gate.reason` are decisions of a `Handoff` and a `HostMove` command ([RB-wave](RB-wave.md), What the code does): no tick reads `host-move` or `owns` as the gate's reason, a tick reads `inventory` beside `Held` alone, where the gate holds a wave restart or a retry whose host or target reports, or by the zone's volume listing stands attached to or cannot be shown detached from, a volume named under a shard the directory omits whose record reads neither retired nor deleted, or where the gate holds an unreleased action on such a shard with that action's volume unnamed, or its names passed their bound, where the directory omits a member of the installed wave whose other shards are done, or where the directory omits more shards with a recorded owner than the gate keeps ([RB-wave](RB-wave.md) step 4), and a sealed status that carries `host-move` or `owns` beside any state, or `inventory` beside a state other than `Held`, does not decode | [RB-wave](RB-wave.md#step-5-a-halted-wave) |
| `handoff-due` | ticket | The owner's tenure stands at a bound that asks for a planned same-host restart: a due handoff or, for duties with no capture policy, a due publication (`stepped` in `host/duties.rs`), or a capture start with no free checkpoint slot or a stage refused for placement (`bound_refused` in `host/duties_capture.rs`). The flag reports the bound and not a roll to come: only duties built through both `Duties::capturing` and `Duties::rolling` start that restart by themselves (ROLL-START in `host/duties_roll.rs`), and no turn of a tenure lowers the flag. | `entries.roll_due`, `entries.roll_active`, `entries.phase`, then `entries.captures.refused`, which reads unavailable for duties with no capture policy (`Duties::captures` in `host/duties_capture.rs`) and, whatever the duties held, on an entry of phase `held` or `standby` (`VolumeEntry::unobserved` in `failover/report.rs`), and `entries.tenure` and `entries.checkpoint`, by its `entries.checkpoint.session` and `entries.checkpoint.capture`: record these two from the first report read for the ticket that still reads `entries.roll_due` true, since step G1 compares a later report with these two. The report that fired the alarm holds them too, and its read is `TBD - BLOCKS EXECUTION`: the alarm record names the row, the series, the time and the severity and carries neither field (`Fired` of the reference evaluator in `failover/report/alarm_tests/mod.rs`), and no read this guide names shows a report earlier than the newest one ([reading a host report](README.md#reading-a-host-report)). Then the `state` of the shard's row in `status.json` ([reading the reconciler status](README.md#reading-the-reconciler-status)). The roll's check reads the standby of the shard record, which the owner's entry and the status do not print. A row that reads `Protected` does not decide it: the survey reads so a record of shared reach that names a standby with a live attach of the active volume whose pair is enrolled, and a record of `Instance` or `Attached` reach past `E = 0`, which names no standby, where no earlier rule of `assess` gives the row another state (`Zone::protected` and `assess` in `failover/zone_loop/plan.rs`). Behind a `Protected` row, read whether a fresh report of another host holds an entry of the shard's active volume that reads `entries.role` `standby` and `entries.named` true: a waiting host's entry reads `entries.named` true where the shard record names that host standby on the active volume (`standing` in `host/recover.rs`) | Observation. An owner whose duties hold a capture policy and a roll cap starts the bound roll itself once its local checks hold, which need a named standby and an idle capture pass (`roll_starts` in `host/duties_roll.rs`); the deploy gate does not run the roll and refuses its standby's restart with `roll` while the owner's entry reads `entries.roll_due` or `entries.roll_active` true (`owner_ready` in `failover/rollout/gate.rs`; [RB-wave](RB-wave.md#step-4-a-held-wave)). A row that reads `Enrolling`, `NoCandidate`, `Closed`, `StandbySilent`, `StandbyUnknown` or `OwnerUnknown` has a standby need or an unknown one: the standby-capacity guide [RB-route-standby-capacity](RB-route-standby-capacity.md) reads it by that state and its blocker. The roll ends in one same-host restart, and each tenure starts with the flag down (`Duties::new` in `host/duties.rs`). For an owner whose `entries.captures.refused` reads a count, a flag that reads unavailable or false at a later `entries.tenure` shows that a restart ended the tenure the alarm fired for. A later checkpoint in `entries.checkpoint` there shows a Publish. The same checkpoint shows a restart that published nothing, and by itself no bound left standing: the owner's own roll publishes nothing when it starts after a capture start with no free checkpoint slot or a stage refused for placement (`publish` in `roll_start` of `host/duties_roll.rs`). The next tenure's fence ends the quarantine that left the ended tenure no free checkpoint slot (`PossiblyNamed::new` in `storage/checkpoint.rs`), with no Publish; a layout below its floor, or a cut of more rows than a slot holds, outlives the restart, and the next tenure's capture that meets it raises that tenure's flag. A Publish moves the record's cut, and with it the floor the log's capacity counts from. Record both reports; the `publication-stuck` row of [RB-route-recovery](RB-route-recovery.md) reads what the new tenure owes. An owner whose shard record states `Instance` or `Attached` reach starts no bound roll either, since the roll's local checks need a named standby: its row reads `Protected` past `E = 0` while no fresh report of another host holds a `standby` entry of its active volume with `entries.named` true. Escalate a `Protected` row with no such entry to `{escalation_owner}` with the owner's entry and the shard row. A host of the zone whose report is missing or stale leaves the entry unread: read a later report first, for one fresh window at most. A host whose report stays missing or stale past that window is read as giving no later report, a host the directory lists retired among them where it no longer publishes: escalate to `{escalation_owner}` with the owner's entry, the shard row and the directory's entry of that host, which the operator reads from the report, `status.json` and the directory file, and with the shard record as `kestrike-record 'shard#<shard>'` decodes it; while the record is unread, say so in the escalation. An owner whose duties hold no capture policy or no roll cap starts no bound roll: `entries.roll_due` stays true for the rest of the tenure, the tenure serves hits, its log refuses a mutation only at its own bound (`record` in `storage/recovery/suffix.rs`), which a tenure flagged by a capture start with no free checkpoint slot or a stage refused for placement may not have reached, and the gate keeps refusing its standby's restart with `roll`. A restart of an owner with no capture policy lowers the flag and leaves the bound: no Publish moved the floor the log's capacity counts from. The next tenure's suffix reservation is refused where the ended tenure's reserved end stood less than one reservation step under that capacity, as every due publication leaves it, or where the record's chain is full (`reserve_suffix` in `storage/checkpoint.rs`). The refusal stops that tenure's open (`settle` in `host/duties.rs`): it runs no suffix step, reports the flag unavailable on every report, and its log stays closed and refuses each mutation, while the gate, which refuses `roll` only on a flag that reads true, holds its standby's restart no longer. Where the reservation is admitted, the next tenure reports the flag unavailable until a suffix step samples its log, and its log admits no record past the same bound. So for an owner whose `entries.captures.refused` reads unavailable on an entry that a tenure's duties published, a flag that clears with no later checkpoint in `entries.checkpoint` shows no repair. An entry of phase `held` or `standby` reads `entries.roll_due`, `entries.captures.refused` and `entries.checkpoint` unavailable and shows neither a missing capture policy nor a repair: step G1 reads the entry's phase first. No deployed owner is built without a capture policy or a roll cap ([RB-activation](RB-activation.md#step-9-serving-duties-hold-a-capture-policy-a-roll-cap-and-the-request-intake)): name such an owner in the escalation with its `entries.captures.refused`; no report field shows a missing roll cap. |
| `exit-restarting` | ticket | A planned exit ended in its one same-host restart, and the label names the request that ended so (`Planned::withdrawn` in `failover/planned/machine.rs`). `restarting-planned` ends a requested same-host restart, which the deploy gate sends for a wave's action, and never a handoff. `restarting-transfer-refused` and `restarting-transfer-unknown` end a handoff's transfer: its write was refused or never issued, or its outcome is unknown. `restarting-deadline`, `-refused-target` and `-refused-volume` are contract labels no production code on this tree sets; escalate to `{escalation_owner}` on one. | `entries.exit.status`, then `entries.exit.operation`, the id of the request the status belongs to | `restarting-planned`: [RB-wave](RB-wave.md#step-3-watch-the-wave), which watches the restart of the action whose id `entries.exit.operation` reads. `restarting-transfer-refused`: [RB-handoff](RB-handoff.md#step-3-watch-the-exit). `restarting-transfer-unknown`: [RB-unknown-write](RB-unknown-write.md), then [RB-handoff](RB-handoff.md#step-3-watch-the-exit). |
| `exit-stuck` | ticket | A planned exit withdrew and waits for a successor record or a restart for 90 reports. | `entries.exit.status` (`withdrawn`, `waiting`), then the shard record ([reading a store record](README.md#reading-a-store-record)): `kestrike-record 'shard#<shard>'` prints its tenure in its `generation:`, `owner:` and `attempts:` lines | [RB-handoff](RB-handoff.md#step-3-watch-the-exit); escalate to `{escalation_owner}` when the record still names the withdrawn tenure, or when the record cannot be read or decoded. |
| `report-schema` | ticket | The loop refused report bytes whose schema field differs from this build's. The reader checks the schema before it reads the writer or verifies the tag (`authenticated` in `failover/report.rs`), so the count shows neither which host produced the bytes nor that a host's key sealed them: a build in the zone that writes another report schema reads this way, and so do altered bytes and a sender without the host's key. | `zones.events.refused.schema`, which `status.json` prints as `part.events.refused.schema` ([reading the reconciler status](README.md#reading-the-reconciler-status)): record the count with the document's `tick`. The alarm record names the row, the series, the time and the severity and carries no count (`Fired` of the reference evaluator in `failover/report/alarm_tests/mod.rs`). Then `gate` in `status.json` (`gate.state` and `gate.reason`, variant names), which the sealed status holds as `zones.gate.state` and `zones.gate.reason` | Observation during a wave that changes the report schema. Outside one, name the producer before any procedure: the host whose bytes were refused reads `TBD - BLOCKS EXECUTION` (the status carries only the count). A host on a release outside the format set: the procedure that returns it reads `TBD - BLOCKS EXECUTION`, so escalate to `{escalation_owner}` with the alarm record and the gate's state. A rollback is no such procedure, and what the gate answers one turns on the report the loop still holds of the host, since a report refused for its schema replaces no accepted report and stamps no advance (`ZoneLoop::intake` in `failover/zone_loop/observe.rs`): the gate refuses the command `digest` or `incompatible` while a fresh report names a build outside the release's format sets (`Gate::start` in `failover/rollout/gate.rs`), which ends [RB-rollback](RB-rollback.md) at its Global abort; while the host's last accepted report, from the build it ran before, is still fresh, the gate reads that build, refuses nothing for the host where that build lies inside the release's format sets and holds no `stale` for it, so the command can pass and the wave can admit a restart of the host for a shard it owns (`Gate::candidates`); and once the loop holds no fresh report of the host the command passes over it and the gate holds the wave with `stale` while it holds no restart of that host (`Gate::unknown_build`). The middle case ends one fresh window after that report's last advance (`ZoneLoop::gate_view` in `failover/zone_loop/deploy.rs`), and no read of this guide shows whether it still stands: name the three cases in the escalation, and a rollback inside the window is `{escalation_owner}`'s to request through RB-rollback under its own approvals. No such host: treat the bytes as altered or foreign input and escalate to `{escalation_security}`, as [RB-control-plane](RB-control-plane.md#a-report-the-reconciler-refused) does for a refused tag. |
| `report-label` | ticket | The loop refused report bytes that hold a flag or a label byte outside this build's table, or nonzero bytes of an absent part (`ReportError::Flag` in `failover/report.rs`). The reader decodes a body only behind its tag (`Reader::accept_boot`), and the loop hands the reader the key of the host it asked and of no other (`ZoneLoop::intake` in `failover/zone_loop/observe.rs`), so that host's key sealed the bytes: a host whose build seals this build's schema with a label or a flag that this build's reader lacks reads this way. The loop keeps the host's last accepted report and stamps no advance for a refused one, so the host reads silent once that report leaves the fresh window (the `host-silent` row of [RB-route-telemetry](RB-route-telemetry.md)). | `zones.events.refused.flag`, which `status.json` prints as `part.events.refused.flag` ([reading the reconciler status](README.md#reading-the-reconciler-status)): record the count with the document's `tick`. The alarm record names the row, the series, the time and the severity and carries no count (`Fired` of the reference evaluator in `failover/report/alarm_tests/mod.rs`). Then `part.hosts.silent` of the same documents, and `gate` in `status.json` (`gate.state` and `gate.reason`, variant names) | Name the producer before any procedure: the host whose bytes were refused reads `TBD - BLOCKS EXECUTION` (the status carries only the count). Escalate to `{escalation_owner}` with the alarm record, the counts and the gate's state: a build that seals a label outside the tables of its schema stands outside the format set of its release, and the procedure that returns its host reads `TBD - BLOCKS EXECUTION`. What the gate answers a rollback follows the `report-schema` row: the loop holds a report it refused for a label as it holds one it refused for its schema (`ZoneLoop::intake`). |

### Step G1: Read the alarm's series

- **Effect:** READ-ONLY
- **Precondition:** an entry point fired.
- **Target proof:** the series the alarm names.
- **Action:** read the field in the table's "Read first" column
  ([reading the reconciler status](README.md#reading-the-reconciler-status),
  [reading a host report](README.md#reading-a-host-report)).
- **Expected invariant:** the field reads the value the row's condition names.
- **Timeout:** none.
- **Deviation:** the field no longer reads it: the condition ended; record it. `report-schema` and `report-label`
  each fire on a rise of their count, and the loop counts a run of equal refused reports once: a count that stands
  still shows no new refused report, not that the refusals ended; go to step G2. The count reads at
  `part.events.refused.schema`, and for `report-label` at `part.events.refused.flag`, of
  `status.json`, one tick a document, and an alarm record carries none (`Fired` of the reference evaluator in
  `failover/report/alarm_tests/mod.rs`): each record of the series shows a rise at its time, so compare the
  records' times with the count of two documents.
  For `handoff-due`, an `entries.roll_due` that no longer reads
  true does not show by itself that the bound ended: each tenure starts with the flag down (`Duties::new` in
  `host/duties.rs`), so the flag reads unavailable or false after any restart of the owner. Read `entries.phase`
  first. An entry of phase `held` or `standby` is none that a tenure's duties published: the final status of a
  restart or a bring-up that held (`held_status` and `held_load_status` in `host/recover.rs`) and the status of a
  waiting process (`standing` in `host/recover.rs`) are each built on `VolumeEntry::unobserved`
  (`failover/report.rs`), so `entries.roll_due`, `entries.captures.refused` and `entries.checkpoint` read
  unavailable there whatever the ended tenure's duties held, and a held restart's `entries.tenure` can equal the
  earlier tenure's. The final status of an incarnation that ended ahead of serving is built on the same form and
  names no `entries.tenure` (EARLY-END in `host/recover.rs`): `fresh_rerun_status` and `setup_fault_status` build
  its entry in phase `starting`, for a fresh first acquisition that refused and reruns and for a bring-up's setup
  fault, and `unsupported_status` builds it in phase `recovering`, `withdrawn` or `closing`, with
  `entries.metadata` `unsupported` and `entries.ended` `held`, for a bring-up that held over a root of an
  unsupported version. Such an entry shows neither a missing capture policy nor a repair. Phase `held` or `parked`:
  the reconciler reads an owner's entry of that phase as class `blocked` (`entry_class` in
  `failover/report/status/build.rs`); record it and open
  [RB-blocker](RB-blocker.md#step-1-find-the-blocked-shard) at step 1 for the shard. If its row is missing,
  escalate as step 1 directs, with the shard, this referral, the entry as read here and the document's `format`,
  `zone`, `tick` and `observed_at_us`. Otherwise follow step 1's branch; read and route the owner's entry by
  steps 2 and 3 if the pass continues there. Phase `standby`: this host's process waits and holds no
  tenure of the shard; record the entry, read whether a fresh report holds an entry of the shard that reads
  `entries.serving` `serving`, as the `exit-stuck` row does, and escalate to `{escalation_owner}` when none does.
  Phase `starting`: the entry is the final one of an incarnation that ended ahead of serving; read the next
  report. Phase `recovering`, `withdrawn` or `closing` with no `entries.tenure`, or with `entries.metadata`
  `unsupported`: read this ahead of `entries.captures.refused`, which reads unavailable on such an entry
  whatever capture policy the owner holds; record the entry and open the section of
  [RB-blocker](RB-blocker.md#a-volume-whose-stored-format-this-build-refuses) on a volume whose stored format
  this build refuses. The readings below are of an entry that names an `entries.tenure` and reads no
  `entries.metadata` `unsupported`, one that a tenure's duties published, of phase `recovering`, `serving`,
  `withdrawn` or `closing` (`publish` in `host/duties_status.rs`).
  Read `entries.captures.refused`, `entries.tenure` and `entries.checkpoint` on the report, and compare the last
  two with those recorded from the first report read for the ticket that still read the flag true, as the row's
  "Read first" says; a later checkpoint reads a higher `entries.checkpoint.session`, or the same session with a
  higher `entries.checkpoint.capture`.
  No such record, as where the flag had cleared by the first read: the comparison is `TBD - BLOCKS EXECUTION`. The
  alarm record names the row, the series, the time and the severity and carries neither field (`Fired` of the
  reference evaluator in `failover/report/alarm_tests/mod.rs`), and no read this guide names shows a report
  earlier than the newest one. Record the alarm record and that the report that fired the alarm was not read.
  `entries.captures.refused` unavailable on the report: go to step G2, since the row names such an owner in the
  escalation whatever its checkpoint reads. A count: record the report in the place of the missing one, then read
  `entries.roll_due` on the next reports and the `publication-stuck` row of
  [RB-route-recovery](RB-route-recovery.md) for what the tenure owes.
  `entries.captures.refused` unavailable: the owner holds no capture policy, and a restart of such an owner lowers
  the flag and leaves the bound; with no later checkpoint the cleared flag shows no repair, as the row says; go to
  step G2.
  `entries.captures.refused` a count at a later `entries.tenure`: a restart ended the tenure the alarm fired for.
  A later checkpoint shows a Publish by the tenure whose `g * 2^32 + a` reads in `entries.checkpoint.session`, for
  the `g` and the `a` of an `entries.tenure`. The ended tenure's shows that the ended tenure published after the
  recorded report, as its roll does where it publishes. A later tenure's shows a capture of that tenure: the
  report holds one checkpoint, the one the shard record names, so it then shows nothing on whether the ended
  tenure's roll published. The same checkpoint shows a restart that published nothing, as the
  owner's roll does after a capture start with no free checkpoint slot or a stage refused for placement
  (`bound_refused` in `host/duties_capture.rs`, `publish` in `roll_start` of `host/duties_roll.rs`); that is no
  failed roll and by itself no bound left standing. Either way the condition ended for the tenure the alarm fired
  for: record both reports, then read the new tenure's `entries.roll_due` on its next reports and the
  `publication-stuck` row of [RB-route-recovery](RB-route-recovery.md) for what that tenure owes.
  `entries.captures.refused` a count at the same `entries.tenure`: read the next report.
- **Retry or reconcile:** read the next report.
- **Rollback or roll-forward:** none.
- **Evidence:** the field and the record's sequence.

### Step G2: Open the procedure

- **Effect:** READ-ONLY
- **Precondition:** step G1.
- **Target proof:** the table's row of the alarm.
- **Action:** open the procedure the row names.
- **Expected invariant:** every action is that procedure's.
- **Timeout:** none.
- **Deviation:** the row reads "Observation": record it and escalate.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** the procedure opened.

The reconciler service of this tree never opens the deploy phase, so `zones.gate.state` reads `absent` (`gate` reads `null` in `status.json`) and
`wave-halted` cannot fire there.
