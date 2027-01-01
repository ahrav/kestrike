//! Owner start refuses PUT caps that leave less than the GET reserves, and PUTs that saturate their caps leave each reserve to GETs.

use std::cell::Cell;
use std::rc::Rc;

use crate::storage::owner_fixture::{arena, storage};
use crate::storage::{CacheVersion, EngineBudget};

use super::datagram::PeerId;
use super::fetch::Outcome;
use super::frame::{Header, Kind, Status};
use super::geometry::FRAGMENT_LEN;
use super::link::{Faults, network};
use super::owner::{OwnerConfig, OwnerError};
use super::owner_tests::{OWNER, PRINCIPALS, TestOwner, key, payload, pool};
use super::put::PutConfig;
use super::put_tests::{Scene, error, request, scene_with, send_all, start_owner, upload_at};
use super::requests::GENERATION_LIMIT;
use super::session::Caps;

/// Saturation states an audited history reached.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Reached {
    /// Live PUTs, active and draining, equal the global PUT cap.
    pub(super) put_cap: bool,
    /// A peer's live PUTs equal the per-peer PUT cap.
    pub(super) peer_put_cap: bool,
    /// A peer's live records fill its share.
    pub(super) full_share: bool,
    /// Every request slot is live or retired.
    pub(super) full_table: bool,
}

pub(super) fn audit(owner: &TestOwner<'_, '_, '_>, config: &OwnerConfig, reached: &Cell<Reached>) {
    let core = owner.put_occupancy();
    let records = &core.records;
    assert_eq!(
        &core.peers, records,
        "each peer's PUT count is its PUT records"
    );
    assert_eq!(
        core.live,
        records.iter().sum::<u32>(),
        "live PUTs are the PUT records"
    );
    assert_eq!(
        core.live as usize + core.free_lanes,
        config.put.puts as usize
    );
    assert!(core.live <= config.put.puts, "{core:?}");
    assert!(
        core.peers.iter().all(|&puts| puts <= config.put.peer_puts),
        "a peer's live PUTs stay within the peer PUT cap: {core:?}"
    );
    let put = owner.put_report();
    assert_eq!(put.refused_lane_guard, 0, "every live PUT holds a lane");
    assert_eq!(
        put.refused_live,
        put.refused_global_cap
            + put.refused_peer_share
            + put.refused_get_backlog
            + put.refused_lane_guard
    );
    let serve = owner.serve_report();
    let pressure = serve.refused_pressure;
    assert_eq!(
        pressure.busy + pressure.peer + pressure.table + pressure.reads,
        serve.refused_of(super::frame::Status::RequestPressure),
        "{serve:?}"
    );
    let mut seen = reached.get();
    seen.put_cap |= core.live == config.put.puts;
    seen.peer_put_cap |= core.peers.contains(&config.put.peer_puts);
    for (peer, &puts) in records.iter().enumerate() {
        let census = owner.peer_census(PeerId(peer as u16));
        let live = census.active + census.draining;
        if live == config.peer_requests {
            seen.full_share = true;
            assert!(
                live - puts >= config.peer_get_reserve,
                "peer {peer}: {census:?}"
            );
        }
    }
    let census = owner.census();
    assert_eq!(
        owner.live_gets(),
        census.live() - core.live,
        "the serve core's GET count is the live records that are no PUT's"
    );
    if census.live() + census.retired == config.request_slots {
        seen.full_table = true;
        assert!(
            census.live() - core.live + census.retired >= config.get_reserve,
            "{census:?} beside {core:?}"
        );
    }
    reached.set(seen);
}

pub(super) fn audited(scene: &mut Scene<'_, '_>, config: OwnerConfig) -> Rc<Cell<Reached>> {
    let reached = Rc::new(Cell::new(Reached::default()));
    let seen = Rc::clone(&reached);
    scene.audit = Some(Box::new(move |owner| audit(owner, &config, &seen)));
    reached
}

pub(super) fn started(config: OwnerConfig) -> Result<(), (OwnerError, bool)> {
    let storage = storage(8);
    let buffers = arena(8);
    let receive = pool();
    let (_a, first, _net_a) = network(64, 8400, 94, [Faults::default(); 2]);
    let (_b, second, _net_b) = network(64, 8400, 95, [Faults::default(); 2]);
    match start_owner(
        &storage,
        &buffers,
        &receive,
        vec![first, second],
        config,
        &PRINCIPALS,
        super::auth::os_entropy,
    ) {
        Ok(_) => Ok(()),
        Err((error, budget)) => Err((error, budget == EngineBudget::new(1 << 26))),
    }
}

fn reserving(get_reserve: u32, peer_get_reserve: u32, puts: u32, peer_puts: u32) -> OwnerConfig {
    OwnerConfig {
        get_reserve,
        peer_get_reserve,
        put: PutConfig {
            puts,
            peer_puts,
            run_waiters: puts,
            ..OWNER.put
        },
        ..OWNER
    }
}

#[test]
fn start_refuses_every_reserve_that_leaves_puts_too_few_slots_and_admits_each_exact_fit() {
    assert_eq!(
        (OWNER.request_slots, OWNER.peer_requests, PRINCIPALS.len()),
        (4, 2, 2)
    );
    let admitted = [
        reserving(1, 1, 2, 1),
        reserving(2, 1, 2, 1),
        reserving(3, 1, 1, 0),
        reserving(4, 1, 0, 0),
        reserving(4, 2, 0, 0),
    ];
    for config in admitted {
        assert_eq!(started(config), Ok(()), "{config:?}");
    }
    // Each reserve bounds its own PUT cap and no sum ties the two: a table reserve below the two peers'
    // reserves added together starts.
    for (get_reserve, peer_get_reserve, puts, peer_puts) in
        [(1, 2, 1, 0), (2, 2, 2, 0), (3, 2, 1, 0)]
    {
        assert!(get_reserve < PRINCIPALS.len() as u32 * peer_get_reserve);
        let config = reserving(get_reserve, peer_get_reserve, puts, peer_puts);
        assert_eq!(started(config), Ok(()), "{config:?}");
    }
    // Each refusal over a PUT cap has a start above that differs in one reserve alone, lowered by one to
    // the exact fit: (3, 1, 2, 1) beside (2, 1, 2, 1), (4, 1, 1, 0) beside (3, 1, 1, 0), (4, 2, 1, 0) beside
    // (3, 2, 1, 0), and (1, 2, 2, 1) and (2, 2, 2, 1) beside (1, 1, 2, 1) and (2, 1, 2, 1). The checks that
    // run before the reserves read neither reserve, so the reserve comparison is what refuses.
    let refused = [
        reserving(0, 1, 2, 1),
        reserving(1, 0, 2, 1),
        reserving(3, 1, 2, 1),
        reserving(1, 2, 2, 1),
        reserving(2, 2, 2, 1),
        reserving(4, 1, 1, 0),
        reserving(4, 2, 1, 0),
        reserving(5, 1, 0, 0),
        reserving(1, 3, 0, 0),
        reserving(u32::MAX, 1, 0, 0),
    ];
    for config in refused {
        assert_eq!(
            started(config),
            Err((OwnerError::GetReserve, true)),
            "{config:?}"
        );
    }
    let one_record_share = OwnerConfig {
        caps: Caps {
            slots: 1,
            ..OWNER.caps
        },
        peer_requests: 1,
        ..reserving(1, 1, 2, 1)
    };
    assert_eq!(
        started(one_record_share),
        Err((OwnerError::GetReserve, true)),
        "a one-record share leaves an upload no room beside the peer's reserve"
    );
    assert_eq!(
        started(reserving(1, 1, 5, 1)),
        Err((OwnerError::Puts, true)),
        "the PUT shape refuses before the reserves"
    );
}

/// Each peer has a one-record share across two request slots. The session slot cap limits each session to wire slot 0.
const ZERO_PEER_CAP: OwnerConfig = OwnerConfig {
    caps: Caps {
        slots: 1,
        ..OWNER.caps
    },
    request_slots: 2,
    peer_requests: 1,
    get_reserve: 1,
    peer_get_reserve: 1,
    put: PutConfig {
        puts: 1,
        peer_puts: 0,
        run_waiters: 1,
        ..OWNER.put
    },
    ..OWNER
};

#[test]
fn a_zero_peer_put_cap_starts_refuses_every_begin_under_request_pressure_and_serves_gets() {
    zero_peer_cap(ZERO_PEER_CAP);
}

/// The zero-cap audit detects the live PUT that [`OWNER`] admits under its per-peer PUT cap of one.
#[test]
#[should_panic(expected = "a peer's live PUTs stay within the peer PUT cap")]
fn negative_control_a_peer_put_cap_of_one_starts_a_begin_the_zero_cap_refuses() {
    zero_peer_cap(OWNER);
}

/// Runs the owner under `run` and audits every turn against `run` with a zero per-peer PUT cap. The owner must refuse
/// each peer's fresh BEGIN under request pressure and then serve that peer's GET. Both requests name wire slot 0.
fn zero_peer_cap(run: OwnerConfig) {
    let judged = OwnerConfig {
        put: PutConfig {
            peer_puts: 0,
            ..run.put
        },
        ..run
    };
    scene_with(run, &PRINCIPALS, |mut scene| {
        let reached = audited(&mut scene, judged);
        for peer in [0, 1] {
            // The template GET is local to the client. Retiring it frees wire slot 0 for the client's generation-1 GET.
            let template = scene.template_id(peer);
            scene.clients[peer].cancel(template);
            scene.clients[peer].poll(scene.turn * 100);
            scene.nets[peer].borrow_mut().clear(1);
            assert!(
                scene.clients[peer].retire(template),
                "premise: peer {peer}'s template GET retired"
            );
            // The refused BEGIN settles generation 0 of the slot, below the generation of the client's GET.
            let begin = scene.frame(peer, Kind::PutBegin, request(0, 0), 5, |_| {});
            assert_eq!(
                error(&scene.one(peer, &begin)),
                Some(Status::RequestPressure),
                "peer {peer}"
            );
            assert_eq!(
                scene.read(peer, 1, 0),
                (Some(Outcome::Complete), payload(1000, 1))
            );
        }
        assert_eq!(scene.owner.put_report().refused_live, 2);
        assert_eq!(scene.owner.put_report().refused_peer_share, 2);
        assert_eq!(scene.owner.put_report().begun, 0);
        assert!(reached.get().full_share, "a peer's GET filled its share");
    });
}

#[test]
fn saturated_put_caps_with_a_timed_out_draining_put_leave_each_peer_a_get_inside_its_reserve() {
    scene_with(OWNER, &PRINCIPALS, |mut scene| {
        let reached = audited(&mut scene, OWNER);
        let object = payload(2 * FRAGMENT_LEN as usize, 61);
        let (at, serial) = upload_at(&mut scene, request(0, 1), &object, 30);
        let writes = send_all(&mut scene, at, serial, &object, 0..2);
        for &token in &writes {
            scene.control.hold(token);
        }
        while scene.owner.put_report().failed_timed_out == 0 {
            scene.turns(1);
            assert!(scene.turn < 5_000, "the upload's deadline passed");
        }
        assert_eq!(
            scene.live(),
            1,
            "the timed-out upload drains its held writes"
        );
        scene.replies(1);
        scene.begin(0, request(0, 1), 6);
        assert_eq!(scene.owner.put_report().live_peak, 2);
        for peer in [0, 1] {
            // Each refused BEGIN settles generation 0 of wire slot 1, below the generation of the peer's GET there.
            let begin = scene.frame(peer, Kind::PutBegin, request(1, 0), 7, |_| {});
            assert_eq!(
                error(&scene.one(peer, &begin)),
                Some(Status::RequestPressure),
                "peer {peer}"
            );
        }
        for peer in [1, 0] {
            assert_eq!(
                scene.read(peer, 1, 0),
                (Some(Outcome::Complete), payload(1000, 1)),
                "peer {peer}'s GET is admitted inside its reserve"
            );
        }
        assert_eq!(scene.live(), 2, "both PUTs stay charged");
        for &token in &writes {
            scene.control.release(token);
        }
        scene.turns(20);
        assert_eq!(
            scene.live(),
            1,
            "the timed-out upload released at its writes' end"
        );
        scene.refresh(1);
        scene.begin(1, request(0, 2), 8);
        let seen = reached.get();
        assert!(
            seen.put_cap && seen.peer_put_cap && seen.full_share,
            "{seen:?}"
        );
    });
}

fn gets_beside_saturated_puts(retired: bool) -> (u32, Vec<Status>, u32, Reached) {
    let config = reserving(2, 1, 2, 1);
    let mut result = None;
    scene_with(config, &PRINCIPALS, |mut scene| {
        let reached = audited(&mut scene, config);
        if retired {
            scene.owner.start_request_slot_at(0, GENERATION_LIMIT);
            assert_eq!(
                scene.read(0, 1, 0),
                (Some(Outcome::Complete), payload(1000, 1))
            );
            assert_eq!(scene.owner.census().retired, 1);
            scene.refresh(0);
        }
        scene.begin(0, request(0, 1), 5);
        scene.begin(1, request(0, 1), 6);
        let gets: [(usize, Header); 2] =
            [1, 0].map(|peer| (peer, scene.get(peer, request(1, 2), 1)));
        for (peer, get) in &gets {
            scene.inject(*peer, get);
            scene.polls(2);
        }
        let census = scene.owner.census();
        let refused = scene
            .sent(0)
            .iter()
            .filter(|header| header.kind == Kind::Error && header.request == request(1, 2))
            .filter_map(|header| Status::from_wire(header.status))
            .collect();
        let puts = scene.owner.put_occupancy().live;
        result = Some((census.live() - puts, refused, census.retired, reached.get()));
    });
    result.expect("the scene ran")
}

/// Asserts that a run of [`gets_beside_saturated_puts`] that holds `gets` GETs and refused `refused` admitted both
/// GETs of the reserve.
fn every_reserved_get_admitted(gets: u32, refused: &[Status]) {
    assert_eq!(
        (gets, refused),
        (2, [].as_slice()),
        "saturated PUT caps leave both GETs of the reserve admitted"
    );
}

#[test]
fn one_retired_slot_shrinks_the_get_headroom_beside_saturated_puts_by_exactly_one() {
    let (gets, refused, retired, reached) = gets_beside_saturated_puts(false);
    every_reserved_get_admitted(gets, &refused);
    assert_eq!(retired, 0, "no slot is retired");
    let config = reserving(2, 1, 2, 1);
    assert_eq!(gets, config.get_reserve);
    assert_eq!(gets, config.request_slots - config.put.puts);
    assert!(reached.full_table && reached.put_cap, "{reached:?}");
    let (gets, refused, retired, reached) = gets_beside_saturated_puts(true);
    assert_eq!(
        (gets, refused, retired),
        (1, vec![Status::RequestPressure], 1),
        "the retired slot takes one GET slot"
    );
    assert!(reached.full_table && reached.put_cap, "{reached:?}");
}

/// The control for the GET reserve: a retired slot beside the saturated PUTs takes one GET slot, so one of the two
/// GETs is refused under request pressure, as a table that answers pressure with one slot still free refuses it.
#[test]
#[should_panic(expected = "saturated PUT caps leave both GETs of the reserve admitted")]
fn negative_control_a_retired_slot_refuses_one_reserved_get() {
    let (gets, refused, retired, _) = gets_beside_saturated_puts(true);
    assert_eq!(retired, 1, "the plant retired one slot");
    every_reserved_get_admitted(gets, &refused);
}

#[test]
fn a_release_the_namespace_refuses_keeps_the_put_charge() {
    scene_with(OWNER, &PRINCIPALS, |mut scene| {
        let reached = audited(&mut scene, OWNER);
        let object = payload(2 * FRAGMENT_LEN as usize, 81);
        let (at, serial) = upload_at(&mut scene, request(1, 1), &object, 60_000);
        let writes = send_all(&mut scene, at, serial, &object, 0..2);
        for &token in &writes {
            scene.control.hold(token);
        }
        scene.replies(1);
        let stop = scene.frame(1, Kind::PutCancel, at, 5, |header| {
            header.allocation = serial
        });
        assert_eq!(error(&scene.one(1, &stop)), Some(Status::Cancelled));
        scene.owner.forget_unbound_requests();
        for &token in &writes {
            scene.control.release(token);
        }
        scene.turns(20);
        let volume = scene.owner.volume_report();
        assert_eq!(
            volume.writes_submitted, volume.writes_done,
            "the fill drained"
        );
        let occupancy = scene.owner.put_occupancy();
        assert_eq!(
            (occupancy.live, occupancy.records),
            (1, vec![0, 1]),
            "the refused release keeps the record and its charge"
        );
        assert!(reached.get().peer_put_cap);
    });
}

#[test]
fn start_refuses_a_put_reserve_that_leaves_a_peer_s_gets_fewer_places_than_their_reserve() {
    let reserving = |peer_put_reserve| OwnerConfig {
        peer_put_reserve,
        ..OWNER
    };
    assert_eq!((OWNER.peer_requests, OWNER.peer_get_reserve), (2, 1));
    assert_eq!(started(reserving(1)), Ok(()), "one GET place stays");
    for past in [2, 3, u32::MAX] {
        assert_eq!(
            started(reserving(past)),
            Err((OwnerError::GetReserve, true)),
            "a PUT reserve of {past}"
        );
    }
}

#[test]
fn a_peer_s_gets_stop_at_their_places_and_its_begin_takes_the_reserved_slot() {
    let config = OwnerConfig {
        caps: Caps {
            slots: 3,
            ..OWNER.caps
        },
        request_slots: 6,
        peer_requests: 3,
        peer_put_reserve: 1,
        ..OWNER
    };
    scene_with(config, &PRINCIPALS, |mut scene| {
        let live = |scene: &Scene<'_, '_>| {
            let census = scene.owner.peer_census(PeerId(1));
            census.active + census.draining
        };
        let mut reads = Vec::new();
        for slot in [0, 1] {
            let get = scene.get(1, request(slot, 1), 1);
            scene.inject(1, &get);
            scene.polls(1);
            let read = crate::storage::owner_fixture::last_read(&scene.control).expect("a read");
            scene.control.hold(read);
            reads.push(read);
        }
        let third = scene.get(1, request(2, 1), 1);
        scene.inject(1, &third);
        scene.polls(2);
        assert_eq!(scene.owner.serve_report().waited, 1, "both GETs still read");
        let third = scene.get(1, request(2, 1), 1);
        scene.inject(1, &third);
        scene.polls(2);
        let errors: Vec<_> = (scene.sent(1).iter())
            .filter(|reply| reply.kind == Kind::Error && reply.request == third.request)
            .filter_map(|reply| Status::from_wire(reply.status))
            .collect();
        let refused = scene.owner.serve_report().refused_pressure;
        assert_eq!(
            (
                live(&scene),
                refused.peer,
                refused.busy + refused.table + refused.reads,
                errors
            ),
            (2, 1, 0, vec![Status::RequestPressure]),
            "the third GET is refused at the peer's two GET places while a slot of its share is free"
        );
        scene.begin(1, request(2, 2), 5);
        let put = scene.owner.put_report();
        assert_eq!(
            (
                live(&scene),
                scene.owner.put_occupancy().records[1],
                put.begun,
                put.refused_namespace
            ),
            (3, 1, 1, 0),
            "the peer's BEGIN takes the slot its GETs left"
        );
        for read in reads {
            scene.control.release(read);
        }
        scene.turns(20);
    });
}

/// A client whose two GETs read has a third, of generation 2, waiting on wire slot 2, and the PUT reserve keeps one slot of its share free. A late BEGIN of generation 1 on that wire slot draws `UnknownOutcome` and starts no upload, and the next free place goes to the waiting GET, as with no BEGIN. A BEGIN of generation 3 takes the slot, since its client left the GET.
#[test]
fn a_late_older_begin_takes_no_slot_from_the_newer_get_that_waits_on_it() {
    let config = OwnerConfig {
        caps: Caps {
            slots: 3,
            ..OWNER.caps
        },
        request_slots: 6,
        peer_requests: 3,
        peer_put_reserve: 1,
        ..OWNER
    };
    let served = vec![(Kind::Data, 0)];
    let unknown = vec![(Kind::PutError, Status::UnknownOutcome as u16)];
    for (generation, answer, puts, hit) in [
        (None, vec![], 0, served.clone()),
        (Some(1), unknown, 0, served),
        (Some(3), vec![(Kind::PutAuthority, 0)], 1, vec![]),
    ] {
        scene_with(config, &PRINCIPALS, |mut scene| {
            let reads = [0, 1].map(|slot| {
                let get = scene.get(1, request(slot, 1), 1);
                scene.inject(1, &get);
                scene.polls(1);
                let read = crate::storage::owner_fixture::last_read(&scene.control);
                let read = read.expect("a read");
                scene.control.hold(read);
                read
            });
            let waiting = scene.get(1, request(2, 2), 1);
            scene.inject(1, &waiting);
            scene.polls(2);
            assert_eq!(scene.owner.serve_report().waited, 1, "both GETs still read");
            let to = |sent: &[Header], request| -> Vec<(Kind, u16)> {
                let sent = sent.iter().filter(|header| header.request == request);
                sent.map(|header| (header.kind, header.status)).collect()
            };
            if let Some(generation) = generation {
                let begin = scene.frame(1, Kind::PutBegin, request(2, generation), 7, |_| {});
                scene.inject(1, &begin);
                scene.polls(2);
                let sent = scene.sent(1);
                assert_eq!(to(&sent, begin.request), answer, "{generation}");
                let early = to(&sent, waiting.request);
                assert_eq!(early, [], "{generation}: the GET waits with no answer");
            }
            let live = scene.owner.put_occupancy().live;
            assert_eq!(live, puts, "{generation:?}");
            let cancel = Header {
                kind: Kind::Cancel,
                status: Status::Cancelled as u16,
                metadata_len: 0,
                body_len: 0,
                grant: 0,
                remaining_ms: 0,
                ..scene.get(1, request(0, 1), 1)
            };
            scene.inject(1, &cancel);
            scene.polls(2);
            for read in reads {
                scene.control.release(read);
            }
            scene.turns(20);
            let sent = scene.sent(1);
            assert_eq!(to(&sent, waiting.request), hit, "{generation:?}");
        });
    }
}

#[test]
fn a_get_that_ended_keeps_its_place_until_the_link_returns_its_buffers() {
    use super::link::TxRelease;
    let config = OwnerConfig {
        caps: Caps {
            slots: 3,
            ..OWNER.caps
        },
        request_slots: 6,
        peer_requests: 3,
        peer_put_reserve: 1,
        ..OWNER
    };
    scene_with(config, &PRINCIPALS, |mut scene| {
        let object = (Some(Outcome::Complete), payload(1000, 1));
        scene.nets[1]
            .borrow_mut()
            .set_tx_release(TxRelease::Withheld);
        for _ in 0..2 {
            assert_eq!(scene.read(1, 1, 0), object);
        }
        let census = scene.owner.peer_census(PeerId(1));
        assert_eq!(
            (census.active, census.draining),
            (0, 2),
            "premise: both GETs ended and their records wait for the link's returns"
        );
        let pressure = Outcome::Pressure(Status::RequestPressure);
        assert_eq!(
            scene.read(1, 1, 0).0,
            Some(pressure),
            "a third GET finds both GET places held"
        );
        assert_eq!(scene.owner.serve_report().refused_pressure.peer, 1);
        let now = scene.turn * 100;
        let begun = scene.clients[1].put(key(5), CacheVersion(0), now, 30_000_000);
        begun.expect("the client starts a PUT beside its ended GETs");
        let _ = scene.clients[1].poll(now);
        scene.turns(2);
        let put = scene.owner.put_report();
        assert_eq!(
            (
                scene.owner.put_occupancy().records[1],
                put.begun,
                put.refused_namespace
            ),
            (1, 1, 0),
            "a BEGIN beside the two ended GETs takes the reserved slot"
        );
        scene.nets[1].borrow_mut().release_tx();
        scene.turns(4);
        assert_eq!(
            scene.read(1, 1, 0),
            object,
            "the returned buffers free the places"
        );
    });
}
