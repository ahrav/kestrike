# 2027-01-02. The binder's replay takes a second witness beside its campaign, and the second is none for one history

The record `binder-trace-correspondence` of `verification/obligations.json`
says of one trace, the 225-action campaign, that it runs every action of
`quint/binder.qnt` and reaches every outcome but a refused guard. The model
has 34 actions and 17 outcomes. The campaign runs 31 of the actions and
reaches 13 of the outcomes: it takes no `republish`, no `reboot` and no
`depart`, and so reaches no `clear-refused`, no `earlier-cleared` and no
`left-passed`. The record's clause is not kept.

**The decision.** The replay gains a second witness for those actions and
outcomes, the trace `boot_change` of 62 actions, and the campaign's bytes
stay as they are. `bind::replay_tests::committed_traces_replay` holds the
campaign to its own 31 actions and 13 outcomes and requires the three
actions and the three outcomes of `boot_change`.

**Why a second trace and not a longer campaign.** The campaign is the run
that the Quint case `binder-campaign` checks the model's five properties
along, and the record `binder-two-owner-record-authority-model` states of it
that it takes no reboot, no departure and no bind over an earlier record. A
campaign that took them would change that case's run, the fixture's 225
actions and 226 states and each count that names them. The missing actions
need a host that boots again and a function that leaves its address, which
the replay's supervisor does on the fixture tree, and a schedule of their
own shows them in 62 actions.

**What the second witness does not show.** Each trace replays on a fixture
tree of its own, with binder processes of its own. The union of what two
histories ran is no history: no run of the replay takes a bind, a kill, a
reboot, a bind over the earlier record, a departure and a release in one
sequence from the campaign's states. A fault that needs a state of the
campaign ahead of a reboot, or the other way round, passes both traces.

**The records.** `binder-trace-correspondence` keeps each byte it had, and
so does each other record that stood before. The trace `boot_change` has a
record of its own, `binder-boot-change-trace-correspondence`, whose
invariant says what its cases assert in the one run of the 62 actions. Two
clauses of the older record are kept by no run, and each is an open row of
`verification/intake/`: the clause on one campaign that runs every action,
and the clause on the child that takes each action.

**Who takes each action.** A binder's process takes each action but
`reboot`, `depart` and `crash`. The supervisor does those three: a reboot
and a departure as changes of the fixture tree, which are no physical
reboot and no hot removal, and a crash as a `SIGKILL` of the binder's child.

**What would keep the two clauses.** The first: one history over one tree
that takes all 34 actions, reaches each outcome but a refused guard and
confirms the six kills in the states that the record names, with the
controller on its kernel driver, driverless and on `vfio-pci`. The second: a
run in which the binder's child takes each recorded action as its own next
step. Neither is built here.

**The two older traces.** The replay asks of the campaign and of the
seven-action prefix what it asked before the third trace came. Their
releases run the public `Binder::release`, their kills take a child stopped
after a step and no other, and the replay reads the ENI's neighbour entries
as the fixture made them. The three things that the third trace needs, the
typed result of `Binder::release_kept`, a kill at a stop that the supervisor
read ahead and the neighbour entries of a newly laid ENI, stand for a trace
that takes a `reboot` or a `depart` and for no other.

**The recorded rows.** `docs/DECISIONS.md` holds, under 2026-12-08: "A Quint
family's Rust declarations are held to rows recorded from the Python runner
before it left `main`". The runner declared two traces and 232 actions for
the binder's replay, and the family declares three and 294. This change
does not write the runner's rows anew for the third trace:
`binder_cli_recorded.json` keeps each row as the runner gave it, its case
plays each, and it asks by its words for the refusal that today's
declaration gives the runner's log of two traces. The seven rows of three
traces stand in `binder_cli_three_traces.json` as this project's own
expectation and as no record of the runner.

Reason: a record that credits one history must not be read as kept by two.
The second trace is worth its 62 actions for the steps that no trace ran
before, and a clause that no run keeps has to stand open where the credit
is read.
