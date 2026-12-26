//! The module checks a lane's committed measurement, run host, guest settings and deadlines against
//! the rules for `asan` or `qemu`, and reports one sentence per gap in rule order.
//! [`command`] writes a qualified envelope or a step deadline to the supplied streams.
//!
//! The rules inspect JSON [`Value`](crate::json::Value) data and report gaps as
//! [`Text`](crate::text::Text). The deadline and host rules take a [`Basis`], which [`Basis::new`]
//! builds only when [`measurement_gaps`] returns an empty result. [`deadline_gaps`] accesses the
//! inventory's `qemu` entry through a caller-supplied function.
//!
//! A sentence writes a value that is an array or an object through `python::repr`, which recurses once
//! for each level of the value's nesting, so the rules need each value they read within
//! [`json::MAX_DEPTH`](crate::json::MAX_DEPTH) levels, the JSON reader's limit.

mod command;
mod deadline;
mod fault;
mod host;
mod measurement;
mod records;
mod refusal;
mod steps;
mod writer;

pub use command::command;
pub use deadline::{FACTORS, deadline_gaps, unmeasured_seconds};
pub use fault::Fault;
pub use host::{guest_resource_gaps, host_gaps};
pub use measurement::{
    ACCELERATORS, Basis, DEADLINES, Domain, FIGURE_BOUND, GUEST_RESOURCES, Kinds, figures,
    measured_host, measurement_gaps, positive,
};
pub use records::{RowsGap, archive_rows_gap};
pub use refusal::{Refusal, WriterFault};
pub use writer::{
    Accel, ArchiveRows, Args, AsanArgs, MEASURED_LINE, QemuArgs, REFERENCE_LINE, Run,
    UNPROTECTED_REFERENCE, envelope, envelope_text, measured_line, measured_rows,
    protected_reference, reference_rows,
};

#[cfg(test)]
#[path = "gaps_tests.rs"]
mod tests;
