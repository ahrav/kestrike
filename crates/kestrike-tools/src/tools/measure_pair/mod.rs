//! `measure-pair lines --workload FILE --samples FILE [--targets FILE]` reads one samples file of
//! the host pair into the `MEASURE` lines of its device kind, on standard output, with its notes
//! on standard error.
//!
//! The file's first line names its form. An object whose `form` is 2 is a measuring driver's
//! file, which `driven` reads and `schedule` holds to the tape of the workload file and the
//! header's seed; it gives the seven rows of `rows::ROWS`, each as a line or, where the row has
//! no figure, as a note. A first line of any other shape is refused. The tool takes no word for
//! the class of a run.
//!
//! A latency is a sample's end less its intended send, a quantile the nearest rank
//! `ceil(q * n)` of `measure::bounds` with the two ranks of its 95 percent interval as `low` and
//! `high`, and a line the text `measure::judge` writes, with the run's members as its last
//! member where the run names any. With `--targets` a line is printed only for a row the
//! targets file holds, and each row left out gives a note. A refused input prints no line.

pub const NAME: &str = "measure-pair";

mod command;
mod driven;
#[cfg(test)]
#[path = "fixtures_tests.rs"]
mod fixtures;
mod rows;
mod run;
mod schedule;
mod tape;

pub use command::run;
