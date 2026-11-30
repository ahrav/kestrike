//! The single-reach statement: a driver's claim, read at the instant of the call, that one host alone reaches its
//! device. The attach gate's single-reach arm mints its fencing value from the driver's `SingleReach` statement.
//!
//! - A [`SingleReach`] value borrows the driver that stated it ([`Disk::single_reach`](super::Disk::single_reach)).
//!   The driver borrow bounds the statement's lifetime, so a later attach reads a statement of its own.
//! - Drivers in `storage::device` issue `SingleReach` statements. Gate tests assume them for driver doubles.
//! - A statement names the pair the stating driver admits medium commands for.
//!
//! ```compile_fail,E0451
//! # use kestrike::storage::SingleReach;
//! let forged = SingleReach { own: todo!(), stated: std::marker::PhantomData };
//! ```
//!
//! ```compile_fail,E0599
//! # use kestrike::storage::SingleReach;
//! let assumed = SingleReach::assumed(todo!());
//! ```
//!
//! ```compile_fail,E0624
//! # use kestrike::storage::SingleReach;
//! let forged = SingleReach::stated(todo!());
//! ```
//!
//! ```compile_fail,E0515
//! # use kestrike::storage::{Disk, SingleReach};
//! fn kept<D: Disk>(disk: D) -> Option<SingleReach<'static>> {
//!     disk.single_reach()
//! }
//! ```

use std::marker::PhantomData;

use crate::bind::DeviceKind;
use crate::failover::evidence::Pair;
use crate::failover::records::Reach;

/// The driver's claim, at call time, that exactly one host reaches its device.
#[derive(Debug)]
pub struct SingleReach<'d> {
    own: Pair,
    stated: PhantomData<&'d ()>,
}

impl SingleReach<'_> {
    /// A driver under the device modules calls `stated` with its own pair while exactly one host reaches its device.
    pub(super) fn stated(own: Pair) -> Self {
        Self {
            own,
            stated: PhantomData,
        }
    }

    /// The pair the stating driver admits medium commands for.
    pub(crate) fn own(&self) -> Pair {
        self.own
    }

    /// Gate tests use `assumed()` for driver doubles. The second doctest above guards its test-only visibility.
    #[cfg(test)]
    pub fn assumed(own: Pair) -> Self {
        Self::stated(own)
    }
}

/// Instance storage at `1d0f:cd01` and `1d0f:cd02` ends with its instance, an `hdd` volume on the EBS controller
/// `1d0f:8061` attaches to one host and outlives it, and an `ebs` volume is shared.
pub(crate) fn reach_of(kind: DeviceKind, pci: (u16, u16)) -> Reach {
    match (kind, pci) {
        (DeviceKind::Nvme | DeviceKind::Hdd, (0x1d0f, 0xcd01 | 0xcd02)) => Reach::Instance,
        (DeviceKind::Hdd, (0x1d0f, 0x8061)) => Reach::Attached,
        _ => Reach::Shared,
    }
}
