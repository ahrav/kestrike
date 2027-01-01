//! [`run`] parses the Verus judge's arguments and runs its command over the declaration
//! `verification/verus/expected.json` relative to the supplied top, and [`declaration`] defines the
//! declaration's shape. The `identity` module builds only on Linux; [`check_identity`] builds on
//! every target. [`inventory`] checks the trust inventory and the scanned sources for the word
//! `reconcile`, and [`modules`] maps the package root's modules for that check.

mod check;
mod command;
#[cfg(test)]
mod commits_support;
pub mod declaration;
#[cfg(target_os = "linux")]
mod identity;
pub mod inventory;
pub mod judgment;
pub mod modules;
pub mod receipt;
pub mod theorems;

pub use check::check_identity;
pub use command::run;
pub use declaration::{NESTING, OPTIONS, PINS, check_declaration, read_within, source_names};
