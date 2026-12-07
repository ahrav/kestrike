//! Judge each CI job by the `result` member of its entry in a JSON object keyed by job name.
//! The caller supplies the arguments after the tool name, the bytes of `RESULTS` (or `None`
//! for an unset variable), and the two output streams. The caller handles startup failures
//! before submitting those inputs.

mod arguments;
mod entry;
mod gate;
mod policy;
mod report;
mod results;

pub use entry::run;

#[cfg(test)]
mod delivery_tests;
#[cfg(test)]
mod entry_tests;
#[cfg(test)]
mod policy_tests;
#[cfg(test)]
mod recorded_tests;
#[cfg(test)]
mod table_tests;
#[cfg(test)]
mod test_support;
