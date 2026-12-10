//! The ordering judges, whose scenario sweeps planted ordering controls alone: the record checks they
//! share, the figure of how reliably one sweep catches each control, and the validity of a run of that
//! scenario.

mod bound;
pub mod figure;
pub mod records;
pub(super) mod storage;
#[cfg(test)]
pub(crate) mod sweep_support;
pub mod validity;

pub use figure::Figure;
pub use validity::Validity;
