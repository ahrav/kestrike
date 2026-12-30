//! Cut to the two items that `hardware_tests.rs` names: the cases of this module are fitted to a later form of that
//! file, and no measured run starts one.

pub(super) mod tap;

/// The value of `record::LINE_BOUND`.
pub(super) const LINE_BOUND: std::time::Duration = std::time::Duration::from_secs(2);
