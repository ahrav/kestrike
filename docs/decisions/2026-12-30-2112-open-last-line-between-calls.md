# 2026-12-30. End an open last line between two calls of one file

The tool `suite-with-selection` writes one line feed between two calls
of one stream, and between the two calls of one listing, where the
first leaves its last line open (`Shared::line_ended` of
`crates/kestrike-tools/src/tools/suite_with_selection/mod.rs`). This
replaces the clause of the entry of 2026-12-17 on that tool in
[Decisions](../DECISIONS.md) that opens "left open are the joins
between the calls of one stream and the joins inside each listing's
file".

The calls share one file, open for appending. Once the tool has read a
call's end, and ahead of the next call's start, it writes the line feed
there where the file holds a byte and its last byte is no line feed. It
reads that byte through an open of its own for reading, which it makes
ahead of the first call through the entry of the calls' descriptor and
not by the file's name. A file with no byte, a file that ends at a line
feed, a file's last call, and a call behind which a recorded stop starts
no further one get none. The build step's file gets none either: its
text is printed and not judged. The file is open for appending because a
call can append through an open of its own, which moves the file's end
and not the position that the calls share: the line feed and the next
call's text would then overwrite what it wrote.

Reason: the judge reads `Killed` and `Terminated` as a cancel or timeout
marker only where one of them is a whole line. A call that ended with
such a word and no line end hid it on one line with the next call's
first bytes, and a run that the judge refuses was credited. In a
listing's file the same join lost a footer or a header, and a sound run
was refused.

What a caller sees: the line feed at such a join on standard output, and
on standard error where a listing that ends above 0 is printed there.
Where the last byte cannot be read or the line feed cannot be written,
the tool ends 1 behind the line `suite-with-selection: cannot read <the
file>: <error>` or `suite-with-selection: cannot write <the file>:
<error>`.

Left open: a process that an ended call left running and that holds the
file can write behind the tool's look at its last byte. The entry of
2026-12-17 says that a parent of the work directory whose path does not
resolve is refused with one line. That line spans more than one where
the path itself holds a line feed.
