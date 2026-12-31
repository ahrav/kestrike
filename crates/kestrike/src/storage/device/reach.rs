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

use super::evidence::Pair;

/// `Reach` identifies which hosts can access the shard's device: several for `Shared`, and one for `Instance` and
/// `Attached`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reach {
    Shared,
    Instance,
    Attached,
}

impl Reach {
    pub const fn word(self) -> &'static str {
        match self {
            Self::Shared => "shared",
            Self::Instance => "instance",
            Self::Attached => "attached",
        }
    }
}

/// The driver's claim, at call time, that exactly one host reaches its device.
#[derive(Debug)]
pub struct SingleReach<'d> {
    own: Pair,
    reach: Reach,
    stated: PhantomData<&'d ()>,
}

impl SingleReach<'_> {
    /// A driver in `storage::device` calls `stated` for the pair it admits medium commands for when exactly one host
    /// reaches its device. `reach` is the reach the driver holds for its device: the SPDK driver passes the
    /// `identity_reach` of the kind and PCI pair its attach accepted, and a simulated driver passes the reach its
    /// test scripted.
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

    /// The reach the stating driver passed to [`stated`](Self::stated) for its attached device.
    pub(crate) fn reach(&self) -> Reach {
        self.reach
    }

    /// Gate tests use `assumed()` for driver doubles. The second doctest above guards its test-only visibility.
    #[cfg(test)]
    pub fn assumed(own: Pair, reach: Reach) -> Self {
        Self::stated(own, reach)
    }
}
