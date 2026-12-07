//! The caller supplies the arguments after the tool name, the bytes of `RESULTS` (or `None`
//! for an unset variable), and the two output streams.

mod arguments;
mod entry;
mod gate;
mod policy;
mod report;
mod results;

pub use entry::run;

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
