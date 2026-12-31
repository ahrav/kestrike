# 2026-12-31. The supervisor records the cause a child states behind its end, and the lab word `ends` prints it

A lab owner's `run` offers one more line to its standard output, last:
`cause ` and the text that `Cause::Exit` prints for its incarnation's
one exit (`caused` of
`crates/kestrike-aws/src/bin/kestrike-owner/run/lines.rs`). The
supervisor's shell holds what stands behind that tag on the last such
line it took whole from its running child. It writes the text into the
supervisor's record directly behind that child's `end` line, as a line
of a new kind: `cause volume=V incarnation=I at_us=T text=TEXT`, with
the `end` line's own volume, incarnation and time (CAUSE-OF-ITS-CHILD
of `crates/kestrike/src/bind/supervise/shell.rs`). The `end` line is
written as it was, byte for byte.

The lab build answers a fifteenth word, `kestrike-owner ends --config
FILE`. It prints every end of the record in the record's order, each
`end` line as the record holds it, with ` cause=TEXT` behind it where a
`cause` line stands directly behind that end under the same three
fields, and then the open file's line (`ends` of
`crates/kestrike/src/bind/supervise/reader.rs`). It ends with status 0
where it read both files and its standard output took every line, with
1 where a file is absent, unreadable or holds a line it refuses or
where its standard output refuses a line, behind one line on standard
error that names the supervisor's record, the open file or standard
output, and with 2 for a refused command line or configuration. It
takes no lock and no gate, opens no device and writes no file.

Reason: an operator who had to say why an owner's last incarnation
ended had the wait and the label alone. The label is the supervisor's
reading of an exit status, and a fault's text went to the unit's
journal and into no record. The word gives the text the child printed,
and states none where the child printed none: behind a death by
signal, behind a line the child's output refused, and for a child of
an earlier build.

One end stands on two lines so that a reader of an earlier build
keeps every end. That reader takes an `end` line only where nothing
stands behind its label, and passes over a line of a kind it does not
read. The text on the `end` line itself, `end ... label=W cause=TEXT`,
would be passed over by it, and it would give the end before as the
newest one. The record carries no number of its format, so no build
could tell the two forms apart ahead of the read.

What holds the two lines to one end:

- The shell writes the `cause` line only behind an `end` line whose
  append took it whole, so no text stands behind another child's end.
  A write that cuts the `cause` line leaves the end with no text: the
  wait is kept and the text is lost.
- The shell keeps a text only where the tagged line is shorter than
  the 4,096 bytes of a line's take, since a line of that length may be
  a longer one that was cut, and only where it read the child's
  standard output to its end.
- `ends` joins a `cause` line to the `end` line directly ahead of it
  and to no other. It refuses, by the byte the line begins at, a whole
  `end` or `cause` line that does not read as the writer writes it and
  a whole `cause` line that stands behind no such end. It passes over
  a part of a line and a line of another kind, as `status` does, and
  joins nothing across one.

Limits. The word states no boot and no host report of a line, compares
no time and no incarnation, and reads the open file and the record one
after the other, so a supervisor that runs beside it can write between
the two reads. `status` prints no cause. A run that ends in a waiting
role, ahead of its incarnation or as a process of several ranges has
no one exit and offers no line. A line that the run's handoff refuses
counts in that run's tally as each refused line does. No case runs an
owner's incarnation, so the offer's place in the run is held by its
text and the line's form by the function's cases. No default build
holds the word or the line.
