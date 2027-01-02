# 2027-01-02. One word gives a zone's reconciler its start, in every runbook and in the guide, and what leaves the host of a refused configuration is one closed list

Two choices of the failover runbooks and of
`docs/agents/reconciler.md`. Both are words for a responder: no program,
no unit file and no tool changes.

The first: `{escalation_owner}` gives one responder the start of a zone's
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

The second: step 3 holds one list of the texts of a refused
configuration's line that go as they stand. Behind the three labels
`configuration file:`, `configuration field` and
`zone configuration refused:`, every line
that is not in that list is withheld: a record, a ticket and the
evidence store hold the exit status, the line's opening words and the
fixed label `diagnostic withheld`. The refused file, a kept copy and a
capture stay on the reconciler's host, with no exception. A record
names a changed field only where the configuration's schema knows the
name, and holds the fixed words `an unknown member was removed` for any
other member. Where a kept copy's `verdict` prints another zone, the
escalation holds the fixed words `the copy names another zone`.

Reason: a list of the lines that are withheld leaves every form that
nobody listed free to go, as an earlier build's `format N, expected M`
with the file's own number. A closed list of what goes withholds each
such form without naming it.

This replaces the step's rule that withheld a parser's line by the
words it carries and let every other line go.

Three other pages store a reply of `systemctl status` or lines of the
unit's journal: the Evidence of steps 1 and R1 of RB-store-degraded,
and the record of an undecided window in RB-route-standby-capacity.
Each says that a line behind one of the three labels goes into the
record only as step 3 lets a record carry it. Step R1 said so for a
`configuration file:` line alone.

The lines that print a path stay as they were. A `directory file:` or
`status key file:` line is read and recorded whole in steps 1 and 2,
and the lines on the state directory stand in the list. The ground is
the loader, `loaded` in `crates/kestrike-reconciler/src/config.rs`: it
parses the configuration and holds `state` to an absolute path ahead of
each of these lines, so the file has parsed as a configuration, which
holds no key. `named` there prints a path only where it is absolute.
The lines on a directory of another zone and on a key file's digits
print their path behind a read of it, and both readers of
`crates/kestrike-reconciler/src/file.rs` refuse a relative path ahead
of any open. So each such line of a loader holds an absolute path of a
configuration that parsed, and one of them two zone numbers, which
`listed` prints only for a file that read as a directory.

Limits. Nothing that is built holds the word: it is a responder's rule.
A run on a host that the deployment's record does not name is found by
nothing here. The words `check` and `install` read the configuration by
`target` of `config.rs`, which holds `state` to no absolute path, so
their line on the state directory can print a relative `state` of a
configuration that parsed; the value names a directory that opened, and
never text of an unparsed file. The replies of `systemctl status` and
`journalctl` are shown on the responder's terminal as the steps print
them; the rule covers a record, a ticket and the evidence store. The
word tables `crates/kestrike-tools/tests/readiness_words/tables/`
hold each sentence ahead of its act and turn down a start place with no
pointer, a file that leaves the host and `format N, expected M` in the
list. No case and no run started a unit under a service manager.
