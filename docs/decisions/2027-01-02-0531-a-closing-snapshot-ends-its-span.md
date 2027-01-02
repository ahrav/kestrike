# 2027-01-02. A closing snapshot of the hosted handle ends its span of turns at its own count, and a turn chooses its period ahead of its second reading of the clock

`Handle::counters_closing()` of
`crates/kestrike/src/native/hosted/handle.rs` joins `Handle::counters()`
and `Handle::counters_opening()`. This entry decides what the new call
states and what a turn pays for it. It stands beside
[the decision on the polling thread's two times](2026-12-31-1739-polling-thread-two-times.md),
which says what the two earlier calls give and what the pair's reader
takes of a driver's file, and it changes one order that that entry
states, named at the end here.

**A closing snapshot ends the open span at its own count.**
`counters_closing()` is `counters()`, with its note, whose section also
ends the span of turns that the last opening snapshot began. The call
that finds the span open states `poll_turns` as the runtime's count at
that call and ends the span there. Called again while that span stands
ended, it states the same count again and not the runtime's later one.
Its `poll_longest_us` is the longest of the span's turns up to that
count: absent where no turn of the span is counted, absent while the
turn of that count has not returned from its call, and stated from that
return on. A turn counted above that count is folded into no maximum of
the span, whenever it returns. Each other member of the record is what
`counters()` gives at the same call. Where no snapshot has opened a
span, the call states what `counters()` states and ends nothing.

Reason: a caller that measures a phase can wait at the phase's end. The
end-to-end program's adapter
(`crates/kestrike/benches/end_to_end/adapter.rs`) waits there for a read
of the port and for the return of the last turn that its first snapshot
counted. With plain snapshots the turn that ran inside that wait was
counted by the later snapshot, and where it was the longer one its
length was stated as the phase's longest turn: the phase was charged
with a turn of the bound's own wait. A span that ends at the first
closing snapshot keeps that turn out of the count and out of the
maximum, and still takes the length of the turn that the first snapshot
counted last once it returns. The adapter takes each snapshot of a
closing bound through the new call; its loop and its conditions stand
as they were. The adapter's seam holds the two reads of the counters
that its bounds take, the one that opens a span and the one that ends
it; the plain read, which no bound takes, is no call of the seam.

**What the two earlier calls state behind an ended span.** `counters()`
states the runtime's own count, as always. It states the longest turn
while that count is the count at which the span ended, and states it
absent once a turn is counted above that count, since the runtime keeps
no maximum for that range. This is one further case in which the member
reads absent, and only a caller of `counters_closing()` meets it.
`counters_opening()` ends an ended span as it ends an open one, and
opens the next. A caller that never calls `counters_closing()` gets
from the two earlier calls what it got before.

**What a turn pays stays as it was.** The report (`Turns` of
`handle.rs`) gains one member, the place of the span's last turn: the
largest value while the span stands open, the closing snapshot's count
behind it, and zero while none was opened. `Shell::turned` folds a
turn's length where the turn's place lies in the closed range from the
span's first turn to its last. That is one reading of the clock, one
section of the report's lock, the two comparisons of the range in the
place of the two it made before, and one or two stores.

**Two ways were turned down.**

- An adapter that states no longest turn where a later snapshot of the
  closing bound counts a further turn. Reason against it: the pair's
  reader refuses a file whose closing line of `load`, `steady` or
  `saturation` lacks the longest turn though its phase counted a turn,
  so one turn inside one bound's wait loses the whole file of a run.
- A second maximum that the turn keeps, of the turns up to a count that
  a snapshot marks, beside the span's own. Reason against it: each turn
  would pay a further compare and a further store for a reading that a
  caller asks at a phase's end alone.

**A turn chooses its period ahead of its second reading of the clock.**
`turn` of `crates/kestrike/src/native/hosted/runtime.rs` works out the
thread's period and the time it returns from the turn's own time and
the driver's returned time, then reads the clock a second time and
folds the length, and hands that time back. The reading with its fold
is so the last act of the turn's call, as the comments and the guide
say. The turn returns the value it returned before, and no reading of
the clock is added or moved ahead of the publication, its wakes or the
count of refused reports.

Limits. Nothing was run on a host for this entry: no turn was timed
ahead of the new member or behind it, and the entry states no measured
figure. No case holds the two lines of `hosted.rs` that map the seam's
two reads onto the handle's two calls, and a `closing()` that maps onto
the plain call builds and passes. At the largest count the runtime's
counter stands still, so two turns there are one turn to the span: a
span that ends at that count is read as one that stands open, and a
turn counted behind its end is folded into it. The span is the
runtime's, in its end as in its opening: where two callers close one
span, each states the count at which the first of their calls ended it.
