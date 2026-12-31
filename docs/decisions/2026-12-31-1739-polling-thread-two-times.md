# 2026-12-31. A driver's file states the polling thread's two times under form 2, at each bound of its three phases or on no line, and the handle gives them by two calls

The repair by which a phase line and the pair's record state the CPU
time and the longest turn of the hosted client's polling thread decided
four things. No entry recorded them until this one.

They extend the entry of 2026-12-22 under "Measurement tools" in
[Decisions](../DECISIONS.md) that opens "`measure-pair lines` reads two
forms of a driver's file", which stays as it is. Four passages of it
are extended: "on lines that each hold both members and may state
`poll_turns` beside them", "One reader holds every later phase line to
the first one's form whole", "so does a file of either form whose
header's `members` name `poll_turns`", and "The form's number stays 2,
so the members of the first phase line are the one mark a reader has;
one reader that refuses every half-extended file at its first line
outside the form was chosen over a distinct number with its own
dispatch."

**The form of a driver's file stays at number 2.** Behind `poll_turns` a
phase line may state `poll_cpu_us`, the polling thread's cumulative CPU
time, and a closing line `poll_longest_us`, its longest turn of the
phase. `FORM` reads 2 as before, in the writer,
`crates/kestrike-tools/src/tools/measure_drive/samples.rs`, and in the
reader, `crates/kestrike-tools/src/tools/measure_pair/driven.rs`.
Reason: a client whose runtime gives no such reading writes the file it
wrote before, and `read` takes a file that states neither time with both
unknown, so a new number would mark no byte of such a file. One refusal
is new under the old number: `headed` refuses a header whose `members`
name `poll_cpu_us` or `poll_longest_us`, whatever number the member
holds and also where no phase line states a time, as the entry of
2026-12-22 refuses one that names `poll_turns`, since each of the three
belongs to a phase's bound. So a file that read before reads as before
where its header names neither. The number guards no earlier reader
either: `edge` takes a phase line by its named members and no other, so
a `measure-pair` built before the two times takes a line that states
either as no phase line of the form and refuses the file.

**A file that states a time on one phase line states the two times at
each bound of its three phases, or is refused whole.** In a file of
which any phase line states `poll_cpu_us` or `poll_longest_us`, a line
of the read-back's pair among them, each opening and closing line of
`load`, `steady` and `saturation` states `poll_cpu_us` and each of their
closing lines `poll_longest_us`. The read-back's two lines need state
neither time. Two lines of one section that state equal counts of turns
counted no turn: the section's closing line states no longest turn, and
one stated there is refused, in the read-back's pair as in a phase.
Where both lines of a section state `poll_cpu_us`, the closing
line's stands at or above the opening line's, in a phase and in the
read-back's pair. No order is held between two sections: a CPU time
that stands under the one of the section ahead of it is taken. `timed`
of `driven.rs` holds a file to this behind its last line, behind the
form's own refusals and behind the counts of turns, and `read` refuses
the file at the first phase line, in the file's order, that breaks it:
`measure-pair lines` ends at exit 1 with no line and no record. Reason:
the number stays 2, so the lines are the one mark of what a file's
client reads, and one time on one line says that the client's runtime
gives the times. Of the record of a run that drives such a client
`verification/measurement/targets/value-rules-io2-served.md`
asks the CPU time and the longest turn for each phase, and a file that
lacks one at a bound of a phase cannot give that record. The reader
refuses it as the entry of 2026-12-22 refuses a file that states
counters on some phase lines alone, and writes no record with a reading
missing where one failed.

**The record's member `poll` names the span of a longest turn by one
fixed word.** For a driver's file whose phase lines state counters the
record of `--record` holds `poll` behind `counters`: for each of the
three phases `cpu_us`, the closing line's `poll_cpu_us` less the opening
line's, `turns`, the same difference of `poll_turns`, and `longest_us`,
the closing line's `poll_longest_us`. In a record `turns` is a number
for each phase, since `read` refuses a file whose phase line lacks its
count or whose count fell. `cpu_us` and `longest_us` are `null` for each
phase of a file that states neither time, and `longest_us` is `null` for
a phase that counted no turn. A reading that was not taken is never 0,
and a CPU time that does not move over a phase is a reading and is
stated as 0. The member is `null` for a file of the earlier form, whose
phase lines state no counters. Behind the phases stands `longest_span`
with the word `turn-call` (`poll` and `LONGEST_SPAN` of
`crates/kestrike-tools/src/tools/measure_pair/record.rs`). Reason: the
rule file asks the three readings of the record for each phase, and the
record is read apart from the guides. The word says in the record itself
what a longest turn spans: the call of one turn of the polling thread,
from the turn's own time, which the thread reads as the turn takes the
table's work, to one reading of the same clock that the turn makes as
its last act, behind its publication and its wakes and ahead of the
section of the report's lock that folds the length into the maximum. It
is wall time on the runtime's clock. It holds no wait for the table's
lock ahead of the turn's time, no wait for the report's lock at that
fold, no recovery of the port, no look at the port and no wait between
two turns, and it is no bound on the wait of a datagram.

**The handle gains two calls, and a turn pays for one of them.**
`Handle::counters_opening()` is `Handle::counters()` whose section also
opens a span of turns at the snapshot's own count. From that call on a
snapshot's member `poll_longest_us` is the longest turn among the turns
counted above that count, until another call opens a span; the opening
snapshot itself states the longest turn of the span that stood until
it. The member is `None`, and never 0 in a missing reading's place,
where no snapshot has opened a span, where no turn has been counted in
the span and where the last counted turn has not returned. The span is
the runtime's and no handle's: a second caller that opens one ends the
first caller's. `Handle::poll_cpu_us()` reads the polling thread's CPU
time from that thread's own CPU-time clock, whose id the thread names in
the shell for the life of its body
(`crates/kestrike/src/native/hosted/handle.rs`, with the turn's closing
reading and the thread's frame in `runtime.rs` beside it). For the
longest turn a turn pays one reading of the clock as its last act and,
behind that reading and outside the turn's length, one section of the
report's lock, a compare, and one or two stores (`Shell::turned`). For
the CPU time a turn pays nothing: no turn reads that clock and no turn
takes its lock. Reason: a measuring program states both readings for
each phase, and the runtime alone can give them. A thread times its own
turns alone, and a span opened in the section that reads the count lets
one snapshot state the count and the longest turn for one range of
turns. The runtime alone knows which thread turns its poll, so the
handle reads the clock that this thread named, inside a section of the
lock under which the name is written and taken back, and no time of
another thread of the process is in the reading. The C record keeps its
layout: the boundary names `poll_longest_us` as a member the record does
not map (`crates/kestrike/src/native/hosted/boundary/calls.rs`).

Limits: this entry records what the code holds and changes none of it.
No run was made for it, and it states no measured figure.
