//! The driver compiled a second time with one planted break: the comparison replaced by a
//! constant false. `closed.rs`, `driver.rs` and `steady.rs` are loaded by `#[path]` as they stand,
//! the way a program outside this crate compiles the driver's own files, beside the siblings they
//! name. The sibling `content` is the planted one, so this driver takes every hit as its key's
//! content.

use super::support_tests::Rig;
use super::{client, samples, tape};

mod content {
    pub(super) use super::super::content::fill;

    /// The planted break: no returned byte differs from a key's content.
    pub(super) fn difference(_: u64, _: usize, _: usize, _: &[u8], _: &[u8]) -> Option<u64> {
        None
    }
}

#[allow(clippy::duplicate_mod)]
#[path = "closed.rs"]
mod closed;
#[allow(clippy::duplicate_mod)]
#[path = "driver.rs"]
mod driver;
#[allow(clippy::duplicate_mod)]
#[path = "steady.rs"]
mod steady;

/// The planted driver on `rig`, writing to `out`.
pub(super) fn drive(
    rig: &mut Rig,
    tape: &tape::Tape,
    out: &mut Vec<u8>,
) -> Result<(), driver::Stop> {
    driver::drive(rig, tape, false, None, out)
}
