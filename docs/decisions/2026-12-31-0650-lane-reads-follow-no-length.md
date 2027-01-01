# 2026-12-31. Three reads of the hardware lane and the fault controller follow no file's length

A turn of the lane's watch loop searches, for a role's readiness text,
the bytes of each of a case's two streams that stand behind the turn
before it, with that turn's last bytes ahead of them (`Sought` of
`crates/kestrike-tools/src/hardware_run/supervise.rs`). The relay moves
past a line longer than the budget of a transcript and relays no part
of it (`Lane::relay` of `crates/kestrike-tools/src/hardware_run/lane.rs`).
The fault controller scans its case log within a byte budget,
`CASE_LOG_BYTES` of `crates/kestrike-tools/src/fis_controller/finish.rs`,
16 MiB, and a longer log names no receipt.

Reason: each of the three had a bound on its memory and none on its
time. The readiness search read both transcripts from their first byte
at every turn, 50 ms apart, so a case that prints ahead of its readiness
line made each turn longer, and the same loop reads the deadline, a
recorded signal and the leader's end. The relay read the same chunk of
the full budget again at every turn once a line was longer than the
budget, and relayed nothing behind that line. The controller's scan read
its case log to the log's end and was held by a process that still
wrote to it.

What a user of the lane reads differently:

- Each stream is searched by itself. A readiness text whose head ended
  standard output and whose tail opened standard error at one turn was
  found; it is not found any more. No line of a case is such a text.
- The search strips no end of a stream. A readiness text that begins or
  ends with white space is found at a stream's start and at its present
  end, where the strip hid it until other text stood beside it. The
  committed manifest holds no such text.
- A stream that is cut to less than the bytes the search has passed
  gives the search nothing until it grows past them, as the relay has
  it.
- A stream that holds more than the budget of a transcript gives the
  search nothing, as it gave the read of a whole transcript nothing:
  the turn whose read shows it finds no text, also in the bytes within
  the budget, and the stream is searched no more. A stream of exactly
  the budget is searched to its end.
- An observation behind a line of more than the budget is relayed. No
  part of such a line is one, also where its bytes behind a turn's read
  start with `observe: `.
- The relay's bound is exact to a byte. Behind a stream's start a turn
  reads the byte ahead of its offset with its chunk, so its new bytes
  are the budget less one: a line of exactly the budget's count of
  bytes with its line feed is relayed at a stream's start and passed
  over behind it. The lane's cases write no observation of that
  length; no rule of the code holds an observation's detail to one. A
  line that has no line feed yet is read again from its start at each
  turn until its line feed comes or it fills a turn's new bytes. The
  turn that reads a passed line's line feed relays the observations
  behind it in the same call, and the lane relays once more when the
  case has ended. An observation stays unrelayed where that last turn
  does not reach the line feed of the long line ahead of it; the read
  of that transcript behind the case fails the role all the same.
- A case log of more than 16 MiB ends its episode INCONCLUSIVE by `the
  case wrote no readable lane receipt`, with no receipt named. That
  sentence is the controller's one sentence for a case with no reading:
  a case log that does not open or is no regular file, one with no
  receipt line, one past this budget, and a receipt that cannot be read.
  The number is the budget of a receipt: the lane's longest line in the
  log carries the role's first failure, which the receipt holds as well.

The read at a kill point and the census of a containment exchange stay
one read of both streams within the budget, each at its one event.

This replaces, in the entry of 2026-12-30 in [Decisions](../DECISIONS.md)
that opens "The hardware lane, its judge and the fault controller read
three files of a run within a byte budget each", the words "and a line
longer than the budget holds that stream's relay at the line's start
until the case ends, where the read of the transcript behind the case
fails the role": the relay moves past such a line, and the read behind
the case fails the role as before. That entry's sentence on the
controller's scan of its case log gains the budget above. The entry of
2026-12-30 that opens "The hardware lane's tools make four reads of a
run's files" keeps its limit on the lane's reads of a transcript by
name: the search, the relay, the read at a kill point and the census
read a stream by its name.
