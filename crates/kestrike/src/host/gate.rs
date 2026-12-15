//! HOST-GATE: the private tuple field of [`HostGate`] confines direct construction to the `host::gate` module and
//! its descendants. Crate tests can call `HostGate::qualified`. A build under the lab cfg can call `HostGate::lab`
//! with a `LabQualification`, which names the instance and the volume of an assignment whose tag
//! `failover::assignment::verify` accepted under the key its caller passed. No
//! manifest, Cargo configuration, workflow or unit file sets that cfg, so a default build compiles neither
//! constructor, and naming the lab constructor there fails to compile:
//!
//! ```compile_fail,E0599
//! let _ = kestrike::host::HostGate::lab;
//! ```

#[cfg(kestrike_lab)]
use crate::failover::assignment::AuthenticatedAssignment;

/// A lab build's qualification for the host gate and the standby gate: the instance and the volume named by an
/// assignment whose tag `failover::assignment::verify` accepted under the key its caller passed. The type
/// compiles under the lab cfg alone and [`LabQualification::new`] is its one construction site, so a lab build
/// constructs a gate only from such an assignment. Neither the type nor a lab constructor shows that the key is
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
    pub fn new(assignment: &AuthenticatedAssignment) -> Self {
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

/// Code outside the crate names the type:
///
/// ```
/// fn admitted(_: &kestrike::host::HostGate) {}
/// ```
///
/// A literal, a constructor call and a default value outside the crate each fail to compile:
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
/// ```compile_fail,E0277
/// # use kestrike::host::HostGate;
/// let defaulted: HostGate = Default::default();
/// ```
pub struct HostGate(());

impl HostGate {
    /// Public visibility makes `#[cfg(test)]` the access boundary for the external `compile_fail` doctest on
    /// [`HostGate`]. Removing the attribute lets the constructor call compile, which fails the doctest.
    #[cfg(test)]
    pub fn qualified() -> Self {
        Self(())
    }

    /// The gate of a lab build. The constructor requires a qualification as its evidence and keeps nothing of it:
    /// the gate names no host and no volume. Public visibility makes `#[cfg(kestrike_lab)]` the access boundary:
    /// the `compile_fail` doctest in the module documentation names this constructor and passes only while no
    /// default build compiles it. The crate's source rule (`gates_closed_tests`) holds the attribute to that one
    /// predicate, so a test build without the lab cfg compiles no lab constructor.
    #[cfg(kestrike_lab)]
    pub fn lab(_qualification: &LabQualification) -> Self {
        Self(())
    }
}

#[cfg(test)]
mod tests {
    use super::HostGate;

    #[test]
    fn a_test_build_qualifies_a_zero_sized_gate() {
        let gate = HostGate::qualified();
        assert_eq!(size_of_val(&gate), 0);
    }
}
