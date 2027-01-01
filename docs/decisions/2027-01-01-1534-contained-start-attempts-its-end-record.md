# 2027-01-01. A `kestrike-client` start that is contained where it did not come up publishes its `end` record on its polling thread, by a record write that asks the allocator for nothing

A `kestrike-client` start that did not come up and whose network function
is not shown stopped is contained: its polling thread tells the
containment and parks, its starter parks on that notice, and the process
stays, because the device may still write memory the process would hand
back at its exit. The entry of the same day on refused memory behind the
environment's stage
(`2027-01-01-0306-refused-memory-behind-the-environment-stage.md`) took
the `end` record away from that road: the record's attempt asked the
allocator, and a refused allocation ends the process. This entry returns
the record. It is built with this change.

**The decision.** The polling thread of such a start publishes the start's
`end` record behind the containment's notice to the starter, which is no
line of an operator's, and ahead of its own park,
and from the environment's probe to the park nothing asks the allocator
for the record, nor does either thread ask it for anything from the asking on.
The record names the stage that refused and the stage the release
is held at as a start that returns names them, reads `ready=false`,
`third=unread` and `ok=false`, and holds the start's run and the time of
each stage that completed. It is the record's present format, read by the
one reader. Whatever the attempt at the record answers,
the thread parks, the process stays and the mark of the boot stands;
what the attempt leaves in the state directory is said below.

**Reason.** The record is the one word such a start leaves that names its
run and its stages, and the admission of a later start holds that start
off by a record that names a held stage, in every boot. Without it, once
the parked process is gone, by a signal or by its unit's timeouts, only
the mark of the boot refuses a start, and only over the same mappings'
directory in the same boot.

**This replaces**, in the entry named above, the section "Where the asking
answers no: a start that did not come up is contained and publishes no
end record": its statement that such a start publishes no `end` record,
its paragraph on what changes for an operator, its ground that the
record's attempt cannot be had on that road, and its paragraph "The
sentence this replaces", which names this writer as owed. The sentence
that paragraph replaced, of the entry of 2026-12-27 in
`docs/DECISIONS.md`, holds again for a start whose record's rename was
made: "A start that parks on these arms keeps its arena mapped and its
registration standing where one was made, and its `end` record names
`PortStop` as held, so a later start in that state directory is refused
until the record is removed". What that section says of the containment
itself stands: the polling thread tells the containment through the shell
and parks with the line of a function in reach, the starter reads the
notice and parks, and from the function's answer to the park the start
asks the allocator for nothing. What stays of a start that came up stands
as well: it makes its attempt at its record on its starter's thread.

## How the record is formed

**Whatever the record asks of the allocator, it asks ahead of the start's
first stage.** The environment's probe turns the network function on, and
from there until the function is shown stopped a refused allocation ends
the process over a device that can still write its memory. So the start
sets aside, ahead of its first stage (`SetAside`,
`crates/kestrike/src/native/hosted/set_aside.rs`): room for one record of
the most bytes a record holds, a second descriptor of the state
directory, and the record's verdict, read by the record's own rule. A
start that is not ready and reads no third count meets no rule for 0,
whatever stage refuses it and wherever its release is held. From the
probe on the start takes nothing for the record as it goes on, and a
start that came up reaches no call of it.

Behind the containment's notice the polling thread writes the record
into that room from what stands by then: the start's own facts, the
counts its observer holds, which it borrows under their lock, the stage
that refused, the stage held and the stages' times. It gives the lock
back ahead of the write's first step. The start's observer keeps each
count where it stands and copies none: where the release begins it fills
the second count only where none is taken yet, which the runtime tells
every start behind its port's stop, as a section below states.

**One list of pairs.** An end record's pairs are one list
(`Pairs::each`, `crates/kestrike/src/native/hosted.rs`), whose keys and
values write themselves with nothing asked of the allocator. The
starter's record collects that list into the owned pairs it always held,
and a contained start writes it into the room. A count, the
environment's share and what stayed out are each one value type for
both, and the difference of two counts is one function for the verdict
and for the record. No record changes a byte by it.

An earlier form of this work set the pairs aside as owned strings and
formed them again behind each count the observer read. Two of those
reads stand behind the probe and ahead of any stop, so it was dropped:
it asked the allocator where a refusal ends the process with nothing
asked of the function and nothing parked.

**Nothing stands in the state directory ahead of the containment.** What
is set aside is memory of the process and one descriptor. So a start that
comes up publishes its own record by the writer it had, and a start whose
process ends ahead of its containment leaves the state directory as it
would have without this change: the next boot's start is admitted to it.

## How the record is written

`Mappings::write_bytes_unowned` (`crates/kestrike/src/bind/mappings.rs`)
takes the steps of `Mappings::write_bytes_in` in their order: an unnamed
file in the state directory, its mode, its bytes, its sync, its link at
the staging name, the look at that name, the rename onto the record's
name, the look at the record's name and the directory's sync. It forms
the record's name and the staging name as C strings in its own frame,
answers a refusal with `false`, and forms no text and boxes no cause. The
file has no name until it is written and synced.

**What an attempt leaves, in four parts, where no other actor changes
the state directory's entries meanwhile.** The writer answers `true` for
a verified installation with a synced directory: a look at the record's
name showed the written file there, and the directory's sync behind the
rename answered. A record is seen under its name from its rename on,
also where the unlock, that look or the directory's sync then fails: the
answer is `false` beside a whole record, and the admission of a later
start reads it. A record is durable only where the directory's sync
answered for the rename; one that is seen and not confirmed need not
outlast a crash of the host. A step that fails ahead of the rename
leaves the record's name as it stood. The cleanup of the staging name is
one attempt and best effort: it unlinks that name where a look of its
own shows that the name links the write's file, and where the look or
the unlink fails the staging file stands. The custody is the same in
each: the thread parks and the process stays. A start whose state
directory gave no second descriptor ahead of its stages attempts no
record.

This is a second writer of the replacing form beside
`Mappings::write_bytes_in`, which every other record keeps. Reason for
the second: the first copies each name and forms the texts of its
refusals, which its callers and their cases read, and a start on this
road can do neither.

**A debt.** The writer makes four of its steps, the link, the look, the
rename and the unlink, through functions that take their names as C
strings (`crates/kestrike/src/bind/mappings/named.rs`), beside the
methods of `HeldDirectory` that make the same calls behind a copy of each
name. The bind module therefore holds `linkat`, `renameat` and `unlinkat`
in two files. The four move into `crates/kestrike/src/bind/held_directory.rs`,
with the present methods calling them, in a change of its own.

## Where the write can wait, and who waits on it

The containment is told ahead of the record's first step. By then the
starter has its answer and parks by itself, so no step of the record
holds it. The writer bounds no step: the open of the unnamed file, the
write, either sync, the link, each look, the rename and the cleanup's
unlink can wait on the file system. A step that never returns holds the
polling thread where its park would hold it, with the process, its
memory and its locks; the line of a function in reach then stays
unwritten, and the starter's line stands. That line shows neither a
record published nor one missing: the starter can attempt it ahead of
the record's first step, while the polling thread stands in a step, and
behind the record's rename. The polling thread blocks the
signal of the file size limit from its first act on, so a write at that
limit fails as a step.

## A later start behind the end of the contained start's process

Where the record names a held stage, the admission refuses every later
start over that state directory by the record's line, ahead of its read
of the mark: over the same mappings' directory, over another mappings'
directory in the same boot, and on a host that shows another boot's ID.
That is the admission's answer to every whole record that names a held
stage, and this entry changes nothing of it: it changes that such a
record stands. The mark keeps its place behind the record's read: once
the owner of the host's containment has removed the record, the mark
refuses a start over the same mappings' directory in the same boot.

The entry named above pinned, by a case, the admissions over another
mappings' directory and in a later boot behind a contained start, and
named them a known loss that this writer owes. Behind a start whose
release is held they are refused now, and that case holds them so
(`native::hosted_tests::boot_mark::a_start_behind_the_end_of_a_contained_start_s_process_is_held_off_by_its_end_record_where_that_names_a_held_stage`);
behind a release that ran to its end they stay, and the same case pins
them.

**Two losses stay, and the case, the bind runbook and the client host's
page say
so.** A start whose release ran to its end leaves a record that reads
`held=none`, as the next section states, and a start whose attempt left
no record under the record's name leaves none. Behind the end of either
start's process the mark alone refuses a later start, and only over the
same mappings' directory in the same boot: a start over the same state
directory with another mappings' directory is admitted, and so is a
start in a later boot, a boot that a kexec began among them, under which
the device was not reset. The operator's rule of the bind runbook holds
the host there, and the program does not.

## A failed initialization reads `held=none`

A start whose environment's stage refused behind its probe, a failed
native initialization among them, holds no port. Its release ran to its
end ahead of the asking, so its record reads `failed=Environment` and
`held=none`, as it read before the containment took the record away. The
admission bars on a record that names a held stage, so this record bars
no later start: behind the end of such a start's process, a start over
the same state directory with other mappings in the same boot, and one
behind another boot's ID, are admitted. A bar for this arm would have
`held` name a stage where every release stage ran, or a word of its own,
and would change what `check`, the admission and the runbook answer for
it; it is left to a ruling of its own (the work
`bar-behind-a-failed-initialization`).

## The word that a release begins stands behind the port's stop, for every start

The entry named above moved the observer's word that a release begins
behind the port's stop for a start that did not come up, and kept it
ahead of that stop for a start that came up. **This replaces its
sentence "A start that came up is told where it was."** Every start is
told behind its port's stop, where that stop ran to its end, and none
where it did not (`Timed::stop`,
`crates/kestrike/src/native/hosted/runtime.rs`).

A start comes up in its polling thread's eyes before its starter has
read that word. Where a turn unwinds in between, the release begins with
no second count read, and the client program's observer, told ahead of
the stop, read it there: the reader lists a directory and fills a map
between the containment and the port's stop, where a refused allocation
ends the process with the function in reach. Behind the stop the read
stands where a start that did not come up has it, with everything else
the start acquired still held.

What such a start holds for its second count: its starter's own read
behind the start's return, where that came first; else the polling
thread's read behind the port's stop; else none, where that stop is not
shown and the starter read none. The starter's read stays as it was, and
the release waits for no starter. Such a start publishes no end record,
as before: its starter returns on the containment's notice and parks. A
`ready` record that it publishes behind a late read of the success holds
the count that stands by then.

The case is
`native::hosted::runtime_tests::observer_told::a_start_that_came_up_and_whose_first_turn_unwinds_reads_its_second_count_behind_its_port_s_stop`.

## What this entry leaves as it is

No end of the process on a failed start's road with the function in
reach; the mark of the boot, its bytes, its writer, its lift and its
place behind the record's read; a start that came up, which goes on
attempting its record on its starter's thread; the admission's answer to
a whole held record and to one it cannot read; the one reader and the
record's format; the removal of a held record by the escalation owner
alone; and the two park lines.

The cases run over the scripted stages and a scripted function. No run on
a device stands behind this entry, and it holds no measured figure.
