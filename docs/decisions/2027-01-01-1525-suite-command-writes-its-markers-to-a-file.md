# 2027-01-01. The suite command writes each cancel and timeout marker to a work file as it finds it

The tool `suite-with-selection` writes each cancel or timeout marker that it
finds in a stream's standard-error file to a work file of its own,
`markers.txt`, and copies that file in pieces to the judged text behind the
last stream's text. It kept one string for each marker until the last stream
had ended, and nothing bound their count or their bytes.

This adds to the entry of 2026-12-17 in [Decisions](../DECISIONS.md) that opens
"The tool `suite-with-selection` runs the workspace suite as streams side by
side": what the judge reads of a marker is unchanged.

- The file holds the judged text's bytes: a line feed, the line and a line feed
  for each marker. The judged text is the same byte for byte.
- An escape character of a marker is replaced while the line is written, so no
  expanded copy of the line is built.
- The tool asks the judge's own rule for one line, `Line::read` of
  `crates/kestrike-tools/src/selector/summaries.rs`, whether a line is a marker.
  `parse_summaries` reads each line of a run through that function. The tool
  called `parse_summaries` for each line before, which built a copy of the line
  and the text of its refusal.
- A failed write to the file is a fault: the tool ends 1 behind a line that
  names the marker lines, and starts no listing.

What the tool holds for the markers ahead of the judge's read is one line of a
standard-error file at a time, in two copies at most. A line holds no more
bytes than the selector takes of an input, as before.

Not covered: the judge then reads the judged text whole, within the selector's
bound on an input.
