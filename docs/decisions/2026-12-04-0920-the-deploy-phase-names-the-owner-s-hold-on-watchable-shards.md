The deploy phase names the owner's hold on the gate's view for the shards on
which the gate can watch an action on the tick (`Gate::watchable`: an
unreleased action, or a restart that holds basic evidence without full
evidence), through `name_owner_holds` of `zone_loop::deploy`, and every other
shard carries the survey's blocker while the gate's rows stay within the
share that the entry in
`docs/decisions/2026-12-04-1530-the-gate-s-view-reads-the-owner-s-hold-in-its-own-pass-above-a-share-of-its-shards.md`
sets. The view read `plan::owner_hold` for every
shard of the directory on every tick of an open deploy phase, the cost the
entry of 2026-12-03 22:00 names in its last sentence, which this entry
corrects. Reason: the gate reads the three labels of an owner's hold on the
shard of a watched action alone, and the survey names a correlated hold only
beside the state the gate reads by itself, so the narrower reading gives the
gate the same answers at a cost that follows the gate's actions and not the
zone's shards: a phase whose gate holds no action calls no reading. The step
stands out of line and behind one test, since a walk of the shards inside
`ZoneLoop::gate_view` moved the compiler's code for the loop's actuation
also where it read nothing. Two options were set aside. A list that also
holds the shard of each queued `Handoff` reads a shard whose `Protected` row
already names the owner's hold, since the gate admits a handoff only under a
fresh report of the owner, so the clause could fail no run. The gate reading
the hold itself, through a field of its fact, adds a read to each gate tick,
as that entry states. The zone-loop tests' tick helpers hold the equal
answers on every tick they drive (`ZoneLoop::gate_answers`).
