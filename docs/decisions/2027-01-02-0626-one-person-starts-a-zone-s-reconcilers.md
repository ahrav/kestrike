# 2027-01-02. One person starts a zone's reconcilers, one start at a time, in every runbook and in the guide

A choice of the failover runbooks and of `docs/agents/reconciler.md`.
It is words for a responder: no program, no unit file and no tool
changes.

`{escalation_owner}` names one person for the starts of a zone's
reconcilers, in the deployment's record of the zone's reconciler
units. Nobody else starts or enables a unit of the zone, and that
person sends one start or enable at a time. The rule stands once, in
[step 3 of RB-control-plane](../runbooks/failover/RB-control-plane.md#step-3-restart-a-stopped-service),
as one paragraph behind that step's passage on a second reconciler of
the zone. The passage stands as it was, with its command, and each
sentence of the paragraph refuses a start or names a limit: take the
paragraph out, and the passage is whole; put it in, and no start
passes that did not pass before.

Each other place that starts or enables the unit by a command of its
own, and does not pass through that step, holds one clause ahead of
the first act of its list: the return of step R1 of
RB-store-degraded, the start behind a put-back in step 11 of
RB-activation, step 3 of RB-census, the road of a first file with a
wrong value in the runbooks' README, and in the guide the list of
commands, the stop and start under the warm-up hold, the enable, a
takeover and the upgrade with its way back. A clause brings two things
of that step, the named person and the read of each other unit; the
place's own order and its own holds stand as they are. The clause of
the guide's list of commands says only that the unit alone runs `run`
on a deployed zone.

Reason: one reconciler runs in a zone at a time, and nothing that is
built refuses a second one. The state directory's lock refuses a second
run on the same directory alone. A read of the other units ahead of a
start is made by each responder alone, so two responders can both read
the zone clear and both start.

What the paragraph states:

- One person is named, in the record at its own place and not in a
  copy. No run of the program by hand is offered on a deployed zone.
- He sends one start or enable at a time: none while his last one is
  not read to its end, as the start rule of step 3 or the return of
  step R1 reads it. The commands that read it to its end, and those of
  its own step that start and enable nothing, are no such command.
- Another person is named only behind the first one's own written
  words: each of his starts and enables is read to its end, and he
  sends no more. A time that passed ends nothing.
- The read of each other unit also prints `Job` and `UnitFileState`.
  Nothing is started where a `Job` is not empty or `UnitFileState`
  reads anything but `disabled`. The step changes no other unit.
- An enable takes the paragraph and the read as a start does.

Two earlier forms of this change are gone. The first gave a word for
each start and ended it on a proof; each proof had to know whose start
it read, and a boot, a restart of the service manager or a return that
was cut gave it a wrong answer. The second put sentences of its own in
the place of the passage's; each time one took the place of a
sentence, something that the passage asked for went missing.

Limits. The read is no lock. `disabled` shows no removal that outlives
a crash and no other way by which the unit can start, and an enabled
unit also starts at a boot, with no read ahead of it. Two people who
each take themselves for the named one can still start twice, since
the program holds no claim on its zone. An old copy of the record does
not show that it is old. Where the named person is gone without those
words, the paragraph names no second one: nothing is started, and the
matter goes to whoever owns the deployment's record. A clause adds a
refusal and changes no act of its place. So where a place has stopped
the unit ahead of a start or an enable, or found it stopped, a refusal
there leaves the unit stopped where the main branch's went on. A
takeover shows it. The main branch's order stops the former
host ahead of its later steps, so a later step that fails can leave
that host stopped; and its takeover reads the former host and the new
one, and no third. This change adds a refusal at the enable that ends
a takeover: where the read of each other unit of the zone does not
pass, as where a third unit cannot be read, the enable is refused, and
the takeover ends there, with the former host stopped, where the main
branch's went on. No sentence of this change cures that. A run on a
host that the
deployment's record does not name is found by nothing here. The word
tables `crates/kestrike-tools/tests/readiness_words/tables/` hold the
paragraph and each clause ahead of its act. No case and no run started
a unit under a service manager.
