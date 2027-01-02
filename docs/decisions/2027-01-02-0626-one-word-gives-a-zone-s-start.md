# 2027-01-02. One word gives a zone's reconciler its start, in every runbook and in the guide

A choice of the failover runbooks and of `docs/agents/reconciler.md`.
It is words for a responder: no program, no unit file and no tool
changes.

`{escalation_owner}` gives one word for a zone at a time, to one
responder by name, for one start of one unit or one return of its boot
setting. Every start of the service that a responder issues goes
through that word and through the read of the zone's other units under
it. The rule stands once, in
[step 3 of RB-control-plane](../runbooks/failover/RB-control-plane.md#step-3-restart-a-stopped-service).
Each other place that enables, starts or restarts the unit holds one
pointer ahead of its first act and states no part of the rule: the
Rollback of step R1 of RB-store-degraded, steps 2, 4 and 11 of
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

- One word stands for the zone at a time, also where one person asks
  twice. It is written into the deployment's record of the zone's
  reconciler units, beside the unit, before its use, with the unit's
  `InvocationID` and boot setting of that time.
- A word ends only on a proof written beside it, one for each use.
  Used to start: the start command has ended and the unit reads
  `active` under another `InvocationID`, or `inactive` or `failed`
  with an empty `Job`. Used for a boot setting with no start due: the
  setting read back behind the `sync` of step R1. Never used: its
  holder writes it back into the record as unused, with the line that
  he sent no command under it, or that each one he sent has printed
  its exit status, and that he sends nothing more; behind that line
  the unit reads its recorded `InvocationID` and boot setting with an
  empty `Job`, and its host's processes list no `systemctl` and no
  `sudo` that names it. A lost shell whose process stands, a reply
  that did not come, a host that cannot be read and a holder who
  cannot be reached give no proof.
- Unknown, silence, a time that passed and a say-so end no word,
  `{escalation_owner}`'s among them, and no second word is given then.
  `{escalation_owner}` gets the proof or leaves the zone as it is. The
  decision of 2026-12-27 on the restart step stands beside this: a
  start that produced no run is escalated with no second start.
- A peer is clear by step R1's own checks alone, shown in that step's
  evidence for the unit with no later word for it: the removal of its
  link written out by the `sync`, `disabled` read back, the other
  start paths read with none found, and the host's processes listed
  with no run of the program. `disabled` by itself clears nobody, and
  neither does a unit under a user's manager, for which step R1 states
  no checks. A unit that reads `inactive` says nothing of a process
  that stands outside it. The step changes no other unit's boot
  setting and unmasks nothing.
- A clear peer is no fence against a later start of it: step R1's
  reads cover no cron job, no script, no person who runs
  `systemctl start` and no unit installed behind them. The read of the
  peers is made again ahead of each start, and a later word for a unit
  voids its checks until step R1 makes them again.
- A run of the program by hand is not offered on a deployed zone, so
  no word waits on a launch that can die ahead of its process.
- Ahead of the first word that the record holds for a zone,
  `{escalation_owner}` has the guide's census of six rows made on each
  host that the record names, and gives no word where it shows a run
  of the zone or a row is unread.
- A stop that ends a harm never waits for the rule. The put-back of
  step 11 stops first, takes its start by the rule directly behind
  the stop, and says in which state the unit stays where the rule
  gives no start. Where a place's first act is an install, a rename or
  a stop that nothing but an exchange asks for, and a start must
  follow it, the pointer stands ahead of that act, and a start that
  the rule does not give installs, renames and stops nothing: the
  install of step 11, the rename of the cap raise, the stops of step 2
  of RB-activation, of the road of a first file with a wrong value and
  of the guide's start under the warm-up hold, and the install ahead
  of the guide's restart.

This replaces the rule that step 3 held alone: a read of the zone's
other units by `LoadState` and `ActiveState`, made by each responder
with no holder, and the starts of the other places, which took no such
read.

Limits. Nothing that is built holds the word: it is a responder's rule.
A holder who writes his word back falsely, or who has forgotten a
command that he sent, is stopped by nothing.
A run on a host that the deployment's record does not name is found by
nothing here. The read does not find a run of the program that stands
in no unit of the deployment's record. The listing of a host's
processes shows an ended command only for a command typed on that
host. The word tables
`crates/kestrike-tools/tests/readiness_words/tables/` hold each
sentence ahead of its act and turn down a start place with no pointer.
No case and no run started a unit under a service manager.
