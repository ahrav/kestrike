use crate::failover::serving::{Cause, Event};
use crate::storage::device::sim::Fault;
use crate::storage::device::{CommandToken, DeviceStatus};
use crate::storage::owner_fixture::last_read;
use crate::storage::store_tests::seeded_under;
use crate::storage::{CacheVersion, Crc32c, WorkBudget};

use super::datagram::{HEADER_LEN, PeerId};
use super::fetch::Outcome;
use super::frame::{Header, Kind, Status, parse};
use super::geometry::FragmentGeometry;
use super::owner::{OwnerConfig, OwnerError};
use super::owner_drain_tests::{invalidated, wire_invalidate};
use super::owner_tests::{OWNER, PRINCIPALS, RECEIPT_TURNS, client_config, key, payload};
use super::parked::{PLANT, Plant};
use super::put_tests::{Scene, fenced_coverage, request, scene_with};
use super::requests::RequestId;
use super::reserve_tests::started;
use super::session::Caps;
use super::upload::UploadOutcome;
use super::window_tests::cancel_frame;

const COMMON: OwnerConfig = OwnerConfig {
    caps: Caps {
        slots: 4,
        ..OWNER.caps
    },
    request_slots: 6,
    peer_requests: 2,
    peer_put_reserve: 1,
    common_gets: 2,
    ..OWNER
};

const LONG_US: u64 = 30_000_000;

fn rounds(scene: &mut Scene<'_, '_>, rounds: u64) {
    for _ in 0..rounds {
        for client in &mut scene.clients {
            let _ = client.poll(scene.turn * 100);
        }
        scene.turns(1);
    }
}

fn ask(scene: &mut Scene<'_, '_>, peer: usize, wait_us: u64) -> (RequestId, Option<CommandToken>) {
    ask_for(scene, peer, 1, wait_us)
}

fn ask_for(
    scene: &mut Scene<'_, '_>,
    peer: usize,
    name: u8,
    wait_us: u64,
) -> (RequestId, Option<CommandToken>) {
    let before = last_read(&scene.control);
    let now = scene.turn * 100;
    let id = scene.clients[peer].get(key(name), 0, 1 << 20, now, wait_us);
    let id = id.expect("a session of four slots holds the GET");
    for _ in 0..3 {
        let _ = scene.clients[peer].poll(scene.turn * 100);
        scene.polls(1);
    }
    let read = last_read(&scene.control).filter(|read| Some(*read) != before);
    if let Some(read) = read {
        scene.control.hold(read);
    }
    (id, read)
}

fn gets(scene: &Scene<'_, '_>, peer: u16) -> u32 {
    let census = scene.owner.peer_census(PeerId(peer));
    census.active + census.draining
}

fn refused(scene: &mut Scene<'_, '_>, peer: usize, id: RequestId) -> bool {
    // The third repeat ends a wait, and the client sends it seven of its first intervals behind the GET.
    for _ in 0..7 * client_config(peer).fetch.retry_us / 100 + 9 {
        if scene.clients[peer].outcome(id).is_none() {
            let _ = scene.clients[peer].poll(scene.turn * 100);
            scene.polls(1);
        }
    }
    let end = scene.clients[peer].outcome(id);
    end == Some(Outcome::Pressure(Status::RequestPressure)) && scene.clients[peer].retire(id)
}

type Held = Vec<(RequestId, CommandToken)>;

fn release(scene: &Scene<'_, '_>, held: &Held) {
    for (_, read) in held {
        scene.control.release(*read);
    }
}

fn over_the_rest(wait_us: u64, plant: Plant, body: impl FnOnce(&mut Scene<'_, '_>, &Held)) {
    over_the_rest_of(1, wait_us, plant, body);
}

fn over_the_rest_of(
    name: u8,
    wait_us: u64,
    plant: Plant,
    body: impl FnOnce(&mut Scene<'_, '_>, &Held),
) {
    scene_with(COMMON, &PRINCIPALS, |mut scene| {
        for peer in [0, 1] {
            let template = scene.template_id(peer);
            scene.clients[peer].cancel(template);
            let _ = scene.clients[peer].poll(scene.turn * 100);
            scene.nets[peer].borrow_mut().clear(1);
            assert!(scene.clients[peer].retire(template));
        }
        if name != 1 {
            uploaded(&mut scene, name, 0, &payload(12_000, u64::from(name)));
        }
        PLANT.set(plant);
        let mut held = Vec::new();
        for _ in 0..3 {
            let (id, read) = ask_for(&mut scene, 0, name, wait_us);
            held.push((id, read.expect("an admitted GET starts its read")));
        }
        let (fourth, read) = ask(&mut scene, 0, LONG_US);
        assert_eq!((gets(&scene, 0), scene.owner.common_held()), (3, 2));
        assert!(refused(&mut scene, 0, fourth) && read.is_none());
        assert_eq!(scene.owner.serve_report().refused_pressure.peer, 1);
        body(&mut scene, &held);
        PLANT.set(Plant::None);
    });
}

fn after(wait_us: u64, plant: Plant, road: fn(&mut Scene<'_, '_>, &Held)) -> (u32, usize) {
    let mut seen = None;
    over_the_rest(wait_us, plant, |scene, held| {
        road(scene, held);
        assert_eq!(
            gets(scene, 0),
            0,
            "premise: the records of peer 0 are released"
        );
        let asked: Vec<_> = (0..3).map(|_| ask(scene, 1, LONG_US)).collect();
        let admitted = gets(scene, 1);
        let refusals = asked.iter().filter(|(id, _)| refused(scene, 1, *id));
        seen = Some((admitted, refusals.count()));
        for read in asked.iter().filter_map(|(_, read)| *read) {
            scene.control.release(read);
        }
        rounds(scene, 40);
    });
    seen.expect("the scene ran")
}

fn each_place_comes_back(wait_us: u64, road: fn(&mut Scene<'_, '_>, &Held)) {
    assert_eq!(after(wait_us, Plant::None, road), (3, 0));
    assert_eq!(
        after(wait_us, Plant::CommonKept, road),
        (1, 2),
        "a release that keeps its common place leaves peer 1 its own place alone"
    );
}

fn ends(scene: &mut Scene<'_, '_>, held: &Held) -> Vec<Outcome> {
    let mut ended = Vec::new();
    for (id, _) in held {
        while scene.clients[0].take(*id).is_some() {}
        ended.extend(scene.clients[0].outcome(*id));
    }
    ended
}

#[test]
fn a_common_place_comes_back_behind_a_reply_on_the_wire() {
    each_place_comes_back(LONG_US, |scene, held| {
        release(scene, held);
        for _ in 0..20 {
            rounds(scene, 1);
            ends(scene, held);
        }
        assert_eq!(ends(scene, held), [Outcome::Complete; 3]);
        rounds(scene, RECEIPT_TURNS);
    });
}

#[test]
fn a_common_place_comes_back_behind_a_read_that_fails() {
    each_place_comes_back(LONG_US, |scene, held| {
        for (_, read) in held {
            let fault = Fault::Status(DeviceStatus::Kernel(-5));
            scene.control.fault(*read, fault);
        }
        release(scene, held);
        rounds(scene, 20);
        assert_eq!(ends(scene, held), [Outcome::Failed(Status::DeviceError); 3]);
    });
}

#[test]
fn a_common_place_comes_back_once_the_read_of_an_expired_get_returns() {
    each_place_comes_back(5_000, |scene, held| {
        rounds(scene, 80);
        assert_eq!(ends(scene, held).len(), 3, "each GET ended at its deadline");
        let kept = (gets(scene, 0), scene.owner.common_held());
        assert_eq!(kept, (3, 2), "the device still holds each read");
        release(scene, held);
        rounds(scene, 20);
    });
}

#[test]
fn a_common_place_comes_back_behind_a_cancel() {
    each_place_comes_back(LONG_US, |scene, held| {
        for (id, _) in held {
            scene.clients[0].cancel(*id);
        }
        rounds(scene, 4);
        release(scene, held);
        rounds(scene, 20);
    });
}

#[test]
fn a_common_place_comes_back_behind_a_dead_session() {
    each_place_comes_back(LONG_US, |scene, held| {
        scene.open(0);
        assert_eq!(gets(scene, 0), 3, "the device still holds each read");
        release(scene, held);
        rounds(scene, 20);
    });
}

#[test]
fn a_stopped_owner_ends_with_no_common_place_held() {
    let stopped = |plant| {
        let mut left = None;
        over_the_rest(LONG_US, plant, |scene, held| {
            scene.owner.close(scene.turn * 100);
            release(scene, held);
            rounds(scene, 40);
            left = Some((scene.live(), scene.owner.common_held()));
        });
        left.expect("the scene ran")
    };
    assert_eq!(stopped(Plant::None), (0, 0));
    assert_eq!(stopped(Plant::CommonKept), (0, 2));
}

#[test]
fn a_session_opened_ahead_of_the_end_of_the_last_one_s_gets_counts_no_common_place_twice() {
    over_the_rest(LONG_US, Plant::None, |scene, held| {
        scene.open(0);
        for (id, _) in held {
            assert!(scene.clients[0].outcome(*id).is_some() && scene.clients[0].retire(*id));
        }
        let next: Vec<_> = (0..3).map(|_| ask(scene, 0, LONG_US)).collect();
        assert_eq!(
            (gets(scene, 0), scene.owner.common_held()),
            (3, 2),
            "the last session's reads hold the places while the next session's GETs wait"
        );
        let (own, _) = ask(scene, 1, LONG_US);
        let (past, _) = ask(scene, 1, LONG_US);
        assert!(refused(scene, 1, past), "both common places are held");
        release(scene, held);
        rounds(scene, 2);
        assert_eq!(
            (gets(scene, 0), gets(scene, 1), scene.owner.common_held()),
            (3, 1, 2),
            "each waiting GET takes the place that a released one leaves"
        );
        for _ in 0..40 {
            for read in scene.control.held() {
                scene.control.release(read.token);
            }
            rounds(scene, 1);
            for (peer, ids) in [(0, &next), (1, &vec![(own, None)])] {
                for (id, _) in ids {
                    while scene.clients[peer].take(*id).is_some() {}
                }
            }
        }
        rounds(scene, RECEIPT_TURNS);
        let ends = next.iter().map(|(id, _)| scene.clients[0].outcome(*id));
        assert_eq!(ends.collect::<Vec<_>>(), [Some(Outcome::Complete); 3]);
        assert_eq!((scene.live(), scene.owner.common_held()), (0, 0));
    });
}

#[test]
fn start_refuses_common_gets_that_would_take_a_peer_s_own_place_or_a_put_s_and_admits_the_exact_fit()
 {
    assert_eq!(started(COMMON), Ok(()));
    let unreserved = OwnerConfig {
        request_slots: 8,
        peer_put_reserve: 0,
        ..COMMON
    };
    let common = |request_slots, common_gets| OwnerConfig {
        request_slots,
        common_gets,
        ..COMMON
    };
    assert_eq!(started(common(5, 1)), Ok(()));
    for config in [common(6, 3), common(5, 2), common(6, u32::MAX), unreserved] {
        assert_eq!(
            started(config),
            Err((OwnerError::CommonGets, true)),
            "{config:?}"
        );
    }
}

fn held_of(scene: &Scene<'_, '_>) -> (u32, u32, u32) {
    (gets(scene, 0), gets(scene, 1), scene.owner.common_held())
}

fn given_up(scene: &Scene<'_, '_>) -> u64 {
    scene.owner.serve_report().given_up
}

fn finished(scene: &mut Scene<'_, '_>, held: &[(RequestId, CommandToken)]) {
    for (_, read) in held {
        scene.control.release(*read);
        for _ in 0..2 {
            scene.turns(1);
            for later in scene.control.held() {
                scene.control.hold(later.token);
            }
        }
    }
}

fn refusals(scene: &Scene<'_, '_>) -> u64 {
    scene.owner.serve_report().refused_pressure.peer
}

fn past(scene: &mut Scene<'_, '_>) -> bool {
    let before = refusals(scene);
    let (id, _) = ask(scene, 1, LONG_US);
    refused(scene, 1, id) && refusals(scene) == before + 1
}

#[test]
fn a_get_that_finds_no_place_takes_a_finished_hit_s_common_place_and_no_running_one_s() {
    over_the_rest(LONG_US, Plant::None, |scene, held| {
        finished(scene, &held[..1]);
        assert_eq!(held_of(scene), (3, 0, 2), "a finished hit keeps its place");
        let own = ask(scene, 1, LONG_US);
        let common = ask(scene, 1, LONG_US);
        assert_eq!(
            (common.1, scene.owner.serve_report().waited),
            (None, 2),
            "the hit's datagram is on the wire"
        );
        assert_eq!((held_of(scene), given_up(scene)), ((3, 1, 2), 0));
        let _ = scene.clients[0].poll(scene.turn * 100);
        scene.polls(1);
        assert_eq!((held_of(scene), given_up(scene)), ((2, 2, 2), 1));
        assert_eq!(scene.owner.serve_report().woken, 1);
        for read in scene.control.held() {
            scene.control.hold(read.token);
        }
        assert!(past(scene), "peer 0's two other GETs still read");
        finished(scene, &held[1..]);
        let _ = scene.clients[0].poll(scene.turn * 100);
        let last = ask(scene, 1, LONG_US);
        assert_eq!((held_of(scene), given_up(scene)), ((1, 3, 2), 2));
        assert!(
            past(scene),
            "peer 0's last finished hit stands in its own place"
        );
        assert_eq!((held_of(scene), given_up(scene)), ((1, 3, 2), 2));
        rounds(scene, 2 * RECEIPT_TURNS);
        assert_eq!(ends(scene, held), [Outcome::Complete; 3]);
        assert_eq!(
            held_of(scene),
            (0, 3, 2),
            "the receipts behind the two given-up places free no place again"
        );
        let others = [own.0, common.0, last.0];
        assert_eq!(
            taken(scene, 1, &others, &[]),
            vec![complete(&payload(1_000, 1)); 3]
        );
        assert_eq!((scene.live(), scene.owner.common_held()), (0, 0));
    });
}

#[test]
fn a_get_behind_its_client_s_running_reads_is_served_once_one_of_them_returns() {
    over_the_rest(LONG_US, Plant::None, |scene, held| {
        let counts = |scene: &Scene<'_, '_>| {
            let report = scene.owner.serve_report();
            (report.waited, report.woken, report.refused_pressure.peer)
        };
        assert_eq!(counts(scene), (1, 0, 1), "premise: no read of three ended");
        let (fifth, read) = ask(scene, 0, LONG_US);
        assert_eq!((counts(scene), read), ((2, 0, 1), None));
        let served = taken(scene, 0, &[held[0].0, fifth], &held[1..]);
        assert_eq!(served, vec![complete(&payload(1_000, 1)); 2]);
        assert_eq!(counts(scene), (2, 1, 1));
        let rest = taken(scene, 0, &[held[1].0, held[2].0], &[]);
        assert_eq!(rest, vec![complete(&payload(1_000, 1)); 2]);
        rounds(scene, RECEIPT_TURNS);
        assert_eq!((scene.live(), scene.owner.common_held()), (0, 0));
    });
}

/// Runs `change` while a GET waits for a place and its client's first repeat has joined the wait, then lets one read of
/// its client return. Returns the GET's end, its bytes and whether the owner started a read behind `change`.
fn behind_a_joined_repeat(change: Change) -> (Option<Outcome>, Vec<u8>, bool) {
    let mut seen = None;
    over_the_rest(LONG_US, Plant::None, |scene, held| {
        let (fifth, read) = ask(scene, 0, LONG_US);
        let wire = scene.clients[0].get_wire(fifth).expect("the GET's wire id");
        let repeat = asked_again(scene, wire);
        scene.nets[0].borrow_mut().inject(1, &repeat);
        scene.turns(1);
        let report = scene.owner.serve_report();
        assert_eq!(
            (report.waited, report.woken, report.refused_pressure.peer),
            (2, 0, 1),
            "premise: the repeat joined the wait"
        );
        assert_eq!(read, None, "premise: the GET waits");
        change(scene);
        let before = last_read(&scene.control);
        let mut ends = taken(scene, 0, &[fifth], &held[1..]);
        let (end, bytes) = ends.remove(0);
        seen = Some((end, bytes, last_read(&scene.control) != before));
    });
    seen.expect("the scene ran")
}

/// Peer 1 invalidates key 1 on the wire, and the owner acknowledges it behind its page write.
fn invalidated_by_another_client(scene: &mut Scene<'_, '_>) {
    let store = seeded_under(scene.owner.tenure());
    let (fencing, mut client) = fenced_coverage(&store, scene.owner.tenure());
    scene.owner.install_coverage(fencing).unwrap();
    let asked = wire_invalidate(scene, 1, 1);
    let mut covered = Vec::new();
    let written = scene.owner.cover_pending(&mut client, &mut covered, 0);
    assert_eq!((written, covered.len()), (Ok(()), 1), "premise");
    scene.turns(4);
    assert_eq!(invalidated(scene), [asked.request], "premise: acknowledged");
}

/// A GET that waits looks its key up when it takes its place: one whose key an INVALIDATE removed during the wait ends
/// `Missing` with no read, and with no INVALIDATE it reads its object. An owner that kept the object it found at the
/// GET's first frame would send bytes that another client was told are gone.
#[test]
fn a_waiting_get_misses_a_key_whose_invalidate_was_acknowledged_behind_its_joined_repeat() {
    let (end, bytes) = complete(&payload(1_000, 1));
    assert_eq!(behind_a_joined_repeat(|_| {}), (end, bytes, true));
    assert_eq!(
        behind_a_joined_repeat(invalidated_by_another_client),
        (Some(Outcome::Missing), Vec::new(), false)
    );
}

/// An owner whose serving window ends, whose shard goes to another owner, or that closes, while a GET waits starts no
/// read for that GET and sends its client no byte when a place comes free.
#[test]
fn an_owner_that_stops_serving_during_a_wait_starts_no_read_for_the_waiting_get() {
    let expired = |scene: &mut Scene<'_, '_>| {
        let now_us = scene.turn * 100;
        let _ = (scene.owner).authority_event(Event::Expire { now: 0 }, now_us);
    };
    let flipped = |scene: &mut Scene<'_, '_>| {
        let now_us = scene.turn * 100;
        let _ = (scene.owner).authority_event(Event::Withdraw(Cause::Flipped), now_us);
    };
    let closed = |scene: &mut Scene<'_, '_>| {
        let _ = scene.owner.close(scene.turn * 100);
    };
    for (road, change) in [
        ("expired", expired as Change),
        ("flipped", flipped),
        ("closed", closed),
    ] {
        assert_eq!(
            behind_a_joined_repeat(change),
            (None, Vec::new(), false),
            "{road}"
        );
    }
}

/// A GET that waits ends at its own deadline once its client sends nothing more: a place that comes free behind the
/// deadline starts no read for it, the owner sends it no answer, and the client's next GET takes its slot and reads. An
/// owner that kept the expired GET in its line would read the object for a client that has given it up.
#[test]
fn a_waiting_get_whose_client_falls_silent_ends_at_its_deadline_and_leaves_its_slot() {
    const WAIT_US: u64 = 12_000;
    over_the_rest(LONG_US, Plant::None, |scene, held| {
        let (fifth, read) = ask(scene, 0, WAIT_US);
        let sent = scene.turn;
        let wire = scene.clients[0].get_wire(fifth).expect("the GET's wire id");
        let repeat = asked_again(scene, wire);
        scene.nets[0].borrow_mut().inject(1, &repeat);
        scene.turns(1);
        let counts = |scene: &Scene<'_, '_>| {
            let report = scene.owner.serve_report();
            (report.waited, report.woken, report.refused_pressure.peer)
        };
        let waits = (2, 0, 1);
        assert_eq!((counts(scene), read), (waits, None), "premise: it waits");
        while scene.turn <= sent + WAIT_US / 100 {
            scene.turns(1);
        }
        let before = last_read(&scene.control);
        (scene.control).fault(held[0].1, Fault::Status(DeviceStatus::Kernel(-5)));
        scene.control.release(held[0].1);
        scene.turns(4);
        assert_eq!(gets(scene, 0), 2, "premise: a place came free");
        assert_eq!((counts(scene), last_read(&scene.control)), (waits, before));
        assert!(
            answers(scene, wire).is_empty(),
            "no answer to a GET past its deadline"
        );
        let _ = scene.clients[0].poll(scene.turn * 100);
        assert!(
            scene.clients[0].retire(fifth),
            "premise: the client's own deadline ended its GET"
        );
        let next = ask(scene, 0, LONG_US);
        assert!(next.1.is_some(), "the client's next GET reads at once");
        assert_eq!(counts(scene), waits, "and it waited for nothing");
    });
}

#[test]
fn a_get_takes_the_place_of_one_that_ended_behind_an_earlier_frame_of_the_same_turn() {
    for receipt in [false, true] {
        scene_with(COMMON, &PRINCIPALS, |mut scene| {
            let offer = |scene: &mut Scene<'_, '_>, slot, generation| {
                let get = scene.get(0, request(slot, generation), 1);
                scene.inject(0, &get);
            };
            offer(&mut scene, 0, 1);
            scene.turns(6);
            let sent = scene.sent(0);
            let [answer] = sent[..] else {
                panic!("premise: the first GET's one fragment left: {sent:?}");
            };
            for slot in [1, 2] {
                offer(&mut scene, slot, 1);
            }
            scene.polls(2);
            let cancel = cancel_frame(&mut scene, 0, request(1, 1));
            scene.inject(0, &cancel);
            scene.polls(2);
            let seen = |scene: &Scene<'_, '_>| {
                let report = scene.owner.serve_report();
                let census = scene.owner.peer_census(PeerId(0));
                let waits = (report.waited, report.refused_pressure.peer);
                (report.requests, waits, (census.active, census.draining))
            };
            let (admitted, ..) = seen(&scene);
            assert_eq!(seen(&scene), (admitted, (0, 0), (2, 1)), "premise");
            offer(&mut scene, 2, 1);
            if receipt {
                let ack = Header {
                    kind: Kind::Ack,
                    allocation: answer.allocation,
                    total: answer.total,
                    metadata_len: answer.metadata_len,
                    body_len: answer.body_len,
                    index: answer.count,
                    count: answer.count,
                    remaining_ms: 0,
                    ..scene.get(0, request(0, 1), 1)
                };
                scene.inject(0, &ack);
                offer(&mut scene, 3, 1);
            } else {
                offer(&mut scene, 0, 2);
            }
            scene.polls(1);
            let report = scene.owner.serve_report();
            assert_eq!(
                (report.completed, report.superseded),
                if receipt { (1, 0) } else { (0, 1) }
            );
            assert_eq!(
                seen(&scene),
                (admitted + 1, (0, 0), (2, 1)),
                "receipt: {receipt}"
            );
            scene.turns(20);
        });
    }
}

#[test]
fn a_turn_asks_the_draining_records_once_for_its_get_frames_and_again_behind_an_end() {
    for (ends, asks) in [(false, 2 + 2), (true, 2 + 3 + 3)] {
        over_the_rest(LONG_US, Plant::None, |scene, held| {
            let (own, _) = ask(scene, 1, LONG_US);
            for (id, _) in &held[..2] {
                scene.clients[0].cancel(*id);
            }
            let _ = scene.clients[0].poll(scene.turn * 100);
            scene.polls(2);
            let census = scene.owner.peer_census(PeerId(0));
            assert_eq!((census.active, census.draining), (1, 2), "premise");
            let now = scene.turn * 100;
            let get = |scene: &mut Scene<'_, '_>| {
                let id = scene.clients[1].get(key(1), 0, 1 << 20, now, LONG_US);
                assert!(id.is_ok(), "premise: a free slot");
                let _ = scene.clients[1].poll(now);
            };
            get(scene);
            if ends {
                scene.clients[1].cancel(own);
                let _ = scene.clients[1].poll(now);
            }
            get(scene);
            let before = (scene.owner.release_asks(), scene.owner.report().get_frames);
            scene.polls(1);
            let after = (scene.owner.release_asks(), scene.owner.report().get_frames);
            assert_eq!((after.0 - before.0, after.1 - before.1), (asks, 2));
            scene.owner.close(scene.turn * 100);
            release(scene, held);
            for read in scene.control.held() {
                scene.control.release(read.token);
            }
            rounds(scene, 40);
        });
    }
}

fn taken(
    scene: &mut Scene<'_, '_>,
    peer: usize,
    asked: &[RequestId],
    reading: &[(RequestId, CommandToken)],
) -> Vec<(Option<Outcome>, Vec<u8>)> {
    let mut seen = vec![(None, Vec::new()); asked.len()];
    for _ in 0..8 + RECEIPT_TURNS {
        for read in scene.control.held() {
            if reading.iter().all(|(_, kept)| *kept != read.token) {
                scene.control.release(read.token);
            }
        }
        let _ = scene.clients[peer].poll(scene.turn * 100);
        scene.turns(1);
        for (id, (end, bytes)) in asked.iter().zip(&mut seen) {
            while let Some(fragment) = scene.clients[peer].take(*id) {
                bytes.extend_from_slice(fragment.bytes());
            }
            *end = scene.clients[peer].outcome(*id);
        }
    }
    seen
}

type Change = fn(&mut Scene<'_, '_>);

fn get_frames(bytes: &[u8]) -> Vec<&[u8]> {
    let crc = Crc32c::detect();
    let get = |frame: &&[u8]| {
        parse(crc, frame, false).is_ok_and(|frame| frame.header().kind == Kind::Get)
    };
    bytes.chunks(HEADER_LEN).filter(get).collect()
}

fn drop_gets(scene: &Scene<'_, '_>) {
    let mut net = scene.nets[0].borrow_mut();
    net.retain(1, |bytes| get_frames(bytes).is_empty());
}

fn uploaded(scene: &mut Scene<'_, '_>, name: u8, version: u64, object: &[u8]) {
    let now = scene.turn * 100;
    let id = scene.clients[0].put(key(name), CacheVersion(version), now, 2_000_000);
    let id = id.expect("the session holds the PUT");
    let (mut prepared, mut supplied, mut count) = (false, 0, 1);
    for _ in 0..200 {
        let now = scene.turn * 100;
        let client = &mut scene.clients[0];
        if !prepared {
            prepared = client.prepare(id, 0, object.len() as u32, 60_000).is_ok();
        } else if supplied < count
            && let Some(first) = client.put_first(id)
        {
            let total = object.len() as u64;
            count = FragmentGeometry::cut_fragments(first, total) as u32;
            let range = FragmentGeometry::cut_fragment(first, supplied, total);
            let piece = &object[range.start as usize..range.end as usize];
            supplied += u32::from(client.supply(id, supplied, piece).is_ok());
        }
        let _ = client.poll(now);
        drop_gets(scene);
        scene.turns(1);
        if let Some(outcome) = scene.clients[0].put_outcome(id) {
            assert_eq!(outcome, UploadOutcome::Published);
            assert!(scene.clients[0].retire(id));
            return;
        }
    }
    panic!("the upload of key {name} never ended");
}

fn given_up_at_rest(scene: &mut Scene<'_, '_>, held: &Held, order: &[usize]) {
    for at in order {
        finished(scene, &held[*at..=*at]);
        scene.nets[0].borrow_mut().clear(0);
    }
    let others = [(); 2].map(|()| ask_for(scene, 1, 5, LONG_US).0);
    assert_eq!((held_of(scene), given_up(scene)), ((2, 2, 2), 1));
    let reading = if order.is_empty() { &held[1..] } else { &[] };
    let read = taken(scene, 1, &others, reading);
    assert_eq!(read, vec![complete(&payload(900, 5)); 2]);
    assert_eq!(held_of(scene), (2, 0, 1), "peer 1's receipts are in");
}

fn repeats_behind(change: Change) -> Vec<(Option<Outcome>, Vec<u8>)> {
    let mut seen = Vec::new();
    over_the_rest(LONG_US, Plant::None, |scene, held| {
        uploaded(scene, 5, 0, &payload(900, 5));
        given_up_at_rest(scene, held, &[1, 0, 2]);
        change(scene);
        let asked: Vec<_> = held.iter().map(|(id, _)| *id).collect();
        seen = vec![(None, Vec::new()); 3];
        for _ in 0..40 {
            for (all, (end, bytes)) in seen.iter_mut().zip(taken(scene, 0, &asked, &[])) {
                all.0 = end;
                all.1.extend(bytes);
            }
        }
        assert_eq!(given_up(scene), 1);
        assert_eq!((scene.live(), scene.owner.common_held()), (0, 0));
    });
    seen
}

fn complete(object: &[u8]) -> (Option<Outcome>, Vec<u8>) {
    (Some(Outcome::Complete), object.to_vec())
}

fn removed(scene: &mut Scene<'_, '_>) {
    let mut budget = WorkBudget::new(1 << 12);
    let removed = scene.owner.invalidate(&key(1), 4, &mut budget);
    assert!(removed.is_ok());
}

fn replaced(scene: &mut Scene<'_, '_>) {
    uploaded(scene, 1, 1, &payload(1_100, 7));
}

#[test]
fn a_lost_answer_of_a_given_up_hit_is_read_again_as_a_fresh_get() {
    let (first, next) = (payload(1_000, 1), payload(1_100, 7));
    let gone = (Some(Outcome::Missing), Vec::new());
    assert_eq!(repeats_behind(|_| {}), vec![complete(&first); 3]);
    for (change, read) in [(removed as Change, gone), (replaced, complete(&next))] {
        let seen = repeats_behind(change);
        assert_eq!(seen, [complete(&first), read, complete(&first)]);
    }
}

fn named(bytes: &[u8], wire: u64) -> bool {
    parse(Crc32c::detect(), bytes, false).is_ok_and(|frame| frame.header().request == wire)
}

fn answers(scene: &Scene<'_, '_>, wire: u64) -> Vec<Vec<u8>> {
    let mut answers = Vec::new();
    scene.nets[0].borrow_mut().retain(0, |bytes| {
        answers.extend(named(bytes, wire).then(|| bytes.to_vec()));
        !named(bytes, wire)
    });
    answers
}

fn repeated(scene: &Scene<'_, '_>, wire: u64) -> Option<Vec<u8>> {
    let mut repeat = None;
    scene.nets[0].borrow_mut().retain(1, |bytes| {
        let gets = get_frames(bytes);
        let of_wire = gets.iter().find(|frame| named(frame, wire));
        repeat = repeat.take().or(of_wire.map(|frame| frame.to_vec()));
        gets.is_empty()
    });
    repeat
}

fn asked_again(scene: &mut Scene<'_, '_>, wire: u64) -> Vec<u8> {
    for _ in 0..400 {
        let _ = scene.clients[0].poll(scene.turn * 100);
        if let Some(repeat) = repeated(scene, wire) {
            return repeat;
        }
        scene.turns(1);
    }
    panic!("premise: the client asks again");
}

fn at_a_late_answer(body: impl FnOnce(&mut Scene<'_, '_>, &Held, u64, &[u8], &[u8]) -> u32) {
    over_the_rest(LONG_US, Plant::None, |scene, held| {
        uploaded(scene, 5, 0, &payload(900, 5));
        let wire = 1;
        scene.control.release(held[0].1);
        scene.turns(2);
        let answer = answers(scene, wire);
        assert_eq!(answer.len(), 1, "premise: the first answer is on its way");
        given_up_at_rest(scene, held, &[]);
        let repeat = asked_again(scene, wire);
        assert_eq!(held_of(scene), (2, 0, 1));
        let rests = body(scene, held, wire, &answer[0], &repeat);
        let rest = taken(scene, 0, &[held[1].0, held[2].0], &[]);
        assert_eq!(rest, vec![complete(&payload(1_000, 1)); 2]);
        rounds(scene, 40);
        assert_eq!((scene.live(), scene.owner.common_held()), (rests, 0));
    });
}

#[test]
fn a_late_first_answer_and_the_repeat_s_answer_leave_the_client_one_of_the_two_whole() {
    let (first, next) = (payload(1_000, 1), payload(1_100, 7));
    let gone = (Some(Outcome::Missing), Vec::new());
    for (change, read) in [(removed as Change, gone), (replaced, complete(&next))] {
        for late_first in [true, false] {
            at_a_late_answer(|scene, held, wire, answer, repeat| {
                change(scene);
                scene.nets[0].borrow_mut().inject(1, repeat);
                scene.turns(3);
                let second = answers(scene, wire);
                assert_eq!(second.len(), 1, "premise: the repeat has its answer");
                let mut order = [answer, &second[0]];
                if !late_first {
                    order.reverse();
                }
                let id = held[0].0;
                let mut bytes = Vec::new();
                for frame in order {
                    scene.nets[0].borrow_mut().inject(0, frame);
                    scene.turns(1);
                    let _ = scene.clients[0].poll(scene.turn * 100);
                    while let Some(fragment) = scene.clients[0].take(id) {
                        bytes.extend_from_slice(fragment.bytes());
                    }
                }
                let seen = (scene.clients[0].outcome(id), bytes);
                let expected = if late_first {
                    complete(&first)
                } else {
                    read.clone()
                };
                assert_eq!(seen, expected, "late first: {late_first}");
                u32::from(late_first && read.0 == Some(Outcome::Complete))
            });
        }
    }
}

#[test]
fn a_repeat_whose_client_went_on_to_its_next_request_leaves_that_request_its_own_object() {
    for ahead in [true, false] {
        at_a_late_answer(|scene, held, wire, answer, repeat| {
            scene.nets[0].borrow_mut().inject(0, answer);
            scene.turns(1);
            let now = scene.turn * 100;
            let _ = scene.clients[0].poll(now);
            let id = held[0].0;
            while scene.clients[0].take(id).is_some() {}
            assert_eq!(scene.clients[0].outcome(id), Some(Outcome::Complete));
            assert!(scene.clients[0].retire(id));
            let next = scene.clients[0].get(key(5), 0, 1 << 20, now, LONG_US);
            let next = next.expect("a free slot");
            let _ = scene.clients[0].poll(now);
            let later = scene.nets[0].borrow().peek(1).expect("the next GET");
            scene.nets[0].borrow_mut().clear(1);
            let header = parse(Crc32c::detect(), &later, false).unwrap().header();
            assert_eq!(
                (header.request >> 48, header.key),
                (wire >> 48, key(5)),
                "premise: the next request takes the same wire slot"
            );
            let admitted = scene.owner.serve_report().requests;
            let frames: [&[u8]; 2] = if ahead {
                [repeat, &later]
            } else {
                [&later, repeat]
            };
            for frame in frames {
                scene.nets[0].borrow_mut().inject(1, frame);
                scene.turns(2);
            }

            assert_eq!(
                gets(scene, 0),
                3,
                "each admission counts in the client's share"
            );
            let mut bytes = Vec::new();
            for _ in 0..10 {
                let _ = scene.clients[0].poll(scene.turn * 100);
                scene.turns(1);
                while let Some(fragment) = scene.clients[0].take(next) {
                    bytes.extend_from_slice(fragment.bytes());
                }
            }
            let seen = (scene.clients[0].outcome(next), bytes);
            assert_eq!(seen, complete(&payload(900, 5)), "repeat ahead: {ahead}");
            let admitted = scene.owner.serve_report().requests - admitted;
            assert_eq!(admitted, 1 + u64::from(ahead), "repeat ahead: {ahead}");
            0
        });
    }
}

#[test]
fn a_repeat_behind_a_give_up_counts_in_its_client_s_share() {
    at_a_late_answer(|scene, held, wire, _, repeat| {
        let others = [(); 2].map(|()| ask(scene, 1, LONG_US).0);
        assert_eq!(
            held_of(scene),
            (2, 2, 2),
            "premise: running GETs hold every place"
        );
        let before = refusals(scene);
        scene.nets[0].borrow_mut().inject(1, repeat);
        scene.turns(2);
        assert_eq!((held_of(scene), refusals(scene)), ((2, 2, 2), before));
        for third in [0, 0, 1] {
            let again = asked_again(scene, wire);
            scene.nets[0].borrow_mut().inject(1, &again);
            scene.turns(2);
            assert_eq!(
                (held_of(scene), refusals(scene)),
                ((2, 2, 2), before + third)
            );
        }
        assert_eq!(answers(scene, wire).len(), 1);
        taken(scene, 1, &others, &held[1..]);
        let id = held[0].0;
        assert_eq!(scene.clients[0].outcome(id), None);
        scene.clients[0].cancel(id);
        0
    });
}

#[test]
fn a_finished_hit_of_two_fragments_keeps_its_place() {
    over_the_rest_of(6, LONG_US, Plant::None, |scene, held| {
        finished(scene, &held[..1]);
        assert_eq!(scene.sent(0).len(), 2, "premise: both fragments left");
        let own = ask(scene, 1, LONG_US);
        assert!(past(scene));
        assert_eq!((held_of(scene), given_up(scene)), ((3, 1, 2), 0));
        let asked: Vec<_> = held.iter().map(|(id, _)| *id).collect();
        taken(scene, 1, &[own.0], &held[1..]);
        for _ in 0..8 {
            taken(scene, 0, &asked, &[]);
        }
        assert_eq!(ends(scene, held), [Outcome::Complete; 3]);
    });
}
