# 2027-01-02. A reconciler build that was ruled out goes back to its path only behind a unit that is stopped and disabled

An install of a reconciler executable that fails behind its rename puts
the file it replaced back. Where somebody had ruled that file's build
out, the status reader entry of step 11 of
`docs/runbooks/failover/RB-activation.md` puts it back only where nothing
can start it: the unit is first disabled and stopped, and two reads show
both. Where they do not show it, nothing is put back: the new file stays
at the path that the unit starts, and the replaced file stays under its
kept name. In both ends nobody enables or starts the unit until
`{escalation_owner}` has decided which file stands at the path. So that
entry holds the start as well as the install. Its record says ahead of
the rename whether the replaced build was ruled out, and by what.

The rule holds in the two places where a put-back stands: behind the
rename of an install that failed or was cut, and behind a restart whose
new run ended ahead of its `status_schema=` line. Step 11 states the
order once, as its stopped put-back, and both places refer to it:

1. The record holds the unit's own word of its boot's start, what
   `systemctl is-enabled` printed or, under a hold, what the hold's line
   holds, and that a start of the unit and its return to the boot's start
   are owed.
2. The unit is disabled, the removal of its link is synced, and the unit
   is stopped. A unit that still runs is stopped only where a planned
   restart would not wait.
3. Two reads show that nothing starts it: it reads `disabled`, and it is
   inactive or failed, has no job and is named by no other unit that
   would start it.
4. The file is put back, synced and read back.
5. Behind the decision, the chosen file is put at the path, synced and
   read back. Only then is the unit enabled again, where the record says
   that it was, and started.

Three steps outside the entry could give the unit its start ahead of the
decision. Each now refuses it while the wait of a stopped put-back
stands, which ends where the record holds both the decision and the
read-back of the chosen file. The Rollback of
step R1 of `docs/runbooks/failover/RB-store-degraded.md` returns the unit
by a `hold` line that can be older than the entry. Step 3 of
`docs/runbooks/failover/RB-control-plane.md` starts a stopped unit. And
`docs/agents/reconciler.md` enables a unit that no hold holds.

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

On this tree it takes nothing from a user of the cache. An owner whose
attach entry is live serves without the reconciler, and the reconciler
takes no step of a takeover, so a stopped one changes no ownership
(`docs/runbooks/failover/RB-control-plane.md`, "What the code does").
Under a service whose loop fences a lost owner, a stopped one delays each
takeover whose marks do not stand yet: the shards of the lost host stay
unserved, and their clients read the origin, until a later run has fenced
that owner or the owner serves again. No promise of
`docs/durability-guarantees.md` rests on the put-back.

Rejected: a put-back with the unit stopped behind it. The stop alone
holds until the next boot, which then starts the ruled-out build.

Rejected: no put-back at all. The file whose install or run just failed
then stays at the path of an enabled unit, and a boot starts it.
