//! Test ids select module scopes by the declarations reachable from each crate root.

mod declarations;
#[cfg(test)]
pub(crate) mod recorded_tests;
mod roots;
#[cfg(test)]
mod roots_tests;
mod walk;
#[cfg(test)]
mod walk_tests;

pub use walk::{Scope, module_scopes};
