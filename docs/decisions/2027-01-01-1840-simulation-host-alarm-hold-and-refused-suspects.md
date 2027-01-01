# 2027-01-01. A simulation host's alarm is an alert of its own, a full backlog ends an earlier hold, and a refused suspect is counted

Four rules of `sim-host` change, each described in
[Simulation hosts](../agents/sim-hosts.md).

**An alarm opens an alert beside its host's state.** The watch kept an alert as
a host state and an instance, so a root's alarm stored no event where the host
was unhealthy before for another cause. A row in an alerted state whose reasons
name the alarm now opens the alert `alarm` as well. Rejected: to compare the
whole list of reasons. It holds error texts and a share that change from record
to record, and each change would store an event. So a further critical reason
that joins a standing one still opens none.

**A `confirm` that reports the full backlog alone ends a hold.** A held root
stayed held until a `confirm` exited 0, and none does while the backlog is
full, so one passing hold stopped a host until a person disposed findings. The
dispatch asks for room in the backlog behind its probe, its custody and its
limits, and any other refusal makes the report another one, so that report has
passed those steps. A `failed` exit still keeps the hold. What is given up: a
hold at the start of an attempt is not seen again until the first `confirm`
with room.

**A suspect that `confirm` refuses is counted as refused.** Its line counted as
confirmed although no job ran it. The count stands in the file `refused` beside
the root's upload copies and not in `state.json`: an earlier binary refuses a
`state.json` that holds a member it does not know, so a member there would
stop a host that goes back to that binary. It raises no flag, and the conditions
under which a root is deleted stand.

**The key `other` is an identity of its build.** It counts the suspects past a
profile's key table and names none of them, as a key that carries a class alone
names none, and the watch gave it one failure record for all builds. Each build
that lists it under a profile now gets one. The ids of all other keys stand.

The cases, in `crates/sim-host/src/watch/decide_tests.rs` and
`crates/sim-host/tests/host/cases.rs`:
`an_alarm_on_a_host_that_is_already_unhealthy_reaches_an_event`,
`a_hold_that_ended_at_a_full_backlog_lets_the_sweep_continue`,
`a_suspect_that_confirm_refuses_is_told_apart_from_a_confirmed_one` and
`each_build_that_lists_suspects_past_its_key_table_is_recorded`.
