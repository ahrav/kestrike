//! Peak measurements trust the caller's record directory and the binaries started there.

mod check;
mod entry;
mod pattern;
mod run;
#[cfg(test)]
mod tests;

pub use check::verdict;
pub use entry::entry;
