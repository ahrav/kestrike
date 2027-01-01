//! An immutable map path can be replaced without changing any page reachable from its old root.

#[cfg(test)]
mod device_tests;
mod entry;
mod head;
#[cfg(test)]
mod head_tests;
mod pages;
#[cfg(test)]
mod pages_tests;
mod tree;

pub use entry::{Error, Mapping, Op, Place, Refused, Stored};
pub use head::{Applied, Edit, Map};
pub use pages::{Page, PageId, Pages};
pub use tree::PageChange;
