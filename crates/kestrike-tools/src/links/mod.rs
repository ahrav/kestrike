mod anchor;
mod check;
mod next;
mod registry;

pub use check::{Outcome, check};
pub(crate) use registry::{REGISTRY, input_paths};

#[cfg(test)]
#[path = "../links_tests.rs"]
mod tests;
