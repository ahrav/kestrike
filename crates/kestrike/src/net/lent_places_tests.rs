//! LENT-PLACES: where the peers lend GET places, a peer under its floor finds a place whatever the other peer
//! holds, a peer past its floor takes what the floors leave, and a GET that finds no place waits for the place
//! any peer returns.
//!
//! The cases run a real `ServeCore` through the `Core` wrapper of net/serve_tests.rs: two peers over a table of
//! three slots, each peer's records capped at three, with a floor of one GET record a peer. Under three GET
//! records together one record stands past the two floors, and it is the one the peers lend; under two, none
//! does.
//!
//! - `a_peer_past_its_floor_takes_what_the_floors_leave_and_the_other_peer_s_floor_stays_free`: peer 1 takes its
//!   floor and the record past the floors; its third GET waits while one record is left, since peer 0's floor
//!   lacks it, and peer 0's first GET is then admitted. A core that lent nothing would turn peer 1's second
//!   away.
//! - `a_peer_at_its_floor_takes_no_record_that_the_other_peer_s_floor_lacks`: under two records together, peer
//!   1's second GET waits beside one free record, and peer 0's first is admitted. A core that counted the free
//!   records alone would admit peer 1's second GET and leave peer 0's first to wait.
//! - `a_get_that_finds_no_place_waits_for_the_place_another_peer_returns`: with all three records held, peer 0's
//!   second GET waits, its repeat finds it waiting, and the record peer 1's CANCEL returns goes to it. A core
//!   that offered a returned place to its own peer's waiting GETs alone would wake none, and a core that ended
//!   the wait at the repeat would refuse it.

use crate::storage::EngineBudget;

use super::datagram::PeerId;
use super::frame::{Header, Kind};
use super::requests::RequestTable;
use super::serve::GetOutcome;
use super::serve_tests::{CONFIG, Core, get};
use super::session::{Admitted, Caps};

type Lent = Core<Box<[u8]>>;

/// The table's slots, the most records of a peer and the GET records the two peers hold together in [`lending`].
const TOTAL: u32 = 3;

/// A core whose two peers lend their GET places past one record each, under `total` GET records together.
fn lending_under(total: u32) -> Lent {
    let mut budget = EngineBudget::new(1 << 20);
    let table = RequestTable::new(TOTAL, 2, TOTAL);
    let core = Core::new(CONFIG, table, 2, 128, 0, 4, &mut budget);
    let mut core = core.expect("the budget holds the core");
    core.serve.lend(1, total);
    core
}

fn lending() -> Lent {
    lending_under(TOTAL)
}

fn of(peer: u16) -> Admitted {
    Admitted {
        peer: PeerId(peer),
        epoch: 4,
        caps: Caps {
            slots: CONFIG.slots,
            window: 4,
        },
    }
}

/// The outcome of `peer`'s GET on its wire slot `slot`.
fn asked(core: &mut Lent, peer: u16, slot: u16) -> GetOutcome {
    core.get(of(peer), &get(slot, 1, 1), 0)
}

fn admitted(outcome: GetOutcome) -> bool {
    matches!(outcome, GetOutcome::Read { .. })
}

fn held(core: &Lent, peer: u16) -> u32 {
    let census = core.requests().peer_census(PeerId(peer));
    census.active + census.draining
}

#[test]
fn a_peer_past_its_floor_takes_what_the_floors_leave_and_the_other_peer_s_floor_stays_free() {
    let mut core = lending();
    assert!(
        admitted(asked(&mut core, 1, 0)),
        "peer 1's first GET stands on its floor"
    );
    assert!(
        admitted(asked(&mut core, 1, 1)),
        "peer 1's second GET takes the record the two floors leave"
    );
    assert_eq!(
        asked(&mut core, 1, 2),
        GetOutcome::Waiting,
        "one record is left and peer 0's floor lacks it, so peer 1's third GET waits"
    );
    assert!(
        admitted(asked(&mut core, 0, 0)),
        "peer 0's first GET finds its floor free behind peer 1's two records"
    );
    let report = core.report();
    let pressure = report.refused_pressure;
    assert_eq!(
        (
            held(&core, 1),
            held(&core, 0),
            report.waited,
            pressure.peer + pressure.table + pressure.reads + pressure.busy
        ),
        (2, 1, 1, 0),
        "{report:?}"
    );
}

#[test]
fn a_peer_at_its_floor_takes_no_record_that_the_other_peer_s_floor_lacks() {
    let mut core = lending_under(2);
    assert!(
        admitted(asked(&mut core, 1, 0)),
        "peer 1's first GET stands on its floor"
    );
    assert_eq!(
        asked(&mut core, 1, 1),
        GetOutcome::Waiting,
        "the one record left under the two is the one peer 0's floor lacks"
    );
    assert!(
        admitted(asked(&mut core, 0, 0)),
        "peer 0's first GET takes the record its floor kept"
    );
    assert_eq!(
        (held(&core, 1), held(&core, 0), core.report().waited),
        (1, 1, 1)
    );
}

#[test]
fn a_get_that_finds_no_place_waits_for_the_place_another_peer_returns() {
    let mut core = lending();
    let first = get(0, 1, 1);
    assert!(admitted(core.get(of(1), &first, 0)));
    assert!(admitted(asked(&mut core, 1, 1)));
    assert!(admitted(asked(&mut core, 0, 0)));
    assert_eq!(
        asked(&mut core, 0, 1),
        GetOutcome::Waiting,
        "every record is held, so peer 0's second GET waits"
    );
    assert_eq!(
        asked(&mut core, 0, 1),
        GetOutcome::Waiting,
        "the repeat of a waiting GET finds it waiting"
    );
    assert_eq!(core.report().waited, 1, "one GET waits");
    let cancel = Header {
        kind: Kind::Cancel,
        ..first
    };
    core.cancel(of(1), &cancel, 10);
    assert_eq!(
        core.release_drained(|_| true),
        1,
        "premise: peer 1's cancelled GET is released"
    );
    let woken = core.take_woken().map(|(_, peer, _, _)| peer);
    assert_eq!(
        (woken, core.report().woken, held(&core, 0), held(&core, 1)),
        (Some(PeerId(0)), 1, 2, 1),
        "the record peer 1 returned goes to peer 0's waiting GET"
    );
}
