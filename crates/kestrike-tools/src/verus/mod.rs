//! [`run`] parses the Verus judge's arguments and runs its command over the declaration
//! `verification/verus/expected.json` relative to the supplied top, and [`declaration`] defines the
//! declaration's shape.

mod command;
pub mod declaration;
pub mod inventory;
pub mod modules;

pub use command::run;
pub use declaration::{OPTIONS, PINS, check_declaration, source_names};
