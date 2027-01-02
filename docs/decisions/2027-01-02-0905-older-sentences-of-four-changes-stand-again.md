# 2027-01-02. The older sentences of four landed changes stand again, each with a notice that names the case on which the code does not keep it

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

A notice points to its case and describes nothing: `NOT KEPT` on the
input that the case of the full name it gives plays. Where the case shows
less than the older sentence speaks of, one clause behind it says what
the case does not run, and nothing else. The case holds the input and its
end, and a description beside it can say more than the case does. A
notice gives no leave. The older sentence is the promise, and the notice
tells a reader where a run shows the code doing otherwise. It withdraws,
limits and explains no word of the older sentence. The newer sentence
behind a notice stays as it stood. Where it says less than the older
sentence, the older sentence binds: the newer one states what the code
does and grants nothing that the older one forbids.

## Where the older sentences stand again

1. The takes of a deadline's collection of the soak. Eleven sentences, in
   three files: the help text `crates/kestrike/help/kestrike-soak.txt`;
   `docs/runbooks/failover/RB-bind-volume.md`, whose revision is 194 with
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

## The notices of the soak's takes

Eight of the eleven sentences, and three of the four clauses, say that no
take releases a submission, or that no take releases the second read that
a take can write. Their notice opens:

> NOT KEPT on the input that
> `soak::monitor_tests::a_take_s_second_read_ends_within_the_takes_on_a_driver_that_does_not_defer_and_spends_the_further_take`
> plays

Three of the eleven sentences, and the fourth clause, say that a read
whose command the collection's poll wrote ends `Stalled`. Their notice
opens:

> NOT KEPT on the input that
> `soak::monitor_tests::a_command_the_poll_at_a_deadline_writes_ends_within_the_takes_on_a_driver_that_does_not_defer_and_a_take_credits_its_read`
> plays

Where the case shows less than its older sentence speaks of, one clause
behind "plays" says what the case does not run, and the notice ends
there:

- behind the sentence that opens "The takes release no submission", in
  the help and the runbook: "which gives no read its next command,
  advances no fill and has no command that its poll wrote";
- behind "No take releases it: it waits, written, for the next whole
  poll", in the help, the runbook and the doc of `Soak::take`, and behind
  the sentence on the second read and the bound in the doc of
  `Soak::collect_ready`: "which runs no read that the device failed or
  cut short";
- behind the sentence of `Soak::collect_ready` that opens "Otherwise the
  soak takes": "which has no command that its poll wrote";
- behind the first sentence of the doc of `Soak::take`: no clause;
- behind the sentence on a record that takes two commands, in the help
  and the runbook: "which runs no read whose second command waited for
  the soak to give it and none that waited for a free command";
- behind the sentence on the reads that end Stalled, in the doc of
  `Soak::collect_ready`: "which runs none of the sentence's other reads
  and cancels no read at its close".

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
   fill." The notice of the first case stands behind it, with the clause
   "which grants no read its next command and advances no fill". The
   first item of the file of 2026-12-31 had replaced it.
2. "The one kind of command a take can write is the volume's second read
   of a read that failed its check or, on the kinds `nvme` and `hdd`, that
   the device failed or cut short, and no take releases it." The notice of
   the first case stands behind it, with the clause "which runs no read
   that the device failed or cut short". The second item of the file of
   2026-12-31 had replaced it.
3. "The bound counts terminals and no entries of the device's queue: no
   take releases the second read that a take can write, so no slot yields
   a second terminal within the takes, and the one further take leaves
   room for a single take that ends no command." The notice of the first
   case stands behind it, with the clause "which runs no read that the
   device failed or cut short". The third item of the file of 2026-12-31
   had replaced it.
4. "The judgment reads the clock behind the last take: a read that then
   stands with no verdict and is due ends `Stalled`, one that crossed its
   deadline while the soak took, one whose next command waited for a
   grant, one that waited for a command slot and one whose command the
   poll wrote among them, and the close then cancels every read the ledger
   still holds." The notice of the second case stands behind it, with the
   clause "which runs none of the sentence's other reads and cancels no
   read at its close". The fourth item of the file of 2026-12-31 had
   replaced it.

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

> NOT KEPT on the input that
> `verify_receipts::admit::tests::an_absent_declaration_is_no_fault_where_no_shape_valid_quint_record_asks_for_it`
> of `crates/kestrike-tools` plays, which runs no lookup of the catalog.

## The notices of the C interface

The sentence on the log of the environment's initialization, in the header
and in the guide:

> NOT KEPT on the input that
> `native::hosted::boundary::calls_tests::a_start_refused_at_its_environment_has_put_the_kept_native_log_on_the_error_stream_at_its_return`
> plays, which runs no port's recovery and no call that panics.

The sentences on the library's name, in the build script and in the guide:

> NOT KEPT on the input that
> `native::hosted::boundary::calls_tests::a_start_at_another_size_or_version_reads_the_head_words_alone_and_writes_nothing`
> and
> `library::the_shipped_library_loads_both_ways_answers_its_version_and_holds_every_constructor`
> of `crates/kestrike-c/tests/load.rs` play, neither of which runs a
> program linked against an earlier library.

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
