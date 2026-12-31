//! An immutable map path can be replaced without changing any page reachable from its old root.

mod entry;
mod pages;
#[cfg(test)]
mod pages_tests;
mod tree;

pub use entry::{Error, Mapping, Op, Place, Refused, Stored};
pub use pages::{Page, PageId, Pages};
pub use tree::{ChangedPages, PageChange, Tree};
