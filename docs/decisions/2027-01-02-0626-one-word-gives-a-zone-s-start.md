# 2027-01-02. One word gives a zone's reconciler its start, in every runbook and in the guide

A choice of the failover runbooks and of `docs/agents/reconciler.md`.
It is words for a responder: no program, no unit file and no tool
changes.

`{escalation_owner}` gives one responder the start of a zone's
reconciler, by name, and gives it to no second responder until that
word has ended. Every start of the service that a responder issues goes
through that word and through the read of the zone's other units under
it. The rule stands once, in
[step 3 of RB-control-plane](../runbooks/failover/RB-control-plane.md#step-3-restart-a-stopped-service).
Each other place that enables, starts or restarts the unit, or runs the
program by hand, holds one sentence ahead of its act that points there:
the Rollback of step R1 of RB-store-degraded, steps 2, 4 and 11 of
RB-activation, step 3 of RB-census, the road of a first file with a
wrong value in the runbooks' README, the way back of a zone taken out
of service, and in the guide the list of commands, the start that puts
a run back under the warm-up hold, the enable, a takeover's enable, the
restart behind an install and the second blocks of an upgrade and of
its way back.

Reason: one reconciler runs in a zone at a time, and nothing that is
built refuses a second one. The state directory's lock refuses a second
run on the same directory alone. A read of the other units ahead of a
start is made by each responder alone, so two responders can both read
the zone clear and both start. A holder that one start place passes is
no holder, so the word covers every place.

What the rule states:

- A word ends in two ways alone: the started unit reads `active`; or
  the start command has ended and the unit then reads `inactive` or
  `failed` with an empty `Job`. Where neither can be read, the word
  stays with its responder and the matter goes to `{escalation_owner}`.
  The word for a run by hand ends when that run's process is shown to
  have ended.
- The words stand in one place, the deployment's record of the zone's
  reconciler units, beside the unit that each starts.
- The record names each unit by its host, its service manager and its
  unit name. The read of a peer asks `LoadState`, `ActiveState`, `Job`
  and `UnitFileState`. A peer that is enabled starts at a boot whatever
  its `ActiveState` reads, so a peer that reads another `UnitFileState`
  than `disabled` is no clear peer. A unit whose record names no
  manager is a read with no answer, and a read with no answer starts
  nothing.
- Ahead of the first word that the record holds for a zone,
  `{escalation_owner}` has the guide's census of six rows made on each
  host that the record names.
- A stop that ends a harm never waits for the word. The put-back of
  step 11 stops first, takes the word directly behind the stop, and
  says in which state the unit stays where no word comes. Where a
  place's first act is an install, a rename or a stop that nothing but
  an exchange asks for, and a start must follow it, the word is taken
  ahead of that act, and a refused word installs, renames and stops
  nothing: the install of step 11, the rename of the cap raise, the
  stops of step 2 of RB-activation, of the road of a first file with a
  wrong value and of the guide's start under the warm-up hold, and the
  install ahead of the guide's restart. The Rollback of step R1 names
  a word that is not given among its own refusals.

This replaces the rule that step 3 held alone: a read of the zone's
other units by `LoadState` and `ActiveState`, made by each responder
with no holder, and the starts of the other places, which took no such
read.

Limits. Nothing that is built holds the word: it is a responder's rule.
A run on a host that the deployment's record does not name is found by
nothing here. The word tables
`crates/kestrike-tools/tests/readiness_words/tables/` hold each
sentence ahead of its act and turn down a start place with no pointer.
No case and no run started a unit under a service manager.
