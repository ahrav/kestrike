mod anchor;
mod check;
mod next;
mod registry;

pub use check::{Outcome, check};

#[cfg(test)]
#[path = "../links_tests.rs"]
mod tests;
