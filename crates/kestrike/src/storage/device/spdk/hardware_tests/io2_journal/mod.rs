//! A tenure of the kind `io2` whose suffix log, the journal above a checkpoint's cut, is open, for a measure of fills and hits in such a tenure. The module opens a tenure of its own through a rig, since the cell's tenure hands its mutable volume to the cell alone: `layout` plans the tenure's storage with journal blocks for its fills' records, `tenure` opens it cold, opens its log behind a first capture pass and Publish over a simulated store of its own, and shuts it, `ops` runs gets and fills over it, `pass` runs one paced capture pass over it through the storage's own capture calls, `run` plays a tape's load and its two timed spans over one such tenure, the second span under the pass, `measure` holds the ignored case that makes that run on a bound volume, prints the rows that stand and publishes its record, and `judged` the ignored case that reads that record and prints one result line.
//!
//! Each fill's publication appends its INSERT or REPLACE record through the product's publication, and a block that seals is queued for the volume's own writer. A poll of the volume stages a queued block's write where the journal cell is free and the writer has the checkpoint unit's authorization, a maintenance buffer and the recovery I/O share's room for it; on this tenure's clock, which stands still, a stage that lacks one of the three leaves that block and each block behind it unwritten for the rest of the tenure, as the doc of `FLUSH_NS` in `layout` states. The clock stands still but under the paced rig of `pass` and in the check behind a run, whose steps move it by one nanosecond for each `POLLS_A_NS` polls of the tenure's one count, so that the writer tries such a stage again at a later poll; no block reaches its age on either clock. Over the storage of the kind's start commit the writer's retry lies one flush interval ahead of its sample, which no poll gives: there a unit command holds the journal cell, the writer does not look at the log while the cell is held and sets no retry, and the block is staged once the command's end has freed the cell. The stage also takes the capture mutex by one try: a try that another holder keeps from it skips that stage and sets no retry time, so a later poll stages the block at the same clock reading once the mutex is free. A later poll delivers a staged write's end, which the writer takes at its next stage under the capture mutex: a successful end makes the log read the block written, and a failed end leaves it queued for its retry, up to the volume's retries, past which the metadata ends. A staged block is not yet a written one, and a reading of the log's written blocks counts successful ends, not stages. With no log open, a case over the simulated rig holds the module's open and operations, over a plan whose layout is the cell's, to the commands that the cell's cold open and operations send a device, in their order, for the sequences of gets and fills that case runs; a plan of another prefix places its payload commands at other device ranges.
//!
//! `layout_tests` requires the compiled `volume_form.rs` and the text fixture `volume_form.start.rs` to declare matching function names and signatures, including exactly one `volume_on` in each file. `tenure_tests` requires the compiled `tenure_form.rs` and the text fixture `tenure_form.start.rs` to declare the same functions with the same signatures and the same type names: the tenure's files reach each item that the tree of the kind's start commit lacks through that pair, so a lay of the whole module over that tree keeps this root and puts the two start forms in the place of their compiled forms.
//!
//! `ceiling` holds the ids that the raw volume's ceilings of this measure are printed under, and the ignored case that prints them through the raw driver of `io2_ceiling`; `mod.start.rs`, which no `mod` line names, is this root's form over the start commit's tree, where those files alone are laid.

mod ceiling;
mod ceiling_tests;
mod judged;
mod judged_tests;
pub(super) mod layout;
mod layout_tests;
mod measure;
mod measure_tests;
pub(super) mod ops;
mod ops_tests;
pub(super) mod pass;
mod pass_tests;
pub(super) mod run;
mod run_tests;
mod sealed_tests;
pub(super) mod tenure;
mod tenure_form;
mod tenure_tests;
mod volume_form;
