//! A tenure of the kind `io2` whose suffix log, the journal above a checkpoint's cut, is open, for a measure of fills and hits in such a tenure. The module opens a tenure of its own through a rig, since the cell's tenure hands its mutable volume to the cell alone: `layout` plans the tenure's storage with journal blocks for its fills' records, `tenure` opens it cold, opens its log behind a first capture pass and Publish over a simulated store of its own, and shuts it, `ops` runs gets and fills over it, `pass` steps one paced capture pass over it, through the tenure's one possibly-named set, while gets and fills run, and `run` plays a tape over a stand: a zeroing, the open, the load, a span with no pass and a span under the pass, with a samples file a span.
//!
//! Each fill's publication appends its INSERT or REPLACE record through the product's publication, and a block that seals is queued for the volume's own writer. A poll of the volume stages a queued block's write where the journal cell is free, and a later poll delivers that write's end, which the writer counts at its next stage: the log reads a block written from that count on, so a staged block is not yet a written one, and a reading of the log's written blocks counts ends, not stages. With no log open and a plan whose layout is the cell's, the module's open and operations send a device the commands of the cell's cold open and operations, in their order, which a case over the simulated rig holds; a plan of another prefix places its payload commands at other device ranges.

pub(super) mod layout;
mod layout_tests;
pub(super) mod ops;
mod ops_tests;
pub(super) mod pass;
mod pass_tests;
pub(super) mod run;
mod run_tests;
pub(super) mod tenure;
mod tenure_tests;
