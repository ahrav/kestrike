//! An atomic census maps declarations to the files their visibility reaches.
//! The caller trusts both its source tree and the census that names files. Absolute names, links and
//! parent components can select sources outside the checkout.

mod command;
mod files;
mod judge;
mod pattern;
mod scan;
mod serialized;
mod sites;
mod spans;
mod store;
mod words;

#[cfg(all(test, target_os = "linux"))]
mod judge_tests;
#[cfg(test)]
mod recorded_tests;
#[cfg(test)]
mod store_tests;
#[cfg(test)]
pub(crate) mod test_support;

pub use command::{Cited, command, run};
pub use judge::{Census, Judgment, SURFACES, UNREAD_JOBS, Witness};
pub use serialized::Refusals;
pub use sites::{Caller, PRODUCTION, Site};
pub use spans::{Span, enclosing_fns, innermost};
pub use store::{End, Source, Store, View, flat};
pub use words::Fields;
