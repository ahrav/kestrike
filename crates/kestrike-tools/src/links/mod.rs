mod anchor;
mod answer;
mod check;
mod child;
mod next;
mod question;
mod registry;

pub use answer::{Failed, Half, Source};
pub use check::{Outcome, check};
pub use child::{ENDING, Failure, Links, Started, start};

#[cfg(test)]
#[path = "../links_tests.rs"]
mod tests;
