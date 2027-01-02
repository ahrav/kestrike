# 2027-01-02. One person starts a zone's reconcilers, one start at a time, in every runbook and in the guide

A choice of the failover runbooks and of `docs/agents/reconciler.md`.
It is words for a responder: no program, no unit file and no tool
changes.

`{escalation_owner}` names one person for the starts of a zone's
reconcilers, in the deployment's record of the zone's reconciler
units. Nobody else starts or enables a unit of the zone, and that
person sends one start or one enable at a time. The rule stands once,
in
[step 3 of RB-control-plane](../runbooks/failover/RB-control-plane.md#step-3-restart-a-stopped-service).
Each other place that starts or enables the unit by a command of its
own, and does not pass through that step, holds one clause that names
it, ahead of the first act of its list: the return of step R1 of
RB-store-degraded, step 3 of RB-census, the road of a first file with
a wrong value in the runbooks' README, and in the guide the list of
commands, the enable, a takeover and the upgrade with its way back.

Reason: one reconciler runs in a zone at a time, and nothing that is
built refuses a second one. The state directory's lock refuses a second
run on the same directory alone. A read of the other units ahead of a
start is made by each responder alone, so two responders can both read
the zone clear and both start.

What the rule states:

- One person is named, in one place. No run of the program by hand is
  offered on a deployed zone.
- While a start or an enable that he sent is not shown to have ended,
  he sends no other in the zone. It has ended where its command
  printed its exit status and the unit's `Job` is empty. This asks for
  no one's run: a boot or a restart of the service manager between
  the command and the read changes nothing of it.
- Where the exit status did not come, the command has ended where the
  unit's `Job` is empty, the host's processes list no `systemctl` and
  no `sudo` that names the unit, and he writes that he sent it from
  that host's own shell. A command from another host that gave no
  reply is not shown to have ended.
- Another person is named only behind the first one's own written
  words: each command he sent has ended, and he sends nothing more.
  Silence, a time that passed and a say-so end nothing.
- The read of the zone's other units stands ahead of each start and
  each enable and asks `LoadState`, `ActiveState`, `Job` and
  `UnitFileState`. It leaves out this unit alone.
- A peer that does not run is clear only by `UnitFileState=disabled`,
  by the removal of its link written out and `disabled` read back in
  the evidence of step R1, and by that step's reads of the other start
  paths and of the host's processes, made again at the read. A unit
  under a user's manager is clear by the guide's checks for such a
  unit. Every other peer is not clear. The step changes no other
  unit's boot setting and unmasks nothing.
- A read with no answer starts nothing and enables nothing. A record
  that is a copy which lacks an entry, or which contradicts another,
  is a read with no answer.

This replaces the rule that step 3 held alone: a read of the zone's
other units by `LoadState` and `ActiveState`, made by each responder
with nobody named.

An earlier form of this change gave a word for each start and ended it
on a proof. Each proof had to know whose start it read, and a boot, a
restart of the service manager or a return that was cut gave it a
wrong answer. The word and its proofs are gone.

Limits. The read is no lock, and a clear peer is no fence against a
later start of it: step R1's reads cover no cron job, no script, no
person who runs `systemctl start` and no unit installed behind them.
Two people who each take themselves for the named one can still start
twice, and nothing that is built turns the second one down; a claim
that the program itself holds on its zone would. A run on a host that
the deployment's record does not name is found by nothing here. The
word tables `crates/kestrike-tools/tests/readiness_words/tables/`
hold each sentence and each clause ahead of its act. No case and no
run started a unit under a service manager.
