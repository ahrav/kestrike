//! The device kind `io2`: one Multi-Attach io2 volume on its owner host, bound as the binder's kind `ebs`. This module holds the capture tenure of the kind's measure, a tenure of its own whose hits run with a stepped capture pass in flight, and that pass. Every item of the cell is called through its `pub(crate)` surface.

mod pass;
mod pass_tests;
mod tenure;
pub(super) mod tenure_tests;
