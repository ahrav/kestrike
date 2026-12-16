//! HOST-GATE: the private tuple field of [`HostGate`] confines direct construction to the `host::gate` module and
//! its descendants. Crate tests can call `HostGate::qualified`, whose gate admits every attach shape, and
//! `HostGate::serving`, whose gate requires admission by [`AttachShape::EBS`].

use crate::storage::{AttachShape, BufferArena, Disk, Platform, ShapeRefusal, Storage};

/// A signature outside the crate can take the gate by reference:
///
/// ```
/// fn admitted(_: &kestrike::host::HostGate) {}
/// assert_eq!(size_of::<kestrike::host::HostGate>(), 0);
/// ```
///
/// Outside the crate, each construction below fails to compile:
///
/// ```compile_fail,E0423
/// # use kestrike::host::HostGate;
/// let forged = HostGate(());
/// ```
///
/// ```compile_fail,E0599
/// # use kestrike::host::HostGate;
/// let qualified = HostGate::qualified();
/// ```
///
/// ```compile_fail,E0599
/// # use kestrike::host::HostGate;
/// let serving = HostGate::serving();
/// ```
///
/// ```compile_fail,E0277
/// # use kestrike::host::HostGate;
/// let defaulted: HostGate = Default::default();
/// ```
pub struct HostGate(#[cfg(not(test))] (), #[cfg(test)] Held);

#[cfg(test)]
enum Held {
    Ebs,
    Fixture,
}

impl HostGate {
    /// Public visibility makes `#[cfg(test)]` the access boundary for the external `compile_fail` doctest on
    /// [`HostGate`]. Removing the attribute lets the constructor call compile, which fails the doctest.
    #[cfg(test)]
    pub fn qualified() -> Self {
        Self(Held::Fixture)
    }

    #[cfg(test)]
    pub fn serving() -> Self {
        Self(Held::Ebs)
    }

    /// # Errors
    ///
    /// A gate from `HostGate::qualified` always returns `Ok(())`. All other gates propagate any [`ShapeRefusal`]
    /// from [`AttachShape::EBS`].
    pub(super) fn admit<P: Platform, D: Disk>(
        &self,
        storage: &Storage<P>,
        arena: &BufferArena<P>,
        disk: &D,
        depth: u16,
    ) -> Result<(), ShapeRefusal> {
        #[cfg(test)]
        if matches!(self.0, Held::Fixture) {
            return Ok(());
        }
        AttachShape::EBS.admit(storage, arena, disk, depth)
    }
}

#[cfg(test)]
#[path = "gate_tests.rs"]
mod tests;
