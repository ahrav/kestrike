# 2027-01-01. A simulation host's alarm is an alert of its own, a full backlog ends an earlier hold, and the key `other` belongs to its build

Three rules of `sim-host` change, each described in
[Simulation hosts](../agents/sim-hosts.md).

**An alarm opens an alert beside its host's state.** The watch kept an alert as
a host state and an instance, so a root's alarm stored no event where the host
was unhealthy before for another cause. A row in an alerted state whose reasons
name the alarm now opens the alert `alarm` as well. Rejected: to compare the
whole list of reasons. It holds error texts and a share that change from record
to record, and each change would store an event. So a further critical reason
that joins a standing one still opens none.

**A `confirm` that reports the full backlog alone ends a hold.** A held root
stayed held until a `confirm` exited 0, and while the backlog is full a
`confirm` whose dispatch comes to the look at it does not, so one passing hold
stopped a host until a person disposed findings. The dispatch asks for room in
the backlog behind its probe, its reconciliation and its first look at the
limits, and any other refusal of the dispatch makes the report another one. So
a `confirm` whose dispatch comes to the full backlog's look and reports that
alone has passed those steps. A `failed` exit still keeps the hold.

A hold for the room under `artifact_bytes` or `artifact_inodes` is another
matter: the dispatch asks for that room behind the backlog, so a report of the
backlog alone says nothing of it. Such a hold stays, with its reason, until a
`confirm` exits 0 or holds for the room again. The host knows it by the text of
the refusal, which every build since the first has printed, and not by an order
of its own: a host sweeps builds of earlier days, whose `confirm` no change here
reaches. Rejected for that cause: to have `confirm` ask for the room ahead of
the backlog. What is given up: with the room spent and the backlog full, one
passing hold of this kind stops the root until a finding is disposed of; and a
hold for the start of an attempt, which the dispatch tries last, still leaves
the record by a full backlog, and only a later dispatch that reaches the start
reports it again.

**The key `other` is an identity of its build.** It counts the suspects past a
profile's key table and names none of them, as a key that carries a class alone
names none, and the watch gave it one failure record for all builds. Each build
that lists it under a profile now gets one. The ids of all other keys stand.

The cases, in `crates/sim-host/src/watch/decide_tests.rs` and
`crates/sim-host/tests/host/cases.rs`:
`an_alarm_on_a_host_that_is_already_unhealthy_reaches_an_event`,
`a_hold_that_ended_at_a_full_backlog_lets_the_sweep_continue` and
`each_build_that_lists_suspects_past_its_key_table_is_recorded`.
