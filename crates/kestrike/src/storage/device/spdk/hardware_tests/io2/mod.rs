//! The device kind `io2`: one Multi-Attach io2 volume on its owner host, bound as the binder's kind `ebs`. The ignored case `measure` runs two arms on one tape and one seed: the arm "capture", a tenure of its own whose hits run with a stepped capture pass in flight, and then the arm "none", the cell's five phases. Every item of the cell is called through its `pub(crate)` surface.
//!
//! Two items of this module are open to a sibling module of the hardware tests, which calls them and does not write them again: the admission of the kind word `io2`, `admission::admitted`, and the relay of the judge, `measure::relayed`, which takes the judge inputs, the measures and the suffix of its caller's own arm.

pub(super) mod admission;
mod admission_tests;
pub(super) mod measure;
mod measure_tests;
mod pass;
mod pass_tests;
mod relay;
mod relay_tests;
mod stand;
mod stand_tests;
mod tenure;
mod tenure_tests;
