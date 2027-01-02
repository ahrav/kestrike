# 2027-01-02. An upgrade between two configuration formats is one command with a record of its own

`kestrike-reconciler replace` carries the unit's executable, its
configuration and its unit file together from a build that reads one format
of the configuration to a build that reads the other, and back. It takes
the unit's lock for the whole order, writes and syncs a line of the
attempt's record ahead of each act and behind it, and reads what stands
ahead of each act. Behind a cut, `replace resume` goes forward, starts the
outgoing build again, or changes nothing and names the escalation owner.
The record and the table that allows an act stand in
`crates/kestrike-reconciler/src/attempt.rs`, the reads and the acts in
`crates/kestrike-reconciler/src/replace.rs`, and the operator's calls in
the reconciler guide under "Deployment".

Reason: the order changes two files that start together or not at all, and
the guide had a person carry it in two blocks of shell for each direction,
with three reads to enter by hand behind a cut. Those reads told what stood
on the host. They did not tell which attempt put it there, so a start that
was made and not seen, a later install by somebody else and a boot in the
middle each passed them.

## What was refused

The record was first written in shell: functions that an operator enters
ahead of the blocks, and a list of what follows each last line. One whole
read of that form found eighteen points of high weight. A failed write of
the record's first line passed as success. One operator could start the
outgoing build on the incoming format. Two operators could rename a file
that neither had checked. Each could be cured by one more test in the
shell, and that is how the order came to forty-seven commands that a person
enters in one sequence. A program holds each of these tests once, and a
case can cut it ahead of every step and behind it.

Two smaller forms were refused as well:

- A command for the acts alone, with the preparation left in the guide. The
  file that one call checks and the file that the next one renames would
  then meet only by their name, between two takes of the lock.
- A command that goes back to the outgoing build behind every cut ahead of
  the rename. It has no answer for a unit that was down ahead of the order,
  nor for an outgoing build that was ruled out. Going forward is the state
  in which the uncut order stands at that point.

## What it costs

- The program runs as root, from the newer build's file and ahead of any
  check of its own. The guide has that file's SHA-256 read first.
- It makes one `unsafe` call, the read of a directory's default access
  list, which the standard library does not offer.
- Each attempt keeps both pairs of files in its directory until a person
  removes it, since a way back names the three that went out.
- The escalation owner's word on a way back takes one call more. The kept
  build's `verdict` is among the reads that he approves on, so
  `--until verdict` ends a call behind that run, and the approved call makes
  the run again.
- It carries an order between formats 1 and 2 alone. A third format takes a
  change of `derived` in `replace.rs`.

## What it does not show

The lock excludes the writers that take it. A writer that takes none can
change a file between the read and the act that stands behind it, and the
next read finds it. A record says that an act was begun or that it ended,
and not that nobody else made it. Where the table has no row for what
stands, as behind a cut that a boot followed, the order has no further
call, and the escalation owner decides which files stand at the three
paths. Two builds that read one format take the guide's other order, which
this decision does not change.
