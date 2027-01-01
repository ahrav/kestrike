# Value rules of the kind `io2`: the rows of a tenure whose journal is open

These rules cover five rows that the ignored case `measure` of `crates/kestrike/src/storage/device/spdk/hardware_tests/io2_journal/` prints, each under the kind's word: `fill-latency-p99-journal` and `hit-latency-p99-journal` of the span "journal", `fill-latency-p99-journal-capture` and `hit-latency-p99-journal-capture` of the span "journal-capture", and `fill-throughput-journal` of the load, which is the body bytes of the load's acknowledged fills a second, as the kind's judge states a fills' rate. The raw volume's ceiling of each row is printed under the same id by the ignored case `characterize` of that module's `ceiling.rs`.

This file holds no measured figure and no target. A figure of a row is owed until the row is appended to the kind's targets and judged: until then none of the five is a target of the kind, no workload names the case, and a report states the figure as owed.

## The run

One run is one tenure on a bound Multi-Attach io2 volume: a zeroing of the prefix of the tenure's plan, a cold open, the opening of the suffix log, the journal above a checkpoint's cut, behind a first capture pass and its Publish to a store of the run's own, a closed-loop load of the tape's load rows, the span "journal", the span "journal-capture", the pass's unpaced end and the stop. The span "journal" plays the tape's steady rows at their intended times with no pass in flight. The span "journal-capture" plays the same rows under one paced capture pass, its hits unshifted and each miss key raised by the first span's count of misses, so that it fills keys that no row filled before. The run writes a samples file a stretch, the load's, the first span's and the second's, and the judge runs on each apart, by the form of `measure-judge samples` that names the rows a file holds and the shift of its miss keys: `load` and 0, `steady` and 0, `steady` and the first span's count of misses. A stretch that is cut leaves its own file as the cut found it, with its phase open behind the rows it wrote, and touches no other stretch's file or judge, so a run whose first span is cut still prints the line that its load earned. Each line carries the member `warm_install_run`, as a line of the kind's first measure does. A run asks its tools program for that form ahead of its admission, by the program's own usage text, and a program without it ends the run with exit 2 ahead of the bind.

## What a row stands on

A group of lines is printed only where its own stretch stands, and a group that is withheld states one word in `RECORD`, while the other groups are printed.

- The load's line: the load ran whole with the log open and no fill refused.
- The two lines of the span "journal": no poll of the span read a pass in flight or released, whatever time its reads sum under either, each poll read the storage's word, the log read open at the span's two ends, no fill was refused, and the log's records rose by the span's acknowledged fills.
- The two lines of the span "journal-capture": the log read open at the span's two ends, no fill was refused, the log's records rose by the span's acknowledged fills, the pass stood in flight for 95 percent of the span or more, no poll read it released, and it ran intact to its end. This span allows what the first does not: a poll that could not read the storage's word withholds nothing by itself. The time up to such a poll counts as not in flight, so the two lines stand while the share holds, and `RECORD` states the count of those polls.

A cut of the tenure outside its stretches, an end of the run that is not clean and a seal of the record that fails withhold every line. The run's limit is one of the things an end that is not clean holds: the run looks at it for the last time behind its last judge and ahead of the seal of its record, so the limit covers the run up to its last judge, and a seal that ends past it withholds nothing. A seal that fails turns the record's groups inside the seal's one amendment: the record at the name then states what the run printed, or the run printed no row. A hit counts only where its read is whole, its chunks state one response and ranges that follow each other, and its every byte is the pattern's of the key at the version that its get asked for. The ignored case `judged` of the module reads the run's record and its three samples files, holds each of these conditions again from the numbers the record states and each file to the digest the record names, and runs the judge again, with the tools program of its own environment, over each file whose lines the record states as printed: the lines that its judge prints, by the roles and the shift that the record states, are the record's lines, value for value, or the record is refused.

## The statements

**(a) The rows are measured by the module's own open and operations.** The module opens a tenure of its own and runs its own gets and fills, since the cell's tenure hands its volume to the cell alone. The case `with_no_log_open_the_operations_give_the_cells_outcomes_and_device_acts` of `ops_tests.rs` holds that open and those operations, with no log open and over a plan of the cell's layout, to the outcomes and to the device commands of the cell's, in their order, over the simulated rig. That case times nothing, and equal commands on the simulated rig do not set the journal's cost apart. So the difference of a row from its twin among the kind's first rows, the row of the same measure with no `-journal` in its name, is the cost of this tenure's whole path against the twin's, and not the journal's alone. Beside the journal the timed path differs from the twin's in four things:

- **The step of the paced rig.** Each poll of either span takes the step of the module's paced rig, which counts the poll in the tenure's clock and reads the storage's word for a pass by one try of the capture mutex, where the kind's first measure reads that word in its capture arm alone.
- **The reservation of the samples.** The kind's first measure reserves the room of a phase's samples ahead of the phase. This run reserves none, and its samples grow inside its spans.
- **The twin's omitted misses.** A capture span of the kind's first measure is cut at its first get that misses, so its rows are hits alone. This run's capture span plays the tape's misses and their fills beside its hits.
- **The service behind each settle.** The module's operations send a fill's bytes, publish it and run the storage's reclamation, certification and service in each settle, behind the poll. The cell's operations tend their fills ahead of the poll and run that certification and service at a due turn alone.

`fill-latency-p99-journal-capture` has no twin: the kind's first measure times no fill under a pass.

**(b) What the composition holds and does not hold.** It holds the record that a fill's publication appends to the open log, through the product's publication; the block write that the volume's own journal writer makes; and a capture pass made through the storage's own capture calls, one transition a poll. It does not hold the duties' pass, the store lane, a Publish to a production store, or a clock under which a flush interval fires by a block's age. The first Publish of a tenure goes to a simulated store of the run's own, and the paced pass ends unpublished. No figure of this file is a figure of the shipped flush, 2 ms for this volume (`suffix_flush_ns` of `crates/kestrike/src/storage/device/shape.rs`), or of an owner with its duties.

**(c) The suffix the spans run over.** Both spans run over a suffix that holds a record for every loaded object and for every fill of the spans, since the tenure publishes once, ahead of its load. A product's tenure whose last Publish names a later cut holds a shorter one.

**(d) What a fill's time ends at.** A fill is timed to the owner's acknowledgment, which does not wait for the record's write. Its record is queued for the volume's writer when its block seals, which is when the block fills or at a pass's start; a sealed block need not be submitted yet, and until it is written the record can be lost at an interruption. The run reads the log's sealed blocks that are not yet written at each stretch's two ends and at each settle that ended published fills, and `RECORD` states the most it read, as `sealed_unwritten_sampled_most`, and where it read them. That count is a sample of sealed blocks: a record in the log's open block is none of them, and the largest count between two readings is not known. The pass's start seals the log's open block behind the capture span's begin and ahead of that span's opening reading of the log, so that seal is none of the span's own `sealed`, while its write can be one of the span's `written`; `RECORD` states it apart, as `boundary_sealed`, and states the word `unread` there where a reading of the log beside that start failed, so that a boundary that was not read does not read as a stretch with none.

**(e) The bounds, as working values.** One reservation covers the whole region: the suffix's opening reserves every journal block of the plan, and the tenure certifies and extends nothing behind it. A block seals by fullness alone, or at a pass's start, and never by its age. So the tenure's journal block writes are a lower bound of a shipped owner's. The rate line is measured on this tenure's path, which differs from a shipped owner's in more than its flushes, so it bounds no shipped owner's rate by itself.

**(f) The three rates of a span, derived.** The kind's workload states 1,000 requests a second, a miss share of 0.05, and four classes of 8,192, 15,743, 241,011 and 8,076 bytes, weighed alike. The tenure's plan charges a fill's record 161 bytes of a block of 4,096: the planning charge of `record` in `layout.rs`, a record that replaces a member, with its removal and one extent word more than the widest entry holds, where a fill of a new key appends the insert alone. From these, each number derived and none measured:

- 50 fills a second (derived: the rate by the miss share);
- near 2 journal blocks a second that the tenure writes (derived: 50 records at the planning charge of 161 bytes in blocks of 4,096 bytes; the records that a run appends are shorter, and it seals fewer blocks);
- 50 journal blocks a second at the most for a shipped owner, one a fill (derived);
- 1.75 commands a row (derived: one command for a body of up to 65,536 bytes and four for one of 241,011, over the four classes weighed alike; the count rests on the buffers that a run lays, 16,384 bytes each where it names no shape record, `BUFFER_BYTES` of `cell/owner.rs`, and a run of other buffers sends another count);
- near 1,750 commands a second that the tape asks of the volume where a get that misses sends none, and 1,840 where it sends as many as a hit (derived).

One block a fill would add up to 3 percent to the commands that the tape asks, and no row says what that would do to a latency. `RECORD` states, for each span, the blocks that the log sealed beside the span's acknowledged fills.

**(g) The 95 percent rule.** Once a poll the case reads the storage's word for its pass, sums the microseconds under a read in flight and under a released one, and counts the reads by their word. A read that could not take the word, at a capture mutex that was busy or poisoned or at a storage that was no longer live, counts as unread, and as no read that saw no pass. The share is the time in flight over the whole span, from its begin to its end: the stretch from the span's begin to a reading behind the pass's start counts as not in flight, and so does the time up to a poll that could not read the word. The two lines of the span "journal-capture" are printed only where the pass stood in flight for 95 percent of the span or more and no poll read it released. Under that share, or with a released read, the run prints every other line that stands and states in `RECORD` which of the two withheld these. The share holds for the reads the case took: what the pass did between two of them is not read.

**(h) A hit row within the noise floor of its twin.** A hit row whose baseline stands within the noise floor of its twin among the kind's first rows is recorded with both figures and is not appended.

## The tenure's clock

It stands still but for three kinds of polls, one nanosecond each: those of the two spans, those of the tail, which is the pass's unpaced end between the second span and the check, and those of the check behind the run, its drain and its read. A stage of the journal's writer that lacked a buffer is so tried again at a later poll; no block reaches its flush interval, and each seals when it is full or at a pass's start. `RECORD` states the counts apart under `polls`: `spans`, the polls of the spans that closed, `pass_end`, those of the tail, and `drain` and `check_read`, those of the check's two parts, with their sum. For a run that was cut inside a span the polls of the cut stretch stand under `pass_end`: `spans` sums the stretches that closed, and `pass_end` is the rest of the run's own count, which no further counter sets apart. A span's own polls are stated again in its stretch, with those of them that read a pass in flight, that read one released and that could not read the storage's word; the second span allows polls of the last kind, as the section above states, and the tail's polls are read by no span. `opening` states the turns and the microseconds of the opening's wait: the turn that read the volume live is none of the turns and its time is part of the microseconds, and the attach ahead of the wait is in neither. The polls that make the nanosecond are the module's one constant, `POLLS_A_NS` of `layout.rs`, which stands at 1, and a count near `clock_polls_most`, the clock's last reading, is seen in the record.

## The baseline's tree

A baseline of these rows is measured by the same module in a tree of the kind's start commit, `430275f9df4520fac3c0244232bde336efae994f`. That tree holds none of the three modules the case needs, so they are laid over it by hand, with `HT` standing for `crates/kestrike/src/storage/device/spdk/hardware_tests`: the module `io2` whole from `70364d3588b8`, the commit whose directory the kind's seal pins, and the modules `io2_ceiling` and `io2_journal` from the head that is measured, each with its start form in its form's place, and the three `mod` lines.

```sh
git worktree add --detach TREE 430275f9df4520fac3c0244232bde336efae994f
mkdir -p TREE/$HT/io2 TREE/$HT/io2_ceiling TREE/$HT/io2_journal
git ls-tree -r --name-only 70364d3588b8 -- $HT/io2 | while read -r path; do
  git cat-file blob 70364d3588b8:$path > TREE/$path
done
cp TREE/$HT/io2/cell_form.start.rs TREE/$HT/io2/cell_form.rs
cp $HT/io2_ceiling/*.rs TREE/$HT/io2_ceiling/
cp TREE/$HT/io2_ceiling/cell_form.start.rs TREE/$HT/io2_ceiling/cell_form.rs
cp $HT/io2_journal/*.rs TREE/$HT/io2_journal/
cp TREE/$HT/io2_journal/volume_form.start.rs TREE/$HT/io2_journal/volume_form.rs
cp TREE/$HT/io2_journal/tenure_form.start.rs TREE/$HT/io2_journal/tenure_form.rs
sed -i 's/^mod gated;$/mod gated;\nmod io2;\nmod io2_ceiling;\nmod io2_journal;/' TREE/$HT.rs
```

Laying the modules over that tree changes no production file and no sealed file of it. The start forms differ from the compiled forms in the calls that the two trees spell differently; a case of each pair holds the two files to the same function names and signatures, and compares no bodies.

A run on that tree is handed the tools of the head that is measured, as a run on this tree is, so both send the judge the same words. The module's cases that run the tools' program take it so as well: over that tree they run with `KESTRIKE_REPLAY_TOOLS` naming the tools binary of the measured head, since that tree's own tools hold no form of the judge that names a file's roles. The launcher of the measured head's checkout, `HEAD` below, builds that binary under `target/tools` for the host's triple, `TRIPLE`.

```sh
cd TREE
KESTRIKE_REPLAY_TOOLS=HEAD/target/tools/TRIPLE/debug/kestrike-tools cargo test -p kestrike --lib -- \
  storage::device::spdk::hardware_tests::io2_journal::
```

### What differs between the two trees in the code that a span times

The lay puts the module over the start commit's cell and storage. The module's own files are one text on both trees but for the two forms, and everything under them is each tree's own. The lines are those of the head that adds each row.

| What differs | This tree | The start commit's tree | Where |
|---|---|---|---|
| The timed loop | the loop of this tree's cell: ahead of each poll it asks the operations for a turn and a tending, which the module's operations answer with nothing | the loop of that tree's cell, which asks for neither | `cell/timed.rs`, each tree's own; lines 568 to 599 here. Both stamp a get that ends in a settle at the reading between the poll and the settle, and a fill at a reading behind the settle. No case holds the two loops to one stamp |
| A get whose bytes, length, split, key or version are not those of the object that was asked | ends `Mismatched` | ends as an error | `mismatched`: `tenure_form.rs` 47 to 50, `tenure_form.start.rs` 48 to 51; `judge` of `ops.rs`, 445 to 463. Both count with a span's failed gets |
| A fill that the log refuses | its publication reads refused by a history cause that carries a value, and its reservation reads a history cause as an error | its publication reads refused by a history cause of no value, and its reservation has no history cause | `publish_refused` and `reserve_unasked`: `tenure_form.rs` 52 to 69, `tenure_form.start.rs` 53 to 68; `ops.rs` 297 and 326 |
| The try at the capture mutex in a settle | the membership guard, which settles a poisoned mutex at once | the membership lock | `membership`: `tenure_form.rs` 87 to 90, `tenure_form.start.rs` 85 to 88; `acknowledged` of `ops.rs`, 426 to 442, at each settle that ends published fills |
| The limits of the log | the flush interval narrowed to 32 bits, and a rest of fifty milliseconds | the flush interval as given, and no rest | `limits`: `tenure_form.rs` 71 to 85, `tenure_form.start.rs` 70 to 83 |
| The certified end of the log | the volume counts every durable block as certified, once, at the opening | no call: that volume holds no certified end | `certified`: `tenure_form.rs` 107 to 110, `tenure_form.start.rs` 101 to 104 |
| The volume's configuration | the fixture's test volume on the thread's CPUs, with the write join of the shape's values | a configuration that the form writes out, with no write join | `volume_form.rs` 5 to 12, `volume_form.start.rs` 10 to 48; `configs` of `layout.rs`, 161 to 180 |
| A block that seals while a unit command of the pass is out | the unit commands and the journal's writer hold cells of their own: the block is staged once a maintenance buffer is free | both share the volume's journal cell: the block waits for the command's end | `mod.rs` 3; `unit` of `pass.rs`, 390 to 451 |
| The retry of a stage that finds the journal cell empty and takes no block, for want of a maintenance buffer or of the recovery share's room | the writer sets its retry one nanosecond ahead of its sample, the retry time of the device kind `ebs`, which the next counted poll of the tenure's clock reaches | the writer sets its retry one flush interval ahead of its sample, which the tenure's clock does not reach: on that tree no later poll tries the stage again by the clock, and the block and each block behind it stay unwritten | the volume's journal stage: `storage/volume/checkpoint.rs` 645 to 647 and 720 here, 478 in the start commit; `suffix_retry_ns` of `storage/device/shape.rs`, 1202 to 1208, which the start commit does not hold; `FLUSH_NS` of `layout.rs`, 31 to 32. This is another wait than the shared cell's in the row above: it begins with the cell empty |
| A loss that the driver latched while the tenure sent nothing | read by the volume's reading: at a unit of the pass, at a fill's acknowledgment and at the drain | shown to a submit alone | `spent` of `tenure.rs`, 619 to 629; `drain` and `read_back` of `tenure.rs`, 898 to 923 and 1023 to 1043 |

Outside the timed code the two forms differ in the device directory's handle and the retirement of its authorization, the authority of the cold attach, the opening of the suffix log, the cell's values of a tenure, the probe and the read of the admitted serial, the seal of the record, whose retirement on that tree removes the entry at the record's name and holds no file of a publication, the inputs of the checker's judge runs, and the cases' plan and write join.

Five cases of the module read otherwise over that tree than over this one. What each bears on:

- **The order of two commands.** With no log open, that tree's cell sends a get's read ahead of a fill's write where the module sends the write first (`with_no_log_open_the_operations_give_the_cells_outcomes_and_device_acts`). The module's operations are the ones that both trees measure, so a baseline and a candidate send the same order.
- **A device directory that is not private.** Over that tree it is refused behind the session's draw, where this tree refuses it ahead of the draw (`the_open_refuses_ahead_of_the_sessions_draw`). The directory is laid private ahead of every run.
- **Another writer's file at the authorization's staging name.** Over that tree the revocation does not refuse it (`a_gate_and_a_draw_that_hold_the_holder_read_its_occupancy_alone`). A run's device directory holds no other writer's file.
- **One poll of the log's opening.** Over that tree the opening takes one poll more where the gate asks the journal writer to look (`a_unit_command_of_the_opening_goes_out_beside_a_journal_writer_asked_to_look`). The opening stands ahead of the load and inside no timed stretch.
- **The seal's case.** `each_input_the_io2_workload_s_seal_pins_holds_its_pinned_digest` reads the kind's workload file, which that tree does not hold. It bears on no run.

One difference that no case of the five shows bears on a baseline as well: over that tree a volume's reading does not reach a loss that the driver latched while the tenure sent it nothing. On both trees the check behind a run makes one read of the volume, which a lost device fails, so a run on a device that was lost ahead of that read is cut on both. A loss that is latched behind that read and ahead of the close is read on this tree alone.
