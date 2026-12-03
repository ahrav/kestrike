//! The measurements and verdicts of one repeat of a recovery package, computed from the lines the repeat
//! prints; [`check`] holds a manifest's `packages` object to its rules, [`gaps`] lists one package's
//! open items, and [`credit`] decides a package's credit; [`judge`] returns the package receipt for a
//! campaign of repeats.
//!
//! A rule returns a value or a [`Refusal`] in the hit gate's form, whose [`Kind`] says who words its
//! sentence. Every input arrives as an argument, or as a file an argument names where [`admit`] reads a
//! repeat's receipt and raw artifacts, and every rule's outcome leaves as the return value. [`run`] reads the
//! manifest and the campaign that its arguments name, writes its outcome to standard output, to
//! standard error or to the file that `--output` names, and returns its exit code.

mod admit;
#[cfg(test)]
pub(crate) mod campaign_support;
mod command;
#[cfg(test)]
pub(crate) mod filled;
mod judge;
mod measure;
mod packages;
#[cfg(test)]
pub(crate) mod repeat_support;
mod shapes;
#[cfg(test)]
pub(crate) mod test_support;

pub use crate::hit_gate::{Kind, Refusal};
pub use admit::{Repeat, admit, complete_lines, lines, parse};
pub use command::run;
pub use judge::{CAMPAIGN_KEYS, ENVELOPE, campaign_id, judge, worst};
pub use measure::{Line, Lines, Measurements, measure, verdicts};
pub use packages::{KINDS, MAX_REPEATS, check, credit, gaps};
pub use shapes::{Injection, WITNESS};
