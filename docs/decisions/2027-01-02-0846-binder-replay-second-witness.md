# 2027-01-02. The binder's replay takes a second witness beside its campaign, and the second is none for one history

The record `binder-trace-correspondence` of `verification/obligations.json`
says of one trace, the 225-action campaign, that it runs every action of
`quint/binder.qnt` and reaches every outcome but a refused guard. The model
has 34 actions and 17 outcomes. The campaign runs 31 of the actions and
reaches 13 of the outcomes: it takes no `republish`, no `reboot` and no
`depart`, and so reaches no `clear-refused`, no `earlier-cleared` and no
`left-passed`. The record's clause is not kept, and the record says so behind
the clause.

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
states and each count that names them. The missing actions need a host that
boots again and a function that leaves its address, which the replay's
supervisor does on the fixture tree, and a schedule of their own shows them
in 62 actions.

**What the second witness does not show.** Each trace replays on a fixture
tree of its own, with binder processes of its own. The union of what two
histories ran is no history: no run of the replay takes a bind, a kill, a
reboot, a bind over the earlier record, a departure and a release in one
sequence from the campaign's states. A fault that needs a state of the
campaign ahead of a reboot, or the other way round, passes both traces. The
record therefore names `boot_change` as another trace on another tree, and
no sentence of the record or of the model's guide says that the two keep the
clause together.

**Who takes each action.** A binder's process takes each action but
`reboot`, `depart` and `crash`. The supervisor does those three: a reboot
and a departure as changes of the fixture tree, which are no physical
reboot and no hot removal, and a crash as a `SIGKILL` of the binder's child.

**What would keep the clause.** One campaign, a single history over one
tree, that runs all 34 actions. It is not built here.

Reason: a record that credits one history must not be read as kept by two.
The second trace is worth its 62 actions for the steps that no trace ran
before, and the record has to say at the clause what stands and what does
not.
