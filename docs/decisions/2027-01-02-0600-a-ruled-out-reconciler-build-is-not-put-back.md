# 2027-01-02. A failed install of the reconciler puts back no build that was ruled out

An install of a reconciler executable that fails behind its rename puts
the file it replaced back, unless somebody had ruled that file's build
out. Over a ruled-out build the status reader entry of step 11 of
`docs/runbooks/failover/RB-activation.md` puts nothing back: the new file
stays at the path that the unit starts, the replaced file stays under its
kept name, and nobody starts the unit until `{escalation_owner}` has
decided which file stands at the path. So that entry holds the start as
well as the install. Its record says ahead of the rename whether the
replaced build was ruled out, and by what.

The rule holds in the two places where a put-back stood:

- Behind the rename, where the install itself fails or was cut. The entry
  keeps both names, and records the ruling and what stands at each name.
  It then reads which file the unit's process runs, since the unit can
  have started itself behind the rename, and records what it read. It
  stops nothing and starts nothing, and hands the unit over with the word
  that a boot and an automatic restart start the file at the path.
  Whoever finds an entry that was cut there does the same.
- Behind a restart whose new run ended ahead of its `status_schema=`
  line. The entry records the run's exit status, the ruling and that a
  start is owed. It then stops the unit, so that no automatic restart
  waits, keeps both names and hands the unit over.

This narrows one clause of the entry of 2026-12-24 under "Failover
rollout" of [Decisions](../DECISIONS.md) that opens "The evaluator's
reader for a status schema is checked ahead of each install of a
reconciler executable": "where the new run of an upgrade or a rollback
ends ahead of its `status_schema=` line, the entry returns from its kept
name the file it replaced, which the zone's running invocation ran
immediately ahead of the install as the entry's running-file record
shows, and starts the unit under its lock and its holds". The clause now
holds for a replaced build that nobody ruled out. It states the second
place alone; the put-back of the first place stood in the runbook.

The rest of that entry stands. For every other replaced build the
put-back is made as before, completes the failed entry and takes no
reader check. The reader check stands ahead of each install and holds the
install and no start: where it fails, nothing was replaced yet, and a
start of the file at the path stays free.

Reason: a boot starts the file of an enabled unit, and the unit restarts
itself behind each exit but 2, 3, 4 and 126, also where no person started
anything. So behind a put-back alone, with no start by a person, a boot
or the unit's own restart can run again the build that somebody ruled
out.

What it costs: the zone can stand with no reconciler until
`{escalation_owner}` has decided. The entry of 2026-12-24 avoided that
state by its put-back, and this decision accepts it for a ruled-out build
alone. In that one case the older clause promised a running reconciler
and this one does not. The file that stays at the path is the one whose
install or run failed, and a boot starts it.

On this tree it takes nothing from a user of the cache. An owner whose
attach entry is live serves without the reconciler, and the reconciler
takes no step of a takeover, so a stopped one changes no ownership
(`docs/runbooks/failover/RB-control-plane.md`, "What the code does").
Under a service whose loop fences a lost owner, a stopped one delays each
takeover whose marks do not stand yet: the shards of the lost host stay
unserved, and their clients read the origin, until a later run has fenced
that owner or the owner serves again. No promise of
`docs/durability-guarantees.md` rests on the put-back.

Rejected: a put-back with the unit stopped behind it. The stop holds
until the next boot, which then starts the ruled-out build.
