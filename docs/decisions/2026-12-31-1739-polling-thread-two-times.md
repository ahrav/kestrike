# 2026-12-31. The pair's reader accepts a driver's file that states the polling thread's two times under form 2, the CPU time at each bound of its three phases and the longest turn at the close of each phase that counted a turn, or neither on any line, and the handle gives them by two calls

The repair by which a phase line and the pair's record state the CPU
time and the longest turn of the hosted client's polling thread decided
four things. No entry recorded them until this one.

They extend the entry of 2026-12-22 under "Measurement tools" in
[Decisions](../DECISIONS.md) that opens "`measure-pair lines` reads two
forms of a driver's file", which stays as it is. They stand beside
[the decision on the count of poll turns](2026-12-31-0930-driver-file-poll-turns.md):
where the entry says that a phase line "may state `poll_turns`", that
decision asks the count at both bounds of each of the three phases of a
file that states counters. Four passages of the entry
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

**A file that states a time on one phase line states the CPU time at
each bound of its three phases and the longest turn at the close of
each of them that counted a turn, or is refused whole.** In a file of
which any phase line states `poll_cpu_us` or `poll_longest_us`, a line
of the read-back's pair among them, each opening and closing line of
`load`, `steady` and `saturation` states `poll_cpu_us`. The closing
line of each of the three states `poll_longest_us` as well where its
count of turns stands above its opening line's. No opening line states
`poll_longest_us`, in such a file or in any other. `edge` of `driven.rs`
takes an opening line that states one as no phase line of the form, and
`read` refuses the file there. The read-back's two lines need state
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
client reads. A time on a line says that the client's runtime gave that
reading at that bound. Of the record of a run that drives a hosted
client `verification/measurement/targets/value-rules-io2-served.md`
asks the CPU time and the longest turn for each phase. A file that
lacks the CPU time at a bound of a phase, or the longest turn at the
close of a phase that counted a turn, cannot give that record. The
reader refuses it as the entry of 2026-12-22 refuses a file that states
counters on some phase lines alone. So no record is made from a file
that states a time on one line and lacks a time that the rule asks on
another. The rule holds a file to completeness and detects no failed
reading by itself. The writer states a supplied CPU time at either bound
and a supplied longest turn at a close alone (`Counted` of
`samples.rs`). A hosted
client's CPU time is absent while the polling thread has no clock
named, as a thread whose clock has no id never has, and where the named
clock gives no reading (`Clocked::over` of `runtime.rs`,
`Handle::poll_cpu_us` of `handle.rs`). A file whose client gave no
reading of either time at any bound states neither time on any line,
and `timed` takes it with both unknown. Such a file does not tell a run
whose readings all failed from a client whose runtime gives none.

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
table's work, to one reading of the same clock that the turn makes
behind its publication, its wakes and its count of the reports that the
table refused. Behind that reading, and in no turn's length, the call
folds the length into the maximum in a section of the report's lock. It
then chooses the thread's period and returns the time to which the
thread waits at the latest (`turn` of `runtime.rs`). A pass that finds
admission closed returns ahead of the driver's turn and is no counted
turn. It makes no report and folds no length. A turn's length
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
the span and where the last counted turn has not published its length.
The span is
the runtime's and no handle's: a second caller that opens one ends the
first caller's. `Handle::poll_cpu_us()` reads the polling thread's CPU
time from that thread's own CPU-time clock, whose id the thread names in
the shell for the life of its body where the host gives the thread one
(`crates/kestrike/src/native/hosted/handle.rs`, with the turn's closing
reading and the thread's frame in `runtime.rs` beside it). The call
answers `None`, and never 0, while no clock is named: ahead of the
thread's polling body, from the body's end on, and for the whole life
of a thread whose clock has no id. It answers `None` as well where the
named clock gives no reading. For the longest turn a turn pays one
reading of the clock, which it makes behind its publication, its wakes
and its count of refused reports. Behind that reading and outside the
turn's length it pays one section of the
report's lock, a compare, and one or two stores (`Shell::turned`). For
the CPU time a turn pays nothing: no turn reads that clock and no turn
takes its lock. Reason: the two calls make both readings available, and
the runtime alone can give them. A thread times its own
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

2027-01-02. [The decision on a closing snapshot](2027-01-02-0531-a-closing-snapshot-ends-its-span.md)
gives the handle a third call of the counters, `Handle::counters_closing()`,
and changes one order that this entry states. Where the entry says of a
turn that the call folds the length and "then chooses the thread's
period and returns the time to which the thread waits at the latest",
the turn now chooses the period and that time first, then makes its
second reading of the clock and folds the length, and hands the time
back: the same value, with the reading and its fold as the last act of
the call. Every other sentence of this entry stands as it reads.
