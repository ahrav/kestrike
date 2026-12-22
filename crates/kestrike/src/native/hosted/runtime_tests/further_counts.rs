//! What the hosted client's counters tell of a failed poll and of a recovery of the client's port.
//!
//! Each of the two decision cases compares the whole snapshots of two runs that differ in one cause: a link that fails the client's calls beside an owner that stays silent, and a port that recovers beside one that stands. A service tells the two causes of a pair apart only where their snapshots differ.

use std::sync::Arc;
use std::sync::atomic::Ordering;

use super::super::handle::Counters;
use super::port_counts::{SIX, over_mock_port};
use super::{Gate, link_config, link_heard};
use crate::native::Link;
use crate::net::driver::Outcome;

/// The snapshot of a runtime over the simulated link whose session stands open and which was given no request, behind nine further turns under `quiet`: what the case does to the gate once the owner's READY came in. Neither the start nor the wait submits a request, so the engine's two reports hold what a session's opening leaves.
fn quiet_link(quiet: impl FnOnce(&Gate)) -> Counters {
    let gate: Arc<Gate> = Arc::default();
    let (runtime, _) = link_heard(link_config(), &gate);
    quiet(&gate);
    gate.passed(9);
    let counters = runtime.handle().counters();
    assert_eq!(runtime.stop().outcome, Some(Outcome::Stopped));
    counters
}

/// A failed receive or send of the client's own transport shows in the snapshot, and a silent owner does not. Over the simulated link, with the session open and no request, one run's transport fails each receive and each send of the client and the other run's owner takes no turn. Either way no reply reaches the client. The two snapshots differ: a snapshot that reads the same under both leaves a service no way to tell a transport that fails from an owner that does not answer.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_link_that_fails_the_client_s_calls_reads_otherwise_than_an_owner_that_stays_silent() {
    let failing = quiet_link(|gate| gate.failing.store(true, Ordering::SeqCst));
    let silent = quiet_link(|gate| gate.silent.store(true, Ordering::SeqCst));
    assert_ne!(
        failing, silent,
        "the snapshot of a link that fails each call beside the one of a silent owner"
    );
}

/// The snapshot behind the third turn of a runtime over the mock port, which announces a reset between the first turn and the second where `resets`. The call that takes the snapshot is the run's first call of the counters, so no turn of the run took a note and none read the port: the seven members of the port read absent in the run that recovers and in the one that does not.
fn third_turn(resets: bool) -> Counters {
    let mut seen = None;
    let ended = over_mock_port(
        SIX,
        |_| {},
        |script, handle, turn| {
            if turn == 1 && resets {
                script.reset.set(true);
            }
            if turn == 3 {
                seen = Some(handle.counters());
            }
            turn < 3
        },
    );
    assert_eq!(
        ended,
        (Link::Up, u64::from(resets)),
        "the premise: the link stands up, behind one recovery where the port announced a reset"
    );
    seen.expect("three turns finished")
}

/// A recovery of the client's port shows in the snapshot. Over the mock port one run's port announces a reset, which the second turn's service recovers with the link left up, and the other run's port stands throughout. Neither run calls the counters ahead of the look compared, so neither reads the port and both read its seven members absent: a run that had read the port would differ from the recovered one in those seven, whatever else the snapshot carries. The two snapshots differ: a snapshot that reads the same in both hides from a service that its port was reset.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_port_that_recovered_reads_otherwise_than_one_that_stood() {
    let (recovered, stood) = (third_turn(true), third_turn(false));
    assert_ne!(
        recovered, stood,
        "the snapshot behind a recovery that left the link up beside the one of a port that stood"
    );
}
