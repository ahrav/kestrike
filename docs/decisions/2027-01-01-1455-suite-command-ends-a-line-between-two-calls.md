# 2027-01-01. The suite command ends a line that one call leaves open ahead of its chain's next call

Where a call of a stream or of a listing of the tool `suite-with-selection` has
ended, the file that it shares with the next call of the same stream or listing
holds a byte, and that file's last byte is no line feed, the tool writes one
line feed into the file and then starts the next call. Each call's first line so
starts at a line's start: in standard output, in the judged text and in the
listing's file.

This replaces one clause of the entry of 2026-12-17 in
[Decisions](../DECISIONS.md) that opens "The tool `suite-with-selection` runs
the workspace suite as streams side by side", in its item on what standard
output holds: the clause that opens "left open are the joins between the calls
of one stream and the joins inside each listing's file".

Reason: the judge reads `Killed` and `Terminated` as a cancel or timeout marker
only where the word is a whole line. A call that ended with such a word and no
line end stood on one line with the next call's first bytes, and the run was
credited. In a listing's file the same join put a footer and a header on one
line, and a sound run was refused.

- The line feed stands in the file and not in the copy. The judge reads a
  listing's file by its name, so a line feed in the copy would miss the
  listings, and the copy does not know where one call's text ends.
- It goes through the open file that the calls share, so it lands at their
  common position. No file is opened by a name for it.
- The line feed alone ends a line here, as between two streams.
- The join of the build step's two calls stays as the calls wrote it. The judge
  does not read that text.
- A line feed that cannot be written is a fault: the tool ends 1 behind a line
  that names the file, and starts no further call.

Where each call's text ends at a line feed, no byte of what the tool writes
changes.

The limit: a process that an ended call left running, and that holds the file,
can write behind the tool's look at the last byte.

The cases, in `crates/kestrike-tools/tests/suite_with_selection/mod.rs`:
`a_call_s_text_that_ends_at_no_line_end_gets_one_line_feed_ahead_of_its_stream_s_next_call`,
`a_listing_s_call_that_ends_at_no_line_end_is_ended_ahead_of_the_listing_s_next_call`
and
`a_line_feed_between_two_calls_that_cannot_be_written_ends_the_tool_1_and_starts_no_call`.
