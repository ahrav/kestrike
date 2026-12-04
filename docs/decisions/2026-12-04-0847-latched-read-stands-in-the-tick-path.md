`Latched::read` of `failover/rollout/gate.rs`, which
grades a transfer and sets its two kept readings, carries no `#[cold]`, so
the compiler places it in `Gate::tick`'s path. The other form kept it cold,
in a function outside that path. Reason: a transfer's own ticks are a path
the product runs, and the cold form costs each of them a far call, where the
inline form keeps the reading in the tick's own code. The inline form in
turn changes how the compiler lays out `Gate::tick` for a wave's ticks,
which grade restarts and run none of the reading. The tick that releases a
transfer does more work than before the release rule of
`docs/decisions/2026-12-04-0520-the-deploy-gate-may-leave-a-completed-transfer-unreleased.md`:
it reads the lineage fact beside the owner's exit, which is the rule's own
work. Pull request #2961 records the measures of both forms, with their
command, host and commits.
