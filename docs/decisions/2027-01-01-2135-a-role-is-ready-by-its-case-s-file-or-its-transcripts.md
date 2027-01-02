# 2027-01-01. A role of the hardware lane is ready by its case's readiness file where the case made one, and by the case's two transcripts where it made none

The hardware lane takes a role's readiness from one of two sources, and
one source rules a case at a time. The lane names each case a file in
`KESTRIKE_HARDWARE_READY`: `<stem>.ready` of the run's directory, beside
the case's two transcripts. The lane makes no file there. Each turn of
the readiness search looks first at that path, at the entry itself,
until a look shows an entry there. From then on the lane reads that
entry and no other: each turn opens the path, takes the file it opened
only where that is a regular file with the device and inode of the
entry that the look showed, and neither of the case's two transcripts,
reads it on from where its last turn ended, and closes it. The lane
holds no descriptor of the file between two turns.
While no look has shown an entry, the search reads the two transcripts,
where the role's `ready` string counts anywhere; a string found there
counts unless a second look at the path, made behind the read, shows an
entry. From the first look that shows an entry, of whatever kind, the
transcripts count for nothing, and the role's readiness is a whole line
of the file, ended by a line feed, that opens with the string. A look
shows an entry or shows none, and a look that fails shows none, as a
missing entry does: its turn reads the transcripts, and a string counts
on that turn. The file's rule latches:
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
reason in the same change. The entry of 2027-01-01 at the end of "What
is committed" in [Decisions](../DECISIONS.md) holds that reason on the
page and names this file.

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
another file in its place, nor removes it, since the lane reads the
entry that its first look showed, by that entry's device and inode, on
from where its last turn ended, within the budget of a transcript.
Another file at the path is not read, one of the case's own transcripts
that stands there by a hard link among them, and its case is then never
ready. A file that was removed gives its device and its inode's number
free: a later file at the path that gets them is read from the kept
place, so past its own first bytes, and its line counts for this case
and for no other. The lane reads two cases from their transcripts
although a file stood: one whose file was made and gone between two of
its looks, and one whose file stood while a look failed, where a
transcript's line was counted on that turn and the look that shows the
file later takes nothing back. A role's string is no part of the
variable's name, which a case that prints its environment writes to its
transcript.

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
was never made; where the lane cannot read the device and inode of one of
a case's transcripts at the case's start, no file gives that case a
readiness; a turn that cannot open the file, as where no descriptor is
free, reads nothing of it, also on the last read of a case; and the cases
run over a child of the test executable and
a shell stand-in, with nothing run on hardware.

Older entries that this decision touches, each with its sentence as it
stands there and one line on what is different now:

- The entry of 2026-12-29 in [Decisions](../DECISIONS.md) that opens "At
  a role's kill point the hardware lane reads the case's output once for
  a custody notice". Its sentence:

  > The start made both files and the readiness was read from one of them, so a stream that gives no text at the kill point is an anomaly: withholding costs one run, and the kill frees the memory.

  Different now: the readiness of a case that made its readiness file
  was read from that file and from neither transcript. The start still
  makes both transcripts, so one that gives no text at the kill point
  stays the anomaly, and the kill is withheld as that entry has it.
- [The decision of 2026-12-31 that opens "Three reads of the hardware
  lane and the fault controller follow no file's length"](2026-12-31-0650-lane-reads-follow-no-length.md).
  Its sentence:

  > A turn of the lane's watch loop searches, for a role's readiness text,
  > the bytes of each of a case's two streams that stand behind the turn
  > before it, with that turn's last bytes ahead of them (`Sought` of
  > `crates/kestrike-tools/src/hardware_run/supervise.rs`).

  Different now: a turn searches the two streams only while no look has
  found an entry at the path of the case's readiness file. A case that
  made the file is searched in the file, by whole lines, with a place
  and the budget as that decision gives them to a stream.
- [The decision of 2026-12-31 that opens "The hardware lane's reads of a
  run's files open through one opener"](2026-12-31-0652-lane-one-opener.md).
  Its sentence:

  > Six opens keep flags and a look at the descriptor of
  > their own and stand with it in one row of
  > [Rules held twice](../agents/tools.md#rules-held-twice): the observer
  > log's, the custody marker's and the fault controller's read of the
  > mappings file, the two opens for writing of
  > [the decision on a run's opens](2026-12-31-0654-run-opens-and-bounded-reads.md),
  > and the host reservation's open of its lock file, of
  > [the decision on the reservation's lock](2026-12-31-1720-reservation-lock-opens-without-a-wait.md).

  Different now: nothing in its count. The readiness search's read of a
  case's readiness file is one more read of a run's file through that
  opener, and the six opens stay six.

Rejected:

- The file named only to a case whose role names a `ready` string.
  Every case is named the file, so a case that runs under roles with and
  without a string need not tell them apart.
- A start refused where an entry stands at the path. A run's directory
  is new and a role names each case once, so an entry is there at a
  start only by a program's purpose, which the limits name.
- The recorded row `environment` retired. The mark keeps the row's
  entry, events and markers in the replay.
