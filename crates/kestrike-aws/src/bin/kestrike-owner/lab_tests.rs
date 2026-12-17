//! The lab cases: under the lab cfg each lab constructor returns its gate for the qualification of a verified
//! assignment.
//!
//! The cases verify one stored assignment, `assignment.hex` beside this file: the 658 bytes the kernel crate's
//! test build signs under [`KEY`] for its sample assignment with another owner than its instance. The signer
//! compiles in that test build alone, and
//! the kernel crate's case `gates_closed_tests::the_lab_cases_assignment_is_the_one_the_test_build_signs` holds
//! the stored bytes to it, so a change of the assignment format fails that case with the bytes to store.

use kestrike::failover::assignment::{self, AssignmentError, AuthenticatedAssignment};
use kestrike::failover::reconcile::StandbyGate;
use kestrike::host::{HostGate, LabQualification};

/// The host key the stored assignment's tag verifies under.
const KEY: [u8; 32] = [0x42; 32];

/// The stored assignment's bytes, from its lines of lowercase hexadecimal digits.
fn signed() -> Vec<u8> {
    let digits: Vec<u8> = include_str!("assignment.hex")
        .bytes()
        .filter(|byte| !byte.is_ascii_whitespace())
        .collect();
    digits
        .chunks(2)
        .map(|pair| {
            let text = std::str::from_utf8(pair).expect("ASCII digits");
            u8::from_str_radix(text, 16).expect("a byte of two hexadecimal digits")
        })
        .collect()
}

fn verified() -> AuthenticatedAssignment {
    assignment::verify(&signed(), &KEY).expect("the stored assignment verifies under its key")
}

/// The stored assignment names another instance as its owner, so a qualification that took the owner's name
/// fails here.
#[test]
fn a_qualification_names_the_instance_and_the_volume_of_its_verified_assignment() {
    let qualification = LabQualification::new(&verified());
    assert_eq!(
        (qualification.instance(), qualification.volume()),
        ("i-0123456789abcdef0", "vol-0123456789abcdef0")
    );
}

#[test]
fn the_host_gate_s_lab_constructor_returns_a_gate_for_a_qualification() {
    let gate: HostGate = HostGate::lab(&LabQualification::new(&verified()));
    assert_eq!(size_of_val(&gate), 0);
}

#[test]
fn the_standby_gate_s_lab_constructor_returns_a_gate_for_a_qualification() {
    let gate: StandbyGate = StandbyGate::lab(&LabQualification::new(&verified()));
    assert_eq!(size_of_val(&gate), 0);
}

/// A qualification takes a verified assignment alone, and the stored bytes do not verify under another key, so
/// they yield no qualification there.
#[test]
fn the_stored_assignment_under_another_key_verifies_to_no_assignment() {
    assert_eq!(
        assignment::verify(&signed(), &[0x43; 32]).err(),
        Some(AssignmentError::Tag)
    );
}
