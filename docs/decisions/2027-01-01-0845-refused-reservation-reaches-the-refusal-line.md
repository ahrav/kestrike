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
  them as well, the fault is `Refusal::unfit`, the marked fault. The sources:
  `read_sized` of `hit_gate/read.rs` for a file's bytes, `room` and `grow` of
  `hit_gate/statistics.rs`, the run ids of `grouped` in `hit_gate/judgment.rs`,
  `reserve` of `measurement_frame/samples.rs`, `median` of
  `measurement_frame/moments.rs`, the child's output in `measurement_frame/child.rs`
  and the limbs of `natural.rs`. The reader's own error for a refused reservation is
  an error kind with no words, which asks nothing of the allocator, and the reader
  asks for no place of a refused read.
- **The line.** `Refusal::line_to` reserves the line of a refusal that holds a
  sentence fallibly and hands it to the stream by one call, so an unbuffered
  standard error still takes the line in one write. Where the allocator refuses the
  line's room, it writes the same bytes in pieces, with no request of the allocator.
- **The words on the way.** Three places write a refusal again under another name:
  `as_given` and `renamed` of `readiness/judges.rs`, `unread` of
  `readiness/receipt.rs` and `of_input` of `sizing_worksheet/admit.rs`. Each
  reserves its sentence fallibly and returns the refusal as it came where the
  allocator refuses that room.
- **The place.** `placed` of `readiness/command.rs` returns every fault as it came,
  ahead of both lookups. No fault had a place: each lookup compares with a refusal
  of the refused kind.

The marked fault's line stays fixed text with no request of the allocator, and both
outcomes of a write stay: 2 where the line is written and flushed, 120 where the
write or the flush fails.

Reason: the refusal line and exit 2 are what a caller of these tools is told to
expect, and a process that ends by a signal leaves an earlier receipt in place with
no line that says why. The piecewise write is a second path beside the one write,
kept for one case alone: the single buffer is what keeps a refusal line whole on a
stream that other writers share, and where that buffer is refused the alternative
is the end of the process.

What a caller sees: no line, receipt or exit that a run wrote before changes. A run
that ended by a signal at one of those requests now ends at exit 2 with
`<tool>: refused: <sentence>`, or with `<tool>: refused: ` where the sentence found
no room. Inside a judgment that records a fault and goes on, `reason` of
`hit_gate/judgment.rs` words such a fault `MemoryError: ` where the process ended
before.

Three alternatives were left:

- The marked fault at every source. It asks nothing at all, and it takes each such
  sentence out of the refusal line and out of the receipts: `reason` would write
  `MemoryError: ` where it writes `<what> do not fit in memory`, and the receipt
  verifier's read of an imported receipt, which goes through the same reader, would
  give a fault with no words.
- Every refusal line in pieces. It asks nothing, and it splits each refusal line of
  six tools across several writes.
- A fallback of the handler to the marked fault's line. That line would then stand
  for a refusal that holds a sentence.

Limits. No run has exhausted a host's memory: each case limits the allocator of its
own thread. A fault that a judgment records is copied into the receipt by `reason`,
by `judged` of `acceptance/judge.rs` or by `called` of `readiness/receipt.rs`, each
with a request that ends the process where it is refused; `posix` of
`readiness/adapters.rs` stands on that road alone and is unchanged. A close that
fails behind a refused read, and a stop of a child that fails behind its refused
output, word their fault with such requests. `checked_samples` of
`hit_gate/binding.rs` and of `measurement_frame/samples.rs` go on parsing the lines
behind a refused reservation, by their stated order of refusals. A request that is
refused first, with no refused reservation ahead of it, still ends the process,
the sentence of every other refusal among them. The line of a failed write to
standard output is formatted, and `readiness-admission` formats its own line.

The cases: `the_line_of_a_refusal_with_a_sentence_is_written_in_pieces_where_its_room_is_refused`
of `hit_gate/command_tests.rs` and
`the_line_of_a_refusal_with_a_sentence_is_written_where_its_room_is_refused` of the
five other `command_tests.rs`; `a_read_whose_bytes_and_sentence_find_no_room_is_the_marked_fault`
of `hit_gate/read_tests.rs`; `a_refused_reservation_whose_sentence_finds_no_room_is_the_marked_fault`
of `hit_gate/statistics_tests.rs` and of `measurement_frame/samples_tests.rs`;
`a_refused_reservation_keeps_its_sentence_or_is_the_marked_fault` of
`hit_gate/judgment_tests.rs`; `a_median_whose_buffer_and_sentence_find_no_room_is_the_marked_fault`
of `measurement_frame/moments_tests.rs`; `output_whose_room_and_sentence_are_refused_is_the_marked_fault`
of `measurement_frame/child_tests.rs`; `limbs_whose_room_and_sentence_are_refused_are_the_marked_fault`
of `natural_tests.rs`; `a_refusal_of_a_read_stands_as_it_came_where_its_new_name_finds_no_room`
of `readiness/judges_tests.rs`; `a_refusal_of_the_rehearsal_judge_stands_as_it_came_where_its_name_finds_no_room`
of `readiness/receipt_tests.rs`; `a_fault_of_an_input_stands_as_it_came_where_its_name_finds_no_room`
of `sizing_worksheet/admit_tests.rs`; and `a_fault_skips_placement_and_no_lookup_places_one`
of `readiness/command_tests.rs`. Each file stands under `crates/kestrike-tools/src/`.

Each `command.rs` is a file of its judge's digest, and so is each other changed file
under a judge's directory, so the digests of `measurement_frame`, `sizing_worksheet`,
`hit_gate`, `acceptance`, `readiness` and `recovery_packages` move. No receipt
schema, campaign id, grading rule or recorded document changes.
