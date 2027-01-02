# 2027-01-02. A closing snapshot of the hosted handle ends its span of turns at its own count, and the two earlier calls of the counters state what they stated

`Handle::counters_closing()` of
`crates/kestrike/src/native/hosted/handle.rs` joins `Handle::counters()`
and `Handle::counters_opening()`. This entry decides what the new call
states and what a turn pays for it. It stands beside
[the decision on the polling thread's two times](2026-12-31-1739-polling-thread-two-times.md),
which says what the two earlier calls give and what the pair's reader
takes of a driver's file. That entry stands as it reads: the new call
takes nothing from the two earlier ones, and a turn's acts keep their
order.

**A closing snapshot ends the open span at its own count.**
`counters_closing()` is `counters()`, with its note, whose section also
ends the span of turns that the last opening snapshot began. The call
that finds the span open states `poll_turns` as the runtime's count at
that call, N, and ends the span there. Called again while that span
stands ended, it states N again and not the runtime's later count. Its
`poll_longest_us` is the longest turn of one range, `(opening count, N]`:
the turns counted above the count of the opening snapshot and up to N.
It is absent where no turn stands in that range, absent while turn N
has not published its length in the report, and stated from then on. A
turn counted above N is in no maximum that the closing call states,
whenever it returns. Each other member of the record is what
`counters()` gives at the same call, and each closing call leaves the
note that `counters()` leaves. Where no snapshot has opened a span, the
call states what `counters()` states and ends nothing.

Reason: a caller that measures a phase can wait at the phase's end. The
end-to-end program's adapter
(`crates/kestrike/benches/end_to_end/adapter.rs`) waits there for a read
of the port and for the length of the last turn that its first snapshot
counted. With plain snapshots the turn that ran inside that wait was
counted by the later snapshot, and where it was the longer one its
length was stated as the phase's longest turn: the phase was charged
with a turn of the bound's own wait. A span that ends at the first
closing snapshot keeps that turn out of the count and out of the
maximum that the bound states, and still takes the length of turn N
once that turn has published it. The adapter takes each snapshot of a
closing bound through the new call; its loop and its conditions stand
as they were. The adapter's seam holds the two reads of the counters
that its bounds take, the one that opens a span and the one that ends
it; the plain read, which no bound takes, is no call of the seam.

**What a closing line states, and what it does not.** The count and the
longest turn of a closing line are of the range `(opening count, N]`.
The polling thread's CPU time is of another range: the adapter reads it
at two places of its own, behind the opening bound's last snapshot and
ahead of the closing bound's first. Nothing states how far the two
ranges lie apart. The limit of a bound's wait, `port_wait_us`, is asked
by one look at the clock ahead of each further snapshot: it bounds
whether a further snapshot is begun, and no answer's own instant.

**The two earlier calls state what they stated.** Behind an ended span
`counters()` states the runtime's own count and the longest turn among
every turn counted above the count of the last opening snapshot, the
turns above N among them, under its three cases of absence and no
fourth. `counters_opening()` states the same and opens the next span,
behind an ended span as behind an open one. So a caller of either gets,
in each history of turns and calls, the answer that it got before the
closing call stood, also where another caller closed a span in that
history. Reason: the two calls are promised to their callers, and a
service's second reader of the counters does not know of a measuring
owner's closing call.

**What a turn pays.** The report (`Turns` of `handle.rs`) gains two
members of one word each. The first is the place of the span's last
turn: the largest value while the span stands open, the closing
snapshot's count behind it, and zero while none was opened. The second
is the longest turn counted above that place. `Shell::turned` folds the
length of a returning turn into the span's maximum where the turn's
place lies at or below the span's last turn and at or above its first,
into the second maximum where it lies above the last turn of a span
that was opened, and into neither otherwise. Each of those roads makes
two comparisons and at most one store beside the mark of the return, in
one section of the report's lock, behind the turn's one reading of the
clock. The closing call states the first maximum, the two earlier calls
state the larger of the two, and an opening snapshot clears both.

**Two ways were turned down.**

- An adapter that states no longest turn where a later snapshot of the
  closing bound counts a further turn. Reason against it: in a file
  that states a time on any phase line, the pair's reader refuses a
  closing line of `load`, `steady` or `saturation` that lacks the
  longest turn though its phase counted a turn (`timed` of
  `crates/kestrike-tools/src/tools/measure_pair/driven.rs`), so one
  turn inside one bound's wait loses the whole file of a run.
- One maximum in the report, with the two earlier calls stating the
  longest turn absent once a turn is counted above an ended span's end.
  Reason against it: it takes from `counters()` and
  `counters_opening()` an answer that they give, in a history that
  their caller does not control. The second maximum gives that answer
  and adds no comparison to any road of the fold.

Limits. The time of an idle turn is taken ahead of the report's two
members and behind them, in the cases' build of the library under the
release profile, over the simulated link: measured, record held by the
campaign, and this entry states no figure of it. Nothing was run on a
host with a device. No case runs the two lines of `hosted.rs` that map
the seam's two reads onto the handle's opening and closing calls, so no
case tells a `closing()` that maps onto the plain call. The program's
cases reach no handle whose turns a case makes, and one file of the two
calls compiled into both the program and the library's cases is
refused by two checks of the tree: the test selector refuses a library
source that loads a file from outside `crates/kestrike/src`, and
`end-to-end-inputs check` refuses a library source among the program's
inputs. At the largest count the runtime's counter stands still, so two
turns there are one turn to the span: a span that ends at that count is
read as one that stands open, and a turn counted behind its end is
folded into it. An opening
snapshot at that count opens a span whose first turn is that count, so
the empty span there reads as one that holds a turn, and its longest
turn reads 0 where it is absent at every count below. The span is the
runtime's, in its end as in its opening: where two callers close one
span, each states the count at which the first of their calls ended it.
