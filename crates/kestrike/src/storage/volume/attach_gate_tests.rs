//! The attach gate over the reserving driver when its passing verdict meets a serving machine that refuses the
//! boundary crossing: the driver's medium gate stays shut, and the attach ends with no medium admission and no
//! medium command.
//!
//! The test decides what the attach showed into a value, lets the volume, the storage and the arena go, and
//! asserts afterwards, so a failed assertion unwinds with no fixture alive.

use super::super::readiness::State;
use super::super::recovery::MetadataOutcome;
use super::GateRefusal;
use super::gate_fixture::{arena, attach_reserving, medium, ticks};

/// Ticks that deliver every command that follows the gate's verdict.
const ROUNDS: usize = 32;

/// What the gate showed when its passing verdict met a serving machine that refuses the boundary crossing.
#[derive(Debug, PartialEq, Eq)]
struct Refused {
    /// The debug assertion's message, when the pass panicked.
    panicked: Option<String>,
    /// Whether the storage's admission stood closed once the pass had returned or unwound, before any tick.
    closed: bool,
    /// The driver's medium admissions after the ticks that followed.
    admissions: Vec<(usize, bool)>,
    outcome: MetadataOutcome,
    readiness: State,
    refusal: Option<crate::storage::AuthorityRefusal>,
    /// Medium commands the driver took and the simulated device accepted or refused over the ticks that followed.
    medium: (usize, usize),
}

/// A passing gate verdict reaches a serving machine that closed during the gate, so `cross_boundary` rejects the
/// crossing. The driver's medium gate stays shut in every build. A build with debug assertions panics at the
/// assertion on the crossing, with admission still open; a build without them records the `Boundary` refusal and
/// ends the attach `Unfenced(AuthorityLost)`, so the pass closes admission, the readiness word reads `Withheld`,
/// and the ticks that follow add no medium admission and no medium command.
#[test]
fn a_rejected_boundary_crossing_keeps_the_medium_gate_shut_and_ends_the_attach() {
    let arena = arena();
    let storage = super::volume_tests::storage(2);
    let (mut volume, control, registry) = attach_reserving(
        &storage,
        &arena,
        crate::storage::ServingAuthority::fixture(),
    );
    let closed = volume
        .authority
        .machine
        .step(crate::failover::serving::Event::Close);
    assert!(
        matches!(
            closed,
            crate::failover::serving::Outcome::Moved {
                to: crate::failover::serving::State::Closed,
                ..
            }
        ),
        "the fixture machine closes before its boundary: {closed:?}"
    );
    let passed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        volume.gate_judged(Ok(crate::storage::Fenced::assumed()));
    }));
    let panicked = passed.err().map(|payload| {
        payload
            .downcast_ref::<String>()
            .cloned()
            .unwrap_or_default()
    });
    let admission_closed = storage.is_closed();
    let after_pass = (
        volume.metadata_outcome(),
        volume.readiness(),
        volume.authority.refusal,
    );
    if panicked.is_none() {
        ticks(&mut volume, &control, ROUNDS);
    }
    let admissions = registry.borrow().admissions.clone();
    let shown = Refused {
        panicked: panicked.map(|message| message.split(':').next().unwrap_or_default().to_owned()),
        closed: admission_closed,
        admissions,
        outcome: after_pass.0,
        readiness: after_pass.1,
        refusal: after_pass.2,
        medium: (registry.borrow().medium, medium(&control)),
    };
    drop(volume);
    drop(storage);
    drop(arena);
    let expected = if cfg!(debug_assertions) {
        Refused {
            panicked: Some("a passing gate moves a PreBoundary machine to Recovering".to_owned()),
            closed: false,
            admissions: Vec::new(),
            outcome: MetadataOutcome::Bootstrapping,
            readiness: State::Detached,
            refusal: None,
            medium: (0, 0),
        }
    } else {
        Refused {
            panicked: None,
            closed: true,
            admissions: Vec::new(),
            outcome: MetadataOutcome::Unfenced(GateRefusal::AuthorityLost),
            readiness: State::Withheld,
            refusal: Some(crate::storage::AuthorityRefusal::Boundary),
            medium: (0, 0),
        }
    };
    assert_eq!(
        shown, expected,
        "a rejected crossing opens no medium gate beside the Boundary refusal"
    );
}
