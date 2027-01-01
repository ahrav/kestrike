# 2027-01-01. The host agent marks a takeover that it first reads behind a later start's bump

At the accepted sync that newly gives this host a role, the host agent
(`Agent::sync` in `crates/kestrike/src/host/agent.rs`) marks the role where it
holds a nomination it sent for the shard at a lower attempt of the record's
generation, and where it took no status of a served tenure of that shard and
volume, in that generation, above that attempt. The mark keeps the role out of
the hold, silence and unreported checks of the host's health bit until a status
of a served tenure of it arrives, an accepted sync names another owner or
another active volume, or holds no record of the shard, or the agent restarts.
For each volume, shard and generation the agent keeps the highest tenure of the
statuses of a served tenure that it took. It drops those of a volume where its
caller says that the volume's store was erased. Before, it marked a role only
where the record stood exactly one attempt above the nomination.

Reason: the takeover's write raises the attempt by one, and so does each later
start that commits its bump. Where a bump came ahead of the agent's first read
of the takeover, the record stood two attempts above the nomination or more,
the role took no mark, the host's bit could turn at its next hold, and a named
standby could take the shard a second time. A mark at every attempt above the
nomination would keep the shard on a host that served since its takeover and
then failed anew, so the rule reads the serving statuses that the agent took.

The agent reads the synced record and the serving statuses that it took, and
no result of a write. The rule has these limits:

- a third host's round trip between two syncs;
- a planned transfer behind a nomination that this host had sent, with a bump on either side of it. Where the owner's bump came first, the loop reads the change as no takeover, and it still counts the move;
- a serving status that never reached the agent;
- a fence of the owner that this host had nominated, behind a bump of that owner, with no accepted sync between the sent nomination and the gain: this host's waiting standby can then take the shard at the fence's mark with no nomination for that attempt, and the older nomination marks the role;
- the agent's memory of a sent nomination, which ends with the agent and at the first accepted sync that does not list this host as standby at that target, a sync with no record of the shard among them: a role gained behind that carries no mark;
- another role of the host that carries no mark, and a fence that comes by another road;
- the gap between two accepted syncs, which is no bound in seconds.

In the first four the role is marked where the gain and the nomination hold
and the agent took no such serving status.

The evidence is a simulation result on fixtures: the cases of
`crates/kestrike/src/host/agent_health_tests.rs` hand the agent records and
statuses built in the test, and the case of
`crates/kestrike/src/failover/zone_loop_tests/walk.rs` runs the agents beside
the zone loop over the test's store. No caller outside tests hands the agent a
sync, so nothing is claimed of a deployment.

This replaces no decision. The entry of 2026-12-27 in
[Decisions](../DECISIONS.md) that opens "One fault of a shard makes one
automatic move" stands as written, and its sentence on the mark is met: a
volume that the host took over at its own nomination carries the mark also
where the agent first reads the record behind a later start's bump. The mark
keeps this one role out of its host's bit. It covers neither another role of
the host nor a fence that comes by another road.
