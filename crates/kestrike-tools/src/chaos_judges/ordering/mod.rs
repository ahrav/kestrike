//! The ordering judges, whose scenario sweeps planted ordering controls alone: the record checks they
//! share and the validity of a run of that scenario.

pub mod records;
#[cfg(test)]
pub(crate) mod sweep_support;
pub mod validity;

pub use validity::Validity;
