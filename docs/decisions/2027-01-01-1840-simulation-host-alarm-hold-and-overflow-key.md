# 2027-01-01. A simulation host's alarm is an alert of its own, a full backlog ends a hold with no report, and the key `other` belongs to its build

Three rules of `sim-host` change, each described in
[Simulation hosts](../agents/sim-hosts.md).

**An alarm opens an alert beside its host's state.** The watch kept an alert as
a host state and an instance, so a root's alarm stored no event where the host
was unhealthy before for another cause. A row in an alerted state whose reasons
name the alarm now opens the alert `alarm` as well. Rejected: to compare the
whole list of reasons. It holds error texts and a share that change from record
to record, and each change would store an event. So a further critical reason
that joins a standing one still opens none.

**A `confirm` that reports the full backlog alone ends the hold of a `confirm`
that had no report.** A held root stayed held until a `confirm` exited 0, and
while the backlog is full a `confirm` whose dispatch comes to the look at it
does not, so one passing hold stopped a host until a person disposed findings.
`confirm` prints its report behind its dispatch, also where the dispatch is
held. So the cause of a hold with no report lies ahead of the dispatch, and a
later report of any kind has passed it. The runner marks such a hold by the
opening words of its reason. A hold that a dispatch reported stays. Its cause
can lie behind the look at the backlog, as the room for artifacts and the start
of an attempt do, and a report that stops at the backlog has not asked for it
again. A hold that an earlier runner recorded bears no mark and stays as well,
since nothing tells its kind. Rejected: to end every hold at such a report. A
root that is held for the recorder's room would then sweep with that room still
gone, until a later dispatch came as far as its check. What is given up: a hold
that a dispatch reported ahead of its look at the backlog has passed by then and
stays all the same, until a dispatch settles.

**The key `other` is an identity of its build.** It counts the suspects past a
profile's key table and names none of them, as a key that carries a class alone
names none, and the watch gave it one failure record for all builds. Each build
that lists it under a profile now gets one. The ids of all other keys stand.

The cases, in `crates/sim-host/src/watch/decide_tests.rs` and
`crates/sim-host/tests/host/cases.rs`:
`an_alarm_on_a_host_that_is_already_unhealthy_reaches_an_event`,
`a_hold_that_ended_at_a_full_backlog_lets_the_sweep_continue` and
`each_build_that_lists_suspects_past_its_key_table_is_recorded`.
