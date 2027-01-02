# 2027-01-02. The sweep cases of the raw-disk tool that assert nothing of the command's limit state an hour

Six cases of
`crates/kestrike-tools/src/tools/measure_raw/disk/command_tests.rs` run a
sweep against the stand-in for fio and state `--limit-s` through the
constant `SWEEP_LIMIT_S`, 3,600 seconds, where each stated 600:

- `a_sweep_climbs_every_load_and_size_to_its_plateau_in_the_condition_it_made`
- `an_unsettled_climb_names_what_ran_out_and_the_sweep_goes_on_to_exit_1`
- `one_unsettled_climb_leaves_the_others_their_ceilings_and_exits_1` and
  `a_climb_at_or_behind_a_change_of_the_queue_map_holds_no_ceiling`, both
  through `swept_with_one_rising_climb`
- `a_preconditioned_sweep_passes_over_the_drive_twice_and_once_alone`
- `a_doubling_that_adds_no_device_queue_ends_no_climb`

`COMMON` stays at 600 seconds, and every other case keeps the limit it
states. No assertion of any case changed.

Reason: the command ends at its limit by the host's clock, counted from the
command's start, and each start of fio spends some of it. These sweeps start
the stand-in dozens of times, and well over a hundred times where a sweep
runs to its end, so on a slow host 600 seconds can end a sweep whose case
holds something else. None of the six asserts anything of the limit. Each
asserts what the sweep found and did: the climbs with their bounds, ceilings
and rungs, the condition's steps, the words and the order of the starts, the
exit, and a refusal that is no sentence of the limit (`27 climbs read
unsettled and hold no ceiling`, `1 climbs read unsettled and hold no
ceiling`, `gave the processors other queues`). None names `--limit-s`, a
sentence the tool writes at its limit, or a time the case measured. So each
case holds at an hour what it held at ten minutes.

What stays open: a case whose assertions read a limit or a measured time
keeps its figures, and on a slow host such a case can still fail a correct
tool.
