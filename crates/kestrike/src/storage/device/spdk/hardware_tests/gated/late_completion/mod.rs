//! A completion that arrives after its timeout, on the gated owner.
//!
//! - [`count`] holds the timeout's variable and the wrapper of the disk that counts the commands whose terminal
//!   came later than that timeout, with what the owner's watch keeps and its record states of them.
//! - [`rig`] holds the adapter that starts the driver with that I/O timeout over the cell's rig, which asks
//!   none, and the adapter that hands the cache a counting driver.
//! - [`delay`] reads the cell's record of its delay on the volume.
//! - [`form`] holds the form of a cycle, the record that states it and the rules that read a cycle by its
//!   owner's record; the rule on the cycle's last `reuse` stands in `crash.rs` beside the reuse record, and
//!   `crash::ruled` holds the order of them all.
//! - [`waits`] holds the two commands that wait on the delay, which the two cases below run on a cell.

mod count;
mod delay;
mod form;
mod rig;
mod waits;

macro_rules! unit_test {
    ($($test:tt)*) => { $crate::command_unit_test! { $($test)* } };
}

pub(crate) use count::{Counts, Keeping, Late, Micros, TIMEOUT, Timed, Timeout, timeout};
pub(crate) use delay::{Delayed, instant_us};
pub(crate) use form::{Form, SETTLE, Settled, digest, unreached, unstated};
pub(crate) use rig::{Kept, Start, boot_micros, kept};
pub(crate) use waits::{SETTLE_RESERVE, Waiting, disagreeing, quieting, settling, stated, wall_us};

#[test]
#[ignore = "needs a cell: root, a bound EBS volume whose owner a gated start launched with the instant late, a state directory of this cell alone that holds, in the form settled, the cell's delay record, the KESTRIKE_CELL_* variables of the usage text and KESTRIKE_CELL_SETTLE"]
fn settle() {
    super::super::cell::commands::run(waits::settle_command);
}

#[test]
#[ignore = "needs a cell: root, a state directory of this cell alone that holds the cell's delay record and the KESTRIKE_CELL_* variables of the usage text"]
fn quiet() {
    super::super::cell::commands::run(waits::quiet_command);
}
