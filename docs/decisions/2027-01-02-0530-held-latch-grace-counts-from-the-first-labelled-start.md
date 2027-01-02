# 2027-01-02. The restart grace of a held-restart latch counts from the first `Starting` status labelled `held`, and a notice starts a count of its own

This corrects one clause of an entry of [the decision record](../DECISIONS.md)
and leaves the entry in place: the entry of 2026-12-27 that opens "The
held-restart latch stands through a later incarnation's `Starting` status only
where that status carries the exit label `held`". Every sentence of that entry
that is not named here stands.

**The clause.** The entry says that the latch stands "for the restart grace
behind the first such status the agent takes or behind an earlier notice of a
child whose statuses its caller does not read", and that the latch ends "one
restart grace behind the first evidence of a later incarnation that the agent
took since the latch was set, which is a `Starting` status labelled `held` or,
from the supervisor's shell alone, the notice that a child's frame was refused
for its link version (`Inputs::unread`)". Its opening also says that "a later
`Starting` status labelled `held` renews no count".

**What holds in its place.** The restart grace counts from the first
`Starting` status labelled `held` of a later incarnation that the agent takes;
where it takes none within one grace of a notice, that notice's own count ends
the latch; and a notice starts a count only while none runs on the latch.
HELD-RESTART-LATCH in `crates/kestrike/src/host/agent.rs` states the rule
whole, with what ends a count, and `Agent::carry`, `Agent::succeeded` and
`Agent::expire` there keep it.

**The one order in which both counts could run.** A notice ahead of such a
status: the notice's count starts first, and it is the one that is dropped.
The status ends it and starts the restart grace, and the entry stands for the
restart grace behind the status. In the other order the status starts the
grace, and a notice behind it starts nothing. So the opening's sentence of the
entry of 2026-12-27 holds of the restart grace, which the first such status
starts and no later one renews; a notice's count is no count that such a
status renews, since the status ends it. A count ends its latch on the agent's
first turn more than the grace behind the time it runs from, and not at that
grace itself, as
[the decision of 2026-12-31](2026-12-31-2244-latches-and-short-starts-in-a-report.md)
states of the latch's end.

The history that shows the difference: a latched entry, a notice 2 s behind
the latch, such a status 30 s behind the latch, and the restart grace of 60 s.
The reports carry the entry through 90 s behind the latch. Under the clause as
the entry states it they carry it through 62 s.

**What stays as it was.** An agent that is given no notice does what it did.
A child whose statuses are never read leaves its predecessor's entry for one
restart grace behind the first notice and no longer. The supervisor's shell is
the one caller that gives a notice, in a test build and under the lab cfg
alone, so no default build changes.

Reason: the runbooks of the held restart date the grace from the first
`Starting` status labelled `held` that the agent takes behind the latched
status, and an operator who waits one grace behind that status for the entry
to leave takes a wrong answer where a notice came first: the entry then leaves
sooner than the runbook says. The notice exists so that a child whose statuses
are never read cannot keep its predecessor's entry in the reports without end.
A count of its own does that, and it takes nothing from the older sentence.

The cases:
`a_starting_status_labelled_held_behind_a_notice_starts_the_restart_grace_of_the_latch_once`
of `crates/kestrike/src/host/agent_tests.rs` gives an agent six histories of
notices and labelled statuses at set times, and
`a_held_entry_stands_for_the_restart_grace_from_the_first_evidence_of_a_later_child`
of `crates/kestrike/src/bind/supervise/tests.rs` holds the same history through
a sealer's reports.
`a_readable_start_labelled_held_behind_a_refused_frame_takes_the_grace_over_from_the_notice_s_count`
of that file runs the order of a notice and a later labelled status through a
supervisor and its stub children, under a grace the case sets, and
`each_end_of_a_latch_ends_its_counts_with_it_and_a_second_volume_s_count_runs_on`
of `crates/kestrike/src/host/agent_tests.rs` gives an agent each way in which
a latch ends, behind a notice and behind a labelled status, with a second
volume's count beside it. `RB-blocker.md`, `RB-hold-device.md` and
`RB-unknown-write.md` state the grace by the first labelled status again, and
the rule in one sentence behind that, with its place.

Limits: the statuses of the two cases named first and of the last are the
cases' own, and no process runs in them. A case does give a notice to an agent
with a sync: the agent of the first case is given its sync in its first turn,
`a_sync_that_ends_a_latch_ends_the_count_of_a_notice_with_it` of
`crates/kestrike/src/host/agent_tests.rs` gives a sync that supports the latch
no longer while a notice's count runs, then a final held status that latches
anew, and reads that latch standing one restart grace and one microsecond
behind the notice, and the last case gives such a sync in the notice's own
turn. No case runs a count across the end of a supervisor or of a host: an
agent that starts holds no latch and no count.
