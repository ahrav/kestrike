//! [`Fenced`]: the capability that opens a driver's medium commands
//! ([`Disk::admit_medium`](super::Disk::admit_medium)), minted from a Report or from the driver's single-reach
//! statement alone.

use super::bounds::Bounds;
use super::evidence::{NotSole, Pair, Report};
use super::reach::SingleReach;

/// The volume's admission of medium commands for the pair `own`; the bootstrap holds one from the gate on. In a value minted from a Report, `own` is the pair that Report showed as the one holder of the type-2 reservation, with one record carrying its host ID. The fresh Report and the attach gate's Report also showed it as the one registrant; restart Report #2 and the takeover's Report #2 may list the volume record's recorded pairs as non-holding registrants. In a value minted by [`Fenced::single_reach`], `own` is the pair the attached driver's single-reach statement names.
///
/// Production constructors mint [`Fenced`] from the fresh Report, restart Report #2, the takeover's Report #2,
/// the attach gate's Report when the machine holds the tenure's token, or the attached driver's single-reach statement. [`Disk::admit_medium`](super::Disk::admit_medium) uses [`Fenced`] to admit medium commands
/// for the volume that owns it. Test builds also mint driver-only values.
///
/// ```compile_fail,E0451
/// # use kestrike::storage::Fenced;
/// fn forged(fenced: Fenced) -> Fenced {
///     Fenced { own: todo!(), ..fenced }
/// }
/// ```
///
/// ```compile_fail,E0599
/// # use kestrike::storage::Fenced;
/// let assumed = Fenced::assumed();
/// ```
///
/// ```compile_fail,E0599
/// # use kestrike::storage::Fenced;
/// let defaulted = Fenced::default();
/// ```
#[derive(Debug)]
pub struct Fenced {
    own: Pair,
    basis: Basis,
}

/// `Basis` identifies what renews a tenure's serving window after fencing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Basis {
    /// An own-holder Report renews the window. Gate sequence Reports and the test build's assumed gates mint this
    /// basis.
    Report,
    /// A shard record read that names the tenure renews the window. [`Fenced::single_reach`] mints this basis.
    Record,
}

/// If [`Fenced`] implements `Clone`, two `AmbiguousIfClone` implementations apply and the lookup becomes ambiguous.
#[cfg(test)]
const _: () = {
    trait AmbiguousIfClone<A> {
        fn item() {}
    }
    impl<T: ?Sized> AmbiguousIfClone<()> for T {}
    impl<T: Clone> AmbiguousIfClone<u8> for T {}
    let _ = <Fenced as AmbiguousIfClone<_>>::item;
};

impl Fenced {
    /// Mints the gate from `report`, which this attach took after its own Register and type-2 Acquire succeeded, for the own pair `own`.
    ///
    /// # Errors
    ///
    /// The first [`NotSole`] refusal of [`Report::sole`], as the error type of the caller.
    pub(crate) fn sole_registrant<R: From<NotSole>>(
        report: &Report<'_>,
        own: Pair,
        bounds: &Bounds,
    ) -> Result<Self, R> {
        report.sole(own, bounds)?;
        Ok(Self {
            own,
            basis: Basis::Report,
        })
    }

    /// Mints the fencing boundary from Report #2 of the restart sequence for the own pair `own`, which the caller took after the controller-ready wait and a successful self Preempt-and-Abort. The restart drains the earlier incarnation's card-held and outstanding commands, a stale attempt landing after the boundary carries its earlier session, and the records the volume holds stay subject to the recovery order that follows the boundary.
    ///
    /// `recorded` holds the recorded pairs of the volume record Report #2 was judged against. The takeover's Report #2,
    /// after its CAS and the preempt of the superseded holder, drains no predecessor and mints the capability
    /// (ADMISSION-CAPABILITY).
    ///
    /// # Errors
    ///
    /// The first [`NotSole`] refusal of [`Report::registrants`] over `recorded`.
    pub(crate) fn restarted(
        report: &Report<'_>,
        own: Pair,
        recorded: &[Pair],
        bounds: &Bounds,
    ) -> Result<Self, NotSole> {
        report.registrants(own, Some(recorded), bounds)?;
        Ok(Self {
            own,
            basis: Basis::Report,
        })
    }

    /// [`Fenced::fresh`] mints the fresh-acquisition fencing boundary from a fresh Report.
    ///
    /// # Errors
    ///
    /// The first [`NotSole`] refusal of [`Report::sole`].
    pub(crate) fn fresh(report: &Report<'_>, own: Pair, bounds: &Bounds) -> Result<Self, NotSole> {
        Self::restarted(report, own, &[], bounds)
    }

    /// Mints a [`Basis::Record`] gate for `own` from `evidence`, a statement borrowed from the attached driver, when
    /// `own` is the pair the statement names; any other pair returns `None`.
    pub(crate) fn single_reach(evidence: &SingleReach<'_>, own: Pair) -> Option<Self> {
        (evidence.own() == own).then_some(Self {
            own,
            basis: Basis::Record,
        })
    }

    pub(crate) fn own(&self) -> Pair {
        self.own
    }

    pub(crate) fn basis(&self) -> Basis {
        self.basis
    }

    /// The gate a test double without reservation commands passes through. Public visibility makes `#[cfg(test)]`
    /// the access boundary for the external `compile_fail` doctest on [`Fenced`]. A non-test build that defines this
    /// constructor compiles the doctest's call, which fails the doctest.
    #[cfg(test)]
    pub fn assumed() -> Self {
        Self::assumed_for(crate::storage::volume::gate_fixture::own())
    }

    /// A gate for `own` the tests assume.
    #[cfg(test)]
    pub(crate) fn assumed_for(own: Pair) -> Self {
        Self {
            own,
            basis: Basis::Report,
        }
    }

    /// A single-reach gate for `own` the tests assume.
    #[cfg(test)]
    pub(crate) fn assumed_record_for(own: Pair) -> Self {
        Self {
            own,
            basis: Basis::Record,
        }
    }
}
