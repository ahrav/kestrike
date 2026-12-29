//! The client of a tenure's owner over the simulated rig.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use super::super::cell::owner::CellRig;
use super::super::cell::sim::Sim;
use super::super::gated::owner::boot_ticks;
use super::sizing::Plan;
use super::tenure::tenure;
use super::tenure_tests::{WAIT, doubled, shape};
use crate::bind::authority_tests::{owner_records, owner_setup};
use crate::host::Exit;
use crate::storage::owner_fixture::TestPlatform;

/// The client that the tenure hands its watch opens a session with the tenure's owner once the watch turns it, and the
/// tenure ends clean behind it.
#[test]
fn the_client_that_a_turn_hands_its_watch_opens_a_session_with_the_owner() {
    let setup = owner_setup();
    let shape = shape();
    let plan = Plan::new(&shape, &[24], 24, 8).unwrap();
    let arena = shape.arena(TestPlatform::heap(4096));
    let mut rig = Sim::shaped(&arena, &shape);
    let stop = AtomicBool::new(false);
    let (mut opened, began) = (false, Instant::now());
    let records = owner_records(&setup);
    let ended = tenure(&mut rig, &doubled(), (&plan, records), &stop, &mut |turn| {
        let mut client = turn.client.borrow_mut();
        assert!(opened || !client.ready());
        client.turn(boot_ticks().unwrap() / 1_000).unwrap();
        opened |= client.ready();
        stop.store(opened || began.elapsed() > WAIT, Ordering::Release);
    });
    assert_eq!((ended, opened), (Ok(Exit::Stopped), true));
    assert_eq!((rig.stops, rig.contained, rig.attached()), (1, 0, false));
}
