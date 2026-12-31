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
`crates/kestrike/src/failover/report/alarms.json` read
`entries.metadata` `unsupported` where `entries.phase` is `recovering`
or `withdrawn`. For the catalog's reference evaluator a `where` filter
holds where the field reads one of the filter's values (`filter_holds`
and `Rule::wanted` of
`crates/kestrike/src/failover/report/alarm_tests/mod.rs`), and a record
outside a row's filter ends the row's run and fires nothing (`evaluate`).
So the row did not read the entry in phase `closing`, and no other row
reads that label there. The case
`control_an_unsupported_root_under_a_closed_authority_seals_a_closing_entry_and_no_report_row_fires`
of `crates/kestrike/src/bind/supervise/tests.rs` held, for the reports
of its own supervision, that no report row fires, and step 5 of
`docs/runbooks/failover/RB-activation.md` kept the gate closed for a
change whose build can publish the entry until a row or a monitor reads
it.

**The decision.** The standing row reads the state: the filter of
`metadata-unsupported` on `entries.phase` takes `closing` as its third
value. Every other member of the row stands: the signal
`entries.metadata`, the one value `unsupported`, the window of one
report, ticket severity, the recovery route and `RB-blocker`, whose
section "A volume whose stored format this build refuses" is the row's
procedure in the three phases. With this change step 5 of the
activation runbook says that the row reads the state. Every other row
that stands reads what it read. No second row is made, and no monitor
outside the catalog is built. The row alone opens no gate and shows no
publication: step 5 keeps each sentence that asks a build that
publishes and seals the entry, or a named monitor with its evidence
(`RB-activation.md:990-993`, `1015-1020`, `1056-1059`), and a switch of
the catalog that an evaluator loads still takes that step's check of
the pair (`884-898`).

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
   them, and which build last served the volume. Its Deviation sends
   each `unsupported` reading to `{escalation_owner}` (`2989-3003`,
   `3022-3026`), and a later report that reads `serving` ends the
   reading (`2900-2901`). Step M2 (`3055`) lists the zone's shards of
   that reading apart. Step M3 (`3186`), the retirement, serves no
   `unsupported` entry, "since the bring-up raised no request" (`2997`).
   While the remedy is open the operator formats, detaches and deletes
   nothing and forces no takeover (`2789-2795`). The section orders no
   different act among the three phases: step M1 reads the phase among
   the entry's fields and looks for a later report that reads `serving`
   (`2829-2833`, `2848-2851`, `2900-2901`), and its reads and its
   escalation are the same whatever the phase reads. The deploy route's
   guide, in its reading for `handoff-due`, already sends an entry of
   phase `recovering`, `withdrawn` or `closing` that reads
   `unsupported` to this section (`RB-route-deploy.md:74-77`,
   `97-104`). The entry differs in the phase label
   alone: the publisher's own case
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
4. Elsewhere the code reads the two phases as one. Where the status
   builder joins an entry to a shard, `entry_class` takes `Withdrawn`
   and `Closing` together
   (`crates/kestrike/src/failover/report/status/build.rs:284-299`).
   That is an analogy and no ground for this entry, which names no
   tenure, joins no shard and sets no class (`RB-blocker.md:2254-2259`).

The rule that no standing row changes what it reads keeps an operator
from an alarm whose meaning changes under an unchanged name. It is left
for this one row, since nothing the operator does changes with the
phase, and since no path of this tree outside its tests brings an owner
to the state (below), so no entry that a publisher of this tree makes
in a deployment reads otherwise at this landing. What a reader outside
this tree does with the row is not known here. The rule holds for every
other row.

**One reading of the section is amended with the row.** Step M1's
reading for a damaged root, or an intact root of another version
beside a valid root of this one, asks `entries.metadata` `unsupported`,
`entries.readiness` `withheld`, `entries.flip` false and
`entries.ended` `held` (`RB-blocker.md:2884-2887`), and step M2 asks
that M1 read one of its six readings (`3058`). The builder's entry
carries no readiness: `early_end` sets the role, the metadata, the
recovery part, the phase and the exit label over
`VolumeEntry::unobserved` (`recover.rs:1790-1797`), whose readiness is
`None` (`crates/kestrike/src/failover/report.rs:1930`), and the agent's
stamp sets the phase and the exit label alone
(`crates/kestrike/src/host/agent.rs:1357-1364`). Two cases hold that
reading: the publisher's own case compares the builder's status whole
with an entry that states no readiness (`early`, over `bare` of
`crates/kestrike/src/failover/report/tests.rs:74-105`), and the
supervised positive compares each sealed entry whole with the
builder's (`bind/supervise/tests.rs:6064-6072`). So the section's
reading cannot be met for the entry this row tickets, in any phase,
and the gap stands today for the two phases the row reads. The change
that widens the row amends the reading by an addition. It keeps
`entries.metadata` `unsupported`, `entries.flip` false and
`entries.ended` `held`, and beside them takes `entries.readiness`
`withheld`, as before, or no readiness and no tenure, for the owner
that ended early, in the three phases. The passage serves both causes
it names, the damaged root and the intact root of another version
beside a valid one, and tells neither from the other: one arm of
`validate` gives both the outcome
(`crates/kestrike/src/storage/recovery/root.rs:867-884`). The reading
gets a word row of its own; the row of the word table that the record's
list names below checks the Entry points row.

**What an operator sees change: one run of matching reports across
phases.** The row's series is the writer host, the shard and the volume
(`alarm_tests/mod.rs:1125-1138`), a run fires at its first match and
latches (`1322-1336`), and a record outside the filter ends the run
(`1623-1628`). So, from a clear series, three accepted reports that
read `unsupported` in phase `recovering`, then `closing`, then
`withdrawn` raised two tickets before this change, since the closing
report ended the run, and raise one behind it. The ticket is of one
run of matching reports and not of a phase. It is no proof of one
root: the report carries neither the root's slot nor its version
(`report.rs:1410`), and a final status reads one phase
(`recover.rs:1995-2005`). A firing names the value and the report
(`932-942`, `1516-1523`) and no phase, so a reader that needs the phase
reads the entry.

**How soon.** At ticket severity, on the first report that carries the
entry, as in the two other phases. The attach that read the root wrote
nothing, the volume is retained, and "no rerun, retry or takeover
changes a stored format, a unit or a damaged field"
(`RB-blocker.md:2290`), so no act on the volume is owed inside a bound.
A shard that the zone's loop counts past its unserved bound can page
through `shard-unserved`, which reads a rise of the zone's count and no
entry (`alarms.json:81`); the reconciler service of this tree has no
source of host reports
(`crates/kestrike-reconciler/src/run.rs:319`).

The window stays one report, because the agent keeps the entry for the
first carrying seal, if any. It keeps the final status of a start that
ended held short of service apart from the volume's row, through a
successor's `Starting` status that names no tenure, and that keep ends
at the first of four events (`leave`, `keep_last`, `expire` and `seal`,
`agent.rs:1815-1848`, `1521-1526` and `1332`; LATEST-INSTALLED of
`crates/kestrike/src/bind/supervise/agent.rs:51-64` states them): a
sealed report carried the entry, whether or not that report was
installed; a later final status of that kind, or a tenure's kept last
status of the volume, took its place; a later status of the volume
named a tenure; or the status grew older than the restart grace. One
end stands outside the four: where the supervisor's record reads
emptied, as behind a lab `reset`, its sealer calls `erased` ahead of
the turn's statuses (`bind/supervise/agent.rs:82-91`, `350-364`), which
drops the volume's row and the kept final status with it
(`agent.rs:1558-1561`); the installed report file keeps the last report
until the next install (`bind/supervise/agent.rs:98-100`). While
the keep stands, a seal at the report's cap of entries can leave the
entry out (`agent.rs:1222-1242`). So the entry can stand in no report
(`agent_health_tests.rs:1660-1692`). Beside the keep, the volume's row
seals the entry while its status is fresh and unreplaced, and `fresh_at`
counts the bound itself (`agent.rs:355-357`): at a report each status
period, as the supervisor's own agent of a lab build seals
(`bind/supervise/agent.rs:151-152`), the entry can stand in four
reports in a row. A zone's report period is above three status
periods, as `ZoneConfig::validate` requires
(`crates/kestrike/src/failover/zone_loop/config.rs:89-90`, `609-617`),
and there the entry stands in one report at the most
(`a_final_entry_of_a_start_held_short_of_service_is_carried_by_one_report_behind_the_next_start`,
`agent_health_tests.rs:1592-1641`). One part of the delivery differs by
phase, in the closing entry's favor: behind an exit by status the
supervisor's shell hands a child's last status that the cell refused
over again where its phase is `Held`, `Closing` or `Parked`, and drops
one of phase `Recovering` or `Withdrawn` with its child
(`crates/kestrike/src/bind/supervise/shell.rs:934-936`, `979-987`;
`RB-activation.md:370-375`).

**What is lost where nobody reads the entry.** The cause, once the last
report that carries the entry is missed. The process has ended, and its
successor's `Starting` status carries the label `held` and no entry;
the first report behind that status can still carry the kept entry
(`agent_health_tests.rs:1583-1587`, `1609-1625`), and the reports
behind the last carrying one hold nothing of the root. While the roots
stand as they were, the next owner of the volume meets them again: a
cold attach refuses them again and holds (`RB-blocker.md:2330-2333`),
and its final status reads the phase of its own authority. Before this
decision the row read it, one incarnation late, where that authority
stood or withdrew, and not where the authority closed again. On a shard
of shared reach a warm attach goes on to its load over such a root pair
and reports nothing of it (`2333-2337`).

**What reaches the state on this tree.** Cases alone. A serving
authority enters `State::Closed` through `Machine::close` and
`Machine::withheld` (`crates/kestrike/src/failover/serving.rs:744-764`),
on `Event::Close` and, from `Recovering`, on `Event::Withheld`; an
expiry closes the window and keeps the state (`632-642`). No path of
this tree outside its tests steps either event on an owner. The search
`git grep -n -E 'Event::(Close|Withheld)\b' d09d74f6f695 -- crates ':(exclude)*_tests.rs' ':(exclude)*/tests.rs' ':(exclude)*_tests/*'`
prints seven lines, and none of them steps the serving machine outside
a test: the two arms of `Machine::step`, which dispatch the events and
raise none (`serving.rs:581-582`); two lines of the test module
`authority_tests` of `crates/kestrike/src/net/owner.rs` (`1370` and
`1625`, under `#[cfg(test)]` at `1026`); one of
`crates/kestrike/src/storage/volume/gate_replay.rs` (`441`), a file
that `fence_tests.rs` declares; and two that apply the readiness word's
own `Event::Close`, another enum: `close_behind` of
`crates/kestrike/src/storage/volume/attach.rs` (`2476-2482`), which
`close` (`2447-2448`) and `close_for_terminals` (`2463`) call, and
`crates/kestrike/src/storage/volume/warm.rs:2117`. Without the three
exclusions the search prints 68 lines, and the 61 others stand in test
files. A test build does publish the entry: a case steps `Event::Close`
on an owner (`crates/kestrike/src/host/serve_tests.rs:3232-3234`), and
the supervised case hands the builder `State::Closed`. So the row
stands ahead of the change that gives an authority its close, and step
5 asks that change for the state's reader (`RB-activation.md:849-851`).

**Why no monitor.** What the state lacked is an alarm for this hold,
and the tree holds none for it outside the catalog. In the runbooks a
monitor is the
reader that evaluates the catalog's rows:
`docs/runbooks/failover/RB-route-device.md:93` has "a monitor that
begins inside such a tenure" fire a row on its first report. The
catalog's own record calls a row a monitor: "every monitor has a
control pair" opens the invariant of
`alarm-catalog-controls-and-reference-evaluator`
(`verification/obligations.json:4326`). The "named monitor" of step 5
(`RB-activation.md:810`) is a place of the checklist where a deployment
names one, with "the name and definition of its monitor" as evidence
(`1059`), and it names none. `docs/runbooks/failover/RB-bind-volume.md:4194`
has "the deployment's monitoring" report the bind unit's state, which
reads a unit and no report. The host report is written "for the
reconciler and the monitors" (`crates/kestrike/src/failover/report.rs:2`).
Other code of the tree reads a report for an end of its own and raises
no alarm for this hold: the deploy gate halts a wave on a withdrawal
that is not planned in a fresh report of the target build
(`crates/kestrike/src/failover/rollout/gate.rs:4022-4035`), the zone
loop gives its own verdicts of alarm for steps of its plan that did not
run (`crates/kestrike/src/failover/zone_loop/actuate.rs:1464-1471`),
the reconciler's word `report` prints a report through the report's
reader (`crates/kestrike-reconciler/src/viewers.rs:112-124`), and
`crates/campaign-monitor` reads a campaign's status snapshot and no
host report. The catalog's evaluator is the reference one of the kernel
crate's tests.

A monitor could take the report's reader as the viewer does. It would
still be built beside the catalog: the rule on the label and the phase,
the state that fires once on a run of reports and drops a repeated
report, a control and a clean twin, and a definition in step 5 with its
word rows and its own evidence. That is a second mechanism for one
label in one phase, and `AGENTS.md` asks a present reason for one. None
stands: the catalog's grammar states this reading as it is, and the
validator and the reference evaluator take the row's third phase as
data.

**A second row is the form not taken.** A row
`metadata-unsupported-closing` with the standing row's members but its
phase would read the same entry and keep each case and sentence on
what `metadata-unsupported` alone reads. It would not keep the
statements that no row fires on the closing entry: the supervised
control and the sentences of RB-route-recovery and RB-activation that
say so change under either form. It would repeat each member of the
standing row but one word of its filter, and bring a control pair, a
filter twin, a member of the index entry `RB-blocker` with its pin and
a member of the fleet oracle's row list of its own: a second mechanism
for one job. Each of the two rows would fire once a run of its own
matching reports, and not once a phase: reports that read `recovering`
and then `withdrawn` never clear the standing row, and the three
reports of the history above would fire the standing row, the second
row and the standing row again.

**The cases that change, and the control behind the change.** The
case that registered the gap turns to a pass, and each standing
statement of the row's two phases takes the third:

- `alarms.json:110`: the filter's list gains `closing`.
- `each_owner_state_row_stays_silent_on_another_label_and_outside_its_phases`
  (`crates/kestrike/src/failover/report/alarm_tests/owner_states.rs:159-195`):
  its line for `Phase::Closing` read no firing and reads one.
- `READS` of that file (`236-240`), which
  `each_owner_state_row_fires_on_the_values_it_ships_with_and_on_no_other`
  (`272-288`) holds the row to: the phase joins the filter's values.
- `QUIET_LABELS` (`alarm_tests/mod.rs:2331-2333`): `closing` leaves the
  labels of `entries.phase` that no row names.
- `a_short_rise_over_an_unsupported_root_fires_metadata_unsupported_once_in_each_of_its_two_phases`
  (`bind/supervise/tests.rs:6033-6085`): takes the third phase, with a
  name that states three, in its comment and in the name it hands its
  fresh process as well.
- `control_an_unsupported_root_under_a_closed_authority_seals_a_closing_entry_and_no_report_row_fires`
  (`bind/supervise/tests.rs:6129-6172`): its supervision becomes that
  third arm, and the control leaves. The arm holds one assertion from
  each case: from the control, in its new reading, that the report rows
  that fire on the sealed reports are `metadata-unsupported` alone,
  where the control held that none fires (`6155-6163`); and from the
  positive, that the row fires once, on the boot's second report
  (`6073-6078`). The first is what a second row that fired there would
  fail; a negative on another label cannot. The comment of the cases'
  helper `fired`, which names the control's silence (`5399-5404`),
  follows.

Three things stay: the row's filter twin, on the phase `held`
(`alarm_tests/mod.rs:2485`); its place in the fleet oracle's list
(`crates/kestrike/src/net/takeover_history_tests/fleet/alarm_tests.rs:2361`);
and the index entry `RB-blocker` with the pin of the index, since the
row keeps its id, runbook, severity and route. The twin of the
supervised positive stays as it is (`bind/supervise/tests.rs:6109-6124`):
a short rise over open metadata, for which the builder builds no status
and no report carries an entry. It holds no phase and tests none.

A control stands behind the change, so that a row that fired on every
entry of phase `closing` fails a case. It is two lines that join the
first case above, each an entry of phase `closing` judged alone, on
which `metadata-unsupported` fires no time (`fired_on_entries`,
`alarm_tests/mod.rs:1892-1901`): one that reads `unformatted`, the
label and the phase of the entry `held_back_status` builds under a
closed authority
(`crates/kestrike/src/host/incarnation_held_back_status_tests.rs:14-19`),
and one that reads `open`. The standing table holds no such line: that
case sets the label `unsupported` under each phase, and the case of
`READS` sets each label under the control's phase `recovering`
(`crates/kestrike/src/failover/report/alarm_tests/controls.rs:1673-1677`).
The table's entries stand on the catalog's tenured fixture
(`controls.rs:991-1001`) and not on the builder's entry, which names no
tenure, and the supervised twin carries no entry. So a matcher that
read every entry of phase `closing` with no tenure as an unsupported
root passes those lines, and one case more stands beside the host's
builders, on the entries they build. The entry that `held_back_status`
builds under a closed authority, which reads `unformatted` in phase
`closing` and names no tenure
(`incarnation_held_back_status_tests.rs:14-34`), fires neither
`metadata-unsupported` nor `first-format-held`. The entries that
`unsupported_status` builds fire the row once in each phase, and as
three successive reports in phase `recovering`, `closing` and
`withdrawn` they fire it once, on the first. The table's case holds
that mixed history on its fixture as well: a latch that a change of
phase reset passes each arm judged alone. With `closing` out of the
quiet labels the sibling is held too: `first-format-held` fires no
time on the `unformatted` entry of phase `closing`, on the fixture and
on the builder's.

**The records and the texts that change.** Two records of
`verification/obligations.json` state the row's two phases, and one new
row of the intake names both changed invariants; the standing rows of
the intake stay. In `alarm-catalog-controls-and-reference-evaluator`
(`4326`) both clauses on the row change: the one on what it reads and
the one on the phases it stays silent in. In
`an-owner-state-row-fires-once-on-reports-a-supervised-host-sealed-and-never-on-its-twin`
(`4834`) the clause on the row changes, with two counts that follow
from the control's supervision becoming the positive's third arm:
three cases, where four, in which an ended child's entry leaves the
reports, and six cases, where seven. Its tests list names the positive
anew (`4841`) and loses the control (`4843`); the twin (`4842`) and the
record's controls (`4855-4856`) stay; its reference names a positive's
sealed entries alone (`4859`). Three runbooks change, each at the
revision the main branch reads and one, with their word rows:

- RB-blocker: the Entry points row (`18`), the section's sentence on
  the row (`2253-2254`), its sentence on what the report carries
  (`2762`) and step M1's reading (`2884-2887`). The row of
  `crates/kestrike-tools/tests/readiness_words/tables/RB-blocker.json:1112`
  checks the Entry points row and follows it; M1's reading gets a row
  of its own.
- RB-route-recovery: the Entry points row (`18`), the section's first
  sentence (`365-367`) and its last, "in phase `closing` it fires no
  row" (`385-393`). The rows of `RB-activation.json:1723-1727` check
  this section: `1725` pins its sentence on the shard's class, which
  stays, and `1727` forbids stale words.
- RB-activation, step 5: the row's sentence (`846-847`), the sibling's,
  which names its own two phases where it said "the same two phases"
  (`848`), and the sentence on the phases no row reads (`849-851`),
  with the rows of `RB-activation.json:1700` and `1702-1703`; `1701`
  stays. The Evidence on the publishers of such an entry (`1072-1073`)
  stays with its row (`1772`): the row opens no gate, and the step
  still asks which publisher can publish the entry.

Each raised revision has a check in the word tables, on the header's
row at line 6 of its runbook: `RB-blocker.json:1041`,
`route-guides.json:2814-2817`, and for RB-activation both
`RB-activation.json:186-189` and `RB-rollback.json:1622-1625`. Where a
marked line of RB-activation moves, the map of blocked reads ahead of
its step 1 (`RB-activation.md:308`, for the mark at `899`) and the
`others` of `RB-activation.json:1919` follow
(`docs/runbooks/failover/README.md:393-396`); this change edits inside
lines and moves none.

**What the row leaves unread.**
`git grep -n -E 'short_hold_status|root_hold_status' d09d74f6f695 -- crates/kestrike/src/host/recover.rs`
lists the builders over the table that gives `Closing`:
`unsupported_status`, `held_back_status` and `suspended_status`
(`1946`, `1959`, `1972`). In phase `closing`:

- `entries.metadata` `unsupported`: read, by this row. In phase
  `starting` and `standby` the label stays unread, and the host code
  builds no such entry (`RB-activation.md:849-851`).
- `entries.metadata` `unformatted`, of a first format held back
  (`held_back_status`): not read. `first-format-held` has the same gap:
  it names `recovering` and `withdrawn`, and the builder gives
  `closing` by the same table. It is outside this decision.
- `entries.withdrawal` `suspend` beside `entries.serving` `closed`
  (`suspended_status`, `recover.rs:1962-1976`): no alarm row fires on
  it for its suspend fields, in this phase as in phase `withdrawn`; a
  report takes a withdrawal's label beside a serving state of
  `withdrawn` or `closed` alone (`report.rs:2923-2930`). A seal can add
  a predecessor's ended exit to such an entry
  (`agent.rs:1162-1174`, `1868-1879`), on which `exit-restarting` fires
  (`alarms.json:36`), so not every report that carries the entry is
  quiet. The builder takes the state
  it is given; a detected suspend withdraws an authority
  (`crates/kestrike/src/storage/volume/authority.rs:948-960`,
  `serving.rs:687-709`), so this entry needs a close behind the
  withdrawal and is as hypothetical as the close. The filters of
  `retirement-requested` and `registrant-foreign` name `suspend`
  (`alarms.json:12`, `22`); the first fires on `entries.flip`, which
  this entry holds false, and the second on `entries.registrants`,
  which it does not hold. Step 3 of RB-blocker reads a suspended hold's
  entry of phase `withdrawn` as one that asks no act on the device, and
  names what else reads it: the loop's `MoveBound` behind a takeover
  (`RB-blocker.md:471`). The deploy gate's halt on a withdrawal reads
  such an entry as well. Outside this decision.
- `entries.ended` `held` and `entries.role` `owner`, which each of the
  three entries holds: `held` stands in the catalog's list of labels
  that no row names (`QUIET_LABELS`, `alarm_tests/mod.rs:2317-2327`),
  and rows name `owner` in filters alone.
- `entries.recovery.*`, the part of the sequence that acquired the
  tenure: the rows on those fields state no phase (`alarms.json:13-18`,
  `42`, `107`), but for `record-uncompletable`, which names `parked`
  (`118`). A row that reads a field need not fire on it.

The serving duties give `Closing` as well, on a status of a tenure
(`publish`, `crates/kestrike/src/host/duties_status.rs:312-320`), with
the owner's entry where the owner gives one: a misbound owner's status
is idle (`336-369`), and an owner with no recorded ownership view gives
no entry (`crates/kestrike/src/net/owner.rs:3340`). Each row reads such
an entry by its own filters, and neither is an entry of this builder.

Limits: no build of this tree seals the entry in a deployment. The
supervisor that hands a final status to a host agent stands in a lab
build alone, as step 5 states, and no path of this tree outside its
tests closes an owner's authority. The row's cases run a test build's
seal over a stub child. The row reads the label and the phase, and
neither the root's slot nor its version, which the report does not
carry (`report.rs:1410`). The row opens no gate by itself.
