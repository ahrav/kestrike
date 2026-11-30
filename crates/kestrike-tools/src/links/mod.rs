//! A tree's TLC runner, `tla/check.py`, and its Verus judge, `scripts/judge-verus.py`, asked through one
//! `python3` child.
//!
//! [`start`] starts the child for a root, and the child loads the root's two files once. The handle then
//! asks one request at a time: a model's definitions, the identifiers of a list of texts, the runner's
//! cases for a model's file name, and a cited Rust file's two texts. Each answer carries the request's
//! number, and it is the function's result or the failed step ([`Failed`]); a failed step leaves the
//! child answering. Each way the child itself fails is one sentence ([`Failure`]), after which the
//! handle asks nothing more and the child is reaped.
//!
//! The module trusts the root it is given: the child executes the root's `tla/check.py`, which runs
//! first, and, only where that loaded, `scripts/judge-verus.py`, which loads `scripts/judge-rc11.py`
//! beside itself. `-I` keeps the `PYTHON*` variables, the user's site directory and the working
//! directory out of the child's imports, and `-B` keeps it from writing bytecode files. The module
//! prints nothing; what the two files print reaches the standard error the caller gives.

mod anchor;
mod answer;
mod check;
mod child;
mod next;
mod question;
mod registry;

pub use answer::{Definitions, Failed, Half, Row, Source};
pub use check::{Outcome, check};
pub(crate) use child::nonblocking;
pub use child::{ENDING, Failure, Links, Started, start};

#[cfg(test)]
#[path = "../links_tests.rs"]
mod tests;
