# 2027-01-01. A refused reservation that a command words reaches its refusal line: the sentence, the line and the place are reserved fallibly or not asked for

Six commands print an operational refusal through `refused` of their `command.rs`:
`measurement-frame`, `sizing-worksheet`, `hit-gate`, `acceptance`, `readiness` and
`recovery-packages`. Some reservations that the allocator refuses return a fault that
holds a sentence, as `<what> do not fit in memory` does. Behind the refused
reservation such a fault asked the allocator again: for its sentence, for its refusal
line inside `format!`, and for a place on its way to the handler, each by a request
that ends the process where it is refused. Such a process ended by a signal where the
tools' documents state the refusal line and exit 2. The fault was read from the code;
no run is known to have met it.

This adds to the entry of 2026-12-28 in [Decisions](../DECISIONS.md) that opens
"Where the decode of a cell key fails a reservation of memory", and it replaces one
sentence of that entry's amendment, "The six still format the line of every other
operational refusal." The entry of 2027-01-01 at the end of "Judges and receipts"
there gives the reason for the line's second road.

The rule: where the allocator turns a request down inside one of the six commands
and the failure comes back as a refusal, nothing between that place and the written
line asks the allocator by a call that ends the process. The roads this change does
not close stand under "Limits".

What changes, each path under `crates/kestrike-tools/src/`:

- **The sentence.** A source that words a refused reservation builds the sentence
  with fallible reservations and hands it to `Refusal::unreserved` of
  `hit_gate/refusal.rs`. The fault holds the sentence where its bytes find room and
  is `Refusal::unfit`, the marked fault, where they find none. Either answers
  `Refusal::found_no_room`, which a fault of another cause does not. The sources:
  `read_sized` of `hit_gate/read.rs` for a file's bytes, `room` and `grow` of
  `hit_gate/statistics.rs`, the run ids of `grouped` in `hit_gate/judgment.rs`,
  `reserve` of `measurement_frame/samples.rs`, `median` of
  `measurement_frame/moments.rs`, the child's output in `measurement_frame/child.rs`
  and the limbs of `natural.rs`.
- **The read's path.** The opened-file reader holds no spelling of the path across
  the read. A sentence spells the path when it is written: borrowed in the text
  form, and in one fallible reservation of the pure form's own length. Behind a read
  that returned its bytes, the reader asks for the read's place only while a watch
  lives; where the allocator refuses that spelling, the read is the marked fault and
  notes nothing, so a read of a file below a watched directory gives bytes only
  where it is noted; `stored_bytes` of `readiness/checkout.rs` holds each noted read
  by its rules for tracked paths. A refused read asks for no place.
- **The line.** `Refusal::line_to` formats the line of a refusal that holds a
  sentence into a buffer it reserves fallibly and hands it to the stream by one
  `write_all`. Where that formatting is refused, it formats the line to the stream
  with no buffer of its own. A stream that takes every byte takes the same bytes.
- **The words on the way.** `as_given` and `renamed` of `readiness/judges.rs` and
  `of_input` of `sizing_worksheet/admit.rs` write a refusal again under another
  name. Each reserves its sentence fallibly and returns the refusal as it came where
  that room is refused; a fault of a refused reservation stays one under its new
  sentence (`Refusal::fault_saying`).
- **The place.** `placed` of `readiness/command.rs` and `Walk::wrapped` of
  `measurement_frame/gates.rs` return a fault as it came, ahead of the lookup of a
  place. No fault had one: each lookup's result was kept for a refusal of the refused
  kind alone.
- **The rerun's record.** `ended` of `readiness/rerun.rs` returns the fault of the
  record's read or parse, where it dropped every refusal of them: a status, a block
  size, a read or a close of the opened record that failed, or a reservation the
  allocator refused. The fault keeps the image the child printed (`Faulted`), and
  `readiness judge` records that digest for the game-day judge beside the fault. A
  refusal of the refused kind, as for a record that is absent, does not open, is no
  regular file or is no JSON, is no record, as before.

The marked fault's line stays fixed text with no request of the allocator. A line
that is written and flushed ends at 2, and a failed write or flush at 120.

Reason: the refusal line and exit 2 are what a caller of these tools is told to
expect, and a process that ends by a signal leaves an earlier receipt in place with
no line that says why.

What a caller sees:

- A fault of a refused reservation that reaches a `refused` handler is written as
  `<tool>: refused: <sentence>`, or `<tool>: refused: ` where the sentence found no
  room.
- `readiness-admission`: where the game-day judge ended at 0 or 1 and the read or the
  parse of its record was a fault, the rerun answered `missing` with the exit and
  the last line, which the command's confirmation took for a doubt. The rerun now
  returns the fault, and the command returns it from that step: it writes its own
  line for it and prints no document, at exit 1 where that line is written.
- `readiness judge`: for the same rerun the receipt held the rerun's `missing` with
  the exit and the last line. It now holds `refused: Fault: ` and the fault's
  sentence with the digests of the call's reads. The game-day judge's entry among
  the owning judges holds the image's digest in both. Neither credits the record.
- A receipt of the new build pins other digests for the six judges than an earlier
  one. `measurement-frame ticket` refuses a stored receipt whose bytes the campaign
  does not derive under the running build, and the sizing worksheet reads a
  comparison receipt of the frame's earlier digest as one judged by another frame.

What is no part of this change: how `readiness judge` refuses a rehearsal record
that its judge cannot read. `supplied` of `readiness/receipt.rs` words that refusal
under the runbook's name as it did, by a request that ends the process where it is
refused. A wrapper that returned the judge's sentence where the name found no room
was taken out again: its line did not name the index entry, which the rule of
2026-12-22 in [Decisions](../DECISIONS.md) asks of that refusal.

Two alternatives were left: the marked fault at every source, which takes each such
sentence out of the line and out of the receipts; and every refusal line in pieces,
which hands each line of six tools to its stream by several writes where one does.

Limits. No run has exhausted a host's memory: each case that refuses a request
limits the size of the requests of its own thread. These roads still end the process
where the allocator refuses a request behind a refused reservation, as before:

- the sentence of a close that fails behind a refused read (`hit_gate/read.rs`) and
  of a stop that fails behind a child's refused output
  (`measurement_frame/child.rs`); the close and the stop themselves always run;
- the removal of the rerun's scratch directory and the sentence of its failure;
- the rehearsal's sentence of `supplied`, and the lookups of `placed` behind it;
- a fault that a judgment records and goes on: `reason` of `hit_gate/judgment.rs`,
  `judged` of `acceptance/judge.rs`, `called` of `readiness/receipt.rs`, and `posix`
  of `readiness/adapters.rs` ahead of it;
- the lines that `checked_samples` of `hit_gate/binding.rs` and of
  `measurement_frame/samples.rs` parse on behind a refused reservation;
- `readiness-admission`'s own line, and under a watch the standard library's
  requests for a read's place.

`verify-receipts` reads an imported receipt through the same reader; no file of it
changes, and no case of this change holds its outcome.

The cases, by file: the line in the six `command_tests.rs`; the sources in
`hit_gate/read_tests.rs`, `hit_gate/statistics_tests.rs`, `hit_gate/judgment_tests.rs`,
`measurement_frame/samples_tests.rs`, `measurement_frame/moments_tests.rs`,
`measurement_frame/child_tests.rs` and `natural_tests.rs`; the words on the way in
`readiness/judges_tests.rs` and `sizing_worksheet/admit_tests.rs`; the place in
`readiness/command_tests.rs`, `readiness/entry_tests.rs` and
`measurement_frame/gates_tests.rs`; the rerun in `readiness/rerun_tests.rs`,
`readiness/receipt_tests.rs` and `tests/readiness_admission.rs`; and a whole command in
`sizing_worksheet/command_tests.rs`.

The digests of `measurement_frame`, `sizing_worksheet`, `hit_gate`, `acceptance`,
`readiness` and `recovery_packages` move. Each reads the files under its judge's
directory whose names end in `.rs` or `.json`, but for those that `build.rs` of the
tools crate holds to be test files, and each file of that walk on its list
`PRODUCTION`. The changed test files, `readiness/judges_support.rs`,
`tests/readiness_admission.rs` and this file are read by no digest, and `natural.rs`
and `tools/readiness_admission.rs` stand under no judge's directory. No receipt
schema, campaign id, grading rule or recorded document changes.
