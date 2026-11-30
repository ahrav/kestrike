//! The single-reach statement: a driver's claim, read at the instant of the call, that one host alone reaches its
//! device. The attach gate's single-reach arm mints its fencing value from the driver's `SingleReach` statement.
//!
//! - A [`SingleReach`] value borrows the driver that stated it ([`Disk::single_reach`](super::Disk::single_reach)).
//!   The driver borrow bounds the statement's lifetime, so a later attach reads a statement of its own.
//! - A driver under the device modules constructs one: the field is private and the constructor is visible to
//!   `storage::device` alone. The gate's test fixtures assume one for driver doubles.
//!
//! ```compile_fail,E0451
//! # use kestrike::storage::SingleReach;
//! let forged = SingleReach { stated: std::marker::PhantomData };
//! ```
//!
//! ```compile_fail,E0599
//! # use kestrike::storage::SingleReach;
//! let assumed = SingleReach::assumed();
//! ```

use std::marker::PhantomData;

/// The driver's claim, at call time, that exactly one host reaches its device.
#[derive(Debug)]
pub struct SingleReach<'d> {
    stated: PhantomData<&'d ()>,
}

impl SingleReach<'_> {
    /// A driver under the device modules calls `stated` while exactly one host reaches its device.
    pub(super) fn stated() -> Self {
        Self {
            stated: PhantomData,
        }
    }

    /// Gate tests use `assumed()` for driver doubles. The second doctest above guards its test-only visibility.
    #[cfg(test)]
    pub fn assumed() -> Self {
        Self::stated()
    }
}
