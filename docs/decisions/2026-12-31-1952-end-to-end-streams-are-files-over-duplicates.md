# 2026-12-31. `kestrike-end-to-end` writes its lines and its sentences through files over duplicates of descriptors 1 and 2

From 2026-12-31 the program's two streams are files over duplicates of
descriptor 1 and of descriptor 2 (`streams` of
`crates/kestrike/benches/end_to_end/program.rs`), in the form the
command of `measure-drive` prints its text by
(`crates/kestrike-tools/src/tools/measure_drive/command.rs`). A
descriptor that gives no duplicate, as a closed one, gives a stream that
answers each write with the duplicate's refusal.

Before, the program wrote through the standard library's handles of its
standard streams, which take a write to a descriptor that is closed or
open for no writing as done. A run could then end at status 0 with its
lines lost, the `statuses` lines and the digest of the samples file, or,
under `load`, with the sentence of its stop lost. Such a write now
returns its error. A line that is not written whole ends the run at
status 1 with the sentence the program had for it, and a sentence that
the error stream does not take leaves no status 0, as the program's
rules already said of a stream that refuses.

Reason: the launcher of a measured run reads the samples file's digest
from the program's lines and the run's end from its status, so a status
0 stands for lines that were written.

Limits: the two streams are unbounded as before, so a stream that blocks
holds the program at that write. The driver's lines of the load's
progress go through the standard library's handle of standard error, as
a best effort that the driver's text states, and the answer of a version
word is the library's and is written as the library writes it. The case
`a_standard_stream_that_takes_no_write_ends_the_run_at_status_1` runs
the program's body over the cases' double in a child of its own, with
descriptor 1 open for reading alone, then under `load` with descriptor 2
open for reading alone, then with descriptor 1 closed. No run with a
hosted client on a device was made for this entry.

**Amended 2027-01-02.** Of the limits above, the clause "The driver's
lines of the load's progress go through the standard library's handle of
standard error, as a best effort that the driver's text states" does not
hold in the tree that joins main, and this stands in its place. The
thread that runs the load writes no line of the load's progress: the
driver forms each line there and hands it to its writer, the thread
`load-progress` (`Progress` of
`crates/kestrike-tools/src/tools/measure_drive/driver.rs`), which writes
it to a duplicate of standard error of its own, as a best effort that the
driver's text states. The program's two streams take none of those lines.
Reason: this entry was written on a branch that main had not joined, and
on main the driver hands its lines to that writer.
