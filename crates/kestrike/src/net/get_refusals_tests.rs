//! An owner states each GET it refused `RequestPressure` under one of six causes. Every scene drives one cause through received frames and reads zero under the other five.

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
use super::serve::PressureRefusals;
use super::session::Caps;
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

#[track_caller]
fn stated(scene: &mut Scene<'_, '_>, causes: Causes) {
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
    assert_eq!(refusal_line(&scene.owner), refused.then_some(line));
    let exhid = token(scene).exhid;
    observe(scene, None, None, exhid);
    let entry = entry(scene, scene.turn * 100, &Observed::UNAVAILABLE);
    let reported = GetRefusals {
        busy: Some(busy),
        peer: Some(peer),
        table: Some(table),
        reads: Some(reads),
        deadline: Some(deadline),
        followers: Some(followers),
    };
    assert_eq!(entry.get_refusals, reported);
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
        let causes = Causes {
            table: 1,
            ..Causes::default()
        };
        stated(&mut scene, causes);
    });
}

#[test]
fn a_get_past_the_gets_that_reads_back_counts_as_reads() {
    scene_with(THREE_PLACES, &PRINCIPALS, |mut scene| {
        admitted(&mut scene, 0, &[0, 1, 2], HELD);
        admitted(&mut scene, 1, &[0], HELD);
        let fifth = scene.get(1, request(1, 1), HELD);
        refused_at_its_repeat(&mut scene, 1, &fifth);
        let causes = Causes {
            reads: 1,
            ..Causes::default()
        };
        stated(&mut scene, causes);
    });
}

/// The line and the entry state a GET refused at the read-backed count under `reads` alone and one refused at a full request table under `table` alone, beside a serve report that counts the first under `table` as well. With one of the six slots retired, four live GETs stand at the read-backed count: the fifth GET meets it with a slot free. A PUT then takes that slot, and the next GET of the same client, inside its share, meets the full table. The serve report reads `table` 2 and `reads` 1 for the two refusals; the line and the entry read `table` 1 and `reads` 1. A line or an entry that took the serve report's `table` would read 2 and state the first refusal twice, and one that read `table` 0 wherever `reads` stands above zero would lose the second.
#[test]
fn a_get_refused_at_a_full_table_and_one_at_the_gets_that_reads_back_are_stated_apart() {
    scene_with(THREE_PLACES, &PRINCIPALS, |mut scene| {
        scene.owner.start_request_slot_at(0, GENERATION_LIMIT);
        assert_eq!(scene.read(0, HELD, 0).0, Some(Outcome::Complete));
        assert_eq!(
            scene.owner.census().retired,
            1,
            "premise: five of the six slots are left"
        );
        scene.refresh(0);
        for slot in 0..3 {
            let get = scene.get(0, request(slot, 3), HELD);
            assert_eq!(answers(&mut scene, 0, &get), []);
        }
        admitted(&mut scene, 1, &[0], HELD);
        let fifth = scene.get(1, request(1, 1), HELD);
        refused_at_its_repeat(&mut scene, 1, &fifth);
        let begin = scene.frame(1, Kind::PutBegin, request(2, 1), 7, |_| {});
        scene.inject(1, &begin);
        scene.polls(2);
        assert_eq!(
            (scene.owner.census().live(), scene.owner.live_gets()),
            (5, 4),
            "premise: the PUT took the last free slot beside the four live GETs"
        );
        let past = scene.get(1, request(1, 2), HELD);
        let mut answered = answers(&mut scene, 1, &past);
        if answered.is_empty() {
            let again = scene.get(1, past.request, HELD);
            answered = answers(&mut scene, 1, &again);
        }
        assert_eq!(answered, [Status::RequestPressure]);
        let serve = scene.owner.serve_report();
        let counted = PressureRefusals {
            busy: 0,
            peer: 0,
            table: 2,
            reads: 1,
        };
        assert_eq!(
            (
                serve.refused_pressure,
                serve.refused_of(Status::RequestPressure)
            ),
            (counted, 2),
            "the serve report counts both refusals under table and the first in reads"
        );
        let causes = Causes {
            table: 1,
            reads: 1,
            ..Causes::default()
        };
        stated(&mut scene, causes);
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
