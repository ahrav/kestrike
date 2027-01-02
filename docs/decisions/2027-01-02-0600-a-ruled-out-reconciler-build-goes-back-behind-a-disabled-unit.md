# 2027-01-02. A reconciler build that was ruled out goes back to its path only behind a unit that is stopped and disabled

An install of a reconciler executable that fails behind its rename puts
the file it replaced back. Where somebody had ruled that file's build
out, the status reader entry of step 11 of
`docs/runbooks/failover/RB-activation.md` puts it back only where nothing
can start it, and it shows that by the hold that the runbooks already
have: it makes the Action of step R1 of
`docs/runbooks/failover/RB-store-degraded.md` on that one unit, under a
`<run>` word that opens with `out:`. Where the unit is not shown disabled
and stopped, nothing is put back: the new file stays at the path that the
unit starts, and the replaced file stays under its kept name. In both
ends the hold keeps every start that a runbook or a guide gives from the
unit until the file that `{escalation_owner}` chose is read back at the
path. So the entry itself gates an install and holds no start. Its record
says ahead of the rename whether the replaced build was ruled out, and by
what.

The rule holds in the two places where a put-back stands: behind the
rename of an install that failed or was cut, and behind a restart whose
new run ended ahead of its `status_schema=` line. Step 11 states the
order once, as its stopped put-back, and both places refer to it:

1. The record holds that the build was ruled out and, behind a restart,
   how the new run ended and what may be recorded of its line.
2. Step R1's Action: the `hold` line with the unit's two words, the
   disable and its sync, the reads of the other start paths, the stop and
   the `held` line. A unit that still runs is stopped only where a planned
   restart would not wait.
3. Behind the `held` line, and where no other start path and no waiting
   job was read, the file is put back, synced and read back.
4. The unit goes to `{escalation_owner}`. Behind a written `hold` line the
   entry then releases the unit's lock: the hold by itself bars each
   start that a runbook or a guide gives, and a store restore that comes
   meanwhile has to take the lock and write its own line. Where no `hold`
   line was written, the lock alone bars such a start, so the entry keeps
   it.
5. Behind the decision, whoever puts the chosen file at the path takes a
   released lock again first, and reads the holds and what was installed
   meanwhile. The file is synced and read back. Only then does the entry
   return the unit to the boot setting that the `hold` line carries, by
   the acts of step R1's Rollback, and write its `end` line. Beside a
   hold of another run it returns nothing: the rollback that ends the last
   hold does.
6. The entry makes no start. Step 3 of
   `docs/runbooks/failover/RB-control-plane.md` makes the one that is
   owed, by how the last run ended and what the table shows.

Each start, restart and enable of this unit that a runbook or the guide
gives reads the unit's holds under the unit's lock and goes no further
where one stands, and this hold is one of them. Read for this decision:

- step 3 of `docs/runbooks/failover/RB-control-plane.md`: each start of a
  stopped unit, the enable that goes with one, and the restart of a
  running unit;
- step 3 of `docs/runbooks/failover/RB-census.md`: the restart behind a
  raised cap, the start behind an exit 2 and the restart of the undo;
- the Rollback of step R1 of `docs/runbooks/failover/RB-store-degraded.md`,
  which enables and starts nothing beside a hold of another run, and with
  it the way back of a zone taken out of service;
- steps 4 and 11 of `docs/runbooks/failover/RB-activation.md`: the start
  behind a changed bound, the restart behind an install and the start
  behind a put-back;
- `docs/agents/reconciler.md`: the first enable, the restart of an
  upgrade, the second block of an upgrade and of a way back with each
  start behind a cut, and the enable of a takeover;
- "Editing the directory file" of `docs/runbooks/failover/README.md`: the
  start behind a first file with a wrong value.

Three of them named no read of the holds in their own words ahead of this
change and do now: the start behind a changed bound, the restart of an
upgrade in the guide, and that start in the README.

This supersedes one clause of the entry of 2026-12-24 under "Failover
rollout" of [Decisions](../DECISIONS.md) that opens "The evaluator's
reader for a status schema is checked ahead of each install of a
reconciler executable", for a replaced build that was ruled out and for
no other: "where the new run of an upgrade or a rollback ends ahead of
its `status_schema=` line, the entry returns from its kept name the file
it replaced, which the zone's running invocation ran immediately ahead of
the install as the entry's running-file record shows, and starts the unit
under its lock and its holds". For a replaced build that nobody ruled
out the clause holds as it stands, the start included. It states the
second place alone; the put-back of the first place stood in the runbook.

Two histories show that the clause cannot hold for a ruled-out build. In
each, the zone leaves such a build, the new run ends ahead of its line,
and the entry puts the replaced file back.

- A boot. The unit is enabled, so a boot behind the put-back starts the
  file at the path, which is the build that must not run. The start that
  the clause itself orders does the same.
- The unit's own restart. The unit restarts itself behind each exit but
  2, 3, 4 and 126. Such a restart already waits when the file goes back,
  and it then starts the ruled-out build with no act of a person.

The rest of that entry stands. For every other replaced build the
put-back is made as before, completes the failed entry and takes no
reader check. The reader check stands ahead of each install and holds the
install and no start: where it fails, nothing was replaced yet, and a
start of the file at the path stays free.

What it costs, in that one case:

- The older clause promised a running reconciler, and the zone can now
  stand without one until `{escalation_owner}` has decided.
- While the unit is disabled, no boot brings one either.
- Where the unit still ran the ruled-out build, as behind an install that
  failed ahead of any restart, that run ends too.
- Where nothing is put back, a boot and an automatic restart can start
  the new file, whose install or run failed, until the decision.
- Where no `hold` line stands, a start that a runbook gives can run the
  new file as well, and never the ruled-out one, which was not put back.
  Two moments leave it so: the entry was cut ahead of the line, or no try
  wrote the line and the shell that then keeps the unit's lock was lost.
  Against what `main` holds today nothing is lost, since it holds no start
  there at all. Against a wait kept in the entry's record, three steps lose a
  refusal that hung on whether their reader looks into that record.
- A takeover of the zone by another host waits for the end of this hold,
  as for a restore's, and a store restore that meets it reads the zone as
  not shown closed.

On this tree it takes nothing from a user of the cache. An owner whose
attach entry is live serves without the reconciler, and the reconciler
takes no step of a takeover, so a stopped one changes no ownership
(`docs/runbooks/failover/RB-control-plane.md`, "What the code does").
Under a service whose loop fences a lost owner, a stopped one delays each
takeover whose marks do not stand yet: the shards of the lost host stay
unserved, and their clients read the origin, until a later run has fenced
that owner or the owner serves again. No promise of
`docs/durability-guarantees.md` rests on the put-back.

Rejected: a wait of the entry's own, kept in its record. Each start of
the unit would have to be told of it, one by one, and a start that was
not told runs the file whose install or run failed. The hold stands in
the file that each of them reads already.

Rejected: a put-back with the unit stopped behind it. The stop alone
holds until the next boot, which then starts the ruled-out build.

Rejected: no put-back at all. The file whose install or run just failed
then stays at the path of an enabled unit, and a boot starts it.
