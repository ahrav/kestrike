use crate::storage::device::sim::Fault;
use crate::storage::device::{CommandToken, DeviceStatus};
use crate::storage::owner_fixture::last_read;

use super::datagram::PeerId;
use super::fetch::Outcome;
use super::frame::Status;
use super::owner::{OwnerConfig, OwnerError};
use super::owner_tests::{OWNER, PRINCIPALS, RECEIPT_TURNS, key};
use super::parked::{PLANT, Plant};
use super::put_tests::{Scene, scene_with};
use super::requests::RequestId;
use super::reserve_tests::started;
use super::session::Caps;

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
    let before = last_read(&scene.control);
    let now = scene.turn * 100;
    let id = scene.clients[peer].get(key(1), 0, 1 << 20, now, wait_us);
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
    scene_with(COMMON, &PRINCIPALS, |mut scene| {
        for peer in [0, 1] {
            let template = scene.template_id(peer);
            scene.clients[peer].cancel(template);
            let _ = scene.clients[peer].poll(scene.turn * 100);
            scene.nets[peer].borrow_mut().clear(1);
            assert!(scene.clients[peer].retire(template));
        }
        PLANT.set(plant);
        let mut held = Vec::new();
        for _ in 0..3 {
            let (id, read) = ask(&mut scene, 0, wait_us);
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
