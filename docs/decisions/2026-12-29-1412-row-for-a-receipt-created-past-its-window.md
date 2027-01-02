# 2026-12-29. The alarm catalog holds the row `replacement-created-past-window`, a ticket on the route `recovery`

The alarm catalog holds the row `replacement-created-past-window`
(`crates/kestrike/src/failover/report/alarms.json`): a ticket
on the route `recovery` once a zone's status counts a created
replacement receipt (`zones.receipts.created`) on 94 evaluated
statuses in a row, with the guard `zones.flags.store`, the three
hold guards `zones.flags.warm-up`, `zones.flags.zone-host` and
`zones.flags.operator`, and the basis `assumed` for the window; its
runbook is `docs/runbooks/failover/RB-correlated-hold.md`, whose step
W1 reads the count again in a later document and writes nothing.

Reason: at the default bound of one replacement in flight, a created
receipt of a shard of shared reach whose loss the listing took back
holds the zone's one `replacements_inflight_max` unit while it stands
(REPLACE in `crates/kestrike/src/failover/zone_loop/plan.rs`), so
the receipt waits, and a later isolated loss on another shard reads
`Replacing` at `Open` with no step. That is the history the loop
case shows, and the claim goes no further: a created receipt holds
no unit where its listing refuses its layout or its exit is parked,
and a held one holds none. In the tested schedules one run of the
loop ends that state by itself: the eligible, shard-owned replacement
withdraws over an active volume that reads available once the loss
stage has stood `ZoneBounds::fence_us` (`ZoneLoop::withdraws` in
`crates/kestrike/src/failover/zone_loop/replace.rs`). In a loop
that started anew the process-local stage interval restarts, not the
stored attempt or the monitor's series, so a receipt can outlast a
loop that starts anew inside that bound, and the row is that case's
signal. The window is the ticks that the stage's bound holds at the
default times, 90, plus the loss run's count, 2, plus one tick for
the clock's two readings, plus one additional tick of assumed margin:
the loop case holds two clean schedules that start at the loop's
own create of the volume, with its ticks on time and a withdrawing
actuation that succeeds: 90 statuses count the receipt, or 92 where
the active volume's healthy readings break on the tick of the bound,
and the window stands above both; it is no bound on another start
or schedule. A firing is no diagnosis of a restart and no promise
that the zone is silent otherwise: a run whose healthy readings
break again, whose withdrawing actuation fails and is delayed, or
that follows another shard's receipt can raise the ticket ahead of
its own withdrawal. The ticket's window of 90 statuses rested on
the attach's stuck time of 900 s, which is the bound at which the
tested schedules withdraw, so that window fires on the loop case's
clean schedule; 94 is an assumption. The basis stays `assumed`,
since the catalog's validator admits `derived` only for a window
of one report; the window is fixed in this catalog, and the row
fires at 94 whatever the zone's times are. The status counts a held
receipt under `held` alone, so the row reads no held receipt, and the
issued count keeps its standing row `replacement-issued`. Nor does
the row catch a receipt whose shard the directory no longer lists:
the status counts the receipts of the shards it lists, so that shard
adds none to the count. The row holds a status under the warm-up hold,
the zone host hold or the operator hold, which pauses this row and
does not stop every write of a receipt: under the warm-up hold the
plan takes no step, the entry of 2026-12-28 on a due hold and step
4 of the runbook say which writes come under the zone host hold
and the operator hold, and a status under any of the three neither
advances the row's run nor ends it. Its runbook is `RB-correlated-hold`
because that runbook holds the operator's procedure for a replacement
receipt: its step 5 escalates a row that stays at `Created` past the
replacement wait, and its step 4 is the one release of a held receipt,
a step of two persons, so step W1 reads the count and collects the
replies for each listed shard's receipt and shard record, and no
identity of the firing's receipt, under that runbook's authority
and escalation. On this tree no production path creates a receipt or
withdraws an attempt: the loop's actuation is behind `StandbyGate`,
and the reconciler service runs the survey alone. The cases:
`a_loop_rebuilt_inside_the_loss_stage_s_bound_fires_replacement_created_past_window_and_one_run_withdraws_the_attempt`
in `crates/kestrike/src/failover/zone_loop_tests/replace.rs`, which
takes the window from the row and holds it above the stage's ticks, the
loss run and one tick together; the catalog's control and clean twin in
`crates/kestrike/src/failover/report/alarm_tests/controls.rs`
with the three hold twins;
`each_record_fed_status_row_holds_an_inconclusive_tick`, which
holds a store-incomplete clean tick inside a run to the run's count
and a clean tick under each hold flag to neither the run nor the
firing; the reconciler guide's table line and notes row of the row
(`crates/kestrike/src/failover/report/status_rows.json`); and the
fleet's list of rows that no judged scenario expects, which gains
the row.
