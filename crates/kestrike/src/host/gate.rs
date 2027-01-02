//! HOST-GATE: the private tuple field of [`HostGate`] confines direct construction to the `host::gate` module and
//! its descendants. Crate tests can call `HostGate::qualified`, whose gate admits every attach shape, and
//! `HostGate::serving`.
//! A build under the lab cfg can call `HostGate::lab`
//! with a `LabQualification`, which names the instance and the volume of an assignment whose tag
//! `failover::assignment::verify` accepted under the key its caller passed. No
//! manifest, Cargo configuration, workflow or unit file sets that cfg, so a default build compiles neither
//! constructor, and naming the lab constructor there fails to compile:
//!
//! ```compile_fail,E0599
//! let _ = kestrike::host::HostGate::lab;
//! ```
//!
//! A lab gate's qualification takes a second evidence beside the assignment: the host that runs the program built it
//! ([`BuiltHere`](super::built_here), which no default build compiles).
//!
//! LAB-GUARD: a build that compiles this module under the lab cfg fails at the guard below unless its environment
//! names the cfg's setter in `KESTRIKE_LAB_SETTER`, the guard's marker. A setter gives the marker to its build's
//! environment and to no flags: the tree holds it in no flags variable, no encoded flags and no `rustflags` key,
//! and no second `--cfg` stands in for it. So a build that inherits the cfg alone, by whatever route its compiler
//! received the flags, ends at the guard and produces no library. The guard authenticates no setter: a build
//! whose environment carries both the cfg and the marker compiles the lab items, and so does one whose flags set
//! the marker for `env!` through the compiler's unstable option `--env-set`.

#[cfg(kestrike_lab)]
use crate::failover::assignment::AuthenticatedAssignment;
#[cfg(kestrike_lab)]
use crate::host::built_here::BuiltHere;
use crate::storage::{
    AttachShape, BufferArena, Disk, HostGrant, Platform, ShapeRefusal, Shaped, Storage,
};

// `env!` refuses an unset marker when the macro expands, and the assertion refuses an empty one when the constant
// is evaluated, each with the guard's one message. Both macros are named through `::core`, so a macro that a
// `use` or a `macro_rules!` of the crate brings into scope under either name replaces neither.
#[cfg(kestrike_lab)]
const _: () = ::core::assert!(
    !::core::env!(
        "KESTRIKE_LAB_SETTER",
        "kestrike lab guard: the cfg kestrike_lab reached this build with no setter named in KESTRIKE_LAB_SETTER"
    )
    .is_empty(),
    "kestrike lab guard: the cfg kestrike_lab reached this build with no setter named in KESTRIKE_LAB_SETTER"
);

/// A lab build's qualification for the host gate and the standby gate: the instance and the volume named by an
/// assignment whose tag `failover::assignment::verify` accepted under the key its caller passed. The type
/// compiles under the lab cfg alone and [`LabQualification::new`] is its one construction site, so a lab build
/// constructs a gate only from such an assignment, and only behind an answer of the host (BUILT-HERE). Neither the
/// type nor a lab constructor shows that the key is
/// this host's own, or that the assignment names the running instance and the volume a sequence serves: the
/// caller owes both. The value licenses no device command and no store write: each sequence behind a gate
/// reads its own records.
#[cfg(kestrike_lab)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LabQualification {
    instance: String,
    volume: String,
}

#[cfg(kestrike_lab)]
impl LabQualification {
    /// Takes the instance and the volume from `assignment`, whose tag `failover::assignment::verify` checked.
    pub fn new(assignment: &AuthenticatedAssignment, _here: BuiltHere) -> Self {
        let fields = assignment.fields();
        Self {
            instance: fields.instance.clone(),
            volume: fields.volume.clone(),
        }
    }

    /// The instance the verified assignment names.
    pub fn instance(&self) -> &str {
        &self.instance
    }

    /// The volume the verified assignment names.
    pub fn volume(&self) -> &str {
        &self.volume
    }
}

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
    Serving,
    Fixture,
}

impl HostGate {
    /// Public visibility makes `#[cfg(test)]` the access boundary for the external `compile_fail` doctest on
    /// [`HostGate`].
    #[cfg(test)]
    pub fn qualified() -> Self {
        Self(Held::Fixture)
    }

    #[cfg(test)]
    pub fn serving() -> Self {
        Self(Held::Serving)
    }

    /// The shape [`AttachShape::admit_serving`] derived and held the start to, or `None` from a gate of
    /// `HostGate::qualified`, which holds a start to no shape.
    ///
    /// # Errors
    ///
    /// A gate from `HostGate::qualified` always returns `Ok(None)`. All other gates propagate any
    /// [`ShapeRefusal`] from [`AttachShape::admit_serving`].
    pub(super) fn admit<P: Platform, D: Disk>(
        &self,
        storage: &Storage<P>,
        arena: &BufferArena<P>,
        disk: &D,
        depth: u16,
        host: &HostGrant,
    ) -> Result<Option<Shaped>, ShapeRefusal> {
        match self.shaped() {
            true => AttachShape::admit_serving(storage, arena, disk, depth, host).map(Some),
            false => Ok(None),
        }
    }

    /// `shaped` returns whether [`admit`](Self::admit) requires [`AttachShape::admit_serving`]: `false` for a gate
    /// from `HostGate::qualified`, and `true` for every other gate.
    pub(super) fn shaped(&self) -> bool {
        #[cfg(test)]
        let shaped = !matches!(self.0, Held::Fixture);
        #[cfg(not(test))]
        let shaped = true;
        shaped
    }

    /// The gate of a lab build. The constructor requires a qualification as its evidence and keeps nothing of it:
    /// the gate names no host and no volume. Public visibility makes `#[cfg(kestrike_lab)]` the access boundary:
    /// the `compile_fail` doctest in the module documentation names this constructor and passes only while no
    /// default build compiles it. The crate's source rule (`gates_closed_tests`) holds the attribute to that one
    /// predicate, so a test build without the lab cfg compiles no lab constructor. A build without `test` has
    /// the unit as the gate's one value. A test build under the lab cfg gives the gate the value of
    /// `HostGate::serving`.
    /// `HostGate::admit` holds a lab gate to the shape [`AttachShape::derive`] returns for the driver's grant and
    /// the caller's [`HostGrant`]: for a volume of which no rate is stated, the shape of [`AttachShape::granted`].
    #[cfg(kestrike_lab)]
    pub fn lab(_qualification: &LabQualification) -> Self {
        Self(
            #[cfg(not(test))]
            (),
            #[cfg(test)]
            Held::Serving,
        )
    }
}

#[cfg(test)]
#[path = "gate_tests.rs"]
mod tests;
