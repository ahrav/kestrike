# 2026-12-31. The alarm row `metadata-unsupported` reads an owner's `unsupported` entry in phase `closing` as well; no second row and no monitor is made

A bring-up that holds short of `Live` over a root of an unsupported
version hands its host one final status. `unsupported_status` of
`crates/kestrike/src/host/recover.rs` builds it through
`short_hold_status`, whose table gives the phase by the authority's
state: `Recovering` for an authority that stands, `Withdrawn` for one
that withdrew, and `Closing` for `State::Closed`. The entry holds the
role `owner`, `entries.metadata` `unsupported`, the exit label `held`,
the recovery part and no tenure (`early_end`). The row
`metadata-unsupported` of
`crates/kestrike/src/failover/report/alarms.json` read that label where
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

**The decision.** The standing row reads the state: the filter of
`metadata-unsupported` on `entries.phase` takes `closing` as its third
value. Every other member of the row stands: the signal
`entries.metadata`, the one value `unsupported`, the window of one
report, ticket severity, the recovery route and `RB-blocker`, whose
section "A volume whose stored format this build refuses" is the row's
procedure in the three phases. Step 5 of the activation runbook says
that the row reads the state. Every other row that stands reads what it
read. No second row is made, and no monitor outside the catalog is
built.

Each line number below is of commit `d09d74f6f695`, the tree this
decision was read at.

**Why the standing row.** Four readings of the tree:

1. One builder gives the entry in three phases, and the row names two
   of them by its date. The builder's table is `short_hold_status`
   (`recover.rs:1988-2005`, with `Closing` at `2001`), through which
   `unsupported_status` builds the status (`recover.rs:1938-1948`).
   The row landed with commit `52ef5040e6` on 20 December 2026 and the
   builder with its three arms with commit `d5cd316d00` a day later.
   No text of the tree gives a reason for the third arm's absence from
   the row.
2. Nothing an operator does differs by phase. For an `unsupported`
   entry the section (`RB-blocker.md:2247`) orders reads and an
   escalation, and no act on the volume. Step M1 (`2820`) reads the
   entry's fields, the shard's row of `status.json`, the root's version
   and slot and the device's persistence unit where a command shows
   them, and which build last served the volume; its Deviation
   (`2989-3003`) sends each `unsupported` reading to
   `{escalation_owner}`. Step M2 (`3055`) lists the zone's shards of
   that reading apart. Step M3 (`3186`), the retirement, serves no
   `unsupported` entry, "since the bring-up raised no request" (`2997`).
   While the remedy is open the operator formats, detaches and deletes
   nothing and forces no takeover (`2789-2795`). Steps M1 and M2 can be
   worked for an owner that ended in `closing` as in the two other
   phases: each reads the entry by its labels, the shard's row and the
   shard's record, and no sentence of the two steps on `unsupported`
   names a phase or the authority's state. The entry differs in the
   phase label alone: the publisher's own case
   `the_final_status_of_a_bring_up_s_early_end_is_built_for_its_own_end_alone`
   (`crates/kestrike/src/host/incarnation_early_end_tests.rs:835`)
   states the entry once and the phase beside each state (`856-861`).
   The reads that the section marks `TBD - BLOCKS EXECUTION` stay
   blocked in every phase.
3. The sibling row has the same form. `first-format-held`
   (`alarms.json:117`) names the same two phases over the same table
   (`held_back_status`, `recover.rs:1952-1960`). A second row here
   would set the form of a second row there, and a third value here
   sets a form of one word.
4. The reconciler's own class reads the two phases as one:
   `entry_class` takes `Withdrawn | Closing` together
   (`crates/kestrike/src/failover/report/status/build.rs:297`).

The rule that no standing row changes what it reads keeps an operator
from an alarm whose meaning changes under an unchanged name. It is left
for this one row, since nothing the operator reads or does changes with
the phase, and since no build of this tree publishes the entry today
(below), so no reading of a deployment changes at this landing.

**How soon.** At ticket severity, on the first report, as in the two
other phases. The attach that read the root wrote nothing, the volume
is retained, and "no rerun, retry or takeover changes a stored format,
a unit or a damaged field" (`RB-blocker.md:2290`), so no act on the
volume is owed inside a bound. A shard that stays unserved past the
zone's bound has a page of its own, `shard-unserved`, which reads the
zone's status and no entry. The window stays one report because one
report carries the entry. The host's agent keeps the final status of a
start that ended held short of service for the first report it seals
behind the end, and releases it once a report carried it (`leave` and
`seal`, `crates/kestrike/src/host/agent.rs:1831-1848` and `1308-1331`);
a later status of the volume that names a tenure ahead of that seal
drops it. Beyond that report the entry stands only while its status is
fresh, three status periods (`STALE_US`, `agent.rs:171`), and no later
status of the volume has replaced it. A zone whose report period is
above that bound, as `ZoneConfig::validate` requires of a configuration
(`crates/kestrike/src/failover/zone_loop/config.rs:609-617`), so seals
the entry once
(`a_final_entry_of_a_start_held_short_of_service_is_carried_by_one_report_behind_the_next_start`,
`crates/kestrike/src/host/agent_health_tests.rs:1592`). The
supervisor's own agent of a lab build seals a report each status
period (`crates/kestrike/src/bind/supervise/agent.rs:151-152`), so
there the entry can stand in the reports of three status periods where
no successor's status replaces it first.

**What is lost where nobody reads the entry.** The cause. The process
has ended, its successor's `Starting` status carries the label `held`
and no entry, and the next report holds nothing of the root. The next
owner of the volume meets the same roots: a cold attach refuses them
again and holds (`RB-blocker.md:2331-2333`), and its final status reads
the phase of its own authority. Before this decision the row read it,
one incarnation late, where that authority stood or withdrew, and no
row read it where the authority closed again. On a shard of shared
reach a warm attach goes on to its load over such a root pair and
reports nothing of it (`2333-2337`).

**What reaches the state on this tree.** Cases alone. A serving
authority enters `State::Closed` through `Machine::close` and
`Machine::withheld` (`crates/kestrike/src/failover/serving.rs:744-764`),
on `Event::Close` and `Event::Withheld`, and no code outside the tests
steps either event. The search
`git grep -n -E 'Event::(Close|Withheld)\b' d09d74f6f695 -- crates ':(exclude)*_tests.rs' ':(exclude)*/tests.rs' ':(exclude)*_tests/*'`
prints seven lines, and none of them steps the serving machine outside
a test: the two arms of `Machine::step` (`serving.rs:581-582`); two
lines of the test module `authority_tests` of
`crates/kestrike/src/net/owner.rs` (`1370` and `1625`, under
`#[cfg(test)]` at `1026`); one of
`crates/kestrike/src/storage/volume/gate_replay.rs` (`441`), a file
that `fence_tests.rs` declares; and two that apply the readiness word's
own `Event::Close`, another enum
(`crates/kestrike/src/storage/volume/attach.rs:2482`, in
`Volume::close`, and `crates/kestrike/src/storage/volume/warm.rs:2117`).
Without the three exclusions the search prints 68 lines, and the 61
others stand in test files. So no build of this tree publishes the
entry, and the row stands ahead of the change that gives an authority
its close: step 5 asks that change for the state's reader
(`RB-activation.md:849-851`).

**Why no monitor.** The tree holds none of that kind. In the runbooks a
monitor is the reader that evaluates the catalog's rows:
`docs/runbooks/failover/RB-route-device.md:93` has "a monitor that
begins inside such a tenure" fire a row on its first report. The
catalog's own record calls a row a monitor: "every monitor has a
control pair" opens the invariant of
`alarm-catalog-controls-and-reference-evaluator` in
`verification/obligations.json`. The "named monitor" of step 5
(`RB-activation.md:810`) is a place of the checklist where a deployment
names one, with "the name and definition of its monitor" as evidence,
and it names none. `docs/runbooks/failover/RB-bind-volume.md:4194` has
"the deployment's monitoring" report the bind unit's state, which reads
a unit and no report. The host report is written "for the reconciler
and the monitors" (`crates/kestrike/src/failover/report.rs:2`), and no
crate holds a program that judges a report by a rule outside the
catalog: the catalog's evaluator is the reference one of the kernel
crate's tests, the reconciler's word `report` prints a report and
judges nothing, and `crates/campaign-monitor` reads a campaign's status
snapshot and no host report.

So a monitor would be built whole: a reader of sealed reports under
the directory file's report keys, the rule on the label and the phase,
the state that fires once on a run of reports and drops a repeated
report, a control and a clean twin, a definition in step 5 with its
word rows, and a check of its own there, since step 5 verifies the pair
of an evaluator's build and the catalog's SHA-256 and nothing beside
it. That is a second mechanism for one label in one phase, and
`AGENTS.md` asks a present reason for one. None stands: the catalog's
grammar states this reading as it is, and the validator and the
reference evaluator take the row's third phase as data.

**A second row is the form not taken.** A row
`metadata-unsupported-closing` with the standing row's members but its
phase would read the same entry and leave every case and sentence on
the standing row's two phases as written. It would repeat each member
of the standing row but one word of its filter, and bring a control
pair, a filter twin, a member of the index entry `RB-blocker` with its
pin and a member of the fleet oracle's row list of its own: a second
mechanism for one job.

**The cases that change, and the control behind the change.** The
case that registered the gap turns to a pass, and each standing
statement of the row's two phases takes the third:

- `alarms.json:110`: the filter's list gains `closing`.
- `each_owner_state_row_stays_silent_on_another_label_and_outside_its_phases`
  (`crates/kestrike/src/failover/report/alarm_tests/owner_states.rs:163`):
  its line for `Phase::Closing` read no firing and reads one.
- `READS` of that file (`236-240`), which
  `each_owner_state_row_fires_on_the_values_it_ships_with_and_on_no_other`
  holds the row to: the phase joins the filter's values.
- `QUIET_LABELS` (`alarm_tests/mod.rs:2331-2333`): `closing` leaves the
  labels of `entries.phase` that no row names.
- `a_short_rise_over_an_unsupported_root_fires_metadata_unsupported_once_in_each_of_its_two_phases`
  (`bind/supervise/tests.rs:6049`): takes the third phase, with a name
  that states three.
- `control_an_unsupported_root_under_a_closed_authority_seals_a_closing_entry_and_no_report_row_fires`
  (`bind/supervise/tests.rs:6139`): its supervision becomes that third
  arm, on which the row fires once, and the control leaves.

A control stands behind the change, so that a row that fired on every
entry of phase `closing` fails a case. The entry it names is the one
`held_back_status` builds under a closed authority: `entries.metadata`
`unformatted` in phase `closing`, on which `metadata-unsupported` stays
silent. The standing table holds no such line: the first case above
sets the label `unsupported` under each phase, and the second sets each
label under the control's phase `recovering`. The line joins the first
case, beside one for the label `open` in that phase. The twin of the
supervised positive stands as it is: a short rise over open metadata,
for which the builder builds no status and no report carries an entry.

**The records that change.** Two records of
`verification/obligations.json` state the row's two phases, and each
changed invariant has its `contract-change` row under
`verification/intake/`: `alarm-catalog-controls-and-reference-evaluator`,
in the row's own clause, and
`an-owner-state-row-fires-once-on-reports-a-supervised-host-sealed-and-never-on-its-twin`,
which states the positive's two phases and that no row fires on the
closing entry. Three runbooks state the two phases and change at one
raised revision each, with their word rows: RB-blocker (`2253-2254`,
`2762`), RB-route-recovery (`365`) and RB-activation (`847-851`, with
the Evidence at `1072-1073`).

**What the row leaves unread.**
`git grep -n -E 'short_hold_status|root_hold_status' d09d74f6f695 -- crates/kestrike/src/host/recover.rs`
lists the builders over the table that gives `Closing`:
`unsupported_status`, `held_back_status` and `suspended_status`. In
phase `closing`:

- `entries.metadata` `unsupported`: read, by this row.
- `entries.metadata` `unformatted`, of a first format held back
  (`held_back_status`): not read. `first-format-held` has the same gap:
  it names `recovering` and `withdrawn`, and the builder gives
  `closing` by the same table. It is outside this decision.
- `entries.withdrawal` `suspend` beside `entries.serving` `closed`, of
  a hold whose authority withdrew on a detected suspend
  (`suspended_status`, `recover.rs:1962-1976`): not read, in this phase
  as in the two others. The filters of `retirement-requested` and
  `registrant-foreign` name `suspend`; the first fires on
  `entries.flip`, which this entry holds false, and the second on
  `entries.registrants`, which it does not hold. Step 3 of RB-blocker
  reads a suspended hold's entry as one that asks no act on the device
  (`RB-blocker.md:471`). Outside this decision.
- `entries.ended` `held` and `entries.role` `owner`, which each of the
  three entries holds: `held` stands in the catalog's list of labels
  that no row names (`QUIET_LABELS`), and rows name `owner` in filters
  alone.
- `entries.recovery.*`, the part of the sequence that acquired the
  tenure: but for `record-uncompletable`, which names the phase
  `parked`, the rows on those fields state no phase and read the part
  in every phase.

The serving duties give `Closing` as well (`publish`,
`crates/kestrike/src/host/duties_status.rs:315-320`), on a status of a
tenure with the owner's whole entry. Each row reads that entry by its
own filters, and it is no entry of this builder.

Limits: no build of this tree seals the entry in a deployment. The
supervisor that hands a final status to a host agent stands in a lab
build alone, as step 5 states, and no code outside the tests closes an
authority. The row's cases run a test build's seal over a stub child.
The row reads the label and the phase, and neither the root's slot nor
its version, which the report does not carry.
