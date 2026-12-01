//! The single-reach statement: a driver's claim, read at the instant of the call, that one host alone reaches its
//! device. The attach gate's single-reach arm mints its fencing value from the driver's `SingleReach` statement.
//!
//! - A [`SingleReach`] value borrows the driver that stated it ([`Disk::single_reach`](super::Disk::single_reach)).
//!   The driver borrow bounds the statement's lifetime, so a later attach reads a statement of its own.
//! - Drivers in `storage::device` issue `SingleReach` statements. Gate tests assume them for driver doubles.
//! - A statement names the pair the stating driver admits medium commands for.
//! - [`reach_of`] classifies the kind and PCI identity a mappings file records.
//!
//! ```compile_fail,E0451
//! # use kestrike::storage::SingleReach;
//! let forged = SingleReach { own: todo!(), reach: todo!(), stated: std::marker::PhantomData };
//! ```
//!
//! ```compile_fail,E0599
//! # use kestrike::storage::SingleReach;
//! let assumed = SingleReach::assumed(todo!(), todo!());
//! ```
//!
//! ```compile_fail,E0624
//! # use kestrike::storage::SingleReach;
//! let forged = SingleReach::stated(todo!(), todo!());
//! ```
//!
//! ```compile_fail,E0515
//! # use kestrike::storage::{Disk, SingleReach};
//! fn kept<D: Disk>(disk: D) -> Option<SingleReach<'static>> {
//!     disk.single_reach()
//! }
//! ```

use std::marker::PhantomData;

use super::acceptance::{Mechanism, Supply, mechanism};
use crate::bind::DeviceKind;
use crate::failover::evidence::Pair;
use crate::failover::records::Reach;

/// The driver's claim, at call time, that exactly one host reaches its device.
#[derive(Debug)]
pub struct SingleReach<'d> {
    own: Pair,
    reach: Reach,
    stated: PhantomData<&'d ()>,
}

impl SingleReach<'_> {
    /// A driver under the device modules calls `stated` with its own pair and the [`reach_of`] of its attach record's
    /// kind and PCI identity while exactly one host reaches its device.
    pub(super) fn stated(own: Pair, reach: Reach) -> Self {
        Self {
            own,
            reach,
            stated: PhantomData,
        }
    }

    /// The pair the stating driver admits medium commands for.
    pub(crate) fn own(&self) -> Pair {
        self.own
    }

    /// The reach [`reach_of`] maps the stating driver's attached kind and PCI identity to.
    pub(crate) fn reach(&self) -> Reach {
        self.reach
    }

    /// Gate tests use `assumed()` for driver doubles. The second doctest above guards its test-only visibility.
    #[cfg(test)]
    pub fn assumed(own: Pair, reach: Reach) -> Self {
        Self::stated(own, reach)
    }
}

/// [`reach_of`] classifies the kind and PCI identity recorded in a mappings file.
pub(crate) fn reach_of(kind: DeviceKind, pci: (u16, u16)) -> Reach {
    match (kind, pci) {
        (DeviceKind::Nvme, (0x1d0f, 0xcd01)) | (DeviceKind::Hdd, (0x1d0f, 0xcd02)) => {
            Reach::Instance
        }
        (DeviceKind::Hdd, (0x1d0f, 0x8061)) => Reach::Attached,
        _ => Reach::Shared,
    }
}

/// [`Exclusion`] identifies how a device enforces single ownership ([`Supply::Ownership`]): by NVMe reservations,
/// or by the driver's claim that only one host reaches the device, with that device's [`Reach`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Exclusion {
    Reservations,
    SingleReach(Reach),
}

/// [`exclusion`] returns the [`Supply::Ownership`] mechanism for `kind` and PCI identity `pci`, or `None` when
/// `kind` names no device kind or the acceptance table holds no such mechanism.
pub fn exclusion(kind: &str, pci: (u16, u16)) -> Option<Exclusion> {
    let kind = DeviceKind::parse(kind)?;
    match mechanism(kind, pci, Supply::Ownership)? {
        Mechanism::NvmeReservations => Some(Exclusion::Reservations),
        Mechanism::SingleReach => Some(Exclusion::SingleReach(reach_of(kind, pci))),
        _ => None,
    }
}
