use std::collections::{BTreeMap, BTreeSet};

use crate::storage::EngineBudget;
use crate::storage::seeded::SplitMix64;

use super::datagram::PeerId;
use super::frame::{Header, Kind, Status};
use super::requests::{RequestId, RequestTable};
use super::serve::{GetOutcome, Manifest, ReadEnd, ServeCore};
use super::serve_tests::{CONFIG, Core, ack, get, payload, session};
use super::served::Requests;
use super::session::Admitted;

type Chunk = Box<[u8]>;

fn poll(core: &mut Core<Chunk>, now_us: u64) -> Vec<(Kind, u16)> {
    let mut sent = Vec::new();
    core.poll(now_us, 64, |frames| {
        frames
            .map(|out| sent.push((out.header.kind, out.header.status)))
            .count()
    });
    sent
}

fn placed(places: u32, common: u32) -> Core<Chunk> {
    backed(8, places, common)
}

fn backed(read_backed: u32, places: u32, common: u32) -> Core<Chunk> {
    let mut budget = EngineBudget::new(1 << 20);
    let requests = Requests::new(RequestTable::new(8, 2, 8), CONFIG.slots, &mut budget)
        .expect("the budget holds the namespace");
    let reads = (4, 0, read_backed, (places, common));
    let serve = ServeCore::new(CONFIG, &requests, 128, 0, reads, &mut budget)
        .expect("the budget holds the core");
    Core { serve, requests }
}

fn admitted(core: &mut Core<Chunk>, by: Admitted, slot: u16) -> RequestId {
    let GetOutcome::Read { id, .. } = core.take_get(by, &get(slot, 0, 1), 1) else {
        panic!("premise: a place for the GET of slot {slot}");
    };
    id
}

fn reading(core: &mut Core<Chunk>, by: Admitted, slot: u16) -> RequestId {
    let id = admitted(core, by, slot);
    core.read_started(id);
    id
}

fn cancelled(core: &mut Core<Chunk>, by: Admitted, slot: u16, now_us: u64) {
    cancelled_as(core, by, slot, Status::Cancelled, now_us);
}

fn cancelled_as(core: &mut Core<Chunk>, by: Admitted, slot: u16, status: Status, now_us: u64) {
    let cancel = Header {
        kind: Kind::Cancel,
        status: status as u16,
        ..get(slot, 0, 1)
    };
    core.cancel(by, &cancel, now_us);
}

fn one_fragment(core: &mut Core<Chunk>, id: RequestId, now_us: u64) {
    let manifest = Manifest {
        allocation: 7,
        metadata_len: 0,
        body_len: 100,
    };
    assert!(core.chunk(id, manifest, 0..100, payload(100).into(), &[], now_us));
}

fn other_peer() -> Admitted {
    Admitted {
        peer: PeerId(1),
        ..session(1)
    }
}

fn woken_slot(core: &mut Core<Chunk>) -> Option<(u16, u16)> {
    let (id, peer, ..) = core.take_woken()?;
    let bound = |slot: &u16| core.requests.slot(peer, *slot).unwrap().active == Some(id);
    Some((peer.0, (0..8).find(bound).expect("a woken GET is bound")))
}

const PRESSED: GetOutcome = GetOutcome::Refused(Status::RequestPressure);

#[test]
fn a_get_whose_places_are_full_of_reading_gets_waits_and_enters_when_one_of_them_ends() {
    for end in 0..5 {
        let mut core = placed(2, 0);
        let first = reading(&mut core, session(1), 0);
        reading(&mut core, session(1), 1);
        let third = Header {
            key: [7; 32],
            ..get(2, 0, 1)
        };
        assert_eq!(core.take_get(session(1), &third, 7), GetOutcome::Waiting);
        assert_eq!(core.release_at(8, |_| true), 0, "both GETs still read");
        assert_eq!(core.take_woken(), None);
        assert!(poll(&mut core, 8).is_empty());
        let sent = match end {
            0 => {
                core.read_done(first, ReadEnd::Failed(Status::DeviceError), 9);
                Some((Kind::Error, Status::DeviceError as u16))
            }
            1 => {
                one_fragment(&mut core, first, 9);
                Some((Kind::Data, 0))
            }
            2 => {
                cancelled(&mut core, session(1), 0, 9);
                None
            }
            3 => {
                core.read_done(first, ReadEnd::Failed(Status::Missing), 9);
                Some((Kind::Error, Status::Missing as u16))
            }
            _ => {
                let manifest = Manifest {
                    allocation: 7,
                    metadata_len: 0,
                    body_len: 0,
                };
                core.read_done(first, ReadEnd::Complete(manifest), 9);
                assert_eq!(poll(&mut core, 9), [(Kind::Data, 0)]);
                core.ack(session(1), &ack(&get(0, 0, 1), &manifest, 0, 1), 9);
                None
            }
        };
        let left = poll(&mut core, 9);
        assert_eq!(left, Vec::from_iter(sent), "end {end}");
        assert_eq!(core.release_at(10, |id| id == first), 1, "end {end}");
        let woken = core
            .take_woken()
            .map(|(_, peer, key, due)| (peer, key, due));
        assert_eq!(woken, Some((PeerId(0), [7; 32], 100_007)), "end {end}");
        assert_eq!(core.take_woken(), None);
        let report = core.report();
        assert_eq!(
            (report.waited, report.woken, report.refused_pressure.peer),
            (1, 1, 0),
            "end {end}"
        );
        core.check_indexes();
    }
}

#[test]
fn a_get_whose_places_are_full_of_parked_gets_is_refused_at_once() {
    let mut core = placed(2, 0);
    for slot in 0..2 {
        admitted(&mut core, session(1), slot);
    }
    assert_eq!(core.take_get(session(1), &get(2, 0, 1), 7), PRESSED);
    assert_eq!(
        poll(&mut core, 7),
        [(Kind::Error, Status::RequestPressure as u16)]
    );
    let report = core.report();
    assert_eq!((report.waited, report.refused_pressure.peer), (0, 1));
    core.check_indexes();
}

#[test]
fn a_peer_has_as_many_waiting_gets_as_it_has_gets_that_read_or_drain() {
    let mut core = placed(5, 0);
    let parked = [0, 1, 2].map(|slot| admitted(&mut core, session(1), slot));
    reading(&mut core, session(1), 3);
    reading(&mut core, session(1), 4);
    cancelled(&mut core, session(1), 4, 6);
    let ask = |core: &mut Core<Chunk>, slot| {
        let outcome = core.get(session(1), &get(slot, 0, 1), 7);
        core.check_indexes();
        outcome
    };
    let two = [5, 6].map(|slot| ask(&mut core, slot));
    assert_eq!(two, [GetOutcome::Waiting; 2], "one reads and one drains");
    assert_eq!(ask(&mut core, 7), PRESSED, "the other three are parked");
    core.read_started(parked[0]);
    assert_eq!(
        core.get(session(1), &get(7, 1, 1), 8),
        GetOutcome::Waiting,
        "a parked GET that starts its read counts"
    );
    core.read_refused(parked[1], Status::Missing, 9);
    core.check_indexes();
    cancelled(&mut core, session(1), 5, 9);
    assert_eq!(core.serve.waiting(), 2);
    let others = [(5, 1), (4, 1)]
        .map(|(slot, generation)| core.get(session(1), &get(slot, generation, 1), 10));
    assert_eq!(others, [GetOutcome::Waiting; 2], "the fourth ended parked");
    poll(&mut core, 10);
    assert_eq!(core.get(session(1), &get(1, 1, 1), 11), PRESSED);
    assert_eq!(core.serve.waiting(), 4);
    assert_eq!(core.report().refused_pressure.peer, 2);
    core.check_indexes();
}

#[test]
fn a_get_behind_a_read_that_never_ends_is_refused_at_its_first_repeat_and_ahead_of_it_draws_nothing()
 {
    let mut core = placed(1, 0);
    let stuck = reading(&mut core, session(1), 0);
    let second = get(1, 0, 1);
    assert_eq!(core.take_get(session(1), &second, 7), GetOutcome::Waiting);
    for now_us in (100..900).step_by(100) {
        core.tick(now_us);
        assert_eq!(core.release_at(now_us, |_| false), 0);
        assert!(poll(&mut core, now_us).is_empty(), "at {now_us} us");
        assert_eq!((core.take_woken(), core.serve.waiting()), (None, 1));
    }
    assert_eq!(core.take_get(session(1), &second, 907), PRESSED);
    assert_eq!(
        poll(&mut core, 907),
        [(Kind::Error, Status::RequestPressure as u16)]
    );
    assert_eq!(core.serve.waiting(), 0);
    core.read_done(stuck, ReadEnd::Failed(Status::DeviceError), 910);
    poll(&mut core, 910);
    assert_eq!(core.release_at(911, |_| true), 1);
    assert_eq!(core.take_woken(), None, "the refused GET holds no cell");
    let report = core.report();
    assert_eq!(
        (report.waited, report.woken, report.refused_pressure.peer),
        (1, 0, 1)
    );
    core.check_indexes();
}

#[test]
fn a_place_that_comes_free_goes_to_the_gets_that_wait_in_their_order_ahead_of_a_fresh_one() {
    let mut core = placed(3, 0);
    let ids = [0, 1, 2].map(|slot| reading(&mut core, session(1), slot));
    for (slot, now_us) in [(5, 7), (3, 8), (4, 8)] {
        assert_eq!(
            core.take_get(session(1), &get(slot, 0, 1), now_us),
            GetOutcome::Waiting
        );
    }
    let fresh = [get(6, 0, 1), get(7, 0, 1), get(0, 1, 1)];
    for ((id, slot), fresh) in ids.into_iter().zip([5, 3, 4]).zip(fresh) {
        one_fragment(&mut core, id, 9);
        poll(&mut core, 9);
        let asked = core.take_get(session(1), &fresh, 10);
        let entered = matches!(asked, GetOutcome::Read { .. });
        assert!(!entered, "the GETs that wait are ahead");
        let (woken, ..) = core.take_woken().expect("the place went to a waiting GET");
        let bound = core.requests.slot(PeerId(0), slot).unwrap().active;
        assert_eq!(bound, Some(woken), "slot {slot} is next");
        core.read_started(woken);
        core.check_indexes();
    }
    assert_eq!((core.serve.waiting(), core.report().woken), (2, 3));
}

#[test]
fn a_common_place_that_one_peer_leaves_goes_to_another_peer_s_waiting_get() {
    for resting in [false, true] {
        let mut core = placed(1, 1);
        let ids = [0, 1].map(|slot| reading(&mut core, other_peer(), slot));
        reading(&mut core, session(1), 0);
        assert_eq!(
            core.take_get(session(1), &get(1, 0, 1), 7),
            GetOutcome::Waiting,
            "premise: peer 1 holds the common place"
        );
        if resting {
            one_fragment(&mut core, ids[0], 8);
            assert_eq!(poll(&mut core, 8), [(Kind::Data, 0)]);
        } else {
            cancelled(&mut core, other_peer(), 0, 8);
        }
        assert_eq!(core.release_at(9, |id| id == ids[0]), 1);
        assert_eq!(woken_slot(&mut core), Some((0, 1)), "resting: {resting}");
        assert_eq!(core.serve.common_held(), 1);
        core.check_indexes();
    }
}

#[test]
fn a_place_goes_to_its_own_peer_s_waiting_get_first_and_then_to_the_earlier_one_of_another_peer() {
    let mut core = placed(1, 1);
    let ids = [0, 1].map(|slot| reading(&mut core, other_peer(), slot));
    reading(&mut core, session(1), 0);
    for (by, slot, now_us) in [(session(1), 1, 7), (other_peer(), 2, 8)] {
        let asked = core.take_get(by, &get(slot, 0, 1), now_us);
        assert_eq!(asked, GetOutcome::Waiting);
    }
    for (slot, id, next) in [(0, ids[0], (1, 2)), (1, ids[1], (0, 1))] {
        cancelled(&mut core, other_peer(), slot, 9);
        assert_eq!(core.release_at(10, |ended| ended == id), 1);
        assert_eq!(woken_slot(&mut core), Some(next));
        core.check_indexes();
    }
}

#[test]
fn a_finished_get_in_a_peer_s_own_place_stays_while_only_another_peer_waits() {
    let mut core = placed(1, 0);
    let finished = reading(&mut core, other_peer(), 0);
    one_fragment(&mut core, finished, 2);
    assert_eq!(poll(&mut core, 2), [(Kind::Data, 0)]);
    reading(&mut core, session(1), 0);
    assert_eq!(
        core.take_get(session(1), &get(1, 0, 1), 7),
        GetOutcome::Waiting
    );
    assert_eq!(core.release_at(8, |_| true), 0);
    assert!(!core.is_ended(finished));
    assert_eq!(core.report().given_up, 0);
}

/// What ends the wait of a GET that waits behind the one read there is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Left {
    Cancelled,
    TimedOut,
    /// Its repeat finds a place.
    Placed,
    /// Its repeat finds none.
    Refused,
    /// Its repeat asks for more than the session's window.
    Invalid,
    /// A later GET arrives on its wire slot.
    Later,
    /// The CANCEL `TimedOut` of a later GET arrives on its wire slot.
    LaterTimedOut,
    /// A later BEGIN arrives on its wire slot.
    Begun,
    /// The read ahead of it is released.
    Released,
    /// Its session ends.
    Retired,
}

/// The GET arrives at 7 us with 1 ms left, so its deadline at the owner is 1,007 us. Each event ends the wait once in the last microsecond ahead of that deadline, where its own CANCEL `TimedOut` alone counts, and once behind the tick that passed it, where the wait counts already and its end changes nothing, also where the caller's clock has stepped back.
#[test]
fn a_wait_past_its_deadline_counts_once_whatever_ends_it_then_and_the_count_never_falls() {
    let rows = [
        (Left::Cancelled, 0),
        (Left::TimedOut, 1),
        (Left::Placed, 0),
        (Left::Refused, 0),
        (Left::Invalid, 0),
        (Left::Later, 0),
        (Left::LaterTimedOut, 0),
        (Left::Begun, 0),
        (Left::Released, 0),
        (Left::Retired, 0),
    ];
    let short = Header {
        remaining_ms: 1,
        ..get(1, 0, 1)
    };
    let mut read = Vec::new();
    let mut wanted = Vec::new();
    for (left, ahead) in rows {
        for (tick_us, end_us, counts) in [
            (1_006, 1_006, [0, ahead, ahead]),
            (1_007, 1_008, [1, 1, 1]),
            (1_007, 1_000, [1, 1, 1]),
        ] {
            let mut core = backed(1, 2, 0);
            let first = reading(&mut core, session(1), 0);
            assert_eq!(core.take_get(session(1), &short, 7), GetOutcome::Waiting);
            core.tick(tick_us);
            let ticked = core.serve.unserved_waits();
            match left {
                Left::Cancelled => cancelled(&mut core, session(1), 1, end_us),
                Left::TimedOut => {
                    cancelled_as(&mut core, session(1), 1, Status::TimedOut, end_us);
                }
                Left::Placed => {
                    core.serve.lift_get_bound();
                    let asked = core.get(session(1), &short, end_us);
                    assert!(matches!(asked, GetOutcome::Read { .. }), "{asked:?}");
                }
                Left::Refused => assert_eq!(core.get(session(1), &short, end_us), PRESSED),
                Left::Invalid => {
                    let past = Header {
                        grant: session(1).caps.window + 1,
                        ..short
                    };
                    let asked = core.get(session(1), &past, end_us);
                    assert_eq!(asked, GetOutcome::Refused(Status::InvalidRequest));
                }
                Left::Later => {
                    let asked = core.take_get(session(1), &get(1, 1, 1), end_us);
                    assert_eq!(asked, GetOutcome::Waiting);
                }
                Left::LaterTimedOut => {
                    let cancel = Header {
                        kind: Kind::Cancel,
                        status: Status::TimedOut as u16,
                        ..get(1, 1, 1)
                    };
                    core.cancel(session(1), &cancel, end_us);
                }
                Left::Begun => {
                    let begin = RequestId::from_wire(get(1, 1, 1).request);
                    (core.serve).supersede(&mut core.requests, PeerId(0), begin, end_us);
                }
                Left::Released => {
                    core.read_done(first, ReadEnd::Failed(Status::DeviceError), end_us);
                    poll(&mut core, end_us);
                    assert_eq!(core.release_at(end_us, |_| true), 1);
                }
                Left::Retired => core.retire_peer(PeerId(0), end_us),
            }
            core.check_indexes();
            let waits = u32::from(left == Left::Later);
            assert_eq!(core.serve.waiting(), waits, "{left:?}: the wait ended");
            let ended = core.serve.unserved_waits();
            core.tick(2_000);
            let report = core.report();
            let refusals = (
                report.refused_pressure.reads,
                report.refused_of(Status::RequestPressure),
            );
            read.push((
                left,
                end_us,
                [ticked, ended, core.serve.unserved_waits()],
                refusals,
            ));
            let refused = u64::from(left == Left::Refused);
            wanted.push((left, end_us, counts, (refused, refused)));
        }
    }
    assert_eq!(read, wanted);
}

/// The model follows the drawn inputs alone for the waits: who waits, which release gives a place to which GET, which waits end by their deadline, and the count of the waits that ended unserved. It takes from the core which GET records it released, in the order of their release.
#[test]
fn drawn_histories_keep_each_peer_s_counts_and_wait_by_them() {
    let mut totals = [0u64; 11];
    for seed in 0..64u64 {
        let mut rng = SplitMix64::new(seed);
        let mut core = placed(2, 1);
        let (mut epochs, mut generation, mut now) = ([4u64; 2], 0u64, 1u64);
        let mut live: BTreeMap<u64, (RequestId, u16, u16)> = BTreeMap::new();
        let mut bound: BTreeSet<u64> = BTreeSet::new();
        let mut held: BTreeSet<u64> = BTreeSet::new();
        let mut waiting: BTreeMap<(u16, u16), (Header, u64)> = BTreeMap::new();
        // The refused GETs, the waits that ended unserved, the last tick and the count the core read last.
        let (mut refused, mut unserved, mut ticked, mut read) = (0u64, 0u64, 0u64, 0u64);
        for _ in 0..600 {
            now += rng.below(900);
            let passed = |due: u64| u64::from(due <= now);
            let peer = rng.below(2) as u16;
            let by = Admitted {
                peer: PeerId(peer),
                epoch: epochs[usize::from(peer)],
                ..session(1)
            };
            let slot = rng.below(8) as u16;
            let drawn = live.values().copied().nth(rng.below(8) as usize);
            let ending = |core: &Core<Chunk>, bound: &BTreeSet<u64>, live: &BTreeMap<_, _>, of| {
                let records = live.values().filter(|(_, peer, _)| *peer == of);
                let ends = |(id, ..): &&(RequestId, u16, u16)| {
                    core.is_ended(*id) || bound.contains(&id.wire())
                };
                records.filter(ends).count() as u32
            };
            match rng.below(12) {
                step @ 0..=4 => {
                    let kept = waiting.get(&(peer, slot)).copied();
                    let asked = match kept {
                        Some((kept, _)) if step == 0 => kept,
                        _ => {
                            generation += 1;
                            Header {
                                epoch: by.epoch,
                                remaining_ms: 1 + rng.below(30) as u32,
                                ..get(slot, generation, 1)
                            }
                        }
                    };
                    let repeated = kept.is_some_and(|(kept, _)| kept.request == asked.request);
                    let wire = RequestId::from_wire(asked.request);
                    core.serve.supersede(&mut core.requests, by.peer, wire, now);
                    if !repeated && let Some((_, due)) = waiting.remove(&(peer, slot)) {
                        unserved += passed(due);
                        totals[7] += passed(due);
                    }
                    let count = |of: u16| live.values().filter(|(_, peer, _)| *peer == of).count();
                    let past: usize = [0, 1].map(|of| count(of).saturating_sub(2)).iter().sum();
                    let place = count(peer) < 2 || past < 1;
                    let bounded = !place && !repeated;
                    let before = waiting.len();
                    waiting.retain(|(of, _), (_, due)| !bounded || *of != peer || *due > now);
                    let swept = (before - waiting.len()) as u64;
                    totals[6] += swept;
                    unserved += swept;
                    let waits = waiting.keys().filter(|(of, _)| *of == peer).count() as u32;
                    let room = waits < ending(&core, &bound, &live, peer);
                    let outcome = core.get(by, &asked, now);
                    if repeated && let Some((_, due)) = waiting.remove(&(peer, slot)) {
                        unserved += passed(due);
                        totals[8] += passed(due);
                    }
                    match outcome {
                        GetOutcome::Read { id, .. } => {
                            assert!(place, "seed {seed}: a GET enters where a place stands free");
                            live.insert(id.wire(), (id, peer, slot));
                        }
                        GetOutcome::Waiting => {
                            assert!(!place && !repeated && room, "seed {seed}");
                            waiting.insert(
                                (peer, slot),
                                (asked, now + u64::from(asked.remaining_ms) * 1_000),
                            );
                            totals[0] += 1;
                        }
                        outcome => {
                            assert_eq!(outcome, PRESSED, "seed {seed}");
                            assert!(!place && (repeated || !room), "seed {seed}");
                            refused += 1;
                            totals[1] += u64::from(repeated);
                            totals[2] += u64::from(!repeated);
                        }
                    }
                }
                5 | 6 => {
                    if let Some((id, ..)) = drawn.filter(|(id, ..)| !core.is_ended(*id)) {
                        if bound.insert(id.wire()) {
                            core.read_started(id);
                        } else if rng.below(3) == 0 {
                            core.read_done(id, ReadEnd::Failed(Status::DeviceError), now);
                        } else if core.retained(id) == 0 {
                            one_fragment(&mut core, id, now);
                        }
                    }
                }
                7 => {
                    let wire = generation.wrapping_sub(rng.below(8));
                    let of_slot = waiting.get(&(peer, slot)).map(|(kept, _)| *kept);
                    let request = of_slot.unwrap_or(get(slot, wire, 1));
                    let status = [Status::Cancelled, Status::TimedOut][rng.below(2) as usize];
                    let cancel = Header {
                        kind: Kind::Cancel,
                        status: status as u16,
                        epoch: by.epoch,
                        ..request
                    };
                    core.cancel(by, &cancel, now);
                    if let Some((_, due)) = waiting.remove(&(peer, slot)) {
                        let timed_out = u64::from(status == Status::TimedOut);
                        unserved += timed_out.max(passed(due));
                        totals[9] += timed_out;
                    }
                }
                8 => {
                    generation += 1;
                    let begin = RequestId::from_wire(get(slot, generation, 1).request);
                    core.serve
                        .supersede(&mut core.requests, by.peer, begin, now);
                    core.requests.settle(by.peer, begin, None);
                    let left = waiting.remove(&(peer, slot));
                    unserved += left.map_or(0, |(_, due)| passed(due));
                }
                9 if rng.below(6) == 0 => {
                    core.retire_peer(by.peer, now);
                    epochs[usize::from(peer)] += 1;
                    waiting.retain(|(of, _), (_, due)| {
                        unserved += u64::from(*of == peer) * passed(*due);
                        *of != peer
                    });
                    totals[3] += 1;
                }
                9 => {
                    core.tick(now);
                    ticked = now;
                }
                10 => {
                    poll(&mut core, now);
                }
                _ => {
                    if let Some((id, ..)) = drawn {
                        held.insert(id.wire());
                    }
                    if rng.below(3) == 0 {
                        held.clear();
                    }
                    let mut released = Vec::new();
                    core.release_at(now, |id| {
                        let free = !held.contains(&id.wire());
                        released.extend(free.then_some(id.wire()));
                        free
                    });
                    let of = |peer: u16| live.values().filter(|(_, of, _)| *of == peer).count();
                    let mut counts = [0, 1].map(of);
                    // Each released record offers its place once: to the earliest GET that waits of its own peer, else of a peer that may take the place. A wait past its deadline ends there and passes the place on.
                    let mut wakes = BTreeSet::new();
                    for id in released {
                        let (_, of, _) = live.remove(&id).expect("a released GET was live");
                        counts[usize::from(of)] -= 1;
                        loop {
                            let past: usize =
                                counts.iter().map(|held| held.saturating_sub(2)).sum();
                            let room = |peer: u16| counts[usize::from(peer)] < 2 || past < 1;
                            let first = |peer: u16| {
                                let own = waiting.iter().filter(|((of, _), _)| *of == peer);
                                own.map(|(at, (_, due))| (*due, *at)).min()
                            };
                            let own = first(of).filter(|(due, _)| *due <= now || room(of));
                            let others = [0, 1].into_iter().filter(|peer| room(*peer));
                            let Some((due, at)) = own.or_else(|| others.filter_map(first).min())
                            else {
                                break;
                            };
                            waiting.remove(&at);
                            if due > now {
                                counts[usize::from(at.0)] += 1;
                                wakes.insert((at, due));
                                break;
                            }
                            unserved += 1;
                            totals[5] += 1;
                        }
                    }
                    let mut woken = BTreeSet::new();
                    while let Some((id, of, _, due)) = core.take_woken() {
                        let bound =
                            |slot: &u16| core.requests.slot(of, *slot).unwrap().active == Some(id);
                        let slot = (0..8).find(bound).expect("a woken GET is bound");
                        woken.insert(((of.0, slot), due));
                        live.insert(id.wire(), (id, of.0, slot));
                        totals[4] += 1;
                    }
                    assert_eq!(
                        woken, wakes,
                        "seed {seed}: the GETs that a release gives a place"
                    );
                }
            }
            core.check_indexes();
            let report = core.report();
            assert_eq!(
                (
                    report.refused_pressure.peer,
                    report.refused_of(Status::RequestPressure)
                ),
                (refused, refused),
                "seed {seed}: the GETs that were answered with a refusal"
            );
            let late = waiting.values().filter(|(_, due)| *due <= ticked).count() as u64;
            totals[10] += late;
            let counted = core.serve.unserved_waits();
            assert!(counted >= read, "seed {seed}: the count fell from {read}");
            read = counted;
            assert_eq!(
                counted,
                unserved + late,
                "seed {seed}: the waits that ended unserved"
            );
            for (of, slot) in [0, 1]
                .into_iter()
                .flat_map(|of| (0..8).map(move |slot| (of, slot)))
            {
                assert_eq!(
                    core.serve.waits_at(PeerId(of), slot),
                    waiting.contains_key(&(of, slot)),
                    "seed {seed}: the wait of peer {of} on wire slot {slot}"
                );
            }
            for of in [0, 1] {
                let census = core.requests().peer_census(PeerId(of));
                let waits = waiting.keys().filter(|(peer, _)| *peer == of).count() as u32;
                assert_eq!(
                    core.serve.peer_counts(PeerId(of)),
                    (
                        census.active + census.draining,
                        ending(&core, &bound, &live, of),
                        waits
                    ),
                    "seed {seed}: the reads and drains of peer {of} and its waiting GETs"
                );
            }
        }
    }
    assert!(totals.iter().all(|total| *total > 0), "{totals:?}");
}

#[test]
fn a_release_is_due_once_behind_each_end_that_owes_no_error_and_each_tick() {
    let mut core = placed(2, 0);
    let ended = reading(&mut core, session(1), 0);
    let due = |core: &mut Core<Chunk>| [(); 2].map(|()| core.serve.take_release_due());
    due(&mut core);
    core.read_refused(ended, Status::Missing, 2);
    assert_eq!(due(&mut core), [false; 2], "the ERROR is unsent");
    cancelled(&mut core, session(1), 0, 3);
    assert_eq!(due(&mut core), [true, false], "the CANCEL drops the ERROR");
    reading(&mut core, session(1), 1);
    cancelled(&mut core, session(1), 1, 3);
    assert_eq!(due(&mut core), [true, false], "a CANCEL ends the GET");
    core.tick(4);
    assert_eq!(due(&mut core), [true, false], "a later turn");
}

#[test]
fn a_waiting_get_past_its_deadline_gives_its_wait_to_the_next_get() {
    let mut core = placed(1, 0);
    reading(&mut core, session(1), 0);
    let short = Header {
        remaining_ms: 1,
        ..get(1, 0, 1)
    };
    assert_eq!(core.take_get(session(1), &short, 7), GetOutcome::Waiting);
    let ask = |core: &mut Core<Chunk>, slot, now_us| {
        let outcome = core.take_get(session(1), &get(slot, 0, 1), now_us);
        core.check_indexes();
        (outcome, core.serve.waiting())
    };
    assert_eq!(ask(&mut core, 2, 1_006), (PRESSED, 1));
    let counted = [1_006, 1_007].map(|now_us| {
        core.tick(now_us);
        core.serve.unserved_waits()
    });
    assert_eq!(counted, [0, 1], "the deadline counts the wait");
    assert_eq!(ask(&mut core, 3, 1_007), (GetOutcome::Waiting, 1));
    let counted = core.serve.unserved_waits();
    assert_eq!(counted, 1, "the end of a counted wait counts nothing more");
    assert!(core.serve.waits_at(PeerId(0), 3));
}
