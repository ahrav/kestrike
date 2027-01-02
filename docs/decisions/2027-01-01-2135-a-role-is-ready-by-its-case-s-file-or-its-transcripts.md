# 2027-01-01. A role of the hardware lane is ready by its case's readiness file where the case made one, and by the case's two transcripts where it made none

The hardware lane takes a role's readiness from one of two sources, and
one source rules a case at a time. The lane names each case a file in
`KESTRIKE_HARDWARE_READY`: `<stem>.ready` of the run's directory, beside
the case's two transcripts. The lane makes no file there. Each turn of
the readiness search looks first at that path, at the entry itself,
until a look opens a regular file there: the lane holds that file from
its first open that succeeds and reads it alone, whatever stands at the
path later, until it has found the line.
While no entry stands there, the search reads the two transcripts, where
the role's `ready` string counts anywhere; a string found there counts
only where a second look at the path, made behind the read, still shows
no entry. From the first look that finds an entry, the transcripts count
for nothing, and the role's readiness is a whole line of the file, ended
by a line feed, that opens with the string. A look that fails by another
error than a missing entry shows neither: it latches nothing, its turn
counts no string of a transcript, and a string found ahead of it waits
for the next turn's look. The file's rule latches:
it holds for the rest of the case, also where the entry is gone again.
`Search` of
`crates/kestrike-tools/src/hardware_run/supervise.rs` holds the switch,
`case_body` of `crates/kestrike-tools/src/hardware_run/case.rs` names
the file's path, once, and `start_case` of the same `supervise.rs` sets
the variable from that path at the case's start.

The invariant: from the first look that finds an entry at the file's
path, no line of the case's two transcripts gives the role's readiness,
and a case that makes no file is read from its transcripts as before. A
role's `kill` is counted from the lane's note of its readiness. Where an
observer log is named, that note is the role's `ready` event in the
log, and a role that names another under `after` starts behind that
event.

This is a second source for one mechanism with a switch at run time,
which "What gets committed" of `AGENTS.md` asks to record with its
reason in the same change.

Reason for the file: a case's transcripts also carry the lines that the
case forwards or quotes from the programs it starts. A line there that
only names the milestone read as the role's readiness: a role that
waits under `after` then started, and a kill was counted, ahead of the
state that the string names. A forwarded or quoted line does not reach
the file.

Reason the transcripts stay: `scripts/hardware-profiles.json` names a
`ready` string for fifteen roles, and no case writes a file at this
change.

- `owner serving until`, nine roles. It is the owner's banner, which
  `Serving::banner` of `crates/kestrike/src/net/serving.rs` builds and
  the code that serves writes as it starts to serve. No case prints it
  as a milestone of its own, so no case has it to write to a file.
- `fis: ready for the fault`, three roles;
  `owner supervised and serving`, two roles;
  `sources at publication`, one role. Each is a
  milestone that a case prints itself, behind its own steps. No change
  of this tree gives those cases a helper that writes the line to the
  file, and no case under `crates/kestrike/` changes here, so these six
  roles are read from their transcripts as well.

What ends the second source for a role: the change that lets the role's
case write the file. From the first run of such a case the role is read
from the file alone, with no change to the lane or to the manifest. The
transcripts stay a source for as long as a role's string is a line that
no case writes.

What it asks of a case that takes the file: it makes the file ahead of
any output that could match the string, its own and that of a program
it starts, since a turn that found the string in a transcript ahead of
the file has noted the readiness; and it appends
whole lines to the file it made, and neither writes it over, nor puts
another file in its place, nor removes it, since the lane holds the file
from its first open that succeeds and reads on from where its last turn
ended, within the budget of a
transcript. The lane cannot see a file that was made and gone between
two of its looks, and it reads such a case from its transcripts.

The manifest check refuses a case or a role's `env` that names the
variable, as it refuses the two other names the lane sets. The rows of
`crates/kestrike-tools/src/hardware_run/case_recorded.json` stay as the
recorded script's lane gave them. The tool's case writes one line more
to the environment that the row `environment` records, and the head's
`in_source` states it under the mark `ready-file`.

Limits: a program that a case starts inherits the variable and can write
the file on purpose; the lane's start does not look at the path, where a
run's new directory holds nothing unless a program put it there; the
run's directory stays at its path from the start of a case to its end,
and the lane, which makes it and moves nothing of it, does not see it
moved, so a path that is gone with its directory reads as a file that
was never made; and the cases run over a child of the test executable and
a shell stand-in, with nothing run on hardware.

Rejected:

- The file named only to a case whose role names a `ready` string.
  Every case is named the file, so a case that runs under roles with and
  without a string need not tell them apart.
- A start refused where an entry stands at the path. A run's directory
  is new and a role names each case once, so an entry is there at a
  start only by a program's purpose, which the limits name.
- The recorded row `environment` retired. The mark keeps the row's
  entry, events and markers in the replay.
