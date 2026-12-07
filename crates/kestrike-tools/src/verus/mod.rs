//! [`run`] parses the Verus judge's arguments and runs its command over the declaration
//! `verification/verus/expected.json` relative to the supplied top, and [`declaration`] defines the
//! declaration's shape.

mod command;
pub mod declaration;
mod identity;

pub use command::run;
pub use declaration::{OPTIONS, PINS, check_declaration, source_names};
pub use identity::check_identity;
