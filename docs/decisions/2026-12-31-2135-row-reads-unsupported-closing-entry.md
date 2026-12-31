# 2026-12-31. The alarm row `metadata-unsupported-closing` reads an owner's `unsupported` entry in phase `closing`, and no monitor beside the catalog is built

A bring-up that holds short of `Live` over a root of an unsupported
version hands its host one final status. `unsupported_status` of
`crates/kestrike/src/host/recover.rs` builds it through
`short_hold_status`, whose table gives the phase by the authority's
state: `Recovering` for an authority that stands, `Withdrawn` for one
that withdrew, and `Closing` for `State::Closed`. The entry holds the
role `owner`, `entries.metadata` `unsupported`, the exit label `held`,
the recovery part and no tenure (`early_end`). The row
`metadata-unsupported` of
`crates/kestrike/src/failover/report/alarms.json` reads that label where
`entries.phase` is `recovering` or `withdrawn`. For the catalog's
reference evaluator a `where` filter holds where the field reads one of
the filter's values (`filter_holds` and `Rule::wanted` of
`crates/kestrike/src/failover/report/alarm_tests/mod.rs`), and a record
outside a row's filter ends the row's run and fires nothing (`evaluate`).
So no row read the entry in phase `closing`. The case
`control_an_unsupported_root_under_a_closed_authority_seals_a_closing_entry_and_no_report_row_fires`
of `crates/kestrike/src/bind/supervise/tests.rs` held that on the
reports a supervised host sealed, and step 5 of
`docs/runbooks/failover/RB-activation.md` kept the gate closed for a
change whose build can publish the entry until a row or a monitor reads
it.

**The decision.** The catalog reads the state, by one new row:

| Member | Value |
| --- | --- |
| `id` | `metadata-unsupported-closing` |
| `class`, `source` | `protocol-event`, `report` |
| `signal` | `entries.metadata` |
| `where` | `entries.phase` in `closing` |
| `condition` | `in`, with the one value `unsupported` |
| `window` | one report, with the basis `derived` |
| `guard`, `missing` | none, `quiet` |
| `severity`, `route` | `ticket`, `recovery` |
| `runbook` | `RB-blocker` |

The row's procedure is the section "A volume whose stored format this
build refuses" of `docs/runbooks/failover/RB-blocker.md`, the section of
`metadata-unsupported`: the index entry `RB-blocker` lists the row
among its `alarms`, the section names it, and step 5 of the activation
runbook says that it reads the state. No row that stands changes what
it reads. The supervised control of phase `closing` becomes the row's
positive case, on the same reports. No monitor outside the catalog is
built.

**What an operator does for the state.** For an `unsupported` entry the
section orders reads and an escalation, and no act on the volume. Step
M1 reads the entry's fields, the shard's row of `status.json`, the
root's version and slot and the device's persistence unit where a
command shows them, and which build last served the volume. Its
Deviation sends each `unsupported` reading to `{escalation_owner}` with
the entry and the readings it names. Step M2 lists the zone's shards of
that reading apart. Step M3, the retirement, serves no `unsupported`
entry, "since the bring-up raised no request". While the remedy is
open the operator formats, detaches and deletes nothing and forces no
takeover.

Steps M1 and M2 can be worked for an owner that ended in `closing` as
for one that ended in the two phases the standing row reads. Each reads
the entry by its labels, the shard's row and the shard's record, and no
sentence of the two steps on `unsupported` names a phase or the
authority's state. The entry is the same builder's in the three phases
and differs in the phase label alone: the case
`the_final_status_of_a_bring_up_s_early_end_is_built_for_its_own_end_alone`
of `crates/kestrike/src/host/incarnation_early_end_tests.rs` states the
entry once and the phase beside each state. The reads that the section
marks `TBD - BLOCKS EXECUTION` stay blocked in every phase. So the row
names no procedure of its own and takes the section as it stands.

**How soon.** At ticket severity, on the first report. The attach that
read the root wrote nothing, the volume is retained, and "no rerun,
retry or takeover changes a stored format, a unit or a damaged field"
(the section's opening), so no act on the volume is owed inside a
bound. A shard that stays unserved past the zone's bound has a page of
its own, `shard-unserved`, which reads the zone's status and no entry.
The window is one report because one report carries the entry. The
host's agent keeps the final status of a start that ended held short of
service for the first report it seals behind the end, and releases it
once a report carried it (`leave` and `seal` in
`crates/kestrike/src/host/agent.rs`); a later status of the volume that
names a tenure ahead of that seal drops it. Beyond that report the
entry stands only while its status is fresh, three status periods
(`STALE_US`), and no later status of the volume has replaced it. A zone
whose report period is above that bound, as `ZoneConfig::validate`
requires of a configuration, so seals the entry once
(`a_final_entry_of_a_start_held_short_of_service_is_carried_by_one_report_behind_the_next_start`
of `crates/kestrike/src/host/agent_health_tests.rs`). The supervisor's
own agent of a lab build seals a report each status period, so there
the entry can stand in the reports of three status periods where no
successor's status replaces it first. A window of one report is a
derived number of the catalog and needs no value that an owner rules
(`structural`).

**What is lost where nobody reads the entry.** The cause. The process
has ended, its successor's `Starting` status carries the label `held`
and no entry, and the next report holds nothing of the root. The next
owner of the volume meets the same roots: a cold attach refuses them
again and holds, and its final status reads the phase of its own
authority. Where that authority stands or withdrew,
`metadata-unsupported` reads it, one incarnation late. Where it closed
again, no row reads it again. On a shard of shared reach a warm attach
goes on to its load over such a root pair and reports nothing of it
(the section's item on a root that decodes `Unsupported`).

**What reaches the state on this tree.** Cases alone. A serving
authority enters `State::Closed` through `Machine::close` and
`Machine::withheld` of `crates/kestrike/src/failover/serving.rs`, on
`Event::Close` and `Event::Withheld`, and no code outside the tests
steps either event. `git grep -n -E 'Event::(Close|Withheld)\b' -- crates`
lists, beside the two arms of `Machine::step`, test files, the test
module `authority_tests` of `crates/kestrike/src/net/owner.rs` and
`gate_replay.rs`, which `fence_tests.rs` declares. `Volume::close`
applies the readiness word's own `Event::Close`, another enum. So no
build of this tree publishes the entry, and the row stands ahead of the
change that gives an authority its close: step 5 asks that change for
the state's reader.

**Why a row and no monitor.** The tree holds no monitor of that kind.
In the runbooks a monitor is the reader that evaluates the catalog's
rows: `docs/runbooks/failover/RB-route-device.md` has "a monitor that
begins inside such a tenure" fire a row on its first report. The
catalog's own record calls a row a monitor: "every monitor has a
control pair" opens the invariant of
`alarm-catalog-controls-and-reference-evaluator` in
`verification/obligations.json`. The "named monitor" of step 5 is a
place of the checklist where a deployment names one, with "the name and
definition of its monitor" as evidence, and it names none.
`docs/runbooks/failover/RB-bind-volume.md` has "the deployment's
monitoring" report the bind unit's state, which reads a unit and no
report. The host report is written "for the reconciler and the
monitors" (`crates/kestrike/src/failover/report.rs`), and no crate
holds a program that judges a report by a rule outside the catalog: the
catalog's evaluator is the reference one of the kernel crate's tests,
the reconciler's word `report` prints a report and judges nothing, and
`crates/campaign-monitor` reads a campaign's status snapshot and no
host report.

So a monitor would be built whole: a reader of sealed reports under
the directory file's report keys, the rule on the label and the phase,
the state that fires once on a run of reports and drops a repeated
report, a control and a clean twin, a definition in step 5 with its
word rows, and a check of its own there, since step 5 verifies the pair
of an evaluator's build and the catalog's SHA-256 and nothing beside
it. That is a second mechanism for one label in one phase, and
`AGENTS.md` asks a present reason for one. None stands. The catalog's
grammar states this reading as it is, with a `where` filter on
`entries.phase` and an `in` condition on `entries.metadata`, the shape
of the standing row; the validator and the reference evaluator take
the new row as data.

**The standing row with one phase more is not taken.**
`metadata-unsupported` with `closing` as a third value of its filter
would read the same entry with no new row, control pair, filter twin or
index member, and the builder's three phases would stand under one id.
It changes what a standing row reads, and this decision changes no
standing row's reading: each case, record and sentence that states the
row's two phases holds as written, among them
`each_owner_state_row_stays_silent_on_another_label_and_outside_its_phases`
of `crates/kestrike/src/failover/report/alarm_tests/owner_states.rs`,
the supervised positive of the two phases and the row's clause in two
invariants of `verification/obligations.json`. A later decision that
widens the standing row replaces this one, and the new row leaves with
it.

**What the row leaves unread.**
`git grep -n -E 'short_hold_status|root_hold_status' -- crates/kestrike/src/host/recover.rs`
lists the builders over the table that gives `Closing`:
`unsupported_status`, `held_back_status` and `suspended_status`. In
phase `closing`:

- `entries.metadata` `unsupported`: read, by this row.
- `entries.metadata` `unformatted`, of a first format held back
  (`held_back_status`): not read. `first-format-held` names
  `recovering` and `withdrawn`. It is outside this decision, and the
  same choice is open for it.
- `entries.withdrawal` `suspend` beside `entries.serving` `closed`, of
  a hold whose authority withdrew on a detected suspend
  (`suspended_status`): not read, in this phase as in the two others.
  The filters of `retirement-requested` and `registrant-foreign` name
  `suspend`; the first fires on `entries.flip`, which this entry holds
  false, and the second on `entries.registrants`, which it does not
  hold. Step 3 of RB-blocker reads a suspended hold's entry as one that
  asks no act on the device. Outside this decision.
- `entries.ended` `held` and `entries.role` `owner`, which each of the
  three entries holds: `held` stands in the catalog's list of labels
  that no row names (`QUIET_LABELS`), and rows name `owner` in filters
  alone.
- `entries.phase` `closing`: leaves that list with this row.
- `entries.recovery.*`, the part of the sequence that acquired the
  tenure: but for `record-uncompletable`, which names the phase
  `parked`, the rows on those fields state no phase and read the part
  in every phase.

The serving duties give `Closing` as well (`publish` in
`crates/kestrike/src/host/duties_status.rs`), on a status of a tenure
with the owner's whole entry. Each row reads that entry by its own
filters, and it is no entry of this builder.

Limits: no build of this tree seals the entry in a deployment. The
supervisor that hands a final status to a host agent stands in a lab
build alone, as step 5 states, and no code outside the tests closes an
authority. The row's cases run a test build's seal over a stub child.
The row reads the label and the phase, and neither the root's slot nor
its version, which the report does not carry.
