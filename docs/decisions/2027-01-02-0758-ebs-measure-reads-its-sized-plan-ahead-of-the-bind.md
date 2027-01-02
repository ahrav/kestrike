# 2027-01-02. The measure's input check reads the sized plan of an `ebs` run ahead of the bind, the record of no rate holds one receive buffer more than its fills, and no record of the kind is cut

The measure command of the device cell checks a run's attach twice against
the kind's attach budget (`attach_budget` in
`crates/kestrike/src/storage/device/spdk/hardware_tests/cell/binding.rs`; the
`cell/` files below stand in that directory): at the workload's population
in its input check, and at the plan sized from the run's tape behind the
bind. On the tracked workload of the kind `ebs`,
`verification/measurement/targets/workload-ebs.json`, the sized plan of each
seed charges every record that the command lays for a run that names no
shape file above what the check admits of the budget. Such a run bound its
device, made its tape and ended there.

What lands:

- **The input check reads the sized plan of such a run itself.** For a
  workload of the kind `ebs` with no shape file named, under the cell's own
  owner, `checked_over` of `cell/measure.rs` has the pinned tools print the
  tape of the run's seed as the run has them print it behind the bind
  (`sized_keys`). `taped_ahead` of `cell/tools.rs` holds the tool's output
  in a memory file, since the input check ends ahead of the state
  directory's creation. The check sizes the plan from that tape and refuses
  a record whose attach it turns away there, as an input the command cannot
  take (`sized_checked` of `cell/shape.rs`). Its line states the charge at
  the sized plan, the charge at the population and the bytes that the check
  admits. The check behind the bind stays as it is.
- **A tape that does not stand sizes nothing.** Where the tools' image is
  refused, the tool ends above 0, its tape is of another workload, kind or
  seed, or the run's limit passes, the input check reads the population
  alone, as before, and the run meets the same refusal behind the bind.
- **The record of no stated rate holds a receive buffer for each fill in
  flight and one more** where the host's plan states fewer
  (`Record::receiving`). The attach asks that many, and a `baseline` run
  with no shape file and no rates was turned away for the one buffer,
  whatever its charge.
- A named shape file is laid as it states and read at the population alone
  in the input check, as before. The input check of every other kind is as
  it was.

Reason: a run that the second check ends has bound a device for nothing,
and its refusal came with no word of what the population charged. The input
check now gives the same answer ahead of the bind, with both charges.

**The cut was weighed and not taken.** The measurement lead first ruled
that the record gives way by its command table: the table lowered to the
largest count that the check admits, with the workload's keys and the
budget's share kept. It was built and is not landed, for two reasons. A run
under a cut record is not under the product's own record: its
`shape_selected` reads false and the two objects of its attach differ, so
no bar counts as met by it. And the table alone cannot be lowered for a
record of stated rates, whose storage poll sends bursts of the table's
depth, which the attach refuses above the table.

So every record that the command lays for the tracked `ebs` workload is
turned away at its sized plan today, by name and ahead of the bind, and the
kind has no measure of record until its attach budget is ruled. The keys
stay, since fewer keys would be an easier run under the same target. The
share stays, since the check's hundredth is the margin of the product's own
number.

The case
`the_ebs_workload_s_warm_charge_of_each_record_the_measure_lays_is_answered_at_the_population_and_at_each_seed_s_sized_plan`
of `cell/shape_tests.rs` states the check's answer for each record that the
command lays, at the population and at the sized plan of each of the
workload's seeds. It takes the budget from `attach_budget` and states no
charge by hand, so a change of the budget, or of what the product charges,
that turns an answer fails it.

This adds to the entries of 2026-12-28 in `docs/DECISIONS.md` on the
measure with no shape record, and to the entry of 2026-12-26 on the input
check's charge: the margin that entry places in `dry_checked` stands in
`weighed_under` of `cell/shape.rs`, which `dry_checked` and `sized_checked`
both read, and for the kind `ebs` the sized plan is read ahead of the bind
as well as behind it. It replaces no decision.
