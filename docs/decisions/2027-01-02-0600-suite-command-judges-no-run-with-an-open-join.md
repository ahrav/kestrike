# 2027-01-02. The suite command judges no run in which a call ended inside a line

Where a call of a stream or of a listing of the tool `suite-with-selection` has
ended, the last call of its stream or listing or not, and the file that the
calls of that stream or listing share holds a byte and ends at no line feed, the
tool gives the run no verdict. It runs every call and prints each stream's text
all the same. It starts no judge, writes no report, and writes one line on
standard error for each such call, which names the stream or the listing, the
call and the file. Its closing line says that the judge gave no verdict, and it
ends with the suite's or a listing's status where one is above 0, and else with
4, the status of a refused run.

The joins themselves stay as the entry of 2026-12-17 in
[Decisions](../DECISIONS.md) has them: the tool writes no byte between two calls
of one stream or of one listing, in no file. The line feed of that entry behind
the text of a stream that is not the last stays as well. A text that gets it
ends inside a line, so it now stands in a run with no verdict, where it keeps
the next stream's first line at a line's start on standard output; in a judged
text it stands only behind bytes that a process which a call of the stream
left running wrote behind the tool's look.

Reason: cargo and the test programs end their text at a line feed, so a call that
ends inside a line is one whose text can have lost bytes. What is left can read
as the text of another run, and no reader of the joined text can tell. The last
call of a stream or of a listing can lose bytes as every other call can, and the
stream `tools` holds one call.

- A listing that lost nine names and the last digit of its count reads as a
  listing of one test. The nine are then asked for by nothing.
- A run whose header lost a letter and whose end lost its line feeds reads as the
  run of another program, whose own cases never ran.
- Of a failed run the header alone can be left. The next call's run of the same
  target is then the only one.
- `Terminated` at the end of a call is a cancel marker where it is a whole line.
  On one line with the next call's first bytes it is none, and neither is the
  one letter that is left of it behind the last call of the last stream.

Rejected:

- One line feed into the shared file ahead of the next call. It ends the line and
  keeps the loss out of sight: each of the first three texts is then credited.
- The raw join alone, judged. It refuses the first two, for a line that the judge
  cannot read and not for what happened, and credits the failed run and the
  cancel marker.
- The look ahead of a chain's next call alone. The last call of a listing, the
  last call of a stream and the one call of the stream `tools` are then judged as
  they stand: the listing of one test, the other program's run and the cut
  marker are each credited.
- An end at the first such call. A long run would be lost to a person who looks
  for a failed test in it.

What is given up: a sound run whose call lost its last line feed and nothing else
is refused, and has to run again. So is a run of a test program that ends its own
text inside a line. No target of this workspace does so: libtest and rustdoc end
their text at a line feed, and so do the four targets with a harness of their own,
`sim_launch`, `custody`, `sim_worker` and `host`, in a run and in both listings.

The limit: a process that an ended call left running, and that holds the file,
can write behind the tool's look at the last byte. A loss that leaves a line
feed at the end is seen by nothing here. And behind a call that left a line open,
a next call that writes nothing is named too, since the file still ends inside
that line.

The cases, in `crates/kestrike-tools/tests/suite_with_selection/mod.rs`:
`a_stream_s_call_that_ends_inside_a_line_ahead_of_the_next_call_leaves_the_run_unjudged`,
`a_listing_s_call_that_ends_inside_a_line_ahead_of_the_next_call_leaves_the_run_unjudged`
and `a_chain_s_last_call_that_ends_inside_a_line_leaves_the_run_unjudged`.
