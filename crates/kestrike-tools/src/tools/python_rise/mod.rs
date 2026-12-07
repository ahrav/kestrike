//! The tool `python-rise` fails a range of commits in which a Python file is new or grows, a row
//! file is new or raised, a file gains a line that starts a Python interpreter, or a shell file
//! is new, unless the base's exceptions file names the path.
//!
//! [`read`] judges each commit on the first-parent line of a range against its first parent by
//! [`fault`], [`raised`] and [`faults`] under the paths that [`named`] reads of the base's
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
pub use rule::{Before, Change, Counts, Row, fault, raised, shown};
pub use script::{Kind, NAMES_PYTHON, faults, kind, starts};
