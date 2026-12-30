//! On a table that its caller shares among its peers, a peer holds GET records beyond its even part only while it holds fewer than the table has free places, and a peer inside its even part takes a free place at once or the next place that a release frees.
//!
//! The tables of these cases hold four peers whose shares together pass the table's slots. Over eight slots a peer's even part is two places.

use crate::storage::EngineBudget;

use super::datagram::PeerId;
use super::frame::{Header, Kind, Status};
use super::requests::{RequestId, RequestTable};
use super::serve::{GetOutcome, ServeCore};
use super::serve_tests::{CONFIG, Core, get, session};
use super::served::Requests;
use super::session::Admitted;

type Chunk = Box<[u8]>;

const PEERS: u16 = 4;

/// A core over a table of `slots` slots and a share of `share` for each of the four peers, whose reads back every slot.
fn core((slots, share): (u32, u32), get_places: u32, shared: bool) -> Core<Chunk> {
    let mut budget = EngineBudget::new(1 << 20);
    let table = RequestTable::new(slots, PEERS, share);
    let requests = Requests::new(table, CONFIG.slots, &mut budget).unwrap();
    let reads = (4, 0, slots, get_places, shared);
    let serve = ServeCore::new(CONFIG, &requests, 128, 0, reads, &mut budget).unwrap();
    Core { serve, requests }
}

fn of(peer: u16) -> Admitted {
    Admitted {
        peer: PeerId(peer),
        ..session(1)
    }
}

/// One GET on each of `peer`'s wire slots `slots`, in order: the handle of a read the core admitted, or `None` for a GET that waits.
fn asked(core: &mut Core<Chunk>, peer: u16, slots: std::ops::Range<u16>) -> Vec<Option<RequestId>> {
    let ask = |slot| match core.get(of(peer), &get(slot, 0, 1), 1) {
        GetOutcome::Read { id, .. } => {
            core.read_started(id);
            Some(id)
        }
        GetOutcome::Waiting => None,
        other => panic!("peer {peer}, slot {slot}: {other:?}"),
    };
    slots.map(ask).collect()
}

fn admitted(asked: &[Option<RequestId>]) -> Vec<bool> {
    asked.iter().map(Option::is_some).collect()
}

/// The GET records each of the four peers holds, active and draining.
fn held(core: &Core<Chunk>) -> [u32; 4] {
    [0, 1, 2, 3].map(|peer| {
        let census = core.requests().peer_census(PeerId(peer));
        census.active + census.draining
    })
}

/// A core that gave a lone peer every place, or stopped it at its even part, fails the first five asks; one that handed the freed place back to the peer that passed its part, or to the first waiting peer, fails the hand-over.
#[test]
fn a_lone_peer_stops_at_half_the_places_and_a_freed_place_goes_to_a_peer_inside_its_part() {
    let mut core = core((8, 8), u32::MAX, true);
    let lone = asked(&mut core, 0, 0..5);
    assert_eq!(
        admitted(&lone),
        [true, true, true, true, false],
        "peer 0's fifth GET would hold four records beside four free places"
    );
    assert_eq!(admitted(&asked(&mut core, 1, 0..3)), [true, true, false]);
    assert_eq!(admitted(&asked(&mut core, 2, 0..2)), [true, true]);
    assert_eq!(
        asked(&mut core, 3, 0..1),
        [None],
        "the table is full, so peer 3 waits inside its part"
    );
    assert_eq!(core.serve.waiting(), 3);
    let cancel = Header {
        kind: Kind::Cancel,
        status: Status::Cancelled as u16,
        ..get(0, 0, 1)
    };
    core.cancel(of(0), &cancel, 2);
    let ended = lone[0].expect("peer 0's first GET was admitted");
    assert_eq!(core.release_at(3, |id| id == ended), 1);
    let woken = core.take_woken().map(|(_, peer, _, _)| peer);
    assert_eq!(
        woken,
        Some(PeerId(3)),
        "peers 0 and 1 hold their parts or more beside one free place"
    );
    assert_eq!(core.take_woken(), None, "one place, one hand-over");
    assert_eq!(held(&core), [3, 2, 2, 1]);
    let report = core.report();
    let refused = report.refused_pressure;
    assert_eq!(
        (report.waited, report.woken, refused.peer, refused.reads),
        (3, 1, 0, 0)
    );
    core.check_indexes();
}

/// A threshold that counted a peer's own records among the free places would admit a third GET here.
#[test]
fn with_every_peer_at_its_even_part_no_peer_passes_it_and_a_repeat_of_a_waiting_get_is_refused() {
    let mut core = core((8, 8), u32::MAX, true);
    for peer in 0..PEERS {
        assert_eq!(admitted(&asked(&mut core, peer, 0..2)), [true, true]);
    }
    for peer in 0..PEERS {
        assert_eq!(asked(&mut core, peer, 2..3), [None], "peer {peer} waits");
    }
    let repeat = core.get(of(0), &get(2, 0, 1), 2);
    assert_eq!(repeat, GetOutcome::Refused(Status::RequestPressure));
    assert_eq!(core.serve.waiting(), 3);
    assert_eq!(held(&core), [2; 4]);
    core.check_indexes();
}

/// The table holds twelve slots and a share of nine with eight GET places, so each of the four peers keeps one slot for its PUTs and the peers share eight. A core that shared all twelve would admit the lone peer's fifth and sixth GET.
#[test]
fn the_places_the_peers_share_leave_out_every_peer_s_put_reserve() {
    let mut core = core((12, 9), 8, true);
    let lone = asked(&mut core, 0, 0..6);
    assert_eq!(admitted(&lone), [true, true, true, true, false, false]);
    core.check_indexes();
}

/// A core that held every table whose shares pass it to the shared rule would stop this peer at four.
#[test]
fn a_table_that_its_caller_does_not_share_gives_a_lone_peer_every_slot() {
    let mut core = core((8, 8), u32::MAX, false);
    assert_eq!(admitted(&asked(&mut core, 0, 0..8)), [true; 8]);
    core.check_indexes();
}
