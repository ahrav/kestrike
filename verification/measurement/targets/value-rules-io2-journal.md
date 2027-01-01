# Value rules of the kind `io2`: the rows of a tenure whose journal is open

These rules cover five rows that the ignored case `measure` of `crates/kestrike/src/storage/device/spdk/hardware_tests/io2_journal/` prints, each under the kind's word: `fill-latency-p99-journal` and `hit-latency-p99-journal` of the span "journal", `fill-latency-p99-journal-capture` and `hit-latency-p99-journal-capture` of the span "journal-capture", and `fill-throughput-journal` of the load. The raw volume's ceiling of each row is printed under the same id by the ignored case `characterize` of that module's `ceiling.rs`.

This file holds no measured figure and no target. A figure of a row is owed until the row is appended to the kind's targets and judged: until then none of the five is a target of the kind, no workload names the case, and a report states the figure as owed.

## The run

One run is one tenure on a bound Multi-Attach io2 volume: a zeroing of the prefix of the tenure's plan, a cold open, the opening of the suffix log, the journal above a checkpoint's cut, behind a first capture pass and its Publish to a store of the run's own, a closed-loop load of the tape's load rows, the span "journal", the span "journal-capture", the pass's unpaced end and the stop. The span "journal" plays the tape's steady rows at their intended times with no pass in flight. The span "journal-capture" plays the same rows under one paced capture pass, its hits unshifted and each miss key raised by the first span's count of misses, so that it fills keys that no row filled before. The judge runs on a samples file a span, and each line carries the member `warm_install_run`, as a line of the kind's first measure does.

## What a row stands on

A group of lines is printed only where its own stretch stands, and a group that is withheld states one word in `RECORD`, while the other groups are printed.

- The load's line: the load ran whole with the log open and no fill refused.
- The two lines of the span "journal": no poll of the span read a pass in flight or released, the log read open at the span's two ends, no fill was refused, and the log's records rose by the span's acknowledged fills.
- The two lines of the span "journal-capture": the same, but the pass stood in flight for 95 percent of the span or more, read released at no poll, and ran intact to its end.

A cut of the tenure outside its stretches, and an end of the run that is not clean, withhold every line. The ignored case `judged` of the module reads the run's record alone and holds each of these conditions again from the numbers the record states.

## The statements

**(a) The rows are measured by the module's own open and operations.** The module opens a tenure of its own and runs its own gets and fills, since the cell's tenure hands its volume to the cell alone. The case `with_no_log_open_the_operations_give_the_cells_outcomes_and_device_acts` of `ops_tests.rs` holds that open and those operations, with no log open and over a plan of the cell's layout, to the outcomes and to the device commands of the cell's, in their order, over the simulated rig. So the difference of a row from its twin among the kind's first rows, the row of the same measure with no `-journal` in its name, holds the journal and no change of the operations. It holds one thing more: each poll of either span takes the step of the module's paced rig, which counts the poll in the tenure's clock and reads the storage's word for a pass by one try of the capture mutex, where the kind's first measure reads that word in its capture arm alone. `fill-latency-p99-journal-capture` has no twin: the kind's first measure times no fill under a pass.

**(b) What the composition holds and does not hold.** It holds the record that a fill's publication appends to the open log, through the product's publication; the block write that the volume's own journal writer makes; and a capture pass made through the storage's own capture calls, one transition a poll. It does not hold the duties' pass, the store lane, a Publish to a production store, or a clock under which a flush interval fires by a block's age. The first Publish of a tenure goes to a simulated store of the run's own, and the paced pass ends unpublished. No figure of this file is a figure of the shipped flush, 2 ms for this volume (`suffix_flush_ns` of `crates/kestrike/src/storage/device/shape.rs`), or of an owner with its duties.

**(c) The suffix the spans run over.** Both spans run over a suffix that holds a record for every loaded object and for every fill of the spans, since the tenure publishes once, ahead of its load. A product's tenure that has published since its load holds a shorter one.

**(d) What a fill's time ends at.** A fill is timed to the owner's acknowledgment. Its record reaches the volume when its block fills, or at a pass's start, and until that block is written the record can be lost at an interruption. The run reads the log's unwritten blocks, those sealed and not yet written, at each stretch's two ends and at each settle that ended published fills, and `RECORD` states the most it read and where it read them; the largest count between two readings is not known.

**(e) The bounds, as working values.** One reservation covers the whole region: the suffix's opening reserves every journal block of the plan, and the tenure certifies and extends nothing behind it. A block seals by fullness alone, or at a pass's start, and never by its age. So the tenure's journal block writes are a lower bound of a shipped owner's, and the rate line is an upper bound of a shipped owner's rate with its journal.

**(f) The three rates of a span, derived.** The kind's workload states 1,000 requests a second, a miss share of 0.05, and four classes of 8,192, 15,743, 241,011 and 8,076 bytes, weighed alike. A fill's record takes 161 bytes of a block of 4,096. From these, each number derived and none measured:

- 50 fills a second (derived: the rate by the miss share);
- near 2 journal blocks a second that the tenure writes (derived: 50 records of 161 bytes in blocks of 4,096 bytes);
- 50 journal blocks a second at the most for a shipped owner, one a fill (derived);
- 1.75 commands a row (derived: one command for a body of up to 65,536 bytes and four for one of 241,011, over the four classes weighed alike);
- near 1,750 commands a second that the tape asks of the volume where a get that misses sends none, and 1,840 where it sends as many as a hit (derived).

One block a fill would add up to 3 percent to the commands that the tape asks, and no row says what that would do to a latency. `RECORD` states, for each span, the blocks that the log sealed beside the span's acknowledged fills.

**(g) The 95 percent rule.** Once a poll the case reads the storage's word for its pass and sums the microseconds in flight and released. The two lines of the span "journal-capture" are printed only where the pass stood in flight for 95 percent of the span or more and read released for none of it. Under that share, or with released time, the run prints every other line that stands and states in `RECORD` which of the two withheld these.

**(h) A hit row within the noise floor of its twin.** A hit row whose baseline stands within the noise floor of its twin among the kind's first rows is recorded with both figures and is not appended.

## The tenure's clock

The tenure's clock stands still but for one nanosecond at each poll of a paced pass and of a timed span, so that a stage of the journal's writer that lacked a buffer is tried again; no block reaches its flush interval, and each seals when it is full or at a pass's start. The polls that make that nanosecond are the module's one constant, `POLLS_A_NS` of `layout.rs`, which stands at 1; the steps of the check behind a run count as those polls do; and `RECORD` states the count of a run, so that a count near the clock's last reading is seen.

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

Five cases of the module read otherwise over that tree than over this one. What each bears on:

- **The order of two commands.** With no log open, that tree's cell sends a get's read ahead of a fill's write where the module sends the write first (`with_no_log_open_the_operations_give_the_cells_outcomes_and_device_acts`). The module's operations are the ones that both trees measure, so a baseline and a candidate send the same order.
- **A device directory that is not private.** Over that tree it is refused behind the session's draw, where this tree refuses it ahead of the draw (`the_open_refuses_ahead_of_the_sessions_draw`). The directory is laid private ahead of every run.
- **Another writer's file at the authorization's staging name.** Over that tree the revocation does not refuse it (`a_gate_and_a_draw_that_hold_the_holder_read_its_occupancy_alone`). A run's device directory holds no other writer's file.
- **One poll of the log's opening.** Over that tree the opening takes one poll more where the gate asks the journal writer to look (`a_unit_command_of_the_opening_goes_out_beside_a_journal_writer_asked_to_look`). The opening stands ahead of the load and inside no timed stretch.
- **The seal's case.** `each_input_the_io2_workload_s_seal_pins_holds_its_pinned_digest` reads the kind's workload file, which that tree does not hold. It bears on no run.

One difference that no case of the five shows bears on a baseline as well: over that tree a volume's reading does not reach a loss that the driver latched while the tenure sent it nothing. On both trees the check behind a run makes one read of the volume, which a lost device fails, so a run on a device that was lost ahead of that read is cut on both. A loss that is latched behind that read and ahead of the close is read on this tree alone.
