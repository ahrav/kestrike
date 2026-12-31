# 2026-12-31. A driver's file states the polling thread's two times under form 2, whole or not at all, and the handle gives them by two calls

The repair by which a phase line and the pair's record state the CPU
time and the longest turn of the hosted client's polling thread decided
four things. No entry recorded them until this one.

They extend the entry of 2026-12-22 under "Measurement tools" in
[Decisions](../DECISIONS.md) that opens "`measure-pair lines` reads two
forms of a driver's file", which stays as it is. Three passages of it
are extended: "on lines that each hold both members and may state
`poll_turns` beside them", "One reader holds every later phase line to
the first one's form whole", and "The form's number stays 2, so the
members of the first phase line are the one mark a reader has; one
reader that refuses every half-extended file at its first line outside
the form was chosen over a distinct number with its own dispatch."

**The form of a driver's file stays at number 2.** Behind `poll_turns` a
phase line may state `poll_cpu_us`, the polling thread's cumulative CPU
time, and a closing line `poll_longest_us`, its longest turn of the
phase. `FORM` reads 2 as before, in the writer,
`crates/kestrike-tools/src/tools/measure_drive/samples.rs`, and in the
reader, `crates/kestrike-tools/src/tools/measure_pair/driven.rs`.
Reason: a client whose runtime gives no such reading writes the file it
wrote before, and `read` takes a file that states neither time with both
unknown, so a new number would mark no byte of such a file. The number
guards no earlier reader either: `edge` takes a phase line by its named
members and no other, so a `measure-pair` built before the two times
takes a line that states either as no phase line of the form and
refuses the file.

**A file that states the two times on some phase lines and not on
others is refused whole.** In a file of which any phase line states
`poll_cpu_us` or `poll_longest_us`, each opening and closing line of
`load`, `steady` and `saturation` states `poll_cpu_us` and each of their
closing lines `poll_longest_us`. A phase whose two lines state equal
counts of turns counted no turn: its closing line states no longest
turn, and one stated there is refused. A closing line's `poll_cpu_us`
stands at or above its opening line's, in a phase and in the read-back's
pair. `timed` of `driven.rs` holds a file to this behind its last line,
behind the form's own refusals and behind the counts of turns, and
`read` refuses the file at the first phase line, in the file's order,
that breaks it: `measure-pair lines` ends at exit 1 with no line and no
record. Reason: the number stays 2, so the lines are the one mark of
what a file's client reads, and one time on one line says that the
client's runtime gives the times. Of the record of a run that drives
such a client `verification/measurement/targets/value-rules-io2-served.md`
asks the CPU time and the longest turn for each phase, and a file that
lacks one at a bound cannot give that record. The reader refuses it as
the entry of 2026-12-22 refuses a file that states counters on some
phase lines alone, and writes no record with a reading missing where
one failed.

**The record's member `poll` names the span of a longest turn by one
fixed word.** For a driver's file whose phase lines state counters the
record of `--record` holds `poll` behind `counters`: for each of the
three phases `cpu_us`, the closing line's `poll_cpu_us` less the opening
line's, `turns`, the same difference of `poll_turns`, and `longest_us`,
the closing line's `poll_longest_us`. A difference is `null` where
either line states no such reading or the later is the lower, and the
longest turn where the closing line states none: a reading that was not
taken is never 0. Behind the phases stands `longest_span` with the word
`turn-call` (`poll` and `LONGEST_SPAN` of
`crates/kestrike-tools/src/tools/measure_pair/record.rs`). Reason: the
rule file asks the three readings of the record for each phase, and the
record is read apart from the guides. The word says in the record itself
what a longest turn spans: the call of one turn of the polling thread,
from the turn's own time to one reading of the same clock at the call's
return. It holds no recovery of the port, no look at the port and no
wait between two turns, and it is no bound on the wait of a datagram.

**The handle gains two calls, and a turn pays for one of them.**
`Handle::counters_opening()` is `Handle::counters()` whose section also
opens a span of turns at the snapshot's own count, and the snapshot's
member `poll_longest_us` is the longest turn among the turns counted
above that count. `Handle::poll_cpu_us()` reads the polling thread's CPU
time from that thread's own CPU-time clock, whose id the thread names in
the shell for the life of its body
(`crates/kestrike/src/native/hosted/handle.rs`, with the turn's closing
reading and the thread's frame in `runtime.rs` beside it). For the
longest turn a turn pays one reading of the clock at its return, one
section of the report's lock, a compare, and one or two stores
(`Shell::turned`). For the CPU time a turn pays nothing: no turn reads
that clock and no turn takes its lock. Reason: a measuring program
states both readings for each phase, and the runtime alone can give
them. A thread times its own turns alone, and a span opened in the
section that reads the count lets one snapshot state the count and the
longest turn for one range of turns. The runtime alone knows which
thread turns its poll, so the handle reads the clock that this thread
named, inside a section of the lock under which the name is written and
taken back, and no time of another thread of the process is in the
reading. The C record keeps its layout: the boundary names
`poll_longest_us` as a member the record does not map
(`crates/kestrike/src/native/hosted/boundary/calls.rs`).

Limits: this entry records what the code holds and changes none of it.
No run was made for it, and it states no measured figure.
