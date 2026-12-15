//! A tenure of the kind `io2` whose suffix log, the journal above a checkpoint's cut, is open, for a measure of fills and hits in such a tenure. The module opens a tenure of its own through a rig, since the cell's tenure hands its mutable volume to the cell alone: `layout` plans the tenure's storage with journal blocks for its fills' records, `tenure` opens it cold, opens its log behind a first capture pass and Publish over a simulated store of its own, and shuts it, and `ops` runs gets and fills over it.
//!
//! Each fill's publication appends its INSERT or REPLACE record through the product's publication, and the volume's own writer writes the record's block. With no log open the module's open and operations send a device the commands of the cell's cold open and operations, in their order, which a case over the simulated rig holds.

pub(super) mod layout;
mod layout_tests;
pub(super) mod ops;
mod ops_tests;
pub(super) mod tenure;
mod tenure_tests;
