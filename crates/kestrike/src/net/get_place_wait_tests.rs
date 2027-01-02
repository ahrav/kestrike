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

#[test]
fn drawn_histories_keep_each_peer_s_counts_and_wait_by_them() {
    let mut totals = [0u64; 8];
    for seed in 0..64u64 {
        let mut rng = SplitMix64::new(seed);
        let mut core = placed(2, 1);
        let (mut epochs, mut generation, mut now) = ([4u64; 2], 0u64, 1u64);
        let mut live: BTreeMap<u64, (RequestId, u16, u16)> = BTreeMap::new();
        let mut bound: BTreeSet<u64> = BTreeSet::new();
        let mut held: BTreeSet<u64> = BTreeSet::new();
        let mut waiting: BTreeMap<(u16, u16), (Header, u64)> = BTreeMap::new();
        // The refused GETs, and those whose wait ended by their client's deadline.
        let (mut refused, mut timed_out, mut ticked) = (0u64, 0u64, 0u64);
        for _ in 0..600 {
            now += rng.below(900);
            let late = |due: u64| u64::from(due <= now);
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
                        timed_out += late(due);
                    }
                    let count = |of: u16| live.values().filter(|(_, peer, _)| *peer == of).count();
                    let past: usize = [0, 1].map(|of| count(of).saturating_sub(2)).iter().sum();
                    let place = count(peer) < 2 || past < 1;
                    let bounded = !place && !repeated;
                    let before = waiting.len();
                    waiting.retain(|(of, _), (_, due)| !bounded || *of != peer || *due > now);
                    totals[6] += (before - waiting.len()) as u64;
                    timed_out += (before - waiting.len()) as u64;
                    let waits = waiting.keys().filter(|(of, _)| *of == peer).count() as u32;
                    let room = waits < ending(&core, &bound, &live, peer);
                    let outcome = core.get(by, &asked, now);
                    if repeated {
                        waiting.remove(&(peer, slot));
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
                    if waiting.remove(&(peer, slot)).is_some() && status == Status::TimedOut {
                        timed_out += 1;
                        totals[7] += 1;
                    }
                }
                8 => {
                    generation += 1;
                    let begin = RequestId::from_wire(get(slot, generation, 1).request);
                    core.serve
                        .supersede(&mut core.requests, by.peer, begin, now);
                    core.requests.settle(by.peer, begin, None);
                    let left = waiting.remove(&(peer, slot));
                    timed_out += left.map_or(0, |(_, due)| late(due));
                }
                9 if rng.below(6) == 0 => {
                    core.retire_peer(by.peer, now);
                    epochs[usize::from(peer)] += 1;
                    waiting.retain(|(of, _), (_, due)| {
                        timed_out += u64::from(*of == peer) * late(*due);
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
                    core.release_at(now, |id| !held.contains(&id.wire()));
                    let table = core.requests();
                    live.retain(|_, (id, ..)| table.get(*id).is_some());
                    while let Some((id, of, _, due)) = core.take_woken() {
                        let bound =
                            |slot: &u16| core.requests.slot(of, *slot).unwrap().active == Some(id);
                        let slot = (0..8).find(bound).expect("a woken GET is bound");
                        let kept = waiting.remove(&(of.0, slot));
                        assert_eq!(kept.map(|(_, due)| due), Some(due), "seed {seed}");
                        live.insert(id.wire(), (id, of.0, slot));
                        totals[4] += 1;
                    }
                    waiting.retain(|(of, slot), (_, due)| {
                        let kept = core.serve.waits_at(PeerId(*of), *slot);
                        assert!(
                            kept || *due <= now,
                            "seed {seed}: a waiting GET left unserved"
                        );
                        totals[5] += u64::from(!kept);
                        timed_out += u64::from(!kept);
                        kept
                    });
                }
            }
            core.check_indexes();
            let past = waiting.values().filter(|(_, due)| *due <= ticked).count() as u64;
            assert_eq!(
                core.report().refused_pressure.peer,
                refused + timed_out + past,
                "seed {seed}: the GETs refused and those that waited until their deadline"
            );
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
        core.report().refused_pressure.peer
    });
    assert_eq!(counted, [1, 2], "the deadline ends the wait");
    assert_eq!(ask(&mut core, 3, 1_007), (GetOutcome::Waiting, 1));
    let counted = core.report().refused_pressure.peer;
    assert_eq!(
        counted, 2,
        "the cell that the next GET frees counts no more"
    );
    assert!(core.serve.waits_at(PeerId(0), 3));
}
