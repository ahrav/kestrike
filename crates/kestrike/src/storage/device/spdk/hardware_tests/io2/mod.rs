//! The device kind `io2`: one Multi-Attach io2 volume on its owner host, bound as the binder's kind `ebs`. This module holds the capture tenure of the kind's measure, a tenure of its own whose hits run with a stepped capture pass in flight, and that pass. Every item of the cell is called through its `pub(crate)` surface.
//!
//! The module's files are laid unchanged over the tree of the start commit that the baseline's executor is built from, so they call only items of the cell that both that tree and this one hold with one signature. The tenure's setup and the capture tenure's zeroing and open call the cell's steps that take a directory and hand them the held form of the owner lock's directory (`tenure::held_form`), a path through the lock's own descriptor: each step acts in the locked directory, whatever its name leads to by then, through items that both cells hold.

pub(super) mod admission;
mod admission_tests;
pub(super) mod pass;
mod pass_tests;
pub(super) mod relay;
mod relay_tests;
pub(super) mod stand;
mod stand_tests;
pub(super) mod tenure;
mod tenure_tests;
