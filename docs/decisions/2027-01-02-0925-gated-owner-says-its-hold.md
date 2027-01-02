# 2027-01-02. A gated owner that holds a named write says so itself, in one line behind its confirmed trip record

The decision. An owner of the gated exercise whose hold of a state's write
stands writes one line to its own standard output, between the publish of
`cell-trip` that is confirmed and its park (`HoldAt::tripped` of
`crates/kestrike/src/storage/device/spdk/hardware_tests/gated/hold.rs`):

```text
HOLDS {"cycle":<cycle>,"instant":"<state>","ordinal":<start>,"run":"<run>","started":"<sha256>"}
```

- **The rule.** The line leaves the owner only where its own hold stands,
  once, behind the confirmed publish and ahead of the park. It says what the
  owner itself did and nothing about what a later command will find.
- **Its values.** The five members by which the trip record names its
  tenure, under the record's names and with the record's values
  (`Trip::said`): the run, the cycle, the start's number, the SHA-256 of that
  start's record and the state's name. A start record's bytes are one
  launch's own, so the line of an earlier launch under the same unit name
  states another `started`. The trip record states no member of a tenure
  apart from these and no launch identifier of the cell, so the line states
  none.
- **Its place.** The text is made ahead of the hold's line and of the
  publish, so nothing behind the publish asks for memory. It is written only
  behind a removal of `cell-trip-pending` that returned (`unmarked` now
  tells that removal from one that did not return). An owner whose mark's
  removal did not return parks as it did, where no entry is seen at the
  mark's name, and says no line: its publish is not confirmed.
- **Its write.** One poll of the descriptor and one write, only where the
  poll shows it ready, through the cell's writer of a fill's line with no
  wait; no second write follows a short count, so no byte of another writer
  stands between two writes of one line. An owner whose standard output does
  not take the line parks all the same and keeps its hold. The line's only
  line feeds are its first byte and its last, so a part that a cut write
  left ends no line. Nothing bounds the one write: where another writer of
  the descriptor takes the room the poll showed, a blocking descriptor holds
  the owner in the write, ahead of its park and behind its confirmed record,
  with no byte of the line on the stream; the hold stands there by its
  records as at the park. A bound on that write would need a second open of
  the descriptor or a write call that the cell keeps private, and this
  decision adds neither.
- **Every state, and no point.** The nine states of the guide's table. The
  hold of a crash exercise's point says no line: the relay of that
  exercise's `fill` prints its instant, and its contract stands as it stood.
- **No command reads it.** No command of this tree waits for `cell-trip`,
  waits for the line or prints a word about a hold, and the check reads no
  line of the owner. The line is no judgment: a cycle behind it can still
  give no result, and such a cycle is no pass.

Two rules of a gated `start` come with it, each ahead of the launch, exit 2:
a start whose word names a state of the write path takes no form of a
takeover (`one_exercise`), and a start under a segment or a header state
refuses a workload over which the hold would take another write than the one
the state names (`reached`, which decides on what the start's sizing forms
for its owner, from bytes of the digest of the start's first read).

The invariant: a line of a hold is said by the process that holds, of what
that process did, and no part of the tree states ahead of the check what the
check will say.

Reason. At the tree ahead of this decision the owner at a hold wrote its
record, confirmed it and parked. It printed nothing, and no command waited
for the record. A `start` or a `fill` beside such an owner waits inside the
cell's limit, and the machine is interrupted from outside in that time, or
the limit ends. So the one thing missing was a sign, from the host, of the
minute in which the write is held.

An earlier change had a second program look at the owner's records and print
the sign. Three rounds of reading each found a state in which that program's
line stood and the next start or the check would not judge the cycle: the
program guessed, by a part of their rules, what they would say. Nothing of
that look comes back here. The owner knows what it did, and says that alone.

This replaces the two sentences of
`crates/kestrike/src/storage/device/spdk/hardware_tests/gated/guide.md`
under "The hold and the trip record" that said that the owner's unit stays at
the hold with nothing printed, and that no command refuses a workload that
falls short of a segment or a header state. The guide states the line, what
it leaves unsaid and the two rules of the start.
