//! The fixtures of the driver's cases refuse what would let a case hang or pass for the wrong
//! reason. Each control here calls a fixture the way a driver or a case calls it and shows the
//! refusal fire: the rig's bound on a driver's offers, turns and clock reads.

use super::Client;
use super::support_tests::{CALLS, Rig};

/// A driver that waits on the clock makes no offer and takes no turn. The rig's bound holds a
/// driver's reads of its clock as well, so the case of such a driver ends where its reads alone
/// pass the bound.
#[test]
#[should_panic(expected = "offers, turns and clock reads")]
fn control_a_clock_read_past_the_rig_s_bound_with_no_offer_and_no_turn_fails_the_case() {
    let rig = Rig::default();
    for _ in 0..=CALLS {
        rig.now_us();
    }
}
