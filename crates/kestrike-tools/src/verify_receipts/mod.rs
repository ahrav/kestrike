//! Judge each CI job by the `result` member of its entry in a JSON object keyed by job name.
//! The caller supplies the arguments after the tool name, the bytes of `RESULTS` (or `None`
//! for an unset variable), and the two output streams. The caller handles startup failures
//! before submitting those inputs.

mod arguments;
mod completion;
mod controls;
mod entry;
mod evidence;
mod fault;
mod fuzz;
mod gate;
mod items;
mod policy;
mod report;
mod results;
mod shapes;
mod shared;
mod values;
mod views;
mod workspace;

pub use completion::Completion;
pub use controls::{control_gaps, control_runs};
pub use entry::run;
pub use fault::Fault;
pub use fuzz::fuzz_completion;
pub use items::{Item, Items, Kind};
pub use shapes::{Expected, check_shape, identity_gap, receipt_shape_gap};
pub use shared::{
    Crash, READ_DEPTH, READ_LIMIT, Unread, bounded_read, dict_of, nonblank, positive, read_json,
    same_json,
};
pub use views::{Views, rust_views};
pub use workspace::{GATE, Job, bound_bytes, contract_passed, raw_gaps, structure_gaps};

#[cfg(test)]
mod controls_tests;
#[cfg(test)]
mod delivery_tests;
#[cfg(test)]
mod entry_tests;
#[cfg(test)]
mod fault_tests;
#[cfg(test)]
mod fuzz_tests;
#[cfg(test)]
mod items_tests;
#[cfg(test)]
mod policy_tests;
#[cfg(test)]
mod recorded_tests;
#[cfg(test)]
mod shapes_tests;
#[cfg(test)]
mod shared_tests;
#[cfg(test)]
mod table_tests;
#[cfg(test)]
mod test_support;
#[cfg(test)]
mod views_tests;
#[cfg(test)]
mod workspace_tests;
