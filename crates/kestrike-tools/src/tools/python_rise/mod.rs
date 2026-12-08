//! The tool `python-rise` fails a range of commits by four rules: [`frozen`] for a Python path
//! outside the base's exceptions, [`fault`] for a Python path they name, [`raised`] for a row
//! file, and [`faults`] for every other file.
//!
//! [`read`] judges each commit on the first-parent line of a range against its first parent by
//! those rules, using the exception paths that [`named`] reads from the base's
//! [`EXCEPTIONS`], and [`run`] writes the verdict. The row files' path, count and line rule stand in
//! [`ROWS`], [`ceiling`] and [`feeds`], which the case `python_lines` reads the checkout by.

pub const NAME: &str = "python-rise";

mod command;
mod exceptions;
mod range;
mod rows;
mod rule;
mod script;

pub use command::run;
pub use exceptions::{EXCEPTIONS, MEMBERS, named};
pub use range::{Range, Refusal, read};
pub use rows::{ROW_BYTES, ROWS, ceiling, feeds, row_path, rowed};
pub use rule::{Before, CHANGED, Change, Counts, Row, fault, frozen, raised, shown};
pub use script::{Kind, NAMES_PYTHON, faults, kind, starts};
