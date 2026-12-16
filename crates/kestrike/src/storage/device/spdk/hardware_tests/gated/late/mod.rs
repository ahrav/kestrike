//! A completion that arrives after its timeout, on the gated owner.
//!
//! - [`count`] holds the timeout's variable and the wrapper of the disk that counts the commands whose terminal
//!   came later than that timeout, with what the owner's watch keeps and its record states of them.
//! - [`rig`] holds the rig that starts the driver with that I/O timeout, and the adapter that hands the cache a
//!   counting driver.

mod count;
mod rig;

pub(crate) use count::{
    CEILING_US, Counts, Keeping, Late, Micros, TIMEOUT, Timed, Timeout, timeout,
};
pub(crate) use rig::{Kept, Rig, boot_micros, kept};
