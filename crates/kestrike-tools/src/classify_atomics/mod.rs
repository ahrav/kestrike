//! Source readings for a census of atomic declarations. The caller supplies a trusted checkout.

mod files;
mod pattern;
mod spans;
mod store;
mod words;

#[cfg(test)]
mod recorded_tests;
#[cfg(test)]
mod store_tests;
#[cfg(test)]
pub(crate) mod test_support;

pub use spans::{Span, enclosing_fns, innermost};
pub use store::{End, Source, Store, flat};
pub use words::Fields;
