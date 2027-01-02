# 2027-01-01. A refused reservation that a command words reaches its refusal line: the sentence, the line and the place are reserved fallibly or not asked for

Six commands print an operational refusal through `refused` of their `command.rs`:
`measurement-frame`, `sizing-worksheet`, `hit-gate`, `acceptance`, `readiness` and
`recovery-packages`. Some reservations that the allocator refuses return a fault that
holds a sentence, as `<what> do not fit in memory` does. Behind the refused
reservation such a fault asked the allocator again: for its sentence, by a request
that ends the process where it is refused, for its refusal line, inside `format!`,
and in `readiness` for the two lookups of `placed`. A process whose allocator
refused one of those requests ended by a signal where the tools' documents state the
refusal line and exit 2. The fault was read from the code; no run is known to have
met it.

This adds to the entry of 2026-12-28 in [Decisions](../DECISIONS.md) that opens
"Where the decode of a cell key fails a reservation of memory", and it replaces one
sentence of that entry's amendment, "The six still format the line of every other
operational refusal."

What changes:

- **The sentence.** A source that words a refused reservation builds the sentence
  with fallible reservations and hands it to `Refusal::unreserved` of
  `crates/kestrike-tools/src/hit_gate/refusal.rs`. Where the sentence's bytes find
  room, the fault holds the sentence it held before. Where the allocator refuses
  them as well, the fault is `Refusal::unfit`, the marked fault. Either fault
  answers `Refusal::found_no_room`, which a fault of another cause does not. The
  sources: `read_sized` of `hit_gate/read.rs` for a file's bytes, `room` and `grow`
  of `hit_gate/statistics.rs`, the run ids of `grouped` in `hit_gate/judgment.rs`,
  `reserve` of `measurement_frame/samples.rs`, `median` of
  `measurement_frame/moments.rs`, the child's output in `measurement_frame/child.rs`
  and the limbs of `natural.rs`. The reader's own error for a refused reservation is
  an error kind with no words, which asks nothing of the allocator, and the reader
  asks for no place of a refused read.
- **The read's path.** The reader holds no spelling of the path across the read,
  and it spells the path only where one is asked for. A sentence spells the path
  when it is written: borrowed in the text form, and written into one fallible
  reservation of the pure form's own length in the pure form. A place is asked for
  behind a read that returned its bytes and only while a watch lives, by the same
  spelling; with no watch a read asks nothing for its path. Under a watch, where
  the allocator refuses that one reservation, the read is the marked fault and
  notes nothing: `stored_bytes` of `readiness/checkout.rs` holds each read that a
  watch noted to the revision's own bytes, so a read that gave bytes and was not
  noted would not be held to them.
- **The line.** `Refusal::line_to` reserves the line of a refusal that holds a
  sentence fallibly and hands it to the stream by one `write_all`, and it formats
  the line to the stream where the allocator refuses that room. A stream that takes
  every byte has taken the same bytes either way.
- **The words on the way.** Three places write a refusal again under another name:
  `as_given` and `renamed` of `readiness/judges.rs`, `unread` of
  `readiness/receipt.rs` and `of_input` of `sizing_worksheet/admit.rs`. Each
  reserves its sentence fallibly and returns the refusal as it came where the
  allocator refuses that room. `unread` and `of_input` return the marked fault as it
  came ahead of any request, so no name stands ahead of a sentence that found no
  room. In these places a fault of a refused reservation stays one under its new
  sentence (`Refusal::fault_saying`).
- **The place.** `placed` of `readiness/command.rs` returns every fault as it came,
  ahead of both lookups. No fault had a place: each lookup compares with a refusal
  of the refused kind. The refusal of a rehearsal record that its judge cannot read
  is `Unjudged::Unread` of `readiness/receipt.rs`, of either kind, and the command
  prints it with no lookup, whether or not the runbook's name found room ahead of
  its sentence. It is no refusal of the runbook index or of the inputs check, so
  neither lookup had a place for it.
- **The rerun's record.** `ended` of `readiness/rerun.rs` returns the fault of the
  record's read or parse where it dropped every refusal of them: a status, a block
  size, a read or a close that failed, or a reservation the allocator refused. A
  refusal of the refused kind, as for a record that is absent, no regular file or no
  JSON, is no record, as before. An error of the system at the open of the record
  is such a refusal and counts as no record, and one behind the open is a fault.
  This is a change of behavior beyond the refused reservation, stated under "What a
  caller sees".
- **The receipts' command.** `verify-receipts` reads an imported receipt through the
  same reader, and no file of it changes. It words each refusal of that read as a
  fault of the class `Refusal`, as before. So a read whose bytes and sentence both
  find no room, which ended the process, is a fault of that class with no words, and
  no derived receipt is credited in the imported one's place. No case of this change
  holds that.

The marked fault's line stays fixed text with no request of the allocator, and both
outcomes of a write stay: 2 where the line is written and flushed, 120 where a write
or the flush fails.

Reason: the refusal line and exit 2 are what a caller of these tools is told to
expect, and a process that ends by a signal leaves an earlier receipt in place with
no line that says why. The one `write_all` is the form the six handlers had. The
formatted write is a second road beside it, kept for one case alone: where the
line's room is refused, the alternative is the end of the process.

What a caller sees:

- A fault of a refused reservation that reaches a `refused` handler is written as
  `<tool>: refused: <sentence>`, or `<tool>: refused: ` where the sentence found no
  room, at exit 2 where that line is written and flushed and 120 where a write or
  the flush fails. `reason` of `hit_gate/judgment.rs` words the marked fault
  `MemoryError: ` inside a judgment that records a fault and goes on; `judged` of
  `acceptance/judge.rs` and `called` of `readiness/receipt.rs` record a fault as
  `refused: Fault: ` and its sentence, which is empty for the mark.
- `readiness-admission`: where the game-day judge ended at 0 or 1 and the read or
  the parse of its record was a fault, the rerun answered `missing` with the exit
  and the last line, and the command printed its document at exit 0. The rerun now
  returns the fault, and the command prints no document behind it.
- `readiness judge`: for the same rerun the receipt held the rerun's `missing` with
  the exit and the last line, beside the image's digest. It now holds
  `refused: Fault: ` and the fault's sentence with the digests of the call's reads,
  and null for the game-day judge among the owning judges, as for each other fault
  of the rerun. Neither credits the record.
- A receipt written before this change pins the digests of the build that wrote it,
  and the six judges' move here. A receipt of the new build differs from it in those
  pins. `measurement-frame ticket` refuses a stored receipt whose bytes the campaign
  does not derive under the running build. The sizing worksheet takes a comparison
  receipt that pins the frame's earlier digest as one judged by another frame: it
  records that as the receipt's reason, gives each measured input as missing for it
  with no read of its evidence, and still writes its worksheet.

Three alternatives were left:

- The marked fault at every source. It asks nothing at all, and it takes each such
  sentence out of the refusal line and out of the receipts: `reason` would write
  `MemoryError: ` where it writes `<what> do not fit in memory`, and the receipt
  verifier's read of an imported receipt, which goes through the same reader, would
  give a fault with no words for every read that finds no room.
- Every refusal line in pieces. It asks nothing, and it hands each refusal line of
  six tools to its stream by several `write_all` calls where one does with room.
- A fallback of the handler to the marked fault's line. That line would then stand
  for a refusal that holds a sentence.

Limits. No run has exhausted a host's memory: each case that refuses a request
limits the size of the requests of its own thread, and no case limits the bytes that
are live, so none shows a read that fits one budget and misses another. A fault that
a judgment records is copied into the receipt by `reason`, by `judged` of
`acceptance/judge.rs` or by `called` of `readiness/receipt.rs`, each with a request
that ends the process where it is refused; `posix` of `readiness/adapters.rs` stands
on that road alone and is unchanged. A close that fails behind a refused read, and a
stop of a child that fails behind its refused output, word their fault with such
requests. `checked_samples` of `hit_gate/binding.rs` and of
`measurement_frame/samples.rs` go on parsing the lines behind a refused reservation,
by their stated order of refusals. The line of a failed write to
standard output is formatted, and `readiness-admission` formats its own line, that
of a rerun's fault among them. Under a watch, the requests that a read's place
makes behind the path's spelling are the standard library's and end the process
where they are refused, as before.

The cases, each under `crates/kestrike-tools/src/`:

- The line: `the_line_of_a_refusal_with_a_sentence_is_written_in_pieces_where_its_room_is_refused`
  of `hit_gate/command_tests.rs` and
  `the_line_of_a_refusal_with_a_sentence_is_written_where_its_room_is_refused` of the
  five other `command_tests.rs`.
- The sources: `a_read_whose_bytes_and_sentence_find_no_room_is_the_marked_fault`,
  `a_read_under_its_whole_path_asks_nothing_for_the_path_ahead_of_its_bytes`,
  `a_read_has_been_refused_nothing_for_its_path_when_it_asks_for_its_bytes`,
  `a_read_by_the_pure_form_of_a_path_of_many_parts_builds_no_table_of_them`,
  `a_read_under_a_watch_whose_spelling_finds_no_room_is_the_marked_fault_and_notes_nothing`,
  `the_sentence_of_a_read_that_finds_no_room_spells_the_path_in_its_form`,
  `the_sentence_of_a_read_takes_the_room_of_its_pure_spelling_and_not_of_the_path_given`
  and `the_fallible_spelling_of_a_path_is_its_spelling` of `hit_gate/read_tests.rs`;
  `a_refused_reservation_whose_sentence_finds_no_room_is_the_marked_fault` of
  `hit_gate/statistics_tests.rs` and of `measurement_frame/samples_tests.rs`;
  `a_refused_reservation_keeps_its_sentence_or_is_the_marked_fault` of
  `hit_gate/judgment_tests.rs`;
  `a_median_whose_buffer_and_sentence_find_no_room_is_the_marked_fault` of
  `measurement_frame/moments_tests.rs`;
  `output_whose_room_and_sentence_are_refused_is_the_marked_fault` of
  `measurement_frame/child_tests.rs`;
  `limbs_whose_room_and_sentence_are_refused_are_the_marked_fault` of
  `natural_tests.rs`.
- The words on the way: `a_refusal_of_a_read_stands_as_it_came_where_its_new_name_finds_no_room`
  and `a_fault_of_a_refused_reservation_keeps_its_mark_under_the_path_as_given` of
  `readiness/judges_tests.rs`;
  `a_refusal_of_the_rehearsal_judge_stands_as_it_came_where_its_name_finds_no_room`
  of `readiness/receipt_tests.rs`;
  `a_fault_of_an_input_stands_as_it_came_where_its_name_finds_no_room` and
  `an_evidence_file_that_finds_no_room_is_a_fault_of_its_input_for_the_refused_reservation`
  of `sizing_worksheet/admit_tests.rs`.
- The place: `a_fault_skips_placement_and_no_lookup_places_one`,
  `a_rehearsal_read_that_finds_no_room_comes_to_its_line_with_no_lookup` and
  `a_rehearsal_record_that_does_not_read_comes_to_its_line_with_no_lookup` of
  `readiness/command_tests.rs`, and the rows of `DEPARTS` in
  `readiness/receipt_tests.rs`, which hold which refusal of `judge` is
  `Unjudged::Unread`. The case of `readiness/entry_tests.rs` that reads a
  fault's place sets no limit.
- The rerun: `a_record_whose_read_fails_is_a_fault_of_the_rerun_and_no_missing_record`,
  `a_record_whose_parse_finds_no_room_is_a_fault_of_the_rerun_and_no_missing_record`
  and `a_record_whose_read_fails_is_a_fault_of_the_rerun_at_exit_1_as_at_exit_0` of
  `readiness/rerun_tests.rs`, and for the command
  `a_rerun_whose_record_does_not_read_exits_1_with_the_fault_and_prints_no_document`
  of `crates/kestrike-tools/tests/readiness_admission.rs`, which holds the line and
  the exit of one run where the scratch directory is removed and the line is written.
- A whole command: `an_inputs_file_whose_bytes_find_no_room_is_a_fault_with_its_line_and_exit_2`
  of `sizing_worksheet/command_tests.rs`.

The digests of `measurement_frame`, `sizing_worksheet`, `hit_gate`, `acceptance`,
`readiness` and `recovery_packages` move. Each reads the files under its judge's
directory whose names end in `.rs` or `.json`, but for those that `build.rs` of the
tools crate holds to be test files: a name that ends in `_tests.rs`, `_support.rs`
or `_recorded.json`, a name that opens with `recorded` and ends in `.json`, and the
files of its list `TEST_ONLY`. Each changed file under a judge's directory that is
no test file by that rule is a file its judge's digest reads. The changed test
files, `readiness/judges_support.rs`, `tests/readiness_admission.rs`,
`docs/agents/ci.md` and this file are read by no digest, `natural.rs`
stands under no judge's directory, and no file that the verifier's digest or the
two chaos judges' digests read changes. No receipt schema, campaign id, grading
rule or recorded document changes.
