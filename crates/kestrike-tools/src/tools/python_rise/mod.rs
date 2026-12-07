//! The tool `python-rise` fails a range of commits in which a Python file is new or grows.
//!
//! [`read`] judges each commit on the first-parent line of a range against its first parent by
//! [`fault`], and [`run`] writes the verdict. The row files' path, count and line rule stand in
//! [`ROWS`], [`ceiling`] and [`feeds`], which the case `python_lines` reads the checkout by.

pub const NAME: &str = "python-rise";

mod command;
mod range;
mod rows;
mod rule;

pub use command::run;
pub use range::{Range, Refusal, read};
pub use rows::{ROW_BYTES, ROWS, ceiling, feeds, row_path};
pub use rule::{Before, Change, Counts, Row, fault, shown};
