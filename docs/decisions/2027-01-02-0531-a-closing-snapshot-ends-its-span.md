# 2027-01-02. A closing snapshot of the hosted handle ends its span of turns at its own count

`Handle::counters_closing()` of
`crates/kestrike/src/native/hosted/handle.rs` joins `Handle::counters()`
and `Handle::counters_opening()`. This entry decides what the new call
states.

**A closing snapshot ends the open span at its own count.**
`counters_closing()` is `counters()`, with its note, whose section also
ends the span of turns that the caller's opening snapshot began.

1. A closing call behind an opening one of the same caller ends the
   span at the count that it states in `poll_turns`.
2. Its `poll_longest_us` is the longest among the turns counted above
   the opening snapshot's count and up to that count. It is absent where
   none is counted there and while the turn of that count has not
   published its length in the report. At the largest count the count
   stands, and an end of the span at it would tell no turn from the next
   one: a call that finds the span open there ends nothing and states
   what `counters()` states.
3. A later closing call, with no opening snapshot between, states the
   same count. It can state a longest turn where the first stated none.
4. Where no snapshot has opened a span, the call states what
   `counters()` states.
5. The end-to-end program's adapter
   (`crates/kestrike/benches/end_to_end/adapter.rs`) takes each snapshot
   of a closing bound through the new call and keeps the first pair of
   count and longest turn that settled, so the count and the longest
   turn of a closing line are of one closing call.

Reason: a closing bound of the adapter can take more than one snapshot,
and the count and the longest turn of its line are to be of one of
them. A call that states one count at each of them gives the bound such
a pair at the first snapshot that settles.

Limits. The time of an idle turn was taken ahead of the two members
that the report (`Turns` of `handle.rs`) gained for this call and behind
them, in the cases' build of the library under the release profile,
over the simulated link: measured, and the SHA-256 of the record's file
is `4301c8a2d5c8db731ad852f282fcca1c2ad5a12e148038c7a3f790166d07b12a`.
The record is of the fold as it stood with those two members, ahead of
the cut that put its test of the span's end inside its test of the
span's opening, and nothing was measured behind that cut. Nothing was run on a
host with a device. No case runs the two lines of `hosted.rs` that map
the seam's two reads onto the handle's opening and closing calls, so no
case tells a `closing()` that maps onto the plain call. The program's
cases reach no handle whose turns a case makes, and one file of the two
calls compiled into both the program and the library's cases is
refused by two checks of the tree: the test selector refuses a library
source that loads a file from outside `crates/kestrike/src`, and
`end-to-end-inputs check` refuses a library source among the program's
inputs.
