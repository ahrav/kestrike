//! An owner states each GET it refused `RequestPressure`, and each GET that waited for a place until its client's deadline, under one of six causes. Every scene drives one cause through received frames and reads zero under the other five.

use super::fetch::Outcome;
use super::frame::{Header, Kind, Status};
use super::owner::OwnerConfig;
use super::owner_entry_tests::entry;
use super::owner_tenure_tests::{observe, token};
use super::owner_tests::{FOUR_SLOTS, OWNER, PRINCIPALS};
use super::pace::Shaper;
use super::parked::FollowConfig;
use super::parked_tests::{self, NAME, open_upload};
use super::put_tests::{Scene, request, scene, scene_with};
use super::requests::GENERATION_LIMIT;
use super::session::Caps;
use super::window_tests::cancel_frame;
use crate::failover::report::{GetRefusals, Observed};
use crate::host::serve::refusal_line;

const HELD: u8 = 1;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Causes {
    busy: u32,
    peer: u32,
    table: u32,
    reads: u32,
    deadline: u32,
    followers: u32,
}

const THREE_PLACES: OwnerConfig = OwnerConfig {
    caps: Caps {
        slots: 3,
        ..OWNER.caps
    },
    request_slots: 6,
    peer_requests: 3,
    ..OWNER
};

/// What the owner's line and its entry of the host report state of the GETs it refused.
type Stated = (Option<String>, GetRefusals);

/// What the line and the entry state now.
fn read(scene: &mut Scene<'_, '_>) -> Stated {
    let line = refusal_line(&scene.owner);
    let exhid = token(scene).exhid;
    observe(scene, None, None, exhid);
    let entry = entry(scene, scene.turn * 100, &Observed::UNAVAILABLE);
    (line, entry.get_refusals)
}

/// What the line and the entry have to state where the owner counted `causes`.
fn stating(scene: &Scene<'_, '_>, causes: Causes) -> Stated {
    let (generation, epoch) = scene.owner.authority_report().tenure;
    let Causes {
        busy,
        peer,
        table,
        reads,
        deadline,
        followers,
    } = causes;
    let line = format!(
        "get-refusals g {} a {} busy {busy} peer {peer} table {table} reads {reads} deadline {deadline} \
         followers {followers} volume {}",
        generation.get(),
        epoch.get(),
        scene.owner.tenure().active().as_str()
    );
    let refused = causes != Causes::default();
    let entry = GetRefusals {
        busy: Some(busy),
        peer: Some(peer),
        table: Some(table),
        reads: Some(reads),
        deadline: Some(deadline),
        followers: Some(followers),
    };
    (refused.then_some(line), entry)
}

#[track_caller]
fn stated(scene: &mut Scene<'_, '_>, causes: Causes) {
    let stating = stating(scene, causes);
    assert_eq!(read(scene), stating);
}

fn answers(scene: &mut Scene<'_, '_>, peer: usize, get: &Header) -> Vec<Status> {
    scene.inject(peer, get);
    scene.polls(2);
    (scene.sent(peer).iter())
        .filter(|header| header.kind == Kind::Error && header.request == get.request)
        .filter_map(|header| Status::from_wire(header.status))
        .collect()
}

#[track_caller]
fn admitted(scene: &mut Scene<'_, '_>, peer: usize, slots: &[u16], name: u8) {
    for &slot in slots {
        let get = scene.get(peer, request(slot, 1), name);
        assert_eq!(answers(scene, peer, &get), []);
    }
}

#[track_caller]
fn refused(scene: &mut Scene<'_, '_>, peer: usize, get: &Header) {
    assert_eq!(answers(scene, peer, get), [Status::RequestPressure]);
}

#[track_caller]
fn refused_at_its_repeat(scene: &mut Scene<'_, '_>, peer: usize, get: &Header) {
    assert_eq!(answers(scene, peer, get), []);
    stated(scene, Causes::default());
    let again = scene.get(peer, get.request, HELD);
    refused(scene, peer, &again);
}

/// The CANCEL of `peer`'s GET `request` arrives with `status`.
fn cancelled(scene: &mut Scene<'_, '_>, peer: usize, request: u64, status: Status) {
    let cancel = Header {
        status: status as u16,
        ..cancel_frame(scene, peer, request)
    };
    scene.inject(peer, &cancel);
    scene.polls(2);
}

/// `peer`'s GET `request` waits for a place until its CANCEL `TimedOut` arrives.
#[track_caller]
fn timed_out_waiting(scene: &mut Scene<'_, '_>, peer: usize, request: u64) {
    let get = scene.get(peer, request, HELD);
    assert_eq!(answers(scene, peer, &get), []);
    cancelled(scene, peer, request, Status::TimedOut);
}

#[test]
fn a_get_on_a_wire_slot_a_put_holds_counts_as_busy() {
    scene(&PRINCIPALS, |mut scene| {
        stated(&mut scene, Causes::default());
        scene.begin(0, request(0, 3), 7);
        let get = scene.get(0, request(0, 4), HELD);
        refused(&mut scene, 0, &get);
        let causes = Causes {
            busy: 1,
            ..Causes::default()
        };
        stated(&mut scene, causes);
    });
}

#[test]
fn a_get_past_its_client_s_get_places_counts_as_peer() {
    let config = OwnerConfig {
        peer_put_reserve: 1,
        ..THREE_PLACES
    };
    scene_with(config, &PRINCIPALS, |mut scene| {
        admitted(&mut scene, 1, &[0, 1], HELD);
        let third = scene.get(1, request(2, 1), HELD);
        refused_at_its_repeat(&mut scene, 1, &third);
        let causes = Causes {
            peer: 1,
            ..Causes::default()
        };
        stated(&mut scene, causes);
    });
}

/// Each row's third GET waits behind the two that hold its client's places and ends unanswered: by a CANCEL `TimedOut`, by the CANCEL of a caller that gave up, and by its deadline, where no CANCEL arrives.
#[test]
fn a_get_that_waited_for_a_place_until_its_client_s_deadline_counts_as_peer() {
    let config = OwnerConfig {
        peer_put_reserve: 1,
        ..THREE_PLACES
    };
    let rows = [
        (Some(Status::TimedOut), 1),
        (Some(Status::Cancelled), 0),
        (None, 1),
    ];
    let ends = rows.map(|(cancel, peer)| {
        let mut end = None;
        scene_with(config, &PRINCIPALS, |mut scene| {
            admitted(&mut scene, 1, &[0, 1], HELD);
            let third = Header {
                remaining_ms: 2,
                ..scene.get(1, request(2, 1), HELD)
            };
            assert_eq!(answers(&mut scene, 1, &third), []);
            let report = scene.owner.serve_report();
            assert_eq!(report.waited, 1, "premise: the third GET waits");
            stated(&mut scene, Causes::default());
            match cancel {
                Some(status) => cancelled(&mut scene, 1, third.request, status),
                None => scene.polls(20),
            }
            let report = scene.owner.serve_report();
            assert_eq!(
                (report.waited, report.woken),
                (1, 0),
                "the third GET never had a place"
            );
            let causes = Causes {
                peer,
                ..Causes::default()
            };
            let stating = stating(&scene, causes);
            end = Some((read(&mut scene), stating));
        });
        end.expect("the scene ran")
    });
    let (read, stating): (Vec<_>, Vec<_>) = ends.into_iter().unzip();
    assert_eq!(read, stating);
}

#[test]
fn a_get_that_finds_the_request_table_full_counts_as_table() {
    scene(&PRINCIPALS, |mut scene| {
        scene.owner.start_request_slot_at(0, GENERATION_LIMIT);
        assert_eq!(scene.read(0, HELD, 0).0, Some(Outcome::Complete));
        assert_eq!(
            scene.owner.census().retired,
            1,
            "premise: three of the four slots are left"
        );
        scene.refresh(0);
        admitted(&mut scene, 1, &[0, 1], HELD);
        let third = scene.get(0, request(0, 3), HELD);
        assert_eq!(answers(&mut scene, 0, &third), []);
        let past = scene.get(0, request(1, 3), HELD);
        refused_at_its_repeat(&mut scene, 0, &past);
        let causes = |table| Causes {
            table,
            ..Causes::default()
        };
        stated(&mut scene, causes(1));
        timed_out_waiting(&mut scene, 0, request(1, 4));
        stated(&mut scene, causes(2));
    });
}

#[test]
fn a_get_past_the_gets_that_reads_back_counts_as_reads() {
    scene_with(THREE_PLACES, &PRINCIPALS, |mut scene| {
        admitted(&mut scene, 0, &[0, 1, 2], HELD);
        admitted(&mut scene, 1, &[0], HELD);
        let fifth = scene.get(1, request(1, 1), HELD);
        refused_at_its_repeat(&mut scene, 1, &fifth);
        let causes = |reads| Causes {
            reads,
            ..Causes::default()
        };
        stated(&mut scene, causes(1));
        timed_out_waiting(&mut scene, 1, request(2, 1));
        stated(&mut scene, causes(2));
    });
}

#[test]
fn a_get_whose_bytes_cannot_leave_in_time_counts_as_deadline() {
    scene(&PRINCIPALS, |mut scene| {
        for exceeded in [0, 1] {
            scene.owner.transport_mut().exceeded = Some(exceeded);
            scene.polls(Shaper::CONTROL_US / 100 + 1);
        }
        scene.owner.transport_mut().exceeded = None;
        let rate = scene.owner.serve_report().shaped_bytes_per_s;
        assert_eq!(rate, Shaper::FLOOR, "premise: the sender is held to a rate");
        let get = Header {
            remaining_ms: 1,
            ..scene.get(0, request(0, 3), HELD)
        };
        refused(&mut scene, 0, &get);
        let causes = Causes {
            deadline: 1,
            ..Causes::default()
        };
        stated(&mut scene, causes);
    });
}

#[test]
fn a_get_past_a_fill_s_followers_counts_as_followers() {
    let config = OwnerConfig {
        follow: FollowConfig {
            followers: 8,
            fill_followers: 2,
            peer_followers: 4,
            wake: 4,
        },
        ..FOUR_SLOTS
    };
    parked_tests::scene_with(config, &PRINCIPALS, |mut scene| {
        let _upload = open_upload(&mut scene);
        admitted(&mut scene, 1, &[1, 2], NAME);
        assert_eq!(scene.owner.parked_count(), 2, "premise: two GETs wait");
        stated(&mut scene, Causes::default());
        let third = scene.get(1, request(3, 1), NAME);
        refused(&mut scene, 1, &third);
        let causes = Causes {
            followers: 1,
            ..Causes::default()
        };
        stated(&mut scene, causes);
    });
}
