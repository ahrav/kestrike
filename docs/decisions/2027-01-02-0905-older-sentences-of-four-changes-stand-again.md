# 2027-01-02. The older sentences of four landed changes stand again, each with a notice of one input on which the code does not keep it

The ruling was made in place of the repository's owner. Four changes that
landed between 24 and 31 December 2026 each put a sentence that promises
less in the place of one that promised more. No reader who wrote neither
text had judged the pair, and no promise is weakened while a run is under
way. So each older sentence stands again at its place, byte for byte as it
stood at the first parent of the change that replaced it. Directly behind
it stands a notice, and behind the notice the newer sentence stays, byte
for byte. The change is of words alone: no line of code changes, and of a
program's output only the help of `kestrike-soak`, which prints the three
sentences, their notices and the newer sentences of its text.

## The form of a notice

A notice holds four things and no fifth: the words `NOT KEPT`; one whole
input, with each member that decides the outcome; what the code of this
tree does on that input; and the full name of the case that shows it. A
notice gives no leave. The older sentence is the promise, and the notice
tells a reader one input on which a run of the named case shows the code
doing otherwise. It says nothing of any other input, and it withdraws,
limits and explains no word of the older sentence. The newer sentence
behind a notice stays as it stood. Where it says less than the older
sentence, the older sentence binds: the newer one states what the code
does and grants nothing that the older one forbids.

## Where the older sentences stand again

1. The takes of a deadline's collection of the soak. Eleven sentences, in
   three files: the help text `crates/kestrike/help/kestrike-soak.txt`;
   `docs/runbooks/failover/RB-bind-volume.md`, whose revision is 193 with
   this change; and the doc comments of `Soak::collect_ready` and
   `Soak::take` in `crates/kestrike/src/soak/mod.rs`. Four clauses of a
   decision entry belong to the same matter and stand under the next
   heading.
2. The log of the environment's initialization at a start through the C
   interface. One sentence, in two files: the head comment of
   `crates/kestrike-c/include/kestrike.h` and the paragraph on threads of
   `docs/agents/c-interface.md`. Only the header's comment changes, and
   the version's number stays.
3. The library's name and its generation. One sentence in the head text
   of `crates/kestrike-c/build.rs` and one in the list on the library's
   build of `docs/agents/c-interface.md`.
4. The crash of an absent Quint declaration under the check of the saved
   join. One sentence of a decision entry, which stands under its own
   heading below and in no other file.

## The two notices of the soak's takes

Eight of the eleven sentences, and three of the four clauses, say that no
take releases a submission, or that no take releases the second read that
a take can write. Their notice:

> NOT KEPT on this input: the simulated disk behind the driver of the case
> named below, which leaves no submit unrung and hands over one completion
> a pick;
> three reads of one command each, the first's completion posted, the
> next's posted with its bytes corrupted, the last's command held at the
> device; the poll at the last of their deadlines; and the device
> finishing what it has at the soak's next reading of its clock behind the
> first take. The first take fails the corrupted read at its check and
> writes that read's second read, the device ends that command at that
> reading, and the second take applies its terminal. Shown by the case
> `soak::monitor_tests::a_take_s_second_read_ends_within_the_takes_on_a_driver_that_does_not_defer_and_spends_the_further_take`.

Three of the eleven sentences, and the fourth clause, say that a read
whose command the collection's poll wrote ends `Stalled`. Their notice:

> NOT KEPT on this input: the simulated disk behind the driver of the case
> named below, which leaves no submit unrung and hands over one completion
> a pick; a
> read of two commands whose first command's completion is posted, a read
> of one command posted behind it, and a third read whose command the
> device holds; the poll at the first read's deadline; and the device
> finishing what it has at the soak's next reading of its clock behind the
> first take. The poll takes the first buffer and writes the read's second
> command, the device ends that command at that reading, and a take takes
> its completion and credits the read, which does not end `Stalled`. Shown
> by the case
> `soak::monitor_tests::a_command_the_poll_at_a_deadline_writes_ends_within_the_takes_on_a_driver_that_does_not_defer_and_a_take_credits_its_read`.

The second case is new with this change and stands beside the first in
`crates/kestrike/src/soak/monitor_tests.rs`. It rejects a soak that
judges behind its first take.

## The four clauses of the entry of 2026-12-23 on the soak's receipt

The entry of 2026-12-23, amended 2026-12-27, 2026-12-28, 2026-12-29 and
2026-12-31, under "Device identity and attach" in
[Decisions](../DECISIONS.md), opens "A soak's receipt opens with the run's
line and ends with a line that states how the run concluded". The file
[2026-12-31-0735-second-read-within-the-takes.md](2026-12-31-0735-second-read-within-the-takes.md)
had replaced four of its clauses by name. The entry and that file keep
their bytes. The four clauses stand again, each a whole sentence of the
entry, and each item of that file stays behind the notice of its clause.

1. "The takes release no submission: until it has judged, the soak itself
   submits no command, grants no read its next command and advances no
   fill." The first notice above stands behind it. The first item of the
   file of 2026-12-31 had replaced it.
2. "The one kind of command a take can write is the volume's second read
   of a read that failed its check or, on the kinds `nvme` and `hdd`, that
   the device failed or cut short, and no take releases it." The first
   notice above stands behind it. The second item of the file of
   2026-12-31 had replaced it.
3. "The bound counts terminals and no entries of the device's queue: no
   take releases the second read that a take can write, so no slot yields
   a second terminal within the takes, and the one further take leaves
   room for a single take that ends no command." The first notice above
   stands behind it. The third item of the file of 2026-12-31 had replaced
   it.
4. "The judgment reads the clock behind the last take: a read that then
   stands with no verdict and is due ends `Stalled`, one that crossed its
   deadline while the soak took, one whose next command waited for a
   grant, one that waited for a command slot and one whose command the
   poll wrote among them, and the close then cancels every read the ledger
   still holds." The second notice above stands behind it. The fourth item
   of the file of 2026-12-31 had replaced it.

## The sentence of the entry of 2026-12-21 on the crash of an absent declaration

The entry of 2026-12-21 under "Judges and receipts" in
[Decisions](../DECISIONS.md) opens "The admission's one read of the Quint
declaration, `verification/quint/expected.json`, follows no link below the
checkout's top and takes a regular file alone". The entry of 2026-12-24
under the same heading, which opens "The check of the saved join in
`verify-receipts admit` ends in no crash of an absent Quint declaration
where the catalog holds no shape-valid Quint record", quotes one sentence
of it and had replaced that sentence. Both entries keep their bytes. The
sentence stands again, and the entry of 2026-12-24 stays behind its
notice:

"That crash stands on purpose for the check of the `blocked` mapping under
an upload that does not list the directory, over a catalog with no Quint
record; with a shape-valid Quint record the lookup gives that crash
first."

> NOT KEPT on this input: a checkout with no declaration file, a catalog
> whose list of records is empty, and a workflow whose `evidence-quint`
> upload lists `receipt.json` alone. The check of the saved join returns
> no id and no fault. Shown by the case
> `verify_receipts::admit::tests::an_absent_declaration_is_no_fault_where_no_shape_valid_quint_record_asks_for_it`
> of `crates/kestrike-tools`.

## The notices of the C interface

The sentence on the log of the environment's initialization, in the header
and in the guide:

> NOT KEPT on this input: a start whose environment's initialization fails
> behind one line of the native libraries' log, which the start captured,
> over a network function that reads its memory space on and its bus
> mastering off. The start writes that line to the process's error stream
> ahead of its return of `KESTRIKE_START_STAGE_ENVIRONMENT`. Shown by the
> case
> `native::hosted::boundary::calls_tests::a_start_refused_at_its_environment_has_put_the_kept_native_log_on_the_error_stream_at_its_return`.

The sentences on the library's name, in the build script and in the guide:

> NOT KEPT on this input: a program built against the header of the
> version before the library's own, whose start states that version beside
> the library's own record size. Its start returns
> `KESTRIKE_START_CONFIG_RECORD`, with no start called and nothing written,
> and the soname of the library it loads is the file's name, with no
> generation. Shown by the cases
> `native::hosted::boundary::calls_tests::a_start_at_another_size_or_version_reads_the_head_words_alone_and_writes_nothing`
> and
> `library::the_shipped_library_loads_both_ways_answers_its_version_and_holds_every_constructor`
> of `crates/kestrike-c/tests/load.rs`.

The road that keeps the older rule of the name stays open: a name with a
generation needs a second name that an installer lays, and no step of this
repository installs the library yet, so the link word of
`crates/kestrike-c/build.rs` and the read of the soname in
`crates/kestrike-c/tests/load.rs` take the generation with that step.

## What this entry replaces, and why

It takes back the replacement of the five clauses quoted above, which the
file of 2026-12-31 and the entry of 2026-12-24 had made, and it replaces
no other decision: every word of those two texts stays, behind the notice
of its clause.

Reason: the newer sentences said less than the older ones while the run
that wrote them was under way, and the pair had no reader of its own. A
notice leaves the promise whole and tells a reader where a named case
shows the code doing otherwise, so the gap between the two is closed by a
change of the code or by a ruling on the promise, and never by the words
alone.
