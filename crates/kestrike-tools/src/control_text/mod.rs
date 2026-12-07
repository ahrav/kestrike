//! Test ids select module scopes by the declarations reachable from each crate root.

mod declarations;
#[cfg(test)]
mod recorded_tests;
mod roots;
mod walk;

pub use walk::{Scope, module_scopes};
