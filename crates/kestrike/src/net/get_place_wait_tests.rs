use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, BinaryHeap};
use std::ops::RangeInclusive;

use crate::bind::DeviceKind;
use crate::storage::seeded::SplitMix64;
use crate::storage::{AttachShape, EngineBudget};

use super::datagram::PeerId;
use super::frame::{Header, Kind, Status};
use super::requests::{RequestId, RequestTable};
use super::serve::{GetOutcome, Manifest, ReadEnd, ServeConfig, ServeCore};
use super::serve_tests::{CONFIG, Core, ack, get, payload, session};
use super::served::Requests;
use super::session::{Admitted, Caps};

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
    let mut budget = EngineBudget::new(1 << 20);
    let requests = Requests::new(RequestTable::new(8, 2, 8), CONFIG.slots, &mut budget)
        .expect("the budget holds the namespace");
    let reads = (4, 0, 8, (places, common));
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
    let cancel = Header {
        kind: Kind::Cancel,
        status: Status::Cancelled as u16,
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

/// One GET of the peer that reads lets every further GET of its slots wait, more of them than there are GETs in
/// places. The end of that read starts no wait: with the other two parked behind fills, a GET is refused at once.
/// An owner that let one GET wait for each that reads would refuse the second of the five.
#[test]
fn one_get_that_reads_lets_every_further_get_of_its_peer_wait_and_none_waits_behind_parked_ones() {
    let mut core = placed(3, 0);
    let read = reading(&mut core, session(1), 0);
    for slot in [1, 2] {
        admitted(&mut core, session(1), slot);
    }
    let ask = |core: &mut Core<Chunk>, slot, generation| {
        let outcome = core.get(session(1), &get(slot, generation, 1), 7);
        core.check_indexes();
        outcome
    };
    let five = [3, 4, 5, 6, 7].map(|slot| ask(&mut core, slot, 0));
    assert_eq!(five, [GetOutcome::Waiting; 5]);
    assert_eq!(core.serve.waiting(), 5);
    core.read_done(read, ReadEnd::Failed(Status::DeviceError), 8);
    poll(&mut core, 8);
    assert_eq!(core.release_at(9, |_| true), 1);
    let (woken, ..) =
        (core.take_woken()).expect("the place of the ended read seats a GET that waited");
    assert_eq!(core.serve.waiting(), 4);
    assert_eq!(
        ask(&mut core, 0, 1),
        PRESSED,
        "three parked GETs hold the places"
    );
    core.read_started(woken);
    assert_eq!(ask(&mut core, 0, 2), GetOutcome::Waiting);
    assert_eq!(core.report().refused_pressure.peer, 1);
}

/// Two repeats of a waiting GET join its wait and draw nothing, and the third ends it with a refusal.
#[test]
fn a_get_behind_a_read_that_never_ends_is_refused_at_its_third_repeat_and_ahead_of_it_draws_nothing()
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
    for now_us in [903, 905] {
        let joined = core.take_get(session(1), &second, now_us);
        assert_eq!((joined, core.serve.waiting()), (GetOutcome::Waiting, 1));
        assert!(poll(&mut core, now_us).is_empty(), "at {now_us} us");
        core.check_indexes();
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
    assert_eq!((core.serve.waiting(), core.report().woken), (3, 3));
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

/// A freed common place goes to the client that holds fewer places, also where the other one's GET ended and more of
/// its GETs wait, asked earlier. Between two that hold as many the nearest deadline goes first. A place of a client's own
/// goes to that client. An owner that served the client whose GET ended first would keep every common place with the
/// client whose bunch came first.
#[test]
fn a_freed_common_place_goes_to_the_peer_that_holds_the_fewest_and_an_own_place_to_its_peer() {
    let mut core = placed(1, 2);
    let ids = [0, 1, 2].map(|slot| reading(&mut core, other_peer(), slot));
    reading(&mut core, session(1), 0);
    for (by, slot, now_us) in [
        (other_peer(), 3, 5),
        (other_peer(), 4, 6),
        (session(1), 1, 7),
    ] {
        let asked = core.take_get(by, &get(slot, 0, 1), now_us);
        assert_eq!(asked, GetOutcome::Waiting);
    }
    for (slot, id, next) in [
        (0, ids[0], (0, 1)),
        (1, ids[1], (1, 3)),
        (2, ids[2], (1, 4)),
    ] {
        cancelled(&mut core, other_peer(), slot, 9);
        assert_eq!(core.release_at(10, |ended| ended == id), 1);
        assert_eq!(woken_slot(&mut core), Some(next));
        core.check_indexes();
    }

    let mut even = placed(1, 3);
    let ended = [0, 1, 2].map(|slot| reading(&mut even, session(1), slot))[0];
    for slot in [0, 1] {
        reading(&mut even, other_peer(), slot);
    }
    for (by, slot, now_us) in [(other_peer(), 2, 5), (session(1), 3, 6)] {
        let asked = even.take_get(by, &get(slot, 0, 1), now_us);
        assert_eq!(asked, GetOutcome::Waiting);
    }
    cancelled(&mut even, session(1), 0, 9);
    assert_eq!(even.release_at(10, |id| id == ended), 1);
    assert_eq!(
        woken_slot(&mut even),
        Some((1, 2)),
        "two GETs each: the nearest deadline goes first"
    );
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

/// A finished hit awaiting its client's receipt keeps its place when every GET waiting for that place has expired.
#[test]
fn a_finished_hit_stays_while_each_get_that_waits_for_its_place_is_past_its_deadline() {
    for (common, waiter) in [(0, session(1)), (1, other_peer())] {
        for stands in [false, true] {
            let mut core = placed(1, common);
            let hit = reading(&mut core, session(1), 0);
            if common == 1 {
                reading(&mut core, session(1), 1);
                reading(&mut core, other_peer(), 0);
            }
            for (slot, remaining_ms) in [(4, 1), (5, 9)].into_iter().take(1 + usize::from(stands)) {
                let ask = Header {
                    remaining_ms,
                    ..get(slot, 0, 1)
                };
                assert_eq!(core.take_get(waiter, &ask, 7), GetOutcome::Waiting);
            }
            one_fragment(&mut core, hit, 1_100);
            assert_eq!(poll(&mut core, 1_100), [(Kind::Data, 0)]);
            assert_eq!(core.release_at(1_101, |id| id == hit), u32::from(stands));
            assert_eq!(
                (core.requests().get(hit).is_some(), core.report().given_up),
                (!stands, u64::from(stands)),
                "common places: {common}, a GET whose deadline stands: {stands}"
            );
            let next = stands.then_some((waiter.peer.0, 5));
            assert_eq!(woken_slot(&mut core), next);
            core.check_indexes();
        }
    }
}

#[test]
fn drawn_histories_keep_each_peer_s_counts_and_wait_by_them() {
    // Among them the steps behind which a peer has more waiting GETs than GETs that read or drain.
    let mut totals = [0u64; 8];
    for seed in 0..64u64 {
        let mut rng = SplitMix64::new(seed);
        let mut core = placed(2, 1);
        let (mut epochs, mut generation, mut now) = ([4u64; 2], 0u64, 1u64);
        let mut live: BTreeMap<u64, (RequestId, u16, u16)> = BTreeMap::new();
        let mut bound: BTreeSet<u64> = BTreeSet::new();
        let mut held: BTreeSet<u64> = BTreeSet::new();
        let mut waiting: BTreeMap<(u16, u16), (Header, u64, u8)> = BTreeMap::new();
        for _ in 0..600 {
            now += rng.below(900);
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
                        Some((kept, ..)) if step == 0 => kept,
                        _ => {
                            generation += 1;
                            Header {
                                epoch: by.epoch,
                                remaining_ms: 1 + rng.below(30) as u32,
                                ..get(slot, generation, 1)
                            }
                        }
                    };
                    let joined = (kept.filter(|(kept, ..)| kept.request == asked.request))
                        .map(|(.., joined)| joined);
                    let repeated = joined.is_some();
                    let wire = RequestId::from_wire(asked.request);
                    core.serve.supersede(&mut core.requests, by.peer, wire, now);
                    if !repeated {
                        waiting.remove(&(peer, slot));
                    }
                    let count = |of: u16| live.values().filter(|(_, peer, _)| *peer == of).count();
                    let past: usize = [0, 1].map(|of| count(of).saturating_sub(2)).iter().sum();
                    let place = count(peer) < 2 || past < 1;
                    let room = ending(&core, &bound, &live, peer) > 0;
                    let outcome = core.get(by, &asked, now);
                    match outcome {
                        GetOutcome::Read { id, .. } => {
                            assert!(place, "seed {seed}: a GET enters where a place stands free");
                            waiting.remove(&(peer, slot));
                            live.insert(id.wire(), (id, peer, slot));
                        }
                        GetOutcome::Waiting if repeated => {
                            assert!(!place && joined < Some(2), "seed {seed}");
                            waiting.get_mut(&(peer, slot)).expect("a repeat's wait").2 += 1;
                            totals[7] += 1;
                        }
                        GetOutcome::Waiting => {
                            assert!(!place && room, "seed {seed}");
                            let due = now + u64::from(asked.remaining_ms) * 1_000;
                            waiting.insert((peer, slot), (asked, due, 0));
                            totals[0] += 1;
                        }
                        outcome => {
                            assert_eq!(outcome, PRESSED, "seed {seed}");
                            assert!(
                                !place && (joined == Some(2) || (!repeated && !room)),
                                "seed {seed}"
                            );
                            waiting.remove(&(peer, slot));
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
                    let of_slot = waiting.get(&(peer, slot)).map(|(kept, ..)| *kept);
                    let request = of_slot.unwrap_or(get(slot, wire, 1));
                    let cancel = Header {
                        kind: Kind::Cancel,
                        status: Status::Cancelled as u16,
                        epoch: by.epoch,
                        ..request
                    };
                    core.cancel(by, &cancel, now);
                    let ended = RequestId::from_wire(request.request).generation();
                    waiting.retain(|at, (kept, ..)| {
                        let kept = RequestId::from_wire(kept.request).generation();
                        *at != (peer, slot) || kept > ended
                    });
                }
                8 => {
                    generation += 1;
                    let begin = RequestId::from_wire(get(slot, generation, 1).request);
                    core.serve
                        .supersede(&mut core.requests, by.peer, begin, now);
                    core.requests.settle(by.peer, begin, None);
                    waiting.remove(&(peer, slot));
                }
                9 if rng.below(6) == 0 => {
                    core.retire_peer(by.peer, now);
                    epochs[usize::from(peer)] += 1;
                    waiting.retain(|(of, _), _| *of != peer);
                    totals[3] += 1;
                }
                9 => core.tick(now),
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
                    core.release_at(now, |id| !held.contains(&id.wire()));
                    let table = core.requests();
                    live.retain(|_, (id, ..)| table.get(*id).is_some());
                    while let Some((id, of, _, due)) = core.take_woken() {
                        let bound =
                            |slot: &u16| core.requests.slot(of, *slot).unwrap().active == Some(id);
                        let slot = (0..8).find(bound).expect("a woken GET is bound");
                        let kept = waiting.remove(&(of.0, slot));
                        assert_eq!(kept.map(|(_, due, _)| due), Some(due), "seed {seed}");
                        live.insert(id.wire(), (id, of.0, slot));
                        totals[4] += 1;
                    }
                    waiting.retain(|(of, slot), (_, due, _)| {
                        let kept = core.serve.waits_at(PeerId(*of), *slot);
                        assert!(
                            kept || *due <= now,
                            "seed {seed}: a waiting GET left unserved"
                        );
                        totals[5] += u64::from(!kept);
                        kept
                    });
                }
            }
            core.check_indexes();
            for of in [0, 1] {
                let census = core.requests().peer_census(PeerId(of));
                let waits = waiting.keys().filter(|(peer, _)| *peer == of).count() as u32;
                let ends = ending(&core, &bound, &live, of);
                totals[6] += u64::from(waits > ends);
                assert_eq!(
                    core.serve.peer_counts(PeerId(of)),
                    (census.active + census.draining, ends, waits),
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

/// The read that let three GETs wait ends, and the GET its place seats parks: the other two wait on with no read of
/// their peer left, and a fresh GET is refused. The end of the seated GET is what takes both out: the one whose
/// deadline has gone leaves its cell with no answer, and the one whose deadline stands is seated. An owner that
/// stopped at the waiter whose deadline had gone would leave the next one in its cell with the place free.
#[test]
fn waiting_gets_whose_peer_has_no_read_left_leave_at_the_end_of_the_get_seated_ahead_of_them() {
    let mut core = placed(1, 0);
    let read = reading(&mut core, session(1), 0);
    for (slot, remaining_ms) in [(1, 3), (2, 3), (3, 9)] {
        let ask = Header {
            remaining_ms,
            ..get(slot, 0, 1)
        };
        assert_eq!(core.take_get(session(1), &ask, 7), GetOutcome::Waiting);
    }
    core.read_done(read, ReadEnd::Failed(Status::DeviceError), 8);
    poll(&mut core, 8);
    assert_eq!(core.release_at(9, |_| true), 1);
    assert_eq!(woken_slot(&mut core), Some((0, 1)), "the earliest deadline");
    assert_eq!(
        core.serve.peer_counts(PeerId(0)),
        (1, 0, 2),
        "the seated GET starts no read, and two GETs wait behind it"
    );
    assert_eq!(core.take_get(session(1), &get(4, 0, 1), 10), PRESSED);
    assert_eq!(
        poll(&mut core, 10),
        [(Kind::Error, Status::RequestPressure as u16)]
    );
    for now_us in [1_000, 3_006] {
        core.tick(now_us);
        assert_eq!(core.release_at(now_us, |_| true), 0);
        assert!(poll(&mut core, now_us).is_empty(), "at {now_us} us");
        assert_eq!((core.take_woken(), core.serve.waiting()), (None, 2));
    }
    core.tick(3_007);
    poll(&mut core, 3_007);
    assert!(
        core.serve.waits_at(PeerId(0), 2),
        "at its deadline the second GET stands in its cell"
    );
    assert_eq!(
        core.release_at(3_008, |_| true),
        1,
        "the seated GET timed out"
    );
    assert_eq!(
        woken_slot(&mut core),
        Some((0, 3)),
        "the deadline that stands"
    );
    assert_eq!(
        (core.serve.waiting(), core.serve.waits_at(PeerId(0), 2)),
        (0, false)
    );
    assert!(
        poll(&mut core, 3_008).is_empty(),
        "the GET whose deadline had gone draws no answer"
    );
    let report = core.report();
    assert_eq!(
        (report.waited, report.woken, report.refused_pressure.peer),
        (3, 2, 1)
    );
    core.check_indexes();
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Next {
    ReadEnds(u16, u16),
    Repeats(u16, u16, u64),
    Asks(u16),
}

/// `asked` GETs of `clients` clients at an owner of `places` GETs whose reads take `read_us` each. Each GET comes at a
/// moment of its own, and all of them together ask `hundredths` of what the places carry. A client sends a GET that
/// waits again 3, 9 and 21 ms behind its send. Returns the refused GETs, and the served ones that took their place
/// behind the second repeat.
fn asked_at(
    hundredths: u64,
    (places, clients): (u32, u16),
    read_us: RangeInclusive<u64>,
    asked: u32,
) -> (u32, u32) {
    const SLOTS: u16 = 128;
    let own = (places / u32::from(clients)).div_ceil(2);
    let common = places - own * u32::from(clients);
    let config = ServeConfig {
        slots: u32::from(SLOTS),
        replies: u32::from(SLOTS),
        ..CONFIG
    };
    let mut budget = EngineBudget::new(1 << 24);
    let table = RequestTable::new(places, clients, own + common);
    let requests = Requests::new(table, config.slots, &mut budget).expect("the namespace");
    let reads = (1, 0, places, (own, common));
    let serve = ServeCore::new(config, &requests, 128, 0, reads, &mut budget).expect("the core");
    let mut core: Core<Chunk> = Core { serve, requests };
    let mut rng = SplitMix64::new(765);
    let (first, last) = read_us.into_inner();
    // A client's part of the load, as the mean time between two of its GETs.
    let carried_us = (first + last) as f64 / 2.0 / f64::from(places);
    let gap_us = carried_us * f64::from(clients) * 100.0 / hundredths as f64;
    let gap = |rng: &mut SplitMix64| {
        let share = ((rng.next_u64() >> 11) + 1) as f64 / (1_u64 << 53) as f64;
        (-share.ln() * gap_us) as u64
    };
    let mut next = BinaryHeap::new();
    for client in 0..clients {
        next.push(Reverse((1 + gap(&mut rng), Next::Asks(client))));
    }
    // A wire slot's GET: its header, its send, and its record once it reads.
    let mut open: BTreeMap<(u16, u16), (Header, u64, Option<RequestId>)> = BTreeMap::new();
    let (mut generation, mut refused, mut late) = (0, 0, 0);
    while let Some(Reverse((now, step))) = next.pop() {
        let offered = match step {
            Next::Asks(client) => {
                if generation == u64::from(asked) {
                    continue;
                }
                next.push(Reverse((now + gap(&mut rng), Next::Asks(client))));
                let free = |slot: &u16| !open.contains_key(&(client, *slot));
                let slot = (0..SLOTS).find(free).expect("premise: a free wire slot");
                generation += 1;
                let get = Header {
                    remaining_ms: 2_000,
                    ..get(slot, generation, 1)
                };
                open.insert((client, slot), (get, now, None));
                Some((client, slot))
            }
            Next::Repeats(client, slot, of) => {
                let waits = open.get(&(client, slot));
                let waits = waits.is_some_and(|(get, _, read)| read.is_none() && get.request == of);
                waits.then_some((client, slot))
            }
            Next::ReadEnds(client, slot) => {
                let (.., read) = open.remove(&(client, slot)).expect("an open GET");
                let read = read.expect("a GET that reads");
                core.read_done(read, ReadEnd::Failed(Status::DeviceError), now);
                None
            }
        };
        let mut started = Vec::new();
        if let Some((client, slot)) = offered {
            let by = Admitted {
                peer: PeerId(client),
                caps: Caps {
                    slots: config.slots,
                    window: 1,
                },
                ..session(1)
            };
            let (get, sent, _) = open[&(client, slot)];
            match core.take_get(by, &get, now) {
                GetOutcome::Read { id, .. } => started.push((client, slot, id)),
                GetOutcome::Waiting => {
                    let due = [3_000, 9_000, 21_000].map(|behind| sent + behind);
                    let due = due.into_iter().find(|due| *due > now);
                    let due = due.expect("the third repeat ends the wait");
                    next.push(Reverse((due, Next::Repeats(client, slot, get.request))));
                }
                outcome => {
                    assert_eq!(outcome, PRESSED);
                    open.remove(&(client, slot));
                    refused += 1;
                }
            }
        }
        poll(&mut core, now);
        core.release_at(now, |_| true);
        while let Some((id, PeerId(client), ..)) = core.take_woken() {
            let bound = |slot: &u16| {
                let slot = core.requests.slot(PeerId(client), *slot);
                slot.is_some_and(|slot| slot.active == Some(id))
            };
            let slot = (0..SLOTS).find(bound).expect("a woken GET is bound");
            late += u32::from(now > open[&(client, slot)].1 + 9_000);
            started.push((client, slot, id));
        }
        for (client, slot, id) in started {
            core.read_started(id);
            open.get_mut(&(client, slot)).expect("an open GET").2 = Some(id);
            let end = now + first + rng.below(last - first + 1);
            next.push(Reverse((end, Next::ReadEnds(client, slot))));
        }
    }
    core.check_indexes();
    (refused, late)
}

/// The loads that the sizing page tells a person to plan by. An owner on `ebs`, at each count of places that its plan
/// takes and with the most clients that it admits, refuses at most one GET in 10,000 at nine tenths of what its places
/// carry. An owner on `hdd` with up to five clients does so at 0.65 of it. At nine tenths it goes past that bound: its
/// reads take four times as long, so a line behind its 8 places outlasts the client's third repeat. With eight clients
/// each holds one place and none is common, so it goes past the bound at 0.3 as well. An owner that ended each wait at
/// the second repeat would go past it at 0.65.
#[test]
fn an_owner_refuses_one_get_in_10_000_at_most_up_to_the_load_to_plan_for() {
    const ASKED: u32 = 100_000;
    const BOUND: u32 = ASKED / 10_000;
    let places = AttachShape::facts(DeviceKind::Hdd).reads;
    assert_eq!(places, Some(8), "premise: the places of an `hdd` owner");
    let (volume, disk) = (1_000..=3_000, 4_000..=12_000);
    for owner in [(8, 4), (61, 32), (128, 48)] {
        let (refused, _) = asked_at(90, owner, volume.clone(), ASKED);
        assert!(refused <= BOUND, "`ebs` {owner:?}: {refused}");
    }
    for clients in [4, 5] {
        let (refused, late) = asked_at(65, (8, clients), disk.clone(), ASKED);
        assert!(refused <= BOUND, "`hdd`, {clients} clients: {refused}");
        assert!(
            late > BOUND,
            "`hdd`, {clients} clients: {late} behind the second repeat"
        );
    }
    for (hundredths, clients) in [(90, 4), (30, 8)] {
        let (refused, _) = asked_at(hundredths, (8, clients), disk.clone(), ASKED);
        assert!(
            refused > BOUND,
            "`hdd`, {clients} clients at {hundredths}: {refused}"
        );
    }
}
